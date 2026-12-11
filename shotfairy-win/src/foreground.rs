//! `WindowsForegroundTargetService`

use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, GUITHREADINFO,
};

use crate::types::TargetSnapshot;
use crate::ForegroundTargetService;

#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsForegroundTargetService;

/// `Process.ProcessName`: executable file name without extension.
pub fn process_name(process_id: u32) -> String {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if handle.is_null() {
            return String::new();
        }
        let mut buffer = vec![0u16; 1024];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        Path::new(&path).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

pub fn window_title(window: HWND) -> String {
    unsafe {
        let length = GetWindowTextLengthW(window).max(0) as usize + 1;
        let mut buffer = vec![0u16; length];
        let copied = GetWindowTextW(window, buffer.as_mut_ptr(), length as i32).max(0) as usize;
        String::from_utf16_lossy(&buffer[..copied])
    }
}

impl ForegroundTargetService for WindowsForegroundTargetService {
    fn capture(&self) -> TargetSnapshot {
        unsafe {
            let window = GetForegroundWindow();
            if window.is_null() {
                return TargetSnapshot::default();
            }
            let mut process_id = 0u32;
            let thread_id = GetWindowThreadProcessId(window, &mut process_id);
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            let focused = if GetGUIThreadInfo(thread_id, &mut info) != 0 { info.hwndFocus as isize } else { 0 };
            TargetSnapshot {
                window_handle: window as isize,
                focused_control_handle: focused,
                process_id,
                process_name: process_name(process_id),
                window_title: window_title(window),
            }
        }
    }
}
