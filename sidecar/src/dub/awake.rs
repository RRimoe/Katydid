use std::path::Path;

#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};

pub struct Awake {
    #[cfg(not(windows))]
    keeper: Option<Child>,
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;

    pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    pub const ES_CONTINUOUS: u32 = 0x8000_0000;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn SetThreadExecutionState(flags: u32) -> u32;
        pub fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut c_void, all: *mut c_void) -> i32;
    }
}

#[cfg(windows)]
impl Awake {
    pub fn hold() -> Self {
        unsafe { sys::SetThreadExecutionState(sys::ES_CONTINUOUS | sys::ES_SYSTEM_REQUIRED) };
        Self {}
    }
}

#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe { sys::SetThreadExecutionState(sys::ES_CONTINUOUS) };
    }
}

#[cfg(not(windows))]
impl Awake {
    pub fn hold() -> Self {
        let mut cmd = if cfg!(target_os = "macos") {
            let mut c = Command::new("/usr/bin/caffeinate");
            c.args(["-i", "-w", &std::process::id().to_string()]);
            c
        } else {
            let mut c = Command::new("systemd-inhibit");
            c.args(["--what=idle:sleep", "--who=Katydid", "--why=Dubbing a video", "--mode=block", "cat"]);
            c
        };
        let keeper = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        Self { keeper: keeper.ok() }
    }
}

#[cfg(not(windows))]
impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut child) = self.keeper.take() {
            drop(child.stdin.take());
            if cfg!(target_os = "macos") {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

#[cfg(windows)]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    let ok = unsafe { sys::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let out = Command::new("df").arg("-Pk").arg(dir).env("LC_ALL", "C").output().ok()?;
    available(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(windows))]
fn available(table: &str) -> Option<u64> {
    let row: Vec<&str> = table.lines().nth(1)?.split_whitespace().collect();
    let used = row.iter().rposition(|c| c.ends_with('%') && c.trim_end_matches('%').parse::<u32>().is_ok())?;
    row.get(used.checked_sub(1)?)?.parse::<u64>().ok().map(|k| k * 1024)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn free_space_is_read_from_the_system() {
        let table = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk 3s1 1000 400 600 40% /Volumes/My Disk\n";
        assert_eq!(available(table), Some(600 * 1024));
        assert_eq!(available("nothing"), None);
        assert!(free_bytes(&std::env::temp_dir()).is_some());
    }

    #[test]
    fn letting_the_computer_sleep_again_does_not_hang() {
        let started = std::time::Instant::now();
        drop(Awake::hold());
        assert!(started.elapsed().as_secs() < 5);
    }
}
