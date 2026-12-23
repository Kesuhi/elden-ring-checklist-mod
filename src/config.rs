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
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapConfig {
    pub marker: bool,
    pub entrance_marker: bool,
}

#[derive(Clone, Debug, Deserialize)]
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
}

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
        }
    }
}

impl Default for MapConfig {
    fn default() -> Self {
        Self { marker: true, entrance_marker: true }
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
        }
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

    /// Writes the current scale into the settings file and leaves the rest of it as it is.
    pub fn save_scale(&self) {
        let Some(file) = &self.file else { return };
        let saved =
            std::fs::read_to_string(file).and_then(|text| std::fs::write(file, with_scale(&text, self.overlay.scale)));
        if let Err(e) = saved {
            warn!("could not save the size: {e}");
        }
    }
}

fn with_scale(text: &str, scale: f32) -> String {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let setting = format!("scale = {scale:?}");
    let mut lines: Vec<&str> = text.lines().collect();
    let is_scale = |l: &&str| l.split_once('=').is_some_and(|(name, _)| name.trim() == "scale");
    if let Some(i) = lines.iter().position(is_scale) {
        lines[i] = &setting;
    } else if let Some(i) = lines.iter().position(|l| l.trim() == "[overlay]") {
        lines.insert(i + 1, &setting);
    } else {
        lines.extend(["[overlay]", &setting]);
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
        let saved = with_scale(DEFAULTS, 1.2);
        let changed: Vec<_> = DEFAULTS.lines().zip(saved.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(changed, [("scale = 1.0", "scale = 1.2")]);
        assert_eq!(DEFAULTS.lines().count(), saved.lines().count());

        for text in ["", "[map]\r\nmarker = false\r\n", "[overlay]\nopacity = 0.5\n[map]\nmarker = false"] {
            let c: Config = toml::from_str(&with_scale(text, 0.8)).unwrap();
            assert_eq!(c.overlay.scale, 0.8, "{text}");
            assert_eq!(c.map.marker, !text.contains("marker = false"));
        }
    }

    #[test]
    fn a_partial_file_keeps_the_other_defaults() {
        let c: Config = toml::from_str("[keys]\nunlock_map = \"Ctrl+M\"").unwrap();
        assert_eq!(c.keys.unlock_map, Hotkey::try_from("Ctrl+M".to_owned()).unwrap());
        assert!(c.map.marker);
        assert!(toml::from_str::<Config>("[keys]\nunlock_map = \"Banana\"").is_err());
    }
}
