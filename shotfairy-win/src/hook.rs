//! `WindowsPasteIntentObserver`: a `WH_KEYBOARD_LL` hook on its own message-loop thread that
//! reports physical Ctrl+V / Alt+V into other processes and can swallow the V key.

use std::sync::mpsc::channel;
use std::sync::Mutex;
use std::thread::JoinHandle;

use chrono::Utc;
use shotfairy_core::hotkeys::HotkeyGesture;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::error::last_error;
use crate::intent::{PasteIntentInterceptionState, PasteIntentKeyState};
use crate::types::PasteIntentObserved;
use crate::{WinError, WinResult};

const INJECTED_FLAG: u32 = 0x10;

pub type IntentHandler = Box<dyn Fn(PasteIntentObserved) + Send>;
pub type InterceptPredicate = Box<dyn Fn(&PasteIntentObserved) -> bool + Send>;

struct HookState {
    key_state: PasteIntentKeyState,
    interception: PasteIntentInterceptionState,
    on_intent: IntentHandler,
    should_intercept: Option<InterceptPredicate>,
}

static STATE: Mutex<Option<HookState>> = Mutex::new(None);

pub struct PasteIntentObserver {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl PasteIntentObserver {
    /// Installs the hook. `on_intent` runs inside the hook callback and must return quickly
    /// (forward to a channel); `should_intercept` decides whether ShotFairy takes over the paste.
    pub fn start(on_intent: IntentHandler, should_intercept: Option<InterceptPredicate>) -> WinResult<Self> {
        {
            let mut state = STATE.lock().unwrap_or_else(|poison| poison.into_inner());
            if state.is_some() {
                return Err(WinError::InvalidOperation("The paste-intent keyboard hook is already installed.".into()));
            }
            *state = Some(HookState {
                key_state: PasteIntentKeyState::default(),
                interception: PasteIntentInterceptionState::default(),
                on_intent,
                should_intercept,
            });
        }
        let (ready_tx, ready_rx) = channel::<WinResult<u32>>();
        let thread = std::thread::Builder::new().name("ShotFairy paste intent".into()).spawn(move || unsafe {
            let mut message: MSG = std::mem::zeroed();
            PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_procedure), GetModuleHandleW(std::ptr::null()), 0);
            if hook.is_null() {
                let _ = ready_tx.send(Err(last_error("Could not install the passive paste-intent keyboard hook.")));
                return;
            }
            let _ = ready_tx.send(Ok(GetCurrentThreadId()));
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {}
            UnhookWindowsHookEx(hook);
        });
        let thread = match thread {
            Ok(thread) => thread,
            Err(error) => {
                clear_state();
                return Err(error.into());
            }
        };
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self { thread_id, thread: Some(thread) }),
            Ok(Err(error)) => {
                let _ = thread.join();
                clear_state();
                Err(error)
            }
            Err(_) => {
                clear_state();
                Err(WinError::InvalidOperation("The paste-intent thread did not start.".into()))
            }
        }
    }
}

impl Drop for PasteIntentObserver {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        clear_state();
    }
}

fn clear_state() {
    *STATE.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
}

unsafe extern "system" fn hook_procedure(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let suppress = std::panic::catch_unwind(|| observe(code, message, data)).unwrap_or(false);
    if suppress {
        return 1;
    }
    CallNextHookEx(std::ptr::null_mut(), code, message, data)
}

unsafe fn observe(code: i32, message: WPARAM, data: LPARAM) -> bool {
    if code < 0 {
        return false;
    }
    let is_key_down = match message as u32 {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return false,
    };
    let input = &*(data as *const KBDLLHOOKSTRUCT);
    let is_injected = input.flags & INJECTED_FLAG != 0;
    let Ok(mut guard) = STATE.try_lock() else { return false };
    let Some(state) = guard.as_mut() else { return false };
    let gesture = state.key_state.observe(input.vkCode, is_key_down, is_injected);
    let mut intercept = false;
    let mut observed = None;
    if let Some(gesture) = gesture {
        let window = GetForegroundWindow();
        let mut process_id = 0u32;
        GetWindowThreadProcessId(window, &mut process_id);
        if !window.is_null() && process_id != 0 && process_id != GetCurrentProcessId() {
            let mut intent = PasteIntentObserved {
                gesture,
                foreground_window_handle: window as isize,
                foreground_process_id: process_id,
                clipboard_sequence_number: GetClipboardSequenceNumber(),
                observed_at_utc: Utc::now(),
                is_intercepted: false,
            };
            intercept = (gesture == HotkeyGesture::CTRL_V || gesture == HotkeyGesture::ALT_V)
                && state.should_intercept.as_ref().is_some_and(|predicate| predicate(&intent));
            intent.is_intercepted = intercept;
            observed = Some(intent);
        }
    }
    let suppress = state.interception.should_suppress(input.vkCode, is_key_down, is_injected, intercept);
    if let Some(intent) = observed {
        (state.on_intent)(intent);
    }
    suppress
}
