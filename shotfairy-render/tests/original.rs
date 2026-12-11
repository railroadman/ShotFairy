//! Compares the export renderer with an export written by the original app, when one exists on
//! this machine (`%LOCALAPPDATA%\ShotFairy\sessions`). Skips otherwise.

use std::path::PathBuf;

use shotfairy_core::models::ShotFairySession;
use shotfairy_render::export::render_capture;
use shotfairy_render::{Accent, RgbaImage};

fn original_session() -> Option<(PathBuf, ShotFairySession)> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ShotFairy").join("sessions");
    for entry in std::fs::read_dir(&root).ok()?.flatten() {
        let path = entry.path().join("session.json");
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(session) = serde_json::from_str::<ShotFairySession>(text.trim_start_matches('\u{feff}')) else { continue };
        if session.captures.iter().any(|c| !c.annotations.is_empty()) {
            return Some((entry.path(), session));
        }
    }
    None
}

#[test]
fn export_matches_original_closely() {
    let Some((dir, session)) = original_session() else {
        eprintln!("skipped: no original session with annotations");
        return;
    };
    let Some(exports) = std::fs::read_dir(dir.join("exports")).ok().and_then(|d| d.flatten().map(|e| e.path()).max()) else {
        eprintln!("skipped: original session has no exports");
        return;
    };
    for (index, capture) in session.captures.iter().enumerate() {
        let label = shotfairy_core::exporting::label_for_index(index);
        let Some(original_path) = std::fs::read_dir(&exports)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(&format!("{:02}-", index + 1)))
        else {
            continue;
        };
        let source = RgbaImage::decode_png(&std::fs::read(dir.join(&capture.source_image_path)).unwrap()).unwrap();
        let ours = RgbaImage::from_pixmap(&render_capture(capture, &label, &source, &Accent::FALLBACK));
        let theirs = RgbaImage::decode_png(&std::fs::read(&original_path).unwrap()).unwrap();
        let out = std::env::temp_dir().join(format!("shotfairy-render-{label}.png"));
        std::fs::write(&out, ours.encode_png().unwrap()).unwrap();
        assert_eq!((ours.width, ours.height), (theirs.width, theirs.height), "size of {label}");
        let differing = ours.data.chunks_exact(4).zip(theirs.data.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 48)).count();
        let share = differing as f64 / (ours.width as f64 * ours.height as f64);
        eprintln!("{label}: {differing} pixels differ noticeably ({:.3}%), ours at {}", share * 100.0, out.display());
        assert!(share < 0.01, "{label} differs in {:.2}% of pixels", share * 100.0);
    }
}
