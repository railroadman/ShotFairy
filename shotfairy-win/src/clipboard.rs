//! `WindowsClipboardService` over the raw Win32 clipboard. Every write first verifies the
//! expected sequence number while the clipboard is open, so another app's data is never replaced.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW, GetClipboardSequenceNumber,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

use crate::error::last_error;
use crate::types::{ClipboardEntry, ClipboardSnapshot, ClipboardWriteReceipt};
use crate::{ClipboardService, WinError, WinResult};

const CF_TEXT: u32 = 1;
const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_OEMTEXT: u32 = 7;
const CF_DIB: u32 = 8;
const CF_PALETTE: u32 = 9;
const CF_UNICODETEXT: u32 = 13;
const CF_ENHMETAFILE: u32 = 14;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;
const CF_OWNERDISPLAY: u32 = 0x80;
const CF_DSPBITMAP: u32 = 0x82;
const CF_DSPMETAFILEPICT: u32 = 0x83;
const CF_DSPENHMETAFILE: u32 = 0x8E;

/// WPF `DataFormats` names for the standard formats.
pub fn format_name(format: u32) -> String {
    let known = match format {
        CF_TEXT => "Text",
        CF_BITMAP => "Bitmap",
        CF_METAFILEPICT => "MetaFilePict",
        4 => "SymbolicLink",
        5 => "DataInterchangeFormat",
        6 => "TaggedImageFileFormat",
        CF_OEMTEXT => "OEMText",
        CF_DIB => "DeviceIndependentBitmap",
        CF_PALETTE => "Palette",
        10 => "PenData",
        11 => "RiffAudio",
        12 => "WaveAudio",
        CF_UNICODETEXT => "UnicodeText",
        CF_ENHMETAFILE => "EnhancedMetafile",
        CF_HDROP => "FileDrop",
        16 => "Locale",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClipboardFormatNameW(format, buffer.as_mut_ptr(), buffer.len() as i32) };
    if length > 0 {
        String::from_utf16_lossy(&buffer[..length as usize])
    } else {
        format!("Format{format}")
    }
}

fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

pub fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Clipboard opened by this thread; closed on drop.
struct OpenClipboardGuard;

impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn copy_global(handle: HANDLE) -> Option<Vec<u8>> {
    unsafe {
        let size = GlobalSize(handle);
        let pointer = GlobalLock(handle) as *const u8;
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer, size).to_vec();
        GlobalUnlock(handle);
        Some(bytes)
    }
}

fn alloc_global(bytes: &[u8]) -> WinResult<HANDLE> {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if handle.is_null() {
            return Err(last_error("GlobalAlloc failed."));
        }
        let pointer = GlobalLock(handle) as *mut u8;
        if pointer.is_null() {
            GlobalFree(handle);
            return Err(last_error("GlobalLock failed."));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        GlobalUnlock(handle);
        Ok(handle)
    }
}

/// Formats placed on the clipboard in one write.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClipboardData {
    pub entries: Vec<(u32, Vec<u8>)>,
}

impl ClipboardData {
    pub fn png_only(png: Vec<u8>) -> Self {
        Self { entries: vec![(register_format("PNG"), png)] }
    }

    /// `CreatePngDataObject`: PNG + CF_DIB (CF_BITMAP is synthesized by Windows).
    pub fn png(png: Vec<u8>) -> WinResult<Self> {
        let dib = create_dib(&png)?;
        let mut data = Self::png_only(png);
        data.entries.push((CF_DIB, dib));
        Ok(data)
    }

    pub fn text(text: &str) -> Self {
        Self { entries: vec![(CF_UNICODETEXT, unicode_text(text))] }
    }

    /// `CreatePackageDataObject`
    pub fn package(png_paths: &[PathBuf], text: &str) -> WinResult<Self> {
        if png_paths.is_empty() {
            return Err(WinError::InvalidOperation("A clipboard package needs at least one PNG path. (Parameter 'pngPaths')".into()));
        }
        let mut data = if png_paths.len() == 1 { Self::png(std::fs::read(&png_paths[0])?)? } else { Self::default() };
        data.entries.push((CF_HDROP, drop_files(png_paths)));
        if !text.is_empty() {
            data.entries.push((CF_UNICODETEXT, unicode_text(text)));
        }
        Ok(data)
    }
}

pub fn unicode_text(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// `DROPFILES` header followed by the NUL-separated wide paths and a final NUL.
pub fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&20u32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&1i32.to_le_bytes());
    for path in paths {
        bytes.extend(path.to_string_lossy().encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// `CreateDib`: 40-byte BITMAPINFOHEADER, 32bpp BGRA, bottom-up rows.
pub fn create_dib(png_bytes: &[u8]) -> WinResult<Vec<u8>> {
    let (width, height, bgra) = decode_png_bgra(png_bytes)?;
    let stride = width as usize * 4;
    let mut bytes = Vec::with_capacity(40 + bgra.len());
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&(width as i32).to_le_bytes());
    bytes.extend_from_slice(&(height as i32).to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for row in (0..height as usize).rev() {
        bytes.extend_from_slice(&bgra[row * stride..(row + 1) * stride]);
    }
    Ok(bytes)
}

/// Decodes any PNG to straight-alpha BGRA8.
pub fn decode_png_bgra(png_bytes: &[u8]) -> WinResult<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(png_bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|error| WinError::Image(error.to_string()))?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buffer).map_err(|error| WinError::Image(error.to_string()))?;
    let pixels = &buffer[..frame.buffer_size()];
    let count = frame.width as usize * frame.height as usize;
    let mut bgra = Vec::with_capacity(count * 4);
    match frame.color_type {
        png::ColorType::Rgba => pixels.chunks_exact(4).for_each(|p| bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]])),
        png::ColorType::Rgb => pixels.chunks_exact(3).for_each(|p| bgra.extend_from_slice(&[p[2], p[1], p[0], 255])),
        png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).for_each(|p| bgra.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
        png::ColorType::Grayscale => pixels.iter().for_each(|&g| bgra.extend_from_slice(&[g, g, g, 255])),
        png::ColorType::Indexed => return Err(WinError::Image("Indexed PNG was not expanded.".into())),
    }
    Ok((frame.width, frame.height, bgra))
}

pub struct WindowsClipboardService {
    retry_count: u32,
    lock: Mutex<()>,
}

impl Default for WindowsClipboardService {
    fn default() -> Self {
        Self::new(5)
    }
}

impl WindowsClipboardService {
    pub fn new(retry_count: u32) -> Self {
        assert!(retry_count >= 1, "retryCount must be at least 1");
        Self { retry_count, lock: Mutex::new(()) }
    }

    fn open(&self) -> WinResult<OpenClipboardGuard> {
        let mut attempt = 0;
        loop {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(OpenClipboardGuard);
            }
            attempt += 1;
            if attempt >= self.retry_count {
                return Err(last_error("OpenClipboard Failed"));
            }
            std::thread::sleep(Duration::from_millis(20 * attempt as u64));
        }
    }

    /// Opens, re-checks `expected_sequence` (if any), replaces the content and returns the new receipt.
    fn write(&self, data: &ClipboardData, expected_sequence: Option<u32>) -> WinResult<ClipboardWriteReceipt> {
        let _serial = self.lock.lock().unwrap_or_else(|poison| poison.into_inner());
        {
            let _open = self.open()?;
            if expected_sequence.is_some_and(|expected| sequence_number() != expected) {
                return Err(WinError::ClipboardChanged);
            }
            unsafe {
                if EmptyClipboard() == 0 {
                    return Err(last_error("EmptyClipboard failed."));
                }
                for (format, bytes) in &data.entries {
                    let handle = alloc_global(bytes)?;
                    if SetClipboardData(*format, handle).is_null() {
                        GlobalFree(handle);
                        return Err(last_error("SetClipboardData failed."));
                    }
                }
            }
        }
        Ok(ClipboardWriteReceipt { sequence_number: sequence_number() })
    }

    fn capture_once(&self) -> WinResult<ClipboardSnapshot> {
        let _open = self.open()?;
        let mut entries = Vec::new();
        let mut is_complete = true;
        let mut formats = Vec::new();
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            formats.push(format);
        }
        let has = |wanted: u32| formats.contains(&wanted);
        for &format in &formats {
            let synthesized = match format {
                CF_TEXT | CF_OEMTEXT => has(CF_UNICODETEXT),
                CF_BITMAP | CF_DIBV5 => has(CF_DIB),
                CF_PALETTE => has(CF_DIB) || has(CF_DIBV5),
                _ => false,
            };
            if synthesized {
                continue;
            }
            if matches!(format, CF_BITMAP | CF_METAFILEPICT | CF_PALETTE | CF_ENHMETAFILE | CF_OWNERDISPLAY | CF_DSPBITMAP | CF_DSPMETAFILEPICT | CF_DSPENHMETAFILE) {
                is_complete = false;
                continue;
            }
            let handle = unsafe { GetClipboardData(format) };
            match (!handle.is_null()).then(|| copy_global(handle)).flatten() {
                Some(data) => entries.push(ClipboardEntry { format, name: format_name(format), data }),
                None => is_complete = false,
            }
        }
        Ok(ClipboardSnapshot { sequence_number: sequence_number(), entries, is_complete })
    }
}

impl ClipboardService for WindowsClipboardService {
    fn capture(&self) -> WinResult<ClipboardSnapshot> {
        let _serial = self.lock.lock().unwrap_or_else(|poison| poison.into_inner());
        for _ in 0..self.retry_count {
            let before = sequence_number();
            let snapshot = self.capture_once()?;
            if snapshot.sequence_number == before {
                return Ok(snapshot);
            }
        }
        Err(WinError::ClipboardChanged)
    }

    fn set_package_guarded(&self, png_paths: &[PathBuf], text: &str, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt> {
        self.write(&ClipboardData::package(png_paths, text)?, Some(expected_sequence))
    }

    fn set_png_only_guarded(&self, png_path: &Path, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt> {
        self.write(&ClipboardData::png_only(std::fs::read(png_path)?), Some(expected_sequence))
    }

    fn set_png_guarded(&self, png_path: &Path, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt> {
        self.write(&ClipboardData::png(std::fs::read(png_path)?)?, Some(expected_sequence))
    }

    fn set_text_guarded(&self, text: &str, expected_sequence: u32) -> WinResult<ClipboardWriteReceipt> {
        self.write(&ClipboardData::text(text), Some(expected_sequence))
    }

    fn is_current(&self, receipt: ClipboardWriteReceipt) -> bool {
        sequence_number() == receipt.sequence_number
    }

    fn restore_if_current(&self, snapshot: &ClipboardSnapshot, receipt: ClipboardWriteReceipt) -> WinResult<bool> {
        if !snapshot.is_complete || sequence_number() != receipt.sequence_number {
            return Ok(false);
        }
        let data = ClipboardData { entries: snapshot.entries.iter().map(|entry| (entry.format, entry.data.clone())).collect() };
        self.write(&data, Some(receipt.sequence_number))?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_is_bottom_up_bgra() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 1, 2);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        }
        let dib = create_dib(&png_bytes).unwrap();
        assert_eq!(dib.len(), 48);
        assert_eq!(&dib[0..4], &40u32.to_le_bytes());
        assert_eq!(&dib[40..48], &[7, 6, 5, 8, 3, 2, 1, 4]);
    }

    #[test]
    fn drop_files_layout() {
        let bytes = drop_files(&[PathBuf::from("C:\\a.png")]);
        assert_eq!(&bytes[0..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1i32.to_le_bytes());
        assert_eq!(bytes.len(), 20 + ("C:\\a.png".len() + 1) * 2 + 2);
    }
}
