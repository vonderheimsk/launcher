use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// The memory of this PC that Windows can use. `None` if Windows does not tell.
pub fn total_mib() -> Option<u32> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let read = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    read.then(|| u32::try_from(status.ullTotalPhys >> 20).ok())?
}

#[test]
fn windows_tells_the_memory() {
    assert!(total_mib().is_some_and(|total| total > 1024));
}
