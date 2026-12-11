//! `AppDataPaths` and `LaunchOptions`.

use std::fs;
use std::path::{Path, PathBuf};

const FOLDER_NAME: &str = "ShotFairy";
const LEGACY_FOLDER_NAME: &str = "SnapBrief";

fn local_app_data() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir)
}

/// `%LOCALAPPDATA%\ShotFairy`
pub fn local_root() -> PathBuf {
    local_app_data().join(FOLDER_NAME)
}

pub fn legacy_local_root() -> PathBuf {
    local_app_data().join(LEGACY_FOLDER_NAME)
}

pub fn sessions_root(root: &Path) -> PathBuf {
    root.join("sessions")
}

pub fn settings_path(root: &Path) -> PathBuf {
    root.join("settings.json")
}

/// `%USERPROFILE%\Pictures\ShotFairy` — the default save folder.
pub fn default_save_directory() -> PathBuf {
    dirs::picture_dir().unwrap_or_else(|| local_app_data()).join(FOLDER_NAME)
}

/// Moves the data of the old SnapBrief name once; never fails.
pub fn carry_over_legacy_data() {
    carry_over_legacy_data_between(&legacy_local_root(), &local_root());
}

pub fn carry_over_legacy_data_between(legacy_root: &Path, root: &Path) {
    if root.exists() || !legacy_root.is_dir() {
        return;
    }
    if fs::rename(legacy_root, root).is_err() {
        let _ = copy_directory(legacy_root, root);
    }
}

fn copy_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchOptions {
    pub demo: bool,
    pub smoke_test: bool,
    pub data_directory: Option<PathBuf>,
}

impl LaunchOptions {
    /// `--demo`, `--smoke-test`, `--data-dir X` or `SHOTFAIRY_DATA_DIR`.
    pub fn parse(args: &[String]) -> Self {
        let demo = args.iter().any(|a| a.eq_ignore_ascii_case("--demo"));
        let smoke_test = args.iter().any(|a| a.eq_ignore_ascii_case("--smoke-test"));
        let mut data_directory = None;
        for pair in args.windows(2) {
            if pair[0].eq_ignore_ascii_case("--data-dir") {
                data_directory = Some(PathBuf::from(&pair[1]));
            }
        }
        if data_directory.is_none() {
            data_directory = std::env::var_os("SHOTFAIRY_DATA_DIR").map(PathBuf::from);
        }
        Self { demo, smoke_test, data_directory }
    }

    /// Data root: the override or `%LOCALAPPDATA%\ShotFairy`.
    pub fn data_root(&self) -> PathBuf {
        self.data_directory.clone().unwrap_or_else(local_root)
    }
}
