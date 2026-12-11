//! The Windows display language, used to pick the UI language on the first launch.

use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// The primary language of `GetUserDefaultUILanguage` as a ShotFairy language code, if supported.
pub fn ui_language() -> Option<&'static str> {
    language_code(unsafe { GetUserDefaultUILanguage() })
}

/// Maps a `LANGID` to a language code (`PRIMARYLANGID`, the low 10 bits).
pub fn language_code(langid: u16) -> Option<&'static str> {
    Some(match langid & 0x3FF {
        0x19 => "ru",
        0x09 => "en",
        0x07 => "de",
        0x0A => "es",
        0x0C => "fr",
        0x10 => "it",
        0x15 => "pl",
        0x16 => "pt-BR",
        0x1F => "tr",
        _ => return None,
    })
}
