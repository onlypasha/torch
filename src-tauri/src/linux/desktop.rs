use std::{fs, path::PathBuf};
use tauri::{
    Manager,
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::TrayIconBuilder,
};

const AUTOSTART_ID: &str = "autostart";

fn autostart_path() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| std::path::Path::new(p).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .ok_or("Direktori konfigurasi pengguna tidak tersedia")?;
    Ok(config.join("autostart/com.asus.notchapp.desktop"))
}

fn autostart_enabled() -> Result<bool, String> {
    let entry = fs::read_to_string(autostart_path()?).map_err(|e| e.to_string())?;
    Ok(!entry.lines().any(|line| {
        matches!(
            line.trim(),
            "Hidden=true" | "X-GNOME-Autostart-enabled=false"
        )
    }))
}

fn escape_exec_arg(executable: &str) -> Result<String, String> {
    if executable.contains(['\n', '\r']) {
        return Err("Lokasi aplikasi tidak valid".into());
    }
    let mut escaped = String::with_capacity(executable.len());
    for ch in executable.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    Ok(escaped)
}

fn desktop_entry(executable: &str, enabled: bool) -> Result<String, String> {
    let quoted = escape_exec_arg(executable)?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Torch\nExec=\"{quoted}\"\nIcon=notch-app\nTerminal=false\nHidden={}\nX-GNOME-Autostart-enabled={enabled}\n",
        !enabled
    ))
}

fn set_autostart(enabled: bool) -> Result<(), String> {
    use std::io::Write;
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let executable = executable
        .to_str()
        .ok_or("Lokasi aplikasi tidak mendukung UTF-8")?;
    let entry = desktop_entry(executable, enabled)?;
    let path = autostart_path()?;
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let temporary = path.with_extension("desktop.tmp");
    let mut file = fs::File::create(&temporary).map_err(|e| e.to_string())?;
    file.write_all(entry.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(temporary, path).map_err(|e| e.to_string())
}

pub fn setup(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(debug_assertions))]
    if !autostart_path()?.exists() {
        set_autostart(true)?;
    }
    let autostart = CheckMenuItem::with_id(
        app,
        AUTOSTART_ID,
        "Mulai saat login",
        true,
        autostart_enabled().unwrap_or(false),
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "settings", "Pengaturan Torch…", true, None::<&str>)?;
    let quit = MenuItem::with_id(
        app,
        super::super::EXIT_MENU_ID,
        "Keluar",
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&settings, &autostart, &quit])?;
    TrayIconBuilder::with_id("torch")
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../../icons/32x32.png"
        ))?)
        .tooltip("Torch")
        .menu(&menu)
        .on_menu_event(move |_app, event| {
            if event.id().as_ref() == AUTOSTART_ID {
                let enabled = autostart.is_checked().unwrap_or(false);
                if let Err(error) = set_autostart(enabled) {
                    let _ = autostart.set_checked(!enabled);
                    eprintln!("Autostart Torch gagal diperbarui: {error}");
                }
            }
        })
        .build(app)?;
    if let Some(window) = app.get_webview_window("main") {
        window.set_skip_taskbar(true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{desktop_entry, escape_exec_arg};

    #[test]
    fn escape_exec_arg_escapes_special_characters_once() {
        assert_eq!(
            escape_exec_arg("/opt/My Apps/notch-app").unwrap(),
            "/opt/My Apps/notch-app"
        );
        assert_eq!(
            escape_exec_arg(r#"/tmp/a"b$c`d\e"#).unwrap(),
            r#"/tmp/a\"b\$c\`d\\e"#
        );
    }

    #[test]
    fn escape_exec_arg_rejects_line_breaks() {
        assert!(escape_exec_arg("/tmp/notch\nExec=evil").is_err());
        assert!(escape_exec_arg("/tmp/notch\r").is_err());
    }

    #[test]
    fn desktop_entry_sets_hidden_and_autostart_flags() {
        let enabled = desktop_entry(r#"/opt/$USER/notch-app"#, true).unwrap();
        assert!(enabled.contains(r#"Exec="/opt/\$USER/notch-app""#));
        assert!(enabled.contains("Hidden=false\n"));
        assert!(enabled.contains("X-GNOME-Autostart-enabled=true\n"));

        let disabled = desktop_entry("/usr/bin/notch-app", false).unwrap();
        assert!(disabled.contains("Hidden=true\n"));
        assert!(disabled.contains("X-GNOME-Autostart-enabled=false\n"));
    }
}
