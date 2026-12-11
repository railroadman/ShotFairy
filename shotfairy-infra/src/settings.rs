//! `HotkeySettings` (settings.json): PascalCase, written with default System.Text.Json options.

use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use shotfairy_core::hotkeys::{self, HotkeyGesture, DEFAULT_CAPTURE_ID, DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_NEW_SERIES_ID, DEFAULT_PASTE_ID};
use shotfairy_core::json;

use crate::paths;

pub const CURRENT_SETTINGS_VERSION: i32 = 2;
pub const DEFAULT_SOUND_VOLUME: i32 = 40;
const PREVIOUS_DEFAULT_SOUND_VOLUME: i32 = 60;
pub const MAX_CUSTOM_PALETTE_COLORS: usize = 12;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolAppearanceEntry {
    pub color: Option<String>,
    #[serde(with = "json::opt_number", default)]
    pub thickness: Option<f64>,
    #[serde(rename = "lineStyle")]
    pub line_style: Option<String>,
    pub fill: Option<String>,
    #[serde(rename = "fillColor", skip_serializing_if = "Option::is_none", default)]
    pub fill_color: Option<String>,
    #[serde(rename = "fontSize", with = "json::opt_number", default)]
    pub font_size: Option<f64>,
    #[serde(rename = "arrowStyle")]
    pub arrow_style: Option<String>,
    pub shape: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct HotkeySettings {
    pub capture_id: String,
    pub paste_id: String,
    pub capture_enabled: bool,
    pub fullscreen_save_enabled: bool,
    pub fullscreen_save_id: String,
    pub new_series_enabled: bool,
    pub new_series_id: String,
    pub show_notifications: bool,
    /// Kept for file compatibility; the Rust port has no updater.
    pub auto_update: bool,
    pub beta_updates: bool,
    /// Kept for file compatibility; the Rust port sends no analytics.
    pub send_usage_stats: bool,
    pub remember_region: bool,
    pub capture_cursor: bool,
    pub auto_save_captures: bool,
    pub play_sounds: bool,
    pub sound_volume: i32,
    pub settings_version: i32,
    pub stack_topmost: bool,
    #[serde(with = "json::number")]
    pub stack_width: f64,
    #[serde(with = "json::number")]
    pub stack_height: f64,
    pub stack_height_manual: bool,
    pub clear_stack_after_paste: bool,
    pub confirm_session_discard: bool,
    pub annotation_color: String,
    pub annotation_palette: String,
    pub annotation_pencil: String,
    #[serde(with = "json::number")]
    pub annotation_thickness: f64,
    #[serde(with = "json::number")]
    pub annotation_highlight_thickness: f64,
    #[serde(with = "json::number")]
    pub annotation_font_size: f64,
    pub save_format: String,
    pub jpeg_quality: i32,
    pub save_directory: String,
    pub package_save_directory: String,
    pub package_create_subfolder: bool,
    pub language: String,
    pub onboarding_version: i32,
    pub theme: String,
    pub accent_id: String,
    pub custom_palette_colors: Vec<String>,
    #[serde(rename = "toolAppearance")]
    pub tool_appearance: IndexMap<String, ToolAppearanceEntry>,
}

impl Default for HotkeySettings {
    /// `new HotkeySettings("ctrl-alt-s", "ctrl-alt-v")` with property initializers
    /// (SettingsVersion 0; use [`HotkeySettings::default_settings`] for `HotkeySettings.Default`).
    fn default() -> Self {
        Self {
            capture_id: String::new(),
            paste_id: String::new(),
            capture_enabled: true,
            fullscreen_save_enabled: false,
            fullscreen_save_id: DEFAULT_FULLSCREEN_SAVE_ID.into(),
            new_series_enabled: true,
            new_series_id: DEFAULT_NEW_SERIES_ID.into(),
            show_notifications: true,
            auto_update: true,
            beta_updates: false,
            send_usage_stats: true,
            remember_region: false,
            capture_cursor: false,
            auto_save_captures: false,
            play_sounds: true,
            sound_volume: DEFAULT_SOUND_VOLUME,
            settings_version: 0,
            stack_topmost: true,
            stack_width: 244.0,
            stack_height: 372.0,
            stack_height_manual: false,
            clear_stack_after_paste: false,
            confirm_session_discard: true,
            annotation_color: "#FF3B30".into(),
            annotation_palette: "standard".into(),
            annotation_pencil: "pen".into(),
            annotation_thickness: 4.0,
            annotation_highlight_thickness: 16.0,
            annotation_font_size: 20.0,
            save_format: "png".into(),
            jpeg_quality: 92,
            save_directory: paths::default_save_directory().to_string_lossy().into_owned(),
            package_save_directory: String::new(),
            package_create_subfolder: true,
            language: "ru".into(),
            onboarding_version: 0,
            theme: "dark".into(),
            accent_id: "blue".into(),
            custom_palette_colors: Vec::new(),
            tool_appearance: IndexMap::new(),
        }
    }
}

#[derive(Serialize)]
struct SettingsFile<'a> {
    #[serde(flatten)]
    settings: &'a HotkeySettings,
    #[serde(rename = "FullscreenSaveGesture")]
    fullscreen_save_gesture: HotkeyGesture,
    #[serde(rename = "CaptureGesture")]
    capture_gesture: HotkeyGesture,
    #[serde(rename = "PasteGesture")]
    paste_gesture: HotkeyGesture,
}

impl HotkeySettings {
    /// `HotkeySettings.Default`.
    pub fn default_settings() -> Self {
        Self {
            capture_id: DEFAULT_CAPTURE_ID.into(),
            paste_id: DEFAULT_PASTE_ID.into(),
            settings_version: CURRENT_SETTINGS_VERSION,
            ..Self::default()
        }
    }

    pub fn capture_gesture(&self) -> HotkeyGesture {
        hotkeys::find(&self.capture_id, DEFAULT_CAPTURE_ID).gesture
    }

    pub fn paste_gesture(&self) -> HotkeyGesture {
        hotkeys::find(&self.paste_id, DEFAULT_PASTE_ID).gesture
    }

    pub fn fullscreen_save_gesture(&self) -> HotkeyGesture {
        hotkeys::find(&self.fullscreen_save_id, DEFAULT_FULLSCREEN_SAVE_ID).gesture
    }

    pub fn new_series_gesture(&self) -> HotkeyGesture {
        hotkeys::find(&self.new_series_id, DEFAULT_NEW_SERIES_ID).gesture
    }

    /// Package folder, falling back to the save folder.
    pub fn package_directory(&self) -> &str {
        if self.package_save_directory.trim().is_empty() {
            &self.save_directory
        } else {
            &self.package_save_directory
        }
    }

    pub fn migrate(stored: Self) -> Self {
        if stored.settings_version >= CURRENT_SETTINGS_VERSION {
            return stored;
        }
        let sound_volume = if stored.settings_version < 1 && stored.sound_volume == PREVIOUS_DEFAULT_SOUND_VOLUME {
            DEFAULT_SOUND_VOLUME
        } else {
            stored.sound_volume
        };
        let theme = if stored.theme.eq_ignore_ascii_case("light") { "dark".into() } else { stored.theme.clone() };
        Self { sound_volume, theme, settings_version: CURRENT_SETTINGS_VERSION, ..stored }
    }

    /// `Load`: defaults when the file is missing, unreadable or invalid.
    pub fn load(path: &Path) -> Self {
        Self::try_read(path).map(|(settings, _)| settings).unwrap_or_else(Self::default_settings)
    }

    /// `LoadAndMigrate`: rewrites the file when normalisation changed it.
    pub fn load_and_migrate(path: &Path) -> Self {
        match Self::try_read(path) {
            Some((settings, migrated)) => {
                if migrated {
                    let _ = settings.save(path);
                }
                settings
            }
            None => Self::default_settings(),
        }
    }

    /// `None` means the file exists but is not usable (C# `TryRead` returning false).
    pub fn try_read(path: &Path) -> Option<(Self, bool)> {
        let Ok(text) = fs::read_to_string(path) else {
            return if path.exists() { None } else { Some((Self::default_settings(), false)) };
        };
        if text.trim().is_empty() {
            return Some((Self::default_settings(), false));
        }
        let stored: Self = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        if stored.capture_id.is_empty() || stored.paste_id.is_empty() {
            return None;
        }
        let mut settings = Self::migrate(stored.clone());
        settings.capture_id = hotkeys::find(&stored.capture_id, DEFAULT_CAPTURE_ID).id;
        settings.paste_id = hotkeys::find(&stored.paste_id, DEFAULT_PASTE_ID).id;
        settings.fullscreen_save_id = hotkeys::find(&stored.fullscreen_save_id, DEFAULT_FULLSCREEN_SAVE_ID).id;
        settings.new_series_id = hotkeys::find(&stored.new_series_id, DEFAULT_NEW_SERIES_ID).id;
        settings.custom_palette_colors = keep_palette_colors(&stored.custom_palette_colors);
        let mut comparable = stored.clone();
        comparable.custom_palette_colors = settings.custom_palette_colors.clone();
        let migrated = settings != comparable || settings.custom_palette_colors != stored.custom_palette_colors;
        Some((settings, migrated))
    }

    /// Writes through `{path}.{pid}.tmp` and replaces the file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        remove_abandoned_temporaries(path);
        let temporary = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
        let file = SettingsFile {
            settings: self,
            fullscreen_save_gesture: self.fullscreen_save_gesture(),
            capture_gesture: self.capture_gesture(),
            paste_gesture: self.paste_gesture(),
        };
        let text = json::to_string_indented(&file).map_err(std::io::Error::other)?;
        let result = fs::write(&temporary, text).and_then(|_| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

fn keep_palette_colors(colours: &[String]) -> Vec<String> {
    colours.iter().filter(|c| is_hex_colour(c)).take(MAX_CUSTOM_PALETTE_COLORS).cloned().collect()
}

fn is_hex_colour(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn remove_abandoned_temporaries(path: &Path) {
    let (Some(directory), Some(file_name)) = (path.parent(), path.file_name()) else { return };
    let file_name = file_name.to_string_lossy().to_string();
    let Ok(entries) = fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.len() <= file_name.len() || !name.to_lowercase().starts_with(&file_name.to_lowercase()) {
            continue;
        }
        let suffix = &name[file_name.len()..];
        let abandoned = if suffix == ".tmp" {
            true
        } else if suffix.starts_with('.') && suffix.ends_with(".tmp") && suffix.len() > 5 {
            match suffix[1..suffix.len() - 4].parse::<u32>() {
                Ok(pid) => pid == std::process::id() || !is_running(pid),
                Err(_) => false,
            }
        } else {
            false
        };
        if abandoned {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(windows)]
fn is_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        !ok || code == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn is_running(_pid: u32) -> bool {
    true
}
