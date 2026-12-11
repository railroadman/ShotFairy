//! Hotkey gestures and choices (ShotFairy.Windows `HotkeyGesture`/`HotkeyModifiers`,
//! ShotFairy.App `HotkeyChoice`, `HotkeySettings.Choices/Find`, `HotkeyRules`).

use serde::{Deserialize, Serialize};

/// `RegisterHotKey` modifier flags (same values as WPF `ModifierKeys` for the low four bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HotkeyModifiers(pub u32);

impl HotkeyModifiers {
    pub const NONE: Self = Self(0);
    pub const ALT: Self = Self(1);
    pub const CONTROL: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    pub const WINDOWS: Self = Self(8);
    pub const NO_REPEAT: Self = Self(0x4000);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for HotkeyModifiers {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

pub const VK_ENTER: u16 = 13;
pub const VK_V: u16 = 0x56;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct HotkeyGesture {
    pub modifiers: HotkeyModifiers,
    pub virtual_key: u16,
}

impl Serialize for HotkeyGesture {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("HotkeyGesture", 3)?;
        state.serialize_field("Modifiers", &self.modifiers)?;
        state.serialize_field("VirtualKey", &self.virtual_key)?;
        state.serialize_field("ContainsEnter", &self.contains_enter())?;
        state.end()
    }
}

impl HotkeyGesture {
    pub const fn new(modifiers: HotkeyModifiers, virtual_key: u16) -> Self {
        Self { modifiers, virtual_key }
    }
    pub const CTRL_V: Self = Self::new(HotkeyModifiers::CONTROL, VK_V);
    pub const CTRL_SHIFT_V: Self = Self::new(HotkeyModifiers(2 | 4), VK_V);
    pub const ALT_V: Self = Self::new(HotkeyModifiers::ALT, VK_V);

    pub const fn contains_enter(&self) -> bool {
        self.virtual_key == VK_ENTER
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyChoice {
    pub id: String,
    pub label: String,
    pub gesture: HotkeyGesture,
}

const NR: u32 = 0x4000;

const PRESETS: [(&str, &str, u32, u16); 7] = [
    ("ctrl-alt-s", "Ctrl + Alt + S", 3, 83),
    ("ctrl-shift-s", "Ctrl + Shift + S", 6, 83),
    ("alt-s", "Alt + S", 1, 83),
    ("print-screen", "Print Screen", 0, 44),
    ("ctrl-alt-v", "Ctrl + Alt + V", 3, 86),
    ("ctrl-shift-v", "Ctrl + Shift + V", 6, 86),
    ("alt-v", "Alt + V", 1, 86),
];

pub const DEFAULT_CAPTURE_ID: &str = "ctrl-alt-s";
pub const DEFAULT_PASTE_ID: &str = "ctrl-alt-v";
pub const DEFAULT_FULLSCREEN_SAVE_ID: &str = "custom:7:83";
pub const DEFAULT_NEW_SERIES_ID: &str = "custom:6:78";

/// `HotkeySettings.Choices` in display order.
pub fn choices() -> Vec<HotkeyChoice> {
    PRESETS
        .iter()
        .map(|(id, label, mods, vk)| HotkeyChoice {
            id: (*id).to_owned(),
            label: (*label).to_owned(),
            gesture: HotkeyGesture::new(HotkeyModifiers(mods | NR), *vk),
        })
        .collect()
}

/// Choices offered for the paste shortcut (everything but Print Screen).
pub fn paste_choices() -> Vec<HotkeyChoice> {
    choices().into_iter().filter(|choice| choice.id != "print-screen").collect()
}

/// `HotkeySettings.Find(id, fallbackId)`.
pub fn find(id: &str, fallback_id: &str) -> HotkeyChoice {
    resolve(id).or_else(|| resolve(fallback_id)).unwrap_or_else(|| choices().remove(0))
}

fn resolve(id: &str) -> Option<HotkeyChoice> {
    if let Some(choice) = choices().into_iter().find(|choice| choice.id == id) {
        return Some(choice);
    }
    let (modifiers, virtual_key) = try_parse_custom(id)?;
    let mods = HotkeyModifiers(modifiers);
    let mut label = String::new();
    if mods.contains(HotkeyModifiers::CONTROL) {
        label.push_str("Ctrl + ");
    }
    if mods.contains(HotkeyModifiers::ALT) {
        label.push_str("Alt + ");
    }
    if mods.contains(HotkeyModifiers::SHIFT) {
        label.push_str("Shift + ");
    }
    if mods.contains(HotkeyModifiers::WINDOWS) {
        label.push_str("Win + ");
    }
    label.push_str(&match virtual_key {
        44 => "Print Screen".to_owned(),
        19 => "Pause / Break".to_owned(),
        _ => key_name(virtual_key),
    });
    Some(HotkeyChoice { id: id.to_owned(), label, gesture: HotkeyGesture::new(mods | HotkeyModifiers::NO_REPEAT, virtual_key) })
}

pub fn custom_id(modifiers: u32, virtual_key: u16) -> String {
    format!("custom:{modifiers}:{virtual_key}")
}

/// `HotkeyRules.IsShortcutOnItsOwn`: Pause and Print Screen work without modifiers.
pub fn is_shortcut_on_its_own(virtual_key: u16) -> bool {
    matches!(virtual_key, 19 | 44)
}

pub fn is_modifier_key(virtual_key: u16) -> bool {
    matches!(virtual_key, 16 | 17 | 18 | 91 | 92 | 160..=165)
}

/// Parses `custom:{modifiers}:{vk}`.
pub fn try_parse_custom(id: &str) -> Option<(u32, u16)> {
    let parts: Vec<&str> = id.split(':').collect();
    if parts.len() != 3 || parts[0] != "custom" {
        return None;
    }
    let modifiers: u32 = parts[1].parse().ok()?;
    if modifiers & 0xFFFF_FFF0 != 0 {
        return None;
    }
    let key: u32 = parts[2].parse().ok()?;
    if key == 0 || key >= 255 {
        return None;
    }
    let key = key as u16;
    if is_modifier_key(key) || (modifiers == 0 && !is_shortcut_on_its_own(key)) {
        return None;
    }
    Some((modifiers, key))
}

/// Combinations Windows keeps for itself.
pub fn is_system_reserved(modifiers: u32, virtual_key: u16) -> bool {
    let mods = HotkeyModifiers(modifiers);
    if mods.contains(HotkeyModifiers::WINDOWS) {
        return true;
    }
    let ctrl = mods.contains(HotkeyModifiers::CONTROL);
    let alt = mods.contains(HotkeyModifiers::ALT);
    if ctrl && alt && virtual_key == 46 {
        return true;
    }
    if alt && matches!(virtual_key, 9 | 115) {
        return true;
    }
    ctrl && virtual_key == 27
}

fn parse_any(id: Option<&str>) -> Option<(u32, u16)> {
    let id = id?;
    if let Some((_, _, mods, vk)) = PRESETS.iter().find(|(preset, ..)| *preset == id) {
        return Some((*mods, *vk));
    }
    try_parse_custom(id)
}

pub fn same_gesture(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((parse_any(a), parse_any(b)), (Some(x), Some(y)) if x == y)
}

/// First free candidate for a clashing shortcut.
pub fn suggest_free(taken: &[&str]) -> Option<&'static str> {
    ["print-screen", "custom:7:83", "ctrl-shift-s", "alt-s"].into_iter().find(|candidate| {
        parse_any(Some(candidate)).is_some_and(|(mods, vk)| !is_system_reserved(mods, vk))
            && !taken.iter().any(|id| same_gesture(Some(id), Some(candidate)))
    })
}

/// Name of a virtual key as WPF `Key.ToString()` prints it.
pub fn key_name(virtual_key: u16) -> String {
    let name = match virtual_key {
        0x41..=0x5A => return char::from(virtual_key as u8).to_string(),
        0x30..=0x39 => return format!("D{}", virtual_key - 0x30),
        0x60..=0x69 => return format!("NumPad{}", virtual_key - 0x60),
        0x70..=0x87 => return format!("F{}", virtual_key - 0x6F),
        0x03 => "Cancel",
        0x08 => "Back",
        0x09 => "Tab",
        0x0C => "Clear",
        0x0D => "Return",
        0x13 => "Pause",
        0x14 => "Capital",
        0x1B => "Escape",
        0x20 => "Space",
        0x21 => "PageUp",
        0x22 => "Next",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x29 => "Select",
        0x2A => "Print",
        0x2B => "Execute",
        0x2C => "PrintScreen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x2F => "Help",
        0x5D => "Apps",
        0x5F => "Sleep",
        0x6A => "Multiply",
        0x6B => "Add",
        0x6C => "Separator",
        0x6D => "Subtract",
        0x6E => "Decimal",
        0x6F => "Divide",
        0x90 => "NumLock",
        0x91 => "Scroll",
        0xA6 => "BrowserBack",
        0xA7 => "BrowserForward",
        0xA8 => "BrowserRefresh",
        0xA9 => "BrowserStop",
        0xAA => "BrowserSearch",
        0xAB => "BrowserFavorites",
        0xAC => "BrowserHome",
        0xAD => "VolumeMute",
        0xAE => "VolumeDown",
        0xAF => "VolumeUp",
        0xB0 => "MediaNextTrack",
        0xB1 => "MediaPreviousTrack",
        0xB2 => "MediaStop",
        0xB3 => "MediaPlayPause",
        0xB4 => "LaunchMail",
        0xB5 => "SelectMedia",
        0xB6 => "LaunchApplication1",
        0xB7 => "LaunchApplication2",
        0xBA => "Oem1",
        0xBB => "OemPlus",
        0xBC => "OemComma",
        0xBD => "OemMinus",
        0xBE => "OemPeriod",
        0xBF => "OemQuestion",
        0xC0 => "Oem3",
        0xDB => "OemOpenBrackets",
        0xDC => "Oem5",
        0xDD => "Oem6",
        0xDE => "Oem7",
        0xDF => "Oem8",
        0xE2 => "OemBackslash",
        _ => return virtual_key.to_string(),
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_fullscreen_save_is_ctrl_alt_shift_s() {
        let choice = find(DEFAULT_FULLSCREEN_SAVE_ID, DEFAULT_FULLSCREEN_SAVE_ID);
        assert_eq!(choice.label, "Ctrl + Alt + Shift + S");
        assert_eq!(choice.gesture.modifiers.0, 16391);
        assert_eq!(find("ctrl-alt-s", DEFAULT_CAPTURE_ID).gesture.modifiers.0, 16387);
    }

    #[test]
    fn default_new_series_is_ctrl_shift_n() {
        let choice = find(DEFAULT_NEW_SERIES_ID, DEFAULT_NEW_SERIES_ID);
        assert_eq!(choice.label, "Ctrl + Shift + N");
        assert_eq!(choice.gesture.modifiers.0, 16390);
        assert_eq!(choice.gesture.virtual_key, 78);
    }

    #[test]
    fn custom_ids_follow_rules() {
        assert!(try_parse_custom("custom:0:44").is_some());
        assert!(try_parse_custom("custom:0:83").is_none());
        assert!(try_parse_custom("custom:2:17").is_none());
        assert!(try_parse_custom("custom:16:83").is_none());
        assert_eq!(find("nonsense", "also-bad").id, "ctrl-alt-s");
        assert_eq!(suggest_free(&["print-screen"]), Some("custom:7:83"));
        assert!(same_gesture(Some("ctrl-alt-s"), Some("custom:3:83")));
    }
}
