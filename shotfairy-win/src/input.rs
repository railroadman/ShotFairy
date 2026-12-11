//! `WindowsInputInjector` + `WindowsPhysicalKeyState`

use std::time::{Duration, Instant};

use shotfairy_core::hotkeys::{HotkeyGesture, HotkeyModifiers};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
};

use crate::error::last_error;
use crate::{CancelToken, InputInjector, WinError, WinResult};

/// `IPhysicalKeyState`
pub trait PhysicalKeyState: Send + Sync {
    fn is_down(&self, virtual_key: u16) -> bool;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsPhysicalKeyState;

impl PhysicalKeyState for WindowsPhysicalKeyState {
    fn is_down(&self, virtual_key: u16) -> bool {
        unsafe { (GetAsyncKeyState(virtual_key as i32) as u16 & 0x8000) != 0 }
    }
}

const VK_CONTROL: u16 = 17;
const VK_SHIFT: u16 = 16;
const VK_MENU: u16 = 18;
const VK_LWIN: u16 = 91;
const VK_RWIN: u16 = 92;

pub struct WindowsInputInjector<K = WindowsPhysicalKeyState> {
    physical_keys: K,
    release_timeout: Duration,
}

impl WindowsInputInjector {
    pub fn new() -> Self {
        Self::with_keys(WindowsPhysicalKeyState, Duration::from_millis(750))
    }
}

impl Default for WindowsInputInjector {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: PhysicalKeyState> WindowsInputInjector<K> {
    pub fn with_keys(physical_keys: K, release_timeout: Duration) -> Self {
        assert!(!release_timeout.is_zero(), "releaseTimeout must be positive");
        Self { physical_keys, release_timeout }
    }

    fn wait_for_physical_release(&self, gesture_key: u16, cancel: &CancelToken) -> WinResult<()> {
        let mut watched = vec![VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN];
        if !watched.contains(&gesture_key) {
            watched.push(gesture_key);
        }
        let deadline = Instant::now() + self.release_timeout;
        while watched.iter().any(|&key| self.physical_keys.is_down(key)) {
            if Instant::now() >= deadline {
                return Err(WinError::PhysicalKeysStillHeld);
            }
            cancel.sleep(Duration::from_millis(10))?;
        }
        Ok(())
    }
}

pub fn modifier_keys(modifiers: HotkeyModifiers) -> Vec<u16> {
    let mut keys = Vec::with_capacity(4);
    if modifiers.contains(HotkeyModifiers::CONTROL) {
        keys.push(VK_CONTROL);
    }
    if modifiers.contains(HotkeyModifiers::SHIFT) {
        keys.push(VK_SHIFT);
    }
    if modifiers.contains(HotkeyModifiers::ALT) {
        keys.push(VK_MENU);
    }
    if modifiers.contains(HotkeyModifiers::WINDOWS) {
        keys.push(VK_LWIN);
    }
    keys
}

fn key_input(virtual_key: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: virtual_key, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 },
        },
    }
}

impl<K: PhysicalKeyState> InputInjector for WindowsInputInjector<K> {
    fn send_guarded(
        &self,
        gesture: HotkeyGesture,
        final_guard: &mut dyn FnMut(&CancelToken) -> bool,
        cancel: &CancelToken,
    ) -> WinResult<bool> {
        cancel.check()?;
        if gesture.contains_enter() {
            return Err(WinError::InvalidOperation("ShotFairy never injects Enter.".into()));
        }
        self.wait_for_physical_release(gesture.virtual_key, cancel)?;
        if !final_guard(cancel) {
            return Ok(false);
        }
        let modifiers = modifier_keys(gesture.modifiers);
        let mut inputs: Vec<INPUT> = Vec::with_capacity(modifiers.len() * 2 + 2);
        inputs.extend(modifiers.iter().map(|&key| key_input(key, false)));
        inputs.push(key_input(gesture.virtual_key, false));
        inputs.push(key_input(gesture.virtual_key, true));
        inputs.extend(modifiers.iter().rev().map(|&key| key_input(key, true)));
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(last_error(
                "Windows rejected part of the paste shortcut, possibly because the target has a higher integrity level.",
            ));
        }
        Ok(true)
    }
}
