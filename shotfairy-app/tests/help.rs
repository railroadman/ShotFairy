use shotfairy_app::editor_shortcuts::TOOLS;
use shotfairy_app::help::sections;
use shotfairy_app::theme::{is_light, toggled, DARK_THEME, LIGHT_THEME};
use shotfairy_infra::settings::HotkeySettings;

fn all_settings() -> HotkeySettings {
    let mut settings = HotkeySettings::default_settings();
    settings.capture_enabled = true;
    settings.fullscreen_save_enabled = true;
    settings.new_series_enabled = true;
    settings
}

fn keys(settings: &HotkeySettings) -> Vec<String> {
    sections(settings).into_iter().flat_map(|section| section.rows.into_iter().map(|row| row.0)).collect()
}

#[test]
fn help_lists_every_editor_tool_key() {
    let keys = keys(&HotkeySettings::default_settings());
    for (_, _, key, _) in TOOLS {
        assert!(keys.iter().any(|k| k == key), "tool key {key} missing from help");
    }
}

#[test]
fn help_follows_global_hotkey_settings() {
    let mut settings = all_settings();
    settings.capture_id = "ctrl-shift-s".into();
    let keys = keys(&settings);
    assert!(keys.contains(&"Ctrl + Shift + S".to_owned()));
    assert!(keys.contains(&"Ctrl + Alt + Shift + S".to_owned()));
    assert!(keys.contains(&"Ctrl + Shift + N".to_owned()));

    settings.capture_enabled = false;
    settings.fullscreen_save_enabled = false;
    settings.new_series_enabled = false;
    let keys = self::keys(&settings);
    assert!(!keys.contains(&"Ctrl + Shift + S".to_owned()));
    assert!(!keys.contains(&"Ctrl + Alt + Shift + S".to_owned()));
    assert!(!keys.contains(&"Ctrl + Shift + N".to_owned()));
}

#[test]
fn theme_toggles_between_light_and_dark() {
    assert!(is_light(LIGHT_THEME));
    assert!(!is_light(DARK_THEME));
    assert!(!is_light("unknown"));
    assert_eq!(toggled(DARK_THEME), LIGHT_THEME);
    assert_eq!(toggled(LIGHT_THEME), DARK_THEME);
    assert_eq!(toggled("night"), LIGHT_THEME);
}
