//! Hotkeys, read by polling so the game's own input handling is never touched.

use hudhook::windows::Win32::System::Threading::GetCurrentProcessId;
use hudhook::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use hudhook::windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use serde::Deserialize;

const SHIFT: i32 = 0x10;
const CTRL: i32 = 0x11;
const ALT: i32 = 0x12;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub struct Hotkey {
    key: i32,
    shift: bool,
    ctrl: bool,
    alt: bool,
}

impl TryFrom<String> for Hotkey {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let mut hotkey = Self { key: 0, shift: false, ctrl: false, alt: false };
        for part in text.split('+').map(|p| p.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "shift" => hotkey.shift = true,
                "ctrl" => hotkey.ctrl = true,
                "alt" => hotkey.alt = true,
                key if hotkey.key == 0 => {
                    hotkey.key = key_code(key).ok_or_else(|| format!("unknown key \"{text}\""))?
                }
                _ => return Err(format!("more than one key in \"{text}\"")),
            }
        }
        if hotkey.key == 0 { Err(format!("no key in \"{text}\"")) } else { Ok(hotkey) }
    }
}

fn key_code(name: &str) -> Option<i32> {
    if let [c @ (b'a'..=b'z' | b'0'..=b'9')] = name.as_bytes() {
        return Some(c.to_ascii_uppercase() as i32);
    }
    let numbered = |prefix: &str| name.strip_prefix(prefix)?.parse::<i32>().ok();
    if let Some(n) = numbered("f").filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    if let Some(n) = numbered("numpad").filter(|n| (0..=9).contains(n)) {
        return Some(0x60 + n);
    }
    Some(match name {
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "insert" => 0x2D,
        "delete" => 0x2E,
        "=" => 0xBB,
        "-" => 0xBD,
        _ => return None,
    })
}

/// Turns held keys into single presses.
#[derive(Default)]
pub struct Presses {
    held: Vec<bool>,
}

impl Presses {
    /// For each hotkey, whether it went down since the last call.
    pub fn poll(&mut self, focused: bool, hotkeys: &[Hotkey]) -> Vec<bool> {
        // SAFETY: reads keyboard state only. The top bit means the key is down now.
        let down = |key: i32| focused && unsafe { GetAsyncKeyState(key) } < 0;
        self.update(down, hotkeys)
    }

    fn update(&mut self, down: impl Fn(i32) -> bool, hotkeys: &[Hotkey]) -> Vec<bool> {
        let (shift, ctrl, alt) = (down(SHIFT), down(CTRL), down(ALT));
        self.held.resize(hotkeys.len(), false);
        hotkeys
            .iter()
            .zip(&mut self.held)
            .map(|(h, held)| {
                // Only the key itself counts as held. Otherwise letting go of Ctrl first after
                // "Ctrl+=" would look like a press of "=".
                let now = down(h.key);
                let before = std::mem::replace(held, now);
                now && !before && h.shift == shift && h.ctrl == ctrl && h.alt == alt
            })
            .collect()
    }
}

pub fn game_has_focus() -> bool {
    let mut process = 0;
    // SAFETY: plain queries. A missing window leaves `process` at 0, which is never ours.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
        process == GetCurrentProcessId()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_and_modifiers() {
        let parse = |s: &str| Hotkey::try_from(s.to_owned());
        assert_eq!(parse("F6").unwrap().key, 0x75);
        assert_eq!(parse("m").unwrap().key, 0x4D);
        assert_eq!(parse("=").unwrap().key, 0xBB);
        let h = parse("Shift + PageDown").unwrap();
        assert_eq!((h.key, h.shift, h.ctrl), (0x22, true, false));
        assert!(parse("Shift").is_err());
        assert!(parse("F25").is_err());
        assert!(parse("A+B").is_err());
        let h = parse("Ctrl+-").unwrap();
        assert_eq!((h.key, h.ctrl), (0xBD, true));
    }

    #[test]
    fn letting_go_of_ctrl_first_is_not_another_press() {
        let hotkeys = ["=", "Ctrl+="].map(|s| Hotkey::try_from(s.to_owned()).unwrap());
        let mut presses = Presses::default();
        let mut poll = |down: &[i32]| presses.update(|k| down.contains(&k), &hotkeys);
        assert_eq!(poll(&[CTRL]), [false, false]);
        assert_eq!(poll(&[CTRL, 0xBB]), [false, true]);
        assert_eq!(poll(&[CTRL, 0xBB]), [false, false]);
        assert_eq!(poll(&[0xBB]), [false, false]);
        assert_eq!(poll(&[]), [false, false]);
        assert_eq!(poll(&[0xBB]), [true, false]);
    }
}
