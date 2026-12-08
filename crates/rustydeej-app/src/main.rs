#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod color_picker;
mod runtime;
mod tray;
mod ui;
mod update;

use std::env;
use std::thread;
use std::time::Duration;

use rustydeej_audio::create_default_backend;
use rustydeej_core::AppConfig;
use tracing::info;
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    // On Linux Wayland, wgpu's Vulkan backend can hit 1s swapchain timeouts
    // during window resize; default to OpenGL unless the user overrides it.
    #[cfg(target_os = "linux")]
    if env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: called at the very start of main before any worker threads exist.
        unsafe {
            env::set_var("WGPU_BACKEND", "gl");
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--list" || a == "--list-sessions") {
        return print_audio_snapshot();
    }

    let config_path = AppConfig::default_path()?;
    let config = AppConfig::load_or_create(&config_path)?;
    info!(
        path = %config_path.display(),
        profile = %config.active_profile,
        "Loaded configuration"
    );

    let runtime = runtime::spawn_runtime(config.clone());

    if args.iter().any(|a| a == "--headless") {
        info!("Running in headless mode (press Ctrl+C to quit)");
        loop {
            thread::sleep(Duration::from_secs(60));
        }
    }

    let start_minimized = args.iter().any(|a| a == "--minimized");
    if let Err(err) = ui::run_gui(config_path, config, runtime.clone(), start_minimized) {
        runtime.shutdown();
        anyhow::bail!("GUI exited with error: {err}");
    }

    runtime.shutdown();
    Ok(())
}

fn print_audio_snapshot() -> anyhow::Result<()> {
    let mut audio = create_default_backend()?;
    let devices = audio.list_devices()?;
    let sessions = audio.list_sessions()?;

    println!("=== Audio Devices ({}) ===", devices.len());
    for d in &devices {
        let kind = if d.is_input { "IN " } else { "OUT" };
        let def = if d.is_default { " [DEFAULT]" } else { "" };
        println!(
            "  [{kind}] {:40} ({:3.0}%{}) id={}",
            d.name,
            d.volume * 100.0,
            if d.muted { ", MUTED" } else { "" },
            d.id
        );
        if !def.is_empty() {
            println!("        ^{def}");
        }
    }

    println!("\n=== Active Audio Sessions ({}) ===", sessions.len());
    if sessions.is_empty() {
        println!("  (no active playback streams)");
    }
    for s in &sessions {
        println!(
            "  [id={}] {:24} pid={:?} vol={:3.0}%{}",
            s.id,
            s.app_name,
            s.pid,
            s.volume * 100.0,
            if s.muted { " [MUTED]" } else { "" }
        );
    }

    Ok(())
}
