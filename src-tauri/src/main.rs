#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
fn init_x11() -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let needs_x11 = std::env::var_os("GDK_BACKEND").as_deref() != Some(std::ffi::OsStr::new("x11"));
    let has_wayland_egl = std::env::var_os("EGL_PLATFORM")
        .is_some_and(|value| value.eq_ignore_ascii_case("wayland"));
    if needs_x11 || has_wayland_egl {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        // Select the X11 backend and clear mismatched Wayland EGL before GTK/WebKit starts.
        let error = std::process::Command::new(executable)
            .args(std::env::args_os().skip(1))
            .env("GDK_BACKEND", "x11")
            .env_remove("EGL_PLATFORM")
            .exec();
        return Err(error.to_string());
    }

    gtk::init().map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn claim_instance() -> Result<Option<gtk::gio::DBusConnection>, String> {
    use gtk::{gio, glib::variant::ToVariant};
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    // A restart briefly overlaps the exiting process and its replacement.
    for _ in 0..8 {
        let reply = bus
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&("com.asus.notchapp.Instance", 4u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                2500,
                gio::Cancellable::NONE,
            )
            .map_err(|e| e.to_string())?;
        if reply.child_get::<u32>(0) == 1 {
            return Ok(Some(bus));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    eprintln!("Torch sudah berjalan pada sesi ini.");
    Ok(None)
}

fn main() {
    #[cfg(target_os = "linux")]
    if let Err(error) = init_x11() {
        eprintln!(
            "Torch could not open an X11 display. On GNOME Wayland, start Torch in a session with XWayland available. {error}"
        );
        std::process::exit(1);
    }

    #[cfg(target_os = "linux")]
    let _instance = match claim_instance() {
        Ok(Some(bus)) => bus,
        Ok(None) => return,
        Err(error) => {
            eprintln!("Torch tidak dapat mendaftarkan sesi: {error}");
            std::process::exit(1);
        }
    };

    #[cfg(all(windows, debug_assertions))]
    if std::env::args().any(|arg| arg == "--notification-status") {
        use windows::{
            ApplicationModel::Package,
            UI::Notifications::{
                Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
                NotificationKinds,
            },
            Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        };

        if let Err(error) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            println!("winrtError=0x{:08X}", error.code().0 as u32);
            return;
        }
        println!("packageIdentity={}", Package::Current().is_ok());
        match UserNotificationListener::Current() {
            Ok(listener) => match listener.GetAccessStatus() {
                Ok(access) => {
                    println!("accessStatus={access:?}");
                    if access == UserNotificationListenerAccessStatus::Allowed {
                        match listener
                            .GetNotificationsAsync(NotificationKinds::Toast)
                            .and_then(|operation| operation.get())
                        {
                            Ok(items) => {
                                println!("notificationCount={}", items.Size().unwrap_or(0))
                            }
                            Err(error) => println!("readError=0x{:08X}", error.code().0 as u32),
                        }
                    }
                }
                Err(error) => println!("accessError=0x{:08X}", error.code().0 as u32),
            },
            Err(error) => println!("accessError=0x{:08X}", error.code().0 as u32),
        }
        unsafe { RoUninitialize() };
        return;
    }
    notch_app_lib::run()
}
