use crate::{
    sharing,
    tray::{Store, TrayMutation, tray_add_paths, tray_add_text},
};
use ashpd::desktop::file_chooser::SelectedFiles;
use gtk::{gdk, gio, glib, prelude::*};
use std::path::Path;
use tauri::{AppHandle, Manager, State};

fn clipboard() -> gtk::Clipboard {
    gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD)
}

#[tauri::command]
pub fn tray_copy(ids: Vec<String>, store: State<'_, Store>) -> Result<(), String> {
    let items = store.selected(&ids)?;
    let clip = clipboard();
    if items
        .iter()
        .all(|i| matches!(i.kind.as_str(), "folder" | "file"))
    {
        let uris: Vec<_> = items
            .iter()
            .map(|i| gio::File::for_path(&i.value).uri().to_string())
            .collect();
        let targets = [
            gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::empty(), 0),
            gtk::TargetEntry::new("x-special/gnome-copied-files", gtk::TargetFlags::empty(), 1),
        ];
        if !clip.set_with_data(&targets, move |_, data, info| {
            if info == 1 {
                let bytes = format!("copy\n{}", uris.join("\n"));
                data.set(&data.target(), 8, bytes.as_bytes());
            } else {
                data.set_uris(&uris.iter().map(String::as_str).collect::<Vec<_>>());
            }
        }) {
            return Err("Pilihan gagal disalin".into());
        }
    } else {
        clip.set_text(
            &items
                .iter()
                .map(|i| i.value.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    Ok(())
}

#[tauri::command]
pub fn tray_paste(app: AppHandle, store: State<'_, Store>) -> Result<TrayMutation, String> {
    let clip = clipboard();
    let paths: Vec<_> = clip
        .wait_for_uris()
        .iter()
        .filter_map(|uri| gio::File::for_uri(uri).path())
        .filter_map(|p| p.into_os_string().into_string().ok())
        .collect();
    if !paths.is_empty() {
        return crate::tray::add_paths(&app, paths);
    }
    let text = clip
        .wait_for_text()
        .ok_or("Clipboard tidak berisi file atau teks")?;
    tray_add_text(app, text.to_string(), store)
}

#[tauri::command]
pub async fn tray_pick_files(app: AppHandle) -> Result<TrayMutation, String> {
    let response = SelectedFiles::open_file()
        .title("Tambahkan ke Tray")
        .multiple(true)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .response()
        .map_err(|e| e.to_string())?;
    let paths = response
        .uris()
        .iter()
        .filter_map(|uri| uri.to_file_path().ok())
        .filter_map(|p| p.into_os_string().into_string().ok())
        .collect();
    tray_add_paths(app, paths).await
}

#[tauri::command]
pub async fn tray_open(id: String, store: State<'_, Store>) -> Result<(), String> {
    let item = store.selected(&[id])?.remove(0);
    let uri = match item.kind.as_str() {
        "file" | "folder" if Path::new(&item.value).exists() => {
            gio::File::for_path(&item.value).uri().to_string()
        }
        "link" if crate::tray::web_link(&item.value).is_some() => item.value,
        _ => return Err("Item tidak dapat dibuka".into()),
    };
    gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tray_reveal(id: String, store: State<'_, Store>) -> Result<(), String> {
    let item = store.selected(&[id])?.remove(0);
    if !matches!(item.kind.as_str(), "file" | "folder") {
        return Err("Pilih file atau folder".into());
    }
    let uri = gio::File::for_path(item.value).uri().to_string();
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    bus.call_sync(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
        "ShowItems",
        Some(&(vec![uri], "").to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
    )
    .map(drop)
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn tray_preview(id: String, store: State<'_, Store>) -> Result<Option<String>, String> {
    let item = store.selected(&[id])?.remove(0);
    if !matches!(item.kind.as_str(), "file" | "folder") {
        return Ok(None);
    }
    let info = gio::File::for_path(item.value)
        .query_info(
            "thumbnail::path,thumbnail::is-valid,standard::icon",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())?;
    let thumbnail = info
        .attribute_byte_string("thumbnail::path")
        .filter(|_| info.boolean("thumbnail::is-valid"))
        .and_then(|p| gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(p.as_str(), 112, 112, true).ok());
    let pixbuf = thumbnail.or_else(|| {
        gtk::IconTheme::default()?
            .lookup_by_gicon(&info.icon()?, 56, gtk::IconLookupFlags::FORCE_SIZE)?
            .load_icon()
            .ok()
    });
    Ok(pixbuf
        .and_then(|p| p.save_to_bufferv("png", &[]).ok())
        .map(|b| format!("data:image/png;base64,{}", glib::base64_encode(&b))))
}

#[tauri::command]
pub async fn sharing_add_peer_clipboard(app: AppHandle) -> Result<sharing::Snapshot, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = send.send(clipboard().wait_for_text().map(|s| s.trim().to_owned()));
    })
    .map_err(|e| e.to_string())?;
    let address = receive
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Salin alamat IP perangkat tujuan.")?;
    sharing::sharing_add_peer(address, app.state::<sharing::Store>()).await
}
