//! `FormattedText` stand-in: Segoe UI / Segoe UI Variable Text loaded from the Windows font folder,
//! measured and rasterised with ab_glyph onto a premultiplied pixmap.

use std::path::PathBuf;
use std::sync::OnceLock;

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont, VariableFont};
use tiny_skia::Pixmap;

use crate::color::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// "Segoe UI Variable Text", normal weight (text marks).
    VariableText,
    /// "Segoe UI Variable Text", SemiBold (editor badge labels).
    VariableTextSemiBold,
    /// "Segoe UI" Bold (export badge labels).
    SegoeBold,
    /// "Segoe UI" normal.
    Segoe,
}

struct Fonts {
    variable_text: Option<FontVec>,
    variable_semibold: Option<FontVec>,
    segoe_bold: Option<FontVec>,
    segoe: Option<FontVec>,
}

fn font_dir() -> PathBuf {
    let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    windows.join("Fonts")
}

fn load(name: &str) -> Option<FontVec> {
    let bytes = std::fs::read(font_dir().join(name)).ok()?;
    FontVec::try_from_vec(bytes).ok()
}

fn load_variable(weight: f32) -> Option<FontVec> {
    let mut font = load("SegUIVar.ttf")?;
    font.set_variation(b"wght", weight);
    font.set_variation(b"opsz", 10.5);
    Some(font)
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| Fonts {
        variable_text: load_variable(400.0).or_else(|| load("segoeui.ttf")),
        variable_semibold: load_variable(600.0).or_else(|| load("seguisb.ttf")),
        segoe_bold: load("segoeuib.ttf"),
        segoe: load("segoeui.ttf"),
    })
}

fn font(face: Face) -> Option<&'static FontVec> {
    let fonts = fonts();
    match face {
        Face::VariableText => fonts.variable_text.as_ref(),
        Face::VariableTextSemiBold => fonts.variable_semibold.as_ref(),
        Face::SegoeBold => fonts.segoe_bold.as_ref(),
        Face::Segoe => fonts.segoe.as_ref(),
    }
    .or(fonts.segoe.as_ref())
}

/// `FormattedText` metrics.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextSize {
    /// `Width` (trailing whitespace excluded).
    pub width: f64,
    /// `WidthIncludingTrailingWhitespace`
    pub width_with_trailing: f64,
    /// `Height`: lines × line spacing.
    pub height: f64,
    pub line_height: f64,
    pub ascent: f64,
}

fn scale_for(font: &FontVec, em_size: f64) -> PxScale {
    let units = font.units_per_em().unwrap_or(2048.0);
    PxScale::from((em_size as f32) * font.height_unscaled() / units)
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line))
}

fn line_width(font: &FontVec, scale: PxScale, line: &str) -> f64 {
    let scaled = font.as_scaled(scale);
    let mut width = 0f32;
    let mut previous: Option<GlyphId> = None;
    for c in line.chars() {
        let id = scaled.glyph_id(c);
        if let Some(prev) = previous {
            width += scaled.kern(prev, id);
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width as f64
}

pub fn measure(text: &str, em_size: f64, face: Face) -> TextSize {
    let Some(font) = font(face) else {
        let line_height = em_size * 1.33;
        let count = lines(text).count().max(1) as f64;
        return TextSize { width: 0.0, width_with_trailing: 0.0, height: line_height * count, line_height, ascent: em_size };
    };
    let scale = scale_for(font, em_size);
    let scaled = font.as_scaled(scale);
    let line_height = (scaled.ascent() - scaled.descent() + scaled.line_gap()) as f64;
    let (mut width, mut width_with_trailing, mut count) = (0f64, 0f64, 0usize);
    for line in lines(text) {
        count += 1;
        width = width.max(line_width(font, scale, line.trim_end()));
        width_with_trailing = width_with_trailing.max(line_width(font, scale, line));
    }
    TextSize { width, width_with_trailing, height: line_height * count.max(1) as f64, line_height, ascent: scaled.ascent() as f64 }
}

/// Draws `text` with its line box's top-left at (`x`, `y`) like `DrawingContext.DrawText`.
pub fn draw(pixmap: &mut Pixmap, text: &str, em_size: f64, face: Face, color: Color, x: f64, y: f64) {
    let Some(font) = font(face) else { return };
    let device = crate::paint::device_scale() as f64;
    let (em_size, x, y) = (em_size * device, x * device, y * device);
    let scale = scale_for(font, em_size);
    let scaled = font.as_scaled(scale);
    let line_height = scaled.ascent() - scaled.descent() + scaled.line_gap();
    let [pr, pg, pb, pa] = color.premultiplied();
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let data = pixmap.data_mut();
    for (index, line) in lines(text).enumerate() {
        let baseline = y as f32 + scaled.ascent() + line_height * index as f32;
        let mut pen = x as f32;
        let mut previous: Option<GlyphId> = None;
        for c in line.chars() {
            let id = scaled.glyph_id(c);
            if let Some(prev) = previous {
                pen += scaled.kern(prev, id);
            }
            let glyph = id.with_scale_and_position(scale, ab_glyph::point(pen, baseline));
            pen += scaled.h_advance(id);
            previous = Some(id);
            let Some(outlined) = font.outline_glyph(glyph) else { continue };
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, coverage| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= width || py >= height || coverage <= 0.0 {
                    return;
                }
                let c = coverage.min(1.0);
                let offset = (py as usize * width as usize + px as usize) * 4;
                let src = [pr * c, pg * c, pb * c, pa * c];
                let inv = 1.0 - src[3];
                for k in 0..4 {
                    let dst = data[offset + k] as f32 / 255.0;
                    data[offset + k] = ((src[k] + dst * inv) * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            });
        }
    }
}

/// `TextMarkMetrics`
pub mod marks {
    use super::*;

    pub const DEFAULT_FONT_SIZE: f64 = 20.0;
    pub const MINIMUM_FONT_SIZE: f64 = 8.0;
    pub const MAXIMUM_FONT_SIZE: f64 = 96.0;
    pub const FONT_SIZE_PRESETS: [f64; 6] = [12.0, 16.0, 20.0, 24.0, 32.0, 48.0];

    pub fn clamp(font_size: f64) -> f64 {
        if font_size.is_finite() {
            font_size.clamp(MINIMUM_FONT_SIZE, MAXIMUM_FONT_SIZE)
        } else {
            DEFAULT_FONT_SIZE
        }
    }

    /// `TextMarkMetrics.Measure`
    pub fn measure_mark(text: &str, font_size: f64) -> (f64, f64) {
        let size = clamp(font_size);
        let metrics = measure(if text.is_empty() { " " } else { text }, size, Face::VariableText);
        ((size / 2.0).max(metrics.width_with_trailing), size.max(metrics.height))
    }
}
