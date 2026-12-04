use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustydeej_audio::{AudioBackend, create_default_backend};
use rustydeej_core::{AppConfig, AudioDevice, AudioSession, MixerEngine};
use rustydeej_hw::SerialDevice;
use tracing::{debug, info, warn};

const SESSION_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct LiveSnapshot {
    pub connected: bool,
    pub port_name: Option<String>,
    pub firmware_version: Option<u8>,
    pub num_sliders: usize,
    pub num_buttons: usize,
    /// Latest normalized slider values (`0.0..=1.0`) directly from hardware.
    pub slider_values: Vec<f32>,
    pub sessions: Vec<AudioSession>,
    pub devices: Vec<AudioDevice>,
    pub last_error: Option<String>,
}

impl Default for LiveSnapshot {
    fn default() -> Self {
        Self {
            connected: false,
            port_name: None,
            firmware_version: None,
            num_sliders: 5,
            num_buttons: 0,
            slider_values: vec![0.0; 5],
            sessions: Vec::new(),
            devices: Vec::new(),
            last_error: None,
        }
    }
}

pub enum EngineCommand {
    UpdateConfig(AppConfig),
    RefreshAudio,
    Shutdown,
}

#[derive(Clone)]
pub struct RuntimeHandle {
    pub snapshot: Arc<Mutex<LiveSnapshot>>,
    pub revision: Arc<AtomicU64>,
    pub cmd_tx: Sender<EngineCommand>,
}

impl RuntimeHandle {
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> LiveSnapshot {
        self.snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_config(&self, config: AppConfig) {
        let _ = self.cmd_tx.send(EngineCommand::UpdateConfig(config));
    }

    pub fn refresh_audio(&self) {
        let _ = self.cmd_tx.send(EngineCommand::RefreshAudio);
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
    }
}

/// Spawn the background hardware + audio mixer worker thread.
pub fn spawn_runtime(initial_config: AppConfig) -> RuntimeHandle {
    let initial_sliders = initial_config
        .active_profile()
        .map(|p| p.channels.len())
        .unwrap_or(5)
        .max(1);

    let snapshot = Arc::new(Mutex::new(LiveSnapshot {
        num_sliders: initial_sliders,
        slider_values: vec![0.0; initial_sliders],
        ..Default::default()
    }));

    let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();
    let snap_bg = Arc::clone(&snapshot);
    let revision = Arc::new(AtomicU64::new(1));
    let rev_bg = Arc::clone(&revision);

    let _ = thread::Builder::new()
        .name("rustydeej-runtime".to_string())
        .spawn(move || {
            run_worker(initial_config, snap_bg, rev_bg, cmd_rx);
        });

    RuntimeHandle {
        snapshot,
        revision,
        cmd_tx,
    }
}

fn run_worker(
    initial_config: AppConfig,
    snapshot: Arc<Mutex<LiveSnapshot>>,
    revision: Arc<AtomicU64>,
    cmd_rx: Receiver<EngineCommand>,
) {
    let mut audio: Option<Box<dyn AudioBackend>> = match create_default_backend() {
        Ok(b) => {
            info!("Connected to OS audio backend");
            Some(b)
        }
        Err(err) => {
            warn!("Audio backend unavailable on startup: {err}");
            if let Ok(mut s) = snapshot.lock() {
                s.last_error = Some(format!("Audio backend unavailable: {err}"));
            }
            revision.fetch_add(1, Ordering::Relaxed);
            None
        }
    };

    let mut engine = MixerEngine::new(initial_config);
    let mut sessions = Vec::new();
    let mut devices = Vec::new();

    refresh_audio_state(&mut audio, &mut sessions, &mut devices, &snapshot, &revision);
    let mut last_refresh = Instant::now();

    loop {
        if drain_commands(
            &cmd_rx,
            &mut engine,
            &mut audio,
            &mut sessions,
            &mut devices,
            &snapshot,
            &revision,
        ) {
            return;
        }

        // Try to reconnect audio backend if it wasn't ready earlier.
        if audio.is_none()
            && let Ok(b) = create_default_backend()
        {
            info!("Reconnected to OS audio backend");
            audio = Some(b);
            if let Ok(mut s) = snapshot.lock() {
                s.last_error = None;
            }
            revision.fetch_add(1, Ordering::Relaxed);
            refresh_audio_state(&mut audio, &mut sessions, &mut devices, &snapshot, &revision);
        }

        match SerialDevice::discover() {
            Ok(mut device) => {
                let hello = device.info.hello.clone();
                let port_name = device.info.port_name.clone();
                info!(
                    port = %port_name,
                    sliders = hello.num_sliders,
                    buttons = hello.num_buttons,
                    "Connected to RustyDeej hardware"
                );

                if let Some(profile) = engine.config_mut().active_profile_mut() {
                    profile.ensure_sliders(hello.num_sliders);
                }
                engine.reset_sync_state();

                if let Ok(mut s) = snapshot.lock() {
                    s.connected = true;
                    s.port_name = Some(port_name);
                    s.firmware_version = Some(hello.protocol_version);
                    s.num_sliders = hello.num_sliders;
                    s.num_buttons = hello.num_buttons;
                    if s.slider_values.len() != hello.num_sliders {
                        s.slider_values.resize(hello.num_sliders, 0.0);
                    }
                    s.last_error = None;
                }
                revision.fetch_add(1, Ordering::Relaxed);

                refresh_audio_state(&mut audio, &mut sessions, &mut devices, &snapshot, &revision);
                last_refresh = Instant::now();

                loop {
                    if drain_commands(
                        &cmd_rx,
                        &mut engine,
                        &mut audio,
                        &mut sessions,
                        &mut devices,
                        &snapshot,
                        &revision,
                    ) {
                        return;
                    }

                    match device.read_next_state() {
                        Ok(state) => {
                            if last_refresh.elapsed() >= SESSION_REFRESH_INTERVAL {
                                refresh_audio_state(
                                    &mut audio,
                                    &mut sessions,
                                    &mut devices,
                                    &snapshot,
                                    &revision,
                                );
                                last_refresh = Instant::now();
                            }

                            let normalized = state.normalized_sliders();
                            let changed = if let Ok(mut s) = snapshot.lock() {
                                if s.slider_values != normalized {
                                    s.slider_values = normalized;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };
                            if changed {
                                revision.fetch_add(1, Ordering::Relaxed);
                            }

                            let actions = engine.process(&state, &sessions, &devices);
                            if !actions.is_empty()
                                && let Some(backend) = audio.as_mut()
                            {
                                debug!(count = actions.len(), "Applying audio actions");
                                if let Err(err) = backend.apply_actions(&actions) {
                                    warn!("Failed to apply audio actions: {err}");
                                }
                            }
                        }
                        Err(err) => {
                            warn!("Device disconnected ({err}); re-scanning...");
                            if let Ok(mut s) = snapshot.lock() {
                                s.connected = false;
                                s.port_name = None;
                            }
                            revision.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                    }
                }
            }
            Err(_) => {
                if last_refresh.elapsed() >= SESSION_REFRESH_INTERVAL {
                    refresh_audio_state(
                        &mut audio,
                        &mut sessions,
                        &mut devices,
                        &snapshot,
                        &revision,
                    );
                    last_refresh = Instant::now();
                }

                // Sleep in short increments so GUI commands remain responsive while disconnected.
                for _ in 0..10 {
                    if drain_commands(
                        &cmd_rx,
                        &mut engine,
                        &mut audio,
                        &mut sessions,
                        &mut devices,
                        &snapshot,
                        &revision,
                    ) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(150));
                }
            }
        }
    }
}

fn drain_commands(
    cmd_rx: &Receiver<EngineCommand>,
    engine: &mut MixerEngine,
    audio: &mut Option<Box<dyn AudioBackend>>,
    sessions: &mut Vec<AudioSession>,
    devices: &mut Vec<AudioDevice>,
    snapshot: &Arc<Mutex<LiveSnapshot>>,
    revision: &Arc<AtomicU64>,
) -> bool {
    while let Ok(cmd) = cmd_rx.try_recv() {
        match cmd {
            EngineCommand::UpdateConfig(cfg) => {
                engine.set_config(cfg);
            }
            EngineCommand::RefreshAudio => {
                refresh_audio_state(audio, sessions, devices, snapshot, revision);
            }
            EngineCommand::Shutdown => return true,
        }
    }
    false
}

fn refresh_audio_state(
    audio: &mut Option<Box<dyn AudioBackend>>,
    sessions: &mut Vec<AudioSession>,
    devices: &mut Vec<AudioDevice>,
    snapshot: &Arc<Mutex<LiveSnapshot>>,
    revision: &Arc<AtomicU64>,
) {
    let Some(backend) = audio.as_mut() else {
        return;
    };

    if let Ok(s) = backend.list_sessions() {
        *sessions = s;
    }
    if let Ok(d) = backend.list_devices() {
        *devices = d;
    }

    if let Ok(mut snap) = snapshot.lock() {
        let changed = snap.sessions != *sessions || snap.devices != *devices;
        if changed {
            snap.sessions = sessions.clone();
            snap.devices = devices.clone();
            revision.fetch_add(1, Ordering::Relaxed);
        }
    }
}
