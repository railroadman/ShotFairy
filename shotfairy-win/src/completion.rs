//! `CodexDesktopPasteCompletionService`: after the user's own Ctrl+V / Alt+V lands in Codex or
//! Claude, re-publish each remaining stage and dispatch its guarded paste shortcut.

use std::cell::Cell;
use std::path::PathBuf;
use std::time::Duration;

use shotfairy_core::hotkeys::HotkeyGesture;

use crate::types::*;
use crate::{CancelToken, ClipboardService, ForegroundTargetService, InputInjector, WinError, WinResult};

const DEFAULT_SETTLEMENT_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_IMAGE_SETTLEMENT_DELAY: Duration = Duration::from_millis(700);
const DEFAULT_ALT_V_IMAGE_SETTLEMENT_DELAY: Duration = Duration::from_millis(1200);

pub struct PasteCompletionService<C, F, I> {
    clipboard: C,
    foreground: F,
    input: I,
    settlement_delay: Duration,
    image_settlement_delay: Duration,
    alt_v_image_settlement_delay: Duration,
}

fn result(status: CodexPasteCompletionStatus, message: impl Into<String>, receipt: Option<ClipboardWriteReceipt>) -> CodexPasteCompletionResult {
    CodexPasteCompletionResult { status, message: message.into(), text_clipboard_receipt: receipt, error: None, images_dispatched: 0 }
}

fn with_images(mut value: CodexPasteCompletionResult, images_dispatched: usize) -> CodexPasteCompletionResult {
    value.images_dispatched = images_dispatched;
    value
}

fn guard_rejected(status: CodexPasteCompletionStatus, stage: &str, receipt: Option<ClipboardWriteReceipt>) -> CodexPasteCompletionResult {
    let text = if status == CodexPasteCompletionStatus::TargetLost { "Claude focus changed" } else { "The clipboard changed" };
    result(status, format!("{text} while the {stage} paste keys were being released."), receipt)
}

impl<C, F, I> PasteCompletionService<C, F, I>
where
    C: ClipboardService,
    F: ForegroundTargetService,
    I: InputInjector,
{
    pub fn new(clipboard: C, foreground: F, input: I) -> Self {
        Self::with_delays(clipboard, foreground, input, None, None, None)
    }

    pub fn with_delays(
        clipboard: C,
        foreground: F,
        input: I,
        settlement_delay: Option<Duration>,
        image_settlement_delay: Option<Duration>,
        alt_v_image_settlement_delay: Option<Duration>,
    ) -> Self {
        Self {
            clipboard,
            foreground,
            input,
            settlement_delay: settlement_delay.unwrap_or(DEFAULT_SETTLEMENT_DELAY),
            image_settlement_delay: image_settlement_delay.unwrap_or(DEFAULT_IMAGE_SETTLEMENT_DELAY),
            alt_v_image_settlement_delay: alt_v_image_settlement_delay.unwrap_or(DEFAULT_ALT_V_IMAGE_SETTLEMENT_DELAY),
        }
    }

    /// `CompleteAsync`: physical (not intercepted) Ctrl+V in Codex Desktop pasted the images; add the text.
    pub fn complete(
        &self,
        intent: &PasteIntentObserved,
        owned_package_receipt: ClipboardWriteReceipt,
        immutable_prompt_text: &str,
        cancel: &CancelToken,
    ) -> CodexPasteCompletionResult {
        let target = self.foreground.capture();
        if intent.gesture != HotkeyGesture::CTRL_V
            || intent.is_intercepted
            || !target.is_usable()
            || target.window_handle != intent.foreground_window_handle
            || target.process_id != intent.foreground_process_id
            || !self.foreground.matches(&target, &profiles::CODEX_DESKTOP)
        {
            return result(CodexPasteCompletionStatus::NotApplicable, "Paste completion applies only to a physical Ctrl+V in Codex Desktop.", None);
        }
        if intent.clipboard_sequence_number != owned_package_receipt.sequence_number {
            return result(CodexPasteCompletionStatus::StaleIntent, "The paste intent does not refer to ShotFairy's current package.", None);
        }
        if immutable_prompt_text.is_empty() {
            return result(CodexPasteCompletionStatus::CompletedUnverified, "The package has no prompt text; the images were pasted by the user.", None);
        }
        let text_receipt = Cell::new(None);
        let run = || -> WinResult<CodexPasteCompletionResult> {
            cancel.sleep(self.settlement_delay)?;
            if !self.clipboard.is_current(owned_package_receipt) {
                return Ok(result(CodexPasteCompletionStatus::ClipboardChanged, "The clipboard changed before the text paste.", None));
            }
            if !self.foreground.is_same(&target) {
                return Ok(result(CodexPasteCompletionStatus::TargetLost, "Codex focus changed before the text paste.", None));
            }
            let receipt = self.clipboard.set_text_guarded(immutable_prompt_text, owned_package_receipt.sequence_number)?;
            text_receipt.set(Some(receipt));
            let mut rejected = CodexPasteCompletionStatus::ClipboardChanged;
            if !self.send_guarded(HotkeyGesture::CTRL_V, &target, receipt, &mut rejected, cancel)? {
                let message = if rejected == CodexPasteCompletionStatus::TargetLost {
                    "Codex focus changed while the paste keys were being released."
                } else {
                    "The clipboard changed while the paste keys were being released."
                };
                return Ok(result(rejected, message, Some(receipt)));
            }
            Ok(result(
                CodexPasteCompletionStatus::CompletedUnverified,
                "Prompt text paste was dispatched to Codex; receiver acceptance was not observable.",
                Some(receipt),
            ))
        };
        match run() {
            Ok(value) => value,
            Err(error) => self.failure(error, cancel, "The guarded text paste was cancelled.", "The guarded text paste failed: ", text_receipt.get(), 0),
        }
    }

    /// `CompleteSequentialAsync`: an intercepted Ctrl+V / Alt+V; ShotFairy pastes every image, then the text.
    pub fn complete_sequential(
        &self,
        intent: &PasteIntentObserved,
        owned_package_receipt: ClipboardWriteReceipt,
        immutable_image_paths: &[PathBuf],
        immutable_prompt_text: &str,
        cancel: &CancelToken,
    ) -> CodexPasteCompletionResult {
        let target = self.foreground.capture();
        if !intent.is_intercepted
            || (intent.gesture != HotkeyGesture::CTRL_V && intent.gesture != HotkeyGesture::ALT_V)
            || !target.is_usable()
            || target.window_handle != intent.foreground_window_handle
            || target.process_id != intent.foreground_process_id
            || (intent.gesture == HotkeyGesture::ALT_V && self.foreground.matches(&target, &profiles::CODEX_DESKTOP))
        {
            return result(
                CodexPasteCompletionStatus::NotApplicable,
                "Intercepted paste completion applies only to a physical Ctrl+V or Alt+V, and to Alt+V never in Codex Desktop.",
                None,
            );
        }
        if intent.clipboard_sequence_number != owned_package_receipt.sequence_number {
            return result(CodexPasteCompletionStatus::StaleIntent, "The paste intent does not refer to ShotFairy's current package.", None);
        }
        if immutable_image_paths.is_empty() {
            return result(CodexPasteCompletionStatus::NothingToDispatch, "The package needs at least one image.", None);
        }
        let image_gesture = intent.gesture;
        let per_image_delay =
            if image_gesture == HotkeyGesture::ALT_V { self.alt_v_image_settlement_delay } else { self.image_settlement_delay };
        let current_receipt = Cell::new(None::<ClipboardWriteReceipt>);
        let text_receipt = Cell::new(None::<ClipboardWriteReceipt>);
        let images_dispatched = Cell::new(0usize);
        let count = immutable_image_paths.len();
        let run = || -> WinResult<CodexPasteCompletionResult> {
            let mut expected_sequence = owned_package_receipt.sequence_number;
            for (index, path) in immutable_image_paths.iter().enumerate() {
                let receipt = self.clipboard.set_png_guarded(path, expected_sequence)?;
                current_receipt.set(Some(receipt));
                expected_sequence = receipt.sequence_number;
                let mut rejected = CodexPasteCompletionStatus::ClipboardChanged;
                if !self.send_guarded(image_gesture, &target, receipt, &mut rejected, cancel)? {
                    return Ok(with_images(guard_rejected(rejected, &format!("image {}", index + 1), Some(receipt)), index));
                }
                images_dispatched.set(index + 1);
                cancel.sleep(per_image_delay)?;
                if !self.clipboard.is_current(receipt) {
                    return Ok(with_images(
                        result(CodexPasteCompletionStatus::ClipboardChanged, format!("The clipboard changed after image {} paste.", index + 1), Some(receipt)),
                        index + 1,
                    ));
                }
                let more_to_come = index != count - 1 || !immutable_prompt_text.is_empty();
                if more_to_come && !self.wait_for_target(&target, cancel)? {
                    let message = format!("Focus changed after image {} paste ({}).", index + 1, self.describe_focus_change(&target));
                    return Ok(with_images(result(CodexPasteCompletionStatus::TargetLost, message, Some(receipt)), index + 1));
                }
            }
            let last = current_receipt.get().expect("at least one image was published");
            if immutable_prompt_text.is_empty() {
                return Ok(result(
                    CodexPasteCompletionStatus::CompletedUnverified,
                    "Image paste shortcuts were dispatched in order; the package has no prompt text.",
                    Some(last),
                ));
            }
            let receipt = self.clipboard.set_text_guarded(immutable_prompt_text, last.sequence_number)?;
            text_receipt.set(Some(receipt));
            let mut rejected = CodexPasteCompletionStatus::ClipboardChanged;
            if !self.send_guarded(HotkeyGesture::CTRL_V, &target, receipt, &mut rejected, cancel)? {
                return Ok(with_images(guard_rejected(rejected, "text", Some(receipt)), images_dispatched.get()));
            }
            cancel.sleep(self.settlement_delay)?;
            Ok(result(
                CodexPasteCompletionStatus::CompletedUnverified,
                "Image and prompt paste shortcuts were dispatched in order; receiver acceptance was not observable.",
                Some(receipt),
            ))
        };
        match run() {
            Ok(value) => value,
            Err(error) => self.failure(
                error,
                cancel,
                "The guarded sequential paste was cancelled.",
                "The guarded sequential paste failed: ",
                text_receipt.get().or(current_receipt.get()),
                images_dispatched.get(),
            ),
        }
    }

    /// `CompleteClaudeAsync`
    pub fn complete_claude(
        &self,
        intent: &PasteIntentObserved,
        owned_package_receipt: ClipboardWriteReceipt,
        immutable_image_paths: &[PathBuf],
        immutable_prompt_text: &str,
        cancel: &CancelToken,
    ) -> CodexPasteCompletionResult {
        self.complete_sequential(intent, owned_package_receipt, immutable_image_paths, immutable_prompt_text, cancel)
    }

    fn failure(
        &self,
        error: WinError,
        cancel: &CancelToken,
        cancelled_message: &str,
        failed_prefix: &str,
        receipt: Option<ClipboardWriteReceipt>,
        images_dispatched: usize,
    ) -> CodexPasteCompletionResult {
        let (status, message) = match &error {
            WinError::ClipboardChanged => (CodexPasteCompletionStatus::ClipboardChanged, error.to_string()),
            WinError::Cancelled if cancel.is_cancelled() => (CodexPasteCompletionStatus::Cancelled, cancelled_message.to_owned()),
            _ => (CodexPasteCompletionStatus::Failed, format!("{failed_prefix}{error}")),
        };
        CodexPasteCompletionResult { status, message, text_clipboard_receipt: receipt, error: Some(error.to_string()), images_dispatched }
    }

    fn send_guarded(
        &self,
        gesture: HotkeyGesture,
        target: &TargetSnapshot,
        receipt: ClipboardWriteReceipt,
        rejected: &mut CodexPasteCompletionStatus,
        cancel: &CancelToken,
    ) -> WinResult<bool> {
        self.input.send_guarded(
            gesture,
            &mut |_| {
                if !self.clipboard.is_current(receipt) {
                    *rejected = CodexPasteCompletionStatus::ClipboardChanged;
                    return false;
                }
                if !self.foreground.is_same(target) {
                    *rejected = CodexPasteCompletionStatus::TargetLost;
                    return false;
                }
                true
            },
            cancel,
        )
    }

    fn wait_for_target(&self, target: &TargetSnapshot, cancel: &CancelToken) -> WinResult<bool> {
        let mut waited = 0;
        loop {
            if self.foreground.is_same(target) {
                return Ok(true);
            }
            if waited >= 1000 {
                return Ok(false);
            }
            cancel.sleep(Duration::from_millis(50))?;
            waited += 50;
        }
    }

    fn describe_focus_change(&self, expected: &TargetSnapshot) -> String {
        let now = self.foreground.capture();
        format!(
            "expected window={:X} focus={:X} process={}, now window={:X} focus={:X} process={}",
            expected.window_handle,
            expected.focused_control_handle,
            expected.process_name,
            now.window_handle,
            now.focused_control_handle,
            now.process_name
        )
    }
}
