use std::path::Path;
use std::process::Command;

/// Opens a URL or directory using the OS default handler (Windows & Linux).
pub fn open_in_system(target: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", target]).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(target).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(target).spawn();
    }
}

pub fn open_folder(path: &Path) {
    if let Some(s) = path.to_str() {
        open_in_system(s);
    }
}

/// Releases cold/unused startup memory pages back to the OS working set on Windows
/// (safe, standard Win32 call; active audio/UI pages stay resident in RAM).
pub fn trim_process_memory() {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetProcessWorkingSetSize(
                h_process: isize,
                dw_min: usize,
                dw_max: usize,
            ) -> i32;
        }
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}
