use std::collections::HashSet;

use crate::config::{AppConfig, ChannelMapping, Target};
use crate::protocol::DeviceState;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioSession {
    pub id: String,
    pub app_name: String,
    pub pid: Option<u32>,
    pub volume: f32,
    pub muted: bool,
    pub is_system_sounds: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_input: bool,
    pub is_default: bool,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AudioAction {
    SetMasterVolume(f32),
    SetMicVolume(f32),
    SetDeviceVolume { device_id: String, volume: f32 },
    SetSessionVolume { session_id: String, volume: f32 },
}

/// Stateful mapping engine that converts hardware `DeviceState` updates into
/// concrete `AudioAction`s with noise hysteresis and automatic sync for new apps.
pub struct MixerEngine {
    config: AppConfig,
    last_slider_volumes: Vec<Option<f32>>,
    known_session_ids: HashSet<String>,
}

impl MixerEngine {
    pub fn new(config: AppConfig) -> Self {
        Self {
            config,
            last_slider_volumes: Vec::new(),
            known_session_ids: HashSet::new(),
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut AppConfig {
        &mut self.config
    }

    /// Replace config (e.g., after live edit or profile switch) and force a full resync.
    pub fn set_config(&mut self, config: AppConfig) {
        self.config = config;
        self.reset_sync_state();
    }

    /// Force the next `process()` call to emit actions for every channel.
    pub fn reset_sync_state(&mut self) {
        self.last_slider_volumes.clear();
        self.known_session_ids.clear();
    }

    /// Compute the audio actions needed for the latest hardware state and OS audio snapshot.
    pub fn process(
        &mut self,
        state: &DeviceState,
        sessions: &[AudioSession],
        devices: &[AudioDevice],
    ) -> Vec<AudioAction> {
        let Some(profile) = self.config.active_profile().cloned() else {
            return Vec::new();
        };

        let normalized = state.normalized_sliders();
        if self.last_slider_volumes.len() < normalized.len() {
            self.last_slider_volumes.resize(normalized.len(), None);
        }

        // Detect newly appeared sessions so we apply their mapped slider immediately
        // even if the physical dial has not moved.
        let current_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
        let new_session_ids: HashSet<String> = current_ids
            .difference(&self.known_session_ids)
            .cloned()
            .collect();
        self.known_session_ids = current_ids;

        // Collect all explicitly mapped app patterns across the active profile
        // so `Target::Unmapped` knows which sessions to exclude.
        let explicit_app_patterns: Vec<String> = profile
            .channels
            .iter()
            .flat_map(|ch| ch.targets.iter())
            .filter_map(|t| match t {
                Target::App(name) => Some(normalize_app_name(name)),
                _ => None,
            })
            .collect();

        let mut actions = Vec::new();

        for channel in &profile.channels {
            let Some(&raw_norm) = normalized.get(channel.slider_index) else {
                continue;
            };

            let adjusted = if channel.invert {
                1.0 - raw_norm
            } else {
                raw_norm
            };
            let volume = channel.curve.apply(adjusted);

            let prev = self.last_slider_volumes[channel.slider_index];
            let slider_changed = match prev {
                None => true,
                Some(old) => {
                    let delta = (volume - old).abs();
                    let hit_endpoint = (volume == 0.0 || volume == 1.0) && old != volume;
                    delta >= self.config.noise_threshold || hit_endpoint
                }
            };

            if slider_changed {
                self.last_slider_volumes[channel.slider_index] = Some(volume);
                emit_channel_actions(
                    channel,
                    volume,
                    sessions,
                    devices,
                    &explicit_app_patterns,
                    None,
                    &mut actions,
                );
            } else if !new_session_ids.is_empty() {
                // Slider didn't move, but new audio sessions appeared: sync only those.
                emit_channel_actions(
                    channel,
                    volume,
                    sessions,
                    devices,
                    &explicit_app_patterns,
                    Some(&new_session_ids),
                    &mut actions,
                );
            }
        }

        actions
    }
}

fn emit_channel_actions(
    channel: &ChannelMapping,
    volume: f32,
    sessions: &[AudioSession],
    devices: &[AudioDevice],
    explicit_app_patterns: &[String],
    only_session_ids: Option<&HashSet<String>>,
    out: &mut Vec<AudioAction>,
) {
    for target in &channel.targets {
        match target {
            Target::Master => {
                if only_session_ids.is_none() {
                    out.push(AudioAction::SetMasterVolume(volume));
                }
            }
            Target::Mic => {
                if only_session_ids.is_none() {
                    out.push(AudioAction::SetMicVolume(volume));
                }
            }
            Target::Device(pattern) => {
                if only_session_ids.is_none() {
                    let pat = pattern.to_lowercase();
                    for dev in devices {
                        if dev.name.to_lowercase().contains(&pat)
                            || dev.id.eq_ignore_ascii_case(pattern)
                        {
                            out.push(AudioAction::SetDeviceVolume {
                                device_id: dev.id.clone(),
                                volume,
                            });
                        }
                    }
                }
            }
            Target::SystemSounds => {
                for session in sessions {
                    if !session.is_system_sounds {
                        continue;
                    }
                    if only_session_ids.is_some_and(|set| !set.contains(&session.id)) {
                        continue;
                    }
                    out.push(AudioAction::SetSessionVolume {
                        session_id: session.id.clone(),
                        volume,
                    });
                }
            }
            Target::App(pattern) => {
                let pat = normalize_app_name(pattern);
                for session in sessions {
                    if only_session_ids.is_some_and(|set| !set.contains(&session.id)) {
                        continue;
                    }
                    if app_matches(&session.app_name, &pat) {
                        out.push(AudioAction::SetSessionVolume {
                            session_id: session.id.clone(),
                            volume,
                        });
                    }
                }
            }
            Target::Unmapped => {
                for session in sessions {
                    if session.is_system_sounds {
                        continue;
                    }
                    if only_session_ids.is_some_and(|set| !set.contains(&session.id)) {
                        continue;
                    }
                    let is_explicit = explicit_app_patterns
                        .iter()
                        .any(|pat| app_matches(&session.app_name, pat));
                    if !is_explicit {
                        out.push(AudioAction::SetSessionVolume {
                            session_id: session.id.clone(),
                            volume,
                        });
                    }
                }
            }
        }
    }
}

/// Normalize executable/app names across Linux & Windows (case-insensitive, strip `.exe`).
pub fn normalize_app_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn app_matches(session_app: &str, normalized_pattern: &str) -> bool {
    if normalized_pattern.is_empty() {
        return false;
    }
    let norm = normalize_app_name(session_app);
    norm == normalized_pattern || norm.contains(normalized_pattern)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ProfileConfig, VolumeCurve};

    fn sample_sessions() -> Vec<AudioSession> {
        vec![
            AudioSession {
                id: "1".into(),
                app_name: "firefox-bin".into(),
                pid: Some(100),
                volume: 1.0,
                muted: false,
                is_system_sounds: false,
            },
            AudioSession {
                id: "2".into(),
                app_name: "Discord.exe".into(),
                pid: Some(200),
                volume: 1.0,
                muted: false,
                is_system_sounds: false,
            },
            AudioSession {
                id: "3".into(),
                app_name: "vlc".into(),
                pid: Some(300),
                volume: 1.0,
                muted: false,
                is_system_sounds: false,
            },
        ]
    }

    #[test]
    fn maps_master_apps_and_unmapped_and_filters_noise() {
        let mut engine = MixerEngine::new(AppConfig::default());
        let sessions = sample_sessions();
        let state = DeviceState {
            sliders: vec![1023, 512, 0, 512, 256],
            buttons: vec![],
        };

        let actions = engine.process(&state, &sessions, &[]);
        assert!(actions.contains(&AudioAction::SetMasterVolume(1.0)));
        assert!(actions.iter().any(|a| matches!(
            a,
            AudioAction::SetSessionVolume { session_id, .. } if session_id == "1"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            AudioAction::SetSessionVolume { session_id, volume } if session_id == "2" && *volume == 0.0
        )));
        // "vlc" should be matched by slider 4 (Unmapped), while firefox/discord are excluded.
        assert!(actions.iter().any(|a| matches!(
            a,
            AudioAction::SetSessionVolume { session_id, .. } if session_id == "3"
        )));

        // Identical state on next tick should emit zero actions (noise hysteresis).
        let actions2 = engine.process(&state, &sessions, &[]);
        assert!(actions2.is_empty());
    }

    #[test]
    fn syncs_newly_opened_app_without_slider_movement() {
        let mut engine = MixerEngine::new(AppConfig::default());
        let state = DeviceState {
            sliders: vec![1023, 512, 0, 512, 256],
            buttons: vec![],
        };

        let initial_sessions = vec![];
        let _ = engine.process(&state, &initial_sessions, &[]);

        // Now Firefox opens while sliders haven't moved.
        let new_sessions = vec![AudioSession {
            id: "42".into(),
            app_name: "firefox".into(),
            pid: Some(999),
            volume: 1.0,
            muted: false,
            is_system_sounds: false,
        }];
        let actions = engine.process(&state, &new_sessions, &[]);
        assert_eq!(actions.len(), 1);
        assert!(matches!(
            &actions[0],
            AudioAction::SetSessionVolume { session_id, volume }
                if session_id == "42" && (*volume - (512.0 / 1023.0)).abs() < 0.001
        ));
    }

    #[test]
    fn respects_invert_and_logarithmic_curve() {
        let cfg = AppConfig {
            active_profile: "Test".into(),
            theme: Default::default(),
            active_custom_theme: None,
            custom_themes: Vec::new(),
            noise_threshold: 0.005,
            dial_card_width: 186,
            max_dials_per_row: 0,
            profiles: vec![ProfileConfig {
                name: "Test".into(),
                channels: vec![ChannelMapping {
                    slider_index: 0,
                    label: "Master".into(),
                    targets: vec![Target::Master],
                    invert: true,
                    curve: VolumeCurve::Logarithmic,
                }],
            }],
        };
        let mut engine = MixerEngine::new(cfg);
        let state = DeviceState {
            sliders: vec![0], // inverted -> 1.0 -> log(1.0) = 1.0
            buttons: vec![],
        };
        let actions = engine.process(&state, &[], &[]);
        assert_eq!(actions, vec![AudioAction::SetMasterVolume(1.0)]);
    }
}
