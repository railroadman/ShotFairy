//! The History window: a decorated viewport with the series list on the left and the selected series
//! on the right. It only draws; what the user did comes back as `HistoryAction`s for the strip.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender};

use eframe::egui::{self, pos2, vec2, Color32, Id, Rect, RichText, Sense, TextureHandle};
use shotfairy_core::models::ShotFairySession;
use shotfairy_infra::history::SeriesEntry;
use shotfairy_render::{Accent, RgbaImage};
use shotfairy_win::window;
use uuid::Uuid;

use crate::capture::Capture;
use crate::history_view::{display_title, render_thumb, Confirm, HistoryState, ThumbKey, THUMB_WIDTH};
use crate::i18n::{self, text};
use crate::theme::{self, Theme};

const WIDTH: f32 = 900.0;
const HEIGHT: f32 = 600.0;
const LIST_WIDTH: f32 = 280.0;
const THUMB_MAX_HEIGHT: f32 = 180.0;

pub enum HistoryAction {
    Select(Uuid),
    SaveText { series: Uuid, title: String, global_note: String, notes: Vec<(Uuid, String)> },
    EditCapture { series: Uuid, capture: Uuid },
    AskDeleteCapture { series: Uuid, capture: Uuid },
    AskDeleteSeries(Uuid),
    Confirmed,
    Cancelled,
    OpenOnStrip(Uuid),
    ShowStrip,
    Close,
}

/// The editable texts of a series.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts {
    pub title: String,
    pub global_note: String,
    pub notes: Vec<(Uuid, String)>,
}

impl Texts {
    pub fn of(session: &ShotFairySession, captures: &[Capture]) -> Self {
        Self {
            title: session.title.clone(),
            global_note: session.global_note.clone(),
            notes: captures.iter().map(|c| (c.id, c.note.clone())).collect(),
        }
    }

    fn note(&self, id: Uuid) -> Option<&String> {
        self.notes.iter().find(|(capture, _)| *capture == id).map(|(_, note)| note)
    }

    /// Writes the texts into the loaded series, so it matches what was sent for saving.
    pub fn apply_to(&self, session: &mut ShotFairySession, captures: &mut [Capture]) {
        session.title = self.title.clone();
        session.global_note = self.global_note.clone();
        for capture in captures {
            if let Some(note) = self.note(capture.id) {
                capture.note = note.clone();
            }
        }
    }
}

/// Field buffers of the open series: `base` is the stored text they were last synced with.
pub struct TextFields {
    pub series: Uuid,
    base: Texts,
    pub edit: Texts,
}

impl TextFields {
    pub fn new(series: Uuid, stored: Texts) -> Self {
        Self { series, base: stored.clone(), edit: stored }
    }

    /// Another series starts over; a reload of the same one keeps unsaved edits and takes the
    /// stored text for untouched fields (e.g. a note the editor turned into a pin).
    pub fn sync(&mut self, series: Uuid, stored: Texts) {
        if self.series != series {
            *self = Self::new(series, stored);
            return;
        }
        if self.base == stored {
            return;
        }
        let keep = |edit: &String, base: Option<&String>, new: &String| if base.is_some_and(|b| b != edit) { edit.clone() } else { new.clone() };
        self.edit.title = keep(&self.edit.title, Some(&self.base.title), &stored.title);
        self.edit.global_note = keep(&self.edit.global_note, Some(&self.base.global_note), &stored.global_note);
        self.edit.notes = stored
            .notes
            .iter()
            .map(|(id, new)| match self.edit.note(*id) {
                Some(edit) => (*id, keep(edit, self.base.note(*id), new)),
                None => (*id, new.clone()),
            })
            .collect();
        self.base = stored;
    }

    /// The texts to save when a field differs from the stored text; they become the new base.
    pub fn take_changes(&mut self) -> Option<Texts> {
        if self.edit == self.base {
            return None;
        }
        self.base = self.edit.clone();
        Some(self.edit.clone())
    }
}

/// A thumbnail of an older revision of the open series is never shown again.
fn is_stale(key: &ThumbKey, open: Option<(Uuid, i32)>) -> bool {
    open.is_some_and(|(series, revision)| key.series == series && key.revision < revision)
}

/// `new` is a newer rendering of the capture `old` shows.
fn replaces(new: &ThumbKey, old: &ThumbKey) -> bool {
    new.series == old.series && new.capture == old.capture && old.revision < new.revision
}

/// The newest cached rendering of the same capture, shown until `key` is ready.
fn fallback<'a>(cached: impl Iterator<Item = &'a ThumbKey>, key: &ThumbKey) -> Option<ThumbKey> {
    cached.filter(|k| k.series == key.series && k.capture == key.capture).max_by_key(|k| k.revision).copied()
}

/// What the thumbnail worker renders: the capture shares its image, so a queued request costs no pixels.
type ThumbRequest = (ThumbKey, Capture, Accent, egui::Context);

/// Renders thumbnails one at a time until the cache (the request sender) or its receiver is gone.
fn render_thumbs(requests: Receiver<ThumbRequest>, results: Sender<(ThumbKey, RgbaImage)>) {
    while let Ok((key, capture, accent, repaint)) = requests.recv() {
        if results.send((key, render_thumb(&capture, accent))).is_err() {
            return;
        }
        repaint.request_repaint();
    }
}

/// Thumbnails rendered on one worker thread, cached by `ThumbKey`.
struct ThumbCache {
    textures: HashMap<ThumbKey, TextureHandle>,
    rendering: HashSet<ThumbKey>,
    requests: Sender<ThumbRequest>,
    receiver: Receiver<(ThumbKey, RgbaImage)>,
}

impl ThumbCache {
    fn new() -> Self {
        let (requests, request_receiver) = std::sync::mpsc::channel();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("ShotFairy history thumbnails".into())
            .spawn(move || render_thumbs(request_receiver, sender))
            .expect("history thumbnail thread");
        Self { textures: HashMap::new(), rendering: HashSet::new(), requests, receiver }
    }

    fn receive(&mut self, ctx: &egui::Context, open: Option<(Uuid, i32)>) {
        while let Ok((key, image)) = self.receiver.try_recv() {
            self.rendering.remove(&key);
            if is_stale(&key, open) {
                continue;
            }
            let color = egui::ColorImage::from_rgba_unmultiplied([image.width as usize, image.height as usize], &image.data);
            let name = format!("history-thumb-{}-{}", key.capture, key.revision);
            // The older rendering stays on screen until this moment, so a save does not flash grey.
            self.textures.retain(|old, _| !replaces(&key, old));
            self.textures.insert(key, ctx.load_texture(name, color, egui::TextureOptions::LINEAR));
        }
    }

    /// The texture when ready; otherwise starts rendering it (once) and returns an older rendering, if any.
    fn texture(&mut self, ctx: &egui::Context, key: ThumbKey, capture: &Capture, accent: Accent) -> Option<egui::TextureId> {
        if let Some(texture) = self.textures.get(&key) {
            return Some(texture.id());
        }
        if self.rendering.insert(key) {
            let _ = self.requests.send((key, capture.clone(), accent, ctx.clone()));
        }
        fallback(self.textures.keys(), &key).and_then(|old| self.textures.get(&old)).map(|texture| texture.id())
    }
}

pub struct HistoryWindow {
    pub state: HistoryState,
    placed: bool,
    /// The viewport's native window, found by title among the UI thread's windows; used to hide it for captures.
    hwnd: Option<isize>,
    thumbs: ThumbCache,
    fields: Option<TextFields>,
}

impl HistoryWindow {
    pub fn new() -> Self {
        Self { state: HistoryState::default(), placed: false, hwnd: None, thumbs: ThumbCache::new(), fields: None }
    }

    fn viewport_id() -> egui::ViewportId {
        egui::ViewportId::from_hash_of("history")
    }

    /// Cloaks the window (gone from the screen and from screen captures) or shows it again.
    pub fn set_hidden(&self, hidden: bool) {
        if let Some(hwnd) = self.hwnd {
            window::set_cloaked(hwnd, hidden);
        }
    }

    pub fn focus(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(Self::viewport_id(), egui::ViewportCommand::Focus);
    }

    /// Draws the window, first placed at the centre of `work` (DIPs).
    pub fn show(&mut self, ctx: &egui::Context, theme: &Theme, work: Rect) -> Vec<HistoryAction> {
        let mut builder = egui::ViewportBuilder::default()
            .with_title(text("История"))
            .with_inner_size(vec2(WIDTH, HEIGHT))
            .with_min_inner_size(vec2(640.0, 400.0))
            .with_always_on_top();
        if !self.placed {
            builder = builder.with_position(pos2(work.center().x - WIDTH / 2.0, (work.center().y - HEIGHT / 2.0).max(work.min.y)));
        }
        let open = self.state.open.as_ref().map(|(session, _)| (session.id, session.revision));
        self.thumbs.receive(ctx, open);
        match &self.state.open {
            Some((session, captures)) => {
                let stored = Texts::of(session, captures);
                match self.fields.as_mut() {
                    Some(fields) => fields.sync(session.id, stored),
                    None => self.fields = Some(TextFields::new(session.id, stored)),
                }
            }
            None => self.fields = None,
        }
        let visuals = theme.visuals();
        let mut actions = Vec::new();
        ctx.show_viewport_immediate(Self::viewport_id(), builder, |ctx, _class| {
            ctx.set_visuals(visuals.clone());
            if self.hwnd.is_none() {
                self.hwnd = window::find_on_this_thread(&text("История"));
            }
            self.draw(ctx, theme, &mut actions);
            if ctx.input(|i| i.viewport().close_requested()) {
                self.flush(&mut actions);
                actions.push(HistoryAction::Close);
            }
        });
        self.placed = true;
        actions
    }

    /// The unsaved field edits of the open series as a `SaveText`: an exit never lets the focused field
    /// lose focus, so nothing else would flush them.
    pub fn take_pending_save(&mut self) -> Option<HistoryAction> {
        let mut actions = Vec::new();
        self.flush(&mut actions);
        actions.pop()
    }

    /// Sends changed texts of the open series, if any.
    fn flush(&mut self, actions: &mut Vec<HistoryAction>) {
        if !self.state.can_edit() {
            return;
        }
        let Some(fields) = self.fields.as_mut() else { return };
        let Some(texts) = fields.take_changes() else { return };
        if let Some((session, captures)) = self.state.open.as_mut().filter(|(session, _)| session.id == fields.series) {
            texts.apply_to(session, captures);
        }
        actions.push(HistoryAction::SaveText { series: fields.series, title: texts.title, global_note: texts.global_note, notes: texts.notes });
    }

    fn draw(&mut self, ctx: &egui::Context, theme: &Theme, actions: &mut Vec<HistoryAction>) {
        let surface = theme::solid(&theme.palette.surface);
        let mut pending = Vec::new();
        let mut save = false;
        egui::SidePanel::left("history-series")
            .resizable(false)
            .exact_width(LIST_WIDTH)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(theme::solid(&theme.palette.elevated)).inner_margin(12.0))
            .show(ctx, |ui| self.draw_list(ui, theme, &mut pending));
        if let Some((session, _)) = &self.state.open {
            let (id, current, editable) = (session.id, self.state.is_current(session.id), self.state.can_edit());
            egui::TopBottomPanel::bottom("history-actions")
                .show_separator_line(false)
                .frame(egui::Frame::NONE.fill(surface).inner_margin(egui::Margin::symmetric(16, 12)))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if current {
                            if ui.add(plain_button(&text("Показать ленту"), theme.text())).clicked() {
                                pending.push(HistoryAction::ShowStrip);
                            }
                        } else if ui.add(accent_button(&text("Открыть на ленте"), theme)).clicked() {
                            pending.push(HistoryAction::OpenOnStrip(id));
                        }
                        if editable {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let danger = theme::solid(&theme.palette.danger);
                                if ui.add(plain_button(&text("Удалить серию"), danger)).clicked() {
                                    pending.push(HistoryAction::AskDeleteSeries(id));
                                }
                            });
                        }
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(surface).inner_margin(16.0))
            .show(ctx, |ui| self.draw_series(ui, theme, &mut pending, &mut save));
        self.draw_confirm(ctx, theme, &mut pending);
        if save || !pending.is_empty() {
            self.flush(actions);
        }
        actions.extend(pending);
    }

    fn draw_list(&self, ui: &mut egui::Ui, theme: &Theme, pending: &mut Vec<HistoryAction>) {
        ui.label(RichText::new(text("Серии")).font(theme::semibold(15.0)).color(theme.text()));
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for entry in &self.state.entries {
                match entry {
                    SeriesEntry::Ok(summary) => {
                        let row = Row {
                            id: summary.id,
                            title: display_title(summary, &chrono::Local),
                            title_color: theme.text(),
                            count: i18n::format(&text("{0} сн."), &[&summary.capture_count.to_string()]),
                            current: self.state.is_current(summary.id),
                            selected: self.state.selected == Some(summary.id),
                        };
                        let response = row.show(ui, theme, Sense::click());
                        let response = response.on_hover_text(&row.title).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            pending.push(HistoryAction::Select(summary.id));
                        }
                    }
                    SeriesEntry::Damaged { id, reason } => {
                        let row = Row {
                            id: *id,
                            title: text("Повреждена"),
                            title_color: theme::solid(&theme.palette.danger),
                            count: id.to_string().chars().take(8).collect(),
                            current: false,
                            selected: false,
                        };
                        row.show(ui, theme, Sense::hover()).on_hover_text(reason);
                    }
                }
                ui.add_space(2.0);
            }
        });
    }

    fn draw_series(&mut self, ui: &mut egui::Ui, theme: &Theme, pending: &mut Vec<HistoryAction>, save: &mut bool) {
        let ctx = ui.ctx().clone();
        let error = |ui: &mut egui::Ui, message: &str| {
            ui.label(RichText::new(message).font(theme::font(12.0)).color(theme::solid(&theme.palette.danger)));
        };
        let Some((session, captures)) = &self.state.open else {
            if let Some(message) = &self.state.error {
                error(ui, message);
            }
            return;
        };
        let Some(fields) = self.fields.as_mut().filter(|fields| fields.series == session.id) else { return };
        let editable = self.state.can_edit();
        let current = self.state.is_current(session.id);
        let heading = self.state.entries.iter().find_map(|entry| match entry {
            SeriesEntry::Ok(summary) if summary.id == session.id => Some(display_title(summary, &chrono::Local)),
            _ => None,
        });
        ui.horizontal(|ui| {
            if current {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(text("На ленте")).font(theme::semibold(12.0)).color(theme.accent_text()));
                    title_label(ui, heading.as_deref().unwrap_or(&session.title), theme);
                });
            } else {
                title_label(ui, heading.as_deref().unwrap_or(&session.title), theme);
            }
        });
        if let Some(message) = &self.state.error {
            ui.add_space(4.0);
            error(ui, message);
        }
        ui.add_space(12.0);
        // The series on the strip is edited there: no fields or edit buttons, only the pictures.
        if editable {
            caption(ui, &text("Название"), theme);
            let title = ui.add(text_field(egui::TextEdit::singleline(&mut fields.edit.title)));
            *save |= title.lost_focus();
            ui.add_space(10.0);
            caption(ui, &text("Заметка серии"), theme);
            let note = ui.add(text_field(egui::TextEdit::multiline(&mut fields.edit.global_note).desired_rows(2)));
            *save |= note.lost_focus();
        } else {
            ui.label(RichText::new(text("Эта серия сейчас на ленте — правьте её там")).font(theme::semibold(13.0)).color(theme.text()));
        }
        ui.add_space(14.0);
        let accent = theme::render_accent(theme.accent.id);
        let placeholder = theme::solid(&theme.palette.hover);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (index, capture) in captures.iter().enumerate() {
                let key = ThumbKey { series: session.id, capture: capture.id, revision: session.revision };
                ui.horizontal_top(|ui| {
                    let size = thumb_size(capture.image.width, capture.image.height);
                    match self.thumbs.texture(&ctx, key, capture, accent) {
                        Some(texture) => {
                            ui.add(egui::Image::new((texture, size)).corner_radius(6));
                        }
                        None => {
                            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                            ui.painter().rect_filled(rect, 6, placeholder);
                        }
                    }
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        let label = shotfairy_core::exporting::label_for_index(index);
                        ui.label(RichText::new(label).font(theme::semibold(14.0)).color(theme.accent_text()));
                        ui.add_space(4.0);
                        if !editable {
                            return;
                        }
                        if let Some((_, note)) = fields.edit.notes.iter_mut().find(|(id, _)| *id == capture.id) {
                            let response = ui.add(text_field(egui::TextEdit::multiline(note).desired_rows(3)));
                            *save |= response.lost_focus();
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.add(plain_button(&text("Изменить"), theme.text())).clicked() {
                                pending.push(HistoryAction::EditCapture { series: session.id, capture: capture.id });
                            }
                            if ui.add(plain_button(&text("Удалить"), theme.text())).clicked() {
                                pending.push(HistoryAction::AskDeleteCapture { series: session.id, capture: capture.id });
                            }
                        });
                    });
                });
                ui.add_space(14.0);
            }
        });
    }

    /// The in-window confirmation of a deletion.
    fn draw_confirm(&self, ctx: &egui::Context, theme: &Theme, pending: &mut Vec<HistoryAction>) {
        let Some(confirm) = &self.state.confirm else { return };
        let message = match confirm {
            Confirm::DeleteSeries(_) => text("Удалить серию? Это нельзя отменить."),
            Confirm::DeleteCapture { last: true, .. } => text("Это последний снимок — серия будет удалена целиком. Это нельзя отменить."),
            Confirm::DeleteCapture { .. } => text("Удалить снимок? Это нельзя отменить."),
        };
        let frame = egui::Frame::NONE
            .fill(theme::solid(&theme.palette.elevated))
            .stroke(egui::Stroke::new(1.0, theme::solid(&theme.palette.elevated_line)))
            .corner_radius(12)
            .inner_margin(20.0);
        let mut decided = false;
        let modal = egui::Modal::new(Id::new("history-confirm")).frame(frame).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.label(RichText::new(message).font(theme::font(13.0)).color(theme.text()));
            ui.add_space(18.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(accent_button(&text("Удалить"), theme)).clicked() {
                    pending.push(HistoryAction::Confirmed);
                    decided = true;
                }
                ui.add_space(8.0);
                if ui.add(plain_button(&text("Отмена"), theme.text())).clicked() {
                    pending.push(HistoryAction::Cancelled);
                    decided = true;
                }
            });
        });
        if !decided && modal.should_close() {
            pending.push(HistoryAction::Cancelled);
        }
    }
}

/// One line of the series list.
struct Row {
    id: Uuid,
    title: String,
    title_color: Color32,
    count: String,
    current: bool,
    selected: bool,
}

impl Row {
    fn show(&self, ui: &mut egui::Ui, theme: &Theme, sense: Sense) -> egui::Response {
        let background = ui.painter().add(egui::Shape::Noop);
        let count_font = theme::font(11.0);
        let count_width = ui.fonts(|fonts| fonts.layout_no_wrap(self.count.clone(), count_font.clone(), theme.muted()).size().x);
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title_width = (ui.available_width() - count_width - 8.0).max(0.0);
                ui.allocate_ui(vec2(title_width, 18.0), |ui| {
                    ui.add(egui::Label::new(RichText::new(&self.title).font(theme::font(12.0)).color(self.title_color)).truncate().selectable(false));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&self.count).font(count_font).color(theme.muted())).selectable(false));
                });
            });
            if self.current {
                ui.add(egui::Label::new(RichText::new(text("На ленте")).font(theme::semibold(11.0)).color(theme.accent_text())).selectable(false));
            }
        });
        let rect = frame.response.rect;
        let response = ui.interact(rect, Id::new(("history-series", self.id)), sense);
        let fill = if self.selected {
            theme::solid(&theme.accent.accent_soft)
        } else if response.hovered() && sense.senses_click() {
            theme::solid(&theme.palette.hover)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().set(background, egui::Shape::rect_filled(rect, 6, fill));
        response
    }
}

fn title_label(ui: &mut egui::Ui, title: &str, theme: &Theme) {
    ui.add(egui::Label::new(RichText::new(title).font(theme::semibold(18.0)).color(theme.text())).truncate());
}

fn caption(ui: &mut egui::Ui, value: &str, theme: &Theme) {
    ui.label(RichText::new(value).font(theme::font(12.0)).color(theme.muted()));
    ui.add_space(4.0);
}

fn text_field(edit: egui::TextEdit<'_>) -> egui::TextEdit<'_> {
    edit.font(theme::font(12.0)).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 6))
}

fn plain_button(label: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).font(theme::font(12.0)).color(color)).corner_radius(7).min_size(vec2(90.0, 30.0))
}

fn accent_button(label: &str, theme: &Theme) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).font(theme::semibold(12.0)).color(Color32::WHITE))
        .fill(theme.accent_color())
        .corner_radius(7)
        .min_size(vec2(96.0, 30.0))
}

/// The capture's aspect ratio within `THUMB_WIDTH` × `THUMB_MAX_HEIGHT`.
fn thumb_size(width: u32, height: u32) -> egui::Vec2 {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (THUMB_WIDTH as f32 / width).min(THUMB_MAX_HEIGHT / height);
    vec2((width * scale).max(1.0), (height * scale).max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(title: &str, global_note: &str, notes: &[(Uuid, &str)]) -> Texts {
        Texts { title: title.into(), global_note: global_note.into(), notes: notes.iter().map(|(id, n)| (*id, n.to_string())).collect() }
    }

    #[test]
    fn unchanged_fields_save_nothing() {
        let x = Uuid::new_v4();
        let mut fields = TextFields::new(x, texts("Bug", "", &[]));
        assert_eq!(fields.take_changes(), None);
        fields.edit.title = "Bug 2".into();
        assert_eq!(fields.take_changes(), Some(texts("Bug 2", "", &[])));
        assert_eq!(fields.take_changes(), None, "the sent texts become the base");
    }

    #[test]
    fn another_series_resets_the_fields() {
        let (x, y) = (Uuid::new_v4(), Uuid::new_v4());
        let mut fields = TextFields::new(x, texts("Bug", "", &[]));
        fields.edit.title = "typed".into();
        fields.sync(y, texts("Other", "note", &[]));
        assert_eq!(fields.series, y);
        assert_eq!(fields.edit, texts("Other", "note", &[]));
        assert_eq!(fields.take_changes(), None);
    }

    #[test]
    fn reload_keeps_unsaved_edits_and_takes_stored_text_elsewhere() {
        let (x, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut fields = TextFields::new(x, texts("Bug", "g", &[(a, "note a"), (b, "note b")]));
        fields.edit.global_note = "typing".into();
        // The editor moved A's note into a pin; B was deleted; C is new.
        let c = Uuid::new_v4();
        fields.sync(x, texts("Bug", "g", &[(a, ""), (c, "note c")]));
        assert_eq!(fields.edit, texts("Bug", "typing", &[(a, ""), (c, "note c")]));
        assert_eq!(fields.take_changes(), Some(texts("Bug", "typing", &[(a, ""), (c, "note c")])));
    }

    #[test]
    fn saved_texts_are_written_into_the_loaded_series() {
        let a = Uuid::new_v4();
        let mut session = ShotFairySession::create(chrono::Utc::now().fixed_offset());
        let mut captures = vec![Capture::new(a, std::sync::Arc::new(RgbaImage::filled(4, 4, [0, 0, 0, 255])), String::new())];
        texts("T", "G", &[(a, "N")]).apply_to(&mut session, &mut captures);
        assert_eq!((session.title.as_str(), session.global_note.as_str(), captures[0].note.as_str()), ("T", "G", "N"));
    }

    fn window_with_open_series(current: Uuid) -> (HistoryWindow, Uuid, Uuid) {
        let a = Uuid::new_v4();
        let session = ShotFairySession::create(chrono::Utc::now().fixed_offset());
        let captures = vec![Capture::new(a, std::sync::Arc::new(RgbaImage::filled(4, 4, [0, 0, 0, 255])), String::new())];
        let mut window = HistoryWindow::new();
        window.fields = Some(TextFields::new(session.id, Texts::of(&session, &captures)));
        let id = session.id;
        window.state.current = current;
        window.state.open = Some((session, captures));
        (window, id, a)
    }

    #[test]
    fn pending_save_sends_unflushed_edits_once() {
        let (mut window, id, a) = window_with_open_series(Uuid::new_v4());
        assert!(window.take_pending_save().is_none(), "nothing typed, nothing to save");
        let fields = window.fields.as_mut().unwrap();
        fields.edit.title = "typed".into();
        fields.edit.notes[0].1 = "note".into();
        match window.take_pending_save() {
            Some(HistoryAction::SaveText { series, title, notes, .. }) => {
                assert_eq!(series, id);
                assert_eq!(title, "typed");
                assert_eq!(notes, vec![(a, "note".to_string())]);
            }
            _ => panic!("expected SaveText"),
        }
        assert_eq!(window.state.open.as_ref().map(|(session, _)| session.title.as_str()), Some("typed"));
        assert!(window.take_pending_save().is_none(), "the sent texts become the base");
    }

    #[test]
    fn pending_save_skips_the_series_on_the_strip() {
        let (mut window, _, _) = window_with_open_series(Uuid::nil());
        let id = window.state.open.as_ref().unwrap().0.id;
        window.state.current = id;
        window.fields.as_mut().unwrap().edit.title = "typed".into();
        assert!(window.take_pending_save().is_none());
    }

    #[test]
    fn thumbnail_worker_renders_in_order_and_ends_when_the_cache_is_gone() {
        let (requests, request_receiver) = std::sync::mpsc::channel();
        let (results, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || render_thumbs(request_receiver, results));
        let (x, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let ctx = egui::Context::default();
        for capture in [a, b] {
            let image = std::sync::Arc::new(RgbaImage::filled(480, 240, [0, 0, 0, 255]));
            let key = ThumbKey { series: x, capture, revision: 1 };
            requests.send((key, Capture::new(capture, image, String::new()), Accent::FALLBACK, ctx.clone())).unwrap();
        }
        let rendered: Vec<_> = (0..2).map(|_| receiver.recv().unwrap()).collect();
        assert_eq!(rendered.iter().map(|(key, _)| key.capture).collect::<Vec<_>>(), vec![a, b]);
        assert!(rendered.iter().all(|(_, image)| (image.width, image.height) == (THUMB_WIDTH, 120)));
        drop(requests);
        worker.join().unwrap();
    }

    #[test]
    fn older_revisions_of_the_open_series_are_stale() {
        let (x, y, capture) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let key = |series, revision| ThumbKey { series, capture, revision };
        assert!(is_stale(&key(x, 2), Some((x, 3))));
        assert!(!is_stale(&key(x, 3), Some((x, 3))));
        assert!(!is_stale(&key(y, 1), Some((x, 3))), "other series stay cached");
        assert!(!is_stale(&key(x, 1), None));
    }

    #[test]
    fn older_rendering_is_shown_until_the_new_one_replaces_it() {
        let (x, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let key = |capture, revision| ThumbKey { series: x, capture, revision };
        let cached = [key(a, 1), key(a, 2), key(b, 5)];
        assert_eq!(fallback(cached.iter(), &key(a, 3)).map(|k| k.revision), Some(2));
        assert!(fallback(cached.iter(), &key(Uuid::new_v4(), 3)).is_none());
        assert!(replaces(&key(a, 3), &key(a, 2)));
        assert!(!replaces(&key(a, 3), &key(b, 2)), "another capture keeps its thumbnail");
        assert!(!replaces(&key(a, 3), &key(a, 3)));
    }

    #[test]
    fn thumb_fits_the_box_keeping_aspect() {
        assert_eq!(thumb_size(1200, 600), vec2(240.0, 120.0));
        assert_eq!(thumb_size(600, 1200), vec2(90.0, 180.0));
    }
}
