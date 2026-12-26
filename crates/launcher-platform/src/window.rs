//! Window placement that GPUI does not offer. Each function takes a window handle.
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
    UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetWindowRect, IsIconic, IsZoomed, SW_RESTORE, SWP_NOACTIVATE,
        SWP_NOZORDER, SetWindowPos, ShowWindowAsync, WindowFromPoint,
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

/// Whether other windows hide all of this one, by asking who is at 81 of its points.
pub fn covered(window: isize) -> bool {
    let window = window as HWND;
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(window, &mut area) } == 0 {
        return false;
    }
    let at = |from: i32, to: i32, part: i32| from + 12 + (to - from - 24) * part / 8;
    !(0..81).any(|i| {
        let point = POINT {
            x: at(area.left, area.right, i % 9),
            y: at(area.top, area.bottom, i / 9),
        };
        unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) == window }
    })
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
