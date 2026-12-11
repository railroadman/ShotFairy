//! Pure helpers of the Windows layer: clipboard snapshot decoding, desktop frames and PNG codec,
//! loupe geometry, language mapping and target profiles.

use shotfairy_win::frame::{self, DesktopFrame, PixelRect};
use shotfairy_win::language::language_code;
use shotfairy_win::types::{profiles, ClipboardEntry, ClipboardSnapshot};

fn entry(name: &str, data: &[u8]) -> ClipboardEntry {
    ClipboardEntry { format: 0, name: name.to_owned(), data: data.to_vec() }
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(|unit| unit.to_le_bytes()).collect()
}

#[test]
fn clipboard_snapshot_reads_text_formats_up_to_nul() {
    let snapshot = ClipboardSnapshot {
        sequence_number: 7,
        entries: vec![
            entry("UnicodeText", &utf16_bytes("Привет, мир")),
            entry("Text", b"plain\0ignored"),
            entry("PNG", &[1, 2, 3]),
        ],
        is_complete: true,
    };
    assert!(snapshot.contains("PNG") && !snapshot.contains("HDROP"));
    assert_eq!(snapshot.text("UnicodeText").as_deref(), Some("Привет, мир"));
    assert_eq!(snapshot.text("Text").as_deref(), Some("plain"));
    assert_eq!(snapshot.get("PNG").map(|e| e.data.len()), Some(3));
    assert_eq!(snapshot.text("Missing"), None);
}

#[test]
fn clipboard_snapshot_default_is_incomplete_and_empty() {
    let empty = ClipboardSnapshot::default();
    assert!(!empty.is_complete);
    assert!(empty.entries.is_empty());
    assert_eq!(empty.text("UnicodeText"), None);
}

#[test]
fn desktop_frame_pixels_crop_and_colour_conversion() {
    let width = 4u32;
    let height = 3u32;
    let bgra: Vec<u8> = (0..width * height).flat_map(|i| [i as u8, 10, 20, 255]).collect();
    let mut frame = DesktopFrame::new(width, height, bgra.clone());
    frame.left = 100;
    frame.top = 50;
    assert_eq!(frame.pixel(0, 0), Some([0, 10, 20, 255]));
    assert_eq!(frame.pixel(3, 2), Some([11, 10, 20, 255]));
    assert_eq!(frame.pixel(4, 0), None);

    let cropped = frame.crop(PixelRect::new(1, 1, 2, 1));
    assert_eq!((cropped.width, cropped.height), (2, 1));
    assert_eq!((cropped.left, cropped.top), (101, 51));
    assert_eq!(cropped.pixel(0, 0), Some([5, 10, 20, 255]));

    let clamped = frame.crop(PixelRect::new(-10, -10, 100, 100));
    assert_eq!((clamped.width, clamped.height), (4, 3));
    let empty = frame.crop(PixelRect::new(50, 50, 5, 5));
    assert_eq!((empty.width, empty.height), (0, 0));

    let rgba = frame.to_rgba();
    assert_eq!(&rgba[..4], &[20, 10, 0, 255]);
    let back = DesktopFrame::from_rgba(width, height, &rgba);
    assert_eq!(back.bgra, bgra);
}

#[test]
fn desktop_frame_png_round_trip_and_rejects_garbage() {
    let frame = DesktopFrame::new(2, 2, vec![0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255]);
    let png = frame.encode_png().unwrap();
    let decoded = DesktopFrame::decode_png(&png).unwrap();
    assert_eq!((decoded.width, decoded.height), (2, 2));
    assert_eq!(decoded.bgra, frame.bgra);
    assert!(DesktopFrame::decode_png(b"nope").is_err());
}

#[test]
fn pixel_rect_edges_and_containment() {
    let rect = PixelRect::new(10, 20, 30, 40);
    assert_eq!((rect.right(), rect.bottom()), (40, 60));
    assert!(rect.contains(10, 20) && rect.contains(39, 59));
    assert!(!rect.contains(40, 20) && !rect.contains(9, 20));
}

#[test]
fn loupe_stays_inside_the_frame() {
    let centre = frame::loupe_source(100, 100, 50.0, 50.0);
    assert_eq!((centre.x, centre.y, centre.width, centre.height), (42, 42, 16, 16));
    let corner = frame::loupe_source(100, 100, 0.0, 0.0);
    assert_eq!((corner.x, corner.y), (0, 0));
    let far = frame::loupe_source(100, 100, 999.0, 999.0);
    assert_eq!((far.x, far.y), (84, 84));
    let tiny = frame::loupe_source(8, 8, 4.0, 4.0);
    assert_eq!((tiny.width, tiny.height), (8, 8));
}

#[test]
fn loupe_flips_near_the_work_area_edges() {
    let work = (0.0, 0.0, 1000.0, 800.0);
    let (x, y) = frame::loupe_position((400.0, 300.0), (128.0, 128.0), work);
    assert!(x >= 0.0 && y >= 0.0);
    let (flipped_x, _) = frame::loupe_position((990.0, 300.0), (128.0, 128.0), work);
    assert!(flipped_x + 128.0 <= 1000.0);
    let (_, flipped_y) = frame::loupe_position((400.0, 790.0), (128.0, 128.0), work);
    assert!(flipped_y + 128.0 <= 800.0);
}

#[test]
fn hex_colour_formatting() {
    assert_eq!(frame::hex_color(255, 59, 48), "#FF3B30");
    assert_eq!(frame::hex_color(0, 0, 0), "#000000");
}

#[test]
fn language_codes_follow_primary_language_ids() {
    assert_eq!(language_code(0x0419), Some("ru"));
    assert_eq!(language_code(0x0409), Some("en"));
    assert_eq!(language_code(0x0407), Some("de"));
    assert_eq!(language_code(0x040A), Some("es"));
    assert_eq!(language_code(0x040C), Some("fr"));
    assert_eq!(language_code(0x0410), Some("it"));
    assert_eq!(language_code(0x0415), Some("pl"));
    assert_eq!(language_code(0x0416), Some("pt-BR"));
    assert_eq!(language_code(0x041F), Some("tr"));
    assert_eq!(language_code(0x0411), None, "Japanese is not shipped");
}

#[test]
fn target_profiles_are_listed_and_found_by_id() {
    let all = profiles::all();
    assert_eq!(all.len(), 6);
    for profile in all {
        assert_eq!(profiles::find(profile.id).map(|p| p.id), Some(profile.id));
        assert!(profile.validate().is_ok(), "profile {} is valid", profile.id);
    }
    assert!(profiles::find("no-such-profile").is_none());
}
