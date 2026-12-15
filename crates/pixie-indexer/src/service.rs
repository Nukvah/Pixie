//! Windows service plumbing: install, uninstall, and the entry point
//! Windows calls when it starts the service.
//!
//! `install` copies this program to `%ProgramFiles%\Pixie` and registers
//! that copy, so the service (which runs as SYSTEM) never runs a file an
//! ordinary user could replace.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
    ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use crate::log;

pub const NAME: &str = "PixieIndexer";
const DISPLAY: &str = "Pixie Indexer";
const ABOUT: &str =
    "Keeps the names of the files on this computer's drives ready for Pixie's search.";

fn program_dir() -> PathBuf {
    // ProgramW6432 is the 64-bit folder also when the installer (a 32-bit
    // program) starts this one.
    std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("Pixie")
}

pub fn log_path() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("Pixie")
        .join("indexer.log")
}

fn admin_hint(e: windows_service::Error) -> String {
    let text = e.to_string();
    if let windows_service::Error::Winapi(io) = &e {
        if io.raw_os_error() == Some(5) {
            return "access denied: run this from a terminal opened with \"Run as administrator\""
                .into();
        }
    }
    text
}

define_windows_service!(ffi_service_main, service_main);

/// Called by Windows (the service's command line is `pixie-indexer service`).
pub fn run() -> Result<(), String> {
    service_dispatcher::start(NAME, ffi_service_main).map_err(|e| {
        format!("{e}\nThis command is for Windows to start the service. In a terminal, use `pixie-indexer run`.")
    })
}

fn service_main(_args: Vec<OsString>) {
    log::to_file(&log_path());
    if let Err(e) = run_service() {
        log!("service stopped with an error: {e}");
    }
}

fn status(state: ServiceState, accept: ServiceControlAccept) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

fn run_service() -> windows_service::Result<()> {
    let (tx, rx) = mpsc::channel::<()>();
    let stop = tx.clone();
    let handle = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = stop.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
    ))?;
    log!("service started");
    let mut running = None;
    match crate::parse_sources(&[]).and_then(crate::start) {
        Ok(shared) => {
            running = Some(shared.clone());
            std::thread::spawn(move || {
                if let Err(e) = crate::server::serve(shared) {
                    log!("{e}");
                    let _ = tx.send(());
                }
            });
        }
        Err(e) => {
            log!("{e}");
            let _ = tx.send(());
        }
    }
    let _ = rx.recv();
    log!("service stopping");
    if let Some(shared) = running {
        // Saving takes a second or two; tell Windows to wait for it.
        let _ = handle.set_service_status(ServiceStatus {
            checkpoint: 1,
            wait_hint: Duration::from_secs(20),
            ..status(ServiceState::StopPending, ServiceControlAccept::empty())
        });
        crate::ntfs::store::save_due(&shared, true);
    }
    // Drive readers wait inside the kernel for changes; the process ends
    // when this returns, which ends them.
    handle.set_service_status(status(ServiceState::Stopped, ServiceControlAccept::empty()))
}

fn wait_for(svc: &windows_service::service::Service, state: ServiceState, secs: u64) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        match svc.query_status() {
            Ok(s) if s.current_state == state => return true,
            Ok(_) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => return false,
        }
    }
    false
}

fn stop_and_wait(svc: &windows_service::service::Service) {
    if let Ok(s) = svc.query_status() {
        if s.current_state != ServiceState::Stopped {
            let _ = svc.stop();
            wait_for(svc, ServiceState::Stopped, 15);
        }
    }
}

fn copy_program() -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = program_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let dst = dir.join("pixie-indexer.exe");
    if src != dst {
        // The old copy may take a moment to unlock after its service stops.
        let mut last = None;
        for _ in 0..20 {
            match std::fs::copy(&src, &dst) {
                Ok(_) => return Ok(dst),
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if let Some(e) = last {
            return Err(format!("could not copy to {}: {e}", dst.display()));
        }
    }
    Ok(dst)
}

pub fn install() -> Result<(), String> {
    let mgr = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(admin_hint)?;
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::CHANGE_CONFIG;
    let svc = match mgr.open_service(NAME, access) {
        Ok(svc) => {
            println!("Updating the installed service…");
            stop_and_wait(&svc);
            copy_program()?;
            svc
        }
        Err(_) => {
            let exe = copy_program()?;
            let info = ServiceInfo {
                name: NAME.into(),
                display_name: DISPLAY.into(),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: exe,
                launch_arguments: vec!["service".into()],
                dependencies: vec![],
                account_name: None,
                account_password: None,
            };
            let svc = mgr.create_service(&info, access).map_err(admin_hint)?;
            let _ = svc.set_description(ABOUT);
            // Restart after a crash: after 5 s, twice, then after a minute.
            let _ = svc.update_failure_actions(ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(5),
                    },
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(5),
                    },
                    ServiceAction {
                        action_type: ServiceActionType::Restart,
                        delay: Duration::from_secs(60),
                    },
                ]),
            });
            svc
        }
    };
    svc.start(&[] as &[&OsStr]).map_err(admin_hint)?;
    if !wait_for(&svc, ServiceState::Running, 10) {
        return Err(format!(
            "the service did not start; see {}",
            log_path().display()
        ));
    }
    println!(
        "Installed and started \"{DISPLAY}\" from {}.\nIt starts with Windows. Log: {}",
        program_dir().join("pixie-indexer.exe").display(),
        log_path().display()
    );
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(admin_hint)?;
    let svc = mgr
        .open_service(
            NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
        )
        .map_err(|e| format!("the service is not installed ({})", admin_hint(e)))?;
    stop_and_wait(&svc);
    svc.delete().map_err(admin_hint)?;
    drop(svc);
    let exe = program_dir().join("pixie-indexer.exe");
    for _ in 0..20 {
        if !exe.exists() || std::fs::remove_file(&exe).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = std::fs::remove_dir(program_dir());
    crate::ntfs::store::remove_all();
    println!("Removed \"{DISPLAY}\".");
    Ok(())
}
