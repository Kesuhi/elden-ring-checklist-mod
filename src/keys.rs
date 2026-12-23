//! Hotkeys, read by polling so the game's own input handling is never touched.

use hudhook::windows::Win32::System::Threading::GetCurrentProcessId;
use hudhook::windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW};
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

/// Names of the keys that are not a letter, a digit or numbered. The signs are where they are on a
/// US keyboard. `label` shows what is printed on the player's own.
const NAMED: &[(&str, i32)] = &[
    ("Mouse3", 0x04),
    ("Mouse4", 0x05),
    ("Mouse5", 0x06),
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("NumPadMultiply", 0x6A),
    ("NumPadAdd", 0x6B),
    ("NumPadSubtract", 0x6D),
    ("NumPadDecimal", 0x6E),
    ("NumPadDivide", 0x6F),
    (";", 0xBA),
    ("=", 0xBB),
    (",", 0xBC),
    ("-", 0xBD),
    (".", 0xBE),
    ("/", 0xBF),
    ("`", 0xC0),
    ("[", 0xDB),
    ("\\", 0xDC),
    ("]", 0xDD),
    ("'", 0xDE),
    ("<", 0xE2),
];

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
    NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, code)| code)
}

/// The opposite of `key_code`. `None` for keys that cannot be used.
fn key_name(code: i32) -> Option<String> {
    Some(match code {
        0x30..=0x39 | 0x41..=0x5A => (code as u8 as char).to_string(),
        0x60..=0x69 => format!("NumPad{}", code - 0x60),
        0x70..=0x87 => format!("F{}", code - 0x6F),
        _ => NAMED.iter().find(|&&(_, c)| c == code)?.0.to_owned(),
    })
}

/// As it is written in the settings file.
impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}{}", self.modifiers(), key_name(self.key).unwrap_or_default())
    }
}

impl Hotkey {
    fn modifiers(&self) -> String {
        let parts = [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")];
        parts.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect()
    }

    /// For the player to read, with the sign that is printed on the key: "=" is "+" in Germany.
    pub fn label(&self) -> String {
        const SIGNS: std::ops::RangeInclusive<i32> = 0xBA..=0xE2;
        // SAFETY: a plain query of the keyboard layout. The top bit only marks accent keys.
        let printed = unsafe { MapVirtualKeyW(self.key as u32, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
        match char::from_u32(printed) {
            // The overlay's font has no letters beyond these.
            Some(sign @ ('!'..='~' | '\u{A1}'..='\u{FF}')) if SIGNS.contains(&self.key) => {
                format!("{}{sign}", self.modifiers())
            }
            _ => self.to_string(),
        }
    }
}

/// Waits for the player to press a new hotkey.
#[derive(Default)]
pub struct Capture {
    /// Keys that are down since before, such as the one that started this.
    held: Option<Vec<i32>>,
}

#[derive(Debug, PartialEq)]
pub enum Captured {
    Hotkey(Hotkey),
    Cancelled,
}

impl Capture {
    pub fn poll(&mut self, focused: bool) -> Option<Captured> {
        self.update(|key| is_down(focused, key))
    }

    fn update(&mut self, down: impl Fn(i32) -> bool) -> Option<Captured> {
        const ESCAPE: i32 = 0x1B;
        const TAB: i32 = 0x09;
        const F4: i32 = 0x73;
        let now: Vec<i32> = (0x01..0xFF).filter(|&k| (k == ESCAPE || key_name(k).is_some()) && down(k)).collect();
        let before = self.held.replace(now.clone())?;
        let key = now.into_iter().find(|k| !before.contains(k))?;
        if key == ESCAPE {
            return Some(Captured::Cancelled);
        }
        let hotkey = Hotkey { key, shift: down(SHIFT), ctrl: down(CTRL), alt: down(ALT) };
        // Windows has its own plans for these.
        let taken = hotkey.alt && matches!(key, TAB | F4);
        (!taken).then_some(Captured::Hotkey(hotkey))
    }
}

fn is_down(focused: bool, key: i32) -> bool {
    // SAFETY: reads keyboard state only. The top bit means the key is down now.
    focused && unsafe { GetAsyncKeyState(key) } < 0
}

/// Turns held keys into single presses.
#[derive(Default)]
pub struct Presses {
    held: Vec<bool>,
}

impl Presses {
    /// For each hotkey, whether it went down since the last call.
    pub fn poll(&mut self, focused: bool, hotkeys: &[Hotkey]) -> Vec<bool> {
        self.update(|key| is_down(focused, key), hotkeys)
    }

    /// Treats every key as held, so that it only counts once it has been let go. For after the
    /// hotkeys have changed.
    pub fn hold_all(&mut self) {
        self.held.fill(true);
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
    fn every_usable_key_can_be_written_and_read_back() {
        let mut usable = 0;
        for key in 0..0x100 {
            let hotkey = Hotkey { key, shift: key % 2 == 0, ctrl: key % 3 == 0, alt: key % 5 == 0 };
            if key_name(key).is_some() {
                assert_eq!(Hotkey::try_from(hotkey.to_string()), Ok(hotkey), "{hotkey}");
                assert!(!hotkey.label().is_empty());
                usable += 1;
            }
        }
        assert_eq!(usable, 36 + 10 + 24 + NAMED.len());
        // The left and right mouse buttons, Escape and the modifiers must stay free.
        assert!([0x01, 0x02, 0x1B, SHIFT, CTRL, ALT, 0xA2, 0x5B].iter().all(|&k| key_name(k).is_none()));
    }

    #[test]
    fn captures_the_next_new_key() {
        let mut capture = Capture::default();
        let mut poll = |down: &[i32]| capture.update(|k| down.contains(&k));
        assert_eq!(poll(&[0xBD]), None, "the key that started it");
        assert_eq!(poll(&[0xBD, CTRL]), None);
        assert_eq!(poll(&[CTRL]), None);
        let expected = Hotkey { key: 0x4B, shift: false, ctrl: true, alt: false };
        assert_eq!(poll(&[CTRL, 0x4B]), Some(Captured::Hotkey(expected)));

        let mut capture = Capture::default();
        assert_eq!(capture.update(|k| k == ALT), None);
        assert_eq!(capture.update(|k| k == ALT || k == 0x09), None, "switching windows");
        assert_eq!(capture.update(|k| k == 0x1B), Some(Captured::Cancelled));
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

    #[test]
    fn a_new_hotkey_does_not_fire_while_it_is_still_down() {
        let hotkey = |s: &str| [Hotkey::try_from(s.to_owned()).unwrap()];
        let mut presses = Presses::default();
        presses.update(|_| false, &hotkey("F8"));
        presses.hold_all();
        assert_eq!(presses.update(|k| k == 0x4B, &hotkey("K")), [false]);
        assert_eq!(presses.update(|_| false, &hotkey("K")), [false]);
        assert_eq!(presses.update(|k| k == 0x4B, &hotkey("K")), [true]);
    }
}
