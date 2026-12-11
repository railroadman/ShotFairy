//! `ThemeService` for egui: the current palette and accent, brushes as egui fills (linear
//! gradients become small textures) and the fonts (Segoe UI and Segoe Fluent Icons).

use std::collections::HashMap;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Painter, Rect, TextureHandle};
use shotfairy_render::{Accent, Color};

use crate::theme_data::{AccentTheme, Brush, Palette, ACCENTS, PALETTES};

pub const THEMES: [&str; 6] = ["dark", "glass", "night", "sunset", "sea", "dawn"];
pub const ICON_FAMILY: &str = "icons";
pub const SEMIBOLD_FAMILY: &str = "semibold";
pub const BOLD_FAMILY: &str = "bold";

/// Statics, so brushes have stable addresses (the gradient cache is keyed by them).
static PALETTE_TABLE: [Palette; 6] = PALETTES;
static ACCENT_TABLE: [AccentTheme; 12] = ACCENTS;

/// `ThemeService.NormalizeTheme`
pub fn normalize_theme(id: &str) -> &'static Palette {
    PALETTE_TABLE.iter().find(|p| p.id.eq_ignore_ascii_case(id)).unwrap_or(&PALETTE_TABLE[0])
}

/// The light palette offered by the "Светлая тема" toggle; every other palette is dark.
pub const LIGHT_THEME: &str = "dawn";
pub const DARK_THEME: &str = "dark";

pub fn is_light(theme_id: &str) -> bool {
    normalize_theme(theme_id).id == LIGHT_THEME
}

/// The theme id after toggling between light and dark.
pub fn toggled(theme_id: &str) -> &'static str {
    if is_light(theme_id) {
        DARK_THEME
    } else {
        LIGHT_THEME
    }
}

/// `ThemeService.Normalize`
pub fn normalize_accent(id: &str) -> &'static AccentTheme {
    ACCENT_TABLE.iter().find(|a| a.id.eq_ignore_ascii_case(id)).unwrap_or(&ACCENT_TABLE[0])
}

pub fn color32(color: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a)
}

/// A representative solid colour of a brush (gradients: their middle).
pub fn solid(brush: &Brush) -> Color32 {
    match brush {
        Brush::Solid(color) => color32(*color),
        Brush::Linear { stops, .. } => {
            let first = stops.first().map_or(Color::TRANSPARENT, |s| s.1);
            let last = stops.last().map_or(first, |s| s.1);
            let mix = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
            Color32::from_rgba_unmultiplied(mix(first.r, last.r), mix(first.g, last.g), mix(first.b, last.b), mix(first.a, last.a))
        }
    }
}

/// `AccentPalette.Brush` as the renderer's accent (badges and comment marks).
pub fn render_accent(accent_id: &str) -> Accent {
    match normalize_accent(accent_id).accent {
        Brush::Solid(color) => Accent::solid(color),
        Brush::Linear { stops, .. } => Accent {
            start: stops.first().map_or(Accent::FALLBACK.start, |s| s.1),
            end: stops.last().map(|s| s.1),
        },
    }
}

pub struct Theme {
    pub palette: &'static Palette,
    pub accent: &'static AccentTheme,
    gradients: HashMap<usize, TextureHandle>,
}

impl Theme {
    pub fn new(theme_id: &str, accent_id: &str) -> Self {
        Self { palette: normalize_theme(theme_id), accent: normalize_accent(accent_id), gradients: HashMap::new() }
    }

    pub fn apply(&mut self, theme_id: &str, accent_id: &str) {
        *self = Self::new(theme_id, accent_id);
    }

    pub fn text(&self) -> Color32 {
        solid(&self.palette.text)
    }

    pub fn muted(&self) -> Color32 {
        solid(&self.palette.text_muted)
    }

    pub fn faint(&self) -> Color32 {
        solid(&self.palette.text_faint)
    }

    pub fn accent_color(&self) -> Color32 {
        color32(self.accent.flat_color)
    }

    pub fn accent_text(&self) -> Color32 {
        solid(&self.accent.accent_text)
    }

    /// Fills `rect` with `brush`; linear gradients are drawn through a cached texture.
    pub fn fill(&mut self, ctx: &egui::Context, painter: &Painter, rect: Rect, radius: impl Into<CornerRadius>, brush: &Brush, opacity: f32) {
        let radius = radius.into();
        match brush {
            Brush::Solid(color) => {
                painter.rect_filled(rect, radius, color32(*color).gamma_multiply(opacity));
            }
            Brush::Linear { start, end, stops } => {
                let key = brush as *const Brush as usize;
                let texture = self
                    .gradients
                    .entry(key)
                    .or_insert_with(|| ctx.load_texture(format!("gradient-{key}"), gradient_image(*start, *end, stops), egui::TextureOptions::LINEAR));
                let shape = egui::epaint::RectShape::filled(rect, radius, Color32::WHITE.gamma_multiply(opacity))
                    .with_texture(texture.id(), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
                painter.add(shape);
            }
        }
    }

    /// egui's own widgets (text edits, scroll bars) in the palette's colours.
    pub fn visuals(&self) -> egui::Visuals {
        let mut visuals = if self.palette.id == LIGHT_THEME { egui::Visuals::light() } else { egui::Visuals::dark() };
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = solid(&self.palette.surface);
        visuals.window_stroke = egui::Stroke::new(1.0, solid(&self.palette.surface_line));
        visuals.override_text_color = Some(self.text());
        visuals.selection.bg_fill = solid(&self.accent.accent_soft);
        visuals.selection.stroke = egui::Stroke::new(1.0, self.accent_text());
        visuals.widgets.noninteractive.bg_fill = solid(&self.palette.elevated);
        visuals.widgets.inactive.bg_fill = solid(&self.palette.elevated);
        visuals.widgets.inactive.weak_bg_fill = solid(&self.palette.elevated);
        visuals.widgets.hovered.bg_fill = solid(&self.palette.hover);
        visuals.widgets.hovered.weak_bg_fill = solid(&self.palette.hover);
        visuals.widgets.active.bg_fill = solid(&self.palette.pressed);
        visuals.widgets.active.weak_bg_fill = solid(&self.palette.pressed);
        visuals.extreme_bg_color = solid(&self.palette.elevated);
        visuals
    }
}

/// A 64×64 rendering of a WPF `LinearGradientBrush` in bounding-box coordinates.
fn gradient_image(start: (f32, f32), end: (f32, f32), stops: &[(f32, Color)]) -> egui::ColorImage {
    const SIDE: usize = 64;
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length = dx * dx + dy * dy;
    let mut pixels = Vec::with_capacity(SIDE * SIDE);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (u, v) = ((x as f32 + 0.5) / SIDE as f32, (y as f32 + 0.5) / SIDE as f32);
            let t = if length > 0.0 { ((u - start.0) * dx + (v - start.1) * dy) / length } else { 0.0 };
            pixels.push(color32(sample(stops, t.clamp(0.0, 1.0))));
        }
    }
    egui::ColorImage { size: [SIDE, SIDE], pixels }
}

fn sample(stops: &[(f32, Color)], t: f32) -> Color {
    let Some(first) = stops.first() else { return Color::TRANSPARENT };
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if t <= b {
            let f = if b > a { (t - a) / (b - a) } else { 1.0 };
            let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
            return Color::argb(lerp(ca.a, cb.a), lerp(ca.r, cb.r), lerp(ca.g, cb.g), lerp(ca.b, cb.b));
        }
    }
    stops.last().map_or(first.1, |s| s.1)
}

/// Segoe UI (regular, semibold, bold) and Segoe Fluent Icons (`IconFont`) from `%WINDIR%\Fonts`.
pub fn install_fonts(ctx: &egui::Context) {
    let windows = std::env::var_os("WINDIR").map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from);
    let fonts_dir = windows.join("Fonts");
    let load = |names: &[&str]| names.iter().find_map(|name| std::fs::read(fonts_dir.join(name)).ok());
    let mut fonts = FontDefinitions::default();
    let mut add = |key: &str, data: Option<Vec<u8>>, family: FontFamily, front: bool| {
        let Some(data) = data else { return };
        fonts.font_data.insert(key.to_owned(), std::sync::Arc::new(FontData::from_owned(data)));
        let list = fonts.families.entry(family).or_default();
        if front {
            list.insert(0, key.to_owned());
        } else {
            list.push(key.to_owned());
        }
    };
    let regular = load(&["segoeui.ttf"]);
    let icons = load(&["SegoeIcons.ttf", "segmdl2.ttf"]);
    add("segoe-ui", regular.clone(), FontFamily::Proportional, true);
    add("segoe-ui-semibold", load(&["seguisb.ttf"]), FontFamily::Name(SEMIBOLD_FAMILY.into()), true);
    add("segoe-ui-bold", load(&["segoeuib.ttf"]), FontFamily::Name(BOLD_FAMILY.into()), true);
    add("segoe-icons", icons.clone(), FontFamily::Name(ICON_FAMILY.into()), true);
    add("segoe-icons-fallback", icons, FontFamily::Proportional, false);
    add("segoe-symbol", load(&["seguisym.ttf"]), FontFamily::Proportional, false);
    for family in [SEMIBOLD_FAMILY, BOLD_FAMILY, ICON_FAMILY] {
        let list = fonts.families.entry(FontFamily::Name(family.into())).or_default();
        if regular.is_some() && family != ICON_FAMILY {
            list.push("segoe-ui".into());
        }
        list.push("Ubuntu-Light".into());
    }
    ctx.set_fonts(fonts);
}

pub fn font(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Proportional)
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

pub fn icon(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(ICON_FAMILY.into()))
}

/// Segoe Fluent Icons code points used by the strip.
pub mod glyph {
    pub const DELETE: &str = "\u{E74D}";
    pub const MORE: &str = "\u{E712}";
    pub const CHROME_MINIMIZE: &str = "\u{E921}";
    pub const CHROME_CLOSE: &str = "\u{E8BB}";
    pub const COMMENT: &str = "\u{E90A}";
    pub const MONITOR: &str = "\u{E7F4}";
    pub const PAGE: &str = "\u{E7C3}";
    pub const CAMERA: &str = "\u{E722}";
    pub const NEW_FOLDER: &str = "\u{E8F4}";
}
