//! Settings from `boss_route.toml` next to the DLL.

use crate::keys::Hotkey;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

pub const SMALLEST: f32 = 0.5;
pub const BIGGEST: f32 = 3.0;

const DEFAULTS: &str = include_str!("../package/boss_route.toml");

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OverlayConfig {
    pub corner: Corner,
    pub scale: f32,
    pub opacity: f32,
    pub show_on_start: bool,
    pub show_defeated: bool,
    pub only_stats_in_boss_fights: bool,
    pub days_in_time: bool,
    pub follow_region: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapConfig {
    pub marker: bool,
    pub entrance_marker: bool,
    pub beacon: bool,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeyConfig {
    pub toggle_panel: Hotkey,
    pub toggle_list: Hotkey,
    pub click: Hotkey,
    pub next_target: Hotkey,
    pub reset_target: Hotkey,
    pub unlock_map: Hotkey,
    pub list_up: Hotkey,
    pub list_down: Hotkey,
    pub bigger: Hotkey,
    pub smaller: Hotkey,
    pub edit_keys: Hotkey,
}

pub const KEY_COUNT: usize = 11;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub overlay: OverlayConfig,
    pub map: MapConfig,
    pub keys: KeyConfig,
    /// Where the settings came from.
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            corner: Corner::TopRight,
            scale: 1.0,
            opacity: 0.91,
            show_on_start: true,
            show_defeated: true,
            only_stats_in_boss_fights: true,
            days_in_time: true,
            follow_region: true,
        }
    }
}

impl Default for MapConfig {
    fn default() -> Self {
        Self { marker: true, entrance_marker: true, beacon: true }
    }
}

impl Default for KeyConfig {
    fn default() -> Self {
        let key = |s: &str| Hotkey::try_from(s.to_owned()).expect("default keys are valid");
        Self {
            toggle_panel: key("F6"),
            toggle_list: key("="),
            click: key("-"),
            next_target: key("F8"),
            reset_target: key("Shift+F8"),
            unlock_map: key("F9"),
            list_up: key("PageUp"),
            list_down: key("PageDown"),
            bigger: key("Ctrl+="),
            smaller: key("Ctrl+-"),
            edit_keys: key("F7"),
        }
    }
}

impl KeyConfig {
    /// Every key with its name in the settings file and what it does, in the order of the editor.
    fn slots(&mut self) -> [(&'static str, &'static str, &mut Hotkey); KEY_COUNT] {
        [
            ("toggle_list", "Open or close the list", &mut self.toggle_list),
            ("click", "Click, or next region", &mut self.click),
            ("list_up", "Scroll up", &mut self.list_up),
            ("list_down", "Scroll down", &mut self.list_down),
            ("next_target", "Next boss", &mut self.next_target),
            ("reset_target", "Back to the first boss", &mut self.reset_target),
            ("unlock_map", "Unlock the map", &mut self.unlock_map),
            ("toggle_panel", "Show or hide everything", &mut self.toggle_panel),
            ("bigger", "Bigger", &mut self.bigger),
            ("smaller", "Smaller", &mut self.smaller),
            ("edit_keys", "Change keys", &mut self.edit_keys),
        ]
    }

    /// What each key does, and the key.
    pub fn list(mut self) -> [(&'static str, Hotkey); KEY_COUNT] {
        self.slots().map(|(_, label, hotkey)| (label, *hotkey))
    }

    /// Changes one key. If another action has it already, the two swap, so that every action keeps
    /// a key of its own. Returns that other action.
    pub fn rebind(&mut self, index: usize, hotkey: Hotkey) -> Option<usize> {
        let slots = self.slots();
        let old = std::mem::replace(slots[index].2, hotkey);
        let other = (0..KEY_COUNT).find(|&i| i != index && *slots[i].2 == hotkey)?;
        *slots[other].2 = old;
        Some(other)
    }
}

impl Config {
    /// Reads the settings. Writes the default file if there is none, and falls back to the
    /// defaults (with the reason in the log) if it has a mistake.
    pub fn load(path: &Path) -> Self {
        Self { file: Some(path.to_owned()), ..Self::read(path) }
    }

    fn read(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => {
                info!("no settings at {}, writing the defaults", path.display());
                if let Err(e) = std::fs::write(path, DEFAULTS) {
                    warn!("could not write the default settings: {e}");
                }
                return Self::default();
            }
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut config) => {
                config.overlay.scale = config.overlay.scale.clamp(SMALLEST, BIGGEST);
                config.overlay.opacity = config.overlay.opacity.clamp(0.0, 1.0);
                config
            }
            Err(e) => {
                warn!("mistake in {}, using the defaults: {e}", path.display());
                Self::default()
            }
        }
    }

    pub fn save_scale(&self) -> bool {
        self.save(&[("overlay", "scale", format!("{:?}", self.overlay.scale))])
    }

    /// Saves the keys that differ from `before`.
    pub fn save_keys(&self, mut before: KeyConfig) -> bool {
        let mut keys = self.keys;
        let pairs = keys.slots().into_iter().zip(before.slots());
        let changed: Vec<_> = pairs
            .filter(|((_, _, now), (_, _, before))| now != before)
            .map(|((name, _, now), _)| ("keys", name, toml::Value::String(now.to_string()).to_string()))
            .collect();
        self.save(&changed)
    }

    /// Writes settings into the file and leaves the rest of it as it is. Returns whether that
    /// worked. Without a file there is nothing to do.
    fn save(&self, settings: &[(&str, &str, String)]) -> bool {
        let Some(file) = &self.file else { return true };
        let saved = std::fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|mut text| {
            for (section, name, value) in settings {
                text = with_setting(&text, section, name, value);
            }
            // With a mistake elsewhere in the file, the next start would ignore all of it.
            toml::from_str::<Self>(&text).map_err(|e| e.to_string())?;
            std::fs::write(file, text).map_err(|e| e.to_string())
        });
        if let Err(e) = &saved {
            warn!("could not save to {}: {e}", file.display());
        }
        saved.is_ok()
    }
}

fn with_setting(text: &str, section: &str, name: &str, value: &str) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let (header, setting) = (format!("[{section}]"), format!("{name} = {value}"));
    let mut lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.trim() == header).unwrap_or_else(|| {
        lines.push(&header);
        lines.len() - 1
    });
    let stop = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with('[')).unwrap_or(lines.len());
    let is_setting = |i: &usize| lines[*i].split_once('=').is_some_and(|(n, _)| n.trim() == name);
    match (start + 1..stop).find(is_setting) {
        Some(i) => lines[i] = &setting,
        None => lines.insert(start + 1, &setting),
    }
    lines.join(end) + end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_file_matches_the_defaults() {
        let shipped: Config = toml::from_str(DEFAULTS).unwrap();
        assert_eq!(format!("{shipped:?}"), format!("{:?}", Config::default()));
    }

    #[test]
    fn saves_the_scale_and_nothing_else() {
        let with_scale = |text: &str, scale: &str| with_setting(text, "overlay", "scale", scale);
        let saved = with_scale(DEFAULTS, "1.2");
        let changed: Vec<_> = DEFAULTS.lines().zip(saved.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(changed, [("scale = 1.0", "scale = 1.2")]);
        assert_eq!(DEFAULTS.lines().count(), saved.lines().count());

        for text in ["", "[map]\r\nmarker = false\r\n", "[overlay]\nopacity = 0.5\n[map]\nmarker = false"] {
            let c: Config = toml::from_str(&with_scale(text, "0.8")).unwrap();
            assert_eq!(c.overlay.scale, 0.8, "{text}");
            assert_eq!(c.map.marker, !text.contains("marker = false"));
        }
    }

    #[test]
    fn saves_changed_keys_so_that_the_next_start_has_them() {
        let file = std::env::temp_dir().join(format!("boss_route_test_{}.toml", std::process::id()));
        std::fs::write(&file, "# mine\n[map]\nmarker = false\n[keys]\nclick = \"K\" \n").unwrap();
        let mut config = Config::load(&file);
        let before = config.keys;
        for (index, key) in [(0, "Ctrl+\\"), (4, "'"), (1, "Mouse4")] {
            assert_eq!(config.keys.rebind(index, Hotkey::try_from(key.to_owned()).unwrap()), None);
        }
        assert!(config.save_keys(before));
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(Config::load(&file).keys.list(), config.keys.list());
        assert!(text.starts_with("# mine\n[map]\nmarker = false\n") && !text.contains("F6"), "{text}");

        std::fs::write(&file, "[keys]\nunlock_map = \"Banana\"\n").unwrap();
        assert!(!config.save_keys(before), "a file with a mistake is not touched");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_taken_key_is_swapped() {
        let mut keys = KeyConfig::default();
        let (next, unlock) = (keys.next_target, keys.unlock_map);
        assert_eq!(keys.rebind(4, unlock), Some(6));
        assert_eq!((keys.next_target, keys.unlock_map), (unlock, next));
        assert_eq!(keys.rebind(4, unlock), None, "its own key again");
    }

    #[test]
    fn the_editor_knows_every_key_in_the_file() {
        let table: toml::Table = toml::from_str(DEFAULTS).unwrap();
        let mut names: Vec<&str> = KeyConfig::default().slots().map(|(name, ..)| name).to_vec();
        names.sort();
        let mut in_file: Vec<&String> = table["keys"].as_table().unwrap().keys().collect();
        in_file.sort();
        assert_eq!(names, in_file);
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let c: Config = toml::from_str("[keys]\nunlock_map = \"Ctrl+M\"").unwrap();
        assert_eq!(c.keys.unlock_map, Hotkey::try_from("Ctrl+M".to_owned()).unwrap());
        assert!(c.map.marker);
        assert!(toml::from_str::<Config>("[keys]\nunlock_map = \"Banana\"").is_err());
    }
}
