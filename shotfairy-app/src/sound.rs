//! `UiSoundService`: shutter, tick and "copied" sounds with `SoundThrottle` and the volume curve.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use shotfairy_infra::settings::HotkeySettings;
use shotfairy_win::sound::SoundPlayer;

use crate::package::{amplitude, SoundThrottle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Capture,
    Tick,
    Copied,
}

const FILES: [(&str, f64); 3] = [("shutter-1-039s.mp3", 0.6), ("click-tiny-005s.mp3", 0.25), ("notify-soft-040.mp3", 0.7)];

pub struct UiSounds {
    player: SoundPlayer,
    throttle: Mutex<SoundThrottle>,
}

/// `Assets\Audio` next to the executable, or the crate's assets while developing.
fn audio_directory() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("Assets").join("Audio")));
    match beside {
        Some(dir) if dir.is_dir() => dir,
        _ => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join("audio"),
    }
}

impl UiSounds {
    /// `UiSoundService.Preload`
    pub fn start() -> Self {
        let dir = audio_directory();
        Self {
            player: SoundPlayer::start(FILES.iter().map(|(name, _)| dir.join(name)).collect()),
            throttle: Mutex::new(SoundThrottle::default()),
        }
    }

    pub fn play(&self, sound: Sound, settings: &HotkeySettings) {
        let mut throttle = self.throttle.lock().unwrap_or_else(|poison| poison.into_inner());
        let now = Instant::now();
        let index = match sound {
            Sound::Capture => {
                throttle.capture(now);
                0
            }
            Sound::Tick => {
                if !settings.play_sounds || !throttle.allow_tick(now) {
                    return;
                }
                1
            }
            Sound::Copied => 2,
        };
        if settings.play_sounds {
            self.player.play(index, amplitude(settings.sound_volume, FILES[index].1));
        }
    }
}
