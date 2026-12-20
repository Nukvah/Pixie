//! This process's memory, as Task Manager and Process Explorer count it.

use std::fmt;

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    /// Task Manager's "Memory" column (private working set).
    pub private_working_set: usize,
    /// Private bytes / commit size: all private memory, in RAM or not.
    pub commit: usize,
    /// Everything resident, including shared DLL pages.
    pub working_set: usize,
}

impl Stats {
    #[cfg(windows)]
    pub fn now() -> Self {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            let ok = GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                c.cb,
            );
            if ok == 0 {
                return Self::default();
            }
            Self {
                private_working_set: c.PrivateWorkingSetSize,
                commit: c.PrivateUsage,
                working_set: c.WorkingSetSize,
            }
        }
    }

    #[cfg(not(windows))]
    pub fn now() -> Self {
        Self::default()
    }
}

impl fmt::Display for Stats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mb = |b: usize| b as f64 / (1024.0 * 1024.0);
        write!(
            f,
            "private working set {:.1} MB · commit {:.1} MB · working set {:.1} MB",
            mb(self.private_working_set),
            mb(self.commit),
            mb(self.working_set)
        )
    }
}
