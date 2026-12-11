//! The `NotifyIcon` of `EdgeStackWindow` and the app's native popup menus. One thread owns a
//! hidden window that hosts the tray icon, its balloon tips and every `TrackPopupMenu`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, GetSystemMetrics, LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenu, TranslateMessage, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON, LR_LOADFROMFILE,
    MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_POPUP,
};

use crate::instance::wide;
use crate::{WinError, WinResult};

const WM_TRAY: u32 = WM_APP + 10;
const WM_REQUEST: u32 = WM_APP + 11;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item { id: u32, text: String, checked: bool, enabled: bool, bold: bool },
    Separator,
    Submenu { text: String, entries: Vec<MenuEntry> },
}

impl MenuEntry {
    pub fn item(id: u32, text: impl Into<String>) -> Self {
        Self::Item { id, text: text.into(), checked: false, enabled: true, bold: false }
    }

    pub fn checked(id: u32, text: impl Into<String>, checked: bool) -> Self {
        Self::Item { id, text: text.into(), checked, enabled: true, bold: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    DoubleClick,
    Command(u32),
}

pub type MenuProvider = Box<dyn Fn() -> Vec<MenuEntry> + Send>;
pub type TrayHandler = Box<dyn Fn(TrayEvent) + Send>;

enum Request {
    Popup { entries: Vec<MenuEntry>, x: i32, y: i32, reply: Sender<Option<u32>> },
    Balloon { title: String, text: String },
}

struct State {
    icon: NOTIFYICONDATAW,
    taskbar_created: u32,
    menu: MenuProvider,
    on_event: TrayHandler,
    requests: Receiver<Request>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct Tray {
    window: isize,
    requests: Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// Shows the icon. `menu` builds the right-click menu each time it opens; `on_event` gets
    /// double clicks and the chosen menu ids. Both run on the tray thread.
    pub fn start(tooltip: &str, icon_path: Option<PathBuf>, menu: MenuProvider, on_event: TrayHandler) -> WinResult<Self> {
        let (requests, receiver) = channel();
        let (ready_tx, ready_rx) = channel::<WinResult<isize>>();
        let tooltip = tooltip.to_owned();
        let thread = std::thread::Builder::new().name("ShotFairy tray".into()).spawn(move || unsafe {
            let window = match create_window() {
                Some(window) => window,
                None => {
                    let _ = ready_tx.send(Err(WinError::InvalidOperation("The tray window was not created.".into())));
                    return;
                }
            };
            let mut icon: NOTIFYICONDATAW = std::mem::zeroed();
            icon.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            icon.hWnd = window;
            icon.uID = 1;
            icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            icon.uCallbackMessage = WM_TRAY;
            icon.hIcon = load_icon(icon_path.as_ref());
            copy_into(&mut icon.szTip, &tooltip);
            Shell_NotifyIconW(NIM_ADD, &icon);
            let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            STATE.with(|state| *state.borrow_mut() = Some(State { icon, taskbar_created, menu, on_event, requests: receiver }));
            let _ = ready_tx.send(Ok(window as isize));
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            STATE.with(|state| state.borrow_mut().take());
        })?;
        match ready_rx.recv() {
            Ok(Ok(window)) => Ok(Self { window, requests, thread: Some(thread) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(WinError::InvalidOperation("The tray thread did not start.".into())),
        }
    }

    /// A native popup menu at screen pixel (`x`, `y`); the receiver gets the chosen id.
    pub fn popup(&self, entries: Vec<MenuEntry>, x: i32, y: i32) -> Receiver<Option<u32>> {
        let (reply, answer) = channel();
        self.send(Request::Popup { entries, x, y, reply });
        answer
    }

    /// `NotifyIcon.ShowBalloonTip`
    pub fn balloon(&self, title: &str, text: &str) {
        self.send(Request::Balloon { title: title.to_owned(), text: text.to_owned() });
    }

    fn send(&self, request: Request) {
        if self.requests.send(request).is_ok() {
            unsafe { PostMessageW(self.window as HWND, WM_REQUEST, 0, 0) };
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn copy_into(target: &mut [u16], text: &str) {
    let room = target.len().saturating_sub(1);
    target.fill(0);
    for (slot, unit) in target.iter_mut().take(room).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

unsafe fn load_icon(path: Option<&PathBuf>) -> HICON {
    if let Some(path) = path {
        let name = wide(&path.to_string_lossy());
        let icon = LoadImageW(
            std::ptr::null_mut(),
            name.as_ptr(),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_LOADFROMFILE,
        );
        if !icon.is_null() {
            return icon;
        }
    }
    LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
}

unsafe fn create_window() -> Option<HWND> {
    let class = wide("ShotFairyTrayHost");
    let instance = GetModuleHandleW(std::ptr::null());
    let mut description: WNDCLASSW = std::mem::zeroed();
    description.lpfnWndProc = Some(procedure);
    description.hInstance = instance;
    description.lpszClassName = class.as_ptr();
    RegisterClassW(&description);
    let window = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("ShotFairy").as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        instance,
        std::ptr::null(),
    );
    (!window.is_null()).then_some(window)
}

/// Shows `entries` and returns the chosen id. Runs on the tray thread.
unsafe fn track(window: HWND, entries: &[MenuEntry], x: i32, y: i32) -> Option<u32> {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return None;
    }
    append(menu, entries);
    SetForegroundWindow(window);
    let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, 0, window, std::ptr::null());
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(menu);
    (chosen > 0).then_some(chosen as u32)
}

/// Appends `entries` to `menu`; a submenu is owned (and destroyed) by its parent.
unsafe fn append(menu: HMENU, entries: &[MenuEntry]) {
    for entry in entries {
        match entry {
            MenuEntry::Separator => {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            }
            MenuEntry::Item { id, text, checked, enabled, bold } => {
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !*enabled {
                    flags |= MF_GRAYED;
                }
                AppendMenuW(menu, flags, *id as usize, wide(text).as_ptr());
                if *bold {
                    SetMenuDefaultItem(menu, *id, 0);
                }
            }
            MenuEntry::Submenu { text, entries } => {
                let submenu = CreatePopupMenu();
                if !submenu.is_null() {
                    append(submenu, entries);
                    AppendMenuW(menu, MF_POPUP, submenu as usize, wide(text).as_ptr());
                }
            }
        }
    }
}

/// Takes what a handler needs out of the state so callbacks run without the borrow held.
fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn emit(event: TrayEvent) {
    // The handler only forwards to channels; it does not reach back into the tray state.
    STATE.with(|state| {
        if let Some(state) = state.borrow().as_ref() {
            (state.on_event)(event);
        }
    });
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TRAY => {
            match (lparam & 0xFFFF) as u32 {
                WM_LBUTTONDBLCLK => emit(TrayEvent::DoubleClick),
                WM_RBUTTONUP => {
                    let entries = STATE.with(|state| state.borrow().as_ref().map(|state| (state.menu)())).unwrap_or_default();
                    let mut point = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut point);
                    if let Some(id) = track(window, &entries, point.x, point.y) {
                        emit(TrayEvent::Command(id));
                    }
                }
                _ => {}
            }
            0
        }
        WM_REQUEST => {
            while let Some(Ok(request)) = with_state(|state| state.requests.try_recv()) {
                match request {
                    Request::Popup { entries, x, y, reply } => {
                        let _ = reply.send(track(window, &entries, x, y));
                    }
                    Request::Balloon { title, text } => {
                        with_state(|state| {
                            let mut icon = state.icon;
                            icon.uFlags = NIF_INFO;
                            icon.dwInfoFlags = NIIF_INFO;
                            icon.Anonymous.uTimeout = 2000;
                            copy_into(&mut icon.szInfoTitle, &title);
                            copy_into(&mut icon.szInfo, &text);
                            Shell_NotifyIconW(NIM_MODIFY, &icon);
                        });
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(window);
            0
        }
        WM_DESTROY => {
            with_state(|state| Shell_NotifyIconW(NIM_DELETE, &state.icon));
            PostQuitMessage(0);
            0
        }
        _ => {
            if with_state(|state| state.taskbar_created == message).unwrap_or(false) {
                with_state(|state| Shell_NotifyIconW(NIM_ADD, &state.icon));
                return 0;
            }
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
}
