use gtk::{gio, glib, prelude::*};
use serde::Serialize;
use std::{
    fs,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    cpu_percent: f64,
    mem_percent: f64,
    mem_used_gb: f64,
    mem_total_gb: f64,
    disk_percent: f64,
    disk_used_gb: f64,
    disk_total_gb: f64,
    disk_label: &'static str,
}

fn usage(used: u64, total: u64) -> Result<(f64, f64, f64), String> {
    if total == 0 || used > total {
        return Err("Data kapasitas sistem tidak tersedia.".into());
    }
    let gib = 1024_f64.powi(3);
    Ok((
        100. * used as f64 / total as f64,
        used as f64 / gib,
        total as f64 / gib,
    ))
}

fn cpu_sample() -> Result<(u64, u64), String> {
    let stat = fs::read_to_string("/proc/stat").map_err(|e| e.to_string())?;
    let fields = stat
        .lines()
        .next()
        .and_then(|s| s.strip_prefix("cpu "))
        .ok_or("Data CPU tidak tersedia")?
        .split_whitespace()
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if fields.len() < 5 {
        return Err("Data CPU tidak lengkap".into());
    }
    Ok((fields.iter().sum(), fields[3] + fields[4]))
}

#[tauri::command]
pub async fn sysinfo_stats() -> Result<Stats, String> {
    static CPU: Mutex<Option<(u64, u64)>> = Mutex::new(None);
    let cpu_percent = {
        let mut previous = CPU.lock().map_err(|e| e.to_string())?;
        let sample = cpu_sample()?;
        let (total, idle) = previous.replace(sample).unwrap_or_default();
        let elapsed = sample.0.saturating_sub(total);
        100. * elapsed.saturating_sub(sample.1.saturating_sub(idle)) as f64 / elapsed.max(1) as f64
    };
    let mem = fs::read_to_string("/proc/meminfo").map_err(|e| e.to_string())?;
    let kib = |key: &str| {
        mem.lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .ok_or_else(|| format!("{key} tidak tersedia"))
    };
    let total = kib("MemTotal:")? * 1024;
    let (mem_percent, mem_used_gb, mem_total_gb) =
        usage(total.saturating_sub(kib("MemAvailable:")? * 1024), total)?;
    let disk = gio::File::for_path("/")
        .query_filesystem_info("filesystem::size,filesystem::used", gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    if !disk.has_attribute("filesystem::used") {
        return Err("Data disk tidak tersedia".into());
    }
    let (disk_percent, disk_used_gb, disk_total_gb) = usage(
        disk.attribute_uint64("filesystem::used"),
        disk.attribute_uint64("filesystem::size"),
    )?;
    Ok(Stats {
        cpu_percent,
        mem_percent,
        mem_used_gb,
        mem_total_gb,
        disk_percent,
        disk_used_gb,
        disk_total_gb,
        disk_label: "/",
    })
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}

#[derive(Serialize)]
pub struct Volume {
    level: f32,
    muted: bool,
}

const MUTE_CACHE_TTL: Duration = Duration::from_secs(2);
static LAST_MUTED: Mutex<Option<(bool, Instant)>> = Mutex::new(None);

#[tauri::command]
pub async fn volume_get() -> Result<Volume, String> {
    let value = tauri::async_runtime::spawn_blocking(|| {
        run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut fields = value
        .strip_prefix("Volume: ")
        .ok_or("Volume tidak tersedia")?
        .split_whitespace();
    let volume = Volume {
        level: fields
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or("Volume tidak tersedia")?,
        muted: fields.next() == Some("[MUTED]"),
    };
    if let Ok(mut cached) = LAST_MUTED.lock() {
        *cached = Some((volume.muted, Instant::now()));
    }
    Ok(volume)
}

#[tauri::command]
pub async fn volume_set(level: f32, muted: bool) -> Result<(), String> {
    if !level.is_finite() || !(0.0..=1.0).contains(&level) {
        return Err("Volume tidak valid".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        static WRITE: Mutex<()> = Mutex::new(());
        let _guard = WRITE.lock().map_err(|e| e.to_string())?;
        run(
            "wpctl",
            &["set-volume", "@DEFAULT_AUDIO_SINK@", &level.to_string()],
        )?;
        let needs_mute_write = LAST_MUTED
            .lock()
            .map(|cached| {
                !matches!(
                    *cached,
                    Some((prev_muted, at)) if prev_muted == muted && at.elapsed() < MUTE_CACHE_TTL
                )
            })
            .unwrap_or(true);
        if needs_mute_write {
            run(
                "wpctl",
                &[
                    "set-mute",
                    "@DEFAULT_AUDIO_SINK@",
                    if muted { "1" } else { "0" },
                ],
            )?;
            if let Ok(mut cached) = LAST_MUTED.lock() {
                *cached = Some((muted, Instant::now()));
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

const SCREEN: &str = "org.gnome.SettingsDaemon.Power.Screen";
fn screen_property(method: &str, args: glib::Variant) -> Result<glib::Variant, String> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    bus.call_sync(
        Some("org.gnome.SettingsDaemon.Power"),
        "/org/gnome/SettingsDaemon/Power",
        "org.freedesktop.DBus.Properties",
        method,
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        2500,
        gio::Cancellable::NONE,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn brightness_set(value: i32) -> Result<(), String> {
    screen_property(
        "Set",
        (SCREEN, "Brightness", value.clamp(0, 100).to_variant()).to_variant(),
    )?;
    Ok(())
}

fn notifications() -> Option<gio::Settings> {
    let schema =
        gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.notifications", true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickState {
    brightness: i32,
    brightness_supported: bool,
    dnd: bool,
    dnd_supported: bool,
}

#[tauri::command]
pub async fn quicksettings_get() -> Result<QuickState, String> {
    let level = screen_property("Get", (SCREEN, "Brightness").to_variant())
        .ok()
        .and_then(|v| v.child_value(0).as_variant()?.get::<i32>())
        .filter(|v| (0..=100).contains(v));
    let settings = notifications();
    Ok(QuickState {
        brightness: level.unwrap_or_default(),
        brightness_supported: level.is_some(),
        dnd: settings
            .as_ref()
            .is_some_and(|s| !s.boolean("show-banners")),
        dnd_supported: settings.is_some_and(|s| s.is_writable("show-banners")),
    })
}

#[tauri::command]
pub async fn dnd_toggle() -> Result<bool, String> {
    let settings = notifications().ok_or("Pengaturan notifikasi GNOME tidak tersedia")?;
    let dnd = settings.boolean("show-banners");
    settings
        .set_boolean("show-banners", !dnd)
        .map_err(|e| e.to_string())?;
    Ok(dnd)
}

#[tauri::command]
pub async fn system_lock() -> Result<(), String> {
    run("loginctl", &["lock-session"]).map(drop)
}
#[tauri::command]
pub async fn system_sleep() -> Result<(), String> {
    run("systemctl", &["suspend"]).map(drop)
}
#[tauri::command]
pub async fn system_hibernate() -> Result<(), String> {
    run("systemctl", &["hibernate"]).map(drop)
}
#[tauri::command]
pub async fn system_shutdown() -> Result<(), String> {
    run("systemctl", &["poweroff"]).map(drop)
}
