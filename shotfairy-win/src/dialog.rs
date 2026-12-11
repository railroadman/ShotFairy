//! Common file dialogs (`Microsoft.Win32.OpenFileDialog` / `SaveFileDialog` / `OpenFolderDialog`).
//! They are modal to `owner` and block the calling thread, so callers run them off the UI thread.

use std::path::PathBuf;

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    ILFree, SHBrowseForFolderW, SHGetPathFromIDListW, BFFM_INITIALIZED, BFFM_SETSELECTIONW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
    BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

use crate::instance::wide;

const BUFFER_UNITS: usize = 64 * 1024;

/// A WPF filter (`Images|*.png;*.jpg|All files|*.*`) as the double-NUL list Win32 expects.
fn filter(text: &str) -> Vec<u16> {
    text.split('|').flat_map(|part| part.encode_utf16().chain([0])).chain([0]).collect()
}

fn split_results(buffer: &[u16]) -> Vec<PathBuf> {
    let parts: Vec<String> = buffer.split(|&unit| unit == 0).take_while(|part| !part.is_empty()).map(String::from_utf16_lossy).collect();
    match parts.as_slice() {
        [] => Vec::new(),
        [single] => vec![PathBuf::from(single)],
        [directory, names @ ..] => names.iter().map(|name| PathBuf::from(directory).join(name)).collect(),
    }
}

pub fn open_files(owner: isize, filter_text: &str, title: Option<&str>) -> Vec<PathBuf> {
    let filter = filter(filter_text);
    let title = title.map(wide);
    let mut buffer = vec![0u16; BUFFER_UNITS];
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner as _;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ref().map_or(std::ptr::null(), |t| t.as_ptr());
    dialog.Flags = OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return Vec::new();
    }
    split_results(&buffer)
}

pub struct SaveFileOptions<'a> {
    pub title: &'a str,
    pub filter: &'a str,
    pub filter_index: u32,
    pub default_extension: &'a str,
    pub file_name: &'a str,
    pub initial_directory: &'a str,
}

pub fn save_file(owner: isize, options: &SaveFileOptions<'_>) -> Option<PathBuf> {
    let filter = filter(options.filter);
    let title = wide(options.title);
    let extension = wide(options.default_extension.trim_start_matches('.'));
    let directory = wide(options.initial_directory);
    let mut buffer = vec![0u16; BUFFER_UNITS];
    for (slot, unit) in buffer.iter_mut().zip(options.file_name.encode_utf16()) {
        *slot = unit;
    }
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner as _;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = options.filter_index;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.lpstrInitialDir = directory.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
        return None;
    }
    split_results(&buffer).into_iter().next()
}

unsafe extern "system" fn select_initial(window: HWND, message: u32, _: LPARAM, data: LPARAM) -> i32 {
    if message == BFFM_INITIALIZED && data != 0 {
        SendMessageW(window, BFFM_SETSELECTIONW, 1, data);
    }
    0
}

/// A folder picker that opens at `initial_directory` when it is not empty.
pub fn pick_folder(owner: isize, title: &str, initial_directory: &str) -> Option<PathBuf> {
    let title = wide(title);
    let initial = wide(initial_directory);
    let mut info: BROWSEINFOW = unsafe { std::mem::zeroed() };
    info.hwndOwner = owner as _;
    info.lpszTitle = title.as_ptr();
    info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    info.lpfn = Some(select_initial);
    info.lParam = if initial_directory.is_empty() { 0 } else { initial.as_ptr() as LPARAM };
    let initialized = unsafe { OleInitialize(std::ptr::null()) } >= 0;
    let list = unsafe { SHBrowseForFolderW(&info) };
    let mut path = vec![0u16; 32 * 1024];
    let chosen = !list.is_null() && unsafe { SHGetPathFromIDListW(list, path.as_mut_ptr()) } != 0;
    unsafe {
        if !list.is_null() {
            ILFree(list);
        }
        if initialized {
            OleUninitialize();
        }
    }
    chosen.then(|| PathBuf::from(String::from_utf16_lossy(&path[..path.iter().position(|&unit| unit == 0).unwrap_or(0)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_results() {
        assert_eq!(String::from_utf16_lossy(&filter("A|*.a|B|*.*")), "A\0*.a\0B\0*.*\0\0");
        let single: Vec<u16> = "C:\\x\\a.png\0\0".encode_utf16().collect();
        assert_eq!(split_results(&single), vec![PathBuf::from("C:\\x\\a.png")]);
        let many: Vec<u16> = "C:\\x\0a.png\0b.png\0\0".encode_utf16().collect();
        assert_eq!(split_results(&many), vec![PathBuf::from("C:\\x\\a.png"), PathBuf::from("C:\\x\\b.png")]);
    }
}
