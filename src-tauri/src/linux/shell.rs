use super::InputArea;
use gtk::{gio, glib, prelude::*};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, WebviewWindow};

const SHELL: &str = "org.gnome.Shell";
const IFACE: &str = "org.gnome.Shell.Extensions.Torch";
const PATH: &str = "/org/gnome/Shell/Extensions/Torch";

fn bus() -> Result<gio::DBusConnection, String> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(|e| e.to_string())
}

fn redraw(window: &WebviewWindow, attached: bool) {
    let input = window.state::<Arc<Mutex<InputArea>>>();
    input.lock().unwrap().attached = attached;
    if let Ok(w) = window.gtk_window() {
        super::apply_input_area(&w, w.allocated_width(), w.allocated_height(), input.inner());
    }
}

pub(super) fn install(window: &WebviewWindow, notifications: bool) {
    let Ok(connection) = bus() else { return };
    let client = window.clone();
    connection.signal_subscribe(
        Some(SHELL),
        Some(IFACE),
        Some("Event"),
        Some(PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |_, _, _, _, _, args| {
            let Some((name, json)) = args.get::<(String, String)>() else {
                return;
            };
            if matches!(
                name.as_str(),
                "notch-panel-click"
                    | "notch-press"
                    | "tray-drag-hover"
                    | "notch-context"
                    | "notch-click-outside"
                    | "hud-volume"
                    | "hud-brightness"
                    | "notifications-state"
                    | "notch-autohide"
            ) {
                if let Ok(payload) = serde_json::from_str::<serde_json::Value>(&json) {
                    let _ = client.emit(&name, payload);
                }
            }
        },
    );
    let active = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let generation = active.clone();
    let w = window.clone();
    let fallback = window.clone();
    gio::bus_watch_name_on_connection(
        &connection,
        IFACE,
        gio::BusNameWatcherFlags::NONE,
        move |connection, _, _| {
            let window = w.clone();
            let generation = generation.clone();
            use std::sync::atomic::Ordering::SeqCst;
            let id = generation.fetch_add(1, SeqCst) + 1;
            glib::MainContext::default().spawn_local(async move {
                let mut delay_secs = 1u32;
                let mut attempts = 0u32;
                while generation.load(SeqCst) == id && attempts < 8 {
                    attempts += 1;
                    let state = *window.state::<Arc<Mutex<InputArea>>>().lock().unwrap();
                    let args = (
                        notifications,
                        state.width as u32,
                        state.height as u32,
                        state.open,
                    )
                        .to_variant();
                    let result = connection
                        .call_future(
                            Some(SHELL),
                            PATH,
                            IFACE,
                            "Attach",
                            Some(&args),
                            None,
                            gio::DBusCallFlags::NONE,
                            2500,
                        )
                        .await;
                    if generation.load(SeqCst) != id {
                        break;
                    }
                    if result.is_ok() {
                        redraw(&window, true);
                        let state = *window.state::<Arc<Mutex<InputArea>>>().lock().unwrap();
                        geometry(state);
                        if notifications {
                            let _ =
                                window.emit("notifications-state", notifications_snapshot().await);
                        }
                        break;
                    }
                    glib::timeout_future_seconds(delay_secs).await;
                    delay_secs = (delay_secs * 2).min(30);
                }
            });
        },
        move |_, _| {
            active.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            redraw(&fallback, false);
            if notifications {
                let _ = fallback.emit("notifications-state", unavailable());
            }
            if let Ok(w) = fallback.gtk_window() {
                super::place(&w);
            }
        },
    );
}

pub(super) fn geometry(state: InputArea) {
    if !state.attached {
        return;
    }
    if let Ok(bus) = bus() {
        bus.call(
            Some(SHELL),
            PATH,
            IFACE,
            "Geometry",
            Some(&(state.width as u32, state.height as u32, state.open).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}

fn inbox(action: &str, ids: Vec<u32>) -> Result<serde_json::Value, String> {
    let reply = bus()?
        .call_sync(
            Some(SHELL),
            PATH,
            IFACE,
            "Notifications",
            Some(&(action, ids).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2500,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&reply.child_get::<String>(0)).map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn notifications_snapshot() -> serde_json::Value {
    inbox("snapshot", vec![]).unwrap_or_else(|_| unavailable())
}
fn unavailable() -> serde_json::Value {
    serde_json::json!({"access":"unsupported","items":[],"revision":glib::monotonic_time(),"updatedAtMs":0,"message":"Aktifkan ekstensi Torch di GNOME Extensions untuk membaca notifikasi."})
}
#[tauri::command]
pub async fn notifications_refresh() -> serde_json::Value {
    notifications_snapshot().await
}
#[tauri::command]
pub async fn notifications_request_access() -> serde_json::Value {
    notifications_snapshot().await
}
#[tauri::command]
pub async fn notifications_dismiss(id: u32) -> Result<serde_json::Value, String> {
    inbox("dismiss", vec![id])
}
#[tauri::command]
pub async fn notifications_clear(ids: Vec<u32>) -> Result<serde_json::Value, String> {
    inbox("dismiss", ids)
}
#[tauri::command]
pub async fn notifications_open(id: u32) -> Result<serde_json::Value, String> {
    inbox("open", vec![id])
}
