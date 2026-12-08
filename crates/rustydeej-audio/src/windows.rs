use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eCapture, eConsole, eMultimedia,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{Interface, PWSTR};

use crate::{AudioBackend, AudioDevice, AudioError, AudioSession};

enum Cmd {
    ListSessions(Sender<Result<Vec<AudioSession>, AudioError>>),
    ListDevices(Sender<Result<Vec<AudioDevice>, AudioError>>),
    SetSessionVolume(String, f32, Sender<Result<(), AudioError>>),
    SetSessionMute(String, bool, Sender<Result<(), AudioError>>),
    SetDeviceVolume(String, f32, Sender<Result<(), AudioError>>),
    SetMasterVolume(f32, Sender<Result<(), AudioError>>),
    SetMicVolume(f32, Sender<Result<(), AudioError>>),
    Shutdown,
}

/// Windows Core Audio (WASAPI) backend running on a dedicated COM-initialized thread.
pub struct WasapiBackend {
    tx: Sender<Cmd>,
}

impl WasapiBackend {
    pub fn new() -> Result<Self, AudioError> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), AudioError>>();

        thread::Builder::new()
            .name("rustydeej-wasapi".to_string())
            .spawn(move || unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                if hr.is_err() {
                    let _ = init_tx.send(Err(AudioError::Unavailable(format!(
                        "CoInitializeEx failed: {hr}"
                    ))));
                    return;
                }

                let enumerator: IMMDeviceEnumerator =
                    match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                        Ok(e) => e,
                        Err(e) => {
                            let _ = init_tx.send(Err(AudioError::Unavailable(format!(
                                "IMMDeviceEnumerator creation failed: {e}"
                            ))));
                            CoUninitialize();
                            return;
                        }
                    };

                let _ = init_tx.send(Ok(()));

                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Cmd::ListSessions(reply) => {
                            let _ = reply.send(wasapi_list_sessions(&enumerator));
                        }
                        Cmd::ListDevices(reply) => {
                            let _ = reply.send(wasapi_list_devices(&enumerator));
                        }
                        Cmd::SetSessionVolume(id, vol, reply) => {
                            let _ = reply.send(wasapi_set_session_volume(&enumerator, &id, vol));
                        }
                        Cmd::SetSessionMute(id, muted, reply) => {
                            let _ = reply.send(wasapi_set_session_mute(&enumerator, &id, muted));
                        }
                        Cmd::SetDeviceVolume(id, vol, reply) => {
                            let _ = reply.send(wasapi_set_device_volume(&enumerator, &id, vol));
                        }
                        Cmd::SetMasterVolume(vol, reply) => {
                            let _ = reply.send(wasapi_set_default_endpoint_volume(
                                &enumerator,
                                eRender,
                                vol,
                            ));
                        }
                        Cmd::SetMicVolume(vol, reply) => {
                            let _ = reply.send(wasapi_set_default_endpoint_volume(
                                &enumerator,
                                eCapture,
                                vol,
                            ));
                        }
                        Cmd::Shutdown => break,
                    }
                }

                CoUninitialize();
            })
            .map_err(|e| AudioError::Unavailable(format!("failed to spawn WASAPI thread: {e}")))?;

        init_rx
            .recv()
            .map_err(|_| AudioError::Unavailable("WASAPI thread exited during init".into()))??;

        Ok(Self { tx })
    }
}

impl Drop for WasapiBackend {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

impl AudioBackend for WasapiBackend {
    fn list_sessions(&mut self) -> Result<Vec<AudioSession>, AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::ListSessions(tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn list_devices(&mut self) -> Result<Vec<AudioDevice>, AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::ListDevices(tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn set_session_volume(&mut self, session_id: &str, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetSessionVolume(session_id.to_string(), volume, tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn set_session_mute(&mut self, session_id: &str, muted: bool) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetSessionMute(session_id.to_string(), muted, tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn set_device_volume(&mut self, device_id: &str, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetDeviceVolume(device_id.to_string(), volume, tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn set_master_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetMasterVolume(volume, tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }

    fn set_mic_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetMicVolume(volume, tx))
            .map_err(|_| AudioError::Unavailable("WASAPI worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("WASAPI worker dropped reply".into()))?
    }
}

unsafe fn wasapi_list_sessions(
    enumerator: &IMMDeviceEnumerator,
) -> Result<Vec<AudioSession>, AudioError> {
    let device: IMMDevice = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .map_err(|e| AudioError::OperationFailed(format!("GetDefaultAudioEndpoint failed: {e}")))?;

    let manager: IAudioSessionManager2 = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::OperationFailed(format!("Activate SessionManager2 failed: {e}")))?;

    let session_enum = manager
        .GetSessionEnumerator()
        .map_err(|e| AudioError::OperationFailed(format!("GetSessionEnumerator failed: {e}")))?;

    let count = session_enum
        .GetCount()
        .map_err(|e| AudioError::OperationFailed(format!("GetCount failed: {e}")))?;

    let mut sessions = Vec::new();
    for i in 0..count {
        let Ok(ctrl) = session_enum.GetSession(i) else {
            continue;
        };
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let Ok(vol_iface) = ctrl.cast::<ISimpleAudioVolume>() else {
            continue;
        };

        let is_system_sounds = ctrl2.IsSystemSoundsSession() == S_OK;
        let pid = ctrl2.GetProcessId().ok().filter(|&p| p != 0);
        let id = ctrl2
            .GetSessionInstanceIdentifier()
            .ok()
            .and_then(|p| p.to_string().ok())
            .unwrap_or_else(|| format!("session-{i}"));

        let app_name = if is_system_sounds {
            "System Sounds".to_string()
        } else if let Some(p) = pid {
            process_name_from_pid(p).unwrap_or_else(|| format!("pid-{p}"))
        } else {
            format!("session-{i}")
        };

        let volume = vol_iface.GetMasterVolume().unwrap_or(1.0);
        let muted = vol_iface.GetMute().map(|b| b.as_bool()).unwrap_or(false);

        sessions.push(AudioSession {
            id,
            app_name,
            pid,
            volume,
            muted,
            is_system_sounds,
        });
    }

    Ok(sessions)
}

/// Reads the human-readable endpoint name (e.g. "Speakers (Realtek Audio)")
/// from the device property store, if available.
unsafe fn wasapi_device_friendly_name(device: &IMMDevice) -> Option<String> {
    let store = device.OpenPropertyStore(STGM_READ).ok()?;
    let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
    let name = windows::core::BSTR::try_from(&value).ok()?;
    let trimmed = name.to_string();
    let trimmed = trimmed.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

unsafe fn wasapi_list_devices(
    enumerator: &IMMDeviceEnumerator,
) -> Result<Vec<AudioDevice>, AudioError> {
    let mut devices = Vec::new();

    for (flow, is_input) in [(eRender, false), (eCapture, true)] {
        let default_id = enumerator
            .GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|d| d.GetId().ok())
            .and_then(|p| p.to_string().ok());

        let Ok(collection) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else {
            continue;
        };
        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else {
                continue;
            };
            let id = dev
                .GetId()
                .ok()
                .and_then(|p| p.to_string().ok())
                .unwrap_or_default();
            let ep_vol: Result<IAudioEndpointVolume, _> = dev.Activate(CLSCTX_ALL, None);
            let (volume, muted) = match ep_vol {
                Ok(v) => (
                    v.GetMasterVolumeLevelScalar().unwrap_or(1.0),
                    v.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                ),
                Err(_) => (1.0, false),
            };
            let is_default = default_id.as_deref() == Some(id.as_str());
            let name = wasapi_device_friendly_name(&dev).unwrap_or_else(|| id.clone());
            devices.push(AudioDevice {
                name,
                id,
                is_input,
                is_default,
                volume,
                muted,
            });
        }
    }

    Ok(devices)
}

unsafe fn wasapi_set_session_volume(
    enumerator: &IMMDeviceEnumerator,
    session_id: &str,
    volume: f32,
) -> Result<(), AudioError> {
    let device: IMMDevice = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .map_err(|e| AudioError::OperationFailed(format!("GetDefaultAudioEndpoint failed: {e}")))?;
    let manager: IAudioSessionManager2 = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::OperationFailed(format!("Activate SessionManager2 failed: {e}")))?;
    let session_enum = manager
        .GetSessionEnumerator()
        .map_err(|e| AudioError::OperationFailed(format!("GetSessionEnumerator failed: {e}")))?;
    let count = session_enum.GetCount().unwrap_or(0);

    for i in 0..count {
        let Ok(ctrl) = session_enum.GetSession(i) else {
            continue;
        };
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let id = ctrl2
            .GetSessionInstanceIdentifier()
            .ok()
            .and_then(|p| p.to_string().ok())
            .unwrap_or_else(|| format!("session-{i}"));
        if id == session_id {
            if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                vol.SetMasterVolume(volume.clamp(0.0, 1.0), std::ptr::null())
                    .map_err(|e| AudioError::OperationFailed(format!("SetMasterVolume failed: {e}")))?;
            }
            break;
        }
    }
    Ok(())
}

unsafe fn wasapi_set_session_mute(
    enumerator: &IMMDeviceEnumerator,
    session_id: &str,
    muted: bool,
) -> Result<(), AudioError> {
    let device: IMMDevice = enumerator
        .GetDefaultAudioEndpoint(eRender, eMultimedia)
        .map_err(|e| AudioError::OperationFailed(format!("GetDefaultAudioEndpoint failed: {e}")))?;
    let manager: IAudioSessionManager2 = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::OperationFailed(format!("Activate SessionManager2 failed: {e}")))?;
    let session_enum = manager
        .GetSessionEnumerator()
        .map_err(|e| AudioError::OperationFailed(format!("GetSessionEnumerator failed: {e}")))?;
    let count = session_enum.GetCount().unwrap_or(0);

    for i in 0..count {
        let Ok(ctrl) = session_enum.GetSession(i) else {
            continue;
        };
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let id = ctrl2
            .GetSessionInstanceIdentifier()
            .ok()
            .and_then(|p| p.to_string().ok())
            .unwrap_or_else(|| format!("session-{i}"));
        if id == session_id {
            if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                vol.SetMute(muted, std::ptr::null())
                    .map_err(|e| AudioError::OperationFailed(format!("SetMute failed: {e}")))?;
            }
            break;
        }
    }
    Ok(())
}

unsafe fn wasapi_set_device_volume(
    enumerator: &IMMDeviceEnumerator,
    device_id: &str,
    volume: f32,
) -> Result<(), AudioError> {
    let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
    let device = enumerator
        .GetDevice(windows::core::PCWSTR(wide.as_ptr()))
        .map_err(|e| AudioError::OperationFailed(format!("GetDevice failed: {e}")))?;
    let ep_vol: IAudioEndpointVolume = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::OperationFailed(format!("Activate EndpointVolume failed: {e}")))?;
    ep_vol
        .SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null())
        .map_err(|e| AudioError::OperationFailed(format!("SetMasterVolumeLevelScalar failed: {e}")))
}

unsafe fn wasapi_set_default_endpoint_volume(
    enumerator: &IMMDeviceEnumerator,
    flow: windows::Win32::Media::Audio::EDataFlow,
    volume: f32,
) -> Result<(), AudioError> {
    let device = enumerator
        .GetDefaultAudioEndpoint(flow, eConsole)
        .map_err(|e| AudioError::OperationFailed(format!("GetDefaultAudioEndpoint failed: {e}")))?;
    let ep_vol: IAudioEndpointVolume = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::OperationFailed(format!("Activate EndpointVolume failed: {e}")))?;
    ep_vol
        .SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null())
        .map_err(|e| AudioError::OperationFailed(format!("SetMasterVolumeLevelScalar failed: {e}")))
}

unsafe fn process_name_from_pid(pid: u32) -> Option<String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = vec![0u16; 512];
    let mut size = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut size,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..size as usize]);
    Path::new(&full)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
}
