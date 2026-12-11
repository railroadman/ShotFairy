use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq)]
pub enum WinError {
    /// `ClipboardChangedException`
    #[error("The clipboard changed before ShotFairy could publish the next stage.")]
    ClipboardChanged,
    /// `PhysicalKeysStillHeldException`
    #[error("Paste shortcut keys or trigger modifiers are still physically held.")]
    PhysicalKeysStillHeld,
    #[error("The operation was canceled.")]
    Cancelled,
    #[error("{0}")]
    InvalidOperation(String),
    #[error("{message} (Win32 error {code})")]
    Win32 { code: u32, message: String },
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Image(String),
}

impl From<std::io::Error> for WinError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

pub type WinResult<T> = Result<T, WinError>;

#[cfg(windows)]
pub(crate) fn last_error(message: impl Into<String>) -> WinError {
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    WinError::Win32 { code, message: message.into() }
}
