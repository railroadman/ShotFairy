//! `PasteIntentKeyState` and `PasteIntentInterceptionState`: classify physical Ctrl+V / Alt+V
//! from low-level keyboard events and decide whether to swallow the V key.

use std::collections::HashSet;

use shotfairy_core::hotkeys::HotkeyGesture;

const V: u32 = 0x56;

fn is_control(key: u32) -> bool {
    matches!(key, 17 | 162 | 163)
}

fn is_alt(key: u32) -> bool {
    matches!(key, 18 | 164 | 165)
}

fn is_other_modifier(key: u32) -> bool {
    matches!(key, 16 | 91 | 92 | 160 | 161)
}

#[derive(Debug, Default)]
pub struct PasteIntentKeyState {
    control_keys_down: HashSet<u32>,
    alt_keys_down: HashSet<u32>,
    other_modifier_keys_down: HashSet<u32>,
    v_down: bool,
}

impl PasteIntentKeyState {
    pub fn observe(&mut self, virtual_key: u32, is_key_down: bool, is_injected: bool) -> Option<HotkeyGesture> {
        if is_injected {
            return None;
        }
        let set = if is_control(virtual_key) {
            Some(&mut self.control_keys_down)
        } else if is_alt(virtual_key) {
            Some(&mut self.alt_keys_down)
        } else if is_other_modifier(virtual_key) {
            Some(&mut self.other_modifier_keys_down)
        } else {
            None
        };
        if let Some(keys) = set {
            if is_key_down {
                keys.insert(virtual_key);
            } else {
                keys.remove(&virtual_key);
            }
            return None;
        }
        if virtual_key != V {
            return None;
        }
        if !is_key_down {
            self.v_down = false;
            return None;
        }
        if self.v_down {
            return None;
        }
        self.v_down = true;
        let control = !self.control_keys_down.is_empty();
        let alt = !self.alt_keys_down.is_empty();
        if control == alt || !self.other_modifier_keys_down.is_empty() {
            return None;
        }
        Some(if control { HotkeyGesture::CTRL_V } else { HotkeyGesture::ALT_V })
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Default)]
pub struct PasteIntentInterceptionState {
    suppress_physical_v_until_release: bool,
}

impl PasteIntentInterceptionState {
    pub fn should_suppress(&mut self, virtual_key: u32, is_key_down: bool, is_injected: bool, intercept_this_gesture: bool) -> bool {
        if is_injected || virtual_key != V {
            return false;
        }
        if !is_key_down {
            self.suppress_physical_v_until_release = false;
            return false;
        }
        if intercept_this_gesture {
            self.suppress_physical_v_until_release = true;
        }
        self.suppress_physical_v_until_release
    }

    pub fn reset(&mut self) {
        self.suppress_physical_v_until_release = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ctrl_v_and_alt_v_once_per_press() {
        let mut state = PasteIntentKeyState::default();
        assert_eq!(state.observe(162, true, false), None);
        assert_eq!(state.observe(V, true, false), Some(HotkeyGesture::CTRL_V));
        assert_eq!(state.observe(V, true, false), None, "auto-repeat is ignored");
        state.observe(V, false, false);
        state.observe(162, false, false);
        state.observe(164, true, false);
        assert_eq!(state.observe(V, true, false), Some(HotkeyGesture::ALT_V));
        state.observe(V, false, false);
        state.observe(160, true, false);
        assert_eq!(state.observe(V, true, false), None, "Alt+Shift+V is not a paste");
        assert_eq!(state.observe(V, true, true), None);
    }

    #[test]
    fn suppresses_v_until_release() {
        let mut state = PasteIntentInterceptionState::default();
        assert!(state.should_suppress(V, true, false, true));
        assert!(state.should_suppress(V, true, false, false));
        assert!(!state.should_suppress(V, false, false, false));
        assert!(!state.should_suppress(V, true, false, false));
        assert!(!state.should_suppress(V, true, true, true));
    }
}
