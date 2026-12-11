//! `PasteCoordinator`: publishes the prepared export to the clipboard and dispatches the target
//! profile's paste gestures, stage by stage, without ever pressing Enter.

use std::path::Path;
use std::time::Duration;

use uuid::Uuid;

use crate::types::*;
use crate::{CancelToken, ClipboardService, ForegroundTargetService, InputInjector, WinError, WinResult};

const MSG_CLIPBOARD_CHANGED: &str =
    "Буфер обмена изменён другим приложением. Вставка остановлена без перезаписи новых данных.";
const MSG_TARGET_LOST_WHILE_WAITING: &str = "Активное окно или поле ввода изменилось во время ожидания.";

/// `IPasteAcceptanceObserver`
pub trait PasteAcceptanceObserver: Send + Sync {
    fn wait_for_package(&self, target: &TargetSnapshot, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<PackageAcceptanceOutcome>;
    fn wait_for_image(&self, target: &TargetSnapshot, image_index: usize, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome>;
    fn wait_for_text(&self, target: &TargetSnapshot, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome>;
}

/// `UnobservableAcceptanceObserver`: waits the settlement delay and only checks the target.
pub struct UnobservableAcceptanceObserver<F> {
    foreground: F,
}

impl<F: ForegroundTargetService> UnobservableAcceptanceObserver<F> {
    pub fn new(foreground: F) -> Self {
        Self { foreground }
    }

    fn wait(&self, target: &TargetSnapshot, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome> {
        cancel.sleep(profile.unobservable_settlement_delay)?;
        Ok(if self.foreground.is_same(target) { AcceptanceOutcome::NotObservable } else { AcceptanceOutcome::TargetLost })
    }
}

impl<F: ForegroundTargetService> PasteAcceptanceObserver for UnobservableAcceptanceObserver<F> {
    fn wait_for_package(&self, target: &TargetSnapshot, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<PackageAcceptanceOutcome> {
        let outcome = self.wait(target, profile, cancel)?;
        Ok(PackageAcceptanceOutcome { images: outcome, text: outcome })
    }

    fn wait_for_image(&self, target: &TargetSnapshot, _image_index: usize, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome> {
        self.wait(target, profile, cancel)
    }

    fn wait_for_text(&self, target: &TargetSnapshot, profile: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome> {
        self.wait(target, profile, cancel)
    }
}

struct OperationState {
    export_id: Uuid,
    images_dispatched: usize,
    images_confirmed: usize,
    safe_resume_prefix: usize,
    text_dispatched: bool,
    text_confirmed: bool,
    can_resume: bool,
}

impl OperationState {
    fn new(export_id: Uuid, resume: Option<&PasteResumeToken>) -> Self {
        let prefix = resume.map_or(0, |token| token.confirmed_image_count);
        Self {
            export_id,
            images_dispatched: prefix,
            images_confirmed: prefix,
            safe_resume_prefix: prefix,
            text_dispatched: false,
            text_confirmed: false,
            can_resume: true,
        }
    }

    fn result(&self, status: PasteStatus, message: &str, error: Option<String>) -> PasteResult {
        let safe_resume_token = (self.can_resume && self.safe_resume_prefix > 0 && !self.text_confirmed).then(|| PasteResumeToken {
            export_id: self.export_id,
            confirmed_image_count: self.safe_resume_prefix,
            text_confirmed: false,
        });
        PasteResult {
            status,
            images_dispatched: self.images_dispatched,
            images_confirmed: self.images_confirmed,
            text_dispatched: self.text_dispatched,
            text_confirmed: self.text_confirmed,
            safe_resume_token,
            message: message.to_owned(),
            error,
        }
    }

    fn progress(&self, phase: PastePhase, total: usize, message: String) -> PasteProgress {
        PasteProgress {
            phase,
            images_dispatched: self.images_dispatched,
            images_confirmed: self.images_confirmed,
            total_images: total,
            text_dispatched: self.text_dispatched,
            text_confirmed: self.text_confirmed,
            message,
        }
    }
}

pub type ProgressSink<'a> = Option<&'a dyn Fn(PasteProgress)>;

pub struct PasteCoordinator<C, F, I, O> {
    clipboard: C,
    foreground: F,
    input: I,
    observer: O,
}

impl<C, F, I, O> PasteCoordinator<C, F, I, O>
where
    C: ClipboardService,
    F: ForegroundTargetService,
    I: InputInjector,
    O: PasteAcceptanceObserver,
{
    pub fn new(clipboard: C, foreground: F, input: I, observer: O) -> Self {
        Self { clipboard, foreground, input, observer }
    }

    pub fn paste(
        &self,
        package: &PreparedPastePackage,
        profile: &TargetProfile,
        resume_token: Option<&PasteResumeToken>,
        progress: ProgressSink<'_>,
        cancel: &CancelToken,
    ) -> PasteResult {
        let mut state = OperationState::new(package.export_id, resume_token);
        match self.paste_inner(package, profile, resume_token, progress, cancel, &mut state) {
            Ok(result) => result,
            Err(WinError::ClipboardChanged) => state.result(PasteStatus::ClipboardChanged, MSG_CLIPBOARD_CHANGED, None),
            Err(WinError::Cancelled) => state.result(
                PasteStatus::Cancelled,
                "Вставка отменена. Проверьте черновик перед повтором; подготовленный экспорт сохранён.",
                None,
            ),
            Err(error) => state.result(
                PasteStatus::Failed,
                "Не удалось выполнить вставку. Проверьте черновик перед повтором; подготовленный экспорт сохранён.",
                Some(error.to_string()),
            ),
        }
    }

    fn paste_inner(
        &self,
        package: &PreparedPastePackage,
        profile: &TargetProfile,
        resume_token: Option<&PasteResumeToken>,
        progress: ProgressSink<'_>,
        cancel: &CancelToken,
        state: &mut OperationState,
    ) -> WinResult<PasteResult> {
        profile.validate().map_err(WinError::InvalidOperation)?;
        if let Some(message) = validate_package(package, resume_token) {
            return Ok(state.result(PasteStatus::InvalidPackage, message, None));
        }
        report(progress, state.progress(PastePhase::Validating, package.image_paths.len(), "Проверяем пакет, буфер обмена и активное поле.".into()));
        let target = self.foreground.capture();
        if !target.is_usable() || !self.foreground.matches(&target, profile) {
            return Ok(state.result(PasteStatus::TargetMismatch, "Активное окно не соответствует выбранному профилю.", None));
        }
        let original = self.clipboard.capture()?;
        if profile.transport == PasteTransport::SingleClipboardPackage {
            self.paste_single_package(package, profile, &target, &original, state, progress, cancel)
        } else {
            self.paste_staged(package, profile, &target, &original, state, progress, cancel)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paste_single_package(
        &self,
        package: &PreparedPastePackage,
        profile: &TargetProfile,
        target: &TargetSnapshot,
        original: &ClipboardSnapshot,
        state: &mut OperationState,
        progress: ProgressSink<'_>,
        cancel: &CancelToken,
    ) -> WinResult<PasteResult> {
        let total = package.image_paths.len();
        if let Some(result) = self.check_target(target, state) {
            return Ok(result);
        }
        report(progress, state.progress(PastePhase::PreparingClipboard, total, "Копируем отдельные PNG и текст в один буферный пакет.".into()));
        let receipt = self.clipboard.set_package_guarded(&package.image_paths, &package.prompt_text, original.sequence_number)?;
        if let Some(result) = self.check_after_write(target, receipt, state, cancel)? {
            return Ok(result);
        }
        let has_text = !package.prompt_text.is_empty();
        self.input.send(profile.image_paste_gesture, cancel)?;
        state.images_dispatched = total;
        state.text_dispatched = has_text;
        let outcome = with_timeout(profile.acceptance_timeout, cancel, |token| self.observer.wait_for_package(target, profile, token))?
            .unwrap_or(PackageAcceptanceOutcome { images: AcceptanceOutcome::TimedOut, text: AcceptanceOutcome::TimedOut });
        if outcome.images == AcceptanceOutcome::TargetLost || outcome.text == AcceptanceOutcome::TargetLost {
            return Ok(state.result(PasteStatus::TargetChanged, MSG_TARGET_LOST_WHILE_WAITING, None));
        }
        if outcome.images == AcceptanceOutcome::TimedOut || (has_text && outcome.text == AcceptanceOutcome::TimedOut) {
            return Ok(state.result(
                PasteStatus::AcceptanceTimedOut,
                "Получатель не подтвердил весь пакет вовремя. Проверьте черновик перед повтором.",
                None,
            ));
        }
        state.images_confirmed = if outcome.images == AcceptanceOutcome::Accepted { total } else { 0 };
        state.text_confirmed = has_text && outcome.text == AcceptanceOutcome::Accepted;
        state.can_resume = false;
        let verified = state.images_confirmed == total && (state.text_confirmed || !has_text);
        let result = if verified {
            state.result(PasteStatus::CompletedVerified, "Все отдельные вложения и текст подтверждены получателем. Запрос оставлен черновиком.", None)
        } else {
            state.result(
                PasteStatus::CompletedUnverified,
                "Комбинация вставки отправлена; весь пакет нельзя проверить автоматически. Проверьте черновик. Запрос не отправлен.",
                None,
            )
        };
        self.restore_when_safe(profile, original, receipt, &result)?;
        report(progress, state.progress(PastePhase::Completed, total, result.message.clone()));
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn paste_staged(
        &self,
        package: &PreparedPastePackage,
        profile: &TargetProfile,
        target: &TargetSnapshot,
        original: &ClipboardSnapshot,
        state: &mut OperationState,
        progress: ProgressSink<'_>,
        cancel: &CancelToken,
    ) -> WinResult<PasteResult> {
        let total = package.image_paths.len();
        let mut expected_sequence = original.sequence_number;
        let mut last_receipt = None;
        for index in state.safe_resume_prefix..total {
            if let Some(result) = self.check_target(target, state) {
                return Ok(result);
            }
            report(progress, state.progress(PastePhase::PreparingClipboard, total, format!("Готовим изображение {} из {}.", index + 1, total)));
            let receipt = self.clipboard.set_png_guarded(&package.image_paths[index], expected_sequence)?;
            last_receipt = Some(receipt);
            expected_sequence = receipt.sequence_number;
            if let Some(result) = self.check_after_write(target, receipt, state, cancel)? {
                return Ok(result);
            }
            report(progress, state.progress(PastePhase::SendingImage, total, format!("Вставляем изображение {} из {}.", index + 1, total)));
            self.input.send(profile.image_paste_gesture, cancel)?;
            state.images_dispatched += 1;
            report(progress, state.progress(PastePhase::WaitingForImage, total, "Ждём приёма вложения.".into()));
            let outcome = with_timeout(profile.acceptance_timeout, cancel, |token| self.observer.wait_for_image(target, index, profile, token))?
                .unwrap_or(AcceptanceOutcome::TimedOut);
            match outcome {
                AcceptanceOutcome::Accepted => {
                    state.images_confirmed += 1;
                    if state.can_resume && state.safe_resume_prefix == index {
                        state.safe_resume_prefix += 1;
                    }
                }
                AcceptanceOutcome::NotObservable => state.can_resume = false,
                other => return Ok(stop_for_acceptance(other, state)),
            }
            if let Some(result) = self.check_after_write(target, receipt, state, cancel)? {
                return Ok(result);
            }
        }
        let has_text = !package.prompt_text.is_empty();
        if has_text {
            if let Some(result) = self.check_target(target, state) {
                return Ok(result);
            }
            report(progress, state.progress(PastePhase::PreparingClipboard, total, "Готовим текст задания.".into()));
            let receipt = self.clipboard.set_text_guarded(&package.prompt_text, expected_sequence)?;
            last_receipt = Some(receipt);
            if let Some(result) = self.check_after_write(target, receipt, state, cancel)? {
                return Ok(result);
            }
            report(progress, state.progress(PastePhase::SendingText, total, "Вставляем текст задания без отправки.".into()));
            self.input.send(profile.text_paste_gesture, cancel)?;
            state.text_dispatched = true;
            let outcome = with_timeout(profile.acceptance_timeout, cancel, |token| self.observer.wait_for_text(target, profile, token))?
                .unwrap_or(AcceptanceOutcome::TimedOut);
            match outcome {
                AcceptanceOutcome::Accepted => state.text_confirmed = true,
                AcceptanceOutcome::NotObservable => state.can_resume = false,
                other => return Ok(stop_for_acceptance(other, state)),
            }
        }
        let verified = state.images_confirmed == total && (state.text_confirmed || !has_text);
        let result = if verified {
            state.result(PasteStatus::CompletedVerified, "Все изображения и текст подтверждены получателем. Запрос оставлен черновиком.", None)
        } else {
            state.result(
                PasteStatus::CompletedUnverified,
                "Все комбинации вставки отправлены; часть приёма нельзя проверить автоматически. Проверьте черновик. Запрос не отправлен.",
                None,
            )
        };
        if let Some(receipt) = last_receipt {
            self.restore_when_safe(profile, original, receipt, &result)?;
        }
        report(progress, state.progress(PastePhase::Completed, total, result.message.clone()));
        Ok(result)
    }

    fn check_target(&self, target: &TargetSnapshot, state: &OperationState) -> Option<PasteResult> {
        (!self.foreground.is_same(target))
            .then(|| state.result(PasteStatus::TargetChanged, "Активное окно или поле ввода изменилось. Вставка остановлена.", None))
    }

    fn check_after_write(
        &self,
        target: &TargetSnapshot,
        receipt: ClipboardWriteReceipt,
        state: &OperationState,
        cancel: &CancelToken,
    ) -> WinResult<Option<PasteResult>> {
        cancel.check()?;
        if let Some(result) = self.check_target(target, state) {
            return Ok(Some(result));
        }
        Ok((!self.clipboard.is_current(receipt)).then(|| state.result(PasteStatus::ClipboardChanged, MSG_CLIPBOARD_CHANGED, None)))
    }

    fn restore_when_safe(&self, profile: &TargetProfile, original: &ClipboardSnapshot, current: ClipboardWriteReceipt, result: &PasteResult) -> WinResult<()> {
        if profile.restore_clipboard_when_safe && result.status == PasteStatus::CompletedVerified {
            self.clipboard.restore_if_current(original, current)?;
        }
        Ok(())
    }
}

fn report(progress: ProgressSink<'_>, value: PasteProgress) {
    if let Some(sink) = progress {
        sink(value);
    }
}

fn stop_for_acceptance(outcome: AcceptanceOutcome, state: &OperationState) -> PasteResult {
    if outcome == AcceptanceOutcome::TimedOut {
        state.result(PasteStatus::AcceptanceTimedOut, "Получатель не подтвердил приём вовремя. Проверьте черновик перед повтором.", None)
    } else {
        state.result(PasteStatus::TargetChanged, MSG_TARGET_LOST_WHILE_WAITING, None)
    }
}

/// Runs `wait` under a child token with `timeout`; `Ok(None)` means the timeout (not the caller) cancelled it.
fn with_timeout<T>(timeout: Duration, cancel: &CancelToken, wait: impl FnOnce(&CancelToken) -> WinResult<T>) -> WinResult<Option<T>> {
    let token = cancel.with_timeout(timeout);
    match wait(&token) {
        Ok(value) => Ok(Some(value)),
        Err(WinError::Cancelled) if !cancel.is_cancelled() => Ok(None),
        Err(error) => Err(error),
    }
}

fn validate_package(package: &PreparedPastePackage, resume: Option<&PasteResumeToken>) -> Option<&'static str> {
    if package.export_id.is_nil() {
        return Some("У подготовленного пакета отсутствует export ID.");
    }
    if package.image_paths.is_empty() {
        return Some("В пакете нет изображений.");
    }
    let bad_path = |path: &Path| {
        !path.is_absolute()
            || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            || !path.is_file()
    };
    if package.image_paths.iter().any(|path| bad_path(path)) {
        return Some("Все изображения должны быть существующими PNG с абсолютными путями.");
    }
    if let Some(resume) = resume {
        if resume.export_id != package.export_id || resume.confirmed_image_count > package.image_paths.len() || resume.text_confirmed {
            return Some("Точка продолжения не относится к этому экспорту или уже завершена.");
        }
    }
    None
}
