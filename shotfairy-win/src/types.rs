//! Records and enums of ShotFairy.Windows.

use std::path::PathBuf;
use std::time::Duration;

use chrono::{DateTime, Utc};
use shotfairy_core::hotkeys::HotkeyGesture;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClipboardWriteReceipt {
    pub sequence_number: u32,
}

/// One clipboard format as captured: id, display name and raw `HGLOBAL` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardEntry {
    pub format: u32,
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardSnapshot {
    pub sequence_number: u32,
    pub entries: Vec<ClipboardEntry>,
    pub is_complete: bool,
}

impl ClipboardSnapshot {
    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    pub fn get(&self, name: &str) -> Option<&ClipboardEntry> {
        self.entries.iter().find(|entry| entry.name == name)
    }

    /// Text of `UnicodeText` or `Text`, decoded up to the terminating NUL.
    pub fn text(&self, name: &str) -> Option<String> {
        let entry = self.get(name)?;
        if name == "UnicodeText" {
            let units: Vec<u16> = entry
                .data
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .take_while(|&unit| unit != 0)
                .collect();
            Some(String::from_utf16_lossy(&units))
        } else {
            let bytes: Vec<u8> = entry.data.iter().copied().take_while(|&b| b != 0).collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TargetSnapshot {
    pub window_handle: isize,
    pub focused_control_handle: isize,
    pub process_id: u32,
    pub process_name: String,
    pub window_title: String,
}

impl TargetSnapshot {
    pub fn is_usable(&self) -> bool {
        self.window_handle != 0 && self.process_id != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteTransport {
    SingleClipboardPackage,
    StagedSequence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileVerification {
    Unverified,
    Experimental,
    Verified,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetProfile {
    pub id: &'static str,
    pub display_name: &'static str,
    pub transport: PasteTransport,
    pub image_paste_gesture: HotkeyGesture,
    pub text_paste_gesture: HotkeyGesture,
    pub allowed_process_names: &'static [&'static str],
    pub acceptance_timeout: Duration,
    pub unobservable_settlement_delay: Duration,
    pub verification: ProfileVerification,
    pub verified_version: Option<&'static str>,
    pub restore_clipboard_when_safe: bool,
}

impl TargetProfile {
    pub fn allows_process(&self, name: &str) -> bool {
        self.allowed_process_names.iter().any(|allowed| allowed.eq_ignore_ascii_case(name))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.display_name.trim().is_empty() {
            return Err("A target profile needs an id and display name.".into());
        }
        if self.image_paste_gesture.contains_enter() || self.text_paste_gesture.contains_enter() {
            return Err("Paste profiles must never contain Enter.".into());
        }
        if self.transport == PasteTransport::SingleClipboardPackage && self.image_paste_gesture != self.text_paste_gesture {
            return Err("A single clipboard package must use one shared paste gesture.".into());
        }
        if self.allowed_process_names.is_empty() {
            return Err("A target profile needs at least one allowed process name.".into());
        }
        if self.acceptance_timeout.is_zero() {
            return Err("Specified argument was out of the range of valid values. (Parameter 'AcceptanceTimeout')".into());
        }
        Ok(())
    }
}

/// `TargetProfiles`
pub mod profiles {
    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(8);
    const DELAY: Duration = Duration::from_millis(900);

    const fn profile(
        id: &'static str,
        display_name: &'static str,
        image: HotkeyGesture,
        text: HotkeyGesture,
        processes: &'static [&'static str],
    ) -> TargetProfile {
        TargetProfile {
            id,
            display_name,
            transport: PasteTransport::StagedSequence,
            image_paste_gesture: image,
            text_paste_gesture: text,
            allowed_process_names: processes,
            acceptance_timeout: TIMEOUT,
            unobservable_settlement_delay: DELAY,
            verification: ProfileVerification::Unverified,
            verified_version: None,
            restore_clipboard_when_safe: false,
        }
    }

    pub const CLAUDE_CODE_WINDOWS_TERMINAL: TargetProfile = profile(
        "claude-code-windows-terminal",
        "Claude Code · Windows Terminal (не проверено)",
        HotkeyGesture::ALT_V,
        HotkeyGesture::CTRL_SHIFT_V,
        &["WindowsTerminal"],
    );
    pub const CLAUDE_DESKTOP_CODE: TargetProfile = profile(
        "claude-desktop-code",
        "Claude Desktop · Code (не проверено)",
        HotkeyGesture::CTRL_V,
        HotkeyGesture::CTRL_V,
        &["Claude"],
    );
    pub const CLAUDE_CODE_VSCODE: TargetProfile = profile(
        "claude-code-vscode",
        "Claude Code · Visual Studio Code (не проверено)",
        HotkeyGesture::ALT_V,
        HotkeyGesture::CTRL_V,
        &["Code"],
    );
    pub const CODEX_DESKTOP: TargetProfile =
        profile("codex-desktop", "Codex Desktop (не проверено)", HotkeyGesture::CTRL_V, HotkeyGesture::CTRL_V, &["ChatGPT"]);
    pub const CODEX_TERMINAL: TargetProfile = profile(
        "codex-terminal",
        "Codex CLI · Windows Terminal (не проверено)",
        HotkeyGesture::CTRL_V,
        HotkeyGesture::CTRL_SHIFT_V,
        &["WindowsTerminal"],
    );
    pub const CODEX_VSCODE: TargetProfile = profile(
        "codex-vscode",
        "Codex CLI · Visual Studio Code (не проверено)",
        HotkeyGesture::CTRL_V,
        HotkeyGesture::CTRL_V,
        &["Code"],
    );

    /// `TargetProfiles.All` in menu order.
    pub fn all() -> [&'static TargetProfile; 6] {
        [&CLAUDE_CODE_WINDOWS_TERMINAL, &CLAUDE_CODE_VSCODE, &CLAUDE_DESKTOP_CODE, &CODEX_DESKTOP, &CODEX_TERMINAL, &CODEX_VSCODE]
    }

    pub fn find(id: &str) -> Option<&'static TargetProfile> {
        all().into_iter().find(|profile| profile.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedPastePackage {
    pub export_id: Uuid,
    pub image_paths: Vec<PathBuf>,
    pub prompt_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptanceOutcome {
    Accepted,
    NotObservable,
    TimedOut,
    TargetLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackageAcceptanceOutcome {
    pub images: AcceptanceOutcome,
    pub text: AcceptanceOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastePhase {
    Validating,
    PreparingClipboard,
    SendingImage,
    WaitingForImage,
    SendingText,
    WaitingForText,
    Completed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteProgress {
    pub phase: PastePhase,
    pub images_dispatched: usize,
    pub images_confirmed: usize,
    pub total_images: usize,
    pub text_dispatched: bool,
    pub text_confirmed: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteStatus {
    CompletedVerified,
    CompletedUnverified,
    InvalidPackage,
    TargetMismatch,
    TargetChanged,
    ClipboardChanged,
    AcceptanceTimedOut,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteResumeToken {
    pub export_id: Uuid,
    pub confirmed_image_count: usize,
    pub text_confirmed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PasteResult {
    pub status: PasteStatus,
    pub images_dispatched: usize,
    pub images_confirmed: usize,
    pub text_dispatched: bool,
    pub text_confirmed: bool,
    pub safe_resume_token: Option<PasteResumeToken>,
    pub message: String,
    pub error: Option<String>,
}

impl PasteResult {
    pub fn delivery_was_observed(&self) -> bool {
        self.status == PasteStatus::CompletedVerified
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteIntentObserved {
    pub gesture: HotkeyGesture,
    pub foreground_window_handle: isize,
    pub foreground_process_id: u32,
    pub clipboard_sequence_number: u32,
    pub observed_at_utc: DateTime<Utc>,
    pub is_intercepted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexPasteCompletionStatus {
    CompletedUnverified,
    NotApplicable,
    NothingToDispatch,
    StaleIntent,
    TargetLost,
    ClipboardChanged,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodexPasteCompletionResult {
    pub status: CodexPasteCompletionStatus,
    pub message: String,
    pub text_clipboard_receipt: Option<ClipboardWriteReceipt>,
    pub error: Option<String>,
    pub images_dispatched: usize,
}

impl CodexPasteCompletionResult {
    pub fn current_clipboard_receipt(&self) -> Option<ClipboardWriteReceipt> {
        self.text_clipboard_receipt
    }

    pub fn text_was_dispatched(&self) -> bool {
        self.status == CodexPasteCompletionStatus::CompletedUnverified
    }

    pub fn needs_republish(&self, package_is_still_current: bool) -> bool {
        self.text_clipboard_receipt.is_some() || !package_is_still_current
    }
}
