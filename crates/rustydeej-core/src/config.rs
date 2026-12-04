use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::info;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not determine OS config directory")]
    NoConfigDir,
    #[error("failed to read/write config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse config TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize config TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
}

pub const MAX_PROFILES: usize = 5;
pub const MAX_PROFILE_NAME_LEN: usize = 14;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    TokyoNight,
    CatppuccinMocha,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTheme {
    pub name: String,
    pub background: String,
    pub text: String,
    pub primary: String,
    pub success: String,
    pub danger: String,
}

impl Default for CustomTheme {
    fn default() -> Self {
        Self {
            name: "My Custom Theme".to_string(),
            background: "#1a1b26".to_string(),
            text: "#c0caf5".to_string(),
            primary: "#7aa2f7".to_string(),
            success: "#9ece6a".to_string(),
            danger: "#f7768e".to_string(),
        }
    }
}

/// Parse a `#RRGGBB` or `RRGGBB` hex string into `[r, g, b]`.
pub fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let clean = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Format `[r, g, b]` as `#rrggbb`.
pub fn format_hex_rgb(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeCurve {
    #[default]
    Linear,
    /// Perceptual logarithmic-like curve (`x^2` approximation) for linear pots.
    Logarithmic,
}

impl VolumeCurve {
    /// Apply the selected curve to a normalized `0.0..=1.0` input.
    pub fn apply(self, normalized: f32) -> f32 {
        let x = normalized.clamp(0.0, 1.0);
        match self {
            VolumeCurve::Linear => x,
            VolumeCurve::Logarithmic => x * x,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Target {
    Master,
    Mic,
    SystemSounds,
    Unmapped,
    App(String),
    Device(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelMapping {
    pub slider_index: usize,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub targets: Vec<Target>,
    #[serde(default)]
    pub invert: bool,
    #[serde(default)]
    pub curve: VolumeCurve,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileConfig {
    pub name: String,
    #[serde(default)]
    pub channels: Vec<ChannelMapping>,
}

impl ProfileConfig {
    /// Ensure channel entries exist for `0..num_sliders` so any hardware size scales cleanly.
    pub fn ensure_sliders(&mut self, num_sliders: usize) {
        for idx in 0..num_sliders {
            if !self.channels.iter().any(|c| c.slider_index == idx) {
                self.channels.push(ChannelMapping {
                    slider_index: idx,
                    label: format!("Slider {}", idx + 1),
                    targets: Vec::new(),
                    invert: false,
                    curve: VolumeCurve::Linear,
                });
            }
        }
        self.channels.sort_by_key(|c| c.slider_index);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_profile: String,
    #[serde(default)]
    pub theme: ThemeChoice,
    #[serde(default)]
    pub active_custom_theme: Option<String>,
    #[serde(default)]
    pub custom_themes: Vec<CustomTheme>,
    #[serde(default = "default_noise_threshold")]
    pub noise_threshold: f32,
    #[serde(default = "default_dial_card_width")]
    pub dial_card_width: u16,
    #[serde(default)]
    pub max_dials_per_row: usize,
    #[serde(default)]
    pub profiles: Vec<ProfileConfig>,
}

fn default_noise_threshold() -> f32 {
    0.005
}

fn default_dial_card_width() -> u16 {
    186
}

impl AppConfig {
    /// Return the standard OS config file path:
    /// - Linux:   `~/.config/rustydeej/config.toml`
    /// - Windows: `%APPDATA%\RustyDeej\config\config.toml`
    pub fn default_path() -> Result<PathBuf, ConfigError> {
        let dirs = ProjectDirs::from("", "", "RustyDeej").ok_or(ConfigError::NoConfigDir)?;
        Ok(dirs.config_dir().join("config.toml"))
    }

    /// Load config from `path`, or create a default config file if it doesn't exist yet.
    pub fn load_or_create(path: &Path) -> Result<Self, ConfigError> {
        if path.exists() {
            let content = fs::read_to_string(path)?;
            let cfg: Self = toml::from_str(&content)?;
            Ok(cfg)
        } else {
            let cfg = Self::default();
            cfg.save(path)?;
            info!(path = %path.display(), "Created default configuration file");
            Ok(cfg)
        }
    }

    /// Save config as pretty-printed TOML, creating parent directories if needed.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self)?;
        fs::write(path, serialized)?;
        Ok(())
    }

    /// Return a reference to the currently active profile (falling back to the first profile).
    pub fn active_profile(&self) -> Option<&ProfileConfig> {
        self.profiles
            .iter()
            .find(|p| p.name == self.active_profile)
            .or_else(|| self.profiles.first())
    }

    /// Return a mutable reference to the currently active profile.
    pub fn active_profile_mut(&mut self) -> Option<&mut ProfileConfig> {
        let active = self.active_profile.clone();
        if let Some(pos) = self.profiles.iter().position(|p| p.name == active) {
            self.profiles.get_mut(pos)
        } else {
            self.profiles.first_mut()
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_profile: "Default".to_string(),
            theme: ThemeChoice::default(),
            active_custom_theme: None,
            custom_themes: Vec::new(),
            noise_threshold: default_noise_threshold(),
            dial_card_width: default_dial_card_width(),
            max_dials_per_row: 0,
            profiles: vec![ProfileConfig {
                name: "Default".to_string(),
                channels: vec![
                    ChannelMapping {
                        slider_index: 0,
                        label: "Master".to_string(),
                        targets: vec![Target::Master],
                        invert: false,
                        curve: VolumeCurve::Linear,
                    },
                    ChannelMapping {
                        slider_index: 1,
                        label: "Browser".to_string(),
                        targets: vec![Target::App("firefox".to_string())],
                        invert: false,
                        curve: VolumeCurve::Linear,
                    },
                    ChannelMapping {
                        slider_index: 2,
                        label: "Chat".to_string(),
                        targets: vec![Target::App("discord".to_string())],
                        invert: false,
                        curve: VolumeCurve::Linear,
                    },
                    ChannelMapping {
                        slider_index: 3,
                        label: "Media".to_string(),
                        targets: vec![Target::App("spotify".to_string())],
                        invert: false,
                        curve: VolumeCurve::Linear,
                    },
                    ChannelMapping {
                        slider_index: 4,
                        label: "Other".to_string(),
                        targets: vec![Target::Unmapped],
                        invert: false,
                        curve: VolumeCurve::Linear,
                    },
                ],
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_toml() {
        let cfg = AppConfig::default();
        let serialized = toml::to_string_pretty(&cfg).unwrap();
        let deserialized: AppConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(cfg, deserialized);
    }

    #[test]
    fn logarithmic_curve_attenuates_midpoint() {
        assert!((VolumeCurve::Linear.apply(0.5) - 0.5).abs() < f32::EPSILON);
        assert!((VolumeCurve::Logarithmic.apply(0.5) - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn ensure_sliders_scales_up_cleanly() {
        let mut cfg = AppConfig::default();
        cfg.active_profile_mut().unwrap().ensure_sliders(7);
        assert_eq!(cfg.active_profile().unwrap().channels.len(), 7);
        assert_eq!(cfg.active_profile().unwrap().channels[6].slider_index, 6);
    }

    #[test]
    fn hex_rgb_roundtrips() {
        assert_eq!(parse_hex_rgb("#1a1b26"), Some([0x1a, 0x1b, 0x26]));
        assert_eq!(parse_hex_rgb("7AA2F7"), Some([0x7a, 0xa2, 0xf7]));
        assert_eq!(parse_hex_rgb("#xyz"), None);
        assert_eq!(format_hex_rgb([0x1a, 0x1b, 0x26]), "#1a1b26");
    }
}
