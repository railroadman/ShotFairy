//! Export records written to `manifest.json` (`ShotFairyJson` shape).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::json::{self, Timestamp};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportImageEntry {
    pub capture_id: Uuid,
    pub display_label: String,
    pub file_name: String,
    pub sha256: String,
    pub byte_length: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportManifest {
    pub export_id: Uuid,
    pub session_id: Uuid,
    pub revision: i32,
    #[serde(with = "json::timestamp")]
    pub created_at_utc: Timestamp,
    pub images: Vec<ExportImageEntry>,
    pub prompt_file_name: String,
    pub prompt_sha256: String,
    pub prompt_text: String,
    pub capture_count: i32,
    pub note_count: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedExport {
    pub root_directory: PathBuf,
    pub manifest: ExportManifest,
}

impl PreparedExport {
    pub fn image_paths_in_order(&self) -> Vec<PathBuf> {
        self.manifest.images.iter().map(|image| self.root_directory.join(&image.file_name)).collect()
    }
}

/// Context handed to the export image renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportImageContext {
    pub display_label: String,
    pub capture_index: usize,
    pub source_image_path: PathBuf,
}

impl ExportImageContext {
    pub fn new(display_label: &str, capture_index: usize, source_image_path: &Path) -> Self {
        Self {
            display_label: display_label.to_owned(),
            capture_index,
            source_image_path: source_image_path.to_path_buf(),
        }
    }
}
