use shotfairy_app::help::sections;
use shotfairy_app::i18n;
use shotfairy_infra::settings::HotkeySettings;

fn all_settings() -> HotkeySettings {
    let mut settings = HotkeySettings::default_settings();
    settings.capture_enabled = true;
    settings.fullscreen_save_enabled = true;
    settings.new_series_enabled = true;
    settings
}

/// The root README is English and must list every hotkey row the help sheet shows.
/// Own test binary: the UI language is process-wide state, so it is set here and nowhere else.
#[test]
fn readme_documents_every_hotkey() {
    i18n::set_current("en");
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../README.md")).expect("README.md");
    for section in sections(&all_settings()) {
        assert!(readme.contains(&section.title), "section {} missing from README", section.title);
        for (keys, action) in section.rows {
            let row = format!("| {keys} | {action}");
            assert!(readme.contains(&row), "README has no row {row}");
        }
    }
}
