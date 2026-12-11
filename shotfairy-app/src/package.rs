//! Package and saving helpers: `PublishedPackage`, `PreparedPackage`, `RemovedCaptures`,
//! `SaveNaming`, `LocalImageSave`, `SavePackageChoice`, `SoundThrottle`, `SoundVolumeCurve`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use shotfairy_core::hotkeys::HotkeyGesture;
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_render::RgbaImage;
use uuid::Uuid;

use crate::capture::Capture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedPackage {
    pub export_id: Uuid,
    pub image_paths: Vec<PathBuf>,
    pub prompt_text: String,
    pub directory_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedPackage {
    pub paths: Vec<PathBuf>,
    pub prompt: String,
    pub capture_ids: Vec<Uuid>,
    pub export_directory: PathBuf,
    pub note_count: i32,
    pub is_single_capture: bool,
}

impl PublishedPackage {
    pub fn is_own_paste(published: Option<&PublishedPackage>, owned_sequence: Option<u32>, intent_sequence: u32) -> bool {
        published.is_some_and(|p| !p.paths.is_empty()) && owned_sequence == Some(intent_sequence)
    }

    pub fn intercepts_paste_into(&self, target_is_codex_desktop: bool, gesture: HotkeyGesture) -> bool {
        if target_is_codex_desktop {
            !self.prompt.is_empty() && gesture == HotkeyGesture::CTRL_V
        } else {
            true
        }
    }

    pub fn clears_the_strip(&self, clear_stack_after_paste: bool) -> bool {
        clear_stack_after_paste && !self.is_single_capture
    }
}

/// `RemovedCaptures`: undo stack of deleted captures; pictures are reloaded from disk on undo.
#[derive(Default)]
pub struct RemovedCaptures {
    entries: Vec<(Capture, usize)>,
}

impl RemovedCaptures {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, capture: &Capture, index: usize) {
        let blank = Arc::new(RgbaImage::new(1, 1, vec![0; 4]));
        self.entries.push((capture.deep_clone_with(blank), index));
    }

    pub fn pop(&mut self, load_picture: impl FnOnce(&str) -> Option<Arc<RgbaImage>>) -> Option<(Capture, usize)> {
        let (capture, index) = self.entries.pop()?;
        let image = load_picture(&capture.source_path)?;
        Some((capture.deep_clone_with(image), index))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// `SaveNaming.FreeName`
pub fn free_name(base_name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    if !taken(base_name) {
        return Some(base_name.to_owned());
    }
    (2..=100).map(|i| format!("{base_name}-{i}")).find(|name| !taken(name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePackageChoice {
    pub directory: PathBuf,
    pub create_subfolder: bool,
    pub folder_name: String,
}

impl SavePackageChoice {
    /// `SavePackageWindow.OnSave`: the dialog's fields checked; the error is shown in the dialog.
    pub fn from_fields(directory: &str, create_subfolder: bool, folder_name: &str) -> Result<Self, String> {
        let directory = directory.trim();
        if directory.is_empty() {
            return Err(crate::i18n::text("Укажите папку сохранения."));
        }
        if !Path::new(directory).is_absolute() {
            return Err(crate::i18n::text("Укажите полный путь к папке, например C:\\Users\\Public\\Pictures."));
        }
        let folder_name = folder_name.trim();
        if create_subfolder && folder_name.is_empty() {
            return Err(crate::i18n::text("Укажите имя папки."));
        }
        if create_subfolder && folder_name.chars().any(|c| c < ' ' || "\"<>|:*?\\/".contains(c)) {
            return Err(crate::i18n::text("В имени папки есть недопустимые символы."));
        }
        let directory = std::path::absolute(directory).map_err(|_| crate::i18n::text("Этот путь не подходит. Выберите папку кнопкой обзора."))?;
        Ok(Self { directory, create_subfolder, folder_name: folder_name.to_owned() })
    }
}

/// `LocalImageSave.WriteAsync`: PNG or JPEG via a temporary file.
pub fn write_image(image: &RgbaImage, path: &Path, format: &str, quality: i32, overwrite: bool) -> std::io::Result<()> {
    let bytes = encode_image(image, format, quality)?;
    let full = std::path::absolute(path)?;
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if !overwrite && full.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", full.display())));
    }
    let temporary = PathBuf::from(format!("{}.{}.tmp", full.display(), Uuid::new_v4().simple()));
    let result = std::fs::write(&temporary, &bytes).and_then(|_| std::fs::rename(&temporary, &full));
    let _ = std::fs::remove_file(&temporary);
    result
}

pub fn encode_image(image: &RgbaImage, format: &str, quality: i32) -> std::io::Result<Vec<u8>> {
    let to_io = |error: image::ImageError| std::io::Error::other(error.to_string());
    if format == "jpeg" {
        let rgb: Vec<u8> = image.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality.clamp(1, 100) as u8);
        encoder.encode(&rgb, image.width, image.height, image::ExtendedColorType::Rgb8).map_err(to_io)?;
        Ok(bytes)
    } else {
        image.encode_png().map_err(|error| std::io::Error::other(error.to_string()))
    }
}

/// `LocalImageSave.NewPath`
pub fn new_image_path(settings: &HotkeySettings) -> PathBuf {
    let now = chrono::Local::now();
    let extension = if settings.save_format == "jpeg" { "jpg" } else { "png" };
    let short = &Uuid::new_v4().simple().to_string()[..4];
    PathBuf::from(&settings.save_directory).join(format!("ShotFairy-{}-{short}.{extension}", now.format("%Y-%m-%d-%H%M%S-%3f")))
}

/// `SoundThrottle`
#[derive(Default)]
pub struct SoundThrottle {
    last_capture: Option<Instant>,
    last_tick: Option<Instant>,
}

impl SoundThrottle {
    pub const TICK: Duration = Duration::from_millis(170);
    pub const CAPTURE_SUPPRESSION: Duration = Duration::from_millis(400);

    pub fn capture(&mut self, at: Instant) {
        self.last_capture = Some(at);
    }

    pub fn allow_tick(&mut self, at: Instant) -> bool {
        if self.last_capture.is_some_and(|t| at.saturating_duration_since(t) < Self::CAPTURE_SUPPRESSION) {
            return false;
        }
        if self.last_tick.is_some_and(|t| at.saturating_duration_since(t) < Self::TICK) {
            return false;
        }
        self.last_tick = Some(at);
        true
    }
}

/// `SoundVolumeCurve.Amplitude`
pub fn amplitude(volume: i32, gain: f64) -> f64 {
    let v = volume.clamp(0, 100) as f64 / 100.0;
    v * v * gain.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(free_name("a", |n| n == "a" || n == "a-2").as_deref(), Some("a-3"));
        assert_eq!(free_name("b", |_| true), None);
        let mut throttle = SoundThrottle::default();
        let t0 = Instant::now();
        assert!(throttle.allow_tick(t0));
        assert!(!throttle.allow_tick(t0 + Duration::from_millis(100)));
        throttle.capture(t0 + Duration::from_millis(200));
        assert!(!throttle.allow_tick(t0 + Duration::from_millis(500)));
        assert!(throttle.allow_tick(t0 + Duration::from_millis(700)));
        assert_eq!(amplitude(40, 1.0), 0.16000000000000003);
        let published = PublishedPackage {
            paths: vec!["a.png".into()],
            prompt: String::new(),
            capture_ids: vec![],
            export_directory: PathBuf::new(),
            note_count: 0,
            is_single_capture: false,
        };
        assert!(PublishedPackage::is_own_paste(Some(&published), Some(5), 5));
        assert!(!published.intercepts_paste_into(true, HotkeyGesture::CTRL_V));
        assert!(published.intercepts_paste_into(false, HotkeyGesture::ALT_V));
    }

    #[test]
    fn save_package_fields() {
        let choice = SavePackageChoice::from_fields(" C:\\Shots ", true, " ShotFairy-1 ").expect("valid");
        assert_eq!(choice, SavePackageChoice { directory: PathBuf::from("C:\\Shots"), create_subfolder: true, folder_name: "ShotFairy-1".into() });
        assert!(SavePackageChoice::from_fields("", true, "a").is_err());
        assert!(SavePackageChoice::from_fields("Shots", true, "a").is_err());
        assert!(SavePackageChoice::from_fields("C:\\Shots", true, " ").is_err());
        assert!(SavePackageChoice::from_fields("C:\\Shots", true, "a:b").is_err());
        assert!(SavePackageChoice::from_fields("C:\\Shots", false, "a:b").is_ok());
    }

    #[test]
    fn write_image_creates_png_and_jpeg() {
        let directory = tempfile::tempdir().unwrap();
        let image = RgbaImage::filled(3, 2, [10, 20, 30, 255]);
        let png = directory.path().join("nested").join("shot.png");
        write_image(&image, &png, "png", 90, true).unwrap();
        assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
        let jpeg = directory.path().join("shot.jpg");
        write_image(&image, &jpeg, "jpeg", 90, true).unwrap();
        assert!(std::fs::read(&jpeg).unwrap().starts_with(&[0xFF, 0xD8]));
        assert!(write_image(&image, &png, "png", 90, false).is_err());
        let leftovers = std::fs::read_dir(directory.path().join("nested")).unwrap().count();
        assert_eq!(leftovers, 1, "no temporary files left behind");
    }
}
