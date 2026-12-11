//! Settings file rules (defaults, migration, sanitising, atomic save) and application paths.

use std::fs;
use std::path::PathBuf;

use shotfairy_infra::paths::{self, LaunchOptions};
use shotfairy_core::hotkeys::{DEFAULT_CAPTURE_ID, DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_NEW_SERIES_ID, DEFAULT_PASTE_ID};
use shotfairy_infra::settings::{HotkeySettings, CURRENT_SETTINGS_VERSION, DEFAULT_SOUND_VOLUME, MAX_CUSTOM_PALETTE_COLORS};

fn temp_settings_path(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    (dir, path)
}

#[test]
fn defaults_use_current_version_and_default_gestures() {
    let settings = HotkeySettings::default_settings();
    assert_eq!(settings.settings_version, CURRENT_SETTINGS_VERSION);
    assert_eq!(settings.capture_gesture(), shotfairy_core::hotkeys::find(DEFAULT_CAPTURE_ID, DEFAULT_CAPTURE_ID).gesture);
    assert_eq!(settings.paste_gesture(), shotfairy_core::hotkeys::find(DEFAULT_PASTE_ID, DEFAULT_PASTE_ID).gesture);
    assert_eq!(settings.fullscreen_save_gesture(), shotfairy_core::hotkeys::find(DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_FULLSCREEN_SAVE_ID).gesture);
    assert_eq!(settings.new_series_gesture(), shotfairy_core::hotkeys::find(DEFAULT_NEW_SERIES_ID, DEFAULT_NEW_SERIES_ID).gesture);
}

#[test]
fn package_directory_falls_back_to_save_directory() {
    let mut settings = HotkeySettings::default_settings();
    settings.save_directory = "C:\\Saves".into();
    settings.package_save_directory = "   ".into();
    assert_eq!(settings.package_directory(), "C:\\Saves");
    settings.package_save_directory = "D:\\Packages".into();
    assert_eq!(settings.package_directory(), "D:\\Packages");
}

#[test]
fn migrate_rewrites_old_sound_volume_and_light_theme() {
    let mut old = HotkeySettings::default_settings();
    old.settings_version = 0;
    old.sound_volume = 60;
    old.theme = "Light".into();
    let migrated = HotkeySettings::migrate(old);
    assert_eq!(migrated.sound_volume, DEFAULT_SOUND_VOLUME);
    assert_eq!(migrated.theme, "dark");
    assert_eq!(migrated.settings_version, CURRENT_SETTINGS_VERSION);

    let mut custom = HotkeySettings::default_settings();
    custom.settings_version = 1;
    custom.sound_volume = 60;
    custom.theme = "dawn".into();
    let kept = HotkeySettings::migrate(custom);
    assert_eq!(kept.sound_volume, 60, "volume 60 is only reset from version 0");
    assert_eq!(kept.theme, "dawn");

    let current = HotkeySettings::default_settings();
    assert_eq!(HotkeySettings::migrate(current.clone()), current);
}

#[test]
fn missing_empty_and_broken_files_load_defaults() {
    let (_dir, path) = temp_settings_path("settings.json");
    assert_eq!(HotkeySettings::load(&path), HotkeySettings::default_settings());
    assert_eq!(HotkeySettings::try_read(&path), Some((HotkeySettings::default_settings(), false)));

    fs::write(&path, "   \n").unwrap();
    assert_eq!(HotkeySettings::load(&path), HotkeySettings::default_settings());

    fs::write(&path, "{ not json").unwrap();
    assert!(HotkeySettings::try_read(&path).is_none(), "an unreadable file is reported as unusable");
    assert_eq!(HotkeySettings::load(&path), HotkeySettings::default_settings());
    assert_eq!(HotkeySettings::load_and_migrate(&path), HotkeySettings::default_settings());
}

#[test]
fn file_without_hotkey_ids_is_unusable() {
    let (_dir, path) = temp_settings_path("settings.json");
    let mut settings = HotkeySettings::default_settings();
    settings.capture_id = String::new();
    fs::write(&path, serde_json::to_string(&settings).unwrap()).unwrap();
    assert!(HotkeySettings::try_read(&path).is_none());
}

#[test]
fn reading_strips_bom_and_sanitises_palette() {
    let (_dir, path) = temp_settings_path("settings.json");
    let mut settings = HotkeySettings::default_settings();
    let mut colours = vec!["#FF0000".to_owned(), "red".to_owned(), "#12345G".to_owned()];
    colours.extend((0..MAX_CUSTOM_PALETTE_COLORS + 3).map(|i| format!("#00000{}", i % 10)));
    settings.custom_palette_colors = colours;
    let text = format!("\u{feff}{}", serde_json::to_string(&settings).unwrap());
    fs::write(&path, text).unwrap();

    let (loaded, migrated) = HotkeySettings::try_read(&path).unwrap();
    assert!(migrated, "invalid palette entries make the file migrate");
    assert_eq!(loaded.custom_palette_colors.len(), MAX_CUSTOM_PALETTE_COLORS);
    assert!(loaded.custom_palette_colors.iter().all(|c| c.len() == 7 && c.starts_with('#')));
    assert_eq!(loaded.custom_palette_colors[0], "#FF0000");
}

#[test]
fn load_and_migrate_rewrites_a_migrated_file() {
    let (_dir, path) = temp_settings_path("settings.json");
    let mut old = HotkeySettings::default_settings();
    old.settings_version = 0;
    old.sound_volume = 60;
    fs::write(&path, serde_json::to_string(&old).unwrap()).unwrap();

    let loaded = HotkeySettings::load_and_migrate(&path);
    assert_eq!(loaded.settings_version, CURRENT_SETTINGS_VERSION);
    let on_disk = HotkeySettings::load(&path);
    assert_eq!(on_disk.settings_version, CURRENT_SETTINGS_VERSION, "the migrated values were written back");
}

#[test]
fn unknown_hotkey_ids_fall_back_to_defaults_on_read() {
    let (_dir, path) = temp_settings_path("settings.json");
    let mut settings = HotkeySettings::default_settings();
    settings.capture_id = "custom:not-a-real:gesture".into();
    fs::write(&path, serde_json::to_string(&settings).unwrap()).unwrap();
    let (loaded, _) = HotkeySettings::try_read(&path).unwrap();
    assert_eq!(loaded.capture_id, HotkeySettings::default_settings().capture_id);
}

#[test]
fn save_creates_folder_writes_file_and_leaves_no_temporaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("settings.json");
    let settings = HotkeySettings::default_settings();
    settings.save(&path).unwrap();
    assert_eq!(HotkeySettings::load(&path), settings);
    let names: Vec<String> = fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["settings.json".to_owned()]);
}

#[test]
fn save_removes_abandoned_temporary_files() {
    let (_dir, path) = temp_settings_path("settings.json");
    let stale_tmp = path.with_file_name("settings.json.tmp");
    let stale_pid = path.with_file_name("settings.json.99999999.tmp");
    let unrelated = path.with_file_name("other.json.tmp");
    fs::write(&stale_tmp, "x").unwrap();
    fs::write(&stale_pid, "x").unwrap();
    fs::write(&unrelated, "x").unwrap();
    HotkeySettings::default_settings().save(&path).unwrap();
    assert!(!stale_tmp.exists());
    assert!(!stale_pid.exists());
    assert!(unrelated.exists());
}

#[test]
fn launch_options_parse_flags_and_data_directory() {
    let args: Vec<String> = ["--DEMO", "--smoke-test", "--data-dir", "D:\\Data"].iter().map(|s| s.to_string()).collect();
    let options = LaunchOptions::parse(&args);
    assert!(options.demo && options.smoke_test);
    assert_eq!(options.data_directory, Some(PathBuf::from("D:\\Data")));
    assert_eq!(options.data_root(), PathBuf::from("D:\\Data"));

    let plain = LaunchOptions::parse(&[]);
    assert!(!plain.demo && !plain.smoke_test);
    assert!(plain.data_root().ends_with("ShotFairy"));
}

#[test]
fn data_directory_from_environment_is_used() {
    std::env::set_var("SHOTFAIRY_DATA_DIR", "E:\\FromEnv");
    let options = LaunchOptions::parse(&[]);
    std::env::remove_var("SHOTFAIRY_DATA_DIR");
    assert_eq!(options.data_directory, Some(PathBuf::from("E:\\FromEnv")));
}

#[test]
fn path_helpers_build_expected_locations() {
    let root = PathBuf::from("X:\\Root");
    assert_eq!(paths::sessions_root(&root), root.join("sessions"));
    assert_eq!(paths::settings_path(&root), root.join("settings.json"));
    assert!(paths::local_root().ends_with("ShotFairy"));
    assert!(paths::legacy_local_root().ends_with("SnapBrief"));
    assert!(paths::default_save_directory().ends_with("ShotFairy"));
}

#[test]
fn legacy_folder_moves_once_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("SnapBrief");
    let root = dir.path().join("ShotFairy");
    fs::create_dir_all(legacy.join("sessions")).unwrap();
    fs::write(legacy.join("settings.json"), "{}").unwrap();

    paths::carry_over_legacy_data_between(&legacy, &root);
    assert!(root.join("settings.json").exists());
    assert!(!legacy.exists(), "the legacy folder is moved away");

    fs::create_dir_all(dir.path().join("Legacy2").join("sessions")).unwrap();
    let second = dir.path().join("Legacy2");
    fs::write(second.join("settings.json"), "old").unwrap();
    paths::carry_over_legacy_data_between(&second, &root);
    assert_eq!(fs::read_to_string(root.join("settings.json")).unwrap(), "{}", "an existing root is never overwritten");
}

