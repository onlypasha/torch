use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::mpsc, time::Duration};
use tauri::{AppHandle, Emitter, State};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PREFIX: &str = "org.mpris.MediaPlayer2.";
type Properties = HashMap<String, glib::Variant>;

fn call(
    bus: &gio::DBusConnection,
    destination: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<&glib::Variant>,
) -> Result<glib::Variant, String> {
    bus.call_sync(
        Some(destination),
        path,
        iface,
        method,
        args,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        1500,
        gio::Cancellable::NONE,
    )
    .map_err(|e| e.to_string())
}

struct Player {
    name: String,
    props: Properties,
    metadata: Properties,
}

impl Player {
    fn discover(bus: &gio::DBusConnection, preferred: &str) -> Result<Option<Self>, String> {
        let names = call(
            bus,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ListNames",
            None,
        )?
        .child_get::<Vec<String>>(0);
        let mut names: Vec<_> = names
            .into_iter()
            .filter(|n| n.starts_with(PREFIX))
            .collect();
        names.sort_by_cached_key(|n| (n != preferred, n.clone()));
        let mut first = None;
        for name in names {
            let Ok(reply) = call(
                bus,
                &name,
                PATH,
                "org.freedesktop.DBus.Properties",
                "GetAll",
                Some(&(PLAYER,).to_variant()),
            ) else {
                continue;
            };
            let props = reply.child_get::<Properties>(0);
            let metadata = props
                .get("Metadata")
                .and_then(|m| m.get::<Properties>())
                .unwrap_or_default();
            let p = Self {
                name,
                props,
                metadata,
            };
            if p.playing() {
                return Ok(Some(p));
            }
            if first.is_none() {
                first = Some(p);
            }
        }
        Ok(first)
    }

    fn playing(&self) -> bool {
        self.props
            .get("PlaybackStatus")
            .and_then(glib::Variant::str)
            == Some("Playing")
    }

    fn payload(&self) -> Value {
        let text = |k| {
            self.metadata
                .get(k)
                .and_then(glib::Variant::str)
                .unwrap_or("")
        };
        let flag = |k| {
            self.props
                .get(k)
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false)
        };
        let duration = self
            .metadata
            .get("mpris:length")
            .and_then(|v| v.get::<i64>())
            .unwrap_or(0)
            .max(0)
            / 1000;
        let position = self
            .props
            .get("Position")
            .and_then(|v| v.get::<i64>())
            .map(|n| n.max(0) / 1000);
        let artist = self
            .metadata
            .get("xesam:artist")
            .and_then(|v| v.get::<Vec<String>>())
            .unwrap_or_default()
            .join(", ");
        let repeat = match self.props.get("LoopStatus").and_then(glib::Variant::str) {
            Some("Playlist") => "list",
            Some("Track") => "track",
            _ => "none",
        };
        json!({ "title":text("xesam:title"), "artist":artist, "album":text("xesam:album"), "source":self.name,
            "playing":self.playing(), "positionMs":position.unwrap_or(0), "durationMs":duration, "hasTimeline":duration>0 && position.is_some(),
            "canPrevious":flag("CanGoPrevious"), "canNext":flag("CanGoNext"), "canToggle":if self.playing() {flag("CanPause")} else {flag("CanPlay")},
            "canSeek":flag("CanSeek") && duration>0, "shuffle":flag("Shuffle"), "shuffleSupported":flag("CanControl") && self.props.contains_key("Shuffle"),
            "repeat":repeat,"repeatSupported":flag("CanControl") && self.props.contains_key("LoopStatus"),
            "playbackRate":self.props.get("Rate").and_then(|v| v.get::<f64>()).unwrap_or(1.), "sampledAtMs":glib::real_time()/1000 })
    }
}

fn cover(uri: &str) -> Option<String> {
    let url = tauri::Url::parse(uri).ok()?;
    if url.scheme() == "https" {
        return Some(url.to_string());
    }
    let path = url.to_file_path().ok()?;
    let info = path.metadata().ok()?;
    if !info.is_file() || info.len() > 12 * 1024 * 1024 {
        return None;
    }
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 240, 240, true).ok()?;
    let bytes = pixbuf.save_to_bufferv("png", &[]).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        glib::base64_encode(&bytes)
    ))
}

enum Action {
    Poll(bool),
    Snapshot,
    Signal,
    Transport(&'static str),
    Shuffle(bool),
    Repeat,
    Seek(u64, Option<u64>, Option<Value>),
}
struct Request(
    Action,
    Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
);
pub struct Control(mpsc::Sender<Request>);

fn apply(
    bus: &gio::DBusConnection,
    player: Option<&Player>,
    app: &AppHandle,
    action: Action,
) -> Result<(), String> {
    let player = player.ok_or("Pemutar media tidak tersedia.")?;
    let method = |method, args: Option<glib::Variant>| {
        call(bus, &player.name, PATH, PLAYER, method, args.as_ref()).map(drop)
    };
    let property = |key, value| {
        call(
            bus,
            &player.name,
            PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&(PLAYER, key, value).to_variant()),
        )
        .map(drop)
    };
    match action {
        Action::Transport(m) => method(m, None),
        Action::Shuffle(active) => property("Shuffle", active.to_variant()),
        Action::Repeat => {
            let next = match player.props.get("LoopStatus").and_then(glib::Variant::str) {
                Some("None") => "Playlist",
                Some("Playlist") => "Track",
                _ => "None",
            };
            property("LoopStatus", next.to_variant())
        }
        Action::Seek(ms, token, expected) => {
            let payload = player.payload();
            let matches = expected.as_ref().is_none_or(|e| {
                ["title", "album", "artist", "source"]
                    .into_iter()
                    .all(|k| e[k] == payload[k])
            });
            let mut position = payload["positionMs"].as_u64().unwrap_or(0);
            let mut applied = false;
            if matches {
                let id = player
                    .metadata
                    .get("mpris:trackid")
                    .and_then(|v| v.get::<glib::variant::ObjectPath>())
                    .ok_or("ID trek tidak tersedia.")?;
                let ms = ms.min(payload["durationMs"].as_u64().unwrap_or(0));
                method("SetPosition", Some((id, (ms * 1000) as i64).to_variant()))?;
                for _ in 0..5 {
                    let reply = call(
                        bus,
                        &player.name,
                        PATH,
                        "org.freedesktop.DBus.Properties",
                        "Get",
                        Some(&(PLAYER, "Position").to_variant()),
                    )?;
                    position = reply
                        .child_get::<glib::Variant>(0)
                        .get::<i64>()
                        .unwrap_or(0)
                        .max(0) as u64
                        / 1000;
                    applied = position.abs_diff(ms) <= 850;
                    if applied {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(75));
                }
            }
            app.emit("media-seek", json!({"token":token,"positionMs":position,"applied":applied,"sampledAtMs":glib::real_time()/1000,
                "rejected":if matches {None} else {Some("track-changed")}})).map_err(|e| e.to_string())
        }
        _ => Ok(()),
    }
}

pub fn install(app: AppHandle) -> Control {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let (tx, rx) = mpsc::channel::<Request>();
    let signal_queued = Arc::new(AtomicBool::new(false));
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let wake_if_needed = |tx: &mpsc::Sender<Request>, flag: &AtomicBool| {
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = tx.send(Request(Action::Signal, None));
            }
        };
        let tx_owner = tx.clone();
        let flag_owner = signal_queued.clone();
        bus.signal_subscribe(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, args| {
                let is_mpris = args
                    .child_value(0)
                    .str()
                    .is_some_and(|name| name.starts_with(PREFIX));
                if is_mpris {
                    wake_if_needed(&tx_owner, &flag_owner);
                }
            },
        );
        for (iface, member) in [
            ("org.freedesktop.DBus.Properties", "PropertiesChanged"),
            (PLAYER, "Seeked"),
        ] {
            let tx_sig = tx.clone();
            let flag_sig = signal_queued.clone();
            bus.signal_subscribe(
                None,
                Some(iface),
                Some(member),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| {
                    wake_if_needed(&tx_sig, &flag_sig);
                },
            );
        }
    }
    let worker_signal = signal_queued;
    std::thread::spawn(move || {
        let mut polling = false;
        let mut playing = false;
        let mut preferred = String::new();
        let mut cached_cover = (String::new(), None);
        let mut previous = Value::Null;
        loop {
            let wait = match (polling, playing) {
                (true, true) => Duration::from_millis(1200),
                (true, false) => Duration::from_secs(5),
                (false, true) => Duration::from_secs(15),
                (false, false) => Duration::from_secs(30),
            };
            let received = rx.recv_timeout(wait);
            if matches!(received, Err(mpsc::RecvTimeoutError::Disconnected)) {
                break;
            }
            let mut force = false;
            let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
                continue;
            };
            let mut player = Player::discover(&bus, &preferred).ok().flatten();
            if let Ok(Request(action, response)) = received {
                let result = match action {
                    Action::Poll(active) => {
                        polling = active;
                        force = active;
                        Ok(())
                    }
                    Action::Snapshot => {
                        force = true;
                        Ok(())
                    }
                    Action::Signal => {
                        worker_signal.store(false, Ordering::Release);
                        Ok(())
                    }
                    other => {
                        force = true;
                        let r = apply(&bus, player.as_ref(), &app, other);
                        player = Player::discover(&bus, &preferred).ok().flatten();
                        r
                    }
                };
                if let Some(response) = response {
                    let _ = response.send(result);
                }
            }
            let mut next = Value::Null;
            playing = false;
            if let Some(p) = player {
                playing = p.playing();
                preferred.clone_from(&p.name);
                next = p.payload();
                let uri = p
                    .metadata
                    .get("mpris:artUrl")
                    .and_then(glib::Variant::str)
                    .unwrap_or("");
                if cached_cover.0 != uri {
                    cached_cover = (uri.into(), cover(uri));
                }
                if let Some(art) = &cached_cover.1 {
                    next["thumbnail"] = json!(art);
                }
            }
            let mut identity = next.clone();
            if let Some(map) = identity.as_object_mut() {
                map.remove("sampledAtMs");
                if !polling {
                    map.remove("positionMs");
                }
            }
            if force || identity != previous {
                let _ = app.emit("media-state", &next);
                previous = identity;
            }
        }
    });
    Control(tx)
}

async fn request(state: State<'_, Control>, action: Action) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    state
        .0
        .send(Request(action, Some(tx)))
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn media_control(state: State<'_, Control>, action: String) -> Result<(), String> {
    let method = match action.as_str() {
        "previous" => "Previous",
        "next" => "Next",
        "toggle" => "PlayPause",
        _ => return Err("Perintah media tidak dikenal".into()),
    };
    request(state, Action::Transport(method)).await
}
#[tauri::command]
pub async fn media_seek(
    state: State<'_, Control>,
    position_ms: u64,
    token: Option<u64>,
    expected: Option<Value>,
) -> Result<(), String> {
    request(state, Action::Seek(position_ms, token, expected)).await
}
#[tauri::command]
pub async fn media_shuffle(state: State<'_, Control>, active: bool) -> Result<(), String> {
    request(state, Action::Shuffle(active)).await
}
#[tauri::command]
pub async fn media_repeat(state: State<'_, Control>) -> Result<(), String> {
    request(state, Action::Repeat).await
}
#[tauri::command]
pub async fn media_snapshot(state: State<'_, Control>) -> Result<(), String> {
    request(state, Action::Snapshot).await
}
#[tauri::command]
pub async fn media_polling(state: State<'_, Control>, active: bool) -> Result<(), String> {
    request(state, Action::Poll(active)).await
}
