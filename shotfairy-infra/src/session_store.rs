//! `JsonSessionStore` and `SessionAssetStore`.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use shotfairy_core::json;
use shotfairy_core::models::ShotFairySession;
use shotfairy_core::validation;
use uuid::Uuid;

use crate::{has_png_signature, InfraError, InfraResult, TempFileGuard};

pub struct JsonSessionStore {
    sessions_root: PathBuf,
    save_gate: Mutex<HashMap<Uuid, u64>>,
    next_save_sequence: AtomicU64,
}

impl JsonSessionStore {
    pub fn new(sessions_root: impl AsRef<Path>) -> InfraResult<Self> {
        let root = sessions_root.as_ref();
        if root.as_os_str().is_empty() {
            return Err(InfraError::InvalidOperation("sessionsRoot is required.".into()));
        }
        let absolute = std::path::absolute(root)?;
        Ok(Self { sessions_root: absolute, save_gate: Mutex::new(HashMap::new()), next_save_sequence: AtomicU64::new(0) })
    }

    pub fn sessions_root(&self) -> &Path {
        &self.sessions_root
    }

    /// `{root}\{id:N}`
    pub fn session_directory(&self, session_id: Uuid) -> PathBuf {
        self.sessions_root.join(session_id.simple().to_string())
    }

    /// Atomic write of `session.json`; a save overtaken by a newer one is skipped.
    pub fn save(&self, session: &ShotFairySession) -> InfraResult<()> {
        validation::validate(session)?;
        let sequence = self.next_save_sequence.fetch_add(1, Ordering::SeqCst) + 1;
        let mut committed = self.save_gate.lock().unwrap_or_else(|e| e.into_inner());
        if committed.get(&session.id).is_some_and(|&done| done >= sequence) {
            return Ok(());
        }
        let directory = self.session_directory(session.id);
        fs::create_dir_all(&directory)?;
        let destination = directory.join("session.json");
        let temporary = directory.join(format!(".session-{}.tmp", Uuid::new_v4().simple()));
        let _guard = TempFileGuard(temporary.clone());
        {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
            file.write_all(json::to_string_indented(session)?.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&temporary, &destination)?;
        committed.insert(session.id, sequence);
        Ok(())
    }

    pub fn load(&self, session_id: Uuid) -> InfraResult<Option<ShotFairySession>> {
        let path = self.session_directory(session_id).join("session.json");
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)?;
        let session: ShotFairySession = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| InfraError::InvalidData(format!("Session JSON did not contain a session. {e}")))?;
        validation::validate(&session)?;
        Ok(Some(session))
    }

    /// Writes `source\{captureId:N}.png` and returns the session-relative path.
    pub fn save_original_png(&self, session_id: Uuid, capture_id: Uuid, png: &mut dyn Read) -> InfraResult<String> {
        let id = capture_id.simple().to_string();
        let relative = format!("source\\{id}.png");
        let directory = self.session_directory(session_id).join("source");
        fs::create_dir_all(&directory)?;
        let destination = directory.join(format!("{id}.png"));
        let temporary = directory.join(format!(".{id}-{}.tmp", Uuid::new_v4().simple()));
        let _guard = TempFileGuard(temporary.clone());
        {
            let mut output = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
            std::io::copy(png, &mut output)?;
        }
        if !has_png_signature(&temporary)? {
            return Err(InfraError::InvalidData("Capture content is not a PNG image.".into()));
        }
        fs::rename(&temporary, &destination)?;
        Ok(relative)
    }

    /// Absolute path of a session-relative file; rejects paths escaping the session directory.
    pub fn resolve(&self, session_id: Uuid, relative: &str) -> InfraResult<PathBuf> {
        resolve_session_path(&self.session_directory(session_id), relative)
    }

    /// Deletes the whole session directory.
    pub fn delete(&self, session_id: Uuid) -> InfraResult<()> {
        let directory = self.session_directory(session_id);
        if directory.exists() {
            fs::remove_dir_all(directory)?;
        }
        Ok(())
    }

    /// Session ids found on disk, newest `session.json` first.
    pub fn list(&self) -> Vec<Uuid> {
        let Ok(entries) = fs::read_dir(&self.sessions_root) else { return Vec::new() };
        let mut found: Vec<(std::time::SystemTime, Uuid)> = entries
            .flatten()
            .filter_map(|entry| {
                let id = Uuid::parse_str(&entry.file_name().to_string_lossy()).ok()?;
                let modified = File::open(entry.path().join("session.json")).ok()?.metadata().ok()?.modified().ok()?;
                Some((modified, id))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.into_iter().map(|(_, id)| id).collect()
    }
}

/// `FileExportService.ResolveSessionPath`.
pub fn resolve_session_path(session_root: &Path, relative: &str) -> InfraResult<PathBuf> {
    let root = std::path::absolute(session_root)?;
    let full = normalize(&root.join(relative.replace('/', "\\")));
    let prefix = format!("{}\\", root.to_string_lossy().trim_end_matches(['\\', '/']));
    if !full.to_string_lossy().to_lowercase().starts_with(&prefix.to_lowercase()) {
        return Err(InfraError::InvalidData("Capture image path escapes the session directory.".into()));
    }
    Ok(full)
}

fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}
