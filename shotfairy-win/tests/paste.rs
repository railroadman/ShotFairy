use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use shotfairy_core::hotkeys::HotkeyGesture;
use shotfairy_win::completion::PasteCompletionService;
use shotfairy_win::coordinator::{PasteAcceptanceObserver, PasteCoordinator, UnobservableAcceptanceObserver};
use shotfairy_win::types::*;
use shotfairy_win::{CancelToken, ClipboardService, ForegroundTargetService, InputInjector, WinError, WinResult};
use uuid::Uuid;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.lock().unwrap().push(entry);
    }
    fn entries(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Clone)]
struct FakeClipboard {
    sequence: Arc<AtomicU32>,
    log: Log,
}

impl FakeClipboard {
    fn bump(&self, expected: u32, entry: String) -> WinResult<ClipboardWriteReceipt> {
        if self.sequence.load(Ordering::SeqCst) != expected {
            return Err(WinError::ClipboardChanged);
        }
        self.log.push(entry);
        Ok(ClipboardWriteReceipt { sequence_number: self.sequence.fetch_add(1, Ordering::SeqCst) + 1 })
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

impl ClipboardService for FakeClipboard {
    fn capture(&self) -> WinResult<ClipboardSnapshot> {
        Ok(ClipboardSnapshot { sequence_number: self.sequence.load(Ordering::SeqCst), entries: vec![], is_complete: true })
    }
    fn set_package_guarded(&self, png_paths: &[PathBuf], text: &str, expected: u32) -> WinResult<ClipboardWriteReceipt> {
        self.bump(expected, format!("package {} {text}", png_paths.len()))
    }
    fn set_png_only_guarded(&self, png_path: &Path, expected: u32) -> WinResult<ClipboardWriteReceipt> {
        self.bump(expected, format!("pngonly {}", file_name(png_path)))
    }
    fn set_png_guarded(&self, png_path: &Path, expected: u32) -> WinResult<ClipboardWriteReceipt> {
        self.bump(expected, format!("png {}", file_name(png_path)))
    }
    fn set_text_guarded(&self, text: &str, expected: u32) -> WinResult<ClipboardWriteReceipt> {
        self.bump(expected, format!("text {text}"))
    }
    fn is_current(&self, receipt: ClipboardWriteReceipt) -> bool {
        self.sequence.load(Ordering::SeqCst) == receipt.sequence_number
    }
    fn restore_if_current(&self, _snapshot: &ClipboardSnapshot, _receipt: ClipboardWriteReceipt) -> WinResult<bool> {
        Ok(false)
    }
}

#[derive(Clone)]
struct FakeForeground {
    target: Arc<Mutex<TargetSnapshot>>,
}

impl ForegroundTargetService for FakeForeground {
    fn capture(&self) -> TargetSnapshot {
        self.target.lock().unwrap().clone()
    }
}

#[derive(Clone)]
struct FakeInput {
    log: Log,
}

impl InputInjector for FakeInput {
    fn send_guarded(&self, gesture: HotkeyGesture, guard: &mut dyn FnMut(&CancelToken) -> bool, cancel: &CancelToken) -> WinResult<bool> {
        if !guard(cancel) {
            return Ok(false);
        }
        self.log.push(format!("send {}:{}", gesture.modifiers.0, gesture.virtual_key));
        Ok(true)
    }
}

struct AcceptAll;

impl PasteAcceptanceObserver for AcceptAll {
    fn wait_for_package(&self, _: &TargetSnapshot, _: &TargetProfile, _: &CancelToken) -> WinResult<PackageAcceptanceOutcome> {
        Ok(PackageAcceptanceOutcome { images: AcceptanceOutcome::Accepted, text: AcceptanceOutcome::Accepted })
    }
    fn wait_for_image(&self, _: &TargetSnapshot, _: usize, _: &TargetProfile, _: &CancelToken) -> WinResult<AcceptanceOutcome> {
        Ok(AcceptanceOutcome::Accepted)
    }
    fn wait_for_text(&self, _: &TargetSnapshot, _: &TargetProfile, cancel: &CancelToken) -> WinResult<AcceptanceOutcome> {
        // Never confirms the text: the timeout must turn this into AcceptanceTimedOut.
        loop {
            cancel.sleep(Duration::from_millis(5))?;
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Vec<PathBuf>,
    clipboard: FakeClipboard,
    foreground: FakeForeground,
    input: FakeInput,
    log: Log,
}

fn fixture(process_name: &str, images: usize) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..images)
        .map(|index| {
            let path = dir.path().join(format!("{:02}-{}.png", index + 1, (b'A' + index as u8) as char));
            std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
            path
        })
        .collect();
    let log = Log::default();
    Fixture {
        _dir: dir,
        paths,
        clipboard: FakeClipboard { sequence: Arc::new(AtomicU32::new(10)), log: log.clone() },
        foreground: FakeForeground {
            target: Arc::new(Mutex::new(TargetSnapshot {
                window_handle: 1,
                focused_control_handle: 2,
                process_id: 3,
                process_name: process_name.into(),
                window_title: "t".into(),
            })),
        },
        input: FakeInput { log: log.clone() },
        log,
    }
}

fn fast(profile: &TargetProfile) -> TargetProfile {
    TargetProfile { acceptance_timeout: Duration::from_millis(50), unobservable_settlement_delay: Duration::from_millis(1), ..profile.clone() }
}

#[test]
fn staged_paste_without_observation_is_unverified_and_never_resumable() {
    let f = fixture("ChatGPT", 2);
    let coordinator = PasteCoordinator::new(f.clipboard.clone(), f.foreground.clone(), f.input.clone(), UnobservableAcceptanceObserver::new(f.foreground.clone()));
    let package = PreparedPastePackage { export_id: Uuid::new_v4(), image_paths: f.paths.clone(), prompt_text: "Capture A.".into() };
    let result = coordinator.paste(&package, &fast(&profiles::CODEX_DESKTOP), None, None, &CancelToken::new());
    assert_eq!(result.status, PasteStatus::CompletedUnverified, "{}", result.message);
    assert_eq!((result.images_dispatched, result.images_confirmed, result.text_dispatched), (2, 0, true));
    assert!(result.safe_resume_token.is_none());
    assert_eq!(f.log.entries(), ["png 01-A.png", "send 2:86", "png 02-B.png", "send 2:86", "text Capture A.", "send 2:86"]);
}

#[test]
fn wrong_process_is_a_target_mismatch() {
    let f = fixture("notepad", 1);
    let coordinator = PasteCoordinator::new(f.clipboard.clone(), f.foreground.clone(), f.input.clone(), AcceptAll);
    let package = PreparedPastePackage { export_id: Uuid::new_v4(), image_paths: f.paths.clone(), prompt_text: String::new() };
    let result = coordinator.paste(&package, &profiles::CODEX_DESKTOP, None, None, &CancelToken::new());
    assert_eq!(result.status, PasteStatus::TargetMismatch);
    assert_eq!(result.message, "Активное окно не соответствует выбранному профилю.");
}

#[test]
fn text_timeout_keeps_resume_token_for_confirmed_images() {
    let f = fixture("WindowsTerminal", 2);
    let coordinator = PasteCoordinator::new(f.clipboard.clone(), f.foreground.clone(), f.input.clone(), AcceptAll);
    let export_id = Uuid::new_v4();
    let package = PreparedPastePackage { export_id, image_paths: f.paths.clone(), prompt_text: "x".into() };
    let result = coordinator.paste(&package, &fast(&profiles::CLAUDE_CODE_WINDOWS_TERMINAL), None, None, &CancelToken::new());
    assert_eq!(result.status, PasteStatus::AcceptanceTimedOut);
    assert_eq!(result.safe_resume_token, Some(PasteResumeToken { export_id, confirmed_image_count: 2, text_confirmed: false }));
    assert!(f.log.entries().contains(&"send 6:86".to_owned()), "text uses Ctrl+Shift+V in the terminal");

    let bad_resume = PasteResumeToken { export_id: Uuid::new_v4(), confirmed_image_count: 1, text_confirmed: false };
    let invalid = coordinator.paste(&package, &profiles::CLAUDE_CODE_WINDOWS_TERMINAL, Some(&bad_resume), None, &CancelToken::new());
    assert_eq!(invalid.status, PasteStatus::InvalidPackage);
}

#[test]
fn clipboard_changed_by_another_app_stops_without_overwrite() {
    let f = fixture("ChatGPT", 1);
    let coordinator = PasteCoordinator::new(f.clipboard.clone(), f.foreground.clone(), f.input.clone(), AcceptAll);
    let package = PreparedPastePackage { export_id: Uuid::new_v4(), image_paths: f.paths.clone(), prompt_text: String::new() };
    let progress = |progress: PasteProgress| {
        if progress.phase == PastePhase::PreparingClipboard {
            f.clipboard.sequence.fetch_add(100, Ordering::SeqCst);
        }
    };
    let result = coordinator.paste(&package, &profiles::CODEX_DESKTOP, None, Some(&progress), &CancelToken::new());
    assert_eq!(result.status, PasteStatus::ClipboardChanged);
    assert!(f.log.entries().is_empty());
}

fn intent(gesture: HotkeyGesture, sequence: u32, intercepted: bool) -> PasteIntentObserved {
    PasteIntentObserved {
        gesture,
        foreground_window_handle: 1,
        foreground_process_id: 3,
        clipboard_sequence_number: sequence,
        observed_at_utc: Utc::now(),
        is_intercepted: intercepted,
    }
}

fn completion(f: &Fixture) -> PasteCompletionService<FakeClipboard, FakeForeground, FakeInput> {
    let zero = Some(Duration::ZERO);
    PasteCompletionService::with_delays(f.clipboard.clone(), f.foreground.clone(), f.input.clone(), zero, zero, zero)
}

#[test]
fn codex_completion_adds_text_after_physical_ctrl_v() {
    let f = fixture("ChatGPT", 1);
    let service = completion(&f);
    let owned = ClipboardWriteReceipt { sequence_number: 10 };
    let result = service.complete(&intent(HotkeyGesture::CTRL_V, 10, false), owned, "prompt", &CancelToken::new());
    assert_eq!(result.status, CodexPasteCompletionStatus::CompletedUnverified, "{}", result.message);
    assert_eq!(result.text_clipboard_receipt, Some(ClipboardWriteReceipt { sequence_number: 11 }));
    assert_eq!(f.log.entries(), ["text prompt", "send 2:86"]);

    let stale = service.complete(&intent(HotkeyGesture::CTRL_V, 9, false), owned, "prompt", &CancelToken::new());
    assert_eq!(stale.status, CodexPasteCompletionStatus::StaleIntent);
    let alt = service.complete(&intent(HotkeyGesture::ALT_V, 10, false), owned, "prompt", &CancelToken::new());
    assert_eq!(alt.status, CodexPasteCompletionStatus::NotApplicable);
}

#[test]
fn claude_sequential_completion_pastes_each_image_then_text() {
    let f = fixture("WindowsTerminal", 2);
    let service = completion(&f);
    let owned = ClipboardWriteReceipt { sequence_number: 10 };
    let result = service.complete_claude(&intent(HotkeyGesture::ALT_V, 10, true), owned, &f.paths, "go", &CancelToken::new());
    assert_eq!(result.status, CodexPasteCompletionStatus::CompletedUnverified, "{}", result.message);
    assert_eq!(f.log.entries(), ["png 01-A.png", "send 1:86", "png 02-B.png", "send 1:86", "text go", "send 2:86"]);

    let not_intercepted = service.complete_claude(&intent(HotkeyGesture::ALT_V, 13, false), owned, &f.paths, "go", &CancelToken::new());
    assert_eq!(not_intercepted.status, CodexPasteCompletionStatus::NotApplicable);
}

#[test]
fn sequential_completion_reports_focus_loss_between_images() {
    let f = fixture("Claude", 2);
    let foreground = f.foreground.clone();
    let input = FakeInput { log: f.log.clone() };
    // Focus moves away right after the first image paste.
    let moving = MovingInput { inner: input, foreground };
    let zero = Some(Duration::ZERO);
    let service_moving = PasteCompletionService::with_delays(f.clipboard.clone(), f.foreground.clone(), moving, zero, zero, zero);
    let result = service_moving.complete_sequential(
        &intent(HotkeyGesture::CTRL_V, 10, true),
        ClipboardWriteReceipt { sequence_number: 10 },
        &f.paths,
        "go",
        &CancelToken::new(),
    );
    assert_eq!(result.status, CodexPasteCompletionStatus::TargetLost);
    assert_eq!(result.images_dispatched, 1);
    assert!(result.message.starts_with("Focus changed after image 1 paste (expected window=1 focus=2 process=Claude, now window=9"));
}

struct MovingInput {
    inner: FakeInput,
    foreground: FakeForeground,
}

impl InputInjector for MovingInput {
    fn send_guarded(&self, gesture: HotkeyGesture, guard: &mut dyn FnMut(&CancelToken) -> bool, cancel: &CancelToken) -> WinResult<bool> {
        let sent = self.inner.send_guarded(gesture, guard, cancel)?;
        self.foreground.target.lock().unwrap().window_handle = 9;
        Ok(sent)
    }
}
