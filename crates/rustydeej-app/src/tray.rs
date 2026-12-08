use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Debug, Clone)]
pub enum TrayEvent {
    ShowWindow,
    SelectProfile(String),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayState {
    pub connected: bool,
    pub port_name: Option<String>,
    pub profiles: Vec<String>,
    pub active_profile: String,
}

/// Generate a crisp 32x32 procedural mixer icon as RGBA bytes.
/// Green accent when connected, amber accent when scanning.
pub(crate) fn generate_icon_rgba(connected: bool) -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];

    let accent = if connected {
        [76u8, 217, 115, 255] // green
    } else {
        [242u8, 178, 64, 255] // amber
    };
    let track = [140u8, 150, 170, 220];
    let bg = [26u8, 29, 38, 255];

    let mut set_px = |x: usize, y: usize, col: [u8; 4]| {
        if x < W && y < H {
            let idx = (y * W + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    };

    // Rounded background square
    for y in 2..30 {
        for x in 2..30 {
            let corner = (x <= 4 || x >= 27) && (y <= 4 || y >= 27);
            if !corner {
                set_px(x, y, bg);
            }
        }
    }

    // Three vertical slider tracks + knobs at different heights
    let sliders: [(usize, usize); 3] = [(8, 11), (16, 19), (24, 13)];
    for (cx, knob_y) in sliders {
        for y in 7..25 {
            set_px(cx - 1, y, track);
            set_px(cx, y, track);
        }
        // Highlighted filled portion below knob
        for y in knob_y..25 {
            set_px(cx - 1, y, accent);
            set_px(cx, y, accent);
        }
        // Knob cap
        for dy in 0..3 {
            for dx in 0..6 {
                set_px(cx + dx - 3, knob_y + dy - 1, [245, 248, 255, 255]);
            }
        }
    }

    rgba
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::blocking::TrayMethods;
    use ksni::menu::{RadioGroup, RadioItem, StandardItem};
    use ksni::{Icon, MenuItem, OfflineReason, Tray};
    use tracing::{info, warn};

    struct LinuxTray {
        state: TrayState,
        tx: Sender<TrayEvent>,
    }

    fn rgba_to_argb(rgba: Vec<u8>) -> Vec<u8> {
        let mut argb = Vec::with_capacity(rgba.len());
        for px in rgba.chunks_exact(4) {
            argb.push(px[3]);
            argb.push(px[0]);
            argb.push(px[1]);
            argb.push(px[2]);
        }
        argb
    }

    impl Tray for LinuxTray {
        fn id(&self) -> String {
            "rustydeej".to_string()
        }

        fn title(&self) -> String {
            if let Some(port) = &self.state.port_name {
                format!("RustyDeej ({port})")
            } else {
                "RustyDeej (Scanning...)".to_string()
            }
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            vec![Icon {
                width: 32,
                height: 32,
                data: rgba_to_argb(generate_icon_rgba(self.state.connected)),
            }]
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            let _ = self.tx.send(TrayEvent::ShowWindow);
        }

        fn watcher_online(&self) {
            info!("StatusNotifierWatcher is online; tray icon registered");
        }

        fn watcher_offline(&self, reason: OfflineReason) -> bool {
            warn!("StatusNotifierWatcher offline ({reason:?}); will re-register when it returns");
            // Return true to keep the service alive and retry on watcher reappearance.
            true
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let status_text = if let Some(port) = &self.state.port_name {
                format!("Connected: {port}")
            } else {
                "Scanning for Nano...".to_string()
            };

            let selected_idx = self
                .state
                .profiles
                .iter()
                .position(|p| p == &self.state.active_profile)
                .unwrap_or(0);

            let profile_options: Vec<RadioItem> = self
                .state
                .profiles
                .iter()
                .map(|name| RadioItem {
                    label: name.clone(),
                    ..Default::default()
                })
                .collect();

            vec![
                StandardItem {
                    label: status_text,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Open RustyDeej".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayEvent::ShowWindow);
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                RadioGroup {
                    selected: selected_idx,
                    select: Box::new(|this: &mut Self, idx| {
                        if let Some(name) = this.state.profiles.get(idx).cloned() {
                            this.state.active_profile = name.clone();
                            let _ = this.tx.send(TrayEvent::SelectProfile(name));
                        }
                    }),
                    options: profile_options,
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Quit".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayEvent::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    pub struct TrayHandle {
        handle: Option<ksni::blocking::Handle<LinuxTray>>,
        last_state: TrayState,
    }

    impl TrayHandle {
        pub fn spawn(initial: TrayState) -> (Self, Receiver<TrayEvent>) {
            let (tx, rx) = mpsc::channel();
            let tray = LinuxTray {
                state: initial.clone(),
                tx,
            };
            // `assume_sni_available` makes a not-yet-running watcher (e.g. Noctalia
            // still starting under niri) a soft error: ksni stays alive and
            // re-registers automatically once the watcher appears, instead of
            // `spawn()` failing permanently here.
            let handle = match tray.assume_sni_available(true).spawn() {
                Ok(h) => Some(h),
                Err(err) => {
                    warn!("System tray unavailable: {err}");
                    None
                }
            };
            (
                Self {
                    handle,
                    last_state: initial,
                },
                rx,
            )
        }

        pub fn update(&mut self, state: TrayState) {
            if self.last_state == state {
                return;
            }
            self.last_state = state.clone();
            if let Some(h) = &self.handle {
                h.update(|tray| {
                    tray.state = state;
                });
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::thread;
    use tracing::warn;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem as WinMenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct TrayHandle {
        _tray: Option<TrayIcon>,
        last_state: TrayState,
    }

    impl TrayHandle {
        pub fn spawn(initial: TrayState) -> (Self, Receiver<TrayEvent>) {
            let (tx, rx) = mpsc::channel();

            let menu = Menu::new();
            let open_item = WinMenuItem::with_id("open", "Open RustyDeej", true, None);
            let quit_item = WinMenuItem::with_id("quit", "Quit", true, None);
            let _ = menu.append(&open_item);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&quit_item);

            let icon = Icon::from_rgba(generate_icon_rgba(initial.connected), 32, 32).ok();

            let tray = icon.and_then(|ic| {
                TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_tooltip("RustyDeej")
                    .with_icon(ic)
                    .build()
                    .map_err(|e| warn!("Failed to create Windows tray icon: {e}"))
                    .ok()
            });

            if tray.is_some() {
                let tx_menu = tx.clone();
                let _ = thread::Builder::new()
                    .name("rustydeej-tray-events".into())
                    .spawn(move || {
                        let menu_rx = MenuEvent::receiver();
                        let tray_rx = TrayIconEvent::receiver();
                        loop {
                            if let Ok(ev) = menu_rx.try_recv() {
                                match ev.id.0.as_str() {
                                    "open" => {
                                        let _ = tx_menu.send(TrayEvent::ShowWindow);
                                    }
                                    "quit" => {
                                        let _ = tx_menu.send(TrayEvent::Quit);
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                            if let Ok(TrayIconEvent::DoubleClick { .. }) = tray_rx.try_recv() {
                                let _ = tx_menu.send(TrayEvent::ShowWindow);
                            }
                            thread::sleep(std::time::Duration::from_millis(50));
                        }
                    });
            }

            (
                Self {
                    _tray: tray,
                    last_state: initial,
                },
                rx,
            )
        }

        pub fn update(&mut self, state: TrayState) {
            if self.last_state == state {
                return;
            }
            self.last_state = state;
            if let Some(tray) = &self._tray {
                if let Ok(ic) = Icon::from_rgba(generate_icon_rgba(self.last_state.connected), 32, 32) {
                    let _ = tray.set_icon(Some(ic));
                }
                let tip = match &self.last_state.port_name {
                    Some(p) => format!("RustyDeej ({p})"),
                    None => "RustyDeej (Scanning...)".to_string(),
                };
                let _ = tray.set_tooltip(Some(tip));
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod platform {
    use super::*;

    pub struct TrayHandle;

    impl TrayHandle {
        pub fn spawn(_initial: TrayState) -> (Self, Receiver<TrayEvent>) {
            let (_tx, rx) = mpsc::channel();
            (Self, rx)
        }

        pub fn update(&mut self, _state: TrayState) {}
    }
}

pub use platform::TrayHandle;
