//! `ClipboardEchoDetector`: did the receiver copy our prompt back to the clipboard?

use std::sync::OnceLock;

use regex::Regex;

use crate::types::ClipboardSnapshot;

const FILE_FORMATS: [&str; 1] = ["FileDrop"];
const IMAGE_FORMATS: [&str; 3] = ["Bitmap", "DeviceIndependentBitmap", "PNG"];
const TEXT_FORMATS: [&str; 2] = ["UnicodeText", "Text"];

fn image_placeholder() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\[Image #\d+\]").unwrap())
}

fn whitespace() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\s+").unwrap())
}

fn normalize(text: &str) -> String {
    let without_images = image_placeholder().replace_all(text, "");
    whitespace().replace_all(&without_images, " ").trim().to_owned()
}

pub fn is_receiver_echo(snapshot: &ClipboardSnapshot, prompt_text: &str) -> bool {
    if prompt_text.is_empty() || !snapshot.is_complete {
        return false;
    }
    if FILE_FORMATS.iter().chain(IMAGE_FORMATS.iter()).any(|format| snapshot.contains(format)) {
        return false;
    }
    let Some(text) = TEXT_FORMATS.iter().find_map(|format| snapshot.text(format)) else { return false };
    let clipboard = normalize(&text);
    let prompt = normalize(prompt_text);
    if clipboard.is_empty() || prompt.is_empty() {
        return false;
    }
    clipboard == prompt || clipboard.contains(&prompt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ClipboardEntry;

    fn text_snapshot(text: &str) -> ClipboardSnapshot {
        let data = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        ClipboardSnapshot {
            sequence_number: 1,
            entries: vec![ClipboardEntry { format: 13, name: "UnicodeText".into(), data }],
            is_complete: true,
        }
    }

    #[test]
    fn echo_ignores_image_placeholders_and_spacing() {
        assert!(is_receiver_echo(&text_snapshot("[Image #1] [Image #2]\n Capture B.\n\nB1:  fewfew "), "Capture B.\nB1: fewfew"));
        assert!(!is_receiver_echo(&text_snapshot("something else"), "Capture B."));
        let mut with_image = text_snapshot("Capture B.");
        with_image.entries.push(ClipboardEntry { format: 8, name: "DeviceIndependentBitmap".into(), data: vec![] });
        assert!(!is_receiver_echo(&with_image, "Capture B."));
    }
}
