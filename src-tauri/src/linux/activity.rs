use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path, time::Duration};
use tauri::{AppHandle, Emitter};

type Devices = HashMap<String, (String, Option<u64>)>;
type Props = HashMap<String, glib::Variant>;
type PathId = glib::variant::ObjectPath;

fn text(path: impl AsRef<Path>) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().into())
}
fn number(path: impl AsRef<Path>) -> Option<u64> {
    text(path)?.parse().ok()
}

fn power() -> Option<(bool, String)> {
    let mut online = None;
    let mut capacity = String::new();
    for supply in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let path = supply.path();
        match text(path.join("type")).as_deref() {
            Some("Battery") if text(path.join("scope")).as_deref() != Some("Device") => {
                if let Some(n) = number(path.join("capacity")) {
                    capacity = format!("{n}%");
                }
            }
            Some("Mains" | "USB" | "USB_C" | "USB_PD" | "Wireless") => {
                if let Some(n) = number(path.join("online")) {
                    online = Some(online.unwrap_or(false) || n != 0);
                }
            }
            _ => {}
        }
    }
    Some((online?, capacity))
}

fn usb() -> Option<Devices> {
    let mut devices = Devices::new();
    let mut disks = Vec::new();
    for disk in fs::read_dir("/sys/class/block").ok()?.flatten() {
        let path = disk.path();
        if path.join("partition").exists() {
            continue;
        }
        if let (Ok(path), Some(sectors)) = (path.canonicalize(), number(path.join("size"))) {
            disks.push((path, sectors * 512));
        }
    }
    for dev in fs::read_dir("/sys/bus/usb/devices").ok()?.flatten() {
        let path = dev.path();
        let port = dev.file_name();
        let port = port.to_string_lossy();
        if !port.contains('-') || port.contains(':') {
            continue;
        }
        let Some(number) = number(path.join("devnum")) else {
            continue;
        };
        let name = text(path.join("product"))
            .or_else(|| text(path.join("manufacturer")))
            .unwrap_or_else(|| "USB".into());
        let resolved = path.canonicalize().ok()?;
        let capacity = disks
            .iter()
            .filter(|(p, _)| p.starts_with(&resolved))
            .map(|(_, n)| *n)
            .max();
        devices.insert(format!("{port}/{number}"), (name, capacity));
    }
    Some(devices)
}

fn system(
    bus: &gio::DBusConnection,
    name: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<&glib::Variant>,
) -> Option<glib::Variant> {
    bus.call_sync(
        Some(name),
        path,
        iface,
        method,
        args,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
}

fn bluetooth(bus: &gio::DBusConnection) -> Option<Devices> {
    let reply = system(
        bus,
        "org.bluez",
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
    )?;
    let objects = reply.child_get::<HashMap<PathId, HashMap<String, Props>>>(0);
    let mut devices = Devices::new();
    for (id, object) in objects {
        let Some(p) = object.get("org.bluez.Device1") else {
            continue;
        };
        if p.get("Connected").and_then(|v| v.get::<bool>()) != Some(true) {
            continue;
        }
        let name = p
            .get("Alias")
            .and_then(glib::Variant::str)
            .unwrap_or("Bluetooth");
        let battery = object
            .get("org.bluez.Battery1")
            .and_then(|p| p.get("Percentage")?.get::<u8>())
            .map(u64::from);
        devices.insert(id.to_string(), (name.into(), battery));
    }
    Some(devices)
}

#[derive(PartialEq, Default)]
struct Network {
    wifi: (u32, String),
    wired: (u32, String),
}
fn network(bus: &gio::DBusConnection) -> Option<Network> {
    const NM: &str = "org.freedesktop.NetworkManager";
    let props = |path: &str, iface: &str| {
        system(
            bus,
            NM,
            path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(iface,).to_variant()),
        )
        .map(|v| v.child_get::<Props>(0))
    };
    let paths = system(
        bus,
        NM,
        "/org/freedesktop/NetworkManager",
        NM,
        "GetDevices",
        None,
    )?
    .child_get::<Vec<PathId>>(0);
    let mut net = Network::default();
    for path in paths {
        let dev = props(&path, "org.freedesktop.NetworkManager.Device")?;
        let kind = dev.get("DeviceType")?.get::<u32>()?;
        if !matches!(kind, 1 | 2) {
            continue;
        }
        let state = dev.get("State")?.get::<u32>()?;
        let phase = match state {
            40..100 => 1,
            100 => 2,
            _ => 0,
        };
        if kind == 1 && phase >= net.wired.0 {
            let nic = props(&path, "org.freedesktop.NetworkManager.Device.Wired")?;
            let speed = nic.get("Speed").and_then(|v| v.get::<u32>()).unwrap_or(0);
            net.wired = (
                phase,
                if speed == 0 {
                    String::new()
                } else {
                    format!("{speed} Mbps")
                },
            );
        } else if kind == 2 && phase >= net.wifi.0 {
            let wireless = props(&path, "org.freedesktop.NetworkManager.Device.Wireless")?;
            let ssid = wireless
                .get("ActiveAccessPoint")
                .and_then(glib::Variant::str)
                .filter(|p| *p != "/")
                .and_then(|p| props(p, "org.freedesktop.NetworkManager.AccessPoint"))
                .and_then(|ap| ap.get("Ssid")?.get::<Vec<u8>>())
                .unwrap_or_default();
            net.wifi = (phase, String::from_utf8_lossy(&ssid).into_owned());
        }
    }
    Some(net)
}

fn emit(app: &AppHandle, kind: &str, detail: &str, extra: Option<(&str, Value)>) {
    let mut event = json!({"kind":kind,"detail":detail});
    if let Some((key, value)) = extra {
        event[key] = value;
    }
    let _ = app.emit("notch-activity", event);
}

fn update_devices(
    app: &AppHandle,
    category: &str,
    old: &mut Option<Devices>,
    next: Option<Devices>,
) {
    let Some(next) = next else { return };
    let Some(previous) = old.replace(next) else {
        return;
    };
    let current = old.as_ref().unwrap();
    let change = |event: &str, id: &str, (name, amount): &(String, Option<u64>)| {
        let field = if category == "usb" {
            "capacityBytes"
        } else {
            "batteryPercent"
        };
        emit(
            app,
            &format!("{category}-{event}"),
            name,
            Some((category, json!({"deviceId":id,field:amount}))),
        );
    };
    for (id, info) in &previous {
        if !current.contains_key(id) {
            change("disconnected", id, info);
        }
    }
    for (id, info) in current {
        let first = !previous.contains_key(id);
        if first {
            change("connected", id, info);
        }
        if previous.get(id) != Some(info) && (category == "usb" || !first) {
            change(
                if category == "usb" {
                    "ready"
                } else {
                    "updated"
                },
                id,
                info,
            );
        }
    }
}

pub fn install(app: AppHandle) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        for (sender, iface, member) in [
            ("org.freedesktop.NetworkManager", "org.freedesktop.DBus.Properties", "PropertiesChanged"),
            ("org.freedesktop.NetworkManager", "org.freedesktop.NetworkManager", "StateChanged"),
            ("org.bluez", "org.freedesktop.DBus.Properties", "PropertiesChanged"),
            ("org.bluez", "org.freedesktop.DBus.ObjectManager", "InterfacesAdded"),
            ("org.bluez", "org.freedesktop.DBus.ObjectManager", "InterfacesRemoved"),
            ("org.freedesktop.UPower", "org.freedesktop.DBus.Properties", "PropertiesChanged"),
            ("org.freedesktop.UDisks2", "org.freedesktop.DBus.ObjectManager", "InterfacesAdded"),
            ("org.freedesktop.UDisks2", "org.freedesktop.DBus.ObjectManager", "InterfacesRemoved"),
        ] {
            let wake = tx.clone();
            bus.signal_subscribe(
                Some(sender),
                Some(iface),
                Some(member),
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| {
                    let _ = wake.try_send(());
                },
            );
        }
    }
    std::thread::spawn(move || {
        let (mut plugged, mut bt, mut devices, mut network_before) = (None, None, None, None);
        let fallback = Duration::from_secs(15);
        loop {
            if let Some((now, level)) = power() {
                if plugged.replace(now).is_some_and(|old| old != now) {
                    emit(
                        &app,
                        if now {
                            "power-connected"
                        } else {
                            "power-disconnected"
                        },
                        &level,
                        None,
                    );
                }
            }
            update_devices(&app, "usb", &mut devices, usb());
            if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
                update_devices(&app, "bluetooth", &mut bt, bluetooth(&bus));
                if let Some(net) = network(&bus) {
                    if let Some(old) = network_before.replace(net) {
                        let next = network_before.as_ref().unwrap();
                        if old.wifi != next.wifi {
                            emit(
                                &app,
                                ["wifi-lost", "wifi-connecting", "wifi-connected"]
                                    [next.wifi.0 as usize],
                                &next.wifi.1,
                                None,
                            );
                        }
                        if old.wired.0 != next.wired.0 {
                            emit(
                                &app,
                                ["ethernet-lost", "ethernet-detected", "ethernet-connected"]
                                    [next.wired.0 as usize],
                                &next.wired.1,
                                None,
                            );
                        }
                    }
                }
            }
            match rx.recv_timeout(fallback) {
                Ok(()) => {
                    // Coalesce rapid bursts of D-Bus property changes into one scan.
                    std::thread::sleep(Duration::from_millis(80));
                    while rx.try_recv().is_ok() {}
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}
