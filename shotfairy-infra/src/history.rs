//! History of capture series: listing, updating, trimming and compacting stored sessions.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use shotfairy_core::exporting::has_content;
use shotfairy_core::json::Timestamp;
use shotfairy_core::models::ShotFairySession;
use uuid::Uuid;

use crate::export::count_notes;
use crate::session_store::JsonSessionStore;
use crate::{InfraError, InfraResult};

#[derive(Debug, Clone, PartialEq)]
pub struct SeriesSummary {
    pub id: Uuid,
    pub title: String,
    pub global_note: String,
    pub created_at_utc: Timestamp,
    pub modified_at_utc: Timestamp,
    pub revision: i32,
    pub capture_count: usize,
    pub note_count: i32,
    /// First non-empty note: global, then capture notes, then annotation notes.
    pub first_note: Option<String>,
    /// First capture: id and absolute path of its source PNG.
    pub cover: Option<(Uuid, PathBuf)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SeriesEntry {
    Ok(SeriesSummary),
    Damaged { id: Uuid, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    CaptureRemoved,
    SeriesDeleted,
}

impl JsonSessionStore {
    /// Every folder with `session.json`; `Ok` newest first by `modified_at_utc`, `Damaged` last. Deletes nothing.
    pub fn summaries(&self) -> Vec<SeriesEntry> {
        let Ok(entries) = fs::read_dir(self.sessions_root()) else { return Vec::new() };
        let mut healthy = Vec::new();
        let mut damaged = Vec::new();
        for entry in entries.flatten() {
            let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else { continue };
            if !entry.path().join("session.json").is_file() {
                continue;
            }
            match self.load(id) {
                Ok(Some(session)) => healthy.push(self.summarize(&session)),
                Ok(None) => {}
                Err(error) => damaged.push(SeriesEntry::Damaged { id, reason: error.to_string() }),
            }
        }
        healthy.sort_by(|a, b| b.modified_at_utc.cmp(&a.modified_at_utc));
        healthy.into_iter().map(SeriesEntry::Ok).chain(damaged).collect()
    }

    /// load, change, `revision += 1`, `modified_at_utc = now`, save; fails when the series does not exist.
    pub fn update(&self, id: Uuid, now: Timestamp, change: impl FnOnce(&mut ShotFairySession)) -> InfraResult<ShotFairySession> {
        let mut session = self.load(id)?.ok_or_else(|| missing_series(id))?;
        change(&mut session);
        session.revision = session
            .revision
            .checked_add(1)
            .ok_or_else(|| InfraError::InvalidOperation("Arithmetic operation resulted in an overflow.".into()))?;
        session.modified_at_utc = now;
        self.save(&session)?;
        Ok(session)
    }

    /// Removes a capture and its PNG; removing the last capture deletes the whole series.
    pub fn remove_capture(&self, id: Uuid, capture_id: Uuid, now: Timestamp) -> InfraResult<RemoveOutcome> {
        let session = self.load(id)?.ok_or_else(|| missing_series(id))?;
        let capture = session
            .captures
            .iter()
            .find(|capture| capture.id == capture_id)
            .ok_or_else(|| InfraError::InvalidOperation(format!("Capture {capture_id} does not exist in this session.")))?;
        let png = self.resolve(id, &capture.source_image_path).ok();
        if session.captures.len() == 1 {
            self.delete(id)?;
            return Ok(RemoveOutcome::SeriesDeleted);
        }
        self.update(id, now, |session| session.captures.retain(|capture| capture.id != capture_id))?;
        if let Some(png) = png {
            let _ = fs::remove_file(png);
        }
        Ok(RemoveOutcome::CaptureRemoved)
    }

    /// Deletes `exports\`, `.staging-*`, `*.tmp` and unreferenced `source\*.png`; a series without captures is deleted.
    pub fn compact(&self, id: Uuid) -> InfraResult<()> {
        let Some(session) = self.load(id)? else { return Ok(()) };
        if session.captures.is_empty() {
            return self.delete(id);
        }
        let directory = self.session_directory(id);
        let exports = directory.join("exports");
        if exports.exists() {
            fs::remove_dir_all(exports)?;
        }
        let referenced: HashSet<String> = session
            .captures
            .iter()
            .filter_map(|capture| self.resolve(id, &capture.source_image_path).ok())
            .map(|path| path.to_string_lossy().to_lowercase())
            .collect();
        for folder in [directory.clone(), directory.join("source")] {
            let Ok(entries) = fs::read_dir(&folder) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if path.is_dir() {
                    if name.starts_with(".staging-") {
                        fs::remove_dir_all(&path)?;
                    }
                } else if name.ends_with(".tmp") {
                    fs::remove_file(&path)?;
                } else if folder != directory && name.ends_with(".png") && !referenced.contains(&path.to_string_lossy().to_lowercase()) {
                    fs::remove_file(&path)?;
                }
            }
        }
        Ok(())
    }

    fn summarize(&self, session: &ShotFairySession) -> SeriesSummary {
        let notes = std::iter::once(&session.global_note)
            .chain(session.captures.iter().map(|capture| &capture.note))
            .chain(session.captures.iter().flat_map(|capture| capture.annotations.iter().map(|annotation| &annotation.note)));
        let first_note = notes.into_iter().find(|note| has_content(note)).cloned();
        let cover = session
            .captures
            .first()
            .and_then(|capture| Some((capture.id, self.resolve(session.id, &capture.source_image_path).ok()?)));
        SeriesSummary {
            id: session.id,
            title: session.title.clone(),
            global_note: session.global_note.clone(),
            created_at_utc: session.created_at_utc,
            modified_at_utc: session.modified_at_utc,
            revision: session.revision,
            capture_count: session.captures.len(),
            note_count: count_notes(session),
            first_note,
            cover,
        }
    }
}

fn missing_series(id: Uuid) -> InfraError {
    InfraError::InvalidOperation(format!("Series {id} does not exist."))
}
