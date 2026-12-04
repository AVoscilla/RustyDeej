use auto_launch::AutoLaunchBuilder;
use tracing::warn;

fn build_launcher() -> Option<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    let exe_str = exe.to_string_lossy().to_string();
    AutoLaunchBuilder::new()
        .set_app_name("RustyDeej")
        .set_app_path(&exe_str)
        .set_args(&["--minimized"])
        .build()
        .ok()
}

pub fn is_enabled() -> bool {
    build_launcher()
        .and_then(|l| l.is_enabled().ok())
        .unwrap_or(false)
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    let launcher = build_launcher().ok_or_else(|| "Unable to configure autostart".to_string())?;
    let res = if enable {
        launcher.enable()
    } else {
        launcher.disable()
    };
    res.map_err(|e| {
        warn!("Autostart update failed: {e}");
        format!("Autostart update failed: {e}")
    })
}
