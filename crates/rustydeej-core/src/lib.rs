pub mod config;
pub mod engine;
pub mod protocol;

pub use config::{
    AppConfig, ChannelMapping, ConfigError, CustomTheme, MAX_PROFILE_NAME_LEN, MAX_PROFILES,
    ProfileConfig, Target, ThemeChoice, VolumeCurve, format_hex_rgb, parse_hex_rgb,
};
pub use engine::{AudioAction, AudioDevice, AudioSession, MixerEngine, normalize_app_name};
pub use protocol::{DeviceHello, DevicePacket, DeviceState, ProtocolError, parse_line};
