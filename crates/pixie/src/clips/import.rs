//! Moving over from Wisp: the first time Pixie starts with a clipboard
//! history of Wisp's on this computer, it copies the clips, their images
//! and the clip sets into its own clips folder, and takes Wisp's settings
//! for the clipboard history into `config.txt` (where they aren't set
//! already). Wisp's own folder is left as it was. Wisp itself is uninstalled
//! if the user says so (`wisp.rs`).

use pixie_clips::legacy::{self, WispSettings};

use super::wisp;
use crate::config;

/// Imports what Wisp left, once. With `ask`, also offers (once) to uninstall
/// Wisp, which happens after its clips are safely copied. Returns a line to
/// show in the clips popup when something was done.
pub fn run(ask: bool) -> Option<String> {
    if !super::SUPPORTED {
        return None;
    }
    let remove = if ask { wisp::offer() } else { None };
    let brought = match bring_over() {
        Ok(brought) => brought,
        // Wisp stays: its clips are nowhere else.
        Err(e) => {
            eprintln!("pixie: could not bring over Wisp's clips: {e}");
            return Some(format!("Couldn't bring over Wisp's clips: {e}"));
        }
    };
    let removed = remove.map(|w| {
        w.uninstall()
            .inspect_err(|e| eprintln!("pixie: could not uninstall Wisp: {e}"))
    });
    notice(brought, removed).map(String::from)
}

/// What the clips popup says, given whether clips were brought over and how
/// uninstalling Wisp went (`None` when it wasn't asked for).
fn notice(brought: bool, removed: Option<Result<(), String>>) -> Option<&'static str> {
    match (brought, removed) {
        (true, Some(Ok(()))) => Some("Your clips from Wisp are here, and Wisp is uninstalled."),
        (false, Some(Ok(()))) => Some("Wisp is uninstalled."),
        (_, Some(Err(_))) => {
            Some("Couldn't uninstall Wisp. Remove it in Windows Settings › Apps › Installed apps.")
        }
        (true, None) => Some("Your clips from Wisp are here. Wisp itself can be uninstalled."),
        (false, None) => None,
    }
}

/// Copies Wisp's clips and settings. False when there was nothing to copy.
fn bring_over() -> std::io::Result<bool> {
    let wisp = legacy::wisp_dir();
    let plan = legacy::plan_import(&wisp, &super::dir());
    if plan.is_empty() {
        return Ok(false);
    }
    legacy::run_import(&plan)?;
    if let Some(s) = std::fs::read_to_string(wisp.join("settings.json"))
        .ok()
        .and_then(|t| WispSettings::parse(&t))
    {
        let pairs: Vec<(&str, String)> = settings_pairs(&s)
            .into_iter()
            .filter(|(k, _)| !config::has_setting(k))
            .collect();
        if let Err(e) = config::save_all(&pairs) {
            eprintln!("pixie: could not take over Wisp's settings: {e}");
        }
    }
    Ok(true)
}

/// Wisp's settings as `config.txt` keys.
fn settings_pairs(s: &WispSettings) -> Vec<(&'static str, String)> {
    vec![
        ("clips_hotkey", s.hotkey.clone()),
        ("clips_style", s.popup_style.word().to_string()),
        ("clips_keep_days", s.keep_days.to_string()),
        ("clips_max", s.max_clips.to_string()),
        ("clips_images", config::on_off(s.capture_images).to_string()),
        ("clips_files", config::on_off(s.capture_files).to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_happened_to_wisp() {
        assert_eq!(notice(false, None), None);
        assert!(notice(true, None).unwrap().contains("can be uninstalled"));
        assert!(notice(true, Some(Ok(()))).unwrap().contains("are here"));
        assert_eq!(notice(false, Some(Ok(()))), Some("Wisp is uninstalled."));
        let failed = notice(true, Some(Err("no".into()))).unwrap();
        assert!(failed.starts_with("Couldn't uninstall Wisp"));
    }

    #[test]
    fn wisp_settings_become_config_lines_pixie_reads_back() {
        let s = WispSettings::parse(
            r#"{"popup-style":"beam-cursor","hotkey":"Ctrl+Shift+V","keep-days":7,"max-clips":0,"capture-files":false}"#,
        )
        .unwrap();
        let text: String = settings_pairs(&s)
            .iter()
            .map(|(k, v)| format!("{k} = {v}\n"))
            .collect();
        let c = config::parse(&text).clips;
        assert_eq!(c.hotkey, "Ctrl+Shift+V");
        assert_eq!(c.style, pixie_clips::PopupStyle::BeamCursor);
        assert_eq!(c.keep_days, 7);
        assert_eq!(c.max, 0);
        assert!(c.images);
        assert!(!c.files);
    }
}
