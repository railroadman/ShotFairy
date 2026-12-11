//! Window helpers for the strip and the dialogs: DWM cloaking (hide without stopping the render
//! loop), show without activation, z-order, placement in physical pixels and the work area.
//! Window handles travel as `isize` so they can cross threads.

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, FindWindowW, GetForegroundWindow, GetWindowRect, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
};

use crate::frame::PixelRect;

fn hwnd(handle: isize) -> HWND {
    handle as HWND
}

/// `DWMWA_CLOAK`: the window stays "visible" for its owner (it keeps painting) but is not drawn,
/// not hit-tested, absent from screen captures and from the taskbar.
pub fn set_cloaked(handle: isize, cloaked: bool) {
    let value: i32 = cloaked.into();
    unsafe {
        DwmSetWindowAttribute(hwnd(handle), DWMWA_CLOAK as u32, &value as *const i32 as *const _, std::mem::size_of::<i32>() as u32)
    };
}

pub fn is_minimized(handle: isize) -> bool {
    unsafe { IsIconic(hwnd(handle)) != 0 }
}

pub fn minimize(handle: isize) {
    unsafe { ShowWindow(hwnd(handle), SW_MINIMIZE) };
}

/// `ShowWindow(SW_SHOWNOACTIVATE)` (restores a minimized window without focusing it).
pub fn show_no_activate(handle: isize) {
    unsafe { ShowWindow(hwnd(handle), SW_SHOWNOACTIVATE) };
}

/// `SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, 83)`: to the top of its band without activation.
pub fn raise_no_activate(handle: isize) {
    unsafe {
        SetWindowPos(hwnd(handle), std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW)
    };
}

pub fn set_topmost(handle: isize, topmost: bool) {
    let after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe { SetWindowPos(hwnd(handle), after, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE) };
}

/// `Window.Activate` for a window brought back by the second instance.
pub fn activate(handle: isize) {
    unsafe {
        if IsIconic(hwnd(handle)) != 0 {
            ShowWindow(hwnd(handle), SW_RESTORE);
        }
        SetForegroundWindow(hwnd(handle));
    }
}

pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

/// Moves (and optionally sizes) the window in physical pixels without activating it.
pub fn place(handle: isize, x: i32, y: i32, size: Option<(i32, i32)>) {
    let (width, height, extra) = match size {
        Some((width, height)) => (width, height, 0),
        None => (0, 0, SWP_NOSIZE),
    };
    unsafe { SetWindowPos(hwnd(handle), std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE | extra) };
}

/// `SetWindowPos(HWND_TOPMOST, …, SWP_SHOWWINDOW | SWP_NOACTIVATE)` in physical pixels: the editor covering the
/// virtual screen.
pub fn place_topmost(handle: isize, x: i32, y: i32, width: i32, height: i32) {
    unsafe { SetWindowPos(hwnd(handle), HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW | SWP_NOACTIVATE) };
}

/// A top-level window of any class by its exact title.
pub fn find(title: &str) -> Option<isize> {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
    (!handle.is_null()).then_some(handle as isize)
}

/// A top-level window of the calling thread by its exact title (never another process's window).
pub fn find_on_this_thread(title: &str) -> Option<isize> {
    struct Search {
        title: String,
        found: isize,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let search = unsafe { &mut *(data as *mut Search) };
        if crate::foreground::window_title(window) == search.title {
            search.found = window as isize;
            return 0;
        }
        1
    }
    let mut search = Search { title: title.to_owned(), found: 0 };
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(visit), &mut search as *mut Search as LPARAM) };
    (search.found != 0).then_some(search.found)
}

/// Outer bounds in physical pixels.
pub fn bounds(handle: isize) -> Option<PixelRect> {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd(handle), &mut rect) } != 0)
        .then(|| PixelRect::new(rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top))
}

/// `Screen.FromHandle(handle).WorkingArea` in physical pixels.
pub fn work_area(handle: isize) -> Option<PixelRect> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd(handle), MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let r = info.rcWork;
        Some(PixelRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

/// Device pixels per DIP of the window's monitor.
pub fn scale(handle: isize) -> f64 {
    match unsafe { GetDpiForWindow(hwnd(handle)) } {
        0 => 1.0,
        dpi => dpi as f64 / 96.0,
    }
}

/// `DwmFlush`: waits until the compositor presented the last changes (hidden windows are gone).
pub fn dwm_flush() {
    unsafe { DwmFlush() };
}
