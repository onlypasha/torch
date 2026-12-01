# Torch

Torch runs on Windows and on Ubuntu 26.10 (GNOME Shell 51, x86_64). The Linux app uses GTK, WebKitGTK, and XWayland. Its companion GNOME extension places the notch over the clock on the primary monitor. The clock menu can be left enabled or hidden separately with Just Perfection.

## Install on Ubuntu

From the project root, install the built package:

```sh
sudo apt install ./src-tauri/target/release/bundle/deb/NotchApp_0.1.0_amd64.deb
```

After the first installation, sign out and back in so GNOME discovers the bundled extension. Then enable it and launch **NotchApp** from the app grid.

```sh
gnome-extensions enable torch@notchapp
```

Click the notch to open it. Press Escape or click another window to close it. Right-click the notch for settings and **Keluar**. The Ubuntu port keeps existing saved choices. If you previously saved settings in the clock-only version, enable the features you want in **Konfigurasi NotchApp** and select **Simpan dan mulai ulang**.

Torch starts automatically at login and runs with a system tray icon. Use the icon for **Pengaturan Torch…**, **Mulai saat login**, and **Keluar**. Toggle **Mulai saat login** to change autostart.

## Desktop integrations

- Media uses MPRIS players for playback, seeking, shuffle, repeat, and artwork. LRCLIB supplies lyrics. Available controls follow the player's capabilities.
- Tray stores references to files, folders, links, and text. It supports GNOME Files, clipboard, file previews, and drag-and-drop. Sharing sends selected files to a LocalSend receiver.
- The GNOME extension shows notification banners and volume and brightness indicators in the notch while Torch is attached on the desktop. Closing Torch restores GNOME handling. Notification actions operate on the GNOME inbox. Contact pictures depend on the image supplied by the sending app.
- Quick Settings uses WirePlumber for sound, GNOME Settings Daemon for supported backlights, and systemd for session and power actions. Device indicators read charging, NetworkManager, BlueZ and USB state. Hibernate depends on the host configuration.
- Weather supports manual city selection and approximate location through the desktop location portal. Current conditions and forecasts come from Open-Meteo. Calendar, Pomodoro, and the system monitor are available in Nook.

Without the extension, the standalone window opens below the panel. The notification inbox and GNOME panel overlay require the extension.

## Develop and verify

Install Rust and Bun, then run these commands:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev xwayland wireplumber
bun install --frozen-lockfile
bun run tauri dev
```

For an unpackaged development build, install the extension into your user's extensions directory with the GNOME CLI:

```sh
gnome-extensions pack src-tauri/gnome/torch@notchapp --out-dir=/tmp --force
gnome-extensions install /tmp/torch@notchapp.shell-extension.zip
```

Enable it as described above. To build a package and run the automated tests:

```sh
bun run tauri build --bundles deb
bun test
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
```

The Windows overlay checks are in [tests/README.md](tests/README.md).
