//! The editor's appearance controls: `ApplyAppearance`, the colour / thickness / font-size / fill
//! popovers, the shape / arrow / pencil menus, the shortcut sheet and the eyedropper
//! (`ScreenColorPicker`, here a mode of the editor window over a fresh screen copy).

use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Key, Modifiers, Pos2, Rect, Stroke, StrokeKind, TextureOptions};
use shotfairy_core::models::{AnnotationFill, AnnotationLineStyle, AnnotationShape};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::color::{hsv_to_rgb, rgb_to_hsv};
use shotfairy_render::mark::{EditorTool, Mark};
use shotfairy_render::{Color, RgbaImage};

use super::Editor;
use crate::appearance::{self, inspected_tool, inspector_view_of, PaletteSet, SecondCapsule, ToolAppearance, ToolSet};
use crate::editor_shortcuts;
use crate::i18n::text;
use crate::theme::{self, Theme};

const MENU_BACKGROUND: Color32 = Color32::from_rgba_premultiplied(23, 26, 32, 248);
const MENU_BORDER: Color32 = Color32::from_rgb(58, 66, 78);
const SWATCH_RING: Color32 = Color32::from_rgb(120, 130, 146);
const EMPTY_SLOT: Color32 = Color32::from_rgb(70, 83, 102);
const LONG_PRESS: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Popover {
    Appearance,
    Thickness,
    FontSize,
    Fill,
    Shortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuKind {
    Shape,
    Arrow,
    Pencil,
}

/// One change of `ApplyAppearance(color, thickness, shape, fill, arrowStyle, fillColor, fontSize, lineStyle)`.
#[derive(Default)]
pub(super) struct Change {
    pub color: Option<Color>,
    pub thickness: Option<f64>,
    pub shape: Option<AnnotationShape>,
    pub fill: Option<AnnotationFill>,
    pub arrow_style: Option<String>,
    pub fill_color: Option<Color>,
    pub font_size: Option<f64>,
    pub line_style: Option<AnnotationLineStyle>,
}

/// `ColorPickState`
pub(super) struct PickRestore {
    marks: Vec<Mark>,
    tools: ToolSet,
    appearance_changed: bool,
    defaults_changed: bool,
}

pub(super) struct Picking {
    screen: Arc<RgbaImage>,
    restore: PickRestore,
    loupe: Option<egui::TextureHandle>,
    last: Option<(u32, u32)>,
}

/// The appearance state the editor keeps between frames.
pub(super) struct AppearanceState {
    pub tools: ToolSet,
    pub palette: PaletteSet,
    pub custom_colors: Vec<String>,
    pub defaults_changed: bool,
    pub before: Option<super::Snapshot>,
    pub changed: bool,
    pub popover: Option<Popover>,
    pub popover_rect: Option<Rect>,
    pub menu: Option<(MenuKind, Rect)>,
    pub menu_rect: Option<Rect>,
    pub press: Option<(EditorTool, std::time::Instant, bool)>,
    pub hex: String,
    pub hex_invalid: bool,
    pub hsv: (f64, f64, f64),
    pub spectrum_drag: Option<bool>,
    pub picking: Option<Picking>,
    /// Anchors of the popovers in window points: colour capsule, fill square, line capsule, "?".
    pub anchors: [Rect; 4],
    pub swallow_press: bool,
}

impl AppearanceState {
    pub fn new(settings: &HotkeySettings) -> Self {
        Self {
            tools: appearance::read(settings),
            palette: appearance::palette_for(settings),
            custom_colors: settings.custom_palette_colors.clone(),
            defaults_changed: false,
            before: None,
            changed: false,
            popover: None,
            popover_rect: None,
            menu: None,
            menu_rect: None,
            press: None,
            hex: String::new(),
            hex_invalid: false,
            hsv: (0.0, 1.0, 1.0),
            spectrum_drag: None,
            picking: None,
            anchors: [Rect::NOTHING; 4],
            swallow_press: false,
        }
    }

    /// `AppearanceOf`
    pub fn of(&self, tool: EditorTool) -> ToolAppearance {
        self.tools.get(&tool).or_else(|| self.tools.get(&EditorTool::Rectangle)).cloned().unwrap_or_default()
    }

    /// `ActiveShape`
    pub fn active_shape(&self) -> AnnotationShape {
        self.of(EditorTool::Rectangle).shape
    }

    /// Whether a press at `p` belongs to an open popover or menu.
    pub fn covers(&self, p: Pos2) -> bool {
        self.popover_rect.is_some_and(|r| r.contains(p)) || self.menu_rect.is_some_and(|r| r.contains(p))
    }

    pub fn is_open(&self) -> bool {
        self.popover.is_some() || self.menu.is_some()
    }
}

/// What the inspector shows: the selected mark or the armed tool's defaults.
struct Inspected {
    tool: EditorTool,
    color: Color,
    thickness: f64,
    line_style: AnnotationLineStyle,
    fill: AnnotationFill,
    fill_color: Color,
    font_size: f64,
    shape: AnnotationShape,
    arrow_style: String,
    selected: bool,
}

impl Editor {
    fn inspected(&self) -> Inspected {
        let surface = self.surface.as_ref();
        let selected = surface.and_then(|s| s.selected_mark());
        let tool = inspected_tool(selected, surface.map_or(EditorTool::Select, |s| s.tool));
        let defaults = self.appearance.of(tool);
        let color = selected.map_or(defaults.color, |m| m.color);
        let fill_color = selected.map_or(defaults.fill_color, |m| m.fill_color).unwrap_or(color);
        let shaped = selected.is_some_and(|m| matches!(m.kind, EditorTool::Rectangle | EditorTool::Blur));
        Inspected {
            tool,
            color,
            thickness: selected.map_or(defaults.thickness, |m| m.thickness),
            line_style: if tool.takes_line_style() { selected.map_or(defaults.line_style, |m| m.line_style) } else { AnnotationLineStyle::Solid },
            fill: selected.map_or(defaults.fill, |m| m.fill),
            fill_color,
            font_size: selected.map_or(defaults.font_size, |m| m.font_size),
            shape: if shaped { selected.unwrap().shape } else { self.appearance.active_shape() },
            arrow_style: selected.filter(|m| m.kind == EditorTool::Arrow).map_or(defaults.arrow_style.clone(), |m| m.arrow_style.clone()),
            selected: selected.is_some(),
        }
    }

    /// `SyncSurfaceDefaults`
    pub(super) fn sync_surface_defaults(&mut self) {
        let Some(surface) = self.surface.as_mut() else { return };
        let a = self.appearance.of(surface.tool);
        let active = &mut surface.active;
        active.color = a.color;
        active.thickness = a.thickness;
        active.shape = self.appearance.active_shape();
        active.fill = a.fill;
        active.fill_color = a.fill_color;
        active.line_style = a.line_style;
        active.font_size = a.font_size;
        active.arrow_style = a.arrow_style;
    }

    /// `ApplyAppearance`
    pub(super) fn apply_appearance(&mut self, change: Change) {
        let Some(surface) = self.surface.as_mut() else { return };
        let tool = inspected_tool(surface.selected_mark(), surface.tool);
        let view = inspector_view_of(tool);
        let selected = surface.selected();
        let state = &mut self.appearance;
        let mut keep = |state: &mut AppearanceState, edit: &dyn Fn(&mut ToolAppearance)| {
            if let Some(before) = state.tools.get(&tool) {
                let mut after = before.clone();
                edit(&mut after);
                state.defaults_changed |= after != *before;
                state.tools.insert(tool, after);
            }
        };
        let mut mark_changed = false;
        let mark = selected.and_then(|id| surface.mark_mut(id));
        let mut mark = mark;
        if let Some(c) = change.color.filter(|_| view.stroke) {
            if let Some(m) = mark.as_deref_mut() {
                m.color = c;
                mark_changed = true;
            }
            keep(state, &|a| a.color = c);
        }
        if let Some(t) = change.thickness.filter(|_| view.second == SecondCapsule::Line) {
            if let Some(m) = mark.as_deref_mut() {
                m.thickness = t;
                mark_changed = true;
            }
            keep(state, &|a| a.thickness = t);
        }
        if let Some(shape) = change.shape.filter(|_| tool == EditorTool::Rectangle) {
            match mark.as_deref_mut() {
                Some(m) => {
                    m.shape = shape;
                    mark_changed = true;
                }
                None => {
                    state.defaults_changed |= state.active_shape() != shape;
                    for t in [EditorTool::Rectangle, EditorTool::Blur] {
                        let mut a = state.of(t);
                        a.shape = shape;
                        state.tools.insert(t, a);
                    }
                }
            }
        }
        if let Some(fill) = change.fill.filter(|_| view.fill_swatch) {
            match mark.as_deref_mut() {
                Some(m) => {
                    m.fill = fill;
                    mark_changed = true;
                }
                None => keep(state, &|a| a.fill = fill),
            }
        }
        if let Some(fc) = change.fill_color.filter(|_| view.fill_swatch) {
            match mark.as_deref_mut() {
                Some(m) => {
                    m.fill_color = Some(fc);
                    mark_changed = true;
                }
                None => keep(state, &|a| a.fill_color = Some(fc)),
            }
        }
        if let Some(style) = change.arrow_style.filter(|_| tool == EditorTool::Arrow) {
            match mark.as_deref_mut() {
                Some(m) => {
                    m.arrow_style = style;
                    mark_changed = true;
                }
                None => keep(state, &|a| a.arrow_style = style.clone()),
            }
        }
        if let Some(line) = change.line_style.filter(|_| tool.takes_line_style()) {
            match mark.as_deref_mut() {
                Some(m) => {
                    m.line_style = line;
                    mark_changed = true;
                }
                None => keep(state, &|a| a.line_style = line),
            }
        }
        if let Some(size) = change.font_size.filter(|_| view.second == SecondCapsule::FontSize) {
            let size = shotfairy_render::text::marks::clamp(size);
            match mark.as_deref_mut() {
                Some(m) => {
                    m.font_size = size;
                    shotfairy_render::surface::fit_text(m);
                    mark_changed = true;
                }
                None => keep(state, &|a| a.font_size = size),
            }
        }
        state.changed |= mark_changed;
        if let (Some(id), true) = (selected, state.changed) {
            surface.bring_to_front(id);
        }
        self.dirty = true;
        // `SyncAppearance` → `SyncSurfaceDefaults`: the next mark takes the new defaults.
        self.sync_surface_defaults();
    }

    /// `OpenAppearance` / `OpenThickness` / `OpenFontSize` / `OpenFill`: toggles.
    pub(super) fn open_popover(&mut self, popover: Popover) {
        if self.appearance.popover == Some(popover) {
            self.close_popovers();
            return;
        }
        self.close_popovers();
        if self.capture.is_none() {
            return;
        }
        if popover != Popover::Shortcuts {
            self.appearance.before = Some(self.snapshot());
            self.appearance.changed = false;
        }
        self.appearance.popover = Some(popover);
    }

    /// `ClosePopovers` (the `Closed` handlers commit).
    pub(super) fn close_popovers(&mut self) {
        let was = self.appearance.popover.take().is_some_and(|p| p != Popover::Shortcuts) || self.appearance.menu.take().is_some();
        self.appearance.popover_rect = None;
        self.appearance.menu_rect = None;
        if was {
            self.commit_appearance_edit();
        }
    }

    fn open_menu(&mut self, kind: MenuKind, anchor: Rect) {
        self.close_popovers();
        if self.capture.is_some() {
            self.appearance.before = Some(self.snapshot());
            self.appearance.changed = false;
        }
        self.appearance.menu = Some((kind, anchor));
    }

    /// `CommitAppearanceEdit`
    fn commit_appearance_edit(&mut self) {
        if self.appearance.changed && self.capture.is_some() {
            if let Some(before) = self.appearance.before.take() {
                self.undo.push(before);
                self.redo.clear();
                self.last_snapshot = Some(self.snapshot());
            }
        }
        self.appearance.before = None;
        self.appearance.changed = false;
        self.flush_appearance_defaults();
    }

    /// `FlushAppearanceDefaults` / `SaveAppearanceDefaults`
    pub(super) fn flush_appearance_defaults(&mut self) {
        if !std::mem::take(&mut self.appearance.defaults_changed) {
            return;
        }
        let Some((mut settings, _)) = HotkeySettings::try_read(&self.settings_path) else { return };
        appearance::write(&mut settings, &self.appearance.tools);
        settings.annotation_palette = self.appearance.palette.id.to_owned();
        settings.custom_palette_colors = self.appearance.custom_colors.clone();
        settings.annotation_pencil = if self.pencil == EditorTool::Highlight { "highlight".into() } else { "pen".into() };
        if let Err(error) = settings.save(&self.settings_path) {
            crate::trace::write(&format!("Saving the tool appearance failed: {error}"));
        }
    }

    /// `SelectPalette`
    fn select_palette(&mut self, palette: PaletteSet) {
        if palette != self.appearance.palette {
            self.appearance.palette = palette;
            self.appearance.defaults_changed = true;
        }
    }

    /// `RememberCustomColor`
    fn remember_custom_color(&mut self, color: Color) {
        appearance::remember_custom_color(&mut self.appearance.custom_colors, color);
        self.appearance.defaults_changed = true;
        if self.appearance.palette.id == "custom" {
            self.appearance.palette = appearance::custom_palette(&self.appearance.custom_colors);
        }
    }

    // ---- toolbar capsules ----

    /// `ToolbarProperties`: the stroke/fill capsule and the second capsule.
    pub(super) fn properties_ui(&mut self, ui: &mut egui::Ui, theme: &mut Theme, rect: Rect) {
        let i = self.inspected();
        let view = inspector_view_of(i.tool);
        let painter = ui.painter().clone();
        let ctx = ui.ctx().clone();
        let opacity = if view.enabled { 1.0 } else { 0.28 };
        let ring = Color32::from_rgb(0xD9, 0xDE, 0xE8);
        // Colour capsule.
        let capsule_width = if view.fill_swatch { 10.0 + 18.0 + 7.0 + 18.0 + 10.0 } else { 38.0 };
        let capsule = Rect::from_min_size(rect.min, vec2(capsule_width, rect.height()));
        let square = Rect::from_center_size(pos2(capsule.left() + 10.0 + 18.0 + 7.0 + 9.0, capsule.center().y), vec2(18.0, 18.0));
        self.appearance.anchors[0] = capsule;
        self.appearance.anchors[1] = square;
        if view.stroke {
            let response = ui.interact(capsule, egui::Id::new("editor-color-capsule"), egui::Sense::click()).on_hover_text(text("Обводка"));
            if response.hovered() && view.enabled {
                painter.rect_filled(capsule.shrink(1.0), 9, theme::solid(&theme.palette.hover));
            }
            let dot = pos2(capsule.left() + 19.0, capsule.center().y);
            painter.circle(dot, 9.0, theme::color32(i.color).gamma_multiply(opacity), Stroke::new(1.0, ring.gamma_multiply(opacity)));
            if view.fill_swatch {
                let fill = match i.fill {
                    AnnotationFill::Solid => theme::color32(i.fill_color),
                    AnnotationFill::Translucent => theme::color32(i.fill_color.with_alpha(64)),
                    _ => Color32::TRANSPARENT,
                };
                painter.rect_filled(square, 4, fill.gamma_multiply(opacity));
                if i.fill == AnnotationFill::Blur {
                    paint_blur_preview(&painter, square.shrink(1.0));
                }
                if i.fill == AnnotationFill::None {
                    let s = square.shrink(3.0);
                    painter.line_segment([s.left_bottom(), s.right_top()], Stroke::new(1.6, Color32::from_rgb(0xFF, 0x5C, 0x5C).gamma_multiply(opacity)));
                }
                painter.rect_stroke(square, 4, Stroke::new(1.0, ring.gamma_multiply(opacity)), StrokeKind::Inside);
            }
            if response.clicked() && view.enabled && !self.appearance.swallow_press {
                let on_square = view.fill_swatch && response.interact_pointer_pos().is_some_and(|p| square.contains(p));
                if on_square {
                    self.open_fill_from_square();
                } else {
                    self.open_popover(Popover::Appearance);
                }
            }
        }
        // Second capsule.
        if view.second == SecondCapsule::None {
            self.appearance.anchors[2] = Rect::NOTHING;
            return;
        }
        let value = match view.second {
            SecondCapsule::FontSize => format!("{:.0} pt", i.font_size),
            SecondCapsule::Shape => text(appearance::shape_name(i.shape)),
            _ => format!("{:.0} px", i.thickness),
        };
        let value_galley = ctx.fonts(|f| f.layout_no_wrap(value, theme::font(12.0), Color32::from_rgb(0xEE, 0xF2, 0xF8)));
        let glyph = match view.second {
            SecondCapsule::FontSize => Some("A"),
            SecondCapsule::Shape => Some("▢"),
            _ => None,
        };
        let glyph_width = if glyph.is_some() { 14.0 } else { 0.0 };
        let sample_width = if view.second == SecondCapsule::Line { 7.0 + 22.0 } else { 0.0 };
        let width = (10.0 + glyph_width + value_galley.size().x + sample_width + 7.0 + 9.0 + 10.0).max(36.0);
        let line = Rect::from_min_size(pos2(capsule.right() + 6.0, rect.top()), vec2(width, rect.height()));
        self.appearance.anchors[2] = line;
        let tip = match view.second {
            SecondCapsule::FontSize => text("Размер"),
            SecondCapsule::Shape => text("Фигура"),
            _ => text("Толщина"),
        };
        let response = ui.interact(line, egui::Id::new("editor-line-capsule"), egui::Sense::click()).on_hover_text(tip);
        if response.hovered() && view.enabled {
            painter.rect_filled(line.shrink(1.0), 9, theme::solid(&theme.palette.hover));
        }
        let mut x = line.left() + 10.0;
        let y = line.center().y;
        if let Some(glyph) = glyph {
            painter.text(pos2(x, y), Align2::LEFT_CENTER, glyph, theme::font(13.0), theme.text().gamma_multiply(opacity));
            x += glyph_width;
        }
        painter.galley(pos2(x, y - value_galley.size().y / 2.0), value_galley.clone(), Color32::WHITE);
        x += value_galley.size().x;
        if view.second == SecondCapsule::Line {
            x += 7.0;
            let pen = Stroke::new(i.thickness.clamp(1.0, 6.0) as f32, ring.gamma_multiply(opacity));
            dashed_line(&painter, pos2(x, y), pos2(x + 22.0, y), pen, i.line_style);
            x += 22.0;
        }
        x += 7.0;
        chevron(&painter, pos2(x + 4.5, y), theme.text().gamma_multiply(opacity));
        if response.clicked() && view.enabled && !self.appearance.swallow_press {
            match view.second {
                SecondCapsule::FontSize => self.open_popover(Popover::FontSize),
                SecondCapsule::Shape => self.open_menu(MenuKind::Shape, line),
                SecondCapsule::None => {}
                SecondCapsule::Line => self.open_popover(Popover::Thickness),
            }
        }
        let _ = theme;
    }

    /// `OpenFillFromSquare`
    fn open_fill_from_square(&mut self) {
        let has_selection = self.surface.as_ref().is_some_and(|s| s.selected().is_some());
        let tool = self.surface.as_ref().map_or(EditorTool::Select, |s| s.tool);
        if !has_selection && !inspector_view_of(tool).fill_swatch {
            self.select_tool(EditorTool::Rectangle);
        }
        self.open_popover(Popover::Fill);
    }

    /// Long press on Rectangle / Arrow / Pen opens their menu (`AttachLongPress`).
    /// Returns whether the click must be ignored because the menu opened.
    pub(super) fn long_press(&mut self, ctx: &egui::Context, response: &egui::Response, tool: EditorTool, button: Rect) -> bool {
        let kind = match tool {
            EditorTool::Rectangle => MenuKind::Shape,
            EditorTool::Arrow => MenuKind::Arrow,
            EditorTool::Pen | EditorTool::Highlight => MenuKind::Pencil,
            _ => return false,
        };
        let down = response.is_pointer_button_down_on();
        match self.appearance.press {
            Some((t, since, fired)) if t == tool => {
                if !down {
                    self.appearance.press = None;
                    return fired;
                }
                if !fired && since.elapsed() >= LONG_PRESS && response.hovered() {
                    self.appearance.press = Some((t, since, true));
                    self.open_menu(kind, button);
                } else if !fired {
                    ctx.request_repaint_after(std::time::Duration::from_millis(40));
                }
                true
            }
            _ if down => {
                self.appearance.press = Some((tool, std::time::Instant::now(), false));
                ctx.request_repaint_after(LONG_PRESS);
                false
            }
            _ => false,
        }
    }

    pub(super) fn open_tool_menu(&mut self, tool: EditorTool, anchor: Rect) {
        let kind = match tool {
            EditorTool::Rectangle => MenuKind::Shape,
            EditorTool::Arrow => MenuKind::Arrow,
            _ => MenuKind::Pencil,
        };
        if self.appearance.menu.is_some_and(|(k, _)| k == kind) {
            self.close_popovers();
        } else {
            self.open_menu(kind, anchor);
        }
    }

    // ---- popovers ----

    /// Draws whatever popover or menu is open; a press outside closes it and is swallowed.
    pub(super) fn popovers_ui(&mut self, ctx: &egui::Context, theme: &mut Theme) {
        let (pressed, released, position) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.interact_pos()));
        if pressed && self.appearance.is_open() && position.is_some_and(|p| !self.appearance.covers(p)) {
            let on_anchor = position.is_some_and(|p| self.appearance.anchors.iter().any(|a| a.contains(p)));
            self.close_popovers();
            self.appearance.swallow_press = true;
            let _ = on_anchor;
        }
        if released {
            // The press that closed a popover ends here; the next frame sees ordinary clicks again.
            ctx.request_repaint();
        } else if !ctx.input(|i| i.pointer.primary_down()) {
            self.appearance.swallow_press = false;
        }
        if let Some((kind, anchor)) = self.appearance.menu {
            self.menu_ui(ctx, kind, anchor);
        }
        if let Some(popover) = self.appearance.popover {
            let anchor = match popover {
                Popover::Appearance => self.appearance.anchors[0],
                Popover::Fill => self.appearance.anchors[1],
                Popover::Thickness | Popover::FontSize => self.appearance.anchors[2],
                Popover::Shortcuts => self.appearance.anchors[3],
            };
            let width = match popover {
                Popover::Appearance | Popover::Fill => 280.0,
                Popover::Thickness => 252.0,
                Popover::FontSize => 276.0,
                Popover::Shortcuts => 0.0,
            };
            let screen = ctx.screen_rect();
            let last = self.appearance.popover_rect.map_or(vec2(width, 300.0), |r| r.size());
            let mut origin = pos2(anchor.left(), anchor.bottom() + 8.0);
            origin.x = origin.x.min(screen.right() - last.x - 4.0).max(screen.left() + 4.0);
            if origin.y + last.y > screen.bottom() - 4.0 {
                origin.y = (anchor.top() - 8.0 - last.y).max(screen.top() + 4.0);
            }
            let palette = theme.palette;
            let response = egui::Area::new(egui::Id::new(("editor-popover", popover as u8)))
                .order(egui::Order::Foreground)
                .fixed_pos(origin)
                .show(ctx, |ui| {
                    let frame = egui::Frame::NONE
                        .fill(theme::solid(&palette.surface))
                        .stroke(Stroke::new(1.0, theme::solid(&palette.surface_line)))
                        .corner_radius(14)
                        .inner_margin(18);
                    frame.show(ui, |ui| {
                        if width > 0.0 {
                            ui.set_width(width - 38.0);
                        }
                        ui.style_mut().spacing.item_spacing = vec2(0.0, 0.0);
                        match popover {
                            Popover::Appearance => self.appearance_popover(ui, theme),
                            Popover::Thickness => self.thickness_popover(ui, theme),
                            Popover::FontSize => self.font_size_popover(ui, theme),
                            Popover::Fill => self.fill_popover(ui, theme),
                            Popover::Shortcuts => self.shortcut_sheet(ui, theme),
                        }
                    });
                });
            if self.appearance.popover == Some(popover) {
                self.appearance.popover_rect = Some(response.response.rect);
            }
            let escape = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            if escape {
                self.close_popovers();
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, theme: &Theme, title: &str, value: Option<String>, close: bool) -> bool {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, text(title), theme::semibold(13.0), theme.text());
        if let Some(value) = value {
            painter.text(pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, value, theme::font(13.0), theme.text());
        }
        let mut closed = false;
        if close {
            let button = Rect::from_min_size(pos2(rect.right() - 22.0, rect.top()), vec2(22.0, 22.0));
            let response = ui.interact(button, ui.id().with("close"), egui::Sense::click()).on_hover_text(text("Закрыть"));
            if response.hovered() {
                ui.painter().rect_filled(button, 9, theme::solid(&theme.palette.hover));
            }
            ui.painter().text(button.center(), Align2::CENTER_CENTER, "\u{E8BB}", theme::icon(11.0), theme.text());
            closed = response.clicked();
        }
        ui.add_space(12.0);
        closed
    }

    /// A row of `SegmentButton`s on the elevated plate; returns the clicked index.
    fn segments(&self, ui: &mut egui::Ui, theme: &Theme, id: &str, count: usize, checked: impl Fn(usize) -> bool, enabled: bool, content: impl Fn(&egui::Painter, Rect, usize, Color32), tips: impl Fn(usize) -> String) -> Option<usize> {
        let width = ui.available_width();
        let (plate, _) = ui.allocate_exact_size(vec2(width, 36.0), egui::Sense::hover());
        ui.painter().rect_filled(plate, 8, theme::solid(&theme.palette.elevated));
        let inner = plate.shrink(3.0);
        let cell = inner.width() / count as f32;
        let mut clicked = None;
        let alpha = if enabled { 1.0 } else { 0.4 };
        for index in 0..count {
            let rect = Rect::from_min_size(pos2(inner.left() + cell * index as f32, inner.top()), vec2(cell, 30.0));
            let response = ui.interact(rect, ui.id().with((id, index)), egui::Sense::click()).on_hover_text(tips(index));
            if checked(index) {
                ui.painter().rect_filled(rect, 6, theme::solid(&theme.accent.accent_soft));
            } else if response.hovered() && enabled {
                ui.painter().rect_filled(rect, 6, theme::solid(&theme.palette.hover));
            }
            content(ui.painter(), rect, index, theme.text().gamma_multiply(alpha));
            if response.clicked() && enabled {
                clicked = Some(index);
            }
        }
        clicked
    }

    /// `BuildSwatches`: 34×34 cells, 3 px apart, the custom palette padded to twelve.
    fn swatches(&self, ui: &mut egui::Ui, id: &str, current: Color, enabled: bool) -> Option<Color> {
        let colors: Vec<Color> = self.appearance.palette.colors.iter().filter_map(|c| Color::parse(c)).collect();
        let slots = if self.appearance.palette.id == "custom" { appearance::CUSTOM_PALETTE_SIZE } else { colors.len() };
        let width = ui.available_width() + 6.0;
        let per_row = ((width / 40.0).floor() as usize).max(1);
        let rows = slots.div_ceil(per_row);
        let (area, _) = ui.allocate_exact_size(vec2(width - 6.0, rows as f32 * 40.0), egui::Sense::hover());
        let mut picked = None;
        for slot in 0..slots {
            let (row, column) = (slot / per_row, slot % per_row);
            let cell = Rect::from_min_size(pos2(area.left() - 3.0 + column as f32 * 40.0 + 3.0, area.top() + row as f32 * 40.0 + 3.0), vec2(34.0, 34.0));
            let center = cell.center();
            match colors.get(slot) {
                Some(&color) => {
                    let response = ui.interact(cell, ui.id().with((id, slot)), egui::Sense::click()).on_hover_text(appearance::hex(color));
                    let painter = ui.painter();
                    if response.hovered() && enabled {
                        painter.rect_filled(cell, 9, Color32::from_white_alpha(20));
                    }
                    if color == current {
                        painter.rect_stroke(cell, 9, Stroke::new(1.0, Color32::WHITE), StrokeKind::Inside);
                    }
                    let alpha = if enabled { 1.0 } else { 0.4 };
                    painter.circle(center, 11.0, theme::color32(color).gamma_multiply(alpha), Stroke::new(1.0, SWATCH_RING.gamma_multiply(alpha)));
                    if response.clicked() && enabled {
                        picked = Some(color);
                    }
                }
                None => dashed_circle(ui.painter(), center, 11.0, EMPTY_SLOT),
            }
        }
        picked
    }

    fn appearance_popover(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        if self.header(ui, theme, "Обводка", None, true) {
            self.close_popovers();
            return;
        }
        let palettes = appearance::palettes();
        let current_id = self.appearance.palette.id;
        let chosen = self.segments(
            ui,
            theme,
            "palette",
            4,
            |i| palettes[i].id == current_id,
            true,
            |p, r, i, c| {
                p.text(r.center(), Align2::CENTER_CENTER, text(palettes[i].name_key), theme::font(11.0), c);
            },
            |i| text(palettes[i].name_key),
        );
        if let Some(index) = chosen {
            let palette = if index == 3 { appearance::custom_palette(&self.appearance.custom_colors) } else { palettes[index].clone() };
            self.select_palette(palette);
        }
        ui.add_space(12.0);
        let color = self.inspected().color;
        if let Some(picked) = self.spectrum_ui(ui, theme, color) {
            self.apply_appearance(Change { color: Some(picked), ..Change::default() });
        }
        ui.add_space(12.0);
        let (label, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), egui::Sense::hover());
        ui.painter().text(label.left_center(), Align2::LEFT_CENTER, text("Сохранённые цвета"), theme::font(11.0), theme.muted());
        ui.add_space(4.0);
        if let Some(picked) = self.swatches(ui, "color", color, true) {
            self.apply_appearance(Change { color: Some(picked), ..Change::default() });
        }
        ui.add_space(10.0);
        let color = self.inspected().color;
        let mut eyedropper = false;
        let mut add = false;
        ui.horizontal(|ui| {
            let hex_width = ui.available_width() - 80.0;
            let id = ui.id().with("hex");
            let focused = ui.memory(|m| m.has_focus(id));
            if !focused {
                self.appearance.hex = appearance::hex(color);
            }
            let border = if self.appearance.hex_invalid { Color32::from_rgb(255, 110, 110) } else { EMPTY_SLOT };
            let frame = egui::Frame::NONE.fill(theme::solid(&theme.palette.elevated)).stroke(Stroke::new(1.0, border)).corner_radius(7).inner_margin(egui::Margin::symmetric(8, 8));
            let edit = frame
                .show(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.appearance.hex).id(id).char_limit(7).frame(false).desired_width(hex_width - 18.0).font(theme::font(13.0)))
                })
                .inner;
            if edit.changed() {
                self.appearance.hex_invalid = false;
            }
            if edit.lost_focus() {
                self.apply_hex();
            }
            ui.add_space(6.0);
            let (button, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
            let response = response.on_hover_text(text("Взять цвет с экрана"));
            if response.hovered() {
                ui.painter().rect_filled(button, 9, theme::solid(&theme.palette.hover));
            }
            ui.painter().text(button.center(), Align2::CENTER_CENTER, "\u{EF3C}", theme::icon(16.0), theme.text());
            eyedropper = response.clicked();
            ui.add_space(6.0);
            let (button, response) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::click());
            let response = response.on_hover_text(text("Добавить цвет в свою палитру"));
            if response.hovered() {
                ui.painter().rect_filled(button, 9, theme::solid(&theme.palette.hover));
            }
            ui.painter().text(button.center(), Align2::CENTER_CENTER, "\u{E710}", theme::icon(14.0), theme.text());
            add = response.clicked();
        });
        if add {
            // `OnAddColorClick` keeps the inspected tool's default colour.
            let tool = self.inspected().tool;
            let kept = self.appearance.of(tool).color;
            self.remember_custom_color(kept);
        }
        if eyedropper {
            self.begin_pick(ui.ctx());
        }
    }

    /// `ApplyHex`
    fn apply_hex(&mut self) {
        let value = self.appearance.hex.trim().trim_start_matches('#').to_owned();
        match (value.len() == 6).then(|| u32::from_str_radix(&value, 16).ok()).flatten() {
            Some(rgb) => {
                let color = Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
                self.apply_appearance(Change { color: Some(color), ..Change::default() });
            }
            None => self.appearance.hex_invalid = true,
        }
    }

    /// `ColorSpectrum`: 160×160 saturation/brightness square and a 16 px hue strip.
    fn spectrum_ui(&mut self, ui: &mut egui::Ui, theme: &Theme, color: Color) -> Option<Color> {
        let (h, s, v) = self.appearance.hsv;
        if self.appearance.spectrum_drag.is_none() && hsv_to_rgb(h, s, v) != color.with_alpha(255) {
            let (hue, saturation, value) = rgb_to_hsv(color);
            if saturation > 0.0 {
                self.appearance.hsv.0 = hue;
            }
            self.appearance.hsv.1 = saturation;
            self.appearance.hsv.2 = value;
        }
        let width = ui.available_width();
        let (area, _) = ui.allocate_exact_size(vec2(width, 160.0), egui::Sense::hover());
        let left = area.center().x - (160.0 + 12.0 + 16.0) / 2.0;
        let square = Rect::from_min_size(pos2(left, area.top()), vec2(160.0, 160.0));
        let hue = Rect::from_min_size(pos2(square.right() + 12.0, area.top()), vec2(16.0, 160.0));
        let (h, s, v) = self.appearance.hsv;
        let pure = theme::color32(hsv_to_rgb(h, 1.0, 1.0));
        let painter = ui.painter();
        gradient(painter, square, [Color32::WHITE, pure, pure, Color32::WHITE]);
        gradient(painter, square, [Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::BLACK, Color32::BLACK]);
        painter.rect_stroke(square, 6, Stroke::new(1.0, theme::solid(&theme.palette.elevated_line)), StrokeKind::Outside);
        let stops = [(255, 0, 0), (255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255), (255, 0, 0)];
        for k in 0..6 {
            let top = Color32::from_rgb(stops[k].0, stops[k].1, stops[k].2);
            let bottom = Color32::from_rgb(stops[k + 1].0, stops[k + 1].1, stops[k + 1].2);
            let band = Rect::from_min_max(pos2(hue.left(), hue.top() + hue.height() * k as f32 / 6.0), pos2(hue.right(), hue.top() + hue.height() * (k + 1) as f32 / 6.0));
            gradient(painter, band, [top, top, bottom, bottom]);
        }
        painter.rect_stroke(hue, 6, Stroke::new(1.0, theme::solid(&theme.palette.elevated_line)), StrokeKind::Outside);
        let marker = pos2(square.left() + s as f32 * 160.0, square.top() + (1.0 - v as f32) * 160.0);
        painter.circle_stroke(marker, 7.0, Stroke::new(3.0, Color32::from_black_alpha(0x66)));
        painter.circle_stroke(marker, 7.0, Stroke::new(1.5, Color32::WHITE));
        let hue_y = hue.top() + (h / 360.0) as f32 * 160.0;
        let bar = Rect::from_center_size(pos2(hue.center().x, hue_y), vec2(22.0, 4.0));
        painter.rect(bar, 2, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(0x66)), StrokeKind::Inside);

        let square_response = ui.interact(square, ui.id().with("spectrum-square"), egui::Sense::drag()).on_hover_cursor(CursorIcon::Crosshair);
        let hue_response = ui.interact(hue, ui.id().with("spectrum-hue"), egui::Sense::drag()).on_hover_cursor(CursorIcon::Crosshair);
        let mut changed = false;
        if square_response.is_pointer_button_down_on() {
            if let Some(p) = square_response.interact_pointer_pos() {
                // `PickInSquare`
                self.appearance.hsv.1 = ((p.x - square.left()) / 160.0).clamp(0.0, 1.0) as f64;
                self.appearance.hsv.2 = 1.0 - ((p.y - square.top()) / 160.0).clamp(0.0, 1.0) as f64;
                self.appearance.spectrum_drag = Some(true);
                changed = true;
            }
        } else if hue_response.is_pointer_button_down_on() {
            if let Some(p) = hue_response.interact_pointer_pos() {
                // `PickInHue`
                self.appearance.hsv.0 = ((p.y - hue.top()) / 160.0).clamp(0.0, 1.0) as f64 * 360.0;
                self.appearance.spectrum_drag = Some(false);
                changed = true;
            }
        } else {
            self.appearance.spectrum_drag = None;
        }
        changed.then(|| {
            let (h, s, v) = self.appearance.hsv;
            hsv_to_rgb(h, s, v)
        })
    }

    fn thickness_popover(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let i = self.inspected();
        let view = inspector_view_of(i.tool);
        let is_line = view.second == SecondCapsule::Line;
        let value = if is_line { format!("{:.0} px", i.thickness) } else { "—".into() };
        self.header(ui, theme, "Толщина", Some(value), false);
        let presets = appearance::thickness_presets_for(i.tool);
        let picked = self.segments(
            ui,
            theme,
            "thickness",
            4,
            |k| (presets[k] - i.thickness).abs() < 0.001,
            true,
            |p, r, k, c| {
                let h = presets[k].min(20.0) as f32;
                p.rect_filled(Rect::from_center_size(r.center(), vec2(24.0, h)), h / 2.0, c);
            },
            |k| format!("{:.0} px", presets[k]),
        );
        if let Some(k) = picked {
            self.apply_appearance(Change { thickness: Some(presets[k]), ..Change::default() });
        }
        ui.add_space(12.0);
        let highlight = i.tool == EditorTool::Highlight;
        let (min, max) = if highlight { (4.0, 48.0) } else { (1.0, 16.0) };
        let mut value = i.thickness.clamp(min, max);
        let slider = ui.add_enabled(is_line, egui::Slider::new(&mut value, min..=max).step_by(1.0).show_value(false).trailing_fill(true));
        if slider.changed() {
            self.apply_appearance(Change { thickness: Some(value.round()), ..Change::default() });
        }
        ui.add_space(12.0);
        let (preview, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(preview, 7, theme::solid(&theme.palette.elevated));
        if is_line {
            let i = self.inspected();
            let color = theme::color32(i.color).gamma_multiply(if highlight { 0.4 } else { 1.0 });
            let y = preview.center().y;
            dashed_line(painter, pos2(preview.left() + 15.0, y), pos2(preview.left() + 201.0, y), Stroke::new(i.thickness.min(24.0) as f32, color), i.line_style);
        }
        ui.add_space(18.0);
        let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), egui::Sense::hover());
        ui.painter().text(title.left_center(), Align2::LEFT_CENTER, text("Линия"), theme::semibold(13.0), theme.text());
        ui.add_space(8.0);
        let styles = [AnnotationLineStyle::Solid, AnnotationLineStyle::Dashed, AnnotationLineStyle::Dotted];
        let names = ["Сплошная", "Пунктир", "Точки"];
        let current = self.inspected().line_style;
        let picked = self.segments(
            ui,
            theme,
            "line-style",
            3,
            |k| styles[k] == current,
            i.tool.takes_line_style(),
            |p, r, k, c| dashed_line(p, pos2(r.center().x - 22.0, r.center().y), pos2(r.center().x + 22.0, r.center().y), Stroke::new(2.0, c), styles[k]),
            |k| text(names[k]),
        );
        if let Some(k) = picked {
            self.apply_appearance(Change { line_style: Some(styles[k]), ..Change::default() });
        }
    }

    fn font_size_popover(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let i = self.inspected();
        self.header(ui, theme, "Размер", Some(format!("{:.0} px", i.font_size)), false);
        let presets = shotfairy_render::text::marks::FONT_SIZE_PRESETS;
        let picked = self.segments(
            ui,
            theme,
            "font-size",
            6,
            |k| (presets[k] - i.font_size).abs() < 0.001,
            true,
            |p, r, k, c| {
                p.text(r.center(), Align2::CENTER_CENTER, format!("{:.0}", presets[k]), theme::font(12.0), c);
            },
            |k| format!("{:.0} px", presets[k]),
        );
        if let Some(k) = picked {
            self.apply_appearance(Change { font_size: Some(presets[k]), ..Change::default() });
        }
        ui.add_space(12.0);
        let mut value = shotfairy_render::text::marks::clamp(i.font_size);
        if ui.add(egui::Slider::new(&mut value, 8.0..=96.0).step_by(1.0).show_value(false).trailing_fill(true)).changed() {
            self.apply_appearance(Change { font_size: Some(value.round()), ..Change::default() });
        }
        ui.add_space(12.0);
        let (preview, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), egui::Sense::hover());
        ui.painter().rect_filled(preview, 7, theme::solid(&theme.palette.elevated));
        let i = self.inspected();
        let size = shotfairy_render::text::marks::clamp(i.font_size).min(44.0) as f32;
        ui.painter().text(preview.center(), Align2::CENTER_CENTER, "Ag", egui::FontId::proportional(size), theme::color32(i.color));
    }

    fn fill_popover(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let i = self.inspected();
        let view = inspector_view_of(i.tool);
        self.header(ui, theme, "Заливка", Some(text(appearance::fill_name(i.fill))), false);
        let fills = [AnnotationFill::None, AnnotationFill::Solid, AnnotationFill::Translucent, AnnotationFill::Blur];
        let picked = self.segments(
            ui,
            theme,
            "fill",
            4,
            |k| fills[k] == i.fill,
            view.fill_swatch,
            |p, r, k, c| {
                let shape = Rect::from_center_size(r.center(), vec2(20.0, 14.0));
                match fills[k] {
                    AnnotationFill::Solid => {
                        p.rect_filled(shape, 2, c);
                    }
                    AnnotationFill::Translucent => {
                        p.rect_filled(shape, 2, Color32::from_rgba_unmultiplied(0xD9, 0xDE, 0xE8, 0x40));
                    }
                    AnnotationFill::Blur => paint_blur_preview(p, shape),
                    AnnotationFill::None => {}
                }
                p.rect_stroke(shape, 2, Stroke::new(1.5, c), StrokeKind::Inside);
            },
            |k| text(appearance::fill_name(fills[k])),
        );
        if let Some(k) = picked {
            self.apply_appearance(Change { fill: Some(fills[k]), ..Change::default() });
        }
        ui.add_space(18.0);
        let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), egui::Sense::hover());
        ui.painter().text(title.left_center(), Align2::LEFT_CENTER, text("Цвет заливки"), theme::semibold(13.0), theme.text());
        ui.add_space(8.0);
        let i = self.inspected();
        let enabled = view.fill_swatch && matches!(i.fill, AnnotationFill::Solid | AnnotationFill::Translucent);
        if let Some(color) = self.swatches(ui, "fill", i.fill_color, enabled) {
            self.apply_appearance(Change { fill_color: Some(color), ..Change::default() });
        }
    }

    fn shortcut_sheet(&mut self, ui: &mut egui::Ui, theme: &mut Theme) {
        let (title, _) = ui.allocate_exact_size(vec2(10.0, 16.0), egui::Sense::hover());
        ui.painter().text(title.left_center(), Align2::LEFT_CENTER, text("Сочетания клавиш"), theme::semibold(13.0), theme.text());
        ui.add_space(13.0);
        let tools: Vec<(String, String)> = editor_shortcuts::TOOLS.iter().map(|t| (text(t.3), t.2.to_owned())).collect();
        let actions: Vec<(String, String)> = editor_shortcuts::ACTIONS.iter().map(|a| (text(a.1), a.0.to_owned())).collect();
        ui.horizontal_top(|ui| {
            sheet_column(ui, theme, &text("Инструменты"), &tools);
            ui.add_space(34.0);
            sheet_column(ui, theme, &text("Действия"), &actions);
        });
    }

    fn menu_ui(&mut self, ctx: &egui::Context, kind: MenuKind, anchor: Rect) {
        let i = self.inspected();
        let rows: Vec<(String, bool)> = match kind {
            MenuKind::Shape => vec![
                (text("Прямоугольник"), i.shape == AnnotationShape::Rectangle),
                (text("Скруглённый прямоугольник"), i.shape == AnnotationShape::Rounded),
                (text("Овал"), i.shape == AnnotationShape::Ellipse),
            ],
            MenuKind::Arrow => {
                let current = self.surface.as_ref().and_then(|s| s.selected_mark()).filter(|m| m.kind == EditorTool::Arrow).map_or(i.arrow_style.clone(), |m| m.arrow_style.clone());
                vec![
                    (text("Прямая стрелка"), current == "straight"),
                    (text("Изогнутая стрелка"), current == "curved"),
                    (text("Широкая стрелка"), current == "wide"),
                ]
            }
            MenuKind::Pencil => vec![
                (editor_shortcuts::caption(EditorTool::Pen), self.pencil == EditorTool::Pen),
                (editor_shortcuts::caption(EditorTool::Highlight), self.pencil == EditorTool::Highlight),
            ],
        };
        let mut chosen = None;
        let response = egui::Area::new(egui::Id::new(("editor-menu", kind as u8))).order(egui::Order::Foreground).fixed_pos(pos2(anchor.left(), anchor.bottom())).show(ctx, |ui| {
            egui::Frame::NONE.fill(MENU_BACKGROUND).stroke(Stroke::new(1.0, MENU_BORDER)).corner_radius(8).inner_margin(5).show(ui, |ui| {
                ui.style_mut().spacing.item_spacing = vec2(0.0, 0.0);
                for (index, (caption, checked)) in rows.iter().enumerate() {
                    let galley = ui.fonts(|f| f.layout_no_wrap(caption.clone(), theme::font(13.0), Color32::WHITE));
                    let icon_width = if kind == MenuKind::Arrow { 64.0 } else { 24.0 };
                    let size = vec2(26.0 + icon_width + 14.0 + galley.size().x + 20.0, 28.0f32.max(galley.size().y) + 14.0);
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                    let painter = ui.painter();
                    if response.hovered() {
                        painter.rect_filled(rect, 4, Color32::from_white_alpha(24));
                    }
                    if *checked {
                        painter.text(pos2(rect.left() + 13.0, rect.center().y), Align2::CENTER_CENTER, "\u{E73E}", theme::icon(12.0), Color32::WHITE);
                    }
                    let icon = Rect::from_min_size(pos2(rect.left() + 26.0, rect.center().y - 14.0), vec2(icon_width, 28.0));
                    menu_icon(painter, icon, kind, index);
                    painter.galley(pos2(icon.right() + 14.0, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
                    if response.clicked() {
                        chosen = Some(index);
                    }
                }
            });
        });
        self.appearance.menu_rect = Some(response.response.rect);
        if let Some(index) = chosen {
            match kind {
                MenuKind::Shape => {
                    if !self.surface.as_ref().and_then(|s| s.selected_mark()).is_some_and(|m| m.kind == EditorTool::Rectangle) {
                        self.select_tool(EditorTool::Rectangle);
                    }
                    let shape = [AnnotationShape::Rectangle, AnnotationShape::Rounded, AnnotationShape::Ellipse][index];
                    self.apply_appearance(Change { shape: Some(shape), ..Change::default() });
                }
                MenuKind::Arrow => {
                    if !self.surface.as_ref().and_then(|s| s.selected_mark()).is_some_and(|m| m.kind == EditorTool::Arrow) {
                        self.select_tool(EditorTool::Arrow);
                    }
                    let style = ["straight", "curved", "wide"][index];
                    self.apply_appearance(Change { arrow_style: Some(style.into()), ..Change::default() });
                }
                MenuKind::Pencil => self.select_tool([EditorTool::Pen, EditorTool::Highlight][index]),
            }
            self.close_popovers();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.close_popovers();
        }
    }

    // ---- eyedropper ----

    /// `PickColorFromScreen`: closes the popover, copies the screen and enters the pick mode.
    fn begin_pick(&mut self, ctx: &egui::Context) {
        self.close_popovers();
        let restore = PickRestore {
            marks: self.surface.as_ref().map(|s| s.marks.clone()).unwrap_or_default(),
            tools: self.appearance.tools.clone(),
            appearance_changed: self.appearance.changed,
            defaults_changed: self.appearance.defaults_changed,
        };
        match shotfairy_win::capture::capture_desktop_frame(false) {
            Ok(frame) => {
                let screen = Arc::new(RgbaImage::from_bgra(frame.width, frame.height, &frame.bgra));
                self.appearance.picking = Some(Picking { screen, restore, loupe: None, last: None });
                self.appearance.swallow_press = true;
                ctx.request_repaint();
            }
            Err(error) => crate::trace::write(&format!("Eyedropper screen copy failed: {error}")),
        }
    }

    /// The pick mode: live preview under the pointer, the loupe, click to keep, Esc to restore.
    /// Returns whether the mode is active (the rest of the editor then ignores the pointer).
    pub(super) fn picking_ui(&mut self, ctx: &egui::Context) -> bool {
        if self.appearance.picking.is_none() {
            return false;
        }
        let screen_rect = ctx.screen_rect();
        let work = self.work_area(screen_rect);
        let Some(picking) = self.appearance.picking.as_mut() else { return false };
        ctx.set_cursor_icon(CursorIcon::Crosshair);
        let k = picking.screen.width as f32 / screen_rect.width().max(1.0);
        let (pointer, released, down) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_released(), i.pointer.primary_down()));
        let escape = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let pixel = pointer.map(|p| (((p.x * k) as i64).clamp(0, picking.screen.width as i64 - 1) as u32, ((p.y * k) as i64).clamp(0, picking.screen.height as i64 - 1) as u32));
        let color = pixel.map(|(x, y)| {
            let o = ((y * picking.screen.width + x) * 4) as usize;
            Color::rgb(picking.screen.data[o], picking.screen.data[o + 1], picking.screen.data[o + 2])
        });
        if let (Some(p), Some((x, y)), Some(color)) = (pointer, pixel, color) {
            if picking.last != Some((x, y)) {
                picking.last = Some((x, y));
                let source = shotfairy_win::frame::loupe_source(picking.screen.width, picking.screen.height, x as f64, y as f64);
                let crop = crate::editor::crop_image(&picking.screen, source.x as u32, source.y as u32, source.width as u32, source.height as u32);
                let image = egui::ColorImage::from_rgba_unmultiplied([crop.width as usize, crop.height as usize], &crop.data);
                match picking.loupe.as_mut() {
                    Some(texture) => texture.set(image, TextureOptions::NEAREST),
                    None => picking.loupe = Some(ctx.load_texture("editor-loupe", image, TextureOptions::NEAREST)),
                }
            }
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("editor-loupe")));
            let size = vec2(128.0 + 12.0, 128.0 + 12.0 + 6.0 + 16.0);
            let (x, y) = shotfairy_win::frame::loupe_position((p.x, p.y), (size.x, size.y), (work.left(), work.top(), work.right(), work.bottom()));
            let capsule = Rect::from_min_size(pos2(x, y), size);
            painter.rect_filled(capsule, 8, Color32::from_rgba_unmultiplied(23, 26, 32, 230));
            let view = Rect::from_min_size(capsule.min + vec2(6.0, 6.0), vec2(128.0, 128.0));
            if let Some(texture) = &picking.loupe {
                painter.image(texture.id(), view, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            }
            for step in 1..16 {
                let d = step as f32 * 8.0;
                let grid = Stroke::new(1.0, Color32::from_white_alpha(51));
                painter.line_segment([pos2(view.left() + d, view.top()), pos2(view.left() + d, view.bottom())], grid);
                painter.line_segment([pos2(view.left(), view.top() + d), pos2(view.right(), view.top() + d)], grid);
            }
            let center = Rect::from_center_size(view.center(), vec2(8.0, 8.0));
            painter.rect_stroke(center, 0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Middle);
            painter.rect_stroke(center, 0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Middle);
            painter.text(pos2(capsule.center().x, view.bottom() + 6.0 + 8.0), Align2::CENTER_CENTER, appearance::hex(color), theme::font(12.0), Color32::from_rgb(220, 227, 237));
            if !self.appearance.swallow_press {
                self.apply_appearance(Change { color: Some(color), ..Change::default() });
            }
        }
        let swallowing = self.appearance.swallow_press;
        if !down {
            self.appearance.swallow_press = false;
        }
        if escape || (released && !swallowing) {
            let picking = self.appearance.picking.take().unwrap();
            if escape || color.is_none() {
                let restore = picking.restore;
                if let Some(surface) = self.surface.as_mut() {
                    surface.marks = restore.marks;
                }
                self.appearance.tools = restore.tools;
                self.appearance.changed = restore.appearance_changed;
                self.appearance.defaults_changed = restore.defaults_changed;
            } else {
                self.apply_appearance(Change { color, ..Change::default() });
            }
            self.dirty = true;
            self.appearance.swallow_press = true;
            self.open_popover(Popover::Appearance);
        }
        ctx.request_repaint();
        true
    }
}

fn sheet_column(ui: &mut egui::Ui, theme: &Theme, title: &str, rows: &[(String, String)]) {
    ui.vertical(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 14.0), egui::Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, title, theme::semibold(11.0), theme.muted());
        ui.add_space(7.0);
        let names: Vec<_> = rows.iter().map(|(n, _)| ui.fonts(|f| f.layout_no_wrap(n.clone(), theme::font(13.0), theme.text()))).collect();
        let keys: Vec<_> = rows.iter().map(|(_, k)| ui.fonts(|f| f.layout_no_wrap(k.clone(), theme::semibold(11.0), theme.muted()))).collect();
        let name_width = names.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let key_width = keys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 12.0;
        for (name, key) in names.into_iter().zip(keys) {
            let (row, _) = ui.allocate_exact_size(vec2(name_width + 18.0 + key_width, 20.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.galley(pos2(row.left(), row.center().y - name.size().y / 2.0), name, theme.text());
            let capsule = Rect::from_min_size(pos2(row.right() - key.size().x - 12.0, row.center().y - key.size().y / 2.0 - 1.0), key.size() + vec2(12.0, 2.0));
            painter.rect(capsule, 5, theme::solid(&theme.palette.elevated), Stroke::new(1.0, theme::solid(&theme.palette.elevated_line)), StrokeKind::Inside);
            painter.galley(capsule.min + vec2(6.0, 1.0), key, theme.muted());
            ui.add_space(6.0);
        }
    });
}

/// Four-corner gradient (top-left, top-right, bottom-right, bottom-left).
fn gradient(painter: &egui::Painter, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// `BlurFillPreview`
fn paint_blur_preview(painter: &egui::Painter, rect: Rect) {
    let a = Color32::from_rgba_unmultiplied(0xD9, 0xDE, 0xE8, 0x66);
    let b = Color32::from_rgba_unmultiplied(0xD9, 0xDE, 0xE8, 0x14);
    gradient(painter, rect, [a, b, a, b]);
}

pub(super) fn chevron(painter: &egui::Painter, center: Pos2, color: Color32) {
    let p = |x: f32, y: f32| center + vec2(x - 4.5, y - 2.5);
    painter.add(egui::Shape::line(vec![p(0.5, 1.0), p(4.5, 4.0), p(8.5, 1.0)], Stroke::new(1.4, color)));
}

/// A line in the WPF dash patterns (`DashesOf`: dashed {3,2}, dotted {0,2} with round caps), × thickness.
pub(super) fn dashed_line(painter: &egui::Painter, from: Pos2, to: Pos2, stroke: Stroke, style: AnnotationLineStyle) {
    let length = (to - from).length();
    let direction = (to - from) / length.max(0.001);
    match style {
        AnnotationLineStyle::Solid => {
            painter.line_segment([from, to], stroke);
            painter.circle_filled(from, stroke.width / 2.0, stroke.color);
            painter.circle_filled(to, stroke.width / 2.0, stroke.color);
        }
        AnnotationLineStyle::Dashed => {
            let (dash, gap) = (3.0 * stroke.width, 2.0 * stroke.width);
            let mut t = 0.0;
            while t < length {
                let end = (t + dash).min(length);
                painter.line_segment([from + direction * t, from + direction * end], stroke);
                t += dash + gap;
            }
        }
        AnnotationLineStyle::Dotted => {
            let mut t = 0.0;
            while t <= length {
                painter.circle_filled(from + direction * t, stroke.width / 2.0, stroke.color);
                t += 2.0 * stroke.width;
            }
        }
    }
}

fn dashed_circle(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let steps = 24;
    for k in (0..steps).step_by(2) {
        let a = k as f32 / steps as f32 * std::f32::consts::TAU;
        let b = (k + 1) as f32 / steps as f32 * std::f32::consts::TAU;
        painter.line_segment([center + radius * vec2(a.cos(), a.sin()), center + radius * vec2(b.cos(), b.sin())], Stroke::new(1.0, color));
    }
}

/// The menu row icons: shapes, arrow styles and the pencil glyphs.
fn menu_icon(painter: &egui::Painter, rect: Rect, kind: MenuKind, index: usize) {
    let white = Stroke::new(1.4, Color32::WHITE);
    match kind {
        MenuKind::Shape => {
            let shape = Rect::from_center_size(rect.center(), vec2(24.0, 16.0));
            match index {
                0 => painter.rect_stroke(shape, 0, white, StrokeKind::Inside),
                1 => painter.rect_stroke(shape, 5, white, StrokeKind::Inside),
                _ => painter.add(egui::Shape::ellipse_stroke(shape.center(), vec2(12.0, 8.0), white)),
            };
        }
        MenuKind::Arrow => {
            let style = ["straight", "curved", "wide"][index];
            let (start, end) = (shotfairy_render::geometry::Pt::new(4.0, 24.0), shotfairy_render::geometry::Pt::new(70.0, 8.0));
            let shaft = shotfairy_render::geometry::arrow_shaft(start, end, style);
            let scale = rect.width() / 74.0;
            let map = |p: shotfairy_render::geometry::Pt| pos2(rect.left() + p.x as f32 * scale, rect.top() + p.y as f32 * scale);
            let width = if style == "wide" { 5.0 } else { 2.0 };
            painter.add(egui::Shape::line(shaft.iter().map(|p| map(*p)).collect(), Stroke::new(width, Color32::WHITE)));
            let tip = map(end);
            let back = shaft.get(shaft.len().saturating_sub(2)).map_or(map(start), |p| map(*p));
            let direction = (tip - back).normalized();
            let normal = vec2(-direction.y, direction.x);
            let head = 8.0;
            painter.add(egui::Shape::convex_polygon(
                vec![tip, tip - direction * head + normal * head * 0.55, tip - direction * head - normal * head * 0.55],
                Color32::WHITE,
                Stroke::NONE,
            ));
        }
        MenuKind::Pencil => {
            let glyph = if index == 0 { "\u{ED63}" } else { "\u{ED64}" };
            painter.text(rect.center(), Align2::CENTER_CENTER, glyph, theme::icon(16.0), Color32::WHITE);
        }
    }
}
