//! `OverlayEditorWindow`: one borderless topmost viewport over the virtual screen. First the
//! region is selected on a frozen desktop frame, then the same window edits the capture
//! (`AnnotationCanvas` is `shotfairy_render::surface::Surface`, rasterised at device pixels).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Key, Modifiers, Pos2, Rect, Stroke, StrokeKind, TextureHandle, TextureOptions};
use shotfairy_core::exporting::labels_for_noted_annotations;
use shotfairy_core::editing::NormalizedRect;
use shotfairy_core::models::{CaptureItem as CoreCapture, CaptureKind};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::canvas;
use shotfairy_render::geometry::{editor as geometry, Pt};
use shotfairy_render::mark::{EditorTool, Mark};
use shotfairy_render::surface::{Cursor, Margin, Surface, SurfaceEvent};
use shotfairy_render::{Color, RgbaImage};
use shotfairy_win::frame::DesktopFrame;
use shotfairy_win::window;

use crate::capture::Capture;
use crate::engine::EngineHandle;
use crate::i18n::text;
use crate::theme::{self, Theme};
use uuid::Uuid;
use crate::trace;

#[path = "editor_appearance.rs"]
mod appearance_ui;

use appearance_ui::{AppearanceState, Popover};

#[path = "editor_notes.rs"]
mod notes_ui;

use notes_ui::NotesState;

const SHADE: Color32 = Color32::from_rgba_premultiplied(6, 8, 11, 0xA2);
const TOOL_SIZE: f32 = 36.0;
/// The tool buttons: Select 36, Rectangle 32 + 14, Arrow 32 + 14, Line 36, pencil 32 + 14, five 36, "?" 30.
const TOOLS_WIDTH: f32 = 420.0;
const TOOLBAR_PADDING: f32 = 7.0;
const TOOLBAR_GAP: f32 = 12.0;
const PROPERTIES_WIDTH: f32 = 176.0;
const DONE_WIDTH: f32 = 78.0;
const MIN_SELECTION: f32 = 12.0;

pub enum EditorOutcome {
    Done { capture: Capture, add_next: bool, opened: Option<CoreCapture> },
    Cancelled,
}

/// `OverlaySnapshot`
#[derive(Clone)]
struct Snapshot {
    capture: Capture,
    crop: Rect,
}

struct TextEdit {
    id: uuid::Uuid,
    before: String,
    is_new: bool,
    undo_depth: usize,
    before_state: Option<Snapshot>,
    buffer: String,
    focus: bool,
}

enum Job {
    Selection(Receiver<Result<Capture, String>>),
    Crop { answer: Receiver<Result<String, String>>, image: Arc<RgbaImage>, bounds: (u32, u32, u32, u32), before: Snapshot },
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Tool(EditorTool),
    Undo,
    Redo,
    Done,
}

pub struct Editor {
    title: String,
    frame: DesktopFrame,
    desktop: Arc<RgbaImage>,
    desktop_texture: Option<TextureHandle>,
    hwnd: Option<isize>,
    placed: bool,
    engine: EngineHandle,
    capture_index: usize,
    /// `None`: the current strip; `Some`: an archived history series.
    series: Option<Uuid>,
    is_new: bool,
    capture: Option<Capture>,
    opened: Option<CoreCapture>,
    surface: Option<Surface>,
    surface_texture: Option<TextureHandle>,
    dirty: bool,
    crop: Rect,
    selection_start: Option<Pos2>,
    job: Option<Job>,
    hint: Option<String>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_snapshot: Option<Snapshot>,
    created_sources: Vec<String>,
    toolbar_position: Option<Pos2>,
    toolbar_drag: Option<(Pos2, Pos2)>,
    pointer_on_surface: bool,
    pencil: EditorTool,
    appearance: AppearanceState,
    settings_path: PathBuf,
    text_edit: Option<TextEdit>,
    text_rect: Option<Rect>,
    notes: NotesState,
    pending_setup: bool,
    commit_next: bool,
    outcome: Option<EditorOutcome>,
}

impl Editor {
    /// `CaptureNewAsync` / `EditExistingAsync` after the desktop frame was taken.
    pub fn open(frame: DesktopFrame, capture_index: usize, existing: Option<&Capture>, engine: EngineHandle, settings: &HotkeySettings, settings_path: PathBuf, series: Option<Uuid>) -> Self {
        let desktop = Arc::new(RgbaImage::from_bgra(frame.width, frame.height, &frame.bgra));
        let mut capture = existing.map(|c| c.deep_clone_with(Arc::clone(&c.image)));
        if let Some(capture) = capture.as_mut() {
            if !capture.note.trim().is_empty() {
                let mut pin = Mark::new(EditorTool::Comment);
                pin.note = std::mem::take(&mut capture.note);
                pin.points = vec![Pt::new(24.0, 24.0), Pt::new(32.0, 32.0)];
                capture.marks.push(pin);
            }
        }
        let pencil = if settings.annotation_pencil.eq_ignore_ascii_case("highlight") { EditorTool::Highlight } else { EditorTool::Pen };
        Self {
            title: format!("ShotFairy Editor {}", std::process::id()),
            frame,
            desktop,
            desktop_texture: None,
            hwnd: None,
            placed: false,
            engine,
            capture_index,
            series,
            is_new: existing.is_none(),
            opened: existing.map(Capture::to_core),
            pending_setup: capture.is_some(),
            capture,
            surface: None,
            surface_texture: None,
            dirty: true,
            crop: Rect::NOTHING,
            selection_start: None,
            job: None,
            hint: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_snapshot: None,
            created_sources: Vec::new(),
            toolbar_position: None,
            toolbar_drag: None,
            pointer_on_surface: false,
            pencil,
            appearance: AppearanceState::new(settings),
            settings_path,
            text_edit: None,
            text_rect: None,
            notes: NotesState::default(),
            commit_next: false,
            outcome: None,
        }
    }

    /// `TryCommitAndRequestNext`: the capture hotkey pressed while the editor is open.
    pub fn request_commit_next(&mut self) -> bool {
        if self.capture.is_none() || self.job.is_some() || self.surface.as_ref().is_some_and(Surface::is_busy) {
            return false;
        }
        self.commit_next = true;
        true
    }

    /// Draws the editor viewport; returns the outcome once the window closed.
    pub fn show(&mut self, ctx: &egui::Context, theme: &mut Theme) -> Option<EditorOutcome> {
        let viewport = egui::ViewportBuilder::default()
            .with_title(self.title.clone())
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_position(pos2(self.frame.left as f32, self.frame.top as f32))
            .with_inner_size(vec2(self.frame.width as f32, self.frame.height as f32));
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("shotfairy-editor"), viewport, |ctx, _| {
            self.place();
            self.frame_ui(ctx, theme);
        });
        self.outcome.take()
    }

    fn place(&mut self) {
        if self.placed {
            return;
        }
        if self.hwnd.is_none() {
            self.hwnd = window::find(&self.title);
        }
        if let Some(hwnd) = self.hwnd {
            window::place_topmost(hwnd, self.frame.left, self.frame.top, self.frame.width as i32, self.frame.height as i32);
            window::activate(hwnd);
            self.placed = true;
        }
    }

    /// Physical pixels of the frame per point of the window.
    fn pixels_per_point(&self, screen: Rect) -> f32 {
        self.frame.width as f32 / screen.width().max(1.0)
    }

    /// `GetCropMonitorWorkArea` (or the monitor under the cursor before there is a crop).
    fn work_area(&self, screen: Rect) -> Rect {
        let k = self.pixels_per_point(screen);
        let (x, y) = if self.crop.is_positive() {
            let c = self.crop.center();
            (self.frame.left + (c.x * k).round() as i32, self.frame.top + (c.y * k).round() as i32)
        } else {
            shotfairy_win::capture::cursor_position().unwrap_or((self.frame.left, self.frame.top))
        };
        match shotfairy_win::capture::monitor_from_point(x, y) {
            Some(monitor) => {
                let w = monitor.working_area;
                Rect::from_min_size(
                    pos2((w.x - self.frame.left) as f32 / k, (w.y - self.frame.top) as f32 / k),
                    vec2(w.width as f32 / k, w.height as f32 / k),
                )
            }
            None => screen,
        }
    }

    fn frame_ui(&mut self, ctx: &egui::Context, theme: &mut Theme) {
        self.poll_job(ctx);
        let screen = ctx.screen_rect();
        if self.pending_setup && self.placed && screen.width() > 1.0 {
            self.pending_setup = false;
            let capture = self.capture.as_ref().unwrap();
            let work = self.work_area(screen);
            let image = (capture.image.width as f64, capture.image.height as f64);
            let toolbar = self.toolbar_size(work);
            let r = geometry::place_capture(image, to_rect(work), (toolbar.x as f64, toolbar.y as f64), 10.0, 8.0);
            self.crop = Rect::from_min_size(pos2(r.x as f32, r.y as f32), vec2(r.width as f32, r.height as f32));
            self.setup_editor();
        }
        if self.commit_next {
            self.commit_next = false;
            self.complete(true);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let painter = ui.painter().clone();
            let texture = self.desktop_texture.get_or_insert_with(|| {
                let image = egui::ColorImage::from_rgba_unmultiplied([self.desktop.width as usize, self.desktop.height as usize], &self.desktop.data);
                ctx.load_texture("editor-desktop", image, TextureOptions::LINEAR)
            });
            painter.image(texture.id(), screen, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            self.paint_shade(&painter, screen);
            if self.capture.is_some() {
                self.edit_ui(ui, theme);
            } else {
                self.select_ui(ui, theme);
            }
        });
        if self.outcome.is_none() {
            self.keys(ctx);
        }
    }

    fn paint_shade(&self, painter: &egui::Painter, screen: Rect) {
        if !self.crop.is_positive() {
            painter.rect_filled(screen, 0, SHADE);
            return;
        }
        let c = self.crop;
        for rect in [
            Rect::from_min_max(screen.min, pos2(screen.max.x, c.min.y)),
            Rect::from_min_max(pos2(screen.min.x, c.max.y), screen.max),
            Rect::from_min_max(pos2(screen.min.x, c.min.y), pos2(c.min.x, c.max.y)),
            Rect::from_min_max(pos2(c.max.x, c.min.y), pos2(screen.max.x, c.max.y)),
        ] {
            painter.rect_filled(rect, 0, SHADE);
        }
    }

    // ---- region selection ----

    fn select_ui(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let (pressed, down, released, position) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos()));
        if self.job.is_none() {
            if let (true, Some(p)) = (pressed, position) {
                self.selection_start = Some(p);
                self.crop = Rect::from_two_pos(p, p);
            }
            if let (Some(start), Some(p)) = (self.selection_start, position) {
                if down || released {
                    self.crop = Rect::from_two_pos(start, p);
                }
                if released {
                    self.selection_start = None;
                    if self.crop.width() < MIN_SELECTION || self.crop.height() < MIN_SELECTION {
                        self.crop = Rect::NOTHING;
                    } else {
                        self.take_selection(&ctx);
                    }
                }
            }
        }
        if self.crop.is_positive() {
            painter.rect_stroke(self.crop, 0, Stroke::new(2.0, theme.accent_color()), StrokeKind::Inside);
        }
        let message = self.hint.clone().unwrap_or_else(|| text("Выделите область · Esc отменяет"));
        let galley = ctx.fonts(|f| f.layout_no_wrap(message, theme::font(13.0), Color32::WHITE));
        let screen = ctx.screen_rect();
        let size = galley.size() + vec2(26.0, 16.0);
        let rect = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, screen.top() + 24.0), size);
        painter.rect_filled(rect, 10, Color32::from_rgba_unmultiplied(0x17, 0x1A, 0x20, 0xE8));
        painter.galley(rect.min + vec2(13.0, 8.0), galley, Color32::WHITE);
    }

    /// `TakeSelectionAsync`: crops the frame and saves the original through the engine.
    fn take_selection(&mut self, ctx: &egui::Context) {
        let k = self.pixels_per_point(ctx.screen_rect());
        let (fw, fh) = (self.desktop.width as i32, self.desktop.height as i32);
        let x = ((self.crop.min.x * k).round() as i32).clamp(0, fw - 1);
        let y = ((self.crop.min.y * k).round() as i32).clamp(0, fh - 1);
        let w = ((self.crop.width() * k).round() as i32).max(1).min(fw - x);
        let h = ((self.crop.height() * k).round() as i32).max(1).min(fh - y);
        let image = Arc::new(crop_image(&self.desktop, x as u32, y as u32, w as u32, h as u32));
        let (reply, answer) = channel();
        let repaint = ctx.clone();
        self.engine.run(move |engine| {
            let _ = reply.send(engine.workspace.add_image(image).map_err(|error| error.to_string()));
            repaint.request_repaint();
        });
        self.job = Some(Job::Selection(answer));
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        match self.job.take() {
            Some(Job::Selection(answer)) => match answer.try_recv() {
                Ok(Ok(mut capture)) => {
                    self.created_sources.push(capture.source_path.clone());
                    capture.display_label = shotfairy_core::exporting::label_for_index(self.capture_index);
                    self.capture = Some(capture);
                    self.setup_editor();
                }
                Ok(Err(error)) => self.hint = Some(format!("{}: {error}", text("Не удалось сохранить снимок"))),
                Err(std::sync::mpsc::TryRecvError::Empty) => self.job = Some(Job::Selection(answer)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            },
            Some(Job::Crop { answer, image, bounds, before }) => match answer.try_recv() {
                Ok(Ok(path)) => self.apply_crop(path, image, bounds, before),
                Ok(Err(error)) => self.hint = Some(format!("{}: {error}", text("Не удалось обрезать снимок"))),
                Err(std::sync::mpsc::TryRecvError::Empty) => self.job = Some(Job::Crop { answer, image, bounds, before }),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            },
            None => {}
        }
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }

    // ---- editing ----

    /// `SetupEditor`
    fn setup_editor(&mut self) {
        let Some(capture) = &self.capture else { return };
        let mut marks = capture.marks.clone();
        for mark in &mut marks {
            mark.is_selected = false;
            shotfairy_render::surface::fit_text(mark);
        }
        let mut surface = Surface::new((*capture.image).clone(), marks);
        surface.image_padding = 0.0;
        surface.default_text = text("Текст");
        surface.tool = if self.is_new { EditorTool::Rectangle } else { EditorTool::Select };
        self.surface = Some(surface);
        self.sync_surface_defaults();
        self.hint = None;
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
        self.dirty = true;
    }

    /// Writes the surface's marks back into the capture.
    fn sync_capture(&mut self) {
        if let (Some(capture), Some(surface)) = (self.capture.as_mut(), self.surface.as_ref()) {
            capture.marks = surface.marks.clone();
            for mark in &mut capture.marks {
                mark.is_selected = false;
            }
        }
    }

    fn snapshot(&mut self) -> Snapshot {
        self.sync_capture();
        Snapshot { capture: self.capture.clone().unwrap(), crop: self.crop }
    }

    /// `PushHistory`
    fn push_history(&mut self) {
        if self.capture.is_none() {
            return;
        }
        if let Some(last) = self.last_snapshot.take() {
            self.undo.push(last);
            self.redo.clear();
        }
        self.last_snapshot = Some(self.snapshot());
    }

    fn restore(&mut self, state: Snapshot) {
        self.text_edit = None;
        let image_changed = self.capture.as_ref().is_some_and(|c| !Arc::ptr_eq(&c.image, &state.capture.image));
        self.crop = state.crop;
        self.capture = Some(state.capture);
        let capture = self.capture.as_ref().unwrap();
        if let Some(surface) = self.surface.as_mut() {
            if image_changed {
                surface.set_image((*capture.image).clone());
            }
            surface.marks = capture.marks.clone();
            surface.editing_text_id = None;
            surface.select(None);
        }
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
        self.dirty = true;
    }

    fn undo(&mut self) {
        if self.job.is_some() || self.capture.is_none() {
            return;
        }
        if let Some(state) = self.undo.pop() {
            let current = self.snapshot();
            self.redo.push(current);
            self.restore(state);
        }
    }

    fn redo(&mut self) {
        if self.job.is_some() || self.capture.is_none() {
            return;
        }
        if let Some(state) = self.redo.pop() {
            let current = self.snapshot();
            self.undo.push(current);
            self.restore(state);
        }
    }

    /// `RefreshLabels`
    fn refresh_labels(&mut self) {
        self.sync_capture();
        let Some(capture) = &self.capture else { return };
        let core = capture.to_core();
        let labels: HashMap<uuid::Uuid, String> =
            labels_for_noted_annotations(&capture.display_label, &core).into_iter().map(|l| (l.annotation.id, l.display_label)).collect();
        if let Some(surface) = self.surface.as_mut() {
            for mark in &mut surface.marks {
                mark.label = labels.get(&mark.id).cloned().unwrap_or_default();
            }
        }
        self.sync_capture();
        self.dirty = true;
    }

    /// `UpdateEditorField`: the surface covers the crop plus the badge field.
    fn surface_rect(&mut self) -> Rect {
        let (Some(capture), Some(surface)) = (&self.capture, self.surface.as_mut()) else { return self.crop };
        let margin = canvas::field_margin_of(&surface.marks, capture.image.width as f64, capture.image.height as f64);
        let k = self.crop.width() as f64 / capture.image.width as f64;
        let m = Margin { left: margin.left as f64 * k, top: margin.top as f64 * k, right: margin.right as f64 * k, bottom: margin.bottom as f64 * k };
        let rect = Rect::from_min_max(
            pos2(self.crop.min.x - m.left as f32, self.crop.min.y - m.top as f32),
            pos2(self.crop.max.x + m.right as f32, self.crop.max.y + m.bottom as f32),
        );
        let size = (rect.width() as f64, rect.height() as f64);
        if surface.size != size || surface.field_margin != m {
            surface.size = size;
            surface.field_margin = m;
            surface.layout();
            self.dirty = true;
        }
        rect
    }

    fn edit_ui(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let screen = ctx.screen_rect();
        let k = self.pixels_per_point(screen);
        let work = self.work_area(screen);
        let toolbar = self.toolbar_rect(work);
        let picking = self.picking_ui(&ctx);
        let surface_rect = self.surface_rect();
        if !picking {
            self.surface_input(&ctx, surface_rect, toolbar);
        }
        let surface_rect = self.surface_rect();
        if let Some(surface) = self.surface.as_mut() {
            if self.dirty || self.surface_texture.is_none() {
                self.dirty = false;
                let pixmap = surface.render(k);
                let image = egui::ColorImage::from_rgba_premultiplied([pixmap.width() as usize, pixmap.height() as usize], pixmap.data());
                match self.surface_texture.as_mut() {
                    Some(texture) => texture.set(image, TextureOptions::LINEAR),
                    None => self.surface_texture = Some(ctx.load_texture("editor-surface", image, TextureOptions::LINEAR)),
                }
            }
        }
        if let Some(texture) = &self.surface_texture {
            painter.image(texture.id(), surface_rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        painter.rect_stroke(self.crop, 0, Stroke::new(2.0, theme.accent_color()), StrokeKind::Outside);
        self.text_editor_ui(ui, surface_rect);
        if !picking {
            self.notes_ui(ui, theme, surface_rect, work);
            self.toolbar_ui(ui, theme, toolbar);
            self.popovers_ui(&ctx, theme);
        }
        if let Some(hint) = &self.hint {
            let galley = ctx.fonts(|f| f.layout_no_wrap(hint.clone(), theme::font(13.0), Color32::WHITE));
            let size = galley.size() + vec2(26.0, 16.0);
            let rect = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, screen.top() + 24.0), size);
            painter.rect_filled(rect, 10, Color32::from_rgba_unmultiplied(0x17, 0x1A, 0x20, 0xE8));
            painter.galley(rect.min + vec2(13.0, 8.0), galley, Color32::WHITE);
        }
    }

    fn surface_input(&mut self, ctx: &egui::Context, rect: Rect, toolbar: Rect) {
        if self.surface.is_none() {
            return;
        }
        let (pressed, down, released, position, double) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.interact_pos().or(i.pointer.hover_pos()),
                i.pointer.button_double_clicked(egui::PointerButton::Primary),
            )
        });
        let Some(p) = position else { return };
        let over_toolbar = toolbar.contains(p) || self.notes.covers(p) || self.toolbar_drag.is_some() || self.appearance.covers(p) || self.appearance.is_open() || self.appearance.swallow_press;
        let over_text = self.text_edit.is_some() && self.text_rect.is_some_and(|r| r.contains(p));
        if pressed && !over_text && self.text_edit.is_some() {
            // `PressBesideEditors` → `CommitTextEditIfOutside`
            self.commit_text_edit();
        }
        let local = Pt::new((p.x - rect.min.x) as f64, (p.y - rect.min.y) as f64);
        let surface = self.surface.as_mut().unwrap();
        if pressed && !over_toolbar && !over_text {
            self.pointer_on_surface = true;
            surface.begin_gesture(local, if double { 2 } else { 1 });
        }
        if self.pointer_on_surface || (!over_toolbar && !over_text && rect.contains(p)) {
            surface.update_gesture(local, down && self.pointer_on_surface);
            self.dirty = true;
        } else {
            surface.leave();
        }
        if released && self.pointer_on_surface {
            self.pointer_on_surface = false;
            surface.end_gesture();
            self.dirty = true;
        }
        if !over_toolbar && !over_text && rect.contains(p) {
            let (scroll, ctrl, shift) = ctx.input(|i| (i.raw_scroll_delta.y, i.modifiers.ctrl, i.modifiers.shift));
            if scroll != 0.0 && surface.wheel(scroll as f64 * 120.0 / 50.0, local, ctrl, shift) {
                self.dirty = true;
            }
            ctx.set_cursor_icon(match surface.cursor {
                Cursor::Arrow => CursorIcon::Default,
                Cursor::Cross => CursorIcon::Crosshair,
                Cursor::Hand => CursorIcon::PointingHand,
                Cursor::SizeNwse => CursorIcon::ResizeNwSe,
                Cursor::SizeNesw => CursorIcon::ResizeNeSw,
            });
        }
        let events = surface.take_events();
        for event in events {
            self.on_surface_event(event);
        }
    }

    fn on_surface_event(&mut self, event: SurfaceEvent) {
        match event {
            SurfaceEvent::Created(id) => self.on_created(id),
            SurfaceEvent::Changed => {
                self.push_history();
                self.refresh_labels();
            }
            SurfaceEvent::Activated(id) => {
                if self.surface.as_ref().and_then(|s| s.mark(id)).is_some_and(|m| m.kind == EditorTool::Text) {
                    self.begin_text_edit(id, false, false);
                } else {
                    self.open_note(id, true);
                }
            }
            SurfaceEvent::CropRequested(bounds) => self.on_crop_requested(bounds),
            SurfaceEvent::NoteHovered(Some(id)) => self.hover_note(id),
            SurfaceEvent::SelectionChanged(_) | SurfaceEvent::NoteHovered(None) | SurfaceEvent::ViewChanged => {}
        }
    }

    /// `OnAnnotationCreated`
    fn on_created(&mut self, id: uuid::Uuid) {
        let Some(surface) = self.surface.as_mut() else { return };
        let (w, h) = (surface.image.width as f64, surface.image.height as f64);
        let Some(mark) = surface.mark_mut(id) else { return };
        if mark.kind == EditorTool::Comment {
            let anchor = mark.points[0];
            mark.points[1] = Pt::new(w.min(anchor.x + 8.0), h.min(anchor.y + 8.0));
        }
        let kind = mark.kind;
        self.push_history();
        self.refresh_labels();
        if kind == EditorTool::Text {
            self.begin_text_edit(id, true, true);
        } else if matches!(kind, EditorTool::Rectangle | EditorTool::Comment) {
            self.open_note(id, true);
        }
    }

    // ---- text marks ----

    /// `BeginTextEdit`
    fn begin_text_edit(&mut self, id: uuid::Uuid, select_all: bool, is_new: bool) {
        if self.text_edit.as_ref().is_some_and(|t| t.id != id) {
            self.commit_text_edit();
        }
        let before_state = if is_new { None } else { Some(self.snapshot()) };
        let Some(surface) = self.surface.as_mut() else { return };
        let Some(mark) = surface.mark(id) else { return };
        let before = mark.text.clone();
        surface.editing_text_id = Some(id);
        surface.select(Some(id));
        surface.take_events();
        self.text_edit = Some(TextEdit {
            id,
            buffer: if select_all { String::new() } else { before.clone() },
            before,
            is_new,
            undo_depth: self.undo.len(),
            before_state,
            focus: true,
        });
        self.dirty = true;
    }

    fn text_editor_ui(&mut self, ui: &mut egui::Ui, surface_rect: Rect) {
        let Some(edit) = self.text_edit.as_mut() else {
            self.text_rect = None;
            return;
        };
        let Some(surface) = self.surface.as_mut() else { return };
        let Some(mark) = surface.mark(edit.id).cloned() else {
            self.text_edit = None;
            return;
        };
        let k = self.crop.width() / surface.image.width as f32;
        let origin = surface.to_display(mark.points[0]);
        let font = egui::FontId::new((shotfairy_render::text::marks::clamp(mark.font_size) as f32 * k).max(1.0), egui::FontFamily::Proportional);
        let bounds = surface.display_bounds(&mark);
        let size = vec2((bounds.width as f32 + font.size).max(24.0), (bounds.height as f32).max(font.size * 1.4));
        let rect = Rect::from_min_size(pos2(surface_rect.min.x + origin.x as f32, surface_rect.min.y + origin.y as f32), size);
        self.text_rect = Some(rect);
        let enter = ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let escape = ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let widget = egui::TextEdit::multiline(&mut edit.buffer)
            .font(font)
            .text_color(theme::color32(mark.color))
            .frame(false)
            .desired_rows(1)
            .desired_width(size.x)
            .hint_text(egui::RichText::new(&mark.text).color(theme::color32(mark.color).gamma_multiply(0.5)));
        let response = ui.put(rect, widget);
        if edit.focus {
            response.request_focus();
            edit.focus = false;
        }
        if response.changed() {
            let buffer = edit.buffer.clone();
            if let Some(mark) = surface.mark_mut(edit.id) {
                mark.text = buffer;
                shotfairy_render::surface::fit_text(mark);
            }
            self.dirty = true;
        }
        if enter {
            self.commit_text_edit();
        } else if escape {
            self.cancel_text_edit();
        }
    }

    /// `CommitTextEdit`
    fn commit_text_edit(&mut self) {
        let Some(edit) = self.text_edit.take() else { return };
        let Some(surface) = self.surface.as_mut() else { return };
        surface.editing_text_id = None;
        let text = surface.mark(edit.id).map(|m| m.text.clone()).unwrap_or_default();
        self.dirty = true;
        if text.trim().is_empty() {
            self.drop_text_mark(&edit);
            return;
        }
        if let Some(before) = edit.before_state {
            if text != edit.before {
                self.undo.push(before);
                self.redo.clear();
            }
        }
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
    }

    /// `CancelTextEdit`
    fn cancel_text_edit(&mut self) {
        let Some(edit) = self.text_edit.take() else { return };
        let Some(surface) = self.surface.as_mut() else { return };
        surface.editing_text_id = None;
        self.dirty = true;
        if edit.is_new || edit.before.trim().is_empty() {
            self.drop_text_mark(&edit);
            return;
        }
        if let Some(mark) = surface.mark_mut(edit.id) {
            mark.text = edit.before.clone();
            shotfairy_render::surface::fit_text(mark);
        }
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
    }

    /// `DropTextMark`
    fn drop_text_mark(&mut self, edit: &TextEdit) {
        let Some(surface) = self.surface.as_mut() else { return };
        if surface.selected() == Some(edit.id) {
            surface.select(None);
        }
        surface.marks.retain(|m| m.id != edit.id);
        surface.take_events();
        if edit.is_new && !self.undo.is_empty() && self.undo.len() == edit.undo_depth + 1 {
            self.undo.pop();
        }
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
    }

    // ---- crop ----

    /// `OnCropRequested`
    fn on_crop_requested(&mut self, bounds: shotfairy_render::geometry::Rect) {
        if self.job.is_some() {
            return;
        }
        let Some(capture) = &self.capture else { return };
        let (width, height) = (capture.image.width as i64, capture.image.height as i64);
        let left = (bounds.left().floor() as i64).clamp(0, width - 1);
        let top = (bounds.top().floor() as i64).clamp(0, height - 1);
        let right = (bounds.right().ceil() as i64).clamp(left + 1, width);
        let bottom = (bounds.bottom().ceil() as i64).clamp(top + 1, height);
        if right - left < 8 || bottom - top < 8 {
            return;
        }
        let before = self.snapshot();
        let capture = self.capture.as_ref().unwrap();
        let rect = (left as u32, top as u32, (right - left) as u32, (bottom - top) as u32);
        let image = Arc::new(crop_image(&capture.image, rect.0, rect.1, rect.2, rect.3));
        let (reply, answer) = channel();
        let saved = Arc::clone(&image);
        let series = self.series;
        self.engine.run(move |engine| {
            let series = series.unwrap_or(engine.workspace.session_id);
            let _ = reply.send(engine.workspace.save_derived_image_in(series, &saved).map_err(|error| error.to_string()));
        });
        self.job = Some(Job::Crop { answer, image, bounds: rect, before });
    }

    fn apply_crop(&mut self, path: String, image: Arc<RgbaImage>, (left, top, w, h): (u32, u32, u32, u32), before: Snapshot) {
        self.created_sources.push(path.clone());
        let Some(capture) = &self.capture else { return };
        let (width, height) = (capture.image.width as f64, capture.image.height as f64);
        let bounds = NormalizedRect { x: left as f64 / width, y: top as f64 / height, width: w as f64 / width, height: h as f64 / height };
        let result = match shotfairy_core::editing::crop(&capture.to_core(), bounds, &path, w as i32, h as i32) {
            Ok(result) => result,
            Err(error) => {
                self.hint = Some(format!("{}: {error}", text("Не удалось обрезать снимок")));
                return;
            }
        };
        let mut cropped = Capture::from_core(&result.cropped_capture, image);
        cropped.display_label = capture.display_label.clone();
        cropped.is_selected = capture.is_selected;
        let c = self.crop;
        self.crop = Rect::from_min_size(
            pos2(c.min.x + c.width() * left as f32 / width as f32, c.min.y + c.height() * top as f32 / height as f32),
            vec2(c.width() * w as f32 / width as f32, c.height() * h as f32 / height as f32),
        );
        self.capture = Some(cropped);
        self.undo.push(before);
        self.redo.clear();
        self.setup_editor();
        self.select_tool(EditorTool::Select);
    }

    // ---- toolbar ----

    /// The tool buttons: tool, glyph, whether a chevron opens its menu.
    fn tools(&self) -> [(EditorTool, &'static str, bool); 10] {
        [
            (EditorTool::Select, "", false),
            (EditorTool::Rectangle, "", true),
            (EditorTool::Arrow, "", true),
            (EditorTool::Line, "", false),
            (self.pencil, if self.pencil == EditorTool::Highlight { "\u{ED64}" } else { "\u{ED63}" }, true),
            (EditorTool::Text, "\u{E8D2}", false),
            (EditorTool::Eraser, "\u{E75C}", false),
            (EditorTool::Blur, "", false),
            (EditorTool::Crop, "\u{E7A8}", false),
            (EditorTool::Comment, "\u{E90A}", false),
        ]
    }

    /// `ToolbarLayout.Measure` for the fixed button set.
    fn toolbar_size(&self, work: Rect) -> egui::Vec2 {
        let tools = TOOLS_WIDTH;
        let actions = 15.0 + TOOL_SIZE * 2.0 + DONE_WIDTH;
        let one_row = 2.0 * TOOLBAR_PADDING + tools + PROPERTIES_WIDTH + TOOLBAR_GAP + actions;
        let free = (work.width() - 16.0).max(380.0);
        if one_row <= free {
            vec2(one_row, 2.0 * TOOLBAR_PADDING + TOOL_SIZE)
        } else {
            vec2((2.0 * TOOLBAR_PADDING + (tools + TOOLBAR_GAP + actions).max(PROPERTIES_WIDTH)).min(free), 2.0 * TOOLBAR_PADDING + TOOL_SIZE * 2.0 + 7.0)
        }
    }

    /// `PositionToolbar` / `ToolbarLayout.PlaceToolbar`
    fn toolbar_rect(&mut self, work: Rect) -> Rect {
        let size = self.toolbar_size(work);
        let clamp = |p: Pos2| {
            pos2(
                p.x.clamp(work.left() + 8.0, (work.right() - size.x - 8.0).max(work.left() + 8.0)),
                p.y.clamp(work.top() + 8.0, (work.bottom() - size.y - 8.0).max(work.top() + 8.0)),
            )
        };
        if let Some(position) = self.toolbar_position {
            let position = clamp(position);
            self.toolbar_position = Some(position);
            return Rect::from_min_size(position, size);
        }
        let crop = self.crop;
        let x = clamp(pos2(crop.left() + (crop.width() - size.x) / 2.0, 0.0)).x;
        let y = clamp(pos2(0.0, crop.top() + (crop.height() - size.y) / 2.0)).y;
        let candidates = [
            Rect::from_min_size(pos2(x, crop.bottom() + 10.0), size),
            Rect::from_min_size(pos2(x, crop.top() - size.y - 10.0), size),
            Rect::from_min_size(pos2(crop.right() + 10.0, y), size),
            Rect::from_min_size(pos2(crop.left() - size.x - 10.0, y), size),
        ];
        if let Some(rect) = candidates.into_iter().find(|r| work.contains_rect(*r) && !r.intersects(crop)) {
            return rect;
        }
        let may_overlap = self.is_new || self.capture.as_ref().is_some_and(|c| c.kind == CaptureKind::Fullscreen);
        if !may_overlap {
            return Rect::from_min_size(pos2(x, (work.bottom() - size.y - 8.0).max(work.top() + 8.0)), size);
        }
        let y = (crop.bottom() - size.y - 10.0).clamp(work.top() + 8.0, (work.bottom() - size.y - 8.0).max(work.top() + 8.0));
        Rect::from_min_size(pos2(x, y), size)
    }

    fn toolbar_ui(&mut self, ui: &mut egui::Ui, theme: &mut Theme, rect: Rect) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let shadow = egui::epaint::Shadow { offset: [0, 5], blur: 22, spread: 0, color: Color32::from_black_alpha(90) };
        painter.add(shadow.as_shape(rect, 16));
        let palette = theme.palette;
        theme.fill(&ctx, &painter, rect, 16, &palette.surface_bar, 1.0);

        let body = ui.interact(rect, egui::Id::new("editor-toolbar"), egui::Sense::drag());
        if body.drag_started() {
            if let Some(p) = body.interact_pointer_pos() {
                self.toolbar_drag = Some((p, rect.min));
            }
        }
        if let (Some((origin, start)), Some(p)) = (self.toolbar_drag, body.interact_pointer_pos()) {
            if body.dragged() {
                self.toolbar_position = Some(start + (p - origin));
            }
        }
        if body.drag_stopped() {
            self.toolbar_drag = None;
        }

        let two_rows = rect.height() > 2.0 * TOOLBAR_PADDING + TOOL_SIZE + 1.0;
        let current = self.surface.as_ref().map_or(EditorTool::Select, |s| s.tool);
        let mut clicked = None;
        let mut x = rect.left() + TOOLBAR_PADDING;
        let y = rect.top() + TOOLBAR_PADDING;
        for (tool, glyph, has_menu) in self.tools() {
            let width = if has_menu { 32.0 } else { TOOL_SIZE };
            let button = Rect::from_min_size(pos2(x, y), vec2(width, TOOL_SIZE));
            let menu_anchor = Rect::from_min_size(button.min, vec2(width + 14.0, TOOL_SIZE));
            let tip = crate::editor_shortcuts::caption(tool);
            let checked = tool == current || (tool.is_path() && current.is_path());
            let (pressed, response) = self.tool_button(ui, theme, button, checked, |p, r, c| paint_tool_icon(p, r, tool, glyph, c), &tip);
            let long = has_menu && self.long_press(&ctx, &response, tool, menu_anchor);
            if pressed && !long {
                clicked = Some(Action::Tool(tool));
            }
            x += width;
            if has_menu {
                let chevron = Rect::from_min_size(pos2(x, y), vec2(14.0, TOOL_SIZE));
                let response = ui.interact(chevron, egui::Id::new(("editor-chevron", tool as u8)), egui::Sense::click()).on_hover_text(text("Варианты"));
                if response.hovered() {
                    painter.rect_filled(chevron.shrink2(vec2(1.0, 2.0)), 6, theme::solid(&theme.palette.hover));
                }
                appearance_ui::chevron(&painter, chevron.center(), theme.muted());
                if response.clicked() {
                    self.open_tool_menu(tool, menu_anchor);
                }
                x += 14.0;
            }
        }
        let help = Rect::from_min_size(pos2(x, y), vec2(30.0, TOOL_SIZE));
        self.appearance.anchors[3] = help;
        let shortcuts_open = self.appearance.popover == Some(Popover::Shortcuts);
        let help_icon = |p: &egui::Painter, r: Rect, c: Color32| {
            p.text(r.center(), Align2::CENTER_CENTER, "?", theme::semibold(15.0), c);
        };
        if self.tool_button(ui, theme, help, shortcuts_open, help_icon, &text("Сочетания клавиш")).0 && !self.appearance.swallow_press {
            self.open_popover(Popover::Shortcuts);
        }
        x += 30.0;
        let properties = if two_rows {
            Rect::from_min_size(pos2(rect.left() + TOOLBAR_PADDING, y + TOOL_SIZE + 7.0), vec2(PROPERTIES_WIDTH, TOOL_SIZE))
        } else {
            Rect::from_min_size(pos2(x, y), vec2(PROPERTIES_WIDTH, TOOL_SIZE))
        };
        self.properties_ui(ui, theme, properties);
        let mut x = rect.right() - TOOLBAR_PADDING - DONE_WIDTH - TOOL_SIZE * 2.0 - 15.0;
        painter.vline(x + 7.0, (y + 7.0)..=(y + TOOL_SIZE - 7.0), Stroke::new(1.0, theme::solid(&theme.palette.divider)));
        x += 15.0;
        for (action, glyph, tip, enabled) in [
            (Action::Undo, "\u{E7A7}", text("Отменить"), !self.undo.is_empty()),
            (Action::Redo, "\u{E7A6}", text("Повторить"), !self.redo.is_empty()),
        ] {
            let button = Rect::from_min_size(pos2(x, y), vec2(TOOL_SIZE, TOOL_SIZE));
            let shown = |p: &egui::Painter, r: Rect, c: Color32| {
                p.text(r.center(), Align2::CENTER_CENTER, glyph, theme::icon(16.0), if enabled { c } else { c.gamma_multiply(0.4) });
            };
            if self.tool_button(ui, theme, button, false, shown, &tip).0 && enabled {
                clicked = Some(action);
            }
            x += TOOL_SIZE;
        }
        let done = Rect::from_min_size(pos2(x, y), vec2(DONE_WIDTH, TOOL_SIZE)).shrink2(vec2(4.0, 2.0));
        let response = ui.interact(done, egui::Id::new("editor-done"), egui::Sense::click());
        let accent = theme.accent.accent;
        theme.fill(&ctx, &painter, done, 10, &accent, if response.hovered() { 0.9 } else { 1.0 });
        painter.text(done.center(), Align2::CENTER_CENTER, text("Готово"), theme::semibold(13.0), Color32::WHITE);
        if response.clicked() {
            clicked = Some(Action::Done);
        }
        match clicked {
            Some(Action::Tool(tool)) => self.select_tool(tool),
            Some(Action::Undo) => self.undo(),
            Some(Action::Redo) => self.redo(),
            Some(Action::Done) => self.complete(false),
            None => {}
        }
    }

    fn tool_button(&self, ui: &mut egui::Ui, theme: &Theme, rect: Rect, checked: bool, icon: impl Fn(&egui::Painter, Rect, Color32), tip: &str) -> (bool, egui::Response) {
        let id = egui::Id::new(("editor-button", rect.min.x as i32, rect.min.y as i32));
        let response = ui.interact(rect, id, egui::Sense::click()).on_hover_text(tip);
        let painter = ui.painter();
        let inner = rect.shrink(2.0);
        if checked {
            painter.rect_filled(inner, 9, theme::solid(&theme.accent.accent_soft));
        } else if response.hovered() {
            painter.rect_filled(inner, 9, theme::solid(&theme.palette.hover));
        }
        icon(painter, inner, theme.text());
        (response.clicked(), response)
    }

    /// `SelectToolMode`
    fn select_tool(&mut self, tool: EditorTool) {
        if tool.is_path() {
            self.pencil = tool;
        }
        if self.text_edit.is_some() {
            self.commit_text_edit();
        }
        if let Some(surface) = self.surface.as_mut() {
            surface.select(None);
            surface.tool = tool;
            surface.take_events();
        }
        self.sync_surface_defaults();
        self.dirty = true;
    }

    // ---- keys and closing ----

    /// `OnWindowKeyDown`
    fn keys(&mut self, ctx: &egui::Context) {
        if self.appearance.picking.is_some() {
            return;
        }
        let typing = ctx.wants_keyboard_input();
        let events = ctx.input(|i| i.events.clone());
        let space = ctx.input(|i| i.key_down(Key::Space));
        if let Some(surface) = self.surface.as_mut() {
            let panning = space && !typing && surface.view_scale().is_some();
            if surface.panning != panning {
                surface.panning = panning;
                self.dirty = true;
            }
        }
        for event in events {
            if typing {
                continue;
            }
            if matches!(event, egui::Event::Copy) && self.capture.is_some() {
                self.complete(false);
                return;
            }
            let egui::Event::Key { key, pressed: true, modifiers, .. } = event else { continue };
            let ctrl_only = modifiers.matches_exact(Modifiers::COMMAND);
            let none = modifiers.is_none();
            match key {
                Key::Escape => self.escape(),
                Key::Enter if none && self.capture.is_some() => self.complete(false),
                Key::Z if ctrl_only => self.undo(),
                Key::Y if ctrl_only => self.redo(),
                Key::C if ctrl_only && self.capture.is_some() => self.complete(false),
                Key::Delete if none => {
                    if let Some(surface) = self.surface.as_mut() {
                        surface.key_delete();
                    }
                    let events = self.surface.as_mut().map(Surface::take_events).unwrap_or_default();
                    for event in events {
                        self.on_surface_event(event);
                    }
                    self.dirty = true;
                }
                _ if none && self.surface.is_some() => {
                    if let Some(tool) = crate::editor_shortcuts::tool_for(key) {
                        self.select_tool(tool);
                    }
                }
                _ => {}
            }
            if self.outcome.is_some() {
                return;
            }
        }
    }

    /// `NextEscapeStep`: popovers, busy gesture, expanded note, comment tool, selection, then the capture.
    fn escape(&mut self) {
        if self.appearance.is_open() {
            self.close_popovers();
            return;
        }
        if self.notes.is_expanded() && !self.surface.as_ref().is_some_and(Surface::is_busy) {
            self.finish_note();
            return;
        }
        if let Some(surface) = self.surface.as_mut() {
            if surface.is_busy() {
                surface.key_escape();
                self.dirty = true;
                return;
            }
            if surface.tool == EditorTool::Comment {
                self.select_tool(EditorTool::Select);
                return;
            }
            if surface.selected().is_some() {
                surface.select(None);
                surface.take_events();
                self.dirty = true;
                return;
            }
        }
        self.cancel();
    }

    /// `Complete` / `Finish`
    fn complete(&mut self, add_next: bool) {
        if self.capture.is_none() || self.job.is_some() || self.surface.as_ref().is_some_and(Surface::is_busy) {
            return;
        }
        self.commit_text_edit();
        self.finish_note();
        self.close_popovers();
        self.flush_appearance_defaults();
        self.sync_capture();
        let capture = self.capture.clone().unwrap();
        self.delete_created_sources_except(Some(capture.source_path.clone()));
        trace::write(&format!("Editor done: capture {} with {} marks, addNext={add_next}", capture.id, capture.marks.len()));
        self.outcome = Some(EditorOutcome::Done { capture, add_next, opened: self.opened.take() });
    }

    /// Esc on the capture (`CancelEdit`).
    fn cancel(&mut self) {
        self.close_popovers();
        self.flush_appearance_defaults();
        self.delete_created_sources_except(None);
        self.outcome = Some(EditorOutcome::Cancelled);
    }

    /// `DeleteCreatedSourcesExcept`
    fn delete_created_sources_except(&mut self, keep: Option<String>) {
        let doomed: Vec<String> = std::mem::take(&mut self.created_sources)
            .into_iter()
            .filter(|path| keep.as_deref().is_none_or(|k| !k.eq_ignore_ascii_case(path)))
            .collect();
        if doomed.is_empty() {
            return;
        }
        let series = self.series;
        self.engine.run(move |engine| {
            let series = series.unwrap_or(engine.workspace.session_id);
            for relative in doomed {
                if let Ok(path) = engine.workspace.resolve_in(series, &relative) {
                    let _ = std::fs::remove_file(path);
                }
            }
        });
    }
}

fn to_rect(r: Rect) -> shotfairy_render::geometry::Rect {
    shotfairy_render::geometry::Rect::xywh(r.min.x as f64, r.min.y as f64, r.width() as f64, r.height() as f64)
}

/// `FrameCopy.Crop` on RGBA pixels.
pub fn crop_image(source: &RgbaImage, x: u32, y: u32, width: u32, height: u32) -> RgbaImage {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for row in y..y + height {
        let start = ((row * source.width + x) * 4) as usize;
        data.extend_from_slice(&source.data[start..start + (width * 4) as usize]);
    }
    RgbaImage::new(width, height, data)
}

/// The vector icons of the XAML toolbar (16×16 path data) and the Fluent glyphs.
fn paint_tool_icon(painter: &egui::Painter, rect: Rect, tool: EditorTool, glyph: &str, color: Color32) {
    if !glyph.is_empty() {
        painter.text(rect.center(), Align2::CENTER_CENTER, glyph, theme::icon(16.0), color);
        return;
    }
    let origin = rect.center() - vec2(8.0, 8.0);
    let p = |x: f32, y: f32| origin + vec2(x, y);
    let stroke = |width: f32| Stroke::new(width, color);
    match tool {
        EditorTool::Select => {
            painter.add(egui::Shape::line(vec![p(2.0, 1.0), p(14.0, 9.0), p(9.0, 10.0), p(7.0, 15.0)], stroke(1.7)));
        }
        EditorTool::Rectangle => {
            painter.add(egui::Shape::line(vec![p(2.0, 3.0), p(14.0, 3.0), p(14.0, 13.0), p(2.0, 13.0)], stroke(1.7)));
        }
        EditorTool::Arrow => {
            painter.line_segment([p(2.0, 15.0), p(15.0, 2.0)], stroke(1.8));
            painter.add(egui::Shape::line(vec![p(9.0, 2.0), p(15.0, 2.0), p(15.0, 8.0)], stroke(1.8)));
        }
        EditorTool::Line => {
            painter.line_segment([p(2.0, 15.0), p(15.0, 2.0)], stroke(1.8));
        }
        EditorTool::Blur => {
            for dy in [0.0, 4.0, 8.0] {
                painter.add(egui::Shape::line(
                    vec![p(2.0, 4.0 + dy), p(5.0, 2.0 + dy), p(8.0, 4.0 + dy), p(11.0, 2.0 + dy), p(14.0, 4.0 + dy)],
                    stroke(1.4),
                ));
            }
        }
        _ => {}
    }
}
