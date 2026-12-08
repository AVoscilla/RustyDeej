use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use iced::stream;
use iced::widget::{
    Space, button, canvas, checkbox, column, container, mouse_area, overlay::menu, pick_list,
    row, rule, scrollable, slider, stack, text, text_input, vertical_slider,
};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Padding, Point, Shadow, Size, Subscription,
    Task, Theme, Vector, event, mouse, window,
};
use rustydeej_core::{
    AppConfig, CustomTheme, MAX_PROFILE_NAME_LEN, MAX_PROFILES, ProfileConfig, Target,
    ThemeChoice, VolumeCurve, format_hex_rgb, parse_hex_rgb,
};
use tracing::warn;

use crate::autostart;
use crate::color_picker::{self, Hsv, hsv_to_rgb, rgb_to_hsv};
use crate::runtime::{LiveSnapshot, RuntimeHandle};
use crate::tray::{TrayEvent, TrayHandle, TrayState, generate_icon_rgba};
use crate::update::{self, UpdateStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Mixer,
    Settings,
    ThemeEditor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorRole {
    Background,
    Text,
    Primary,
    Success,
    Danger,
}

impl ColorRole {
    const ALL: [Self; 5] = [
        Self::Background,
        Self::Text,
        Self::Primary,
        Self::Success,
        Self::Danger,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Background => "Background",
            Self::Text => "Text",
            Self::Primary => "Primary / Accent",
            Self::Success => "Success / Connected",
            Self::Danger => "Danger / Error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeSelection {
    BuiltIn(ThemeChoice),
    Custom(String),
}

impl ThemeSelection {
    fn to_iced(self, custom_themes: &[CustomTheme]) -> Theme {
        match self {
            Self::BuiltIn(choice) => builtin_to_iced(choice),
            Self::Custom(name) => custom_themes
                .iter()
                .find(|t| t.name == name)
                .map(custom_to_iced)
                .unwrap_or(Theme::TokyoNight),
        }
    }
}

impl fmt::Display for ThemeSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn(ThemeChoice::TokyoNight) => write!(f, "Tokyo Night"),
            Self::BuiltIn(ThemeChoice::CatppuccinMocha) => write!(f, "Catppuccin Mocha"),
            Self::BuiltIn(ThemeChoice::Dark) => write!(f, "Dark"),
            Self::BuiltIn(ThemeChoice::Light) => write!(f, "Light"),
            Self::Custom(name) => write!(f, "{name} (Custom)"),
        }
    }
}

fn builtin_to_iced(choice: ThemeChoice) -> Theme {
    match choice {
        ThemeChoice::TokyoNight => Theme::TokyoNight,
        ThemeChoice::CatppuccinMocha => Theme::CatppuccinMocha,
        ThemeChoice::Dark => Theme::Dark,
        ThemeChoice::Light => Theme::Light,
    }
}

fn hex_to_color(hex: &str, fallback: Color) -> Color {
    match parse_hex_rgb(hex) {
        Some([r, g, b]) => Color::from_rgb8(r, g, b),
        None => fallback,
    }
}

fn color_to_hex(c: Color) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format_hex_rgb([r, g, b])
}

fn custom_to_iced(ct: &CustomTheme) -> Theme {
    let base = iced::theme::Palette::DARK;
    let palette = iced::theme::Palette {
        background: hex_to_color(&ct.background, base.background),
        text: hex_to_color(&ct.text, base.text),
        primary: hex_to_color(&ct.primary, base.primary),
        success: hex_to_color(&ct.success, base.success),
        warning: base.warning,
        danger: hex_to_color(&ct.danger, base.danger),
    };
    Theme::custom(ct.name.clone(), palette)
}

fn preset_draft_from_builtin(choice: ThemeChoice, name: &str) -> CustomTheme {
    let p = builtin_to_iced(choice).palette();
    CustomTheme {
        name: name.to_string(),
        background: color_to_hex(p.background),
        text: color_to_hex(p.text),
        primary: color_to_hex(p.primary),
        success: color_to_hex(p.success),
        danger: color_to_hex(p.danger),
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    Tray(TrayEvent),
    Noop,
    WindowOpened(window::Id),
    WindowResized(window::Id, Size),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    QuitApp,
    ToggleSettings,
    OpenThemeEditor,
    ToggleAutostart(bool),
    RefreshAudio,
    SelectTheme(ThemeSelection),
    SelectColorRole(ColorRole),
    ThemeDraftNameChanged(String),
    ThemeDraftHexChanged(String),
    ThemeDraftSvChanged(f32, f32),
    ThemeDraftHueChanged(f32),
    ThemeDraftPreviewSlider(f32),
    ThemeDraftLoadPreset(ThemeChoice),
    SaveCustomTheme,
    DeleteCustomTheme(String),
    SelectProfile(String),
    NewProfileNameChanged(String),
    AddProfile,
    DeleteActiveProfile,
    NoiseThresholdChanged(f32),
    DialCardWidthChanged(u16),
    MaxDialsPerRowChanged(u8),
    ChannelLabelChanged(usize, String),
    ToggleInvert(usize, bool),
    ToggleCurve(usize),
    CustomAppInputChanged(usize, String),
    AddCustomApp(usize),
    RemoveTarget(usize, usize),
    ToggleAppsSection,
    ToggleOutputsSection,
    ToggleInputsSection,
    StartDrag(Target, String),
    DragMoved(Point),
    DragHoverSlider(Option<usize>),
    EndDrag,
    RightCustomAppChanged(String),
    GoToSettings,
    CheckUpdates,
    UpdateCheckFinished(Result<UpdateStatus, String>),
    OpenLatestRelease,
}

pub struct RustyDeejApp {
    config_path: PathBuf,
    config: AppConfig,
    runtime: RuntimeHandle,
    snapshot: LiveSnapshot,
    tray: TrayHandle,
    main_window: Option<window::Id>,
    window_width: f32,
    autostart_enabled: bool,
    active_view: ActiveView,
    theme_draft: CustomTheme,
    selected_color_role: ColorRole,
    picker_hsv: Hsv,
    sv_cache: canvas::Cache,
    hue_cache: canvas::Cache,
    preview_slider_pct: f32,
    custom_app_inputs: Vec<String>,
    right_custom_app: String,
    apps_expanded: bool,
    outputs_expanded: bool,
    inputs_expanded: bool,
    dragging_target: Option<(Target, String)>,
    drag_cursor: Option<Point>,
    drag_hover_slider: Option<usize>,
    new_profile_name: String,
    save_error: Option<String>,
    update_status: UpdateStatus,
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1040.0, 640.0),
        exit_on_close_request: false,
        icon: window::icon::from_rgba(generate_icon_rgba(true), 32, 32).ok(),
        ..Default::default()
    }
}

static WATCHER_CTX: OnceLock<(RuntimeHandle, Arc<Mutex<Receiver<TrayEvent>>>)> = OnceLock::new();

pub fn run_gui(
    config_path: PathBuf,
    config: AppConfig,
    runtime: RuntimeHandle,
    start_minimized: bool,
) -> iced::Result {
    let snapshot = runtime.snapshot();
    let mut cfg = config;
    if let Some(profile) = cfg.active_profile_mut() {
        profile.ensure_sliders(snapshot.num_sliders);
    }
    let custom_app_inputs = vec![String::new(); snapshot.num_sliders.max(1)];

    let initial_tray = TrayState {
        connected: snapshot.connected,
        port_name: snapshot.port_name.clone(),
        profiles: cfg.profiles.iter().map(|p| p.name.clone()).collect(),
        active_profile: cfg.active_profile.clone(),
    };
    let (tray, tray_rx) = TrayHandle::spawn(initial_tray);
    let tray_rx = Arc::new(Mutex::new(tray_rx));
    let _ = WATCHER_CTX.set((runtime.clone(), Arc::clone(&tray_rx)));

    let autostart_enabled = autostart::is_enabled();

    let (main_window, startup_task) = if start_minimized {
        (None, Task::none())
    } else {
        let (id, task) = window::open(main_window_settings());
        (Some(id), task.map(Message::WindowOpened))
    };

    // Silently check GitHub Releases for a newer version in the background.
    let startup_task = Task::batch([
        startup_task,
        Task::perform(update::check_latest_release(), Message::UpdateCheckFinished),
    ]);

    let initial_draft = cfg
        .active_custom_theme
        .as_ref()
        .and_then(|name| cfg.custom_themes.iter().find(|t| &t.name == name).cloned())
        .unwrap_or_else(|| preset_draft_from_builtin(cfg.theme, "My Custom Theme"));
    let initial_hsv = rgb_to_hsv(
        parse_hex_rgb(&initial_draft.primary).unwrap_or([122, 162, 247]),
    );

    let app = RustyDeejApp {
        config_path,
        config: cfg,
        runtime,
        snapshot,
        tray,
        main_window,
        window_width: 1040.0,
        autostart_enabled,
        active_view: ActiveView::Mixer,
        theme_draft: initial_draft,
        selected_color_role: ColorRole::Primary,
        picker_hsv: initial_hsv,
        sv_cache: canvas::Cache::new(),
        hue_cache: canvas::Cache::new(),
        preview_slider_pct: 68.0,
        custom_app_inputs,
        right_custom_app: String::new(),
        apps_expanded: true,
        outputs_expanded: true,
        inputs_expanded: true,
        dragging_target: None,
        drag_cursor: None,
        drag_hover_slider: None,
        new_profile_name: String::new(),
        save_error: None,
        update_status: UpdateStatus::Unknown,
    };

    let cell = Mutex::new(Some((app, startup_task)));
    iced::daemon(
        move || {
            cell.lock()
                .expect("boot mutex poisoned")
                .take()
                .expect("iced boot called once")
        },
        RustyDeejApp::update,
        RustyDeejApp::view,
    )
    .title(RustyDeejApp::title)
    .subscription(RustyDeejApp::subscription)
    .theme(RustyDeejApp::theme)
    .run()
}

impl RustyDeejApp {
    fn title(&self, _window: window::Id) -> String {
        if let Some(port) = &self.snapshot.port_name {
            format!("RustyDeej — Connected ({port})")
        } else {
            "RustyDeej — Scanning...".to_string()
        }
    }

    fn theme(&self, _window: window::Id) -> Theme {
        if self.active_view == ActiveView::ThemeEditor {
            return custom_to_iced(&self.theme_draft);
        }
        if let Some(name) = &self.config.active_custom_theme
            && self.config.custom_themes.iter().any(|t| &t.name == name)
        {
            return ThemeSelection::Custom(name.clone()).to_iced(&self.config.custom_themes);
        }
        builtin_to_iced(self.config.theme)
    }

    fn subscription(&self) -> Subscription<Message> {
        let change_watcher = Subscription::run(|| {
            stream::channel(16, move |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
                if let Some((runtime, tray_rx)) = WATCHER_CTX.get() {
                    let runtime = runtime.clone();
                    let tray_rx = Arc::clone(tray_rx);
                    std::thread::spawn(move || {
                        let mut last_rev = runtime.revision();
                        loop {
                            std::thread::sleep(Duration::from_millis(50));

                            let rev = runtime.revision();
                            if rev != last_rev {
                                last_rev = rev;
                                if output.try_send(Message::Tick).is_err() && output.is_closed() {
                                    break;
                                }
                            }

                            let mut pending_tray = Vec::new();
                            if let Ok(rx) = tray_rx.lock() {
                                while let Ok(ev) = rx.try_recv() {
                                    pending_tray.push(ev);
                                }
                            }
                            for ev in pending_tray {
                                if output.try_send(Message::Tray(ev)).is_err()
                                    && output.is_closed()
                                {
                                    return;
                                }
                            }
                        }
                    });
                }
                std::future::pending::<()>().await;
            })
        });

        let mut subs = vec![
            change_watcher,
            window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
            window::close_requests().map(Message::WindowCloseRequested),
            window::close_events().map(Message::WindowClosed),
        ];

        if self.dragging_target.is_some() {
            subs.push(event::listen_with(|ev, _status, _id| match ev {
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    Some(Message::DragMoved(position))
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::EndDrag)
                }
                _ => None,
            }));
        }

        Subscription::batch(subs)
    }

    fn sync_tray(&mut self) {
        self.tray.update(TrayState {
            connected: self.snapshot.connected,
            port_name: self.snapshot.port_name.clone(),
            profiles: self.config.profiles.iter().map(|p| p.name.clone()).collect(),
            active_profile: self.config.active_profile.clone(),
        });
    }

    fn persist_and_sync(&mut self) {
        self.runtime.update_config(self.config.clone());
        match self.config.save(&self.config_path) {
            Ok(()) => self.save_error = None,
            Err(err) => {
                warn!("Failed to save config: {err}");
                self.save_error = Some(format!("Save failed: {err}"));
            }
        }
    }

    fn ensure_ui_capacity(&mut self, num_sliders: usize) {
        if let Some(profile) = self.config.active_profile_mut() {
            profile.ensure_sliders(num_sliders);
        }
        if self.custom_app_inputs.len() < num_sliders {
            self.custom_app_inputs.resize(num_sliders, String::new());
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.snapshot = self.runtime.snapshot();
                self.ensure_ui_capacity(self.snapshot.num_sliders);
                self.sync_tray();
            }
            Message::Tray(ev) => match ev {
                TrayEvent::ShowWindow => {
                    if let Some(id) = self.main_window {
                        return window::gain_focus(id);
                    } else {
                        let (id, task) = window::open(main_window_settings());
                        self.main_window = Some(id);
                        return task.map(Message::WindowOpened);
                    }
                }
                TrayEvent::SelectProfile(name) => {
                    self.config.active_profile = name;
                    self.ensure_ui_capacity(self.snapshot.num_sliders);
                    self.persist_and_sync();
                    self.sync_tray();
                }
                TrayEvent::Quit => {
                    self.runtime.shutdown();
                    return iced::exit();
                }
            },
            Message::Noop => {}
            Message::WindowOpened(id) => {
                self.main_window = Some(id);
            }
            Message::WindowResized(id, size) => {
                if self.main_window == Some(id) {
                    self.window_width = size.width;
                }
            }
            Message::WindowCloseRequested(id) => {
                if self.main_window == Some(id) {
                    self.main_window = None;
                }
                return window::close(id);
            }
            Message::WindowClosed(id) => {
                if self.main_window == Some(id) {
                    self.main_window = None;
                }
            }
            Message::QuitApp => {
                self.runtime.shutdown();
                return iced::exit();
            }
            Message::ToggleAutostart(enable) => match autostart::set_enabled(enable) {
                Ok(()) => {
                    self.autostart_enabled = enable;
                    self.save_error = None;
                }
                Err(err) => {
                    self.save_error = Some(err);
                }
            },
            Message::ToggleSettings => {
                self.active_view = match self.active_view {
                    ActiveView::Settings => ActiveView::Mixer,
                    _ => ActiveView::Settings,
                };
            }
            Message::OpenThemeEditor => {
                if let Some(name) = &self.config.active_custom_theme
                    && let Some(ct) = self.config.custom_themes.iter().find(|t| t.name == *name)
                {
                    self.theme_draft = ct.clone();
                } else {
                    self.theme_draft =
                        preset_draft_from_builtin(self.config.theme, "My Custom Theme");
                }
                let rgb = parse_hex_rgb(draft_field(&self.theme_draft, self.selected_color_role))
                    .unwrap_or([122, 162, 247]);
                self.picker_hsv = rgb_to_hsv(rgb);
                self.sv_cache.clear();
                self.hue_cache.clear();
                self.active_view = ActiveView::ThemeEditor;
            }
            Message::SelectColorRole(role) => {
                self.selected_color_role = role;
                if let Some(rgb) = parse_hex_rgb(draft_field(&self.theme_draft, role)) {
                    self.picker_hsv = rgb_to_hsv(rgb);
                    self.sv_cache.clear();
                    self.hue_cache.clear();
                }
            }
            Message::RefreshAudio => {
                self.runtime.refresh_audio();
            }
            Message::GoToSettings => {
                self.active_view = ActiveView::Settings;
            }
            Message::CheckUpdates => {
                self.update_status = UpdateStatus::Checking;
                return Task::perform(
                    update::check_latest_release(),
                    Message::UpdateCheckFinished,
                );
            }
            Message::UpdateCheckFinished(result) => {
                self.update_status = result.unwrap_or_else(UpdateStatus::Failed);
            }
            Message::OpenLatestRelease => {
                if let UpdateStatus::Available { url, .. } = &self.update_status
                    && let Err(err) = update::open_url(url)
                {
                    warn!("Failed to open release page in browser: {err}");
                }
            }
            Message::SelectTheme(sel) => {
                match sel {
                    ThemeSelection::BuiltIn(choice) => {
                        self.config.theme = choice;
                        self.config.active_custom_theme = None;
                    }
                    ThemeSelection::Custom(name) => {
                        self.config.active_custom_theme = Some(name);
                    }
                }
                self.persist_and_sync();
            }
            Message::ThemeDraftNameChanged(name) => {
                self.theme_draft.name = name;
            }
            Message::ThemeDraftHexChanged(val) => {
                *draft_field_mut(&mut self.theme_draft, self.selected_color_role) = val.clone();
                if let Some(rgb) = parse_hex_rgb(&val) {
                    self.picker_hsv = rgb_to_hsv(rgb);
                    self.sv_cache.clear();
                    self.hue_cache.clear();
                }
            }
            Message::ThemeDraftSvChanged(s, v) => {
                self.picker_hsv.s = s;
                self.picker_hsv.v = v;
                self.sv_cache.clear();
                let rgb = hsv_to_rgb(self.picker_hsv);
                *draft_field_mut(&mut self.theme_draft, self.selected_color_role) =
                    format_hex_rgb(rgb);
            }
            Message::ThemeDraftHueChanged(h) => {
                self.picker_hsv.h = h;
                self.sv_cache.clear();
                self.hue_cache.clear();
                let rgb = hsv_to_rgb(self.picker_hsv);
                *draft_field_mut(&mut self.theme_draft, self.selected_color_role) =
                    format_hex_rgb(rgb);
            }
            Message::ThemeDraftPreviewSlider(pct) => {
                self.preview_slider_pct = pct;
            }
            Message::ThemeDraftLoadPreset(choice) => {
                let name = if self.theme_draft.name.trim().is_empty() {
                    "My Custom Theme".to_string()
                } else {
                    self.theme_draft.name.clone()
                };
                self.theme_draft = preset_draft_from_builtin(choice, &name);
                if let Some(rgb) =
                    parse_hex_rgb(draft_field(&self.theme_draft, self.selected_color_role))
                {
                    self.picker_hsv = rgb_to_hsv(rgb);
                    self.sv_cache.clear();
                    self.hue_cache.clear();
                }
            }
            Message::SaveCustomTheme => {
                let name = self.theme_draft.name.trim().to_string();
                if !name.is_empty() {
                    let mut saved = self.theme_draft.clone();
                    saved.name = name.clone();
                    if let Some(existing) = self
                        .config
                        .custom_themes
                        .iter_mut()
                        .find(|t| t.name == name)
                    {
                        *existing = saved;
                    } else {
                        self.config.custom_themes.push(saved);
                    }
                    self.config.active_custom_theme = Some(name);
                    self.persist_and_sync();
                    self.active_view = ActiveView::Settings;
                }
            }
            Message::DeleteCustomTheme(name) => {
                self.config.custom_themes.retain(|t| t.name != name);
                if self.config.active_custom_theme.as_deref() == Some(name.as_str()) {
                    self.config.active_custom_theme = None;
                }
                self.persist_and_sync();
            }
            Message::SelectProfile(name) => {
                self.config.active_profile = name;
                self.ensure_ui_capacity(self.snapshot.num_sliders);
                self.persist_and_sync();
            }
            Message::NewProfileNameChanged(name) => {
                self.new_profile_name = name.chars().take(MAX_PROFILE_NAME_LEN).collect();
            }
            Message::AddProfile => {
                let name: String = self
                    .new_profile_name
                    .trim()
                    .chars()
                    .take(MAX_PROFILE_NAME_LEN)
                    .collect();
                if self.config.profiles.len() < MAX_PROFILES
                    && !name.is_empty()
                    && !self.config.profiles.iter().any(|p| p.name == name)
                {
                    let mut profile = ProfileConfig {
                        name: name.clone(),
                        channels: Vec::new(),
                    };
                    profile.ensure_sliders(self.snapshot.num_sliders);
                    self.config.profiles.push(profile);
                    self.config.active_profile = name;
                    self.new_profile_name.clear();
                    self.persist_and_sync();
                }
            }
            Message::DeleteActiveProfile => {
                if self.config.profiles.len() > 1 {
                    let active = self.config.active_profile.clone();
                    self.config.profiles.retain(|p| p.name != active);
                    if let Some(first) = self.config.profiles.first() {
                        self.config.active_profile = first.name.clone();
                    }
                    self.ensure_ui_capacity(self.snapshot.num_sliders);
                    self.persist_and_sync();
                }
            }
            Message::NoiseThresholdChanged(val) => {
                self.config.noise_threshold = (val / 100.0).clamp(0.0, 0.05);
                self.persist_and_sync();
            }
            Message::DialCardWidthChanged(width) => {
                self.config.dial_card_width = width.clamp(150, 280);
                self.persist_and_sync();
            }
            Message::MaxDialsPerRowChanged(max_dials) => {
                self.config.max_dials_per_row = (max_dials as usize).min(10);
                self.persist_and_sync();
            }
            Message::ChannelLabelChanged(idx, label) => {
                if let Some(profile) = self.config.active_profile_mut()
                    && let Some(ch) = profile.channels.iter_mut().find(|c| c.slider_index == idx)
                {
                    ch.label = label;
                    self.persist_and_sync();
                }
            }
            Message::ToggleInvert(idx, invert) => {
                if let Some(profile) = self.config.active_profile_mut()
                    && let Some(ch) = profile.channels.iter_mut().find(|c| c.slider_index == idx)
                {
                    ch.invert = invert;
                    self.persist_and_sync();
                }
            }
            Message::ToggleCurve(idx) => {
                if let Some(profile) = self.config.active_profile_mut()
                    && let Some(ch) = profile.channels.iter_mut().find(|c| c.slider_index == idx)
                {
                    ch.curve = match ch.curve {
                        VolumeCurve::Linear => VolumeCurve::Logarithmic,
                        VolumeCurve::Logarithmic => VolumeCurve::Linear,
                    };
                    self.persist_and_sync();
                }
            }
            Message::CustomAppInputChanged(idx, val) => {
                if let Some(slot) = self.custom_app_inputs.get_mut(idx) {
                    *slot = val;
                }
            }
            Message::AddCustomApp(idx) => {
                let raw = self
                    .custom_app_inputs
                    .get(idx)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if !raw.is_empty() {
                    let target = Target::App(raw);
                    if let Some(profile) = self.config.active_profile_mut()
                        && let Some(ch) =
                            profile.channels.iter_mut().find(|c| c.slider_index == idx)
                        && !ch.targets.contains(&target)
                    {
                        ch.targets.push(target);
                        self.persist_and_sync();
                    }
                    if let Some(slot) = self.custom_app_inputs.get_mut(idx) {
                        slot.clear();
                    }
                }
            }
            Message::RemoveTarget(slider_idx, target_idx) => {
                if let Some(profile) = self.config.active_profile_mut()
                    && let Some(ch) = profile
                        .channels
                        .iter_mut()
                        .find(|c| c.slider_index == slider_idx)
                    && target_idx < ch.targets.len()
                {
                    ch.targets.remove(target_idx);
                    self.persist_and_sync();
                }
            }
            Message::ToggleAppsSection => {
                self.apps_expanded = !self.apps_expanded;
            }
            Message::ToggleOutputsSection => {
                self.outputs_expanded = !self.outputs_expanded;
            }
            Message::ToggleInputsSection => {
                self.inputs_expanded = !self.inputs_expanded;
            }
            Message::StartDrag(target, label) => {
                self.dragging_target = Some((target, label));
            }
            Message::DragMoved(pos) => {
                if self.dragging_target.is_some() {
                    self.drag_cursor = Some(pos);
                }
            }
            Message::DragHoverSlider(hover) => {
                if self.dragging_target.is_some() {
                    self.drag_hover_slider = hover;
                }
            }
            Message::EndDrag => {
                if let (Some((target, _)), Some(idx)) =
                    (self.dragging_target.take(), self.drag_hover_slider.take())
                    && let Some(profile) = self.config.active_profile_mut()
                    && let Some(ch) = profile.channels.iter_mut().find(|c| c.slider_index == idx)
                    && !ch.targets.contains(&target)
                {
                    ch.targets.push(target);
                    self.persist_and_sync();
                }
                self.dragging_target = None;
                self.drag_cursor = None;
                self.drag_hover_slider = None;
            }
            Message::RightCustomAppChanged(val) => {
                self.right_custom_app = val;
            }
        }

        Task::none()
    }

    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let header = self.view_header();

        let body: Element<'_, Message> = match self.active_view {
            ActiveView::Mixer => self.view_mixer(),
            ActiveView::Settings => self.view_settings(),
            ActiveView::ThemeEditor => self.view_theme_editor(),
        };

        let mut root = column![header, rule::horizontal(1), body]
            .spacing(12)
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill);

        if let Some(err) = self.snapshot.last_error.as_ref().or(self.save_error.as_ref()) {
            root = root.push(
                container(text(err).size(13).color(Color::from_rgb(0.95, 0.45, 0.45)))
                    .padding([6, 10]),
            );
        }

        if let (Some((_, label)), Some(pos)) = (&self.dragging_target, self.drag_cursor) {
            let preview_pill = container(
                row![
                    text("⋮⋮").size(12),
                    text(label.clone()).size(12),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 10])
            .style(drop_highlight_card_style);

            let overlay = container(preview_pill)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding {
                    top: (pos.y + 12.0).max(0.0),
                    left: (pos.x + 12.0).max(0.0),
                    right: 0.0,
                    bottom: 0.0,
                });

            return stack![root, overlay].into();
        }

        root.into()
    }

    fn view_header(&self) -> Element<'_, Message> {
        let status_dot_color = if self.snapshot.connected {
            Color::from_rgb(0.30, 0.85, 0.45)
        } else {
            Color::from_rgb(0.95, 0.70, 0.25)
        };

        let status_label = if let Some(port) = &self.snapshot.port_name {
            format!(
                "● Connected ({port} • {} dials)",
                self.snapshot.num_sliders
            )
        } else {
            "● Scanning for Nano...".to_string()
        };

        let mut profile_pills = row![text("Profile:").size(13)].spacing(6).align_y(Alignment::Center);
        for p in &self.config.profiles {
            let is_active = p.name == self.config.active_profile;
            let name = p.name.clone();
            let style_fn = if is_active {
                button::primary
            } else {
                button::secondary
            };
            profile_pills = profile_pills.push(
                button(text(name.clone()).size(12))
                    .style(style_fn)
                    .on_press(Message::SelectProfile(name))
                    .padding([5, 10]),
            );
        }

        let settings_btn_label = match self.active_view {
            ActiveView::Mixer => "Settings",
            ActiveView::Settings | ActiveView::ThemeEditor => "Back to Mixer",
        };

        let drag_hint: Element<'_, Message> = if let Some((_, label)) = &self.dragging_target {
            text(format!("Dragging: {label} → drop on a dial"))
                .size(12)
                .into()
        } else {
            Space::new().width(0).into()
        };

        let mut header = row![
            text("RustyDeej").size(22),
            Space::new().width(12),
            text(status_label).size(13).color(status_dot_color),
            Space::new().width(Length::Fill),
            drag_hint,
            profile_pills,
        ];

        if matches!(self.update_status, UpdateStatus::Available { .. }) {
            header = header.push(
                button(text("⬆ Update available").size(12))
                    .style(button::secondary)
                    .on_press(Message::GoToSettings)
                    .padding([5, 10]),
            );
        }

        header = header.push(
            button(text("Refresh Audio").size(13))
                .on_press(Message::RefreshAudio)
                .padding([6, 10]),
        );
        header = header.push(
            button(text(settings_btn_label).size(13))
                .on_press(Message::ToggleSettings)
                .padding([6, 12]),
        );

        header.spacing(10).align_y(Alignment::Center).into()
    }

    fn view_mixer(&self) -> Element<'_, Message> {
        let Some(profile) = self.config.active_profile() else {
            return container(text("No active profile configured.")).into();
        };

        let card_w = (self.config.dial_card_width.clamp(150, 280)) as f32;
        let spacing = 14.0_f32;
        let available_w = (self.window_width - 275.0 - 44.0).max(card_w);
        let auto_cols = ((available_w + spacing) / (card_w + spacing))
            .floor()
            .max(1.0) as usize;
        let cols = if self.config.max_dials_per_row == 0 {
            auto_cols
        } else {
            auto_cols.min(self.config.max_dials_per_row)
        };

        let mut cards: Vec<Element<'_, Message>> = Vec::new();

        for ch in profile
            .channels
            .iter()
            .take(self.snapshot.num_sliders.max(1))
        {
            let idx = ch.slider_index;
            let raw_norm = self.snapshot.slider_values.get(idx).copied().unwrap_or(0.0);
            let adjusted = if ch.invert { 1.0 - raw_norm } else { raw_norm };
            let effective = ch.curve.apply(adjusted);
            let pct = (effective * 100.0).round();

            let label_input = text_input("Channel name", &ch.label)
                .on_input(move |s| Message::ChannelLabelChanged(idx, s))
                .size(14)
                .padding(6);

            let fader = vertical_slider(0.0..=100.0, pct, |_| Message::Noop).height(155.0);

            let curve_label = match ch.curve {
                VolumeCurve::Linear => "Curve: Linear",
                VolumeCurve::Logarithmic => "Curve: Log",
            };

            let controls = row![
                checkbox(ch.invert)
                    .label("Invert")
                    .on_toggle(move |v| Message::ToggleInvert(idx, v))
                    .size(16)
                    .text_size(12),
                Space::new().width(Length::Fill),
                button(text(curve_label).size(11))
                    .on_press(Message::ToggleCurve(idx))
                    .padding([4, 8]),
            ]
            .align_y(Alignment::Center);

            // Mapped targets list
            let mut targets_col = column![].spacing(4);
            if ch.targets.is_empty() {
                targets_col = targets_col.push(
                    text("Drop items here")
                        .size(12)
                        .color(Color::from_rgb(0.55, 0.55, 0.60)),
                );
            } else {
                for (t_idx, target) in ch.targets.iter().enumerate() {
                    let chip = row![
                        text(format_target(target)).size(12).width(Length::Fill),
                        button(text("×").size(12))
                            .on_press(Message::RemoveTarget(idx, t_idx))
                            .padding([1, 6]),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center);

                    targets_col = targets_col.push(
                        container(chip)
                            .padding([4, 6])
                            .width(Length::Fill)
                            .style(chip_style),
                    );
                }
            }

            let custom_val = self
                .custom_app_inputs
                .get(idx)
                .map(|s| s.as_str())
                .unwrap_or("");
            let custom_row = row![
                text_input("Custom app...", custom_val)
                    .on_input(move |s| Message::CustomAppInputChanged(idx, s))
                    .on_submit(Message::AddCustomApp(idx))
                    .size(12)
                    .padding(5)
                    .width(Length::Fill),
                button(text("+").size(12))
                    .on_press(Message::AddCustomApp(idx))
                    .padding([5, 8]),
            ]
            .spacing(4);

            let card_content = column![
                row![
                    text(format!("DIAL {}", idx + 1))
                        .size(11)
                        .color(Color::from_rgb(0.60, 0.65, 0.75)),
                    Space::new().width(Length::Fill),
                    text(format!("{pct:.0}%")).size(15),
                ]
                .align_y(Alignment::Center),
                label_input,
                container(fader)
                    .width(Length::Fill)
                    .center_x(Length::Fill)
                    .padding([6, 0]),
                controls,
                rule::horizontal(1),
                scrollable(targets_col).height(Length::Fixed(130.0)),
                custom_row,
            ]
            .spacing(8)
            .padding(12)
            .width(Length::Fixed(card_w));

            let is_drop_hovered =
                self.dragging_target.is_some() && self.drag_hover_slider == Some(idx);

            let card = container(card_content).style(move |theme: &Theme| {
                if is_drop_hovered {
                    drop_highlight_card_style(theme)
                } else {
                    card_style(theme)
                }
            });

            let drop_zone = mouse_area(card)
                .on_enter(Message::DragHoverSlider(Some(idx)))
                .on_exit(Message::DragHoverSlider(None))
                .on_release(Message::EndDrag);

            cards.push(drop_zone.into());
        }

        let mut grid_rows = column![].spacing(14).padding([4, 4]);
        let mut iter = cards.into_iter();
        loop {
            let mut row_items = row![].spacing(14);
            let mut count = 0;
            for item in iter.by_ref().take(cols) {
                row_items = row_items.push(item);
                count += 1;
            }
            if count == 0 {
                break;
            }
            grid_rows = grid_rows.push(row_items);
        }

        let sliders_pane = scrollable(grid_rows)
            .width(Length::Fill)
            .height(Length::Fill);

        let right_panel = self.view_sources_sidebar();

        row![sliders_pane, right_panel]
            .spacing(12)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_sources_sidebar(&self) -> Element<'_, Message> {
        let mut sections = column![
            text("Drag onto any dial").size(12),
        ]
        .spacing(8);

        // 1. Applications (system targets + active running apps + custom draggable app)
        let apps_arrow = if self.apps_expanded { "▾" } else { "▸" };
        sections = sections.push(
            button(text(format!("{apps_arrow} Applications")).size(13))
                .on_press(Message::ToggleAppsSection)
                .padding([6, 8])
                .width(Length::Fill),
        );

        if self.apps_expanded {
            let mut app_items = column![].spacing(4);
            for (label, target) in [
                ("Master Volume".to_string(), Target::Master),
                ("Unmapped Apps".to_string(), Target::Unmapped),
                ("System Sounds".to_string(), Target::SystemSounds),
            ] {
                app_items = app_items.push(draggable_source_item(label, target));
            }

            let mut app_names = BTreeSet::new();
            for s in &self.snapshot.sessions {
                if !s.is_system_sounds && !s.app_name.is_empty() {
                    app_names.insert(s.app_name.clone());
                }
            }
            for app in app_names {
                app_items = app_items.push(draggable_source_item(
                    app.clone(),
                    Target::App(app),
                ));
            }

            app_items = app_items.push(
                text_input("Type custom app to drag...", &self.right_custom_app)
                    .on_input(Message::RightCustomAppChanged)
                    .size(12)
                    .padding(5)
                    .width(Length::Fill),
            );
            let trimmed_custom = self.right_custom_app.trim().to_string();
            if !trimmed_custom.is_empty() {
                app_items = app_items.push(draggable_source_item(
                    format!("App: {trimmed_custom}"),
                    Target::App(trimmed_custom),
                ));
            }

            sections = sections.push(app_items);
        }

        // 2. Outputs
        let out_arrow = if self.outputs_expanded { "▾" } else { "▸" };
        sections = sections.push(
            button(text(format!("{out_arrow} Outputs")).size(13))
                .on_press(Message::ToggleOutputsSection)
                .padding([6, 8])
                .width(Length::Fill),
        );

        if self.outputs_expanded {
            let mut out_items = column![].spacing(4);
            out_items = out_items.push(draggable_source_item(
                "Default Output (Master)".to_string(),
                Target::Master,
            ));
            for d in self.snapshot.devices.iter().filter(|d| !d.is_input) {
                out_items = out_items.push(draggable_source_item(
                    d.name.clone(),
                    Target::Device(d.name.clone()),
                ));
            }
            sections = sections.push(out_items);
        }

        // 3. Inputs
        let in_arrow = if self.inputs_expanded { "▾" } else { "▸" };
        sections = sections.push(
            button(text(format!("{in_arrow} Inputs")).size(13))
                .on_press(Message::ToggleInputsSection)
                .padding([6, 8])
                .width(Length::Fill),
        );

        if self.inputs_expanded {
            let mut in_items = column![].spacing(4);
            in_items = in_items.push(draggable_source_item(
                "Default Microphone".to_string(),
                Target::Mic,
            ));
            for d in self.snapshot.devices.iter().filter(|d| d.is_input) {
                in_items = in_items.push(draggable_source_item(
                    d.name.clone(),
                    Target::Device(d.name.clone()),
                ));
            }
            sections = sections.push(in_items);
        }

        container(
            scrollable(sections.padding(10))
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fixed(275.0))
        .height(Length::Fill)
        .style(card_style)
        .into()
    }

    fn view_settings(&self) -> Element<'_, Message> {
        let mut theme_options = vec![
            ThemeSelection::BuiltIn(ThemeChoice::TokyoNight),
            ThemeSelection::BuiltIn(ThemeChoice::CatppuccinMocha),
            ThemeSelection::BuiltIn(ThemeChoice::Dark),
            ThemeSelection::BuiltIn(ThemeChoice::Light),
        ];
        for ct in &self.config.custom_themes {
            theme_options.push(ThemeSelection::Custom(ct.name.clone()));
        }

        let current_selection = match &self.config.active_custom_theme {
            Some(name) if self.config.custom_themes.iter().any(|t| &t.name == name) => {
                ThemeSelection::Custom(name.clone())
            }
            _ => ThemeSelection::BuiltIn(self.config.theme),
        };

        let theme_picker = pick_list(theme_options, Some(current_selection), Message::SelectTheme)
            .menu_style(opaque_menu_style)
            .width(Length::Fixed(220.0));

        let mut theme_row = row![
            text("Theme:").width(Length::Fixed(140.0)),
            theme_picker,
            button(text("Create / Edit Theme").size(13))
                .on_press(Message::OpenThemeEditor)
                .padding([6, 12]),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        if let Some(active_custom) = &self.config.active_custom_theme {
            theme_row = theme_row.push(
                button(text("Delete Theme").size(13))
                    .on_press(Message::DeleteCustomTheme(active_custom.clone()))
                    .padding([6, 12]),
            );
        }

        let noise_pct = self.config.noise_threshold * 100.0;
        let noise_slider = slider(0.0_f32..=3.0_f32, noise_pct, Message::NoiseThresholdChanged)
            .step(0.1_f32)
            .width(Length::Fixed(220.0));

        let dial_w = self.config.dial_card_width.clamp(150, 280);
        let dial_w_slider = slider(150_u16..=280_u16, dial_w, Message::DialCardWidthChanged)
            .step(2_u16)
            .width(Length::Fixed(220.0));

        let max_per_row = (self.config.max_dials_per_row as u8).min(10);
        let max_per_row_label = if max_per_row == 0 {
            "Max Dials / Row (Auto):".to_string()
        } else {
            format!("Max Dials / Row ({max_per_row}):")
        };
        let max_per_row_slider = slider(0_u8..=10_u8, max_per_row, Message::MaxDialsPerRowChanged)
            .step(1_u8)
            .width(Length::Fixed(220.0));

        let can_add_profile = self.config.profiles.len() < MAX_PROFILES;
        let new_profile_row = row![
            text_input("New profile name...", &self.new_profile_name)
                .on_input(Message::NewProfileNameChanged)
                .on_submit(Message::AddProfile)
                .width(Length::Fixed(200.0))
                .padding(6),
            button(text("Create Profile").size(13))
                .on_press_maybe(can_add_profile.then_some(Message::AddProfile))
                .padding([6, 12]),
            button(text("Delete Active Profile").size(13))
                .on_press_maybe((self.config.profiles.len() > 1).then_some(Message::DeleteActiveProfile))
                .padding([6, 12]),
            text(format!(
                "({}/{MAX_PROFILES} • max {MAX_PROFILE_NAME_LEN} chars)",
                self.config.profiles.len()
            ))
            .size(12),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let mut sessions_col = column![text("Active Audio Sessions").size(16)].spacing(4);
        if self.snapshot.sessions.is_empty() {
            sessions_col = sessions_col.push(text("No active audio streams detected.").size(13));
        } else {
            for s in &self.snapshot.sessions {
                sessions_col = sessions_col.push(
                    text(format!(
                        "• {}  ({:.0}%{})",
                        s.app_name,
                        s.volume * 100.0,
                        if s.muted { ", muted" } else { "" }
                    ))
                    .size(13),
                );
            }
        }

        let mut devices_col = column![text("Detected Audio Devices").size(16)].spacing(4);
        for d in &self.snapshot.devices {
            let kind = if d.is_input { "MIC" } else { "OUT" };
            let def = if d.is_default { " [Default]" } else { "" };
            devices_col = devices_col.push(
                text(format!(
                    "• [{kind}] {}{def}  ({:.0}%)",
                    d.name,
                    d.volume * 100.0
                ))
                .size(13),
            );
        }

        let content = column![
            text("Settings").size(20),
            theme_row,
            row![
                text(format!("Noise Gate ({noise_pct:.1}%):")).width(Length::Fixed(140.0)),
                noise_slider,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text(format!("Dial Max Width ({dial_w}px):")).width(Length::Fixed(160.0)),
                dial_w_slider,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text(max_per_row_label).width(Length::Fixed(160.0)),
                max_per_row_slider,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                text("Config File:").width(Length::Fixed(140.0)),
                text(self.config_path.display().to_string()).size(13),
            ]
            .spacing(10),
            row![
                checkbox(self.autostart_enabled)
                    .label("Start automatically on boot (minimized to tray)")
                    .on_toggle(Message::ToggleAutostart),
                Space::new().width(Length::Fill),
                button(text("Quit RustyDeej").size(13))
                    .on_press(Message::QuitApp)
                    .padding([6, 12]),
            ]
            .align_y(Alignment::Center),
            self.view_update_row(),
            rule::horizontal(1),
            text("Profiles").size(16),
            new_profile_row,
            rule::horizontal(1),
            sessions_col,
            Space::new().height(8),
            devices_col,
        ]
        .spacing(10)
        .padding(8);

        scrollable(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_update_row(&self) -> Element<'_, Message> {
        let mut row = row![
            text("Updates:").width(Length::Fixed(140.0)),
            text(format!("RustyDeej v{}", update::CURRENT_VERSION)).size(13),
            Space::new().width(12),
            button(text("Check for Updates").size(13))
                .on_press_maybe(
                    (self.update_status != UpdateStatus::Checking)
                        .then_some(Message::CheckUpdates),
                )
                .padding([6, 12]),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        match &self.update_status {
            UpdateStatus::Unknown => {}
            UpdateStatus::Checking => {
                row = row.push(text("Checking GitHub Releases…").size(13));
            }
            UpdateStatus::UpToDate { version } => {
                row = row.push(text(format!("You're up to date ({version}).")).size(13));
            }
            UpdateStatus::Available { version, .. } => {
                row = row.push(
                    text(format!("New version {version} available!"))
                        .size(13)
                        .color(Color::from_rgb(0.95, 0.70, 0.25)),
                );
                row = row.push(
                    button(text(format!("Download {version}")).size(13))
                        .on_press(Message::OpenLatestRelease)
                        .padding([6, 12]),
                );
            }
            UpdateStatus::Failed(err) => {
                row = row.push(
                    text(format!("Check failed: {err}"))
                        .size(13)
                        .color(Color::from_rgb(0.95, 0.45, 0.45)),
                );
            }
        }

        row.into()
    }

    fn view_theme_editor(&self) -> Element<'_, Message> {
        let header_row = row![
            text("Theme Creator").size(20),
            Space::new().width(Length::Fill),
            button(text("Cancel").size(13))
                .on_press(Message::ToggleSettings)
                .padding([6, 12]),
            button(text("Save & Apply Theme").size(13))
                .on_press(Message::SaveCustomTheme)
                .padding([6, 14]),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let name_row = row![
            text("Theme Name:").width(Length::Fixed(105.0)).size(13),
            text_input("My Custom Theme", &self.theme_draft.name)
                .on_input(Message::ThemeDraftNameChanged)
                .width(Length::Fixed(210.0))
                .padding(6),
            Space::new().width(12),
            text("Preset:").size(13),
            button(text("Tokyo Night").size(12))
                .on_press(Message::ThemeDraftLoadPreset(ThemeChoice::TokyoNight))
                .padding([5, 8]),
            button(text("Catppuccin").size(12))
                .on_press(Message::ThemeDraftLoadPreset(ThemeChoice::CatppuccinMocha))
                .padding([5, 8]),
            button(text("Dark").size(12))
                .on_press(Message::ThemeDraftLoadPreset(ThemeChoice::Dark))
                .padding([5, 8]),
            button(text("Light").size(12))
                .on_press(Message::ThemeDraftLoadPreset(ThemeChoice::Light))
                .padding([5, 8]),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        // LEFT COLUMN: Live sample channel strip preview
        let success_col = hex_to_color(&self.theme_draft.success, Color::from_rgb(0.3, 0.85, 0.45));
        let danger_col = hex_to_color(&self.theme_draft.danger, Color::from_rgb(0.95, 0.45, 0.45));
        let preview_fader = vertical_slider(
            0.0_f32..=100.0_f32,
            self.preview_slider_pct,
            Message::ThemeDraftPreviewSlider,
        )
        .height(145.0);

        let preview_card = container(
            column![
                row![
                    text("DIAL 1").size(11),
                    Space::new().width(Length::Fill),
                    text(format!("{:.0}%", self.preview_slider_pct)).size(15),
                ]
                .align_y(Alignment::Center),
                text("Master").size(15),
                container(preview_fader)
                    .width(Length::Fill)
                    .center_x(Length::Fill)
                    .padding([4, 0]),
                row![
                    checkbox(false).label("Invert").on_toggle(|_| Message::Noop).size(15).text_size(12),
                    Space::new().width(Length::Fill),
                    button(text("Curve: Linear").size(11))
                        .on_press(Message::Noop)
                        .padding([4, 8]),
                ]
                .align_y(Alignment::Center),
                rule::horizontal(1),
                container(
                    row![
                        text("Master Volume").size(12).width(Length::Fill),
                        button(text("×").size(12))
                            .on_press(Message::Noop)
                            .padding([1, 6]),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding([4, 6])
                .width(Length::Fill)
                .style(chip_style),
                rule::horizontal(1),
                row![
                    text("● Connected").size(12).color(success_col),
                    Space::new().width(Length::Fill),
                    text("Error").size(12).color(danger_col),
                ],
            ]
            .spacing(8)
            .padding(12)
            .width(Length::Fixed(196.0)),
        )
        .style(card_style);

        let left_col = column![
            text("Preview").size(15),
            preview_card,
        ]
        .spacing(8)
        .align_x(Alignment::Center);

        // MIDDLE COLUMN: 2D Color Picker
        let selected_hex = draft_field(&self.theme_draft, self.selected_color_role);
        let selected_rgb = parse_hex_rgb(selected_hex).unwrap_or([128, 128, 128]);
        let swatch_color = Color::from_rgb8(selected_rgb[0], selected_rgb[1], selected_rgb[2]);

        let swatch = container(Space::new().width(Length::Fixed(32.0)).height(Length::Fixed(32.0)))
            .style(move |_theme: &Theme| container::Style {
                background: Some(swatch_color.into()),
                border: Border {
                    color: Color::from_rgb(0.65, 0.65, 0.70),
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..Default::default()
            });

        let sv = color_picker::sv_square(
            self.picker_hsv,
            &self.sv_cache,
            230.0,
            Message::ThemeDraftSvChanged,
        );
        let hue = color_picker::hue_bar(
            self.picker_hsv.h,
            &self.hue_cache,
            230.0,
            22.0,
            Message::ThemeDraftHueChanged,
        );

        let hex_row = row![
            swatch,
            text_input("#RRGGBB", selected_hex)
                .on_input(Message::ThemeDraftHexChanged)
                .width(Length::Fixed(110.0))
                .size(14)
                .padding(6),
            text(format!(
                "RGB({}, {}, {})",
                selected_rgb[0], selected_rgb[1], selected_rgb[2]
            ))
            .size(12),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let middle_col = container(
            column![
                text(format!("Color Picker — {}", self.selected_color_role.label())).size(15),
                sv,
                hue,
                hex_row,
            ]
            .spacing(10)
            .padding(14)
            .align_x(Alignment::Center),
        )
        .style(card_style);

        // RIGHT COLUMN: Selectable list of themeable objects
        let mut roles_col = column![text("Theme Elements").size(15)].spacing(8);
        for role in ColorRole::ALL {
            let role_hex = draft_field(&self.theme_draft, role);
            let rgb = parse_hex_rgb(role_hex).unwrap_or([128, 128, 128]);
            let dot_color = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
            let is_selected = self.selected_color_role == role;

            let dot = container(Space::new().width(Length::Fixed(22.0)).height(Length::Fixed(22.0)))
                .style(move |_theme: &Theme| container::Style {
                    background: Some(dot_color.into()),
                    border: Border {
                        color: Color::from_rgb(0.65, 0.65, 0.70),
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    ..Default::default()
                });

            let marker = if is_selected { "▶ " } else { "" };
            let item_row = row![
                dot,
                column![
                    text(format!("{marker}{}", role.label())).size(13),
                    text(role_hex).size(11),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            roles_col = roles_col.push(
                button(item_row)
                    .on_press(Message::SelectColorRole(role))
                    .padding([8, 10])
                    .width(Length::Fixed(240.0)),
            );
        }

        let main_columns = row![
            left_col,
            Space::new().width(Length::Fill),
            middle_col,
            Space::new().width(Length::Fill),
            roles_col,
        ]
        .spacing(16)
        .align_y(Alignment::Start);

        let content = column![
            header_row,
            name_row,
            rule::horizontal(1),
            main_columns,
        ]
        .spacing(12)
        .padding(8);

        scrollable(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

fn draft_field(draft: &CustomTheme, role: ColorRole) -> &str {
    match role {
        ColorRole::Background => &draft.background,
        ColorRole::Text => &draft.text,
        ColorRole::Primary => &draft.primary,
        ColorRole::Success => &draft.success,
        ColorRole::Danger => &draft.danger,
    }
}

fn draft_field_mut(draft: &mut CustomTheme, role: ColorRole) -> &mut String {
    match role {
        ColorRole::Background => &mut draft.background,
        ColorRole::Text => &mut draft.text,
        ColorRole::Primary => &mut draft.primary,
        ColorRole::Success => &mut draft.success,
        ColorRole::Danger => &mut draft.danger,
    }
}

fn format_target(target: &Target) -> String {
    match target {
        Target::Master => "Master Volume".to_string(),
        Target::Mic => "Microphone".to_string(),
        Target::SystemSounds => "System Sounds".to_string(),
        Target::Unmapped => "Unmapped Apps".to_string(),
        Target::App(name) => format!("App: {name}"),
        Target::Device(name) => format!("Dev: {name}"),
    }
}

fn draggable_source_item<'a>(label: String, target: Target) -> Element<'a, Message> {
    let pill = container(
        row![
            text("⋮⋮").size(12),
            text(label.clone()).size(12).width(Length::Fill),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([6, 8])
    .width(Length::Fill)
    .style(chip_style);

    mouse_area(pill)
        .on_press(Message::StartDrag(target, label))
        .interaction(mouse::Interaction::Grab)
        .into()
}

fn drop_highlight_card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        border: Border {
            color: palette.primary.strong.color,
            width: 2.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    }
}

fn opaque_menu_style(theme: &Theme) -> menu::Style {
    let palette = theme.extended_palette();
    let mut bg = palette.background.base.color;
    bg.a = 1.0;

    menu::Style {
        background: bg.into(),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 6.0.into(),
        },
        text_color: palette.background.base.text,
        selected_text_color: palette.primary.strong.text,
        selected_background: palette.primary.strong.color.into(),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

fn card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    }
}

fn chip_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.base.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}
