//! MP3 playback for `UiSoundService`: every sound is decoded once (symphonia) and replayed as an
//! in-memory WAV through `PlaySoundW`, on a thread of its own. No DirectShow/MCI, so no third-party
//! codecs (e.g. LAV Audio Decoder with its tray icon) are loaded into the process.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

/// Interleaved 16-bit PCM.
struct Pcm {
    samples: Vec<i16>,
    rate: u32,
    channels: u16,
}

fn decode(path: &Path) -> Option<Pcm> {
    let stream = MediaSourceStream::new(Box::new(File::open(path).ok()?), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let probed = symphonia::default::get_probe().format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default()).ok()?;
    let mut format = probed.format;
    let track = format.default_track()?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).ok()?;
    let mut pcm = Pcm { samples: Vec::new(), rate: 0, channels: 0 };
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        pcm.rate = spec.rate;
        pcm.channels = spec.channels.count() as u16;
        let mut buffer = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        pcm.samples.extend_from_slice(buffer.samples());
    }
    (!pcm.samples.is_empty() && pcm.rate > 0 && pcm.channels > 0).then_some(pcm)
}

/// A RIFF/WAVE image of `pcm` with every sample scaled by `amplitude`.
fn wave(pcm: &Pcm, amplitude: f64) -> Vec<u8> {
    let data = (pcm.samples.len() * 2) as u32;
    let block = pcm.channels as u32 * 2;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&pcm.channels.to_le_bytes());
    bytes.extend_from_slice(&pcm.rate.to_le_bytes());
    bytes.extend_from_slice(&(pcm.rate * block).to_le_bytes());
    bytes.extend_from_slice(&(block as u16).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    let amplitude = amplitude.clamp(0.0, 1.0);
    for sample in &pcm.samples {
        bytes.extend_from_slice(&((*sample as f64 * amplitude).round() as i16).to_le_bytes());
    }
    bytes
}

pub struct SoundPlayer {
    requests: Sender<(usize, f64)>,
}

impl SoundPlayer {
    /// Decodes `files` (index = sound id). A file that does not decode stays silent.
    pub fn start(files: Vec<PathBuf>) -> Self {
        let (requests, receiver) = channel::<(usize, f64)>();
        let _ = std::thread::Builder::new().name("ShotFairy sounds".into()).spawn(move || {
            let sounds: Vec<Option<Pcm>> = files.iter().map(|path| decode(path)).collect();
            // `PlaySoundW` reads the image while it plays, so it lives here until the next sound.
            let mut playing: Vec<u8> = Vec::new();
            while let Ok((index, amplitude)) = receiver.recv() {
                let Some(Some(pcm)) = sounds.get(index) else { continue };
                unsafe {
                    PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
                }
                playing = wave(pcm, amplitude);
                unsafe {
                    PlaySoundW(playing.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
                }
            }
            unsafe {
                PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
            }
            drop(playing);
        });
        Self { requests }
    }

    /// `amplitude` is linear, 0..1 (WPF `MediaPlayer.Volume`).
    pub fn play(&self, index: usize, amplitude: f64) {
        let _ = self.requests.send((index, amplitude));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_bundled_sounds() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../shotfairy-app/assets/audio");
        for name in ["shutter-1-039s.mp3", "click-tiny-005s.mp3", "notify-soft-040.mp3"] {
            let pcm = decode(&dir.join(name)).unwrap_or_else(|| panic!("{name} did not decode"));
            let image = wave(&pcm, 0.5);
            assert_eq!(&image[..4], b"RIFF");
            assert_eq!(image.len(), 44 + pcm.samples.len() * 2);
        }
    }
}
