//! Hotkey presets and custom gestures, path rules, session validation errors and timestamp JSON.

use shotfairy_core::hotkeys::{self, HotkeyGesture, HotkeyModifiers, DEFAULT_CAPTURE_ID, DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_NEW_SERIES_ID, VK_ENTER};
use shotfairy_core::json;
use shotfairy_core::models::ShotFairySession;
use shotfairy_core::validation::{self, validate};

fn fixture_session() -> ShotFairySession {
    serde_json::from_str(include_str!("fixtures/session.json").trim_start_matches('\u{feff}')).expect("fixture session")
}

#[test]
fn modifiers_combine_and_test() {
    let ctrl_shift = HotkeyModifiers::CONTROL.union(HotkeyModifiers::SHIFT);
    assert!(ctrl_shift.contains(HotkeyModifiers::CONTROL));
    assert!(ctrl_shift.contains(HotkeyModifiers::SHIFT));
    assert!(!ctrl_shift.contains(HotkeyModifiers::ALT));
    assert_eq!(HotkeyModifiers::NONE.0, 0);
    assert_eq!(HotkeyGesture::CTRL_V.modifiers, HotkeyModifiers::CONTROL);
    assert_eq!(HotkeyGesture::CTRL_SHIFT_V.modifiers.0, 6);
    assert_eq!(HotkeyGesture::ALT_V.virtual_key, hotkeys::VK_V);
    assert!(HotkeyGesture::new(HotkeyModifiers::NONE, VK_ENTER).contains_enter());
    assert!(!HotkeyGesture::CTRL_V.contains_enter());
}

#[test]
fn presets_cover_every_default_and_paste_excludes_print_screen() {
    let all = hotkeys::choices();
    assert!(all.iter().any(|c| c.id == DEFAULT_CAPTURE_ID));
    let print_screen = all.iter().filter(|c| c.id == "print-screen").count();
    let paste = hotkeys::paste_choices();
    assert_eq!(paste.len(), all.len() - print_screen);
    assert!(paste.iter().all(|c| c.id != "print-screen"));
}

#[test]
fn find_resolves_presets_custom_ids_and_falls_back() {
    let preset = hotkeys::find(DEFAULT_CAPTURE_ID, DEFAULT_FULLSCREEN_SAVE_ID);
    assert_eq!(preset.id, DEFAULT_CAPTURE_ID);

    let custom = hotkeys::find("custom:6:83", DEFAULT_CAPTURE_ID);
    assert_eq!(custom.id, "custom:6:83");
    assert_eq!(custom.label, "Ctrl + Shift + S");
    assert!(custom.gesture.modifiers.contains(HotkeyModifiers::NO_REPEAT));

    let alt_print = hotkeys::find("custom:1:44", DEFAULT_CAPTURE_ID);
    assert_eq!(alt_print.label, "Alt + Print Screen");
    let pause = hotkeys::find("custom:0:19", DEFAULT_CAPTURE_ID);
    assert_eq!(pause.label, "Pause / Break");
    let win = hotkeys::find("custom:8:65", DEFAULT_CAPTURE_ID);
    assert_eq!(win.label, "Win + A");

    let unknown = hotkeys::find("garbage", DEFAULT_NEW_SERIES_ID);
    assert_eq!(unknown.id, DEFAULT_NEW_SERIES_ID);
    let first = hotkeys::find("garbage", "also-garbage");
    assert_eq!(first.id, hotkeys::choices()[0].id);
}

#[test]
fn custom_ids_round_trip_and_reject_invalid_input() {
    assert_eq!(hotkeys::custom_id(6, 83), "custom:6:83");
    assert_eq!(hotkeys::try_parse_custom("custom:6:83"), Some((6, 83)));
    assert_eq!(hotkeys::try_parse_custom("custom:0:19"), Some((0, 19)), "Pause works without modifiers");
    assert_eq!(hotkeys::try_parse_custom("custom:0:83"), None, "a plain letter needs a modifier");
    assert_eq!(hotkeys::try_parse_custom("custom:2:16"), None, "modifier keys cannot be bound");
    assert_eq!(hotkeys::try_parse_custom("custom:2:0"), None);
    assert_eq!(hotkeys::try_parse_custom("custom:2:300"), None);
    assert_eq!(hotkeys::try_parse_custom("custom:99999:83"), None);
    assert_eq!(hotkeys::try_parse_custom("custom:2"), None);
    assert_eq!(hotkeys::try_parse_custom("other:2:83"), None);
    assert_eq!(hotkeys::try_parse_custom("custom:x:83"), None);
    assert!(hotkeys::is_shortcut_on_its_own(44) && !hotkeys::is_shortcut_on_its_own(65));
    assert!(hotkeys::is_modifier_key(17) && hotkeys::is_modifier_key(164) && !hotkeys::is_modifier_key(65));
}

#[test]
fn system_reserved_combinations_are_detected() {
    assert!(hotkeys::is_system_reserved(HotkeyModifiers::WINDOWS.0, 83));
    assert!(hotkeys::is_system_reserved(HotkeyModifiers::CONTROL.union(HotkeyModifiers::ALT).0, 46));
    assert!(hotkeys::is_system_reserved(HotkeyModifiers::ALT.0, 9));
    assert!(hotkeys::is_system_reserved(HotkeyModifiers::ALT.0, 115));
    assert!(hotkeys::is_system_reserved(HotkeyModifiers::CONTROL.0, 27));
    assert!(!hotkeys::is_system_reserved(HotkeyModifiers::CONTROL.0, 83));
}

#[test]
fn same_gesture_and_suggestions() {
    assert!(hotkeys::same_gesture(Some("ctrl-alt-s"), Some("custom:3:83")));
    assert!(!hotkeys::same_gesture(Some("ctrl-alt-s"), Some("custom:6:83")));
    assert!(!hotkeys::same_gesture(None, Some("ctrl-alt-s")));
    assert!(!hotkeys::same_gesture(Some("bogus"), Some("bogus")));

    assert_eq!(hotkeys::suggest_free(&[]), Some("print-screen"));
    assert_eq!(hotkeys::suggest_free(&["print-screen"]), Some("custom:7:83"));
    assert_eq!(hotkeys::suggest_free(&["print-screen", "custom:7:83", "ctrl-shift-s"]), Some("alt-s"));
    assert_eq!(hotkeys::suggest_free(&["print-screen", "custom:7:83", "ctrl-shift-s", "alt-s"]), None);
}

#[test]
fn key_names_follow_wpf_spelling() {
    assert_eq!(hotkeys::key_name(65), "A");
    assert_eq!(hotkeys::key_name(VK_ENTER), "Return");
    assert!(!hotkeys::key_name(0x70).is_empty());
}

#[test]
fn path_rules_reject_absolute_and_parent_paths() {
    assert!(validation::is_path_rooted("\\\\server\\share"));
    assert!(validation::is_path_rooted("/etc/passwd"));
    assert!(validation::is_path_rooted("C:\\x"));
    assert!(!validation::is_path_rooted("images\\one.png"));
    assert!(!validation::is_path_rooted("x"));
    assert!(validation::is_safe_relative_path("captures/one.png"));
    assert!(!validation::is_safe_relative_path("../secret.png"));
    assert!(!validation::is_safe_relative_path("a\\..\\b.png"));
    assert!(!validation::is_safe_relative_path("C:\\abs.png"));
}

#[test]
fn validate_accepts_fixture_and_rejects_broken_sessions() {
    let good = fixture_session();
    assert!(validate(&good).is_ok());

    let mut nil_id = good.clone();
    nil_id.id = uuid::Uuid::nil();
    assert!(validate(&nil_id).is_err());

    let mut schema = good.clone();
    schema.schema_version += 1;
    assert!(validate(&schema).unwrap_err().to_string().contains("schema version"));

    let mut revision = good.clone();
    revision.revision = -1;
    assert!(validate(&revision).is_err());

    let mut escaping = good.clone();
    escaping.captures[0].source_image_path = "../outside.png".into();
    assert!(validate(&escaping).is_err());

    let mut zero_size = good.clone();
    zero_size.captures[0].pixel_width = 0;
    assert!(validate(&zero_size).is_err());

    let mut zero_dpi = good.clone();
    zero_dpi.captures[0].dpi_x = 0.0;
    assert!(validate(&zero_dpi).is_err());

    let mut duplicate = good.clone();
    let capture = duplicate.captures[0].clone();
    duplicate.captures.push(capture);
    assert!(validate(&duplicate).is_err());
}

#[test]
fn timestamp_json_round_trips() {
    let now = json::utc_now();
    let text = json::format_timestamp(&now);
    let parsed = json::parse_timestamp(&text).unwrap();
    assert_eq!(parsed, now);
    assert!(json::parse_timestamp("not a date").is_err());
}
