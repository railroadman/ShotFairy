#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! `Program.Main` + `App.OnStartup`: single instance, launch options, legacy data carry-over,
//! settings, then the strip (`EdgeStackWindow`) as the root eframe viewport.

use std::time::Duration;

use eframe::egui;
use shotfairy_app::strip::{icon_path, AppEvent, StripApp};
use shotfairy_app::workspace::SessionWorkspace;
use shotfairy_app::{i18n, trace};
use shotfairy_infra::paths::{self, LaunchOptions};
use shotfairy_infra::settings::HotkeySettings;
use shotfairy_win::instance::{request_show, start_activation_listener, SingleInstance};

fn window_icon() -> Option<egui::IconData> {
    let bytes = std::fs::read(icon_path()?).ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Ico).ok()?.to_rgba8();
    Some(egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = LaunchOptions::parse(&args);
    if options.data_directory.is_none() {
        paths::carry_over_legacy_data();
    }
    trace::init(&options);
    trace::write("App.OnStartup entered");

    let Some(_instance) = SingleInstance::acquire() else {
        let shown = request_show(Duration::from_secs(2));
        trace::write(if shown { "Second instance requested SHOW" } else { "Second instance could not reach primary activation listener" });
        return;
    };

    // The Run value is shared with an installed original; a development build leaves it alone.
    if !cfg!(debug_assertions) {
        shotfairy_win::startup::carry_over_legacy_value();
        shotfairy_win::startup::rewrite_path_if_stale();
    }

    let data_root = match (&options.data_directory, options.demo) {
        (Some(directory), _) => directory.clone(),
        (None, true) => trace::data_root(&options),
        (None, false) => paths::local_root(),
    };
    let settings_path = data_root.join("settings.json");
    let first_launch = !settings_path.exists();
    let mut settings = HotkeySettings::load_and_migrate(&settings_path);
    // The first launch follows the Windows display language.
    if first_launch {
        if let Some(language) = shotfairy_win::language::ui_language() {
            settings.language = language.to_owned();
            let _ = settings.save(&settings_path);
        }
    }
    i18n::set_current(&settings.language);
    let workspace = match SessionWorkspace::new(&data_root) {
        Ok(mut workspace) => {
            workspace.accent = shotfairy_app::theme::render_accent(&settings.accent_id);
            workspace
        }
        Err(error) => {
            trace::write(&format!("Fatal startup exception: {error}"));
            return;
        }
    };

    let (sender, receiver) = std::sync::mpsc::channel::<AppEvent>();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(i18n::text("ShotFairy — Лента снимков"))
        .with_inner_size([settings.stack_width.max(244.0) as f32, 560.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_active(false)
        .with_taskbar(true)
        .with_app_id("ShotFairy.Desktop");
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let native = eframe::NativeOptions { viewport, centered: false, ..Default::default() };

    trace::write("Constructing EdgeStackWindow");
    let result = eframe::run_native(
        "ShotFairy",
        native,
        Box::new(move |cc| {
            let activation = sender.clone();
            let repaint = cc.egui_ctx.clone();
            start_activation_listener(move || {
                let _ = activation.send(AppEvent::Activate);
                repaint.request_repaint();
            });
            Ok(Box::new(StripApp::new(cc, settings, settings_path, workspace, (sender, receiver))))
        }),
    );
    if let Err(error) = result {
        trace::write(&format!("Fatal startup exception: {error}"));
    }
}
