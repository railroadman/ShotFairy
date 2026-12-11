//! The strip's model and package pipeline from `EdgeStackWindow`, run as an actor on one worker
//! thread. The original's `_workspaceMutationGate`, `_clipboardPublicationGate` and
//! `_pasteIntentTransition` all become "one job at a time"; the UI holds a snapshot of the
//! captures and sends jobs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use shotfairy_core::exporting::{self as sent, PreparedExport};
use shotfairy_core::hotkeys::HotkeyGesture;
use shotfairy_core::models::{CaptureKind, ShotFairySession};
use shotfairy_infra::history::{RemoveOutcome, SeriesEntry};
use shotfairy_infra::{InfraError, InfraResult};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::RgbaImage;
use shotfairy_win::clipboard::WindowsClipboardService;
use shotfairy_win::completion::PasteCompletionService;
use shotfairy_win::foreground::WindowsForegroundTargetService;
use shotfairy_win::input::WindowsInputInjector;
use shotfairy_win::types::{
    profiles, ClipboardSnapshot, ClipboardWriteReceipt, CodexPasteCompletionStatus, PasteIntentObserved,
};
use shotfairy_win::{CancelToken, ClipboardService, ForegroundTargetService, WinError};
use uuid::Uuid;

use crate::capture::Capture;
use crate::i18n::{self, text};
use crate::package::{self, free_name, PublishedPackage, RemovedCaptures, SavePackageChoice};
use crate::sound::Sound;
use crate::theme::render_accent;
use crate::trace;
use crate::workspace::{load_bitmap, SessionWorkspace};

/// `SentCaptureRules` limits of the strip.
pub const MAX_CAPTURES: usize = 26;
pub const SOFT_LIMIT: usize = 20;

pub const TOAST_LIFETIME: Duration = Duration::from_secs(5);
pub const APPLIED_NOTICE_LIFETIME: Duration = Duration::from_secs(12);
const RECEIVER_ECHO_WATCH_WINDOW: Duration = Duration::from_secs(6);
const RECEIVER_ECHO_POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastAction {
    RestoreRemoved,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub action: Option<(String, ToastAction)>,
    pub lifetime: Duration,
    pub emphasized: bool,
}

impl Toast {
    pub fn plain(text: String) -> Self {
        Self { text, action: None, lifetime: TOAST_LIFETIME, emphasized: false }
    }
}

/// What a finished UI-initiated job asks the strip to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finished {
    /// The strip was hidden for a capture: show it again and clear `busy`.
    ShowStack,
    /// The session was discarded (or kept) for exit: close the app.
    ExitReady,
    /// The unclosed session was restored at startup.
    Restored { after_crash: bool },
}

pub enum HistoryEvent {
    List { entries: Vec<SeriesEntry>, current: Uuid },
    Series { session: ShotFairySession, captures: Vec<Capture> },
    Removed { id: Uuid },
    Error(String),
}

pub enum UiEvent {
    Captures { captures: Vec<Capture>, pending: usize, removed: usize },
    Toast(Toast),
    HideToast,
    Status { text: String, error: bool },
    Sound(Sound),
    Notify(String),
    ScrollToEnd,
    Finished(Finished),
    History(HistoryEvent),
}

/// What the paste-intent hook needs to decide synchronously (`WindowsPasteIntentObserver`'s predicate).
#[derive(Default)]
struct PasteGate {
    published: Option<PublishedPackage>,
    owned_sequence: Option<u32>,
    resetting: bool,
}

type Job = Box<dyn FnOnce(&mut Engine) + Send>;

#[derive(Clone)]
pub struct EngineHandle {
    jobs: Sender<Job>,
    idle: Arc<AtomicBool>,
    gate: Arc<Mutex<PasteGate>>,
    echo_generation: Arc<AtomicU64>,
}

impl EngineHandle {
    pub fn run(&self, job: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// The hook predicate: intercept Ctrl+V / Alt+V only for our own package in a matching window.
    pub fn should_intercept(&self, intent: &PasteIntentObserved) -> bool {
        let gate = self.gate.lock().unwrap_or_else(|poison| poison.into_inner());
        let idle = self.idle.load(Ordering::SeqCst);
        if gate.resetting
            || !idle
            || !PublishedPackage::is_own_paste(gate.published.as_ref(), gate.owned_sequence, intent.clipboard_sequence_number)
        {
            trace::write(&format!(
                "PasteIntent predicate: state not ready (resetting={}, idle={idle}, ownedSeq={:?}, intentSeq={}, published={}, gesture={:?})",
                gate.resetting,
                gate.owned_sequence,
                intent.clipboard_sequence_number,
                gate.published.is_some(),
                intent.gesture
            ));
            return false;
        }
        if intent.gesture != HotkeyGesture::CTRL_V && intent.gesture != HotkeyGesture::ALT_V {
            trace::write(&format!("PasteIntent predicate: gesture {:?} not intercepted", intent.gesture));
            return false;
        }
        let foreground = WindowsForegroundTargetService;
        let target = foreground.capture();
        if !target.is_usable() || target.window_handle != intent.foreground_window_handle || target.process_id != intent.foreground_process_id {
            trace::write(&format!(
                "PasteIntent predicate: target mismatch (usable={}, process={}, hwnd={} vs {}, pid={} vs {})",
                target.is_usable(),
                target.process_name,
                target.window_handle,
                intent.foreground_window_handle,
                target.process_id,
                intent.foreground_process_id
            ));
            return false;
        }
        let published = gate.published.as_ref().expect("checked by is_own_paste");
        let is_codex = foreground.matches(&target, &profiles::CODEX_DESKTOP);
        let intercept = published.intercepts_paste_into(is_codex, intent.gesture);
        trace::write(&format!(
            "PasteIntent predicate: intercept={intercept}, gesture={:?}, process={}, title={}, seq={}, hasText={}",
            intent.gesture,
            target.process_name,
            target.window_title,
            intent.clipboard_sequence_number,
            !published.prompt.is_empty()
        ));
        intercept
    }

    /// `OnPasteIntentObserved`: the receipt and package are taken at the moment of the paste.
    pub fn paste_intent_observed(&self, intent: PasteIntentObserved) {
        let (receipt_at_intent, published_at_intent, resetting) = {
            let gate = self.gate.lock().unwrap_or_else(|poison| poison.into_inner());
            (gate.owned_sequence, gate.published.clone(), gate.resetting)
        };
        trace::write(&format!(
            "PasteIntent observed: gesture={:?}, intercepted={}, seq={}, ownedSeq={:?}, pid={}",
            intent.gesture, intent.is_intercepted, intent.clipboard_sequence_number, receipt_at_intent, intent.foreground_process_id
        ));
        let Some(receipt) = receipt_at_intent.filter(|&sequence| sequence == intent.clipboard_sequence_number) else {
            self.run(|engine| engine.log_clipboard_diagnostics());
            return;
        };
        let Some(published) = published_at_intent else {
            self.run(|engine| engine.status(&text("Не удалось подтвердить содержимое текущего пакета. Сессия сохранена."), true));
            return;
        };
        if resetting || !self.idle.load(Ordering::SeqCst) {
            return;
        }
        let receipt = ClipboardWriteReceipt { sequence_number: receipt };
        self.run(move |engine| engine.complete_paste_intent(intent, receipt, published));
    }
}

struct EchoWatch {
    published: PublishedPackage,
    generation: u64,
    deadline: Instant,
    extended: bool,
}

type Completion = PasteCompletionService<WindowsClipboardService, WindowsForegroundTargetService, WindowsInputInjector>;

pub struct Engine {
    pub workspace: SessionWorkspace,
    pub settings: HotkeySettings,
    pub settings_path: PathBuf,
    pub profile_id: Option<String>,
    captures: Vec<Capture>,
    removed: RemovedCaptures,
    legacy_global_note: String,
    prepared: Option<PreparedExport>,
    published: Option<PublishedPackage>,
    owned_receipt: Option<ClipboardWriteReceipt>,
    owned_single: bool,
    soft_limit_warned: bool,
    resetting: bool,
    echo: Option<EchoWatch>,
    clipboard: WindowsClipboardService,
    completion: Completion,
    events: Sender<UiEvent>,
    ctx: egui::Context,
    handle: EngineHandle,
}

/// Starts the worker; the receiver feeds the UI.
pub fn start(
    workspace: SessionWorkspace,
    settings: HotkeySettings,
    settings_path: PathBuf,
    ctx: egui::Context,
) -> (EngineHandle, Receiver<UiEvent>) {
    let (jobs, job_receiver) = channel::<Job>();
    let (events, event_receiver) = channel();
    let handle = EngineHandle {
        jobs,
        idle: Arc::new(AtomicBool::new(true)),
        gate: Arc::new(Mutex::new(PasteGate::default())),
        echo_generation: Arc::new(AtomicU64::new(0)),
    };
    let mut engine = Engine {
        workspace,
        settings,
        settings_path,
        profile_id: profiles::all().get(3).map(|p| p.id.to_owned()),
        captures: Vec::new(),
        removed: RemovedCaptures::default(),
        legacy_global_note: String::new(),
        prepared: None,
        published: None,
        owned_receipt: None,
        owned_single: false,
        soft_limit_warned: false,
        resetting: false,
        echo: None,
        clipboard: WindowsClipboardService::default(),
        completion: PasteCompletionService::new(WindowsClipboardService::default(), WindowsForegroundTargetService, WindowsInputInjector::new()),
        events,
        ctx,
        handle: handle.clone(),
    };
    let idle = handle.idle.clone();
    std::thread::Builder::new()
        .name("ShotFairy engine".into())
        .spawn(move || {
            while let Ok(job) = job_receiver.recv() {
                idle.store(false, Ordering::SeqCst);
                job(&mut engine);
                engine.sync_gate();
                idle.store(true, Ordering::SeqCst);
                engine.ctx.request_repaint();
            }
        })
        .expect("engine thread");
    (handle, event_receiver)
}

impl Engine {
    // ---- plumbing ----

    fn emit(&self, event: UiEvent) {
        let _ = self.events.send(event);
        self.ctx.request_repaint();
    }

    pub fn status(&self, message: &str, error: bool) {
        if error {
            trace::write(message);
        }
        self.emit(UiEvent::Status { text: message.to_owned(), error });
    }

    pub fn toast(&self, message: String) {
        self.emit(UiEvent::Toast(Toast::plain(message)));
    }

    pub fn finish(&self, finished: Finished) {
        self.emit(UiEvent::Finished(finished));
    }

    fn sound(&self, sound: Sound) {
        self.emit(UiEvent::Sound(sound));
    }

    /// `Notify`: a tray balloon when notifications are on.
    fn notify(&self, message: &str) {
        if self.settings.show_notifications {
            self.emit(UiEvent::Notify(text(message)));
        }
    }

    fn sync_gate(&self) {
        let mut gate = self.handle.gate.lock().unwrap_or_else(|poison| poison.into_inner());
        gate.published = self.published.clone();
        gate.owned_sequence = self.owned_receipt.map(|r| r.sequence_number);
        gate.resetting = self.resetting;
    }

    fn pending(&self) -> Vec<Capture> {
        sent::for_package(&self.captures, |c| c.is_sent)
    }

    fn index_of(&self, id: Uuid) -> Option<usize> {
        self.captures.iter().position(|c| c.id == id)
    }

    /// `Renumber` + `RecalculateCoveredBelow`, then a fresh snapshot for the UI.
    fn renumber(&mut self) {
        let flags: Vec<bool> = self.captures.iter().map(|c| c.is_sent).collect();
        for (capture, label) in self.captures.iter_mut().zip(sent::strip_labels(&flags)) {
            if let Some(label) = label {
                capture.display_label = label;
            }
        }
        let count = self.captures.len();
        for (index, capture) in self.captures.iter_mut().enumerate() {
            capture.is_covered_below = index + 1 < count;
        }
        self.emit(UiEvent::Captures { captures: self.captures.clone(), pending: self.pending().len(), removed: self.removed.len() });
    }

    fn invalidate_prepared(&mut self) {
        self.set_prepared(None);
    }

    fn set_prepared(&mut self, prepared: Option<PreparedExport>) {
        self.prepared = prepared;
        self.pin_export_directories();
    }

    fn set_published(&mut self, published: Option<PublishedPackage>) {
        self.published = published;
        self.pin_export_directories();
        self.sync_gate();
    }

    fn pin_export_directories(&mut self) {
        self.workspace.pinned_export_directories = [
            self.published.as_ref().map(|p| p.export_directory.clone()),
            self.prepared.as_ref().map(|p| p.root_directory.clone()),
        ]
        .into_iter()
        .flatten()
        .collect();
    }

    fn published_from(export: &PreparedExport) -> PublishedPackage {
        PublishedPackage {
            paths: export.image_paths_in_order(),
            prompt: export.manifest.prompt_text.clone(),
            capture_ids: export.manifest.images.iter().map(|image| image.capture_id).collect(),
            export_directory: export.root_directory.clone(),
            note_count: export.manifest.note_count,
            is_single_capture: false,
        }
    }

    fn prepare_pending(&mut self) -> Result<PreparedExport, String> {
        let pending = self.pending();
        self.workspace
            .prepare(&self.captures, Some(&pending), "", self.profile_id.as_deref())
            .map_err(|error| error.to_string())
    }

    /// `StripIsFull`: shows the limit toast when `adding` more would not fit.
    pub fn strip_is_full(&self, adding: usize) -> bool {
        if self.captures.len() + adding <= MAX_CAPTURES {
            return false;
        }
        self.toast(i18n::format(&text("В ленте максимум {0} снимков. Отправьте или удалите лишние"), &[&MAX_CAPTURES.to_string()]));
        true
    }

    /// `NoteStripGrowth`
    fn note_strip_growth(&mut self) {
        if self.captures.len() <= SOFT_LIMIT {
            self.soft_limit_warned = false;
        } else if !self.soft_limit_warned {
            self.soft_limit_warned = true;
            self.toast(i18n::format(&text("Чаты обычно принимают до {0} картинок за раз"), &[&SOFT_LIMIT.to_string()]));
        }
    }

    fn render_for_file(&self, capture: &Capture) -> RgbaImage {
        if capture.marks.is_empty() {
            return (*capture.image).clone();
        }
        let pixmap = shotfairy_render::canvas::render_annotated(&capture.image, &capture.marks, render_accent(&self.settings.accent_id));
        RgbaImage::from_pixmap(&pixmap)
    }

    // ---- startup and settings ----

    /// `RestoreUnclosedSessionAsync`
    pub fn restore(&mut self) {
        let sink = |message: &str| trace::write(message);
        let restored = self.workspace.restore_unclosed_session(Some(&sink));
        let after_crash = !restored.is_empty();
        if after_crash {
            self.captures = restored;
            self.legacy_global_note = self.workspace.restored_global_note.clone();
            if let Some(profile) = self.workspace.restored_profile_id.as_deref().and_then(profiles::find) {
                self.profile_id = Some(profile.id.to_owned());
            }
        }
        self.renumber();
        trace::write(&format!("EdgeStack.Loaded completed with {} captures", self.captures.len()));
        self.finish(Finished::Restored { after_crash });
    }

    pub fn set_settings(&mut self, settings: HotkeySettings) {
        self.workspace.accent = render_accent(&settings.accent_id);
        self.settings = settings;
        self.invalidate_prepared();
    }

    /// `SelectProfile` outside loading: invalidate, then the debounced save + refresh.
    pub fn select_profile(&mut self, profile_id: String) {
        self.profile_id = Some(profile_id);
        self.invalidate_prepared();
        self.save_core();
        self.refresh_owned_clipboard_core(true);
    }

    // ---- saving ----

    fn save_core(&mut self) -> bool {
        match self.workspace.save(&self.captures, &self.legacy_global_note, self.profile_id.as_deref()) {
            Ok(()) => true,
            Err(error) => {
                self.status(&format!("{}: {error}", text("Не удалось сохранить")), true);
                false
            }
        }
    }

    pub fn save(&mut self) -> bool {
        self.save_core()
    }

    /// `AutoSaveCaptureAsync`
    fn auto_save_capture(&self, capture: &Capture) {
        if !self.settings.auto_save_captures {
            return;
        }
        let image = self.render_for_file(capture);
        let path = package::new_image_path(&self.settings);
        match package::write_image(&image, &path, &self.settings.save_format, self.settings.jpeg_quality, false) {
            Ok(()) => self.notify("Снимок сохранён"),
            Err(error) => self.status(&format!("{}: {error}", text("Автосохранение не выполнено")), true),
        }
    }

    // ---- adding captures ----

    /// The common tail of `CaptureLoopAsync` and `CaptureFullscreenAsync` for one new capture.
    /// Returns whether the package reached the clipboard.
    pub fn add_new_capture(&mut self, capture: Capture) -> bool {
        self.captures.push(capture.clone());
        self.renumber();
        self.note_strip_growth();
        self.invalidate_prepared();
        self.sound(Sound::Capture);
        let copied = self.save_and_copy_committed_package();
        self.auto_save_capture(&capture);
        copied
    }

    /// `CaptureFullscreenAsync` after the strip was hidden.
    pub fn capture_fullscreen(&mut self) {
        std::thread::sleep(Duration::from_millis(120));
        let result = shotfairy_win::capture::capture_desktop_frame(self.settings.capture_cursor)
            .map_err(|error| error.to_string())
            .and_then(|frame| {
                let image = Arc::new(RgbaImage::from_bgra(frame.width, frame.height, &frame.bgra));
                self.workspace.add_image(image).map_err(|error| error.to_string())
            });
        match result {
            Ok(mut capture) => {
                capture.kind = CaptureKind::Fullscreen;
                capture.set_monitor_count(shotfairy_win::capture::monitors().len() as i32);
                self.add_new_capture(capture);
            }
            Err(error) => self.status(&format!("{}: {error}", text("Не удалось снять экран")), true),
        }
        self.finish(Finished::ShowStack);
    }

    /// `ImportFileAsync` after the file dialog.
    pub fn import_files(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.strip_is_full(1) {
            return;
        }
        let room = MAX_CAPTURES - self.captures.len();
        let truncated = paths.len() > room;
        let mut imported = 0;
        let mut failures = Vec::new();
        for path in paths.iter().take(room) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let added = load_bitmap(path)
                .and_then(|image| self.workspace.add_image(Arc::new(image)).map_err(|error| error.to_string()));
            match added {
                Ok(mut capture) => {
                    capture.kind = CaptureKind::Import;
                    capture.title = name;
                    self.captures.push(capture);
                    imported += 1;
                }
                Err(error) => failures.push(format!("{name}: {error}")),
            }
        }
        self.renumber();
        self.note_strip_growth();
        self.invalidate_prepared();
        let saved = self.save_core();
        if imported > 0 {
            self.refresh_owned_clipboard_core(true);
        }
        if !failures.is_empty() {
            self.status(&format!("{}: {}", text("Не удалось добавить"), failures.join("; ")), true);
        } else if truncated {
            self.toast(i18n::format(&text("В ленте максимум {0} снимков. Отправьте или удалите лишние"), &[&MAX_CAPTURES.to_string()]));
        } else if saved {
            self.toast(i18n::format(&text("Добавлено снимков: {0}"), &[&imported.to_string()]));
        }
        if imported > 0 {
            self.emit(UiEvent::ScrollToEnd);
        }
    }

    /// `ImportClipboardAsync`
    pub fn import_clipboard(&mut self) {
        if self.strip_is_full(1) {
            return;
        }
        let image = self.clipboard.capture().ok().and_then(|snapshot| clipboard_image(&snapshot));
        let Some(image) = image else {
            self.status(&text("В буфере нет изображения."), true);
            return;
        };
        match self.workspace.add_image(Arc::new(image)) {
            Ok(capture) => {
                self.captures.push(capture);
                self.renumber();
                self.note_strip_growth();
                self.invalidate_prepared();
                let saved = self.save_core();
                self.refresh_owned_clipboard_core(true);
                if saved {
                    self.toast(text("Изображение добавлено."));
                }
                self.emit(UiEvent::ScrollToEnd);
            }
            Err(error) => self.status(&format!("{}: {error}", text("Не удалось выполнить действие")), true),
        }
    }

    // ---- editing the strip ----

    /// `RemoveCapture`
    pub fn remove(&mut self, id: Uuid) {
        let Some(index) = self.index_of(id) else { return };
        let capture = self.captures.remove(index);
        self.removed.push(&capture, index);
        self.renumber();
        self.invalidate_prepared();
        self.save_core();
        self.emit(UiEvent::Toast(Toast {
            text: text("Снимок удалён"),
            action: Some((text("Отменить"), ToastAction::RestoreRemoved)),
            lifetime: TOAST_LIFETIME,
            emphasized: false,
        }));
        self.refresh_owned_clipboard_core(true);
    }

    /// `RestoreRemoved`
    pub fn restore_removed(&mut self) {
        if self.removed.is_empty() || self.strip_is_full(1) {
            return;
        }
        let directory = self.workspace.session_directory();
        let popped = self.removed.pop(|path| load_bitmap(&directory.join(path)).ok().map(Arc::new));
        let Some((capture, index)) = popped else {
            self.renumber();
            self.status(&format!("{}: {}", text("Не удалось вернуть снимок"), text("Формат не поддерживается системой")), true);
            return;
        };
        self.captures.insert(index.min(self.captures.len()), capture);
        self.renumber();
        self.note_strip_growth();
        self.invalidate_prepared();
        if self.save_core() {
            self.toast(text("Снимок восстановлен."));
        }
        self.refresh_owned_clipboard_core(true);
    }

    /// `OnCaptureListDrop`: `Captures.Move(from, to)`.
    pub fn reorder(&mut self, moved: Uuid, onto: Uuid) {
        let (Some(from), Some(to)) = (self.index_of(moved), self.index_of(onto)) else { return };
        if from == to {
            return;
        }
        let capture = self.captures.remove(from);
        self.captures.insert(to, capture);
        self.renumber();
        self.invalidate_prepared();
        if self.save_core() {
            self.toast(text("Порядок снимков изменён."));
        }
        self.refresh_owned_clipboard_core(true);
    }

    /// The editor closed over an existing capture (`OnOpenCaptureClick`).
    pub fn replace(&mut self, capture: Capture) -> bool {
        let Some(index) = self.index_of(capture.id) else { return false };
        self.captures[index] = capture;
        self.renumber();
        self.invalidate_prepared();
        self.save_and_copy_committed_package()
    }

    pub fn pending_count(&self) -> usize {
        self.pending().len()
    }

    // ---- clipboard publication ----

    /// `SaveAndCopyCommittedPackageAsync`
    pub fn save_and_copy_committed_package(&mut self) -> bool {
        self.cancel_receiver_echo_watch();
        if self.pending().is_empty() {
            self.save_core();
            self.set_prepared(None);
            self.owned_receipt = None;
            self.owned_single = false;
            self.set_published(None);
            self.status("", false);
            return true;
        }
        let result = self.prepare_pending().and_then(|prepared| {
            let snapshot = self.clipboard.capture().map_err(|e| e.to_string())?;
            let receipt = self
                .clipboard
                .set_package_guarded(&prepared.image_paths_in_order(), &prepared.manifest.prompt_text, snapshot.sequence_number)
                .map_err(|e| e.to_string())?;
            Ok((prepared, receipt))
        });
        match result {
            Ok((prepared, receipt)) => {
                self.owned_receipt = Some(receipt);
                self.owned_single = false;
                self.set_published(Some(Self::published_from(&prepared)));
                self.set_prepared(Some(prepared));
                self.notify("Снимки скопированы");
                self.status("", false);
                true
            }
            Err(error) => {
                self.save_core();
                self.status(
                    &format!("{}: {error}. {}", text("Снимок сохранён, но буфер не обновлён"), text("Повторите копирование через меню.")),
                    true,
                );
                false
            }
        }
    }

    /// `CopySingleCaptureAsync`
    pub fn copy_single(&mut self, id: Uuid) -> bool {
        self.cancel_receiver_echo_watch();
        let Some(capture) = self.index_of(id).map(|i| self.captures[i].clone()) else { return false };
        let label = capture.display_label.clone();
        let result = self.workspace.export_single(&capture, Some(&label)).map_err(|e| e.to_string()).and_then(|export| {
            let snapshot = self.clipboard.capture().map_err(|e| e.to_string())?;
            let receipt = self
                .clipboard
                .set_package_guarded(&export.image_paths_in_order(), &export.manifest.prompt_text, snapshot.sequence_number)
                .map_err(|e| e.to_string())?;
            Ok((export, receipt))
        });
        match result {
            Ok((export, receipt)) => {
                self.owned_receipt = Some(receipt);
                self.owned_single = true;
                let mut published = Self::published_from(&export);
                published.is_single_capture = true;
                self.set_published(Some(published));
                self.sound(Sound::Copied);
                self.toast(i18n::format(&text("Снимок {0} скопирован"), &[&label]));
                true
            }
            Err(error) => {
                self.status(&format!("{}: {error}", text("Не удалось скопировать снимок")), true);
                false
            }
        }
    }

    /// `SaveSingleCaptureAsAsync` after the save dialog.
    pub fn save_single_as(&mut self, id: Uuid, path: PathBuf) {
        let Some(capture) = self.index_of(id).map(|i| self.captures[i].clone()) else { return };
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let result = match extension.as_str() {
            "png" | "jpg" | "jpeg" => {
                let format = if extension == "png" { "png" } else { "jpeg" };
                package::write_image(&self.render_for_file(&capture), &path, format, self.settings.jpeg_quality, true)
                    .map_err(|error| error.to_string())
            }
            _ => Err(text("Выберите PNG или JPEG.")),
        };
        match result {
            Ok(()) => self.notify("Снимок сохранён"),
            Err(error) => self.status(&format!("{}: {error}", text("Не удалось сохранить")), true),
        }
    }

    /// `CopyPackageAsync`: every capture, sent ones included.
    pub fn copy_package(&mut self) {
        if self.captures.is_empty() {
            self.status(&text("Сначала сделайте снимок."), true);
            return;
        }
        self.cancel_receiver_echo_watch();
        let result = self
            .workspace
            .prepare(&self.captures, Some(&self.captures.clone()), "", self.profile_id.as_deref())
            .map_err(|e| e.to_string())
            .and_then(|package| {
                let snapshot = self.clipboard.capture().map_err(|e| e.to_string())?;
                let receipt = self
                    .clipboard
                    .set_package_guarded(&package.image_paths_in_order(), &package.manifest.prompt_text, snapshot.sequence_number)
                    .map_err(|e| e.to_string())?;
                Ok((package, receipt))
            });
        match result {
            Ok((package, receipt)) => {
                self.owned_receipt = Some(receipt);
                self.owned_single = false;
                self.set_published(Some(Self::published_from(&package)));
                self.set_prepared(Some(package));
                self.sound(Sound::Copied);
                self.notify("Снимки скопированы");
                let message = if self.pending().is_empty() {
                    "PNG и текст скопированы."
                } else {
                    "PNG и текст скопированы. Если получатель выберет один формат, используйте кнопку вставки."
                };
                self.status(&text(message), false);
            }
            Err(error) => self.status(&format!("{}: {error}", text("Не удалось выполнить действие")), true),
        }
    }

    /// `SavePackageAsAsync` after the save-package dialog.
    pub fn save_package_as(&mut self, choice: SavePackageChoice, now: chrono::DateTime<chrono::Local>) {
        if self.captures.is_empty() {
            self.status(&text("Сначала сделайте снимок."), true);
            return;
        }
        let prepared = match self.workspace.prepare(&self.captures, Some(&self.captures.clone()), "", self.profile_id.as_deref()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.status(&format!("{}: {error}", text("Не удалось сохранить пакет")), true);
                return;
            }
        };
        match copy_package_files(&prepared, &choice, now) {
            Ok(true) => self.toast(text("Пакет сохранён.")),
            Ok(false) => self.status(&text("В этой папке нет свободного имени для пакета. Выберите другую папку."), true),
            Err(error) => self.status(&format!("{}: {error}", text("Не удалось сохранить пакет")), true),
        }
    }

    /// `RefreshOwnedClipboardCoreAsync`: keeps an owned package in step with the strip.
    pub fn refresh_owned_clipboard_core(&mut self, notify_copied: bool) {
        self.cancel_receiver_echo_watch();
        if self.resetting {
            return;
        }
        let Some(receipt) = self.owned_receipt else { return };
        if !self.clipboard.is_current(receipt) {
            self.owned_receipt = None;
            self.owned_single = false;
            self.set_published(None);
            return;
        }
        if self.owned_single {
            return;
        }
        let result = if self.pending().is_empty() {
            if !self.captures.is_empty() {
                return;
            }
            self.clipboard.set_text_guarded("", receipt.sequence_number).map(|receipt| {
                self.owned_receipt = Some(receipt);
                self.set_published(None);
                self.set_prepared(None);
            })
        } else {
            match self.prepare_pending() {
                Ok(prepared) => self
                    .clipboard
                    .set_package_guarded(&prepared.image_paths_in_order(), &prepared.manifest.prompt_text, receipt.sequence_number)
                    .map(|receipt| {
                        self.owned_receipt = Some(receipt);
                        self.set_published(Some(Self::published_from(&prepared)));
                        self.set_prepared(Some(prepared));
                        if notify_copied {
                            self.notify("Снимки скопированы");
                        }
                    }),
                Err(error) => Err(WinError::Io(error)),
            }
        };
        match result {
            Ok(()) => {}
            Err(WinError::ClipboardChanged) => {
                self.owned_receipt = None;
                self.set_published(None);
            }
            Err(error) => {
                self.owned_receipt = None;
                self.set_published(None);
                self.status(&format!("{}: {error}", text("Буфер не обновлён")), true);
            }
        }
    }

    /// `ReleaseOwnedClipboardCoreAsync`: an owned package does not outlive the strip.
    fn release_owned_clipboard_core(&mut self) {
        if let Some(receipt) = self.owned_receipt {
            if !self.owned_single && self.clipboard.is_current(receipt) {
                match self.clipboard.set_text_guarded("", receipt.sequence_number) {
                    Ok(_) | Err(WinError::ClipboardChanged) => {}
                    Err(error) => trace::write(&format!("Clear strip: the clipboard was not released: {error}")),
                }
            }
        }
        self.owned_receipt = None;
        self.owned_single = false;
        self.set_published(None);
    }

    // ---- history ----

    pub fn history_list(&mut self) {
        self.emit(UiEvent::History(HistoryEvent::List { entries: self.workspace.history(), current: self.workspace.session_id }));
    }

    pub fn history_load(&mut self, id: Uuid) {
        let sink = |message: &str| trace::write(message);
        match self.workspace.load_series(id, Some(&sink)) {
            Ok((session, captures)) => self.emit(UiEvent::History(HistoryEvent::Series { session, captures })),
            Err(error) => self.history_error(error),
        }
    }

    pub fn history_save_text(&mut self, id: Uuid, title: String, global_note: String, notes: Vec<(Uuid, String)>) {
        if !self.history_editable(id) {
            return;
        }
        // The window already wrote the texts into its open series: only the list (titles) is refreshed,
        // so a text save neither reloads the series nor re-renders its thumbnails.
        match self.workspace.update_series_text(id, &title, &global_note, &notes) {
            Ok(()) => self.history_list(),
            Err(error) => self.history_error(error),
        }
    }

    pub fn history_replace_capture(&mut self, id: Uuid, capture: Capture) {
        if !self.history_editable(id) {
            return;
        }
        let sink = |message: &str| trace::write(message);
        let result = self.workspace.replace_series_capture(id, &capture, Some(&sink));
        self.history_written(id, result);
    }

    pub fn history_remove_capture(&mut self, id: Uuid, capture_id: Uuid) {
        if !self.history_editable(id) {
            return;
        }
        match self.workspace.remove_series_capture(id, capture_id) {
            Ok(RemoveOutcome::CaptureRemoved) => self.history_written(id, Ok(())),
            Ok(RemoveOutcome::SeriesDeleted) => {
                self.emit(UiEvent::History(HistoryEvent::Removed { id }));
                self.history_list();
            }
            Err(error) => self.history_error(error),
        }
    }

    pub fn history_delete_series(&mut self, id: Uuid) {
        if !self.history_editable(id) {
            return;
        }
        match self.workspace.delete_series(id) {
            Ok(()) => {
                self.emit(UiEvent::History(HistoryEvent::Removed { id }));
                self.history_list();
            }
            Err(error) => self.history_error(error),
        }
    }

    /// Archives the strip, puts the series on it with everything unsent, like a fresh restore.
    pub fn open_series_on_strip(&mut self, id: Uuid) {
        if self.resetting {
            return;
        }
        if id == self.workspace.session_id {
            self.history_list();
            return;
        }
        // Validate before anything on the strip is touched.
        if let Err(error) = self.workspace.load_series(id, None) {
            self.history_error(error);
            return;
        }
        self.resetting = true;
        self.sync_gate();
        self.cancel_receiver_echo_watch();
        self.release_owned_clipboard_core();
        // session.json must list every PNG of the strip before the archive compacts it.
        let saved = self.save_core();
        let sink = |message: &str| trace::write(message);
        let opened = match self.workspace.open_series(id, Some(&sink), saved) {
            Ok(captures) => {
                self.captures = captures;
                self.legacy_global_note = self.workspace.restored_global_note.clone();
                if let Some(profile) = self.workspace.restored_profile_id.as_deref().and_then(profiles::find) {
                    self.profile_id = Some(profile.id.to_owned());
                }
                self.removed.clear();
                self.emit(UiEvent::HideToast);
                self.set_prepared(None);
                self.renumber();
                self.status("", false);
                self.toast(text("Серия открыта на ленте"));
                self.history_list();
                true
            }
            Err(error) => {
                // The workspace now holds an empty session and the old strip is archived: show an empty strip.
                self.captures.clear();
                self.legacy_global_note.clear();
                self.removed.clear();
                self.set_prepared(None);
                self.renumber();
                self.history_error(error);
                false
            }
        };
        self.resetting = false;
        if opened {
            // Like a new capture: the reopened series is on the clipboard, ready for Ctrl+V.
            self.save_and_copy_committed_package();
        }
    }

    fn history_editable(&self, id: Uuid) -> bool {
        match self.workspace.ensure_not_current(id) {
            Ok(()) => true,
            Err(message) => {
                self.emit(UiEvent::History(HistoryEvent::Error(message)));
                false
            }
        }
    }

    fn history_written(&mut self, id: Uuid, result: InfraResult<()>) {
        match result {
            Ok(()) => {
                self.history_load(id);
                self.history_list();
            }
            Err(error) => self.history_error(error),
        }
    }

    fn history_error(&self, error: InfraError) {
        trace::write(&format!("History: {error}"));
        self.emit(UiEvent::History(HistoryEvent::Error(error.to_string())));
    }

    // ---- clearing and exit ----

    /// `ClearStackCoreAsync`
    pub fn clear_stack(&mut self) -> bool {
        self.archive_strip(text("Лента очищена, серия сохранена в истории"))
    }

    /// "New series": the strip goes to the History, like clearing it.
    pub fn new_series(&mut self) {
        if self.captures.is_empty() {
            self.toast(text("Новая серия начата"));
            return;
        }
        self.archive_strip(text("Новая серия начата, прошлая сохранена в истории"));
    }

    fn archive_strip(&mut self, done: String) -> bool {
        if self.resetting {
            return false;
        }
        self.resetting = true;
        self.sync_gate();
        self.cancel_receiver_echo_watch();
        self.release_owned_clipboard_core();
        // session.json must list every PNG of the strip before the archive compacts it.
        let saved = self.save_core();
        let sink = |message: &str| trace::write(message);
        self.workspace.archive_current_session(Some(&sink), saved);
        self.captures.clear();
        self.legacy_global_note.clear();
        self.removed.clear();
        self.emit(UiEvent::HideToast);
        self.set_prepared(None);
        self.renumber();
        if saved {
            self.status("", false);
        }
        self.toast(done);
        self.resetting = false;
        // An open History window shows the archived series and the new current one.
        self.history_list();
        true
    }

    /// `DiscardSessionOnExitAsync`; `busy` mirrors the strip's `_busy` at exit.
    pub fn discard_on_exit(&mut self, busy: bool) {
        let sink = |message: &str| trace::write(message);
        if busy {
            self.workspace.forget_current_session(Some(&sink));
            trace::write("Exit: the session was left to the next start, an operation was still running.");
        } else {
            self.resetting = true;
            self.sync_gate();
            self.cancel_receiver_echo_watch();
            self.release_owned_clipboard_core();
            // session.json must list every PNG of the strip before the archive compacts it; the archive
            // drops the pointer the save may have written.
            let saved = self.save_core();
            self.workspace.archive_current_session(Some(&sink), saved);
        }
        self.finish(Finished::ExitReady);
    }

    // ---- paste intent ----

    /// `MarkCapturesSentAsync`
    fn mark_captures_sent(&mut self, published_at_intent: &PublishedPackage, partial: bool) {
        if !partial && published_at_intent.clears_the_strip(self.settings.clear_stack_after_paste) {
            self.clear_stack();
            return;
        }
        let mut changed = false;
        for capture in &mut self.captures {
            if published_at_intent.capture_ids.contains(&capture.id) && !capture.is_sent {
                capture.is_sent = true;
                changed = true;
            }
        }
        if changed {
            self.renumber();
            self.save_core();
            if !self.pending().is_empty() {
                self.invalidate_prepared();
                self.cancel_receiver_echo_watch();
                self.refresh_owned_clipboard_core(false);
            }
        }
    }

    /// `CompletePasteIntentAsync`
    fn complete_paste_intent(&mut self, intent: PasteIntentObserved, receipt_at_intent: ClipboardWriteReceipt, published_at_intent: PublishedPackage) {
        if self.resetting || self.owned_receipt != Some(receipt_at_intent) {
            return;
        }
        let cancel = CancelToken::new();
        let completion = if intent.is_intercepted {
            self.completion.complete_sequential(&intent, receipt_at_intent, &published_at_intent.paths, &published_at_intent.prompt, &cancel)
        } else {
            self.completion.complete(&intent, receipt_at_intent, &published_at_intent.prompt, &cancel)
        };
        trace::write(&format!(
            "PasteIntent completion: intercepted={}, images={}, status={:?}, message={}",
            intent.is_intercepted,
            published_at_intent.paths.len(),
            completion.status,
            completion.message
        ));
        if self.owned_receipt != Some(receipt_at_intent) {
            return;
        }
        self.owned_single = false;
        if let Some(current) = completion.current_clipboard_receipt() {
            self.owned_receipt = Some(current);
            if completion.status != CodexPasteCompletionStatus::CompletedUnverified {
                self.set_published(None);
            }
        }
        if completion.status == CodexPasteCompletionStatus::CompletedUnverified {
            let needs_republish = completion.needs_republish(self.clipboard.is_current(receipt_at_intent));
            self.republish_package_for_reuse(&published_at_intent, needs_republish);
            self.mark_captures_sent(&published_at_intent, false);
            return;
        }
        if !intent.is_intercepted && completion.status == CodexPasteCompletionStatus::NotApplicable {
            if self.clipboard.is_current(receipt_at_intent) {
                self.mark_captures_sent(&published_at_intent, false);
            }
            return;
        }
        if completion.images_dispatched > 0 {
            let count = completion.images_dispatched.min(published_at_intent.capture_ids.len());
            let mut partial = published_at_intent.clone();
            partial.paths.truncate(count);
            partial.capture_ids.truncate(count);
            self.mark_captures_sent(&partial, true);
        }
        self.status(&format!("{}: {}", text("Снимки сохранены, но вставка не завершена"), completion.message), true);
    }

    /// `LogClipboardDiagnosticsAsync`
    fn log_clipboard_diagnostics(&self) {
        match self.clipboard.capture() {
            Ok(snapshot) => {
                let formats: Vec<&str> = snapshot.entries.iter().map(|entry| entry.name.as_str()).collect();
                let text = snapshot.text("UnicodeText").or_else(|| snapshot.text("Text")).map_or_else(
                    || "<no text>".to_owned(),
                    |text| text.chars().take(120).collect::<String>().replace('\r', " ").replace('\n', "|"),
                );
                trace::write(&format!("Clipboard diagnostics: seq={}, formats=[{}], text={text}", snapshot.sequence_number, formats.join(",")));
            }
            Err(error) => trace::write(&format!("Clipboard diagnostics failed: {error}")),
        }
    }

    /// `RepublishPackageForReuseAsync`
    fn republish_package_for_reuse(&mut self, published_at_intent: &PublishedPackage, needs_republish: bool) {
        let Some(owned) = self.owned_receipt else {
            self.status(&text("Пакет вытеснен другим приложением. Сессия сохранена."), true);
            return;
        };
        let result = if needs_republish {
            self.clipboard.set_package_guarded(&published_at_intent.paths, &published_at_intent.prompt, owned.sequence_number)
        } else {
            Ok(owned)
        };
        match result {
            Ok(receipt) => {
                self.owned_receipt = Some(receipt);
                self.set_published(Some(published_at_intent.clone()));
                trace::write(&format!(
                    "PasteIntent {} package: seq={}, images={}",
                    if needs_republish { "republished" } else { "kept" },
                    receipt.sequence_number,
                    published_at_intent.paths.len()
                ));
                self.toast(i18n::format(
                    &text("Вставлено: {0} изображений · {1} заметок. Снимки помечены как отправленные"),
                    &[&published_at_intent.paths.len().to_string(), &published_at_intent.note_count.to_string()],
                ));
                self.start_receiver_echo_watch(published_at_intent.clone());
            }
            Err(_) => {
                self.cancel_receiver_echo_watch();
                self.owned_receipt = None;
                self.set_published(None);
                self.status(&text("Пакет вытеснен другим приложением. Сессия сохранена."), true);
            }
        }
    }

    fn cancel_receiver_echo_watch(&mut self) {
        if self.echo.take().is_some() {
            self.handle.echo_generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// `StartReceiverEchoWatch`: a ticker thread asks the engine to poll the clipboard.
    fn start_receiver_echo_watch(&mut self, published: PublishedPackage) {
        self.cancel_receiver_echo_watch();
        if published.prompt.is_empty() {
            return;
        }
        let generation = self.handle.echo_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.echo = Some(EchoWatch { published, generation, deadline: Instant::now() + RECEIVER_ECHO_WATCH_WINDOW, extended: false });
        let handle = self.handle.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            while handle.echo_generation.load(Ordering::SeqCst) == generation && started.elapsed() < RECEIVER_ECHO_WATCH_WINDOW * 3 {
                std::thread::sleep(RECEIVER_ECHO_POLL_INTERVAL);
                handle.run(move |engine| engine.poll_receiver_echo(generation));
            }
        });
    }

    /// One iteration of `WatchForReceiverEchoAsync`.
    fn poll_receiver_echo(&mut self, generation: u64) {
        let Some(watch) = self.echo.as_ref().filter(|w| w.generation == generation) else { return };
        if Instant::now() >= watch.deadline {
            self.cancel_receiver_echo_watch();
            return;
        }
        let Some(current) = self.owned_receipt else {
            self.cancel_receiver_echo_watch();
            return;
        };
        let snapshot = match self.clipboard.capture() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                trace::write(&format!("Receiver echo watch: capture failed: {error}"));
                return;
            }
        };
        if snapshot.sequence_number == current.sequence_number {
            return;
        }
        let published = watch.published.clone();
        if !shotfairy_win::echo::is_receiver_echo(&snapshot, &published.prompt) {
            trace::write("PasteIntent package displaced by foreign clipboard write");
            self.cancel_receiver_echo_watch();
            return;
        }
        match self.clipboard.set_package_guarded(&published.paths, &published.prompt, snapshot.sequence_number) {
            Ok(receipt) => {
                trace::write(&format!(
                    "PasteIntent re-armed after receiver echo: from seq {} to {}",
                    current.sequence_number, receipt.sequence_number
                ));
                self.owned_receipt = Some(receipt);
                self.set_published(Some(published));
                if let Some(watch) = self.echo.as_mut() {
                    if !watch.extended {
                        watch.extended = true;
                        watch.deadline = Instant::now() + RECEIVER_ECHO_WATCH_WINDOW;
                    }
                }
            }
            Err(_) => {
                trace::write("PasteIntent package displaced by foreign clipboard write");
                self.cancel_receiver_echo_watch();
            }
        }
    }
}

/// `Clipboard.GetImage`: PNG first, then a device-independent bitmap.
fn clipboard_image(snapshot: &ClipboardSnapshot) -> Option<RgbaImage> {
    if let Some(entry) = snapshot.get("PNG") {
        if let Ok(image) = image::load_from_memory_with_format(&entry.data, image::ImageFormat::Png) {
            let rgba = image.to_rgba8();
            return Some(RgbaImage::new(rgba.width(), rgba.height(), rgba.into_raw()));
        }
    }
    let dib = &snapshot.get("DeviceIndependentBitmap")?.data;
    dib_to_rgba(dib)
}

/// A packed DIB (`CF_DIB`) decoded through a synthetic BMP file header.
fn dib_to_rgba(dib: &[u8]) -> Option<RgbaImage> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?);
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);
    let masks = if compression == 3 && header_size == 40 { 12 } else { 0 };
    let palette = if bit_count <= 8 && colors_used == 0 { (1u32 << bit_count) * 4 } else { colors_used * 4 };
    let offset = 14 + header_size + masks + palette;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&offset.to_le_bytes());
    file.extend_from_slice(dib);
    let decoded = image::load_from_memory_with_format(&file, image::ImageFormat::Bmp).ok()?;
    let mut rgba = decoded.to_rgba8();
    // 32-bit DIBs from many apps leave alpha at zero: treat an all-transparent picture as opaque.
    if bit_count == 32 && rgba.pixels().all(|p| p[3] == 0) {
        rgba.pixels_mut().for_each(|p| p[3] = 255);
    }
    Some(RgbaImage::new(rgba.width(), rgba.height(), rgba.into_raw()))
}

/// The copy step of `SavePackageAsAsync`. `Ok(false)`: no free name in the folder.
fn copy_package_files(prepared: &PreparedExport, choice: &SavePackageChoice, now: chrono::DateTime<chrono::Local>) -> std::io::Result<bool> {
    let prompt_file_name = prepared.manifest.prompt_file_name.clone();
    let sources: Vec<PathBuf> = std::fs::read_dir(&prepared.root_directory)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            name.to_lowercase().ends_with(".png") || (!prompt_file_name.is_empty() && name == prompt_file_name)
        })
        .collect();
    let file_name = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (target, prefix) = if choice.create_subfolder {
        let Some(name) = free_name(&choice.folder_name, |candidate| {
            sources.iter().any(|path| choice.directory.join(candidate).join(file_name(path)).exists())
        }) else {
            return Ok(false);
        };
        (choice.directory.join(name), String::new())
    } else {
        let Some(name) = free_name(&now.format("%Y%m%d-%H%M%S").to_string(), |candidate| {
            sources.iter().any(|path| choice.directory.join(format!("{candidate}-{}", file_name(path))).exists())
        }) else {
            return Ok(false);
        };
        (choice.directory.clone(), format!("{name}-"))
    };
    std::fs::create_dir_all(&target)?;
    for source in &sources {
        let destination = target.join(format!("{prefix}{}", file_name(source)));
        if destination.exists() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", destination.display())));
        }
        std::fs::copy(source, destination)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_round_trip() {
        // 2×1, 32 bpp, bottom-up: blue then red, alpha left at zero.
        let mut dib = Vec::new();
        for value in [40u32, 2, 1] {
            dib.extend_from_slice(&value.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&[255, 0, 0, 0, 0, 0, 255, 0]);
        let image = dib_to_rgba(&dib).expect("decodes");
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(&image.data[..8], &[0, 0, 255, 255, 255, 0, 0, 255]);
    }
}
