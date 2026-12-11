//! Pure application helpers: i18n lookup, tool shortcuts, help sheet, theme and tool appearance rules.

use eframe::egui::{self, Key};
use shotfairy_app::appearance;
use shotfairy_app::editor_shortcuts::{self, ACTIONS, TOOLS};
use shotfairy_app::help;
use shotfairy_app::i18n;
use shotfairy_app::theme::{self, Theme, DARK_THEME, LIGHT_THEME, THEMES};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::color::Color;
use shotfairy_render::mark::{EditorTool, Mark};
use shotfairy_core::models::{AnnotationFill, AnnotationShape};

#[test]
fn i18n_normalises_codes_and_falls_back_to_russian() {
    assert_eq!(i18n::normalize(" pt "), "pt-BR");
    assert_eq!(i18n::normalize("EN"), "en");
    assert_eq!(i18n::normalize("xx"), "ru");
    assert!(i18n::locale("ru").is_none(), "Russian needs no table");
    assert!(i18n::locale("de").is_some());
    assert!(i18n::locale("unknown").is_none());
}

#[test]
fn i18n_translates_known_keys_and_passes_unknown_through() {
    assert_eq!(i18n::text_in("Настройки", "en"), "Settings");
    assert_eq!(i18n::text_in("Settings", "ru"), "Настройки");
    assert_eq!(i18n::text_in("Настройки", "ru"), "Настройки");
    assert_eq!(i18n::text_in("Unknown phrase", "de"), "Unknown phrase");
    assert_eq!(i18n::text_in("Настройки", "xx"), "Settings");
    assert_eq!(i18n::format("{0} of {1}", &["2", "5"]), "2 of 5");
    assert!(i18n::ENGLISH_PAIRS.len() > 100);
}

#[test]
fn tool_keys_map_to_tools_and_captions() {
    assert_eq!(editor_shortcuts::tool_for(Key::R), Some(EditorTool::Rectangle));
    assert_eq!(editor_shortcuts::tool_for(Key::N), Some(EditorTool::Comment));
    assert_eq!(editor_shortcuts::tool_for(Key::Z), None);
    assert!(editor_shortcuts::caption(EditorTool::Arrow).ends_with("(A)"));
    assert!(editor_shortcuts::caption(EditorTool::Crop).contains("(C)"));
    assert_eq!(TOOLS.len(), 11);
    assert_eq!(ACTIONS.len(), 8);
    assert_eq!(editor_shortcuts::caption(EditorTool::Highlight), format!("{} (H)", i18n::text("Маркер")));
}

#[test]
fn help_sheet_lists_global_and_editor_sections() {
    let mut settings = HotkeySettings::default_settings();
    settings.capture_enabled = true;
    settings.fullscreen_save_enabled = true;
    settings.new_series_enabled = true;
    let sections = help::sections(&settings);
    assert_eq!(sections.len(), 3);
    assert!(sections[0].rows.len() >= 4, "global shortcuts include capture, fullscreen, new series and paste");
    assert_eq!(sections[1].rows.len(), TOOLS.len());
    assert_eq!(sections[2].rows.len(), help::EDITOR_ACTIONS.len());

    settings.capture_enabled = false;
    settings.fullscreen_save_enabled = false;
    settings.new_series_enabled = false;
    let minimal = help::sections(&settings);
    assert_eq!(minimal[0].rows.len(), 1, "only the paste row stays when the global keys are off");
}

#[test]
fn theme_names_toggle_between_light_and_dark() {
    assert!(THEMES.contains(&"dark"));
    assert!(is_light_theme(LIGHT_THEME));
    assert!(!theme::is_light(DARK_THEME));
    assert_eq!(theme::toggled(DARK_THEME), LIGHT_THEME);
    assert_eq!(theme::toggled(LIGHT_THEME), DARK_THEME);
    assert_eq!(theme::normalize_theme("DAWN").id, "dawn");
    assert_eq!(theme::normalize_theme("no-such").id, theme::normalize_theme("dark").id);
    assert_eq!(theme::normalize_accent("nope").id, theme::normalize_accent("blue").id);
}

fn is_light_theme(id: &str) -> bool {
    theme::is_light(id)
}

#[test]
fn colours_and_accents_render_for_the_editor() {
    let accent = theme::render_accent("blue");
    assert_eq!(accent, theme::render_accent("BLUE"));
    assert_eq!(theme::color32(Color::rgb(1, 2, 3)), egui::Color32::from_rgb(1, 2, 3));
    let solid = theme::solid(&shotfairy_app::theme_data::Brush::Solid(Color::rgb(9, 8, 7)));
    assert_eq!(solid, egui::Color32::from_rgb(9, 8, 7));
}

#[test]
fn theme_applies_visuals_and_text_colours() {
    let dark = Theme::new(DARK_THEME, "blue");
    let light = Theme::new(LIGHT_THEME, "blue");
    assert_ne!(dark.text(), light.text());
    let _ = (dark.muted(), dark.faint(), dark.accent_color(), dark.accent_text());
    let visuals = light.visuals();
    assert!(!visuals.dark_mode, "the dawn palette is light");
    assert!(dark.visuals().dark_mode);
    let mut changing = Theme::new(DARK_THEME, "blue");
    changing.apply(LIGHT_THEME, "blue");
    assert_eq!(changing.text(), light.text());
}

#[test]
fn fonts_install_and_sizes_resolve() {
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    assert_eq!(theme::font(12.0).size, 12.0);
    assert_eq!(theme::semibold(14.0).size, 14.0);
    assert_eq!(theme::bold(16.0).size, 16.0);
    assert_eq!(theme::icon(10.0).size, 10.0);
    assert!(!theme::glyph::DELETE.is_empty() && !theme::glyph::NEW_FOLDER.is_empty());
}

#[test]
fn tool_appearance_presets_and_names() {
    assert_eq!(appearance::THICKNESS_PRESETS.len(), 4);
    assert_eq!(appearance::thickness_presets_for(EditorTool::Highlight), appearance::HIGHLIGHT_THICKNESS_PRESETS);
    assert_eq!(appearance::thickness_presets_for(EditorTool::Arrow), appearance::THICKNESS_PRESETS);
    assert_eq!(appearance::hex(Color::rgb(255, 59, 48)), "#FF3B30");
    assert!(!appearance::shape_name(AnnotationShape::Rounded).is_empty());
    assert!(!appearance::fill_name(AnnotationFill::None).is_empty());
    assert_eq!(appearance::inspected_tool(None, EditorTool::Arrow), EditorTool::Arrow);
    let mut selected = Mark::new(EditorTool::Pen);
    selected.color = Color::rgb(1, 2, 3);
    assert_eq!(appearance::inspected_tool(Some(&selected), EditorTool::Arrow), EditorTool::Pen);
    let _ = appearance::inspector_view_of(EditorTool::Blur);
}

#[test]
fn palettes_come_from_settings_and_remember_custom_colours() {
    assert_eq!(appearance::palettes().len(), 4);
    let standard = appearance::parse_palette("standard");
    let _ = standard;
    let custom = appearance::custom_palette(&["#112233".to_owned()]);
    let _ = custom;
    let settings = HotkeySettings::default_settings();
    let _ = appearance::palette_for(&settings);

    let mut colours = vec!["#000000".to_owned()];
    appearance::remember_custom_color(&mut colours, Color::rgb(255, 0, 0));
    assert_eq!(colours.first().map(String::as_str), Some("#FF0000"), "the newest colour comes first");
    for n in 0..appearance::CUSTOM_PALETTE_SIZE + 2 {
        appearance::remember_custom_color(&mut colours, Color::rgb(n as u8, 0, 0));
    }
    assert_eq!(colours.len(), appearance::CUSTOM_PALETTE_SIZE, "the custom palette keeps a fixed size");
}

#[test]
fn tool_settings_round_trip_through_hotkey_settings() {
    let mut settings = HotkeySettings::default_settings();
    let tools = appearance::read(&settings);
    appearance::write(&mut settings, &tools);
    assert_eq!(appearance::read(&settings), tools);
}
