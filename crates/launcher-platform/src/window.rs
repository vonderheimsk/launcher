//! Window placement that GPUI does not offer. Each function takes a window handle.
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
    UI::WindowsAndMessaging::{
        IsIconic, IsZoomed, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindowAsync,
    },
};

/// The whole window, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub fn on_screen(self) -> bool {
        let rect = RECT {
            left: self.x,
            top: self.y,
            right: self.x.saturating_add(self.width),
            bottom: self.y.saturating_add(self.height),
        };
        !unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null()
    }
}

pub fn restore(window: isize) {
    unsafe { ShowWindowAsync(window as HWND, SW_RESTORE) };
}

/// Neither minimized nor maximized.
pub fn normal(window: isize) -> bool {
    let window = window as HWND;
    unsafe { IsIconic(window) == 0 && IsZoomed(window) == 0 }
}

/// Windows calls the window back at once, so its state must not be borrowed.
pub fn place(window: isize, area: Area) {
    let Area {
        x,
        y,
        width,
        height,
    } = area;
    let flags = SWP_NOACTIVATE | SWP_NOZORDER;
    unsafe { SetWindowPos(window as HWND, null_mut(), x, y, width, height, flags) };
}

#[test]
fn a_window_stays_on_a_screen() {
    let area = |x, y| Area {
        x,
        y,
        width: 700,
        height: 600,
    };
    assert!(area(0, 0).on_screen());
    assert!(!area(-1_000_000, 0).on_screen());
    assert!(!area(i32::MAX, i32::MAX).on_screen());
}
