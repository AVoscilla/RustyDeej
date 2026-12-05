#[cfg(not(target_os = "linux"))]
mod platform {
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
        let launcher =
            build_launcher().ok_or_else(|| "Unable to configure autostart".to_string())?;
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
}

#[cfg(target_os = "linux")]
mod platform {
    use std::env;
    use std::fs;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use tracing::warn;

    const DESKTOP_FILE_NAME: &str = "RustyDeej.desktop";

    fn autostart_dir_from(xdg_config_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
        if let Some(xdg) = xdg_config_home.filter(|s| !s.is_empty()) {
            let p = Path::new(xdg);
            if p.is_absolute() {
                return Some(p.join("autostart"));
            }
        }
        home.filter(|s| !s.is_empty())
            .map(|h| PathBuf::from(h).join(".config").join("autostart"))
    }

    fn autostart_dir() -> Option<PathBuf> {
        let xdg = env::var("XDG_CONFIG_HOME").ok();
        let home = env::var("HOME").ok();
        autostart_dir_from(xdg.as_deref(), home.as_deref())
    }

    fn desktop_file_path() -> Option<PathBuf> {
        autostart_dir().map(|dir| dir.join(DESKTOP_FILE_NAME))
    }

    fn resolve_exe_path() -> Result<PathBuf, String> {
        if let Some(appimage) = env::var_os("APPIMAGE")
            && !appimage.is_empty()
        {
            let p = PathBuf::from(appimage);
            if p.is_file() {
                return Ok(p);
            }
        }
        env::current_exe().map_err(|e| format!("Unable to resolve executable path: {e}"))
    }

    /// Escapes a single argument for the `Exec` key per the Freedesktop Desktop Entry Spec.
    fn escape_desktop_exec_arg(arg: &str) -> String {
        let escaped_pct = arg.replace('%', "%%");
        let needs_quoting = escaped_pct.is_empty()
            || escaped_pct.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\''
                            | '\\'
                            | '>'
                            | '<'
                            | '~'
                            | '|'
                            | '&'
                            | ';'
                            | '$'
                            | '*'
                            | '?'
                            | '#'
                            | '('
                            | ')'
                            | '`'
                            | '='
                    )
            });

        if !needs_quoting {
            return escaped_pct;
        }

        let mut out = String::with_capacity(escaped_pct.len() + 2);
        out.push('"');
        for c in escaped_pct.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    }

    fn build_desktop_entry(exe: &Path) -> String {
        let exec_arg = escape_desktop_exec_arg(&exe.to_string_lossy());
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Version=1.0\n\
             Name=RustyDeej\n\
             Comment=Start RustyDeej minimized to the system tray\n\
             Exec={exec_arg} --minimized\n\
             StartupNotify=false\n\
             Terminal=false\n\
             Hidden=false\n\
             X-GNOME-Autostart-enabled=true\n"
        )
    }

    fn is_desktop_entry_enabled(contents: &str) -> bool {
        let mut in_desktop_entry = false;
        let mut has_exec = false;

        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_desktop_entry = line == "[Desktop Entry]";
                continue;
            }
            if !in_desktop_entry {
                continue;
            }
            if let Some((key, val)) = line.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                if key == "Hidden" && val.eq_ignore_ascii_case("true") {
                    return false;
                }
                if key == "X-GNOME-Autostart-enabled" && val.eq_ignore_ascii_case("false") {
                    return false;
                }
                if key == "Exec" && !val.is_empty() {
                    has_exec = true;
                }
            }
        }

        has_exec
    }

    pub fn is_enabled() -> bool {
        let Some(path) = desktop_file_path() else {
            return false;
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return false;
        };
        is_desktop_entry_enabled(&contents)
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        let path =
            desktop_file_path().ok_or_else(|| "Unable to locate autostart directory".to_string())?;

        if enable {
            let exe = resolve_exe_path().map_err(|e| {
                warn!("Autostart update failed: {e}");
                format!("Autostart update failed: {e}")
            })?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    warn!("Autostart update failed: {e}");
                    format!("Autostart update failed: {e}")
                })?;
            }
            let data = build_desktop_entry(&exe);
            fs::write(&path, data).map_err(|e| {
                warn!("Autostart update failed: {e}");
                format!("Autostart update failed: {e}")
            })?;
            Ok(())
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => {
                    warn!("Autostart update failed: {e}");
                    Err(format!("Autostart update failed: {e}"))
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn xdg_config_home_takes_precedence_when_absolute() {
            assert_eq!(
                autostart_dir_from(Some("/custom/config"), Some("/home/user")),
                Some(PathBuf::from("/custom/config/autostart"))
            );
            assert_eq!(
                autostart_dir_from(Some("relative/config"), Some("/home/user")),
                Some(PathBuf::from("/home/user/.config/autostart"))
            );
            assert_eq!(
                autostart_dir_from(None, Some("/home/user")),
                Some(PathBuf::from("/home/user/.config/autostart"))
            );
        }

        #[test]
        fn exec_arg_escaping_handles_spaces_and_special_chars() {
            assert_eq!(escape_desktop_exec_arg("/usr/bin/rustydeej"), "/usr/bin/rustydeej");
            assert_eq!(
                escape_desktop_exec_arg("/home/user/My Apps/rustydeej"),
                "\"/home/user/My Apps/rustydeej\""
            );
            assert_eq!(
                escape_desktop_exec_arg("/tmp/100% \"test\"/$var"),
                "\"/tmp/100%% \\\"test\\\"/\\$var\""
            );
        }

        #[test]
        fn desktop_entry_enabled_checks_hidden_and_gnome_flag() {
            let valid = build_desktop_entry(Path::new("/usr/local/bin/rustydeej-app"));
            assert!(is_desktop_entry_enabled(&valid));

            let hidden = valid.replace("Hidden=false", "Hidden=true");
            assert!(!is_desktop_entry_enabled(&hidden));

            let gnome_disabled =
                valid.replace("X-GNOME-Autostart-enabled=true", "X-GNOME-Autostart-enabled=false");
            assert!(!is_desktop_entry_enabled(&gnome_disabled));

            assert!(!is_desktop_entry_enabled("[Desktop Entry]\nName=RustyDeej\n"));
        }
    }
}

pub fn is_enabled() -> bool {
    platform::is_enabled()
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    platform::set_enabled(enable)
}
