//! `SessionWorkspace`: the current session on disk, its pointer file, captures' originals and the
//! prepared export packages.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use shotfairy_core::exporting::{PreparedExport, PromptWords};
use shotfairy_core::json::{utc_now, Timestamp};
use shotfairy_core::models::{ShotFairySession, CURRENT_SCHEMA_VERSION};
use shotfairy_infra::export::FileExportService;
use shotfairy_infra::history::{RemoveOutcome, SeriesEntry};
use shotfairy_infra::session_store::JsonSessionStore;
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_infra::{InfraError, InfraResult};
use shotfairy_render::export::ExportRenderer;
use shotfairy_render::{Accent, RgbaImage};
use uuid::Uuid;

use crate::capture::Capture;
use crate::i18n;

const KEPT_EXPORT_REVISIONS: usize = 3;

pub type Trace<'a> = Option<&'a dyn Fn(&str)>;

fn trace(trace: Trace<'_>, message: &str) {
    if let Some(sink) = trace {
        sink(message);
    }
}

pub struct SessionWorkspace {
    store: JsonSessionStore,
    root: PathBuf,
    current_pointer: PathBuf,
    revision: i32,
    created_at_utc: Timestamp,
    pointer_names: Option<Uuid>,
    process_start: SystemTime,
    pub settings_path: PathBuf,
    pub session_id: Uuid,
    pub restored_global_note: String,
    pub title: String,
    pub restored_profile_id: Option<String>,
    pub pinned_export_directories: Vec<PathBuf>,
    pub accent: Accent,
}

impl SessionWorkspace {
    /// `explicit_root` is the data root (`--data-dir`); sessions live under `{root}\sessions`.
    pub fn new(data_root: &Path) -> InfraResult<Self> {
        let root = std::path::absolute(data_root.join("sessions"))?;
        Ok(Self {
            store: JsonSessionStore::new(&root)?,
            current_pointer: root.join("current-session.txt"),
            root,
            revision: 0,
            created_at_utc: utc_now(),
            pointer_names: None,
            process_start: SystemTime::now(),
            settings_path: data_root.join("settings.json"),
            session_id: Uuid::new_v4(),
            restored_global_note: String::new(),
            title: String::new(),
            restored_profile_id: None,
            pinned_export_directories: Vec::new(),
            accent: Accent::FALLBACK,
        })
    }

    pub fn preferences(&self) -> HotkeySettings {
        HotkeySettings::load(&self.settings_path)
    }

    /// `RegionPath`
    pub fn region_path(&self) -> PathBuf {
        self.settings_path.with_file_name("last-region.json")
    }

    pub fn session_directory(&self) -> PathBuf {
        self.store.session_directory(self.session_id)
    }

    pub fn resolve(&self, relative: &str) -> InfraResult<PathBuf> {
        self.resolve_in(self.session_id, relative)
    }

    /// `resolve` against any series folder, not only the current one.
    pub fn resolve_in(&self, series: Uuid, relative: &str) -> InfraResult<PathBuf> {
        self.store.resolve(series, relative)
    }

    pub fn load_current(&mut self, trace_sink: Trace<'_>) -> InfraResult<Vec<Capture>> {
        let Ok(text) = std::fs::read_to_string(&self.current_pointer) else { return Ok(Vec::new()) };
        let Ok(id) = Uuid::parse_str(text.trim()) else { return Ok(Vec::new()) };
        let Some(session) = self.store.load(id)? else { return Ok(Vec::new()) };
        self.session_id = session.id;
        self.revision = session.revision;
        self.created_at_utc = session.created_at_utc;
        self.restored_global_note = session.global_note.clone();
        self.title = session.title.clone();
        self.restored_profile_id = session.selected_target_profile_id.clone();
        Ok(self.load_captures(&session, trace_sink))
    }

    fn load_captures(&self, session: &ShotFairySession, trace_sink: Trace<'_>) -> Vec<Capture> {
        let mut captures = Vec::new();
        for capture in &session.captures {
            let path = self.store.session_directory(session.id).join(&capture.source_image_path);
            if !path.is_file() {
                continue;
            }
            match load_bitmap(&path) {
                Ok(image) => captures.push(Capture::from_core(capture, Arc::new(image))),
                Err(error) => trace(
                    trace_sink,
                    &format!("Session restore: capture {} was left out, its original could not be read: {error}", capture.id),
                ),
            }
        }
        captures
    }

    pub fn history(&self) -> Vec<SeriesEntry> {
        self.store.summaries()
    }

    pub fn load_series(&self, id: Uuid, trace_sink: Trace<'_>) -> InfraResult<(ShotFairySession, Vec<Capture>)> {
        let session = self
            .store
            .load(id)?
            .ok_or_else(|| InfraError::InvalidOperation(format!("series {id} was not found")))?;
        let captures = self.load_captures(&session, trace_sink);
        Ok((session, captures))
    }

    /// The series on the strip is edited there, never through the History.
    pub fn ensure_not_current(&self, id: Uuid) -> Result<(), String> {
        if id == self.session_id {
            return Err(i18n::text("Эта серия сейчас на ленте — правьте её там"));
        }
        Ok(())
    }

    pub fn update_series_text(&self, id: Uuid, title: &str, global_note: &str, capture_notes: &[(Uuid, String)]) -> InfraResult<()> {
        self.store.update(id, utc_now(), |session| {
            session.title = title.to_owned();
            session.global_note = global_note.to_owned();
            for (capture_id, note) in capture_notes {
                if let Some(item) = session.captures.iter_mut().find(|c| c.id == *capture_id) {
                    item.note = note.clone();
                }
            }
        })?;
        Ok(())
    }

    /// Saves the edited capture into its series, then compacts the series: the original it replaced
    /// (e.g. the pre-crop PNG) is no longer referenced.
    pub fn replace_series_capture(&self, id: Uuid, capture: &Capture, trace_sink: Trace<'_>) -> InfraResult<()> {
        self.store.update(id, utc_now(), |session| {
            if let Some(item) = session.captures.iter_mut().find(|c| c.id == capture.id) {
                *item = capture.to_core();
            }
        })?;
        if let Err(error) = self.store.compact(id) {
            trace(trace_sink, &format!("History: the series could not be compacted after an edit: {error}"));
        }
        Ok(())
    }

    pub fn remove_series_capture(&self, id: Uuid, capture_id: Uuid) -> InfraResult<RemoveOutcome> {
        self.store.remove_capture(id, capture_id, utc_now())
    }

    pub fn delete_series(&self, id: Uuid) -> InfraResult<()> {
        self.store.delete(id)
    }

    /// Archives the current strip, makes `id` current with every capture unsent, saves and returns the captures.
    /// `compact_current` as in `archive_current_session`.
    pub fn open_series(&mut self, id: Uuid, trace_sink: Trace<'_>, compact_current: bool) -> InfraResult<Vec<Capture>> {
        let (session, mut captures) = self.load_series(id, trace_sink)?;
        if id == self.session_id {
            return Ok(captures);
        }
        self.archive_current_session(trace_sink, compact_current);
        for capture in &mut captures {
            capture.is_sent = false;
        }
        self.session_id = session.id;
        self.revision = session.revision;
        self.created_at_utc = session.created_at_utc;
        self.title = session.title.clone();
        self.restored_global_note = session.global_note.clone();
        self.restored_profile_id = session.selected_target_profile_id.clone();
        if let Err(error) = self.save(&captures, &session.global_note, session.selected_target_profile_id.as_deref()) {
            // The old strip is already archived: leave an empty session, never the half-opened one.
            self.reset_to_empty_session();
            return Err(error);
        }
        Ok(captures)
    }

    pub fn restore_unclosed_session(&mut self, trace_sink: Trace<'_>) -> Vec<Capture> {
        let restored = match self.load_current(trace_sink) {
            Ok(captures) => captures,
            Err(error) => {
                trace(trace_sink, &format!("Session restore: the session of the previous run could not be read and was cleaned up: {error}"));
                Vec::new()
            }
        };
        if restored.is_empty() {
            // Nothing came back (e.g. every original was unreadable): a series purge keeps must not be
            // overwritten by the next save under its id.
            self.reset_to_empty_session();
        }
        let keep = (!restored.is_empty()).then_some(self.session_id);
        self.purge_sessions(keep, trace_sink);
        restored
    }

    /// Removes only series folders that hold nothing: no `session.json`, or one with zero captures.
    /// Unreadable series stay for the History to report, `keep` is never touched.
    fn purge_sessions(&mut self, keep: Option<Uuid>, trace_sink: Trace<'_>) {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() != 32 {
                continue;
            }
            let Ok(id) = Uuid::try_parse(&name) else { continue };
            if Some(id) == keep {
                continue;
            }
            let json = path.join("session.json");
            let empty = if json.exists() {
                std::fs::read_to_string(&json)
                    .ok()
                    .and_then(|text| serde_json::from_str::<ShotFairySession>(&text).ok())
                    .is_some_and(|session| session.captures.is_empty())
            } else {
                true
            };
            if empty {
                try_delete_directory(&path, trace_sink);
            }
        }
        if keep.is_none() {
            self.try_delete_pointer(trace_sink);
        }
    }

    /// Drops the pointer, compacts the current series (kept on disk for the History) and moves to a new empty id.
    /// `compact` is false when the strip's last save failed: `session.json` may then miss PNGs the strip
    /// holds, so nothing is deleted.
    pub fn archive_current_session(&mut self, trace_sink: Trace<'_>, compact: bool) {
        self.try_delete_pointer(trace_sink);
        if compact {
            if let Err(error) = self.store.compact(self.session_id) {
                trace(trace_sink, &format!("Session cleanup: the series could not be compacted: {error}"));
            }
        } else {
            trace(trace_sink, "Session cleanup: the series was archived without compacting, its last save failed.");
        }
        self.reset_to_empty_session();
    }

    fn reset_to_empty_session(&mut self) {
        self.session_id = Uuid::new_v4();
        self.revision = 0;
        self.created_at_utc = utc_now();
        self.restored_global_note.clear();
        self.title.clear();
        self.restored_profile_id = None;
        self.pinned_export_directories.clear();
    }

    pub fn forget_current_session(&mut self, trace_sink: Trace<'_>) {
        self.try_delete_pointer(trace_sink);
    }

    fn try_delete_pointer(&mut self, trace_sink: Trace<'_>) {
        self.pointer_names = None;
        if let Err(error) = std::fs::remove_file(&self.current_pointer) {
            if error.kind() != std::io::ErrorKind::NotFound {
                trace(trace_sink, &format!("Session cleanup: the current-session pointer stayed on disk: {error}"));
            }
        }
    }

    /// `AddImageAsync`: stores the original PNG and returns the new capture.
    pub fn add_image(&self, image: Arc<RgbaImage>) -> InfraResult<Capture> {
        let id = Uuid::new_v4();
        let png = image.encode_png().map_err(|error| InfraError::Render(error.to_string()))?;
        let source_path = self.store.save_original_png(self.session_id, id, &mut png.as_slice())?;
        Ok(Capture::new(id, image, source_path))
    }

    /// `SaveDerivedImageAsync`
    pub fn save_derived_image(&self, image: &RgbaImage) -> InfraResult<String> {
        self.save_derived_image_in(self.session_id, image)
    }

    /// `save_derived_image` into the folder of any series.
    pub fn save_derived_image_in(&self, series: Uuid, image: &RgbaImage) -> InfraResult<String> {
        let png = image.encode_png().map_err(|error| InfraError::Render(error.to_string()))?;
        self.store.save_original_png(series, Uuid::new_v4(), &mut png.as_slice())
    }

    pub fn save(&mut self, captures: &[Capture], global_note: &str, profile_id: Option<&str>) -> InfraResult<()> {
        let session = self.create_snapshot(captures, global_note, profile_id);
        self.save_snapshot(&session)
    }

    pub fn start_new_session(&mut self, captures: &[Capture], global_note: &str, profile_id: Option<&str>) -> InfraResult<()> {
        self.save(captures, global_note, profile_id)?;
        let next = ShotFairySession::create(utc_now());
        self.save_snapshot(&next)?;
        self.session_id = next.id;
        self.revision = next.revision;
        self.created_at_utc = next.created_at_utc;
        self.restored_global_note.clear();
        self.restored_profile_id = None;
        Ok(())
    }

    /// `PrepareAsync(captures, packageCaptures, globalNote, profileId)`
    pub fn prepare(
        &mut self,
        captures: &[Capture],
        package_captures: Option<&[Capture]>,
        global_note: &str,
        profile_id: Option<&str>,
    ) -> InfraResult<PreparedExport> {
        let mut session = self.create_snapshot(captures, global_note, profile_id);
        self.save_snapshot(&session)?;
        if let Some(package) = package_captures {
            session.captures = package.iter().map(Capture::to_core).collect();
        }
        let renderer = ExportRenderer::new(self.accent);
        let words = PromptWords::for_language(Some(i18n::current()));
        let prepared = FileExportService::new(&renderer, None, Some(words)).prepare(&session, &self.session_directory())?;
        self.trim_exports(&prepared.root_directory);
        Ok(prepared)
    }

    /// `ExportSingleAsync`
    pub fn export_single(&mut self, capture: &Capture, label: Option<&str>) -> InfraResult<PreparedExport> {
        let session = ShotFairySession {
            id: self.session_id,
            schema_version: CURRENT_SCHEMA_VERSION,
            created_at_utc: self.created_at_utc,
            modified_at_utc: utc_now(),
            revision: self.revision,
            global_note: String::new(),
            title: self.title.clone(),
            selected_target_profile_id: None,
            captures: vec![capture.to_core()],
        };
        let renderer = ExportRenderer::new(self.accent);
        let words = PromptWords::for_language(Some(i18n::current()));
        let prepared =
            FileExportService::new(&renderer, label.map(str::to_owned), Some(words)).prepare(&session, &self.session_directory())?;
        self.trim_exports(&prepared.root_directory);
        Ok(prepared)
    }

    fn trim_exports(&self, current_package: &Path) {
        let exports = self.session_directory().join("exports");
        let Ok(entries) = std::fs::read_dir(&exports) else { return };
        let full = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().to_lowercase();
        let mut keep: HashSet<String> = HashSet::from([full(current_package)]);
        keep.extend(self.pinned_export_directories.iter().map(|p| full(p)));
        let mut revisions = Vec::new();
        let mut stale_staging = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !path.is_dir() {
                continue;
            }
            if let Some(rest) = name.strip_prefix("revision-") {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                revisions.push((digits.parse::<i32>().unwrap_or(0), path));
            } else if name.starts_with(".staging-") {
                let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::now());
                if modified < self.process_start {
                    stale_staging.push(path);
                }
            }
        }
        revisions.sort_by(|a, b| b.0.cmp(&a.0));
        let doomed = revisions.into_iter().skip(KEPT_EXPORT_REVISIONS).map(|(_, p)| p).filter(|p| !keep.contains(&full(p)));
        for path in doomed.chain(stale_staging) {
            let _ = std::fs::remove_dir_all(path);
        }
    }

    fn create_snapshot(&mut self, captures: &[Capture], global_note: &str, profile_id: Option<&str>) -> ShotFairySession {
        self.revision += 1;
        ShotFairySession {
            id: self.session_id,
            schema_version: CURRENT_SCHEMA_VERSION,
            created_at_utc: self.created_at_utc,
            modified_at_utc: utc_now(),
            revision: self.revision,
            global_note: global_note.to_owned(),
            title: self.title.clone(),
            selected_target_profile_id: profile_id.map(str::to_owned),
            captures: captures.iter().map(Capture::to_core).collect(),
        }
    }

    fn save_snapshot(&mut self, session: &ShotFairySession) -> InfraResult<()> {
        self.store.save(session)?;
        if self.pointer_names == Some(session.id) {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)?;
        let temporary = self.root.join(format!(".current-session-{}.tmp", Uuid::new_v4().simple()));
        let result = std::fs::write(&temporary, session.id.hyphenated().to_string()).and_then(|_| std::fs::rename(&temporary, &self.current_pointer));
        let _ = std::fs::remove_file(&temporary);
        result?;
        self.pointer_names = Some(session.id);
        Ok(())
    }
}

fn try_delete_directory(directory: &Path, trace_sink: Trace<'_>) {
    if !directory.exists() {
        return;
    }
    if let Err(error) = std::fs::remove_dir_all(directory) {
        let name = directory.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        trace(trace_sink, &format!("Session cleanup: {name} stayed on disk: {error}"));
    }
}

/// `SessionWorkspace.LoadBitmap`: any image format the decoder knows, as straight RGBA.
pub fn load_bitmap(path: &Path) -> Result<RgbaImage, String> {
    let unsupported = || i18n::text("Формат не поддерживается системой");
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let decoded = image::load_from_memory(&bytes).map_err(|_| unsupported())?;
    let rgba = decoded.to_rgba8();
    Ok(RgbaImage::new(rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_restore_and_prepare_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = SessionWorkspace::new(dir.path()).unwrap();
        let image = Arc::new(RgbaImage::filled(40, 30, [10, 20, 30, 255]));
        let mut capture = workspace.add_image(image).unwrap();
        capture.note = "Check".into();
        workspace.save(std::slice::from_ref(&capture), "global", Some("codex-desktop")).unwrap();
        let prepared = workspace.prepare(std::slice::from_ref(&capture), None, "global", Some("codex-desktop")).unwrap();
        assert_eq!(prepared.image_paths_in_order().len(), 1);

        let mut restored_workspace = SessionWorkspace::new(dir.path()).unwrap();
        let restored = restored_workspace.restore_unclosed_session(None);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].note, "Check");
        assert_eq!(restored_workspace.restored_profile_id.as_deref(), Some("codex-desktop"));
        assert_eq!(restored_workspace.session_id, workspace.session_id);

        let old_directory = restored_workspace.session_directory();
        restored_workspace.archive_current_session(None, true);
        assert!(!dir.path().join("sessions").join("current-session.txt").exists());
        assert!(old_directory.join("session.json").is_file());
    }

    fn saved_workspace(dir: &Path) -> (SessionWorkspace, Capture) {
        let mut workspace = SessionWorkspace::new(dir).unwrap();
        let capture = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [1, 2, 3, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        (workspace, capture)
    }

    #[test]
    fn archive_keeps_series_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let old_id = workspace.session_id;
        let old_directory = workspace.session_directory();
        workspace.archive_current_session(None, true);
        assert!(old_directory.join("session.json").is_file());
        assert!(!dir.path().join("sessions").join("current-session.txt").exists());
        assert_ne!(workspace.session_id, old_id);
    }

    #[test]
    fn archive_removes_exports() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, capture) = saved_workspace(dir.path());
        workspace.prepare(std::slice::from_ref(&capture), None, "", None).unwrap();
        let old_directory = workspace.session_directory();
        assert!(old_directory.join("exports").is_dir());
        workspace.archive_current_session(None, true);
        assert!(!old_directory.join("exports").exists());
        assert!(old_directory.join("session.json").is_file());
    }

    #[test]
    fn archive_after_failed_save_keeps_unlisted_png() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, listed) = saved_workspace(dir.path());
        let directory = workspace.session_directory();
        let old_id = workspace.session_id;
        // The PNG is written first; the save that would list it fails (duplicate capture ids are invalid).
        let unlisted = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [4, 5, 6, 255]))).unwrap();
        let saved = workspace.save(&[listed.clone(), unlisted.clone(), unlisted.clone()], "", None).is_ok();
        assert!(!saved);
        workspace.archive_current_session(None, saved);
        assert!(directory.join(&unlisted.source_path).is_file());
        assert!(directory.join(&listed.source_path).is_file());
        assert!(directory.join("session.json").is_file());
        assert!(!dir.path().join("sessions").join("current-session.txt").exists());
        assert_ne!(workspace.session_id, old_id);
    }

    #[test]
    fn restore_with_every_png_unreadable_keeps_the_series_as_a_separate_history_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (workspace, capture) = saved_workspace(dir.path());
        let old_id = workspace.session_id;
        let directory = workspace.session_directory();
        std::fs::write(directory.join(&capture.source_path), b"not a png").unwrap();

        let mut restarted = SessionWorkspace::new(dir.path()).unwrap();
        assert!(restarted.restore_unclosed_session(None).is_empty());
        assert_ne!(restarted.session_id, old_id);
        assert!(directory.join("session.json").is_file());
        restarted.save(&[], "", None).unwrap();
        assert!(restarted.history().iter().any(|e| matches!(e, SeriesEntry::Ok(s) if s.id == old_id && s.capture_count == 1)));
    }

    #[test]
    fn archive_of_empty_strip_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut workspace = SessionWorkspace::new(dir.path()).unwrap();
        workspace.save(&[], "", None).unwrap();
        let old_directory = workspace.session_directory();
        workspace.archive_current_session(None, true);
        assert!(!old_directory.exists());
    }

    #[test]
    fn startup_keeps_archived_series() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let first = workspace.session_directory();
        workspace.archive_current_session(None, true);
        let capture = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [4, 5, 6, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        let second = workspace.session_directory();
        workspace.archive_current_session(None, true);
        let capture = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [7, 8, 9, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        let current = workspace.session_directory();

        let mut restarted = SessionWorkspace::new(dir.path()).unwrap();
        let restored = restarted.restore_unclosed_session(None);
        assert_eq!(restored.len(), 1);
        assert_eq!(restarted.session_id, workspace.session_id);
        for folder in [first, second, current] {
            assert!(folder.join("session.json").is_file(), "{folder:?}");
        }
    }

    #[test]
    fn startup_removes_only_folders_without_session_json() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        let empty = sessions.join(Uuid::new_v4().simple().to_string());
        let broken = sessions.join(Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("session.json"), "{\"broken\"").unwrap();
        let mut workspace = SessionWorkspace::new(dir.path()).unwrap();
        assert!(workspace.restore_unclosed_session(None).is_empty());
        assert!(!empty.exists());
        assert!(broken.join("session.json").is_file());
    }

    #[test]
    fn upgrade_keeps_current_session() {
        let dir = tempfile::tempdir().unwrap();
        let (workspace, _) = saved_workspace(dir.path());
        let directory = workspace.session_directory();
        let path = directory.join("session.json");
        let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        json.as_object_mut().unwrap().remove("title");
        std::fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();

        let mut restarted = SessionWorkspace::new(dir.path()).unwrap();
        assert_eq!(restarted.restore_unclosed_session(None).len(), 1);
        assert!(path.is_file());
        assert!(directory.join("source").is_dir());
    }

    #[test]
    fn title_is_saved_with_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, capture) = saved_workspace(dir.path());
        workspace.title = "Series 1".into();
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        let mut restarted = SessionWorkspace::new(dir.path()).unwrap();
        restarted.restore_unclosed_session(None);
        assert_eq!(restarted.title, "Series 1");
    }

    fn archived_series(workspace: &mut SessionWorkspace) -> Uuid {
        let id = workspace.session_id;
        workspace.archive_current_session(None, true);
        id
    }

    #[test]
    fn history_lists_archived_and_current() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        archived_series(&mut workspace);
        let capture = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [4, 5, 6, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        let entries = workspace.history();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| matches!(e, SeriesEntry::Ok(_))));
    }

    #[test]
    fn update_series_text_changes_only_text() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, capture) = saved_workspace(dir.path());
        let id = archived_series(&mut workspace);
        let (before, _) = workspace.load_series(id, None).unwrap();
        workspace.update_series_text(id, "New title", "New note", &[(capture.id, "Capture note".into())]).unwrap();
        let (after, _) = workspace.load_series(id, None).unwrap();
        assert_eq!(after.title, "New title");
        assert_eq!(after.global_note, "New note");
        assert_eq!(after.captures[0].note, "Capture note");
        assert_eq!(after.id, before.id);
        assert_eq!(after.captures.len(), before.captures.len());
        assert_eq!(after.captures[0].source_image_path, before.captures[0].source_image_path);
        assert_eq!(after.revision, before.revision + 1);
    }

    #[test]
    fn replace_series_capture_keeps_series_id() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, mut capture) = saved_workspace(dir.path());
        let id = archived_series(&mut workspace);
        let folders = || std::fs::read_dir(dir.path().join("sessions")).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir()).count();
        let before = folders();
        let mut mark = shotfairy_render::mark::Mark::new(shotfairy_render::mark::EditorTool::Rectangle);
        mark.points = vec![shotfairy_render::geometry::Pt { x: 1.0, y: 1.0 }, shotfairy_render::geometry::Pt { x: 5.0, y: 5.0 }];
        capture.marks.push(mark);
        workspace.replace_series_capture(id, &capture, None).unwrap();
        let (session, captures) = workspace.load_series(id, None).unwrap();
        assert_eq!(session.id, id);
        assert_eq!(captures[0].marks.len(), 1);
        assert_eq!(folders(), before);
    }

    #[test]
    fn replace_series_capture_removes_the_replaced_original() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, mut capture) = saved_workspace(dir.path());
        let id = archived_series(&mut workspace);
        let old_png = workspace.resolve_in(id, &capture.source_path).unwrap();
        // A crop in the editor writes the new original into the series, then the capture points at it.
        let cropped = RgbaImage::filled(4, 4, [7, 7, 7, 255]);
        capture.source_path = workspace.save_derived_image_in(id, &cropped).unwrap();
        capture.image = Arc::new(cropped);
        workspace.replace_series_capture(id, &capture, None).unwrap();
        assert!(!old_png.exists());
        assert!(workspace.resolve_in(id, &capture.source_path).unwrap().is_file());
        let (_, captures) = workspace.load_series(id, None).unwrap();
        assert_eq!(captures.len(), 1);
    }

    #[test]
    fn open_series_resets_sent() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, mut capture) = saved_workspace(dir.path());
        capture.is_sent = true;
        workspace.save(std::slice::from_ref(&capture), "", None).unwrap();
        let id = archived_series(&mut workspace);
        let other = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [9, 9, 9, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&other), "", None).unwrap();
        let previous = workspace.session_id;
        let previous_directory = workspace.session_directory();

        let captures = workspace.open_series(id, None, true).unwrap();
        assert_eq!(captures.len(), 1);
        assert!(captures.iter().all(|c| !c.is_sent));
        assert_eq!(workspace.session_id, id);
        let pointer = std::fs::read_to_string(dir.path().join("sessions").join("current-session.txt")).unwrap();
        assert_eq!(Uuid::parse_str(pointer.trim()).unwrap(), id);
        assert!(previous_directory.join("session.json").is_file());
        assert!(workspace.history().iter().any(|e| matches!(e, SeriesEntry::Ok(s) if s.id == previous)));
    }

    #[test]
    fn open_series_on_non_empty_strip_archives_it() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let id = archived_series(&mut workspace);
        let other = workspace.add_image(Arc::new(RgbaImage::filled(8, 8, [9, 9, 9, 255]))).unwrap();
        workspace.save(std::slice::from_ref(&other), "", None).unwrap();
        let strip = workspace.session_id;
        workspace.open_series(id, None, true).unwrap();
        assert!(workspace.history().iter().any(|e| matches!(e, SeriesEntry::Ok(s) if s.id == strip)));
    }

    #[test]
    fn delete_series_removes_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let directory = workspace.session_directory();
        let id = archived_series(&mut workspace);
        workspace.delete_series(id).unwrap();
        assert!(!directory.exists());
    }

    #[test]
    fn editing_current_series_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        assert!(workspace.ensure_not_current(workspace.session_id).is_err());
        let id = archived_series(&mut workspace);
        assert!(workspace.ensure_not_current(id).is_ok());
    }

    #[test]
    fn open_current_series_keeps_strip() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let id = workspace.session_id;
        let directory = workspace.session_directory();
        let pointer = dir.path().join("sessions").join("current-session.txt");
        let captures = workspace.open_series(id, None, true).unwrap();
        assert_eq!(captures.len(), 1);
        assert_eq!(workspace.session_id, id);
        assert_eq!(Uuid::parse_str(std::fs::read_to_string(pointer).unwrap().trim()).unwrap(), id);
        assert!(directory.join("session.json").is_file());
    }

    #[test]
    fn open_series_save_failure_leaves_empty_session() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let id = archived_series(&mut workspace);
        workspace.title = "Leftover".into();
        // A directory in place of the pointer makes the pointer update fail after the series is switched.
        std::fs::create_dir(dir.path().join("sessions").join("current-session.txt")).unwrap();
        assert!(workspace.open_series(id, None, true).is_err());
        assert_ne!(workspace.session_id, id);
        assert!(workspace.title.is_empty());
        assert!(workspace.restored_global_note.is_empty());
        assert_eq!(workspace.revision, 0);
    }

    #[test]
    fn derived_image_goes_to_its_series() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let archived = archived_series(&mut workspace);
        let archived_source = workspace.store.session_directory(archived).join("source");
        let current_source = workspace.session_directory().join("source");
        let before_current = std::fs::read_dir(&current_source).map(|d| d.count()).unwrap_or(0);
        let before_archived = std::fs::read_dir(&archived_source).unwrap().count();
        let relative = workspace.save_derived_image_in(archived, &RgbaImage::filled(4, 4, [7, 7, 7, 255])).unwrap();
        assert_eq!(std::fs::read_dir(&archived_source).unwrap().count(), before_archived + 1);
        assert!(workspace.resolve_in(archived, &relative).unwrap().is_file());
        assert_eq!(std::fs::read_dir(&current_source).map(|d| d.count()).unwrap_or(0), before_current);
    }

    #[test]
    fn resolve_in_rejects_escape() {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, _) = saved_workspace(dir.path());
        let archived = archived_series(&mut workspace);
        assert!(workspace.resolve_in(archived, "..\\x.png").is_err());
    }
}
