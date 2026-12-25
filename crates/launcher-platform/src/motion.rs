//! Whether Windows asks for less motion.
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW, WM_NCDESTROY, WM_SETTINGCHANGE,
        },
    },
};

const ID: usize = 1;

type Changed = Box<dyn Fn()>;

/// `None` when Windows refuses to answer.
pub fn reduced() -> Option<bool> {
    let mut on = 1i32;
    let on_ptr = (&raw mut on).cast();
    let done = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, on_ptr, 0) };
    (done != 0).then_some(on == 0)
}

unsafe extern "system" fn listen(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let changed = data as *mut Changed;
    match message {
        WM_SETTINGCHANGE => unsafe { (*changed)() },
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(window, Some(listen), ID);
            drop(Box::from_raw(changed));
        },
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Runs `changed` after each change of the settings of Windows, until the window closes.
/// Call it once for each window, from its own thread.
pub fn follow(window: isize, changed: impl Fn() + 'static) {
    let data = Box::into_raw(Box::new(Box::new(changed) as Changed));
    unsafe {
        if SetWindowSubclass(window as HWND, Some(listen), ID, data as usize) == 0 {
            drop(Box::from_raw(data));
        }
    }
}
