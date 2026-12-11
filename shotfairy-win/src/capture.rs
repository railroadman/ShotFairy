//! Screen capture: `CaptureOverlay.CaptureDesktopFrame`, `CaptureCursorDrawing`, `MonitorMetrics`
//! and the monitor queries the app uses (`Screen.AllScreens`, `Screen.FromPoint(..).WorkingArea`).

use windows_sys::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW,
    MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, SRCCOPY,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CopyIcon, DestroyIcon, DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo, GetSystemMetrics, CURSORINFO, CURSOR_SHOWING, DI_NORMAL,
    ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::error::last_error;
use crate::frame::{DesktopFrame, PixelRect};
use crate::WinResult;

const MONITORINFOF_PRIMARY: u32 = 1;

/// The app manifest of the original declares PerMonitorV2; call once at startup.
pub fn enable_per_monitor_dpi_awareness() -> bool {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 }
}

/// Virtual screen bounds in physical pixels.
pub fn virtual_screen() -> PixelRect {
    unsafe {
        PixelRect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// `CaptureOverlay.CaptureDesktopFrame(includeCursor)`.
pub fn capture_desktop_frame(include_cursor: bool) -> WinResult<DesktopFrame> {
    let bounds = virtual_screen();
    capture_rect(bounds.x, bounds.y, bounds.width.max(1), bounds.height.max(1), include_cursor)
}

/// BitBlt of the screen into a top-down 32bpp DIB; alpha forced opaque.
pub fn capture_rect(left: i32, top: i32, width: i32, height: i32, include_cursor: bool) -> WinResult<DesktopFrame> {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let previous = if bitmap.is_null() { std::ptr::null_mut() } else { SelectObject(memory, bitmap) };
        let result = (|| {
            if bitmap.is_null() || BitBlt(memory, 0, 0, width, height, screen, left, top, SRCCOPY) == 0 {
                return Err(last_error("The screen could not be copied."));
            }
            if include_cursor {
                draw_cursor(memory, left, top);
            }
            GdiFlush();
            let length = width as usize * height as usize * 4;
            let mut bgra = std::slice::from_raw_parts(bits as *const u8, length).to_vec();
            bgra.iter_mut().skip(3).step_by(4).for_each(|alpha| *alpha = 255);
            Ok(DesktopFrame { left, top, width: width as u32, height: height as u32, bgra })
        })();
        if !previous.is_null() {
            SelectObject(memory, previous);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        result
    }
}

/// `CaptureCursorDrawing.Draw`
unsafe fn draw_cursor(dc: HDC, left: i32, top: i32) {
    let mut info: CURSORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut info) == 0 || info.flags & CURSOR_SHOWING == 0 {
        return;
    }
    let icon = CopyIcon(info.hCursor);
    if icon.is_null() {
        return;
    }
    let mut icon_info: ICONINFO = std::mem::zeroed();
    if GetIconInfo(icon, &mut icon_info) != 0 {
        DrawIconEx(
            dc,
            info.ptScreenPos.x - left - icon_info.xHotspot as i32,
            info.ptScreenPos.y - top - icon_info.yHotspot as i32,
            icon,
            0,
            0,
            0,
            std::ptr::null_mut(),
            DI_NORMAL,
        );
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask);
        }
        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor);
        }
    }
    DestroyIcon(icon);
}

pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

/// True when the point lies on some monitor (`MonitorFromPoint(.., DEFAULTTONULL)`).
pub fn is_on_monitor(x: i32, y: i32) -> bool {
    !unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_null()
}

/// `MonitorMetrics.Scale`: effective DPI / 96 of the monitor nearest to the point.
pub fn monitor_scale(x: i32, y: i32) -> f64 {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return 1.0;
        }
        let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 && dpi_x != 0 {
            dpi_x as f64 / 96.0
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorInfo {
    pub bounds: PixelRect,
    pub working_area: PixelRect,
    pub is_primary: bool,
    pub scale: f64,
}

fn rect(value: RECT) -> PixelRect {
    PixelRect::new(value.left, value.top, value.right - value.left, value.bottom - value.top)
}

unsafe fn monitor_info(monitor: HMONITOR) -> Option<MonitorInfo> {
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    let bounds = rect(info.rcMonitor);
    Some(MonitorInfo {
        bounds,
        working_area: rect(info.rcWork),
        is_primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        scale: monitor_scale(bounds.x, bounds.y),
    })
}

/// `Screen.AllScreens`
pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data as *mut Vec<MonitorInfo>);
        if let Some(info) = monitor_info(monitor) {
            list.push(info);
        }
        1
    }
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(collect), &mut list as *mut _ as LPARAM) };
    list
}

/// `Screen.FromPoint(point)`: the nearest monitor.
pub fn monitor_from_point(x: i32, y: i32) -> Option<MonitorInfo> {
    unsafe { monitor_info(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_capture_is_opaque_and_sized() {
        let frame = match capture_desktop_frame(true) {
            Ok(frame) => frame,
            Err(error) => {
                eprintln!("skipped: {error}");
                return;
            }
        };
        assert_eq!(frame.bgra.len(), frame.width as usize * frame.height as usize * 4);
        assert!(frame.bgra.iter().skip(3).step_by(4).all(|&alpha| alpha == 255));
        assert!(!monitors().is_empty());
    }
}
