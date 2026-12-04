use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::thread;

use libpulse_binding::callbacks::ListResult;
use libpulse_binding::context::{Context, FlagSet as ContextFlagSet, State as ContextState};
use libpulse_binding::mainloop::standard::{IterateResult, Mainloop};
use libpulse_binding::operation::{Operation, State as OpState};
use libpulse_binding::proplist::{Proplist, properties};
use libpulse_binding::volume::{ChannelVolumes, Volume};
use tracing::{debug, warn};

use crate::{AudioBackend, AudioDevice, AudioError, AudioSession};

enum Cmd {
    ListSessions(Sender<Result<Vec<AudioSession>, AudioError>>),
    ListDevices(Sender<Result<Vec<AudioDevice>, AudioError>>),
    SetSessionVolume(u32, f32, Sender<Result<(), AudioError>>),
    SetSessionMute(u32, bool, Sender<Result<(), AudioError>>),
    SetDeviceVolume(String, f32, Sender<Result<(), AudioError>>),
    SetMasterVolume(f32, Sender<Result<(), AudioError>>),
    SetMicVolume(f32, Sender<Result<(), AudioError>>),
    Shutdown,
}

/// Linux audio backend using `libpulse-binding`.
/// Works seamlessly on both PipeWire (`pipewire-pulse`) and PulseAudio.
pub struct PulseAudioBackend {
    tx: Sender<Cmd>,
}

impl PulseAudioBackend {
    pub fn new() -> Result<Self, AudioError> {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), AudioError>>();

        thread::Builder::new()
            .name("rustydeej-pulse".to_string())
            .spawn(move || {
                let mut worker = match PulseWorker::connect() {
                    Ok(w) => {
                        let _ = init_tx.send(Ok(()));
                        w
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                while let Ok(cmd) = rx.recv() {
                    if let Err(e) = worker.ensure_connected() {
                        reply_err(cmd, e);
                        continue;
                    }

                    match cmd {
                        Cmd::ListSessions(reply) => {
                            let _ = reply.send(worker.list_sessions());
                        }
                        Cmd::ListDevices(reply) => {
                            let _ = reply.send(worker.list_devices());
                        }
                        Cmd::SetSessionVolume(idx, vol, reply) => {
                            let _ = reply.send(worker.set_session_volume(idx, vol));
                        }
                        Cmd::SetSessionMute(idx, muted, reply) => {
                            let _ = reply.send(worker.set_session_mute(idx, muted));
                        }
                        Cmd::SetDeviceVolume(id, vol, reply) => {
                            let _ = reply.send(worker.set_device_volume(&id, vol));
                        }
                        Cmd::SetMasterVolume(vol, reply) => {
                            let _ = reply.send(worker.set_master_volume(vol));
                        }
                        Cmd::SetMicVolume(vol, reply) => {
                            let _ = reply.send(worker.set_mic_volume(vol));
                        }
                        Cmd::Shutdown => break,
                    }
                }
            })
            .map_err(|e| AudioError::Unavailable(format!("failed to spawn pulse thread: {e}")))?;

        init_rx
            .recv()
            .map_err(|_| AudioError::Unavailable("pulse thread exited during init".to_string()))??;

        Ok(Self { tx })
    }
}

impl Drop for PulseAudioBackend {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

impl AudioBackend for PulseAudioBackend {
    fn list_sessions(&mut self) -> Result<Vec<AudioSession>, AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::ListSessions(tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn list_devices(&mut self) -> Result<Vec<AudioDevice>, AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::ListDevices(tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn set_session_volume(&mut self, session_id: &str, volume: f32) -> Result<(), AudioError> {
        let idx = session_id
            .parse::<u32>()
            .map_err(|_| AudioError::OperationFailed(format!("invalid session id: {session_id}")))?;
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetSessionVolume(idx, volume, tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn set_session_mute(&mut self, session_id: &str, muted: bool) -> Result<(), AudioError> {
        let idx = session_id
            .parse::<u32>()
            .map_err(|_| AudioError::OperationFailed(format!("invalid session id: {session_id}")))?;
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetSessionMute(idx, muted, tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn set_device_volume(&mut self, device_id: &str, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetDeviceVolume(device_id.to_string(), volume, tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn set_master_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetMasterVolume(volume, tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }

    fn set_mic_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::SetMicVolume(volume, tx))
            .map_err(|_| AudioError::Unavailable("pulse worker stopped".into()))?;
        rx.recv()
            .map_err(|_| AudioError::Unavailable("pulse worker dropped reply".into()))?
    }
}

fn reply_err(cmd: Cmd, err: AudioError) {
    match cmd {
        Cmd::ListSessions(tx) => {
            let _ = tx.send(Err(err));
        }
        Cmd::ListDevices(tx) => {
            let _ = tx.send(Err(err));
        }
        Cmd::SetSessionVolume(_, _, tx)
        | Cmd::SetSessionMute(_, _, tx)
        | Cmd::SetDeviceVolume(_, _, tx)
        | Cmd::SetMasterVolume(_, tx)
        | Cmd::SetMicVolume(_, tx) => {
            let _ = tx.send(Err(err));
        }
        Cmd::Shutdown => {}
    }
}

struct PulseWorker {
    // IMPORTANT: `context` MUST be declared before `mainloop` so Rust drops
    // `context` first (libpulse requires the context to be freed while its
    // mainloop is still alive).
    context: Context,
    mainloop: Mainloop,
    session_channels: HashMap<u32, u8>,
    sink_channels: HashMap<String, u8>,
    source_channels: HashMap<String, u8>,
    default_sink: Option<String>,
    default_source: Option<String>,
}

impl Drop for PulseWorker {
    fn drop(&mut self) {
        self.context.disconnect();
    }
}

impl PulseWorker {
    fn connect() -> Result<Self, AudioError> {
        let mut proplist = Proplist::new()
            .ok_or_else(|| AudioError::Unavailable("failed to create PulseAudio proplist".into()))?;
        let _ = proplist.set_str(properties::APPLICATION_NAME, "RustyDeej");

        let mut mainloop = Mainloop::new()
            .ok_or_else(|| AudioError::Unavailable("failed to create PulseAudio mainloop".into()))?;

        let mut context = Context::new_with_proplist(&mainloop, "RustyDeej", &proplist)
            .ok_or_else(|| AudioError::Unavailable("failed to create PulseAudio context".into()))?;

        context
            .connect(None, ContextFlagSet::NOFLAGS, None)
            .map_err(|e| AudioError::Unavailable(format!("PulseAudio connect failed: {e}")))?;

        loop {
            match mainloop.iterate(true) {
                IterateResult::Quit(_) | IterateResult::Err(_) => {
                    return Err(AudioError::Unavailable(
                        "PulseAudio mainloop error during connect".into(),
                    ));
                }
                IterateResult::Success(_) => {}
            }

            match context.get_state() {
                ContextState::Ready => break,
                ContextState::Failed | ContextState::Terminated => {
                    return Err(AudioError::Unavailable(
                        "PulseAudio connection failed or terminated".into(),
                    ));
                }
                _ => {}
            }
        }

        let mut worker = Self {
            mainloop,
            context,
            session_channels: HashMap::new(),
            sink_channels: HashMap::new(),
            source_channels: HashMap::new(),
            default_sink: None,
            default_source: None,
        };
        let _ = worker.refresh_server_info();
        let _ = worker.list_devices();
        Ok(worker)
    }

    fn ensure_connected(&mut self) -> Result<(), AudioError> {
        match self.context.get_state() {
            ContextState::Ready => Ok(()),
            state => {
                warn!(?state, "PulseAudio context not ready; attempting reconnect");
                *self = Self::connect()?;
                Ok(())
            }
        }
    }

    fn wait_op<T: ?Sized>(&mut self, op: Operation<T>) -> Result<(), AudioError> {
        while op.get_state() == OpState::Running {
            match self.mainloop.iterate(true) {
                IterateResult::Quit(_) | IterateResult::Err(_) => {
                    return Err(AudioError::OperationFailed(
                        "PulseAudio mainloop iteration failed".into(),
                    ));
                }
                IterateResult::Success(_) => {}
            }
        }
        Ok(())
    }

    fn refresh_server_info(&mut self) -> Result<(), AudioError> {
        let defaults: Rc<RefCell<(Option<String>, Option<String>)>> =
            Rc::new(RefCell::new((None, None)));
        let defaults_cb = Rc::clone(&defaults);

        let op = self.context.introspect().get_server_info(move |info| {
            let mut d = defaults_cb.borrow_mut();
            d.0 = info.default_sink_name.as_ref().map(|s| s.to_string());
            d.1 = info.default_source_name.as_ref().map(|s| s.to_string());
        });
        self.wait_op(op)?;

        let (sink, source) = defaults.borrow().clone();
        self.default_sink = sink;
        self.default_source = source;
        Ok(())
    }

    fn list_sessions(&mut self) -> Result<Vec<AudioSession>, AudioError> {
        let sessions: Rc<RefCell<Vec<(AudioSession, u8)>>> = Rc::new(RefCell::new(Vec::new()));
        let sessions_cb = Rc::clone(&sessions);

        let op = self
            .context
            .introspect()
            .get_sink_input_info_list(move |res| {
                if let ListResult::Item(info) = res {
                    let app_name = info
                        .proplist
                        .get_str(properties::APPLICATION_PROCESS_BINARY)
                        .or_else(|| info.proplist.get_str(properties::APPLICATION_NAME))
                        .or_else(|| info.proplist.get_str(properties::MEDIA_NAME))
                        .unwrap_or_else(|| format!("stream-{}", info.index));

                    let pid = info
                        .proplist
                        .get_str(properties::APPLICATION_PROCESS_ID)
                        .and_then(|s| s.parse::<u32>().ok());

                    let is_system_sounds = info
                        .proplist
                        .get_str(properties::MEDIA_ROLE)
                        .is_some_and(|r| r == "event");

                    let vol = (info.volume.avg().0 as f32 / Volume::NORMAL.0 as f32).clamp(0.0, 1.5);
                    let channels = info.volume.len().max(1);

                    sessions_cb.borrow_mut().push((
                        AudioSession {
                            id: info.index.to_string(),
                            app_name,
                            pid,
                            volume: vol,
                            muted: info.mute,
                            is_system_sounds,
                        },
                        channels,
                    ));
                }
            });
        self.wait_op(op)?;

        let mut out = Vec::new();
        self.session_channels.clear();
        for (session, channels) in sessions.borrow().iter() {
            if let Ok(idx) = session.id.parse::<u32>() {
                self.session_channels.insert(idx, *channels);
            }
            out.push(session.clone());
        }
        Ok(out)
    }

    fn list_devices(&mut self) -> Result<Vec<AudioDevice>, AudioError> {
        let _ = self.refresh_server_info();
        let default_sink = self.default_sink.clone();
        let default_source = self.default_source.clone();

        let sinks: Rc<RefCell<Vec<(AudioDevice, u8)>>> = Rc::new(RefCell::new(Vec::new()));
        let sinks_cb = Rc::clone(&sinks);
        let ds = default_sink.clone();

        let op = self.context.introspect().get_sink_info_list(move |res| {
            if let ListResult::Item(info) = res {
                let id = info.name.as_ref().map(|s| s.to_string()).unwrap_or_default();
                let name = info
                    .description
                    .as_ref()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| id.clone());
                let vol = (info.volume.avg().0 as f32 / Volume::NORMAL.0 as f32).clamp(0.0, 1.5);
                let channels = info.volume.len().max(1);
                let is_default = ds.as_deref() == Some(id.as_str());
                sinks_cb.borrow_mut().push((
                    AudioDevice {
                        id,
                        name,
                        is_input: false,
                        is_default,
                        volume: vol,
                        muted: info.mute,
                    },
                    channels,
                ));
            }
        });
        self.wait_op(op)?;

        let sources: Rc<RefCell<Vec<(AudioDevice, u8)>>> = Rc::new(RefCell::new(Vec::new()));
        let sources_cb = Rc::clone(&sources);
        let dsrc = default_source.clone();

        let op = self.context.introspect().get_source_info_list(move |res| {
            if let ListResult::Item(info) = res {
                // Skip output monitor sources so microphones stay clean.
                if info.monitor_of_sink.is_some() {
                    return;
                }
                let id = info.name.as_ref().map(|s| s.to_string()).unwrap_or_default();
                let name = info
                    .description
                    .as_ref()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| id.clone());
                let vol = (info.volume.avg().0 as f32 / Volume::NORMAL.0 as f32).clamp(0.0, 1.5);
                let channels = info.volume.len().max(1);
                let is_default = dsrc.as_deref() == Some(id.as_str());
                sources_cb.borrow_mut().push((
                    AudioDevice {
                        id,
                        name,
                        is_input: true,
                        is_default,
                        volume: vol,
                        muted: info.mute,
                    },
                    channels,
                ));
            }
        });
        self.wait_op(op)?;

        let mut out = Vec::new();
        self.sink_channels.clear();
        for (dev, ch) in sinks.borrow().iter() {
            self.sink_channels.insert(dev.id.clone(), *ch);
            out.push(dev.clone());
        }
        self.source_channels.clear();
        for (dev, ch) in sources.borrow().iter() {
            self.source_channels.insert(dev.id.clone(), *ch);
            out.push(dev.clone());
        }
        Ok(out)
    }

    fn set_session_volume(&mut self, index: u32, volume: f32) -> Result<(), AudioError> {
        let channels = *self.session_channels.get(&index).unwrap_or(&2);
        let cv = make_channel_volumes(channels, volume);
        let op = self
            .context
            .introspect()
            .set_sink_input_volume(index, &cv, None);
        self.wait_op(op)
    }

    fn set_session_mute(&mut self, index: u32, muted: bool) -> Result<(), AudioError> {
        let op = self
            .context
            .introspect()
            .set_sink_input_mute(index, muted, None);
        self.wait_op(op)
    }

    fn set_device_volume(&mut self, device_id: &str, volume: f32) -> Result<(), AudioError> {
        if let Some(&ch) = self.sink_channels.get(device_id) {
            let cv = make_channel_volumes(ch, volume);
            let op = self
                .context
                .introspect()
                .set_sink_volume_by_name(device_id, &cv, None);
            return self.wait_op(op);
        }
        if let Some(&ch) = self.source_channels.get(device_id) {
            let cv = make_channel_volumes(ch, volume);
            let op = self
                .context
                .introspect()
                .set_source_volume_by_name(device_id, &cv, None);
            return self.wait_op(op);
        }
        debug!(device_id, "Unknown device id; refreshing device list");
        let _ = self.list_devices();
        Ok(())
    }

    fn set_master_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let sink_name = self
            .default_sink
            .clone()
            .unwrap_or_else(|| "@DEFAULT_SINK@".to_string());
        let channels = *self.sink_channels.get(&sink_name).unwrap_or(&2);
        let cv = make_channel_volumes(channels, volume);
        let op = self
            .context
            .introspect()
            .set_sink_volume_by_name(&sink_name, &cv, None);
        self.wait_op(op)
    }

    fn set_mic_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        let source_name = self
            .default_source
            .clone()
            .unwrap_or_else(|| "@DEFAULT_SOURCE@".to_string());
        let channels = *self.source_channels.get(&source_name).unwrap_or(&1);
        let cv = make_channel_volumes(channels, volume);
        let op = self
            .context
            .introspect()
            .set_source_volume_by_name(&source_name, &cv, None);
        self.wait_op(op)
    }
}

fn make_channel_volumes(channels: u8, normalized: f32) -> ChannelVolumes {
    let raw = (normalized.clamp(0.0, 1.0) * Volume::NORMAL.0 as f32).round() as u32;
    let mut cv = ChannelVolumes::default();
    cv.set(channels.max(1), Volume(raw));
    cv
}
