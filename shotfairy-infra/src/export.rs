//! `FileExportService`: renders every capture to PNG, writes `prompt.md` and `manifest.json`
//! into `exports\revision-{rev:D6}-{exportId:N}` via a staging directory.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use shotfairy_core::exporting::{
    has_content, label_for_index, ExportImageContext, ExportImageEntry, ExportManifest, PreparedExport,
    PromptGenerator, PromptWords,
};
use shotfairy_core::json::{self, utc_now, Timestamp};
use shotfairy_core::models::{CaptureItem, ShotFairySession};
use shotfairy_core::validation;
use uuid::Uuid;

use crate::session_store::resolve_session_path;
use crate::{has_png_signature, sha256_file, InfraError, InfraResult};

/// Draws a capture with its annotations as PNG (`IExportImageRenderer`).
pub trait ExportImageRenderer {
    fn render(&self, capture: &CaptureItem, context: &ExportImageContext, destination: &mut dyn Write) -> InfraResult<()>;
}

pub struct FileExportService<'a> {
    renderer: &'a dyn ExportImageRenderer,
    clock: Box<dyn Fn() -> Timestamp + 'a>,
    single_capture_label: Option<String>,
    prompt_words: &'a PromptWords,
}

impl<'a> FileExportService<'a> {
    pub fn new(renderer: &'a dyn ExportImageRenderer, single_capture_label: Option<String>, prompt_words: Option<&'a PromptWords>) -> Self {
        Self {
            renderer,
            clock: Box::new(utc_now),
            single_capture_label,
            prompt_words: prompt_words.unwrap_or(&PromptWords::RUSSIAN),
        }
    }

    pub fn with_clock(mut self, clock: impl Fn() -> Timestamp + 'a) -> Self {
        self.clock = Box::new(clock);
        self
    }

    pub fn prepare(&self, session: &ShotFairySession, session_directory: &Path) -> InfraResult<PreparedExport> {
        validation::validate(session)?;
        if session.captures.is_empty() {
            return Err(InfraError::InvalidOperation("Cannot export a session without captures.".into()));
        }
        let session_root = std::path::absolute(session_directory)?;
        let export_id = Uuid::new_v4();
        let exports = session_root.join("exports");
        let staging = exports.join(format!(".staging-{}", export_id.simple()));
        let final_directory = exports.join(format!("revision-{:06}-{}", session.revision, export_id.simple()));
        fs::create_dir_all(&staging)?;
        match self.prepare_in(session, &session_root, &staging, export_id) {
            Ok(manifest) => {
                fs::rename(&staging, &final_directory).inspect_err(|_| {
                    let _ = fs::remove_dir_all(&staging);
                })?;
                Ok(PreparedExport { root_directory: final_directory, manifest })
            }
            Err(error) => {
                if staging.exists() {
                    let _ = fs::remove_dir_all(&staging);
                }
                Err(error)
            }
        }
    }

    fn prepare_in(&self, session: &ShotFairySession, session_root: &Path, staging: &Path, export_id: Uuid) -> InfraResult<ExportManifest> {
        let mut images = Vec::with_capacity(session.captures.len());
        for (index, capture) in session.captures.iter().enumerate() {
            let label = match &self.single_capture_label {
                Some(single) if session.captures.len() == 1 => single.clone(),
                _ => label_for_index(index),
            };
            let file_name = format!("{:02}-{label}.png", index + 1);
            let image_path = staging.join(&file_name);
            let source = resolve_session_path(session_root, &capture.source_image_path)?;
            if !source.is_file() {
                return Err(InfraError::FileNotFound { message: "Capture source image does not exist.".into(), path: source });
            }
            {
                let mut output = std::io::BufWriter::new(OpenOptions::new().write(true).create_new(true).open(&image_path)?);
                self.renderer.render(capture, &ExportImageContext::new(&label, index, &source), &mut output)?;
                output.flush()?;
            }
            if !has_png_signature(&image_path)? {
                return Err(InfraError::InvalidData("The export renderer did not produce a PNG image.".into()));
            }
            let byte_length = fs::metadata(&image_path)?.len() as i64;
            images.push(ExportImageEntry {
                capture_id: capture.id,
                display_label: label,
                file_name,
                sha256: sha256_file(&image_path)?,
                byte_length,
            });
        }
        let prompt_text = PromptGenerator::new(self.single_capture_label.as_deref(), Some(self.prompt_words)).generate(session)?;
        let (prompt_file_name, prompt_sha256) = if prompt_text.is_empty() {
            (String::new(), String::new())
        } else {
            let path = staging.join("prompt.md");
            fs::write(&path, prompt_text.as_bytes())?;
            ("prompt.md".to_owned(), sha256_file(&path)?)
        };
        let manifest = ExportManifest {
            export_id,
            session_id: session.id,
            revision: session.revision,
            created_at_utc: (self.clock)(),
            images,
            prompt_file_name,
            prompt_sha256,
            prompt_text,
            capture_count: session.captures.len() as i32,
            note_count: count_notes(session),
        };
        let mut file = OpenOptions::new().write(true).create_new(true).open(staging.join("manifest.json"))?;
        file.write_all(json::to_string_indented(&manifest)?.as_bytes())?;
        Ok(manifest)
    }
}

pub fn count_notes(session: &ShotFairySession) -> i32 {
    let global = has_content(&session.global_note) as i32;
    global
        + session
            .captures
            .iter()
            .map(|capture| {
                has_content(&capture.note) as i32
                    + capture.annotations.iter().filter(|annotation| has_content(&annotation.note)).count() as i32
            })
            .sum::<i32>()
}
