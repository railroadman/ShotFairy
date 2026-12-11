//! Note chips of `OverlayEditorWindow`: `AddChip`, `OpenAnnotationNote`, `RepositionChips`,
//! `DeleteAnnotationNote` and the "+" note button (`InitializeNoteButton` / `UpdateNoteButton`).
//! Only the expanded chip is shown, as in the original (a collapsed chip is `Collapsed`).

use eframe::egui::{self, pos2, vec2, Color32, Key, Modifiers, Pos2, Rect, Stroke};
use shotfairy_render::mark::EditorTool;
use uuid::Uuid;

use super::Editor;
use crate::i18n::text;
use crate::theme::{self, Theme};

const CHIP_WIDTH: f32 = 244.0;
const NOTE_BUTTON: f32 = 24.0;

#[derive(Default)]
pub(super) struct NotesState {
    /// `_expandedChipId`
    expanded: Option<Uuid>,
    /// Focus the chip's text box on the next frame.
    focus: bool,
    /// The pointer entered the expanded chip (leaving it then finishes the chip: `MouseLeave`).
    entered: bool,
    chip_rect: Option<Rect>,
    button_rect: Option<Rect>,
    /// The chip's text box had keyboard focus on the last frame.
    focused: bool,
    /// Opened this frame: the press that opened it is not a press beside it.
    fresh: bool,
}

impl NotesState {
    pub fn covers(&self, p: Pos2) -> bool {
        self.chip_rect.is_some_and(|r| r.contains(p)) || self.button_rect.is_some_and(|r| r.contains(p))
    }

    pub fn is_expanded(&self) -> bool {
        self.expanded.is_some()
    }
}

fn note_id(id: Uuid) -> egui::Id {
    egui::Id::new(("editor-note", id))
}

impl Editor {
    /// `AddChip(annotation, focus)` / `OpenAnnotationNote`
    pub(super) fn open_note(&mut self, id: Uuid, focus: bool) {
        if self.surface.as_ref().and_then(|s| s.mark(id)).is_none() {
            return;
        }
        if self.notes.expanded.is_some_and(|e| e != id) {
            self.finish_note();
        }
        if focus {
            if let Some(surface) = self.surface.as_mut() {
                surface.select(Some(id));
                surface.take_events();
            }
        }
        self.notes.expanded = Some(id);
        self.notes.focus = focus;
        self.notes.entered = false;
        self.notes.fresh = true;
        self.dirty = true;
    }

    /// `OnSurfaceNoteHovered`
    pub(super) fn hover_note(&mut self, id: Uuid) {
        if self.notes.expanded != Some(id) && !self.notes.focused {
            self.open_note(id, false);
        }
    }

    /// `Finish` of the expanded chip: an empty note drops the chip (and a bare comment pin).
    pub(super) fn finish_note(&mut self) {
        let Some(id) = self.notes.expanded.take() else { return };
        self.notes.chip_rect = None;
        self.notes.entered = false;
        self.notes.focused = false;
        let Some(surface) = self.surface.as_mut() else { return };
        let Some(mark) = surface.mark(id) else { return };
        if mark.note.trim().is_empty() && mark.kind == EditorTool::Comment {
            if surface.selected() == Some(id) {
                surface.select(None);
            }
            surface.marks.retain(|m| m.id != id);
            surface.take_events();
            if self.capture.is_some() {
                self.last_snapshot = Some(self.snapshot());
            }
        }
        self.refresh_labels();
    }

    /// `DeleteAnnotationNote`
    fn delete_note(&mut self, id: Uuid) {
        if self.capture.is_none() {
            return;
        }
        let Some(mark) = self.surface.as_ref().and_then(|s| s.mark(id)) else { return };
        let (kind, had_note) = (mark.kind, !mark.note.is_empty());
        if had_note {
            let before = self.snapshot();
            self.undo.push(before);
        }
        self.redo.clear();
        let surface = self.surface.as_mut().unwrap();
        if kind == EditorTool::Comment {
            if surface.selected() == Some(id) {
                surface.select(None);
            }
            surface.marks.retain(|m| m.id != id);
            surface.take_events();
        } else if let Some(mark) = surface.mark_mut(id) {
            mark.note.clear();
        }
        self.notes.expanded = None;
        self.notes.chip_rect = None;
        self.notes.focused = false;
        self.refresh_labels();
        self.last_snapshot = Some(self.snapshot());
    }

    /// Draws the expanded chip and the "+" note button (`RepositionChips`, `UpdateNoteButton`).
    pub(super) fn notes_ui(&mut self, ui: &mut egui::Ui, theme: &Theme, surface_rect: Rect, work: Rect) {
        let ctx = ui.ctx().clone();
        if self.notes.expanded.is_some_and(|id| self.surface.as_ref().and_then(|s| s.mark(id)).is_none()) {
            self.notes.expanded = None;
            self.notes.focused = false;
        }
        self.note_button_ui(ui, theme, surface_rect);
        let Some(id) = self.notes.expanded else {
            self.notes.chip_rect = None;
            return;
        };
        let surface = self.surface.as_ref().unwrap();
        let mark = surface.mark(id).unwrap();
        let height = self.notes.chip_rect.map_or(90.0, |r| r.height().max(90.0));
        let size = vec2(CHIP_WIDTH, height);
        let preferred = match mark.note_offset {
            Some(_) => {
                let badge = surface.badge(mark);
                let (cx, cy, r) = (surface_rect.min.x + badge.center.x as f32, surface_rect.min.y + badge.center.y as f32, badge.radius as f32);
                let mut x = cx + r + 8.0;
                if x + size.x > work.max.x {
                    x = cx - r - 8.0 - size.x;
                }
                pos2(x, cy - size.y / 2.0)
            }
            None => {
                let bounds = surface.display_bounds(mark);
                pos2(surface_rect.min.x + bounds.left() as f32, surface_rect.min.y + bounds.bottom() as f32 + 8.0)
            }
        };
        let position = clamp_chip(preferred, size, work);
        let mut note = mark.note.clone();
        let text_id = note_id(id);
        let focused = ctx.memory(|m| m.has_focus(text_id));
        let enter = focused && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let escape = focused && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let mut changed = false;
        let mut delete = false;
        let shadow = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(107) };
        let area = egui::Area::new(egui::Id::new("editor-note-chip")).order(egui::Order::Foreground).fixed_pos(position).show(&ctx, |ui| {
            egui::Frame::NONE.fill(theme::solid(&theme.palette.surface)).corner_radius(13).inner_margin(6).shadow(shadow).show(ui, |ui| {
                ui.set_width(CHIP_WIDTH - 12.0);
                ui.horizontal_top(|ui| {
                    let edit = egui::TextEdit::multiline(&mut note)
                        .id(text_id)
                        .font(theme::font(13.0))
                        .text_color(theme.text())
                        .frame(false)
                        .margin(vec2(7.0, 5.0))
                        .desired_rows(2)
                        .desired_width(CHIP_WIDTH - 12.0 - 29.0 - ui.spacing().item_spacing.x);
                    let response = ui.add(edit);
                    if self.notes.focus {
                        response.request_focus();
                        self.notes.focus = false;
                    }
                    changed = response.changed();
                    let close = egui::Button::new(egui::RichText::new(theme::glyph::CHROME_CLOSE).font(theme::icon(11.0)).color(theme.text())).frame(false);
                    delete = ui.add_sized([27.0, 27.0], close).on_hover_text(text("Удалить комментарий")).clicked();
                });
            });
        });
        let chip = area.response.rect;
        self.notes.chip_rect = Some(chip);
        if changed {
            // `OnAnnotationPropertyChanged`: labels, redo cleared, snapshot without an undo step.
            if let Some(mark) = self.surface.as_mut().and_then(|s| s.mark_mut(id)) {
                mark.note = note;
            }
            self.refresh_labels();
            self.redo.clear();
            self.last_snapshot = Some(self.snapshot());
        }
        if delete {
            self.delete_note(id);
            return;
        }
        let (pointer, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_pressed()));
        let pressed = pressed && !std::mem::take(&mut self.notes.fresh);
        let inside = pointer.is_some_and(|p| chip.contains(p));
        if inside {
            self.notes.entered = true;
        }
        let focused = ctx.memory(|m| m.has_focus(text_id));
        self.notes.focused = focused;
        // `Enter`, `Escape`, a press beside the chip (`FinishExpandedChipIfOutside`) or `MouseLeave` unfocused.
        if enter || escape || (pressed && !inside) || (self.notes.entered && !inside && !focused) {
            if focused {
                ctx.memory_mut(|m| m.surrender_focus(text_id));
            }
            self.finish_note();
        }
    }

    fn note_button_ui(&mut self, ui: &mut egui::Ui, theme: &Theme, surface_rect: Rect) {
        self.notes.button_rect = None;
        let Some(surface) = self.surface.as_ref() else { return };
        let Some(mark) = surface.selected_mark() else { return };
        if self.notes.expanded == Some(mark.id) || !mark.note.trim().is_empty() {
            return;
        }
        let id = mark.id;
        let bounds = surface.display_bounds(mark);
        let screen = ui.ctx().screen_rect();
        let x = (surface_rect.min.x + bounds.right() as f32 + 4.0).clamp(0.0, (screen.width() - NOTE_BUTTON).max(0.0));
        let y = (surface_rect.min.y + bounds.top() as f32 - 12.0).clamp(0.0, (screen.height() - NOTE_BUTTON).max(0.0));
        let rect = Rect::from_min_size(pos2(x, y), vec2(NOTE_BUTTON, NOTE_BUTTON));
        self.notes.button_rect = Some(rect);
        let response = ui.interact(rect, egui::Id::new("editor-add-note"), egui::Sense::click()).on_hover_text(text("Добавить комментарий"));
        let painter = ui.painter();
        let fill = if response.hovered() { theme::solid(&theme.palette.hover) } else { theme::solid(&theme.palette.surface) };
        painter.rect_filled(rect, 7, fill);
        let c = rect.center();
        let stroke = Stroke::new(1.6, theme.text());
        painter.line_segment([c - vec2(0.0, 5.0), c + vec2(0.0, 5.0)], stroke);
        painter.line_segment([c - vec2(5.0, 0.0), c + vec2(5.0, 0.0)], stroke);
        if response.clicked() {
            self.open_note(id, true);
        }
    }
}

/// `ClampChip`
fn clamp_chip(point: Pos2, size: egui::Vec2, work: Rect) -> Pos2 {
    pos2(
        point.x.clamp(work.min.x + 8.0, (work.max.x - size.x - 8.0).max(work.min.x + 8.0)),
        point.y.clamp(work.min.y + 8.0, (work.max.y - size.y - 8.0).max(work.min.y + 8.0)),
    )
}
