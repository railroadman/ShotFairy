//! ShotFairy Windows integration (port of ShotFairy.Windows): hotkeys, clipboard, input injection,
//! paste-intent observation and the paste coordinators. Platform-neutral logic lives in
//! `cancel`, `types`, `echo`, `intent`, `frame`, `coordinator` and `completion`; Win32 code in the rest.

pub mod cancel;
pub mod completion;
pub mod coordinator;
pub mod echo;
pub mod frame;
mod error;
pub mod intent;
pub mod types;

#[cfg(windows)]
pub mod capture;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod dialog;
#[cfg(windows)]
pub mod foreground;
#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod input;
#[cfg(windows)]
pub mod language;
#[cfg(windows)]
pub mod instance;
#[cfg(windows)]
pub mod sound;
#[cfg(windows)]
pub mod startup;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod window;

pub use cancel::CancelToken;
pub use error::{WinError, WinResult};

use types::{ClipboardSnapshot, ClipboardWriteReceipt, TargetProfile, TargetSnapshot};

/// `IClipboardService`
pub trait ClipboardService: Send + Sync {
    fn capture(&self) -> WinResult<ClipboardSnapshot>;
    fn set_package_guarded(&self, png_paths: &[std::path::PathBuf], text: &str, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt>;
    fn set_png_only_guarded(&self, png_path: &std::path::Path, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt>;
    fn set_png_guarded(&self, png_path: &std::path::Path, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt>;
    fn set_text_guarded(&self, text: &str, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt>;
    fn is_current(&self, receipt: ClipboardWriteReceipt) -> bool;
    fn restore_if_current(&self, snapshot: &ClipboardSnapshot, receipt: ClipboardWriteReceipt) -> WinResult<bool>;
}

/// `IForegroundTargetService`
pub trait ForegroundTargetService: Send + Sync {
    fn capture(&self) -> TargetSnapshot;
    fn is_same(&self, expected: &TargetSnapshot) -> bool {
        let now = self.capture();
        now.window_handle == expected.window_handle
            && now.focused_control_handle == expected.focused_control_handle
            && now.process_id == expected.process_id
    }
    fn matches(&self, target: &TargetSnapshot, profile: &TargetProfile) -> bool {
        profile.allows_process(&target.process_name)
    }
}

/// `IInputInjector` + `IGuardedInputInjector`
pub trait InputInjector: Send + Sync {
    fn send(&self, gesture: shotfairy_core::hotkeys::HotkeyGesture, cancel: &CancelToken) -> WinResult<()> {
        self.send_guarded(gesture, &mut |_| true, cancel).map(|_| ())
    }
    /// Sends the shortcut only if `final_guard` still agrees after the keys are released.
    fn send_guarded(
        &self,
        gesture: shotfairy_core::hotkeys::HotkeyGesture,
        final_guard: &mut dyn FnMut(&CancelToken) -> bool,
        cancel: &CancelToken,
    ) -> WinResult<bool>;
}
