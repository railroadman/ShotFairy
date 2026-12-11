//! Tool appearance of the editor: `ToolAppearance`, `ToolAppearanceStore` (settings.json),
//! the colour palettes, thickness presets and `EditorInspector`.

use std::collections::HashMap;

use shotfairy_core::models::{AnnotationFill, AnnotationLineStyle, AnnotationShape};
use shotfairy_infra::settings::{HotkeySettings, ToolAppearanceEntry};
use shotfairy_render::mark::{EditorTool, Mark};
use shotfairy_render::Color;

/// `ToolAppearance.DefaultColor`
pub const DEFAULT_COLOR: Color = Color::rgb(255, 59, 48);
pub const THICKNESS_PRESETS: [f64; 4] = [2.0, 4.0, 6.0, 8.0];
pub const HIGHLIGHT_THICKNESS_PRESETS: [f64; 4] = [8.0, 12.0, 16.0, 24.0];
pub const CUSTOM_PALETTE_SIZE: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolAppearance {
    pub color: Color,
    pub thickness: f64,
    pub line_style: AnnotationLineStyle,
    pub fill: AnnotationFill,
    pub fill_color: Option<Color>,
    pub font_size: f64,
    pub arrow_style: String,
    pub shape: AnnotationShape,
}

impl Default for ToolAppearance {
    fn default() -> Self {
        Self {
            color: DEFAULT_COLOR,
            thickness: 4.0,
            line_style: AnnotationLineStyle::Solid,
            fill: AnnotationFill::None,
            fill_color: None,
            font_size: 20.0,
            arrow_style: "straight".into(),
            shape: AnnotationShape::Rectangle,
        }
    }
}

pub type ToolSet = HashMap<EditorTool, ToolAppearance>;

/// `ToolAppearanceStore.Tools`
pub const TOOLS: [EditorTool; 7] =
    [EditorTool::Rectangle, EditorTool::Arrow, EditorTool::Line, EditorTool::Pen, EditorTool::Highlight, EditorTool::Text, EditorTool::Blur];

fn tool_name(tool: EditorTool) -> &'static str {
    match tool {
        EditorTool::Rectangle => "rectangle",
        EditorTool::Arrow => "arrow",
        EditorTool::Line => "line",
        EditorTool::Pen => "pen",
        EditorTool::Highlight => "highlight",
        EditorTool::Text => "text",
        EditorTool::Blur => "blur",
        _ => "",
    }
}

fn parse_tool(name: &str) -> Option<EditorTool> {
    TOOLS.iter().copied().find(|tool| tool_name(*tool).eq_ignore_ascii_case(name.trim()))
}

/// `ParseEnum`: names only (digits are refused), any case.
fn parse_name<T: Copy>(value: Option<&str>, names: &[(&str, T)], fallback: T) -> T {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty() && !v.starts_with(|c: char| c.is_ascii_digit())) else {
        return fallback;
    };
    names.iter().find(|(name, _)| name.eq_ignore_ascii_case(value)).map_or(fallback, |(_, v)| *v)
}

const LINE_STYLES: [(&str, AnnotationLineStyle); 3] =
    [("solid", AnnotationLineStyle::Solid), ("dashed", AnnotationLineStyle::Dashed), ("dotted", AnnotationLineStyle::Dotted)];
const FILLS: [(&str, AnnotationFill); 4] =
    [("none", AnnotationFill::None), ("solid", AnnotationFill::Solid), ("translucent", AnnotationFill::Translucent), ("blur", AnnotationFill::Blur)];
const SHAPES: [(&str, AnnotationShape); 3] =
    [("rectangle", AnnotationShape::Rectangle), ("rounded", AnnotationShape::Rounded), ("ellipse", AnnotationShape::Ellipse)];

fn name_of<T: PartialEq + Copy>(names: &[(&'static str, T)], value: T) -> String {
    names.iter().find(|(_, v)| *v == value).map_or(String::new(), |(name, _)| (*name).to_owned())
}

fn parse_color(value: Option<&str>, fallback: Color) -> Color {
    value.filter(|v| !v.trim().is_empty()).and_then(Color::parse).unwrap_or(fallback)
}

/// `ToolAppearanceStore.Read`
pub fn read(settings: &HotkeySettings) -> ToolSet {
    let color = parse_color(Some(&settings.annotation_color), DEFAULT_COLOR);
    let mut tools: ToolSet = TOOLS
        .iter()
        .map(|&tool| {
            let thickness = if tool == EditorTool::Highlight { settings.annotation_highlight_thickness } else { settings.annotation_thickness };
            (tool, ToolAppearance { color, thickness, font_size: settings.annotation_font_size, ..ToolAppearance::default() })
        })
        .collect();
    for (name, entry) in &settings.tool_appearance {
        if let Some(tool) = parse_tool(name) {
            let applied = apply(entry, &tools[&tool]);
            tools.insert(tool, applied);
        }
    }
    tools
}

fn apply(entry: &ToolAppearanceEntry, fallback: &ToolAppearance) -> ToolAppearance {
    ToolAppearance {
        color: parse_color(entry.color.as_deref(), fallback.color),
        thickness: entry.thickness.filter(|t| t.is_finite()).unwrap_or(fallback.thickness),
        line_style: parse_name(entry.line_style.as_deref(), &LINE_STYLES, fallback.line_style),
        fill: parse_name(entry.fill.as_deref(), &FILLS, fallback.fill),
        fill_color: entry.fill_color.as_deref().filter(|v| !v.trim().is_empty()).map(|v| parse_color(Some(v), fallback.color)),
        font_size: entry.font_size.filter(|t| t.is_finite()).unwrap_or(fallback.font_size),
        arrow_style: entry.arrow_style.clone().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| fallback.arrow_style.clone()),
        shape: parse_name(entry.shape.as_deref(), &SHAPES, fallback.shape),
    }
}

/// `ToolAppearanceStore.Hex`
pub fn hex(color: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
}

fn entry_of(kept: &ToolAppearance) -> ToolAppearanceEntry {
    ToolAppearanceEntry {
        color: Some(hex(kept.color)),
        thickness: Some(kept.thickness),
        line_style: Some(name_of(&LINE_STYLES, kept.line_style)),
        fill: Some(name_of(&FILLS, kept.fill)),
        fill_color: kept.fill_color.map(hex),
        font_size: Some(kept.font_size),
        arrow_style: Some(kept.arrow_style.clone()),
        shape: Some(name_of(&SHAPES, kept.shape)),
    }
}

/// `ToolAppearanceStore.Write`
pub fn write(settings: &mut HotkeySettings, tools: &ToolSet) {
    settings.tool_appearance = TOOLS.iter().filter_map(|tool| tools.get(tool).map(|kept| (tool_name(*tool).to_owned(), entry_of(kept)))).collect();
    if let Some(rectangle) = tools.get(&EditorTool::Rectangle) {
        settings.annotation_color = hex(rectangle.color);
        settings.annotation_thickness = rectangle.thickness;
    }
    if let Some(highlight) = tools.get(&EditorTool::Highlight) {
        settings.annotation_highlight_thickness = highlight.thickness;
    }
    if let Some(text) = tools.get(&EditorTool::Text) {
        settings.annotation_font_size = text.font_size;
    }
}

// ---- palettes ----

#[derive(Debug, Clone, PartialEq)]
pub struct PaletteSet {
    pub id: &'static str,
    pub name_key: &'static str,
    pub colors: Vec<String>,
}

const STANDARD: [&str; 12] = ["#FF3B30", "#FF9500", "#FFCC00", "#34C759", "#32ADE6", "#007AFF", "#AF52DE", "#FF2D55", "#FFFFFF", "#000000", "#8E8E93", "#A2845E"];
const PASTEL: [&str; 12] = ["#2F8CFF", "#FF4D4F", "#FFBE2E", "#28BE80", "#AF81FF", "#FF79B7", "#FFFFFF", "#000000", "#00C8DC", "#FF8C42", "#9BA7B8", "#7754D9"];
const NEON: [&str; 12] = ["#FF1744", "#FF6D00", "#FFEA00", "#C6FF00", "#00E676", "#1DE9B6", "#00E5FF", "#2979FF", "#651FFF", "#D500F9", "#FF4081", "#FFFFFF"];

/// `OverlayEditorWindow.Palettes` (the last one is the empty custom palette).
pub fn palettes() -> [PaletteSet; 4] {
    let set = |id, name_key, colors: &[&str]| PaletteSet { id, name_key, colors: colors.iter().map(|c| (*c).to_owned()).collect() };
    [set("standard", "Стандартная", &STANDARD), set("pastel", "Пастель", &PASTEL), set("neon", "Неон", &NEON), set("custom", "Своя", &[])]
}

/// `ParseAnnotationPalette`
pub fn parse_palette(value: &str) -> PaletteSet {
    let all = palettes();
    all.iter().find(|p| p.id.eq_ignore_ascii_case(value)).cloned().unwrap_or_else(|| all[0].clone())
}

/// `CustomPalette`
pub fn custom_palette(colors: &[String]) -> PaletteSet {
    PaletteSet { id: "custom", name_key: "Своя", colors: colors.iter().take(CUSTOM_PALETTE_SIZE).cloned().collect() }
}

/// `PaletteFor`
pub fn palette_for(settings: &HotkeySettings) -> PaletteSet {
    let palette = parse_palette(&settings.annotation_palette);
    if palette.id == "custom" {
        custom_palette(&settings.custom_palette_colors)
    } else {
        palette
    }
}

/// `RememberCustomColor`: the colour moves to the front, twelve at most.
pub fn remember_custom_color(colors: &mut Vec<String>, color: Color) {
    let item = hex(color);
    colors.retain(|c| *c != item);
    colors.insert(0, item);
    colors.truncate(CUSTOM_PALETTE_SIZE);
}

/// `ThicknessPresetsFor`
pub fn thickness_presets_for(tool: EditorTool) -> [f64; 4] {
    if tool == EditorTool::Highlight {
        HIGHLIGHT_THICKNESS_PRESETS
    } else {
        THICKNESS_PRESETS
    }
}

// ---- inspector ----

/// `SecondCapsule`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondCapsule {
    None,
    Line,
    FontSize,
    Shape,
}

/// `InspectorView`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectorView {
    pub stroke: bool,
    pub fill_swatch: bool,
    pub second: SecondCapsule,
    pub enabled: bool,
}

/// `EditorInspector.InspectorViewOf`
pub fn inspector_view_of(tool: EditorTool) -> InspectorView {
    let view = |stroke, fill_swatch, second, enabled| InspectorView { stroke, fill_swatch, second, enabled };
    match tool {
        EditorTool::Rectangle | EditorTool::Conceal => view(true, true, SecondCapsule::Line, true),
        EditorTool::Arrow | EditorTool::Line | EditorTool::Pen | EditorTool::Highlight => view(true, false, SecondCapsule::Line, true),
        EditorTool::Text => view(true, false, SecondCapsule::FontSize, true),
        EditorTool::Blur => view(false, false, SecondCapsule::None, true),
        _ => view(true, true, SecondCapsule::Line, false),
    }
}

/// `EditorInspector.InspectedTool`
pub fn inspected_tool(selected: Option<&Mark>, armed: EditorTool) -> EditorTool {
    selected.map_or(armed, |m| m.kind)
}

pub fn shape_name(shape: AnnotationShape) -> &'static str {
    match shape {
        AnnotationShape::Rounded => "Скруглённый",
        AnnotationShape::Ellipse => "Овал",
        AnnotationShape::Rectangle => "Прямоугольник",
    }
}

pub fn fill_name(fill: AnnotationFill) -> &'static str {
    match fill {
        AnnotationFill::Solid => "Сплошная заливка",
        AnnotationFill::Translucent => "Полупрозрачная заливка",
        AnnotationFill::Blur => "Заливка размытием",
        AnnotationFill::None => "Контур",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_round_trip() {
        let mut settings = HotkeySettings::default_settings();
        let mut tools = read(&settings);
        assert_eq!(tools[&EditorTool::Highlight].thickness, settings.annotation_highlight_thickness);
        tools.get_mut(&EditorTool::Rectangle).unwrap().color = Color::rgb(18, 52, 86);
        tools.get_mut(&EditorTool::Rectangle).unwrap().fill = AnnotationFill::Translucent;
        tools.get_mut(&EditorTool::Arrow).unwrap().arrow_style = "curved".into();
        tools.get_mut(&EditorTool::Text).unwrap().font_size = 32.0;
        write(&mut settings, &tools);
        assert_eq!(settings.annotation_color, "#123456");
        assert_eq!(settings.annotation_font_size, 32.0);
        assert_eq!(settings.tool_appearance.keys().next().map(String::as_str), Some("rectangle"));
        assert_eq!(settings.tool_appearance["rectangle"].fill.as_deref(), Some("translucent"));
        assert_eq!(read(&settings), tools);
    }

    #[test]
    fn bad_entries_fall_back() {
        let mut settings = HotkeySettings::default_settings();
        settings.tool_appearance.insert(
            "Pen".into(),
            ToolAppearanceEntry { color: Some("nonsense".into()), line_style: Some("1".into()), shape: Some("ELLIPSE".into()), ..Default::default() },
        );
        settings.tool_appearance.insert("eraser".into(), ToolAppearanceEntry::default());
        let tools = read(&settings);
        let pen = &tools[&EditorTool::Pen];
        assert_eq!(pen.color, DEFAULT_COLOR);
        assert_eq!(pen.line_style, AnnotationLineStyle::Solid);
        assert_eq!(pen.shape, AnnotationShape::Ellipse);
        assert!(!tools.contains_key(&EditorTool::Eraser));
    }

    /// The custom part of `RunCustomPaletteProbe`.
    #[test]
    fn custom_palette_rules() {
        let mut colors = Vec::new();
        remember_custom_color(&mut colors, Color::rgb(47, 140, 255));
        remember_custom_color(&mut colors, Color::rgb(255, 77, 79));
        remember_custom_color(&mut colors, Color::rgb(47, 140, 255));
        assert_eq!(colors, ["#2F8CFF", "#FF4D4F"]);
        for j in 0..14u8 {
            remember_custom_color(&mut colors, Color::rgb(10 + j, 32, 48));
        }
        assert_eq!(colors.len(), 12);
        assert_eq!(parse_palette("NEON").id, "neon");
        assert_eq!(parse_palette("?").id, "standard");
    }
}
