#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

pub use rustydeej_core::{AudioAction, AudioDevice, AudioSession};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio backend unavailable: {0}")]
    Unavailable(String),
    #[error("audio backend operation failed: {0}")]
    OperationFailed(String),
}

/// Platform-agnostic interface implemented by Linux (PulseAudio/PipeWire)
/// and Windows (WASAPI) backends.
pub trait AudioBackend: Send {
    fn list_sessions(&mut self) -> Result<Vec<AudioSession>, AudioError>;
    fn list_devices(&mut self) -> Result<Vec<AudioDevice>, AudioError>;
    fn set_session_volume(&mut self, session_id: &str, volume: f32) -> Result<(), AudioError>;
    fn set_session_mute(&mut self, session_id: &str, muted: bool) -> Result<(), AudioError>;
    fn set_device_volume(&mut self, device_id: &str, volume: f32) -> Result<(), AudioError>;
    fn set_master_volume(&mut self, volume: f32) -> Result<(), AudioError>;
    fn set_mic_volume(&mut self, volume: f32) -> Result<(), AudioError>;

    /// Apply a batch of `AudioAction`s produced by `MixerEngine`.
    fn apply_actions(&mut self, actions: &[AudioAction]) -> Result<(), AudioError> {
        for action in actions {
            match action {
                AudioAction::SetMasterVolume(v) => self.set_master_volume(*v)?,
                AudioAction::SetMicVolume(v) => self.set_mic_volume(*v)?,
                AudioAction::SetDeviceVolume { device_id, volume } => {
                    self.set_device_volume(device_id, *volume)?;
                }
                AudioAction::SetSessionVolume { session_id, volume } => {
                    self.set_session_volume(session_id, *volume)?;
                }
            }
        }
        Ok(())
    }
}

/// Create the native audio backend for the current operating system.
pub fn create_default_backend() -> Result<Box<dyn AudioBackend>, AudioError> {
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(linux::PulseAudioBackend::new()?))
    }

    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WasapiBackend::new()?))
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Err(AudioError::Unavailable(
            "no audio backend implemented for this operating system".to_string(),
        ))
    }
}
