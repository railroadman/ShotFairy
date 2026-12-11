//! `StartupTrace`: diagnostic lines appended to `startup.log` in the data root.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

use shotfairy_infra::paths::LaunchOptions;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// `StartupTrace.GetDataRoot`
pub fn data_root(options: &LaunchOptions) -> PathBuf {
    match &options.data_directory {
        Some(directory) => directory.clone(),
        None if options.demo => std::env::temp_dir().join("ShotFairy").join(format!("demo-{}", std::process::id())),
        None => shotfairy_infra::paths::local_root().join("sessions"),
    }
}

pub fn init(options: &LaunchOptions) {
    let _ = ROOT.set(data_root(options));
}

pub fn write(message: &str) {
    let Some(root) = ROOT.get() else { return };
    let _ = std::fs::create_dir_all(root);
    let now = chrono::Local::now();
    let ticks = chrono::Timelike::nanosecond(&now) % 1_000_000_000 / 100;
    let stamp = format!("{}.{ticks:07}{}", now.format("%Y-%m-%dT%H:%M:%S"), now.format("%:z"));
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(root.join("startup.log")) {
        let _ = write!(file, "{stamp} {message}\r\n");
    }
}
