//! `EdgeStackWindow`: the strip of captures at the screen edge (the app's main window), its
//! capsule, toast, menus and the confirm-discard dialog. The model lives in `engine`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    ViewportCommand,
};
use shotfairy_core::hotkeys;
use shotfairy_core::models::{CaptureItem as CoreCapture, CaptureKind};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_win::frame::PixelRect;
use shotfairy_win::tray::{MenuEntry, Tray, TrayEvent};
use shotfairy_win::window;
use uuid::Uuid;

use crate::capture::Capture;
use crate::editor::{Editor, EditorOutcome};
use crate::engine::{self, EngineHandle, Finished, Toast, ToastAction, UiEvent, APPLIED_NOTICE_LIFETIME, MAX_CAPTURES};
use crate::history_view::Confirm;
use crate::history_window::{HistoryAction, HistoryWindow};
use crate::i18n::{self, text};
use crate::package::SavePackageChoice;
use crate::sound::{Sound, UiSounds};
use crate::theme::{self, glyph, Theme};
use crate::trace;
use crate::workspace::SessionWorkspace;

// `StripResizeGeometry`
const SHADOW_MARGIN: f32 = 20.0;
const SHELL_PADDING: f32 = 10.0;
const HEADER_HEIGHT: f32 = 28.0;
const LIST_MARGIN_TOP: f32 = 7.0;
const LIST_MARGIN_BOTTOM: f32 = 8.0;
const LIST_PADDING_LEFT: f32 = 4.0;
const LIST_PADDING_RIGHT: f32 = 12.0;
const LIST_TOP_PADDING: f32 = 14.0;
const LIST_BOTTOM_PADDING: f32 = 8.0;
const EMPTY_LIST_HEIGHT: f32 = 92.0;
const CARD_HEIGHT: f32 = 78.0;
const CARD_OVERLAP: f32 = 48.0;
const CARD_PITCH: f32 = 30.0;
const MINIMUM_WIDTH: f32 = 244.0;
const MINIMUM_LIST_HEIGHT: f32 = 180.0;
const DEFAULT_LIST_HEIGHT: f32 = 372.0;
const ESTIMATED_CHROME_HEIGHT: f32 = 160.0;
const BUTTON_HEIGHT: f32 = 36.0;
const CAPSULE_HEIGHT: f32 = 44.0;
const EXPAND_REVEAL_DELAY: Duration = Duration::from_millis(150);
const EXPAND_REVEAL_SECONDS: f32 = 0.13;
const TOAST_FADE: Duration = Duration::from_millis(150);
const STACK_FADE_IN: Duration = Duration::from_millis(180);
const STATUS_COLOR: Color32 = Color32::from_rgb(255, 155, 149);

// Tray menu ids.
const TRAY_SHOW: u32 = 1;
const TRAY_SETTINGS: u32 = 2;
const TRAY_ABOUT: u32 = 3;
const TRAY_HOW_TO: u32 = 4;
const TRAY_CAPTURE: u32 = 5;
const TRAY_EXIT: u32 = 6;
const TRAY_STARTUP: u32 = 7;
const TRAY_HOTKEYS: u32 = 8;

// "More" menu ids.
const MORE_TOPMOST: u32 = 101;
const MORE_IMPORT_FILE: u32 = 102;
const MORE_IMPORT_CLIPBOARD: u32 = 103;
const MORE_RESTORE_REMOVED: u32 = 104;
const MORE_CLEAR: u32 = 105;
const MORE_COPY_PACKAGE: u32 = 106;
const MORE_SAVE_PACKAGE: u32 = 107;
const MORE_SETTINGS: u32 = 108;
const MORE_ABOUT: u32 = 109;
const MORE_EXIT: u32 = 110;
const MORE_HOTKEYS: u32 = 111;
const MORE_STARTUP: u32 = 112;
const MORE_LIGHT_THEME: u32 = 113;
const MORE_HISTORY: u32 = 114;
const MORE_NEW_SERIES: u32 = 115;
/// `MORE_LANGUAGE + index` in `i18n::LANGUAGES`.
const MORE_LANGUAGE: u32 = 120;

// Card menu ids.
const CARD_COPY: u32 = 201;
const CARD_SAVE: u32 = 202;
const CARD_DELETE: u32 = 203;

/// Events from the hotkey, tray and activation threads.
pub enum AppEvent {
    Hotkey(String),
    Tray(TrayEvent),
    Activate,
}

/// `StripResizeGeometry.ListHeightForCount`
fn list_height_for_count(count: usize, cap: f32) -> f32 {
    if count == 0 {
        return EMPTY_LIST_HEIGHT;
    }
    let natural = LIST_TOP_PADDING + (count - 1) as f32 * CARD_PITCH + CARD_HEIGHT + LIST_BOTTOM_PADDING;
    natural.min(if cap.is_finite() && cap > 0.0 { cap } else { DEFAULT_LIST_HEIGHT })
}

/// `StripResizeGeometry.ClampListHeight`
fn clamp_list_height(height: f32, work_height: f32, chrome: f32) -> f32 {
    let chrome = if chrome.is_finite() && chrome > 0.0 { chrome } else { ESTIMATED_CHROME_HEIGHT };
    let max = if work_height.is_finite() && work_height > 0.0 { MINIMUM_LIST_HEIGHT.max(work_height - chrome) } else { f32::INFINITY };
    (if height.is_finite() { height } else { DEFAULT_LIST_HEIGHT }).clamp(MINIMUM_LIST_HEIGHT, max)
}

/// `StripResizeGeometry.ClampWidth`
fn clamp_width(width: f32, work_width: f32) -> f32 {
    let max = if work_width.is_finite() && work_width > 0.0 { MINIMUM_WIDTH.max(work_width) } else { f32::INFINITY };
    if width.is_finite() {
        width.clamp(MINIMUM_WIDTH, max)
    } else {
        MINIMUM_WIDTH.min(max)
    }
}

/// `StripResizeGeometry.WidthFromStart`: the right edge stays put.
fn width_from_start(right: f32, start_width: f32, pointer_delta: f32, left_limit: f32) -> (f32, f32) {
    let max = MINIMUM_WIDTH.max(right - left_limit);
    let width = (start_width - pointer_delta).clamp(MINIMUM_WIDTH, max);
    (right - width, width)
}

/// `StripResizeGeometry.ListHeightFromStart`
fn list_height_from_start(start: f32, pointer_delta: f32, chrome: f32, top: f32, work_bottom: f32) -> f32 {
    let max = MINIMUM_LIST_HEIGHT.max(work_bottom - top - chrome.max(0.0));
    (start + pointer_delta).clamp(MINIMUM_LIST_HEIGHT, max)
}

/// `StripResizeGeometry.RestoreRect`: pulled back inside the work area when it sticks out.
fn restore_rect(stored: Rect, work: Rect) -> Rect {
    if work.width() > 0.0 && work.height() > 0.0 && !work.contains_rect(stored) {
        let x = stored.min.x.max(work.min.x).min(work.min.x.max(work.max.x - stored.width()));
        let y = stored.min.y.max(work.min.y).min(work.min.y.max(work.max.y - stored.height()));
        return Rect::from_min_size(pos2(x, y), stored.size());
    }
    stored
}

/// `CardScrollGeometry.Delta`
fn card_scroll_delta(top: f32, height: f32, viewport_height: f32, offset: f32, pointer_y: Option<f32>) -> f32 {
    const EDGE_INSET: f32 = 8.0;
    if top < 0.0 {
        let room = pointer_y.map_or(f32::INFINITY, |y| (y - top - 1.0).max(0.0));
        return -(EDGE_INSET - top).min(offset.max(0.0)).min(room);
    }
    let overflow = top + height - viewport_height;
    if overflow > 0.0 {
        (overflow + EDGE_INSET).min(CARD_OVERLAP)
    } else {
        0.0
    }
}

fn dip_rect(rect: PixelRect, scale: f32) -> Rect {
    Rect::from_min_size(pos2(rect.x as f32 / scale, rect.y as f32 / scale), vec2(rect.width as f32 / scale, rect.height as f32 / scale))
}

struct ToastState {
    toast: Toast,
    shown: Instant,
}

enum Pending {
    Menu(MenuKind, Receiver<Option<u32>>),
    Files(Receiver<Vec<PathBuf>>),
    SaveAs(Uuid, Receiver<Option<PathBuf>>),
    /// The engine took the edited capture; `true` once the package reached the clipboard.
    Committed { copied: Receiver<bool>, add_next: bool, sent_notice: bool },
}

/// Puts the still-waiting entries back without dropping ones queued while polling
/// (a menu choice such as "Save as…" queues its dialog answer from inside the loop).
fn requeue<T>(queue: &mut Vec<T>, still: Vec<T>) {
    let added = std::mem::replace(queue, still);
    queue.extend(added);
}

/// What the open editor works on.
enum EditorTarget {
    New,
    Existing { before: CoreCapture },
    /// A capture of an archived history series.
    History { series: Uuid, before: CoreCapture },
}

#[derive(Clone, Copy)]
enum MenuKind {
    More,
    Card(Uuid),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiscardPurpose {
    Clear,
    Exit,
    /// "Open on the strip" from the History: the strip goes to the history first.
    OpenSeries(Uuid),
}

struct DiscardDialog {
    purpose: DiscardPurpose,
    do_not_ask: bool,
    placed: bool,
}

/// `SavePackageWindow`'s fields while it is open.
struct SavePackageDialog {
    directory: String,
    create_subfolder: bool,
    folder_name: String,
    now: chrono::DateTime<chrono::Local>,
    error: Option<String>,
    placed: bool,
    browsing: Option<Receiver<Option<PathBuf>>>,
}

struct Resize {
    corner: bool,
    right: f32,
    top: f32,
    start_width: f32,
    start_list: f32,
    chrome: f32,
    start_pointer: Pos2,
    work: Rect,
}

struct Thumb {
    image: usize,
    texture: TextureHandle,
}

struct Hover {
    id: Uuid,
    since: Instant,
}

pub struct StripApp {
    settings: HotkeySettings,
    settings_path: PathBuf,
    theme: Theme,
    engine: EngineHandle,
    events: Receiver<UiEvent>,
    app_events: Receiver<AppEvent>,
    hwnd: isize,
    tray: Option<Tray>,
    sounds: UiSounds,
    hotkeys: Option<shotfairy_win::hotkey::GlobalHotkeyService>,
    _paste_observer: Option<shotfairy_win::hook::PasteIntentObserver>,
    logo: Option<TextureHandle>,

    captures: Vec<Capture>,
    pending: usize,
    removed: usize,
    thumbs: HashMap<Uuid, Thumb>,

    toast: Option<ToastState>,
    status: String,
    busy: bool,
    loaded: bool,
    cloaked: bool,
    shown_at: Instant,
    exiting: bool,
    allow_close: bool,
    topmost_suspensions: u32,

    width: f32,
    sent_size: Option<egui::Vec2>,
    capsule: Option<(f32, f32)>,
    capsule_width: f32,
    resize: Option<Resize>,
    hover: Option<Hover>,
    scroll_offset: f32,
    scroll_request: Option<f32>,
    drag: Option<Uuid>,
    pending_ui: Vec<Pending>,
    discard: Option<DiscardDialog>,
    save_package: Option<SavePackageDialog>,
    /// The hotkeys help window: `Some(placed)` while open.
    help: Option<bool>,
    history: Option<HistoryWindow>,
    editor: Option<(Editor, EditorTarget)>,
}

fn load_logo(ctx: &egui::Context) -> Option<TextureHandle> {
    let bytes = include_bytes!("../assets/shotfairy-logo.png");
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture("shotfairy-logo", color, egui::TextureOptions::LINEAR))
}

/// The tray icon file: `app.ico` next to the executable or in the crate's assets.
pub fn icon_path() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("app.ico")));
    beside.filter(|p| p.is_file()).or_else(|| {
        let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join("app.ico");
        dev.is_file().then_some(dev)
    })
}

impl StripApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        settings: HotkeySettings,
        settings_path: PathBuf,
        workspace: SessionWorkspace,
        app_events: (Sender<AppEvent>, Receiver<AppEvent>),
    ) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let ctx = cc.egui_ctx.clone();
        theme::install_fonts(&ctx);
        let theme = Theme::new(&settings.theme, &settings.accent_id);
        ctx.set_visuals(theme.visuals());
        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => 0,
        };
        // Hidden until the session is restored (`OnLoaded`: `Hide()` ... `ShowStackWithoutActivation`).
        window::set_cloaked(hwnd, true);

        let (engine, events) = engine::start(workspace, settings.clone(), settings_path.clone(), ctx.clone());
        let (event_sender, app_receiver) = app_events;

        let tray = {
            let sender = event_sender.clone();
            let repaint = ctx.clone();
            Tray::start(
                "ShotFairy",
                icon_path(),
                Box::new(tray_menu),
                Box::new(move |event| {
                    let _ = sender.send(AppEvent::Tray(event));
                    repaint.request_repaint();
                }),
            )
            .map_err(|error| trace::write(&format!("Tray: {error}")))
            .ok()
        };

        let hotkeys = {
            let sender = event_sender.clone();
            let repaint = ctx.clone();
            shotfairy_win::hotkey::GlobalHotkeyService::start(move |id| {
                let _ = sender.send(AppEvent::Hotkey(id.to_owned()));
                repaint.request_repaint();
            })
            .map_err(|error| trace::write(&format!("Hotkeys: {error}")))
            .ok()
        };

        let paste_observer = {
            let on_intent = engine.clone();
            let predicate = engine.clone();
            shotfairy_win::hook::PasteIntentObserver::start(
                Box::new(move |intent| on_intent.paste_intent_observed(intent)),
                Some(Box::new(move |intent| predicate.should_intercept(intent))),
            )
        };

        let mut app = Self {
            width: MINIMUM_WIDTH,
            settings,
            settings_path,
            theme,
            engine,
            events,
            app_events: app_receiver,
            hwnd,
            tray,
            sounds: UiSounds::start(),
            hotkeys,
            _paste_observer: None,
            logo: load_logo(&ctx),
            captures: Vec::new(),
            pending: 0,
            removed: 0,
            thumbs: HashMap::new(),
            toast: None,
            status: String::new(),
            busy: false,
            loaded: false,
            cloaked: true,
            shown_at: Instant::now(),
            exiting: false,
            allow_close: false,
            topmost_suspensions: 0,
            sent_size: None,
            capsule: None,
            capsule_width: 0.0,
            resize: None,
            hover: None,
            scroll_offset: 0.0,
            scroll_request: None,
            drag: None,
            pending_ui: Vec::new(),
            discard: None,
            save_package: None,
            help: None,
            history: None,
            editor: None,
        };
        match paste_observer {
            Ok(observer) => app._paste_observer = Some(observer),
            Err(error) => app.set_status(&format!("{}: {error}", text("Отслеживание вставки недоступно")), true),
        }
        if app.hotkeys.is_none() {
            app.set_status(&format!("{}: {}", text("Захват"), text("Регистрация клавиш недоступна. Перезапустите ShotFairy.")), true);
        }
        app.register_hotkeys();
        app.apply_topmost(&ctx);
        app.engine.run(|engine| engine.restore());
        app
    }

    // ---- settings ----

    /// `MutateSettings`: re-read the file, change, write back.
    fn mutate_settings(&mut self, change: impl FnOnce(&mut HotkeySettings)) -> bool {
        let result = match HotkeySettings::try_read(&self.settings_path) {
            Some((mut stored, _)) => {
                change(&mut stored);
                stored.save(&self.settings_path).map(|_| stored).map_err(|error| error.to_string())
            }
            None => Err(text("Файл настроек не читается.")),
        };
        match result {
            Ok(settings) => {
                self.settings = settings.clone();
                self.engine.run(move |engine| engine.set_settings(settings));
                true
            }
            Err(error) => {
                self.set_status(&format!("{}: {error}", text("Не удалось сохранить настройки")), true);
                false
            }
        }
    }

    /// `RegisterHotkeys`
    fn register_hotkeys(&mut self) {
        let Some(service) = &self.hotkeys else { return };
        let mut failed = Vec::new();
        if self.settings.capture_enabled && service.register("capture", self.settings.capture_gesture()).is_err() {
            failed.push(text("захват"));
        }
        if self.settings.fullscreen_save_enabled && service.register("fullscreen-save", self.settings.fullscreen_save_gesture()).is_err() {
            failed.push(text("сохранение экрана"));
        }
        if self.settings.new_series_enabled && service.register("new-series", self.settings.new_series_gesture()).is_err() {
            failed.push(text("новая серия"));
        }
        if !failed.is_empty() {
            self.set_status(&format!("{}: {}", text("Сочетание занято"), failed.join(", ")), true);
        }
    }

    // ---- status, toast, sound ----

    fn set_status(&mut self, message: &str, error: bool) {
        if error {
            trace::write(message);
        }
        self.status = if error { message.to_owned() } else { String::new() };
    }

    fn show_toast(&mut self, toast: Toast) {
        self.toast = Some(ToastState { toast, shown: Instant::now() });
    }

    fn play(&self, sound: Sound) {
        self.sounds.play(sound, &self.settings);
    }

    // ---- window ----

    fn scale(&self) -> f32 {
        window::scale(self.hwnd) as f32
    }

    /// `StackWorkArea` in DIPs.
    fn work_area(&self) -> Rect {
        let scale = self.scale();
        window::work_area(self.hwnd).map_or(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1040.0)), |r| dip_rect(r, scale))
    }

    /// Outer bounds in DIPs.
    fn bounds(&self) -> Rect {
        let scale = self.scale();
        window::bounds(self.hwnd).map_or(Rect::ZERO, |r| dip_rect(r, scale))
    }

    /// `PlaceWindow`: DIPs to device pixels of the window's monitor.
    fn place(&self, left: f32, top: f32) {
        let scale = self.scale();
        window::place(self.hwnd, (left * scale).round() as i32, (top * scale).round() as i32, None);
    }

    fn chrome_height(&self) -> f32 {
        let measured = self.sent_size.map_or(0.0, |s| s.y) - self.list_height();
        if measured.is_finite() && measured > 0.0 {
            measured
        } else {
            ESTIMATED_CHROME_HEIGHT
        }
    }

    /// `ApplyListHeight`
    fn list_height(&self) -> f32 {
        if self.captures.is_empty() {
            return EMPTY_LIST_HEIGHT;
        }
        if let Some(resize) = self.resize.as_ref().filter(|r| r.corner) {
            return resize.start_list;
        }
        let stored = clamp_list_height(self.settings.stack_height as f32, self.work_area().height(), ESTIMATED_CHROME_HEIGHT);
        if self.settings.stack_height_manual {
            stored
        } else {
            list_height_for_count(self.captures.len(), stored)
        }
    }

    /// `PlaceStripInitially`
    fn place_strip_initially(&mut self, height: f32) {
        let work = self.work_area();
        self.width = clamp_width(self.settings.stack_width as f32, work.width());
        let left = work.max.x - self.width;
        let height = height.max(ESTIMATED_CHROME_HEIGHT);
        let top = (work.min.y + 24.0).max(work.min.y + (work.height() - height) / 2.0);
        let top = top.min(work.max.y - height).max(work.min.y);
        self.place(left, top);
    }

    /// `EnsureStripPlaced`
    fn ensure_strip_placed(&self) {
        let bounds = self.bounds();
        let height = self.sent_size.map_or(bounds.height(), |s| s.y);
        let target = restore_rect(Rect::from_min_size(bounds.min, vec2(self.width, height)), self.work_area());
        if target.min != bounds.min {
            self.place(target.min.x, target.min.y);
        }
    }

    /// `HideForCapture`: gone from the screen (and from screen captures) before the next frame.
    fn hide_for_capture(&mut self) {
        self.cloaked = true;
        self.toast = None;
        window::set_cloaked(self.hwnd, true);
        if let Some(history) = &self.history {
            history.set_hidden(true);
        }
        window::dwm_flush();
    }

    /// `ShowStackWithoutActivation`
    fn show_stack(&mut self, ctx: &egui::Context) {
        if self.capsule.is_none() {
            self.ensure_strip_placed();
        }
        if window::is_minimized(self.hwnd) {
            window::show_no_activate(self.hwnd);
        }
        if self.cloaked {
            self.cloaked = false;
            self.shown_at = Instant::now();
            window::set_cloaked(self.hwnd, false);
        }
        if let Some(history) = &self.history {
            history.set_hidden(false);
        }
        window::raise_no_activate(self.hwnd);
        self.scroll_request = Some(f32::INFINITY);
        ctx.request_repaint();
    }

    fn suspend_topmost(&mut self, ctx: &egui::Context) {
        self.topmost_suspensions += 1;
        self.apply_topmost(ctx);
    }

    fn resume_topmost(&mut self, ctx: &egui::Context) {
        self.topmost_suspensions = self.topmost_suspensions.saturating_sub(1);
        self.apply_topmost(ctx);
    }

    /// `ApplyTopmost`
    fn apply_topmost(&self, ctx: &egui::Context) {
        let topmost = self.topmost_suspensions == 0 && self.settings.stack_topmost;
        let level = if topmost { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    fn dialog_on_screen(&self) -> bool {
        self.topmost_suspensions > 0
    }

    // ---- actions ----

    /// `CaptureIsBlockedByADialog`
    fn capture_blocked(&self, source: &str) -> bool {
        if self.dialog_on_screen() {
            trace::write(&format!("Capture refused ({source}): a dialog of the application is on screen."));
            return true;
        }
        false
    }

    /// `StripIsFull` on the UI side, before anything is hidden.
    fn strip_is_full(&mut self) -> bool {
        if self.captures.len() < MAX_CAPTURES {
            return false;
        }
        self.show_toast(Toast::plain(i18n::format(
            &text("В ленте максимум {0} снимков. Отправьте или удалите лишние"),
            &[&MAX_CAPTURES.to_string()],
        )));
        true
    }

    /// `CaptureLoopAsync`: one editor per capture; "add next" opens the next one.
    fn capture_loop(&mut self, ctx: &egui::Context) {
        if self.capture_blocked("capture loop") || self.busy || self.editor.is_some() {
            return;
        }
        self.busy = true;
        self.next_capture(ctx);
    }

    /// One turn of `CaptureLoopAsync` (`OverlayEditorWindow.CaptureNewAsync`).
    fn next_capture(&mut self, ctx: &egui::Context) {
        if self.strip_is_full() {
            self.end_capture(ctx);
            return;
        }
        self.hide_for_capture();
        match self.take_frame() {
            Some(frame) => {
                let editor = Editor::open(frame, self.pending, None, self.engine.clone(), &self.settings, self.settings_path.clone(), None);
                self.editor = Some((editor, EditorTarget::New));
                ctx.request_repaint();
            }
            None => self.end_capture(ctx),
        }
    }

    fn take_frame(&mut self) -> Option<shotfairy_win::frame::DesktopFrame> {
        std::thread::sleep(Duration::from_millis(120));
        match shotfairy_win::capture::capture_desktop_frame(self.settings.capture_cursor) {
            Ok(frame) => Some(frame),
            Err(error) => {
                self.set_status(&format!("{}: {error}", text("Захват не завершён")), true);
                None
            }
        }
    }

    fn end_capture(&mut self, ctx: &egui::Context) {
        self.busy = false;
        self.show_stack(ctx);
    }

    /// The editor window closed.
    fn on_editor_closed(&mut self, ctx: &egui::Context, outcome: EditorOutcome, target: EditorTarget) {
        // The editor saved the tool appearance straight to the file.
        if let Some((settings, _)) = HotkeySettings::try_read(&self.settings_path) {
            self.settings = settings.clone();
            self.engine.run(move |engine| engine.set_settings(settings));
        }
        let EditorOutcome::Done { mut capture, add_next, opened } = outcome else {
            self.end_capture(ctx);
            if matches!(target, EditorTarget::History { .. }) {
                self.focus_history(ctx);
            }
            return;
        };
        let (reply, copied) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let sent_notice = match target {
            EditorTarget::New => {
                self.engine.run(move |engine| {
                    let _ = reply.send(engine.add_new_capture(capture));
                    repaint.request_repaint();
                });
                false
            }
            EditorTarget::History { series, before } => {
                // The strip is untouched, so there is nothing to wait for: save into the series and return
                // to the History. "Add next" does not apply: a history edit never chains into a new capture.
                trace::write(&format!("Editor closed over history capture {}: wasSent={}, addNext={add_next} ignored", capture.id, before.sent));
                capture.is_sent = false;
                self.engine.run(move |engine| engine.history_replace_capture(series, capture));
                self.end_capture(ctx);
                self.focus_history(ctx);
                return;
            }
            EditorTarget::Existing { before } => {
                capture.is_sent = shotfairy_core::exporting::sent_after_edit(opened.as_ref().unwrap_or(&before), &capture.to_core());
                trace::write(&format!("Editor closed over capture {}: wasSent={}, nowSent={}", capture.id, before.sent, capture.is_sent));
                let sent = capture.is_sent;
                self.engine.run(move |engine| {
                    let _ = reply.send(engine.replace(capture));
                    repaint.request_repaint();
                });
                sent
            }
        };
        self.pending_ui.push(Pending::Committed { copied, add_next, sent_notice });
    }

    fn after_commit(&mut self, ctx: &egui::Context, copied: bool, add_next: bool, sent_notice: bool) {
        if copied && add_next {
            self.next_capture(ctx);
            return;
        }
        if copied && sent_notice && self.pending == 0 {
            self.show_toast(Toast::plain(text("Снимок уже отправлен. В редакторе Ctrl+Shift+C скопирует его снова.")));
        }
        self.end_capture(ctx);
    }

    /// `CaptureFullscreenAsync`
    fn capture_fullscreen(&mut self) {
        if self.capture_blocked("fullscreen capture") || self.busy || self.strip_is_full() {
            return;
        }
        self.busy = true;
        self.hide_for_capture();
        self.engine.run(|engine| engine.capture_fullscreen());
    }

    /// `ImportFileAsync`: the dialog runs on its own thread, modal to the strip.
    fn import_file(&mut self, ctx: &egui::Context) {
        let filter = format!("{}|*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff|{}|*.*", text("Изображения"), text("Все файлы"));
        let owner = self.hwnd;
        let (reply, answer) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        self.suspend_topmost(ctx);
        std::thread::spawn(move || {
            let _ = reply.send(shotfairy_win::dialog::open_files(owner, &filter, None));
            repaint.request_repaint();
        });
        self.pending_ui.push(Pending::Files(answer));
    }

    /// `SaveSingleCaptureAsAsync`
    fn save_single_as(&mut self, ctx: &egui::Context, id: Uuid) {
        let settings = self.settings.clone();
        let owner = self.hwnd;
        let (reply, answer) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        self.suspend_topmost(ctx);
        std::thread::spawn(move || {
            let jpeg = settings.save_format == "jpeg";
            let all = text("Все поддерживаемые");
            let filter = if jpeg {
                format!("JPEG|*.jpg;*.jpeg|PNG|*.png|{all}|*.png;*.jpg;*.jpeg")
            } else {
                format!("PNG|*.png|JPEG|*.jpg;*.jpeg|{all}|*.png;*.jpg;*.jpeg")
            };
            let suggested = crate::package::new_image_path(&settings);
            let name = suggested.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let directory = if std::path::Path::new(&settings.save_directory).is_dir() {
                settings.save_directory.clone()
            } else {
                shotfairy_infra::paths::default_save_directory().parent().map(|p| p.display().to_string()).unwrap_or_default()
            };
            let title = text("Сохранить снимок…");
            let options = shotfairy_win::dialog::SaveFileOptions {
                title: &title,
                filter: &filter,
                filter_index: 1,
                default_extension: if jpeg { ".jpg" } else { ".png" },
                file_name: &name,
                initial_directory: &directory,
            };
            let _ = reply.send(shotfairy_win::dialog::save_file(owner, &options));
            repaint.request_repaint();
        });
        self.pending_ui.push(Pending::SaveAs(id, answer));
    }

    fn not_ported(&mut self, what: &str) {
        self.set_status(&format!("{what}: {}", text("окно ещё не перенесено.")), true);
    }

    /// `ConfirmSessionDiscard`, then the purpose's continuation.
    fn confirm_discard(&mut self, ctx: &egui::Context, purpose: DiscardPurpose) {
        if self.captures.is_empty() || !self.settings.confirm_session_discard {
            self.after_discard_confirmed(ctx, purpose);
            return;
        }
        if self.discard.is_none() {
            self.suspend_topmost(ctx);
            self.discard = Some(DiscardDialog { purpose, do_not_ask: false, placed: false });
        }
    }

    fn after_discard_confirmed(&mut self, ctx: &egui::Context, purpose: DiscardPurpose) {
        match purpose {
            DiscardPurpose::Clear => self.engine.run(|engine| {
                engine.clear_stack();
            }),
            DiscardPurpose::Exit => {
                let busy = self.busy;
                self.engine.run(move |engine| engine.discard_on_exit(busy));
                let _ = ctx;
            }
            DiscardPurpose::OpenSeries(id) => {
                self.engine.run(move |engine| engine.open_series_on_strip(id));
                self.show_stack(ctx);
            }
        }
    }

    /// "New series": no confirmation, nothing is lost (the strip goes to the History).
    /// Refused while a capture is open in the editor, so its strip is not archived under it.
    fn start_new_series(&mut self) {
        if self.editor.is_some() {
            trace::write("New series refused: the editor is open.");
            return;
        }
        self.engine.run(|engine| engine.new_series());
    }

    /// `Close()` with `_exiting = true`.
    fn begin_exit(&mut self, ctx: &egui::Context) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.toast = None;
        // A History field keeps its focus when the app exits from the tray: save what was typed there.
        // The engine runs jobs in order, so the save lands before `discard_on_exit`.
        if let Some(action) = self.history.as_mut().and_then(HistoryWindow::take_pending_save) {
            self.on_history_action(ctx, action);
        }
        self.show_stack(ctx);
        self.confirm_discard(ctx, DiscardPurpose::Exit);
    }

    fn toggle_topmost(&mut self, ctx: &egui::Context) {
        let desired = !self.settings.stack_topmost;
        if !self.mutate_settings(|s| s.stack_topmost = desired) && HotkeySettings::try_read(&self.settings_path).is_none() {
            self.settings.stack_topmost = desired;
        }
        self.apply_topmost(ctx);
    }

    /// `WindowsStartupService.SetEnabled` with the opposite of the current state.
    fn toggle_startup(&mut self, ctx: &egui::Context) {
        if let Err(error) = shotfairy_win::startup::set_enabled(!shotfairy_win::startup::is_enabled()) {
            self.show_stack(ctx);
            self.set_status(&format!("{}: {error}", text("Не удалось изменить автозапуск")), true);
        }
    }

    /// Switches between the light and the dark palette and stores the choice in settings.
    fn toggle_theme(&mut self, ctx: &egui::Context) {
        let desired = theme::toggled(&self.settings.theme);
        if !self.mutate_settings(|s| s.theme = desired.to_owned()) {
            self.settings.theme = desired.to_owned();
        }
        self.theme.apply(&self.settings.theme, &self.settings.accent_id);
        ctx.set_visuals(self.theme.visuals());
    }

    /// `UiLanguage.Current` and the `Language` setting.
    fn set_language(&mut self, ctx: &egui::Context, code: &str) {
        if !self.mutate_settings(|s| s.language = code.to_owned()) {
            self.settings.language = code.to_owned();
        }
        i18n::set_current(code);
        ctx.send_viewport_cmd(ViewportCommand::Title(text("ShotFairy — Лента снимков")));
    }

    // ---- menus ----

    fn popup(&mut self, kind: MenuKind, entries: Vec<MenuEntry>, at: Pos2) {
        let Some(tray) = &self.tray else { return };
        let origin = window::bounds(self.hwnd).map_or((0, 0), |r| (r.x, r.y));
        let scale = self.scale();
        let x = origin.0 + (at.x * scale).round() as i32;
        let y = origin.1 + (at.y * scale).round() as i32;
        self.pending_ui.push(Pending::Menu(kind, tray.popup(entries, x, y)));
    }

    /// `OnMoreClick`
    fn more_menu(&mut self, at: Pos2) {
        let mut entries = vec![
            MenuEntry::checked(MORE_TOPMOST, text("Поверх других окон"), self.settings.stack_topmost),
            MenuEntry::Separator,
            MenuEntry::item(MORE_IMPORT_FILE, text("Импортировать файл…")),
            MenuEntry::item(MORE_IMPORT_CLIPBOARD, text("Вставить изображение из буфера")),
        ];
        if self.removed > 0 {
            entries.push(MenuEntry::item(MORE_RESTORE_REMOVED, text("Вернуть удалённый снимок")));
        }
        entries.extend([
            MenuEntry::item(MORE_NEW_SERIES, text("Новая серия")),
            MenuEntry::item(MORE_CLEAR, text("Очистить ленту")),
            MenuEntry::item(MORE_HISTORY, text("История…")),
            MenuEntry::Separator,
            MenuEntry::item(MORE_COPY_PACKAGE, text("Копировать пакет")),
            MenuEntry::item(MORE_SAVE_PACKAGE, text("Сохранить пакет…")),
            MenuEntry::item(MORE_SETTINGS, text("Настройки")),
            MenuEntry::checked(MORE_LIGHT_THEME, text("Светлая тема"), theme::is_light(&self.settings.theme)),
            MenuEntry::Submenu {
                text: text("Язык"),
                entries: i18n::LANGUAGES
                    .iter()
                    .enumerate()
                    .map(|(index, (code, name))| MenuEntry::checked(MORE_LANGUAGE + index as u32, *name, *code == i18n::current()))
                    .collect(),
            },
            MenuEntry::checked(MORE_STARTUP, text("Запускать с Windows"), shotfairy_win::startup::is_enabled()),
            MenuEntry::item(MORE_HOTKEYS, text("Справка: горячие клавиши…")),
            MenuEntry::item(MORE_ABOUT, text("О программе…")),
            MenuEntry::Separator,
            MenuEntry::item(MORE_EXIT, text("Выйти")),
        ]);
        self.popup(MenuKind::More, entries, at);
    }

    /// `OnCaptureListRightClick`
    fn card_menu(&mut self, id: Uuid, at: Pos2) {
        let entries = vec![
            MenuEntry::item(CARD_COPY, text("Копировать снимок")),
            MenuEntry::item(CARD_SAVE, text("Сохранить снимок…")),
            MenuEntry::Separator,
            MenuEntry::item(CARD_DELETE, text("Удалить")),
        ];
        self.popup(MenuKind::Card(id), entries, at);
    }

    fn on_menu(&mut self, ctx: &egui::Context, kind: MenuKind, id: u32) {
        match (kind, id) {
            (MenuKind::More, MORE_TOPMOST) => self.toggle_topmost(ctx),
            (MenuKind::More, MORE_IMPORT_FILE) => {
                if !self.strip_is_full() {
                    self.import_file(ctx);
                }
            }
            (MenuKind::More, MORE_IMPORT_CLIPBOARD) => self.engine.run(|engine| engine.import_clipboard()),
            (MenuKind::More, MORE_RESTORE_REMOVED) => self.engine.run(|engine| engine.restore_removed()),
            (MenuKind::More, MORE_NEW_SERIES) => self.start_new_series(),
            (MenuKind::More, MORE_CLEAR) => self.confirm_discard(ctx, DiscardPurpose::Clear),
            (MenuKind::More, MORE_HISTORY) => self.open_history(ctx),
            (MenuKind::More, MORE_COPY_PACKAGE) => self.engine.run(|engine| engine.copy_package()),
            (MenuKind::More, MORE_SAVE_PACKAGE) => {
                if self.captures.is_empty() {
                    self.set_status(&text("Сначала сделайте снимок."), true);
                } else {
                    self.open_save_package(ctx);
                }
            }
            (MenuKind::More, MORE_SETTINGS) => self.not_ported(&text("Настройки")),
            (MenuKind::More, MORE_ABOUT) => self.not_ported(&text("О программе…")),
            (MenuKind::More, MORE_LIGHT_THEME) => self.toggle_theme(ctx),
            (MenuKind::More, MORE_STARTUP) => self.toggle_startup(ctx),
            (MenuKind::More, MORE_HOTKEYS) => self.open_help(ctx),
            (MenuKind::More, id) if (MORE_LANGUAGE..MORE_LANGUAGE + i18n::LANGUAGES.len() as u32).contains(&id) => {
                self.set_language(ctx, i18n::LANGUAGES[(id - MORE_LANGUAGE) as usize].0)
            }
            (MenuKind::More, MORE_EXIT) => self.begin_exit(ctx),
            (MenuKind::Card(capture), CARD_COPY) => self.engine.run(move |engine| {
                engine.copy_single(capture);
            }),
            (MenuKind::Card(capture), CARD_SAVE) => self.save_single_as(ctx, capture),
            (MenuKind::Card(capture), CARD_DELETE) => self.engine.run(move |engine| engine.remove(capture)),
            _ => {}
        }
    }

    fn on_tray(&mut self, ctx: &egui::Context, event: TrayEvent) {
        match event {
            TrayEvent::DoubleClick | TrayEvent::Command(TRAY_SHOW) => self.show_stack(ctx),
            TrayEvent::Command(TRAY_SETTINGS) => {
                self.show_stack(ctx);
                self.not_ported(&text("Настройки"));
            }
            TrayEvent::Command(TRAY_ABOUT) => {
                self.show_stack(ctx);
                self.not_ported(&text("О программе…"));
            }
            TrayEvent::Command(TRAY_HOW_TO) => self.not_ported(&text("Как пользоваться")),
            TrayEvent::Command(TRAY_CAPTURE) => self.capture_loop(ctx),
            TrayEvent::Command(TRAY_EXIT) => self.begin_exit(ctx),
            TrayEvent::Command(TRAY_STARTUP) => self.toggle_startup(ctx),
            TrayEvent::Command(TRAY_HOTKEYS) => self.open_help(ctx),
            TrayEvent::Command(_) => {}
        }
    }

    // ---- event pumps ----

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                UiEvent::Captures { captures, pending, removed } => {
                    self.thumbs.retain(|id, _| captures.iter().any(|c| c.id == *id));
                    self.captures = captures;
                    self.pending = pending;
                    self.removed = removed;
                }
                UiEvent::Toast(toast) => self.show_toast(toast),
                UiEvent::HideToast => self.toast = None,
                UiEvent::Status { text, error } => self.set_status(&text, error),
                UiEvent::Sound(sound) => self.play(sound),
                UiEvent::Notify(message) => {
                    if let Some(tray) = &self.tray {
                        tray.balloon("ShotFairy", &message);
                    }
                }
                UiEvent::ScrollToEnd => self.scroll_request = Some(f32::INFINITY),
                UiEvent::Finished(Finished::ShowStack) => {
                    self.busy = false;
                    self.show_stack(ctx);
                }
                UiEvent::Finished(Finished::Restored { after_crash }) => {
                    self.loaded = true;
                    let height = self.desired_size(ctx).y;
                    self.place_strip_initially(height);
                    self.show_stack(ctx);
                    if after_crash {
                        self.show_toast(Toast {
                            text: text("Снимки восстановлены после сбоя"),
                            action: None,
                            lifetime: APPLIED_NOTICE_LIFETIME,
                            emphasized: false,
                        });
                    }
                }
                UiEvent::History(event) => {
                    // Without the window there is nothing to show.
                    if let Some(history) = self.history.as_mut() {
                        history.state.apply(event);
                    }
                }
                UiEvent::Finished(Finished::ExitReady) => {
                    self.allow_close = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        while let Ok(event) = self.app_events.try_recv() {
            match event {
                AppEvent::Hotkey(id) => {
                    if self.capture_blocked(&format!("hotkey {id}")) {
                        continue;
                    }
                    match id.as_str() {
                        "capture" => match self.editor.as_mut() {
                            Some((editor, _)) => {
                                editor.request_commit_next();
                            }
                            None => self.capture_loop(ctx),
                        },
                        "fullscreen-save" => self.capture_fullscreen(),
                        "new-series" => self.start_new_series(),
                        _ => {}
                    }
                }
                AppEvent::Tray(event) => self.on_tray(ctx, event),
                AppEvent::Activate => {
                    self.show_stack(ctx);
                    window::activate(self.hwnd);
                }
            }
        }
        let mut still = Vec::new();
        for pending in std::mem::take(&mut self.pending_ui) {
            match pending {
                Pending::Menu(kind, answer) => match answer.try_recv() {
                    Ok(Some(id)) => self.on_menu(ctx, kind, id),
                    Ok(None) | Err(TryRecvError::Disconnected) => {}
                    Err(TryRecvError::Empty) => still.push(Pending::Menu(kind, answer)),
                },
                Pending::Files(answer) => match answer.try_recv() {
                    Ok(paths) => {
                        self.resume_topmost(ctx);
                        if !paths.is_empty() {
                            self.engine.run(move |engine| engine.import_files(paths));
                        }
                    }
                    Err(TryRecvError::Disconnected) => self.resume_topmost(ctx),
                    Err(TryRecvError::Empty) => still.push(Pending::Files(answer)),
                },
                Pending::SaveAs(id, answer) => match answer.try_recv() {
                    Ok(path) => {
                        self.resume_topmost(ctx);
                        if let Some(path) = path {
                            self.engine.run(move |engine| engine.save_single_as(id, path));
                        }
                    }
                    Err(TryRecvError::Disconnected) => self.resume_topmost(ctx),
                    Err(TryRecvError::Empty) => still.push(Pending::SaveAs(id, answer)),
                },
                Pending::Committed { copied, add_next, sent_notice } => match copied.try_recv() {
                    Ok(copied) => self.after_commit(ctx, copied, add_next, sent_notice),
                    Err(TryRecvError::Disconnected) => self.after_commit(ctx, false, false, false),
                    Err(TryRecvError::Empty) => still.push(Pending::Committed { copied, add_next, sent_notice }),
                },
            }
        }
        requeue(&mut self.pending_ui, still);
    }

    /// `OnClosing`: closing the strip hides it to the tray unless the app is exiting.
    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        self.toast = None;
        if self.exiting {
            return;
        }
        self.engine.run(|engine| {
            engine.save();
        });
        self.cloaked = true;
        window::set_cloaked(self.hwnd, true);
    }

    // ---- layout ----

    fn galley(&self, ctx: &egui::Context, text: &str, font: egui::FontId, color: Color32, wrap: f32) -> Arc<egui::Galley> {
        ctx.fonts(|fonts| fonts.layout(text.to_owned(), font, color, wrap))
    }

    fn inner_width(&self) -> f32 {
        self.width - 2.0 * (SHADOW_MARGIN + SHELL_PADDING)
    }

    fn toast_galley(&self, ctx: &egui::Context) -> Option<(Arc<egui::Galley>, Option<Arc<egui::Galley>>)> {
        let state = self.toast.as_ref()?;
        let action = state
            .toast
            .action
            .as_ref()
            .map(|(label, _)| self.galley(ctx, label, theme::font(11.0), self.theme.accent_text(), f32::INFINITY));
        let action_width = action.as_ref().map_or(0.0, |g| g.size().x + 8.0);
        let wrap = (self.inner_width() - 4.0 - 16.0 - action_width).max(40.0);
        Some((self.galley(ctx, &state.toast.text, theme::font(11.0), self.theme.text(), wrap), action))
    }

    fn status_galley(&self, ctx: &egui::Context) -> Option<Arc<egui::Galley>> {
        (!self.status.is_empty()).then(|| self.galley(ctx, &self.status, theme::font(11.0), STATUS_COLOR, self.inner_width() - 4.0))
    }

    /// The window size the content asks for (`SizeToContent="Height"`).
    fn desired_size(&self, ctx: &egui::Context) -> egui::Vec2 {
        if self.capsule.is_some() {
            return vec2(self.capsule_width.max(120.0) + 2.0 * SHADOW_MARGIN, CAPSULE_HEIGHT + 2.0 * SHADOW_MARGIN);
        }
        let toast = self.toast_galley(ctx).map_or(0.0, |(g, a)| 8.0 + 10.0 + g.size().y.max(a.map_or(0.0, |a| a.size().y)));
        let status = self.status_galley(ctx).map_or(0.0, |g| g.size().y);
        let shell = SHELL_PADDING
            + HEADER_HEIGHT
            + LIST_MARGIN_TOP
            + self.list_height()
            + LIST_MARGIN_BOTTOM
            + BUTTON_HEIGHT
            + toast
            + 8.0
            + status
            + SHELL_PADDING;
        vec2(self.width, shell + 2.0 * SHADOW_MARGIN)
    }

    fn size_window(&mut self, ctx: &egui::Context) {
        let size = self.desired_size(ctx);
        if self.sent_size != Some(size) {
            self.sent_size = Some(size);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
    }

    // ---- drawing ----

    fn icon_button(&mut self, ui: &mut egui::Ui, rect: Rect, icon: &str, size: f32, id: &str) -> egui::Response {
        let response = ui.interact(rect, Id::new(("icon-button", id)), Sense::click());
        let painter = ui.painter();
        let mut color = self.theme.muted();
        if response.hovered() {
            let fill = if response.is_pointer_button_down_on() { &self.theme.palette.pressed } else { &self.theme.palette.hover };
            painter.rect_filled(rect, 8, theme::solid(fill));
            color = self.theme.text();
        }
        painter.text(rect.center(), Align2::CENTER_CENTER, icon, theme::icon(size), color);
        response
    }

    fn draw_header(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let mut x = rect.min.x;
        let mid = rect.center().y;
        if let Some(logo) = &self.logo {
            painter.image(logo.id(), Rect::from_center_size(pos2(x + 8.0, mid), vec2(16.0, 16.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            x += 22.0;
        }
        let name = painter.text(pos2(x, mid), Align2::LEFT_CENTER, "ShotFairy", theme::semibold(12.0), self.theme.text());
        x = name.max.x + 7.0;
        let count = self.galley(&ctx, &self.pending.to_string(), theme::font(11.0), self.theme.muted(), f32::INFINITY);
        let badge = Rect::from_min_size(pos2(x, mid - count.size().y / 2.0 - 2.0), count.size() + vec2(10.0, 4.0));
        painter.rect_filled(badge, 8, theme::solid(&self.theme.palette.elevated));
        painter.galley(badge.min + vec2(5.0, 2.0), count, self.theme.muted());

        let button = |index: usize| Rect::from_min_size(pos2(rect.max.x - 22.0 * (5 - index) as f32, mid - 11.0), vec2(22.0, 22.0));
        if self.icon_button(ui, button(0), glyph::NEW_FOLDER, 13.0, "new-series").on_hover_text(text("Новая серия")).clicked() {
            self.start_new_series();
        }
        if self.icon_button(ui, button(1), glyph::DELETE, 13.0, "clear").on_hover_text(text("Очистить ленту")).clicked() {
            self.confirm_discard(&ctx, DiscardPurpose::Clear);
        }
        let more = self.icon_button(ui, button(2), glyph::MORE, 13.0, "more").on_hover_text(text("Ещё"));
        if more.clicked() {
            self.more_menu(more.rect.left_bottom());
        }
        if self.icon_button(ui, button(3), glyph::CHROME_MINIMIZE, 12.0, "capsule").on_hover_text(text("Свернуть в капсулу")).clicked() {
            self.collapse_to_capsule();
        }
        if self.icon_button(ui, button(4), glyph::CHROME_CLOSE, 12.0, "hide").on_hover_text(text("Свернуть")).clicked() {
            self.toast = None;
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, capture: &Capture) -> egui::TextureId {
        let key = Arc::as_ptr(&capture.image) as usize;
        if let Some(thumb) = self.thumbs.get(&capture.id).filter(|t| t.image == key) {
            return thumb.texture.id();
        }
        let image = &capture.image;
        let target = 400.0_f32;
        let factor = (target / image.width.max(1) as f32).min(1.0);
        let (w, h) = (((image.width as f32 * factor).round() as u32).max(1), ((image.height as f32 * factor).round() as u32).max(1));
        let pixels = match image::RgbaImage::from_raw(image.width, image.height, image.data.clone()) {
            Some(buffer) if factor < 1.0 => image::imageops::thumbnail(&buffer, w, h).into_raw(),
            Some(buffer) => buffer.into_raw(),
            None => vec![0; (w * h * 4) as usize],
        };
        let (w, h) = if factor < 1.0 { (w, h) } else { (image.width, image.height) };
        let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
        let texture = ctx.load_texture(format!("thumb-{}", capture.id), color, egui::TextureOptions::LINEAR);
        let id = texture.id();
        self.thumbs.insert(capture.id, Thumb { image: key, texture });
        id
    }

    /// One card of the `CaptureList` item template.
    fn draw_card(&mut self, ui: &mut egui::Ui, capture: &Capture, rect: Rect, hovered: bool) -> bool {
        let ctx = ui.ctx().clone();
        let texture = self.thumb(&ctx, capture);
        let painter = ui.painter().clone();
        let shadow = egui::epaint::Shadow { offset: [0, 6], blur: 12, spread: 0, color: Color32::from_black_alpha(89) };
        painter.add(shadow.as_shape(rect, CornerRadius::same(11)));
        painter.rect_filled(rect, 11, theme::solid(&self.theme.palette.elevated));
        let content_opacity = if capture.is_sent { 0.45 } else { 1.0 };
        let inner = rect.shrink(1.0);
        let image_size = vec2(capture.image.width as f32, capture.image.height as f32);
        let (target, uv) = if capture.kind == CaptureKind::Fullscreen {
            let scale = (inner.width() / image_size.x).min(inner.height() / image_size.y);
            (Rect::from_center_size(inner.center(), image_size * scale), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)))
        } else {
            let scale = (inner.width() / image_size.x).max(inner.height() / image_size.y);
            let shown = vec2(inner.width() / (image_size.x * scale), inner.height() / (image_size.y * scale));
            (inner, Rect::from_center_size(pos2(0.5, 0.5), shown))
        };
        let tint = Color32::WHITE.gamma_multiply(0.86 * content_opacity);
        painter.add(egui::epaint::RectShape::filled(target, 10, tint).with_texture(texture, uv));
        // The top gradient behind the label row.
        let band = Rect::from_min_size(inner.min, vec2(inner.width(), 30.0));
        let mut mesh = egui::Mesh::default();
        let top = Color32::from_rgba_unmultiplied(0x14, 0x1E, 0x1E, 0x8C).gamma_multiply(content_opacity);
        let mid = Color32::from_rgba_unmultiplied(0x14, 0x1E, 0x1E, 0x47).gamma_multiply(content_opacity);
        let rows = [(0.0, top), (0.6, mid), (1.0, Color32::TRANSPARENT)];
        for (y, color) in rows {
            let yy = band.min.y + band.height() * y;
            mesh.colored_vertex(pos2(band.min.x, yy), color);
            mesh.colored_vertex(pos2(band.max.x, yy), color);
        }
        for i in 0..2u32 {
            let base = i * 2;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
        painter.add(Shape::mesh(mesh));

        let border = if hovered {
            &self.theme.palette.text_faint
        } else if capture.is_sent {
            &self.theme.palette.surface_line
        } else {
            &self.theme.palette.elevated_line
        };
        painter.rect_stroke(rect, 11, Stroke::new(1.0, theme::solid(border)), StrokeKind::Inside);

        // Label badge, note count and chips.
        let row_y = band.center().y;
        let badge = Rect::from_center_size(pos2(inner.min.x + 7.0 + 10.0, row_y), vec2(20.0, 20.0));
        if capture.is_sent {
            painter.circle_filled(badge.center(), 10.0, Color32::from_rgb(0x4A, 0x55, 0x63));
            let c = badge.center();
            let check = [pos2(c.x - 4.5, c.y + 0.5), pos2(c.x - 1.5, c.y + 3.5), pos2(c.x + 4.5, c.y - 2.5)];
            painter.add(Shape::line(check.to_vec(), Stroke::new(1.8, Color32::WHITE)));
        } else {
            let accent = self.theme.accent.accent;
            self.theme.fill(&ctx, &painter, badge, 10, &accent, 1.0);
            painter.text(badge.center(), Align2::CENTER_CENTER, &capture.display_label, theme::bold(11.0), Color32::WHITE);
        }
        let icon = painter.text(pos2(badge.max.x + 7.0, row_y), Align2::LEFT_CENTER, glyph::COMMENT, theme::icon(11.0), Color32::WHITE);
        painter.text(pos2(icon.max.x + 4.0, row_y), Align2::LEFT_CENTER, capture.note_count().to_string(), theme::font(11.0), Color32::WHITE);
        let chip = match capture.kind {
            CaptureKind::Fullscreen => Some((glyph::MONITOR, text("экран"))),
            CaptureKind::Import => Some((glyph::PAGE, text("импорт"))),
            _ => None,
        };
        if let Some((chip_icon, label)) = chip {
            let chip_color = Color32::from_rgb(0xDC, 0xE3, 0xED);
            let label = self.galley(&ctx, &label, theme::font(11.0), chip_color, f32::INFINITY);
            let width = 6.0 + 12.0 + 4.0 + label.size().x + 6.0;
            let chip_rect = Rect::from_min_size(pos2(inner.max.x - 7.0 - width, row_y - 8.0), vec2(width, 16.0));
            painter.rect_filled(chip_rect, 8, Color32::from_rgba_unmultiplied(255, 255, 255, 0x1F));
            painter.text(pos2(chip_rect.min.x + 6.0, row_y), Align2::LEFT_CENTER, chip_icon, theme::icon(11.0), chip_color);
            painter.galley(pos2(chip_rect.min.x + 22.0, row_y - label.size().y / 2.0), label, chip_color);
        }
        hovered
    }

    fn draw_list(&mut self, ui: &mut egui::Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        if self.captures.is_empty() {
            let hint = if self.settings.capture_enabled {
                i18n::format(&text("Нажми {0} или «Новый снимок»"), &[&hotkeys::find(&self.settings.capture_id, hotkeys::DEFAULT_CAPTURE_ID).label])
            } else {
                text("Нажми «Новый снимок»")
            };
            let galley = self.galley(&ctx, &hint, theme::font(12.0), self.theme.muted(), area.width() - 20.0);
            let galley = ctx.fonts(|f| {
                let mut job = (*galley.job).clone();
                job.halign = egui::Align::Center;
                f.layout_job(job)
            });
            ui.painter().galley(pos2(area.center().x, area.center().y - galley.size().y / 2.0), galley, self.theme.muted());
            return;
        }
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let captures = self.captures.clone();
        let count = captures.len();
        let card_width = area.width() - LIST_PADDING_LEFT - LIST_PADDING_RIGHT;

        // Expansion of the hovered card that is covered by the next one.
        let now = Instant::now();
        let hovered_id = self.hover.as_ref().map(|h| h.id);
        let reveal_ready = self.hover.as_ref().is_some_and(|h| now.duration_since(h.since) >= EXPAND_REVEAL_DELAY);
        if self.hover.is_some() && !reveal_ready {
            ctx.request_repaint_after(EXPAND_REVEAL_DELAY);
        }
        let expansions: Vec<f32> = captures
            .iter()
            .enumerate()
            .map(|(index, capture)| {
                let target = if Some(capture.id) == hovered_id && index + 1 < count && reveal_ready { 1.0 } else { 0.0 };
                ctx.animate_value_with_time(Id::new(("card-expand", capture.id)), target, EXPAND_REVEAL_SECONDS)
            })
            .collect();
        let content_height =
            LIST_TOP_PADDING + expansions.iter().map(|e| CARD_PITCH + e * CARD_OVERLAP).sum::<f32>() + CARD_OVERLAP + LIST_BOTTOM_PADDING;
        let max_offset = (content_height - area.height()).max(0.0);
        if let Some(request) = self.scroll_request.take() {
            self.scroll_offset = request.min(max_offset);
        }
        let wheel = if pointer.is_some_and(|p| area.contains(p)) { ctx.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
        if wheel != 0.0 {
            self.scroll_offset -= wheel;
            self.play(Sound::Tick);
        }
        self.scroll_offset = self.scroll_offset.clamp(0.0, max_offset);

        let mut tops = Vec::with_capacity(count);
        let mut y = area.min.y + LIST_TOP_PADDING - self.scroll_offset;
        for expansion in &expansions {
            tops.push(y);
            y += CARD_PITCH + expansion * CARD_OVERLAP;
        }
        let card_rect = |index: usize| Rect::from_min_size(pos2(area.min.x + LIST_PADDING_LEFT, tops[index]), vec2(card_width, CARD_HEIGHT));
        // The top-most card under the pointer (later cards cover earlier ones).
        let under_pointer = pointer
            .filter(|p| area.contains(*p))
            .and_then(|p| (0..count).rev().find(|&i| card_rect(i).contains(p)));

        // Hover bookkeeping with the tick sound (`OnCaptureThumbMouseEnter`).
        let hovered_now = under_pointer.map(|i| captures[i].id);
        if hovered_now != hovered_id && self.drag.is_none() {
            self.hover = hovered_now.map(|id| Hover { id, since: now });
            if hovered_now.is_some() {
                self.play(Sound::Tick);
            }
        }

        // Scroll the revealed card into view (`ScrollCardIntoView`).
        if let Some(index) = hovered_now.and_then(|id| captures.iter().position(|c| c.id == id)) {
            if expansions[index] > 0.99 {
                let top = tops[index] - area.min.y;
                let delta = card_scroll_delta(top, CARD_HEIGHT, area.height(), self.scroll_offset, pointer.map(|p| p.y - area.min.y));
                if delta != 0.0 {
                    self.scroll_offset = (self.scroll_offset + delta).clamp(0.0, max_offset);
                }
            }
        }

        let clip = ui.clip_rect();
        ui.set_clip_rect(area.intersect(clip));
        let mut open = None;
        let mut menu = None;
        let mut delete = None;
        for (index, capture) in captures.iter().enumerate() {
            let rect = card_rect(index);
            if rect.max.y < area.min.y || rect.min.y > area.max.y {
                continue;
            }
            let hovered = under_pointer == Some(index);
            self.draw_card(ui, capture, rect, hovered);
            let visible = if index + 1 < count { Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y.min(tops[index + 1]))) } else { rect };
            let response = ui.interact(visible.intersect(area), Id::new(("card", capture.id)), Sense::click_and_drag());
            // The delete cross shows on hover.
            let cross = Rect::from_min_size(pos2(rect.max.x - 5.0 - 24.0, rect.min.y + 5.0), vec2(24.0, 24.0));
            if hovered {
                let cross_response = ui.interact(cross, Id::new(("card-delete", capture.id)), Sense::click());
                let fill = if cross_response.is_pointer_button_down_on() {
                    Color32::from_rgba_unmultiplied(0x22, 0x29, 0x32, 0xE6)
                } else if cross_response.hovered() {
                    Color32::from_rgba_unmultiplied(0x2A, 0x31, 0x3C, 0xE6)
                } else {
                    Color32::from_rgba_unmultiplied(0x0F, 0x12, 0x18, 0xCC)
                };
                let color = if cross_response.hovered() { Color32::WHITE } else { Color32::from_rgb(0xD9, 0xDE, 0xE8) };
                let painter = ui.painter();
                painter.circle_filled(cross.center(), 12.0, fill);
                let c = cross.center();
                let stroke = Stroke::new(1.5, color);
                painter.line_segment([pos2(c.x - 4.0, c.y - 4.0), pos2(c.x + 4.0, c.y + 4.0)], stroke);
                painter.line_segment([pos2(c.x + 4.0, c.y - 4.0), pos2(c.x - 4.0, c.y + 4.0)], stroke);
                if cross_response.on_hover_text(text("Удалить")).clicked() {
                    delete = Some(capture.id);
                    continue;
                }
            }
            if response.drag_started() {
                self.drag = Some(capture.id);
            }
            if response.clicked() {
                open = Some(capture.id);
            }
            if response.secondary_clicked() {
                menu = Some((capture.id, pointer.unwrap_or(rect.center())));
            }
            if hovered && self.drag.is_none() {
                response.on_hover_text(text("Открыть снимок"));
            }
        }
        ui.set_clip_rect(clip);

        // Drag-and-drop reordering (`OnCaptureListDrop`).
        if let Some(dragged) = self.drag {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            if !ctx.input(|i| i.pointer.primary_down()) {
                self.drag = None;
                if let Some(target) = under_pointer.map(|i| captures[i].id).filter(|t| *t != dragged) {
                    self.engine.run(move |engine| engine.reorder(dragged, target));
                }
            }
        }
        if let Some(id) = delete {
            self.hover = None;
            self.engine.run(move |engine| engine.remove(id));
        } else if let Some(id) = open {
            self.open_capture(&ctx, id);
        }
        if let Some((id, at)) = menu {
            self.card_menu(id, at);
        }

        // The thin scroll bar on the right edge.
        if max_offset > 0.0 {
            let bar_hover = pointer.is_some_and(|p| p.x >= area.max.x - 12.0 && area.contains(p));
            let width = if bar_hover { 6.0 } else { 3.0 };
            let track = Rect::from_min_max(pos2(area.max.x - 2.0 - width, area.min.y + 2.0), pos2(area.max.x - 2.0, area.max.y - 2.0));
            let thumb_height = (track.height() * area.height() / content_height).max(16.0);
            let thumb_top = track.min.y + (track.height() - thumb_height) * (self.scroll_offset / max_offset);
            let thumb = Rect::from_min_size(pos2(track.min.x, thumb_top), vec2(width, thumb_height));
            let brush = if bar_hover { &self.theme.palette.scroll_thumb_hover } else { &self.theme.palette.scroll_thumb };
            ui.painter().rect_filled(thumb, 2, theme::solid(brush));
        }
    }

    /// `OnOpenCaptureClick`: the editor arrives in phase 9.
    /// `OnOpenCaptureClick`
    fn open_capture(&mut self, ctx: &egui::Context, id: Uuid) {
        if self.busy || self.editor.is_some() {
            return;
        }
        let Some(index) = self.captures.iter().position(|c| c.id == id) else { return };
        let capture = self.captures[index].clone();
        let capture_index = self.captures[..index].iter().filter(|c| !c.is_sent).count();
        self.busy = true;
        self.hide_for_capture();
        match self.take_frame() {
            Some(frame) => {
                let editor = Editor::open(frame, capture_index, Some(&capture), self.engine.clone(), &self.settings, self.settings_path.clone(), None);
                self.editor = Some((editor, EditorTarget::Existing { before: capture.to_core() }));
            }
            None => self.end_capture(ctx),
        }
    }

    /// Opens a capture of an archived series in the editor.
    fn edit_history_capture(&mut self, ctx: &egui::Context, series: Uuid, capture: Capture, capture_index: usize) {
        self.busy = true;
        self.hide_for_capture();
        match self.take_frame() {
            Some(frame) => {
                let editor = Editor::open(frame, capture_index, Some(&capture), self.engine.clone(), &self.settings, self.settings_path.clone(), Some(series));
                self.editor = Some((editor, EditorTarget::History { series, before: capture.to_core() }));
            }
            None => self.end_capture(ctx),
        }
    }

    fn stack_button(&mut self, ui: &mut egui::Ui, rect: Rect) -> egui::Response {
        let ctx = ui.ctx().clone();
        let response = ui.interact(rect, Id::new("capture-button"), Sense::click());
        let painter = ui.painter().clone();
        if response.hovered() {
            painter.rect_filled(rect, 10, theme::solid(&self.theme.palette.hover));
            painter.rect_stroke(rect, 10, Stroke::new(1.0, theme::solid(&self.theme.palette.elevated_line)), StrokeKind::Inside);
        } else {
            let accent = self.theme.accent.accent;
            self.theme.fill(&ctx, &painter, rect, 10, &accent, 1.0);
        }
        let label = self.galley(&ctx, &text("Новый снимок"), theme::semibold(12.0), Color32::WHITE, f32::INFINITY);
        let icon = self.galley(&ctx, glyph::CAMERA, theme::icon(15.0), Color32::WHITE, f32::INFINITY);
        let total = icon.size().x + 7.0 + label.size().x;
        let x = rect.center().x - total / 2.0;
        painter.galley(pos2(x, rect.center().y - icon.size().y / 2.0), icon.clone(), Color32::WHITE);
        painter.galley(pos2(x + icon.size().x + 7.0, rect.center().y - label.size().y / 2.0), label, Color32::WHITE);
        response
    }

    fn draw_toast(&mut self, ui: &mut egui::Ui, rect: Rect, galley: Arc<egui::Galley>, action: Option<Arc<egui::Galley>>, opacity: f32) {
        let ctx = ui.ctx().clone();
        let Some(state) = &self.toast else { return };
        let emphasized = state.toast.emphasized;
        let action_kind = state.toast.action.as_ref().map(|(_, kind)| *kind);
        let painter = ui.painter().clone();
        if emphasized {
            let accent = self.theme.accent.accent;
            self.theme.fill(&ctx, &painter, rect, 8, &accent, opacity);
        } else {
            painter.rect_filled(rect, 8, theme::solid(&self.theme.palette.elevated).gamma_multiply(opacity));
        }
        let text_color = if emphasized { Color32::WHITE } else { self.theme.text() };
        painter.galley_with_override_text_color(pos2(rect.min.x + 8.0, rect.center().y - galley.size().y / 2.0), galley, text_color.gamma_multiply(opacity));
        if let (Some(action), Some(kind)) = (action, action_kind) {
            let at = pos2(rect.max.x - 8.0 - action.size().x, rect.center().y - action.size().y / 2.0);
            let hit = Rect::from_min_size(at, action.size());
            let response = ui.interact(hit, Id::new("toast-action"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let color = if emphasized { Color32::WHITE } else { self.theme.accent_text() };
            painter.galley_with_override_text_color(at, action, color.gamma_multiply(opacity));
            if response.clicked() {
                self.toast = None;
                match kind {
                    ToastAction::RestoreRemoved => self.engine.run(|engine| engine.restore_removed()),
                }
            }
        }
    }

    fn toast_opacity(&mut self, ctx: &egui::Context) -> f32 {
        let Some(state) = &self.toast else { return 0.0 };
        let age = state.shown.elapsed();
        let lifetime = state.toast.lifetime;
        if age >= lifetime + TOAST_FADE {
            self.toast = None;
            return 0.0;
        }
        ctx.request_repaint_after(if age < TOAST_FADE || age >= lifetime { Duration::from_millis(16) } else { lifetime - age });
        if age < TOAST_FADE {
            age.as_secs_f32() / TOAST_FADE.as_secs_f32()
        } else if age >= lifetime {
            1.0 - (age - lifetime).as_secs_f32() / TOAST_FADE.as_secs_f32()
        } else {
            1.0
        }
    }

    fn draw_strip(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let size = self.sent_size.unwrap_or_else(|| self.desired_size(&ctx));
        let shell = Rect::from_min_size(pos2(SHADOW_MARGIN, SHADOW_MARGIN), size - vec2(2.0 * SHADOW_MARGIN, 2.0 * SHADOW_MARGIN));
        let painter = ui.painter().clone();
        let shadow_color = theme::color32(self.theme.palette.shadow_color).gamma_multiply(self.theme.palette.shadow_opacity);
        let shadow = egui::epaint::Shadow { offset: [0, 5], blur: 24, spread: 0, color: shadow_color };
        painter.add(shadow.as_shape(shell, CornerRadius::same(16)));
        let surface = self.theme.palette.surface;
        self.theme.fill(&ctx, &painter, shell, 16, &surface, 1.0);

        // Dragging the shell background moves the window (`OnShellMouseDown`).
        let background = ui.interact(shell, Id::new("shell"), Sense::click_and_drag());
        if background.drag_started() && self.resize.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let inner = shell.shrink(SHELL_PADDING);
        let mut y = inner.min.y;
        self.draw_header(ui, Rect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), HEADER_HEIGHT)));
        y += HEADER_HEIGHT + LIST_MARGIN_TOP;
        let list = Rect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), self.list_height()));
        self.draw_list(ui, list);
        y = list.max.y + LIST_MARGIN_BOTTOM;
        let button = Rect::from_min_size(pos2(inner.min.x, y), vec2(inner.width(), BUTTON_HEIGHT));
        if self.stack_button(ui, button).clicked() {
            self.capture_loop(&ctx);
        }
        y = button.max.y;
        let opacity = self.toast_opacity(&ctx);
        if let Some((galley, action)) = self.toast_galley(&ctx) {
            let height = 10.0 + galley.size().y.max(action.as_ref().map_or(0.0, |a| a.size().y));
            let rect = Rect::from_min_size(pos2(inner.min.x + 2.0, y + 8.0), vec2(inner.width() - 4.0, height));
            self.draw_toast(ui, rect, galley, action, opacity);
            y = rect.max.y;
        }
        y += 8.0;
        if let Some(status) = self.status_galley(&ctx) {
            ui.painter().galley(pos2(inner.min.x + 2.0, y), status, STATUS_COLOR);
        }
        self.draw_grips(ui, shell);
    }

    /// `WidthGrip` and `CornerGrip`.
    fn draw_grips(&mut self, ui: &mut egui::Ui, shell: Rect) {
        let ctx = ui.ctx().clone();
        let width_grip = Rect::from_min_max(pos2(shell.min.x, shell.min.y + 2.0), pos2(shell.min.x + 6.0, shell.max.y - 2.0));
        let corner_grip = Rect::from_min_size(pos2(shell.min.x, shell.max.y - 16.0), vec2(16.0, 16.0));
        let corner = (!self.captures.is_empty()).then(|| ui.interact(corner_grip, Id::new("corner-grip"), Sense::click_and_drag()));
        let edge = ui.interact(width_grip, Id::new("width-grip"), Sense::drag());
        if let Some(corner) = &corner {
            if corner.hovered() || self.resize.as_ref().is_some_and(|r| r.corner) {
                ctx.set_cursor_icon(CursorIcon::ResizeNeSw);
            }
            if corner.double_clicked() {
                self.mutate_settings(|s| s.stack_height_manual = false);
                self.resize = None;
                return;
            }
            if corner.drag_started() {
                self.begin_resize(true);
            }
        }
        if (edge.hovered() && corner.as_ref().is_none_or(|c| !c.hovered())) || self.resize.as_ref().is_some_and(|r| !r.corner) {
            ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if edge.drag_started() && self.resize.is_none() {
            self.begin_resize(false);
        }
        if self.resize.is_some() {
            if ctx.input(|i| i.pointer.primary_down()) {
                self.continue_resize();
            } else {
                self.end_resize();
            }
        }
    }

    fn pointer_dips(&self) -> Pos2 {
        let scale = self.scale();
        shotfairy_win::capture::cursor_position().map_or(Pos2::ZERO, |(x, y)| pos2(x as f32 / scale, y as f32 / scale))
    }

    /// `BeginResize`
    fn begin_resize(&mut self, corner: bool) {
        let bounds = self.bounds();
        self.resize = Some(Resize {
            corner,
            right: bounds.min.x + self.width,
            top: bounds.min.y,
            start_width: self.width,
            start_list: self.list_height(),
            chrome: self.chrome_height(),
            start_pointer: self.pointer_dips(),
            work: self.work_area(),
        });
    }

    fn continue_resize(&mut self) {
        let pointer = self.pointer_dips();
        let Some(resize) = self.resize.as_mut() else { return };
        let (left, width) = width_from_start(resize.right, resize.start_width, pointer.x - resize.start_pointer.x, resize.work.min.x);
        if resize.corner {
            let list = list_height_from_start(resize.start_list, pointer.y - resize.start_pointer.y, resize.chrome, resize.top, resize.work.max.y);
            resize.start_list = list;
            resize.start_pointer.y = pointer.y;
        }
        let top = resize.top;
        if (width - self.width).abs() > 0.01 {
            self.width = width;
        }
        self.place(left, top);
    }

    fn end_resize(&mut self) {
        let Some(resize) = self.resize.take() else { return };
        let width = self.width as f64;
        if resize.corner {
            let list = resize.start_list as f64;
            self.mutate_settings(|s| {
                s.stack_width = width;
                s.stack_height = list;
                s.stack_height_manual = true;
            });
        } else {
            self.mutate_settings(|s| s.stack_width = width);
        }
    }

    // ---- capsule ----

    /// `CollapseToCapsule`
    fn collapse_to_capsule(&mut self) {
        if self.capsule.is_some() {
            return;
        }
        let bounds = self.bounds();
        self.toast = None;
        self.capsule = Some((bounds.min.x, bounds.min.y));
        self.capsule_width = 0.0;
    }

    /// `ExpandFromCapsule`
    fn expand_from_capsule(&mut self, ctx: &egui::Context) {
        if self.capsule.take().is_none() {
            return;
        }
        let bounds = self.bounds();
        let height = self.desired_size(ctx).y;
        let target = restore_rect(Rect::from_min_size(bounds.min, vec2(self.width, height)), self.work_area());
        self.place(target.min.x, target.min.y);
    }

    fn draw_capsule(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let name = self.galley(&ctx, "ShotFairy", theme::semibold(12.0), self.theme.text(), f32::INFINITY);
        let count = self.galley(&ctx, &self.pending.to_string(), theme::font(11.0), self.theme.muted(), f32::INFINITY);
        let width = 1.0 + 6.0 + 28.0 + 7.0 + name.size().x + 7.0 + count.size().x + 12.0 + 6.0 + 28.0 + 6.0 + 1.0;
        if (width - self.capsule_width).abs() > 0.5 {
            // `PositionCapsuleAtStrip`: the capsule keeps the strip's right edge.
            let first = self.capsule_width == 0.0;
            self.capsule_width = width;
            if first {
                if let Some((left, top)) = self.capsule {
                    let right = left + self.width;
                    let capsule_left = right - (width + 2.0 * SHADOW_MARGIN);
                    self.capsule = Some((capsule_left, top));
                    self.place(capsule_left, top);
                }
            }
        }
        let rect = Rect::from_min_size(pos2(SHADOW_MARGIN, SHADOW_MARGIN), vec2(width, CAPSULE_HEIGHT));
        let shadow_color = theme::color32(self.theme.palette.shadow_color).gamma_multiply(self.theme.palette.shadow_opacity);
        painter.add(egui::epaint::Shadow { offset: [0, 4], blur: 18, spread: 0, color: shadow_color }.as_shape(rect, CornerRadius::same(22)));
        let surface = self.theme.palette.surface;
        self.theme.fill(&ctx, &painter, rect, 22, &surface, 1.0);
        painter.rect_stroke(rect, 22, Stroke::new(1.0, theme::solid(&self.theme.palette.surface_line)), StrokeKind::Inside);
        let body = ui.interact(rect, Id::new("capsule"), Sense::click_and_drag());
        if body.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let mid = rect.center().y;
        let mut x = rect.min.x + 7.0;
        let dot = Rect::from_min_size(pos2(x, mid - 14.0), vec2(28.0, 28.0));
        let accent = self.theme.accent.accent;
        self.theme.fill(&ctx, &painter, dot, 14, &accent, 1.0);
        painter.text(dot.center(), Align2::CENTER_CENTER, glyph::CAMERA, theme::icon(15.0), Color32::WHITE);
        x = dot.max.x + 7.0;
        painter.galley(pos2(x, mid - name.size().y / 2.0), name.clone(), self.theme.text());
        x += name.size().x + 7.0;
        let badge = Rect::from_min_size(pos2(x, mid - count.size().y / 2.0 - 2.0), count.size() + vec2(12.0, 4.0));
        painter.rect_filled(badge, 8, theme::solid(&self.theme.palette.elevated));
        painter.galley(badge.min + vec2(6.0, 2.0), count, self.theme.muted());
        let expand = Rect::from_min_size(pos2(badge.max.x + 6.0, mid - 14.0), vec2(28.0, 28.0));
        let response = ui.interact(expand, Id::new("capsule-expand"), Sense::click()).on_hover_text(text("Развернуть ленту"));
        if response.hovered() {
            painter.rect_filled(expand, 14, theme::solid(&self.theme.palette.hover));
        }
        let c = expand.center();
        let chevron = vec![pos2(c.x - 6.0, c.y + 2.5), pos2(c.x, c.y - 2.5), pos2(c.x + 6.0, c.y + 2.5)];
        painter.add(Shape::line(chevron, Stroke::new(1.4, self.theme.muted())));
        if response.clicked() {
            self.expand_from_capsule(&ctx);
        }
    }

    // ---- discard dialog ----

    /// `DiscardSessionWindow` as a borderless always-on-top viewport.
    fn show_discard_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.discard else { return };
        let purpose = dialog.purpose;
        let place = !dialog.placed;
        let owner = self.bounds();
        let size = vec2(430.0, 230.0);
        let mut builder = egui::ViewportBuilder::default()
            .with_title("ShotFairy")
            .with_inner_size(size)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top();
        if place {
            let work = self.work_area();
            let at = pos2(owner.center().x - size.x / 2.0, owner.center().y - size.y / 2.0);
            let at = pos2(at.x.clamp(work.min.x, (work.max.x - size.x).max(work.min.x)), at.y.clamp(work.min.y, (work.max.y - size.y).max(work.min.y)));
            builder = builder.with_position(at);
        }
        let mut outcome: Option<bool> = None;
        let mut do_not_ask = dialog.do_not_ask;
        let accent = self.theme.accent_color();
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("discard-session"), builder, |ctx, _class| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let rect = ui.max_rect().shrink(1.0);
                let painter = ui.painter();
                painter.rect_filled(rect, 16, Color32::from_rgb(0x17, 0x1B, 0x22));
                painter.rect_stroke(rect, 16, Stroke::new(1.0, Color32::from_rgb(0x35, 0x40, 0x52)), StrokeKind::Inside);
                let header = ui.interact(Rect::from_min_size(rect.min, vec2(rect.width(), 60.0)), Id::new("discard-drag"), Sense::drag());
                if header.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let content = rect.shrink(24.0);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
                child.spacing_mut().item_spacing.y = 0.0;
                child.label(egui::RichText::new(text("Очистить ленту?")).font(theme::semibold(21.0)).color(Color32::from_rgb(0xEE, 0xF2, 0xF8)));
                child.add_space(14.0);
                child.label(
                    egui::RichText::new(text("Серия будет сохранена в истории (меню ••• → «История…»)."))
                        .font(theme::font(12.0))
                        .color(Color32::from_rgb(0x9A, 0xA6, 0xB6)),
                );
                child.add_space(18.0);
                child.checkbox(&mut do_not_ask, egui::RichText::new(text("Больше не спрашивать")).font(theme::font(12.0)));
                child.add_space(20.0);
                let confirm_label = match purpose {
                    DiscardPurpose::Clear => text("Очистить ленту"),
                    DiscardPurpose::Exit => text("Выйти"),
                    DiscardPurpose::OpenSeries(_) => text("Открыть на ленте"),
                };
                child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                    let discard = row.add(
                        egui::Button::new(egui::RichText::new(confirm_label).font(theme::semibold(12.0)).color(Color32::WHITE))
                            .fill(accent)
                            .corner_radius(7)
                            .min_size(vec2(96.0, 34.0)),
                    );
                    row.add_space(8.0);
                    let cancel = row.add(
                        egui::Button::new(egui::RichText::new(text("Отмена")).font(theme::font(12.0)).color(Color32::WHITE))
                            .fill(Color32::TRANSPARENT)
                            .corner_radius(7)
                            .min_size(vec2(96.0, 34.0)),
                    );
                    if discard.clicked() {
                        outcome = Some(true);
                    }
                    if cancel.clicked() {
                        outcome = Some(false);
                    }
                });
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    outcome = Some(false);
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                    outcome = Some(true);
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    outcome = Some(false);
                }
            });
        });
        if let Some(dialog) = self.discard.as_mut() {
            dialog.do_not_ask = do_not_ask;
            dialog.placed = true;
        }
        let Some(confirmed) = outcome else { return };
        self.discard = None;
        self.resume_topmost(ctx);
        if confirmed {
            if do_not_ask {
                self.mutate_settings(|s| s.confirm_session_discard = false);
            }
            self.after_discard_confirmed(ctx, purpose);
        } else if purpose == DiscardPurpose::Exit {
            self.exiting = false;
            self.show_stack(ctx);
        }
    }
}

impl StripApp {
    /// `SavePackageAsAsync`: opens `SavePackageWindow`; the engine saves after the dialog.
    fn open_save_package(&mut self, ctx: &egui::Context) {
        if self.save_package.is_some() {
            return;
        }
        let now = chrono::Local::now();
        self.suspend_topmost(ctx);
        self.save_package = Some(SavePackageDialog {
            directory: self.settings.package_directory().to_owned(),
            create_subfolder: self.settings.package_create_subfolder,
            folder_name: format!("ShotFairy-{}", now.format("%Y%m%d-%H%M%S")),
            now,
            error: None,
            placed: false,
            browsing: None,
        });
    }

    /// `SavePackageWindow` as a borderless always-on-top viewport.
    fn show_save_package_dialog(&mut self, ctx: &egui::Context) {
        let owner = self.bounds();
        let work = self.work_area();
        let accent = self.theme.accent_color();
        let Some(dialog) = self.save_package.as_mut() else { return };
        if let Some(answer) = &dialog.browsing {
            match answer.try_recv() {
                Ok(folder) => {
                    if let Some(folder) = folder {
                        dialog.directory = folder.display().to_string();
                    }
                    dialog.browsing = None;
                }
                Err(TryRecvError::Disconnected) => dialog.browsing = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let size = vec2(470.0, 470.0);
        let mut builder = egui::ViewportBuilder::default()
            .with_title("ShotFairy")
            .with_inner_size(size)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top();
        if !dialog.placed {
            let at = pos2(owner.center().x - size.x / 2.0, owner.center().y - size.y / 2.0);
            let at = pos2(at.x.clamp(work.min.x, (work.max.x - size.x).max(work.min.x)), at.y.clamp(work.min.y, (work.max.y - size.y).max(work.min.y)));
            builder = builder.with_position(at);
        }
        let foreground = Color32::from_rgb(0xEE, 0xF2, 0xF8);
        let muted = Color32::from_rgb(0x9A, 0xA6, 0xB6);
        fn field(value: &mut String) -> egui::TextEdit<'_> {
            egui::TextEdit::singleline(value)
                .font(theme::font(12.0))
                .text_color(Color32::from_rgb(0xEE, 0xF2, 0xF8))
                .background_color(Color32::from_rgb(0x25, 0x2B, 0x35))
                .margin(egui::Margin::symmetric(10, 7))
        }
        let plain_button = |label: &str| {
            egui::Button::new(egui::RichText::new(label).font(theme::font(12.0)).color(Color32::WHITE))
                .fill(Color32::TRANSPARENT)
                .corner_radius(7)
                .min_size(vec2(96.0, 34.0))
        };
        let mut outcome: Option<bool> = None;
        let mut browse = false;
        let browsing = dialog.browsing.is_some();
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("save-package"), builder, |ctx, _class| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let rect = ui.max_rect().shrink(1.0);
                let painter = ui.painter();
                painter.rect_filled(rect, 16, Color32::from_rgb(0x17, 0x1B, 0x22));
                painter.rect_stroke(rect, 16, Stroke::new(1.0, Color32::from_rgb(0x35, 0x40, 0x52)), StrokeKind::Inside);
                let header = ui.interact(Rect::from_min_size(rect.min, vec2(rect.width() - 60.0, 70.0)), Id::new("save-package-drag"), Sense::drag());
                if header.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let content = rect.shrink(24.0);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
                child.spacing_mut().item_spacing.y = 0.0;
                child.horizontal(|row| {
                    row.label(egui::RichText::new(text("Сохранить пакет")).font(theme::semibold(21.0)).color(foreground));
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        let (close_rect, close) = row.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                        let close = close.on_hover_text(text("Закрыть"));
                        if close.hovered() {
                            row.painter().rect_filled(close_rect, 7, Color32::from_rgb(0x2A, 0x32, 0x40));
                        }
                        let cross = Rect::from_center_size(close_rect.center(), vec2(11.0, 11.0));
                        let stroke = Stroke::new(1.5, foreground);
                        row.painter().line_segment([cross.left_top(), cross.right_bottom()], stroke);
                        row.painter().line_segment([cross.right_top(), cross.left_bottom()], stroke);
                        if close.clicked() {
                            outcome = Some(false);
                        }
                    });
                });
                child.add_space(20.0);
                child.add_enabled_ui(!browsing, |child| {
                    child.label(egui::RichText::new(text("Куда")).font(theme::font(12.0)).color(foreground));
                    child.add_space(7.0);
                    child.horizontal(|row| {
                        let browse_button = plain_button(&text("Обзор…")).min_size(vec2(0.0, 34.0));
                        let browse_width = 90.0;
                        row.add(field(&mut dialog.directory).desired_width(row.available_width() - browse_width - 6.0 - 20.0));
                        row.add_space(6.0);
                        if row.add(browse_button).clicked() {
                            browse = true;
                        }
                    });
                    child.add_space(16.0);
                    child.checkbox(&mut dialog.create_subfolder, egui::RichText::new(text("Создать подпапку")).font(theme::font(12.0)).color(foreground));
                    child.add_space(14.0);
                    child.add_enabled_ui(dialog.create_subfolder, |child| {
                        child.label(egui::RichText::new(text("Имя папки")).font(theme::font(12.0)).color(foreground));
                        child.add_space(7.0);
                        child.add(field(&mut dialog.folder_name).desired_width(f32::INFINITY));
                    });
                });
                child.add_space(14.0);
                child.label(egui::RichText::new(text("В папку лягут снимки и prompt.md, текст с комментариями для ИИ")).font(theme::font(12.0)).color(muted));
                child.add_space(6.0);
                child.label(egui::RichText::new(text("Снимки в пакете нумеруются заново: A, B, C…")).font(theme::font(12.0)).color(muted));
                if let Some(error) = &dialog.error {
                    child.add_space(12.0);
                    child.label(egui::RichText::new(error).font(theme::font(12.0)).color(STATUS_COLOR));
                }
                child.add_space(20.0);
                child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                    let save = row.add_enabled(
                        !browsing,
                        egui::Button::new(egui::RichText::new(text("Сохранить")).font(theme::semibold(12.0)).color(Color32::WHITE))
                            .fill(accent)
                            .corner_radius(7)
                            .min_size(vec2(96.0, 34.0)),
                    );
                    row.add_space(8.0);
                    let cancel = row.add(plain_button(&text("Отмена")));
                    if save.clicked() {
                        outcome = Some(true);
                    }
                    if cancel.clicked() {
                        outcome = Some(false);
                    }
                });
                if !browsing {
                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        outcome = Some(false);
                    }
                    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                        outcome = Some(true);
                    }
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    outcome = Some(false);
                }
            });
        });
        dialog.placed = true;
        if browse {
            // The dialog's own viewport is in the foreground when Browse is clicked: own the picker to it.
            let owner = window::foreground_window();
            let initial = if std::path::Path::new(dialog.directory.trim()).is_dir() {
                dialog.directory.trim().to_owned()
            } else {
                shotfairy_infra::paths::default_save_directory().parent().map(|p| p.display().to_string()).unwrap_or_default()
            };
            let (reply, answer) = std::sync::mpsc::channel();
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let _ = reply.send(shotfairy_win::dialog::pick_folder(owner, &text("Куда"), &initial));
                repaint.request_repaint();
            });
            dialog.browsing = Some(answer);
        }
        let Some(save) = outcome else { return };
        let choice = if save {
            match SavePackageChoice::from_fields(&dialog.directory, dialog.create_subfolder, &dialog.folder_name) {
                Ok(choice) => choice,
                Err(error) => {
                    dialog.error = Some(error);
                    return;
                }
            }
        } else {
            self.save_package = None;
            self.resume_topmost(ctx);
            return;
        };
        let now = dialog.now;
        self.save_package = None;
        self.resume_topmost(ctx);
        let (directory, create_subfolder) = (choice.directory.display().to_string(), choice.create_subfolder);
        self.mutate_settings(|s| {
            s.package_save_directory = directory;
            s.package_create_subfolder = create_subfolder;
        });
        self.engine.run(move |engine| engine.save_package_as(choice, now));
    }

    fn open_help(&mut self, ctx: &egui::Context) {
        self.show_stack(ctx);
        if self.help.is_none() {
            self.help = Some(false);
        }
    }

    /// The hotkeys help sheet as a decorated, always-on-top viewport.
    fn show_help(&mut self, ctx: &egui::Context) {
        let Some(placed) = self.help else { return };
        let size = vec2(460.0, 560.0);
        let mut builder = egui::ViewportBuilder::default()
            .with_title(text("Горячие клавиши"))
            .with_inner_size(size)
            .with_min_inner_size(vec2(320.0, 240.0))
            .with_always_on_top();
        if !placed {
            let work = self.work_area();
            builder = builder.with_position(pos2(work.center().x - size.x / 2.0, (work.center().y - size.y / 2.0).max(work.min.y)));
        }
        let sections = crate::help::sections(&self.settings);
        let visuals = self.theme.visuals();
        let background = theme::solid(&self.theme.palette.elevated);
        let (heading, muted, accent) = (self.theme.text(), self.theme.muted(), self.theme.accent_text());
        let mut close = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("hotkeys-help"), builder, |ctx, _class| {
            ctx.set_visuals(visuals.clone());
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(background).inner_margin(20.0)).show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for section in &sections {
                        ui.label(egui::RichText::new(&section.title).font(theme::semibold(15.0)).color(heading));
                        ui.add_space(6.0);
                        egui::Grid::new(&section.title).num_columns(2).spacing(vec2(18.0, 6.0)).show(ui, |grid| {
                            for (keys, action) in &section.rows {
                                grid.label(egui::RichText::new(keys).font(theme::semibold(12.0)).color(accent));
                                grid.label(egui::RichText::new(action).font(theme::font(12.0)).color(muted));
                                grid.end_row();
                            }
                        });
                        ui.add_space(16.0);
                    }
                });
            });
            close = ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape));
        });
        self.help = if close { None } else { Some(true) };
    }

    fn open_history(&mut self, ctx: &egui::Context) {
        match &self.history {
            Some(history) => history.focus(ctx),
            None => self.history = Some(HistoryWindow::new()),
        }
        self.engine.run(|engine| engine.history_list());
    }

    fn focus_history(&self, ctx: &egui::Context) {
        if let Some(history) = &self.history {
            history.focus(ctx);
        }
    }

    fn show_history(&mut self, ctx: &egui::Context) {
        let work = self.work_area();
        let Some(history) = self.history.as_mut() else { return };
        for action in history.show(ctx, &self.theme, work) {
            self.on_history_action(ctx, action);
        }
    }

    fn on_history_action(&mut self, ctx: &egui::Context, action: HistoryAction) {
        match action {
            HistoryAction::Select(id) => {
                if let Some(history) = self.history.as_mut() {
                    history.state.selected = Some(id);
                    history.state.error = None;
                }
                self.engine.run(move |engine| engine.history_load(id));
            }
            HistoryAction::SaveText { series, title, global_note, notes } => {
                self.engine.run(move |engine| engine.history_save_text(series, title, global_note, notes));
            }
            HistoryAction::EditCapture { series, capture } => {
                if self.busy || self.editor.is_some() {
                    return;
                }
                let found = self.history.as_ref().and_then(|history| history.state.open.as_ref()).filter(|(session, _)| session.id == series).and_then(
                    |(_, captures)| captures.iter().position(|c| c.id == capture).map(|index| (index, captures[index].clone())),
                );
                if let Some((index, capture)) = found {
                    self.edit_history_capture(ctx, series, capture, index);
                }
            }
            HistoryAction::AskDeleteCapture { series, capture } => {
                if let Some(history) = self.history.as_mut() {
                    let last = history.state.is_last_capture(series);
                    history.state.confirm = Some(Confirm::DeleteCapture { series, capture, last });
                }
            }
            HistoryAction::AskDeleteSeries(id) => {
                if let Some(history) = self.history.as_mut() {
                    history.state.confirm = Some(Confirm::DeleteSeries(id));
                }
            }
            HistoryAction::Confirmed => match self.history.as_mut().and_then(|history| history.state.confirm.take()) {
                Some(Confirm::DeleteSeries(id)) => self.engine.run(move |engine| engine.history_delete_series(id)),
                Some(Confirm::DeleteCapture { series, capture, .. }) => self.engine.run(move |engine| engine.history_remove_capture(series, capture)),
                None => {}
            },
            HistoryAction::Cancelled => {
                if let Some(history) = self.history.as_mut() {
                    history.state.confirm = None;
                }
            }
            HistoryAction::OpenOnStrip(id) => self.confirm_discard(ctx, DiscardPurpose::OpenSeries(id)),
            HistoryAction::ShowStrip => self.show_stack(ctx),
            HistoryAction::Close => self.history = None,
        }
    }
}

/// The tray's right-click menu, built on the tray thread each time it opens.
fn tray_menu() -> Vec<MenuEntry> {
    vec![
        MenuEntry::item(TRAY_SHOW, text("Показать ленту")),
        MenuEntry::item(TRAY_SETTINGS, text("Настройки")),
        MenuEntry::item(TRAY_ABOUT, text("О программе…")),
        MenuEntry::item(TRAY_HOW_TO, text("Как пользоваться")),
        MenuEntry::item(TRAY_HOTKEYS, text("Справка: горячие клавиши…")),
        MenuEntry::item(TRAY_CAPTURE, text("Новый снимок")),
        MenuEntry::Separator,
        MenuEntry::item(TRAY_EXIT, text("Выйти")),
        MenuEntry::checked(TRAY_STARTUP, text("Запускать с Windows"), shotfairy_win::startup::is_enabled()),
    ]
}

impl eframe::App for StripApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);
        if let Some((editor, _)) = self.editor.as_mut() {
            if let Some(outcome) = editor.show(ctx, &mut self.theme) {
                let (_, target) = self.editor.take().unwrap();
                self.on_editor_closed(ctx, outcome, target);
            }
        }
        self.handle_close_request(ctx);
        let fade = (self.shown_at.elapsed().as_secs_f32() / STACK_FADE_IN.as_secs_f32()).min(1.0);
        if fade < 1.0 {
            ctx.request_repaint();
        }
        // `ExponentialEase` (EaseOut, exponent 5).
        let opacity = 1.0 - ((5.0 * (1.0 - fade)).exp() - 1.0) / (5.0f32.exp() - 1.0);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            ui.set_opacity(opacity);
            if !self.loaded {
                return;
            }
            if self.capsule.is_some() {
                self.draw_capsule(ui);
            } else {
                self.draw_strip(ui);
            }
        });
        self.show_discard_dialog(ctx);
        self.show_save_package_dialog(ctx);
        self.show_help(ctx);
        self.show_history(ctx);
        self.size_window(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requeue_keeps_entries_queued_while_polling() {
        let mut queue = vec![1, 2];
        let mut still = Vec::new();
        for entry in std::mem::take(&mut queue) {
            if entry == 1 {
                // A menu answer opens "Save as…", which queues its dialog answer.
                queue.push(3);
            } else {
                still.push(entry);
            }
        }
        requeue(&mut queue, still);
        assert_eq!(queue, vec![2, 3]);
    }
}
