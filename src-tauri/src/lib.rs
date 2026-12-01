//! Native notch overlay.
//!
//! This module owns everything native: window styling, positioning, the
//! click-through state and the mouse hook. UI behaviour lives in the webview.
//!
//! Three Windows behaviours were *measured* here rather than assumed, and they
//! shape the whole design:
//!
//! 1. Resizing the native window makes WebView2 re-create its surface, which
//!    blanks the notch for ~2 frames (~35 ms) on every shrink. So the window
//!    keeps the expanded size for its whole life and never resizes.
//! 2. The webview receives mouse events over fully transparent pixels, so an
//!    unmodified collapsed window would quietly swallow desktop clicks across
//!    the whole window.
//! 3. Neither a window region (`SetWindowRgn`) nor answering `WM_NCHITTEST`
//!    restrains that: the region is ignored by Tauri's composition-based window
//!    (painting and hit-testing both unchanged), and the parent window procedure
//!    never even sees `WM_NCHITTEST` because WebView2 delivers input through its
//!    own composition path.
//!
//! What does work is `WS_EX_TRANSPARENT | WS_EX_LAYERED`, which makes the whole
//! window click-through without disturbing the composited rendering. The
//! collapsed window is therefore fully click-through, and the low-level mouse
//! hook is what notices a click on the notch - and *swallows* it, so the click
//! does not leak into whatever application is underneath.
//!
//! 4. A foreground window that covers the collapsed notch makes it slide away
//!    (autohide), and it only comes back when the cursor is bumped against the
//!    top edge. That is a separate concern from click-through: while hidden
//!    there is nothing to click, so the hook stops swallowing and the press
//!    falls through to the covering application.

use tauri::menu::{Menu, MenuItem};
use tauri::{Manager, WebviewWindow};
mod config;
#[cfg(target_os = "linux")]
mod linux;

/// The window is deliberately larger than the widest panel: the opening
/// spring overshoots by a few percent of its travel - the compact tab panel is
/// now 640x200, and the Nook's pinned column widens it to 752 - and the window
/// is never resized mid-animation, so that room has to exist from the start.
/// The margins are transparent and, while the panel is open, they are what the
/// hook treats as "outside". Keep the reserved 800 logical width so no later
/// step needs a resize and the blinking surface re-creation it would cause.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const INITIAL_WIDTH: f64 = 800.0;
#[cfg(any(target_os = "windows", target_os = "linux"))]
const INITIAL_HEIGHT: f64 = 320.0;

/// Startup silhouette: must match COLLAPSED in src/App.tsx. The frontend
/// re-asserts the same values as soon as it mounts; this is only so the window
/// does not swallow clicks in the first few frames after launch.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const INITIAL_NOTCH: (f64, f64) = (200.0, 34.0);

#[cfg(all(test, target_os = "windows"))]
mod window_z_order_tests {
    use windows::{core::w, Win32::{Foundation::HWND, UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GWL_EXSTYLE, HWND_NOTOPMOST, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    }}};
    #[test]
    fn raising_overlay_restores_topmost_without_changing_geometry_or_focus() {
        // An invisible test window: no real application is moved or activated.
        let window = unsafe { CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"), w!("Notch z-order regression"), WS_POPUP,
            -2000, -2000, 800, 320, None, None, None, None) };
        assert_ne!(window, HWND::default());
        struct Cleanup(HWND);
        impl Drop for Cleanup { fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } } }
        let _cleanup = Cleanup(window);
        let foreground = unsafe { GetForegroundWindow() };
        let mut before = Default::default();
        unsafe { GetWindowRect(window, &mut before).unwrap(); }
        for _ in 0..2 {
            unsafe { SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE).unwrap(); }
            super::win::raise(window).unwrap();
            let style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) };
            assert_ne!(style & WS_EX_TOPMOST.0 as i32, 0);
            assert_ne!(style & WS_EX_NOACTIVATE.0 as i32, 0);
            let mut after = Default::default();
            unsafe { GetWindowRect(window, &mut after).unwrap(); }
            assert_eq!(before, after);
            assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        }
    }
}

/// Activity indicators - charger, network, Bluetooth, USB - and the events they
/// raise for the webview to display in place of the clock.
#[cfg(target_os = "windows")]
mod activity;

#[cfg(target_os = "windows")]
mod media;

#[cfg(any(windows, target_os = "linux"))]
mod tray;

#[cfg(target_os = "windows")]
mod tray_drop;

#[cfg(target_os = "windows")]
mod tray_preview;

#[cfg(any(windows, target_os = "linux"))]
mod sharing;

#[cfg(target_os = "windows")]
mod sharing_clipboard;

#[cfg(target_os = "windows")]
mod notifications;

#[cfg(any(windows, target_os = "linux"))]
mod weather;

#[cfg(target_os = "windows")]
mod sysinfo;

#[cfg(target_os = "windows")]
mod volume;

/// Global volume keys and the HUD's brightness watcher. Both feed events to the
/// webview; neither draws anything.
#[cfg(target_os = "windows")]
mod keyboard;

#[cfg(target_os = "windows")]
mod hud;

#[cfg(target_os = "windows")]
mod win {
    pub use platform_impl::*;

    mod platform_impl {
        use tauri::WebviewWindow;

        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongW,
            SetWindowPos, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        };

        pub fn raw(window: &WebviewWindow) -> Option<HWND> {
            window.hwnd().ok().map(|h| HWND(h.0 as _))
        }

        /// Transparent, borderless and *never* focusable: the notch must not
        /// steal focus from whatever the user is actually working in.
        pub fn apply_styles(window: &WebviewWindow) {
            let Some(hwnd) = raw(window) else { return };
            unsafe {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                let next = ex | WS_EX_NOACTIVATE.0 as i32 | WS_EX_TOOLWINDOW.0 as i32;
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next);
            }
        }

        /// Keep the overlay in the topmost band without taking keyboard focus.
        pub fn raise(hwnd: HWND) -> windows::core::Result<()> {
            unsafe {
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)
            }
        }

        /// Initial placement also establishes the actual native z-order.
        pub fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> windows::core::Result<()> {
            unsafe {
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE)
            }
        }

        /// Toggle click-through. `WS_EX_LAYERED` is what makes the system honour
        /// `WS_EX_TRANSPARENT` for hit-testing; measured to leave the composited
        /// rendering untouched.
        pub fn set_click_through(window: &WebviewWindow, enabled: bool) {
            let Some(hwnd) = raw(window) else { return };
            unsafe {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                let bits = WS_EX_LAYERED.0 as i32 | WS_EX_TRANSPARENT.0 as i32;
                let next = if enabled { ex | bits } else { ex & !bits };
                if next != ex {
                    let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next);
                }
            }
        }
    }
}

/// Position the window horizontally centred on its monitor and flush with the
/// top edge. `width`/`height` are logical pixels.
#[cfg(target_os = "windows")]
#[tauri::command]
fn set_notch_size(window: WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    let monitor = window
        .current_monitor()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no monitor".to_string())?;

    let scale = monitor.scale_factor();
    let logical_width = monitor.size().width as f64 / scale;
    let origin = monitor.position();

    let x = origin.x as f64 / scale + (logical_width - width) / 2.0;
    let y = origin.y as f64 / scale;

    let hwnd = win::raw(&window).ok_or("no hwnd")?;
    win::place(
        hwnd,
        (x * scale).round() as i32,
        (y * scale).round() as i32,
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    )
    .map_err(|e| e.to_string())
}

/// Geometry of the current notch silhouette, in physical pixels. The hook needs
/// it both to recognise a click on the collapsed notch (while the whole window
/// is click-through) and to tell a click inside the open panel from a click
/// that should close it.
#[cfg(target_os = "windows")]
mod notch_geometry {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    static COLLAPSED: AtomicBool = AtomicBool::new(false);
    static WIDTH: AtomicI32 = AtomicI32::new(0);
    static HEIGHT: AtomicI32 = AtomicI32::new(0);

    pub fn set(collapsed: bool, width: i32, height: i32) {
        WIDTH.store(width, Ordering::Relaxed);
        HEIGHT.store(height, Ordering::Relaxed);
        COLLAPSED.store(collapsed, Ordering::Relaxed);
    }

    pub fn is_collapsed() -> bool {
        COLLAPSED.load(Ordering::Relaxed)
    }

    /// Screen-space rect of the silhouette: centred horizontally in the window
    /// and flush with its top edge, matching the webview layout.
    pub fn rect(window: &windows::Win32::Foundation::RECT) -> (i32, i32, i32, i32) {
        let width = WIDTH.load(Ordering::Relaxed);
        let height = HEIGHT.load(Ordering::Relaxed);
        let window_width = window.right - window.left;
        let left = window.left + (window_width - width) / 2;
        (left, window.top, left + width, window.top + height)
    }
}

/// Tell the native side which silhouette is currently on screen, in logical
/// pixels, and whether the window should be click-through. Collapsed is
/// click-through (the hook feeds the webview the clicks instead); expanded
/// keeps the whole window interactive.
#[cfg(target_os = "windows")]
#[tauri::command]
fn set_notch_hit(
    window: WebviewWindow,
    width: f64,
    height: f64,
    click_through: bool,
) -> Result<(), String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    notch_geometry::set(
        click_through,
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    );
    win::set_click_through(&window, click_through);
    // Reassert after changing extended styles, before the expansion starts.
    // Preserving the old z-order can leave the panel behind the source app.
    if !click_through {
        if let Some(hwnd) = win::raw(&window) {
            win::raise(hwnd).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

// The window is WS_EX_NOACTIVATE, and while collapsed it is fully click-through,
// so it never sees the clicks that land on other applications - or on itself.
// A low-level mouse hook is therefore the only way to notice both "the user
// clicked the notch" and "the user clicked away", and it is also what lets the
// notch click be swallowed instead of leaking to the window underneath.
#[cfg(target_os = "windows")]
mod mouse_hook {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::mpsc::Sender;

    use tauri::{Emitter, Manager};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, GetWindowRect, HHOOK, MSG, MSLLHOOKSTRUCT,
        SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
    };

    /// Fired when the panel is open and the user clicks anywhere outside it.
    pub const OUTSIDE_EVENT: &str = "notch-click-outside";
    /// Fired when the user clicks the collapsed notch (the click is swallowed).
    pub const PRESS_EVENT: &str = "notch-press";
    /// Fired when the user right-clicks the collapsed notch (also swallowed).
    pub const CONTEXT_EVENT: &str = "notch-context";

    enum Signal {
        Outside,
        Press,
        Context,
    }

    static NOTIFY: OnceLock<Sender<Signal>> = OnceLock::new();
    static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
    static OPEN: AtomicBool = AtomicBool::new(false);
    /// Set while the notch context menu is up. That menu is modal and its clicks
    /// come through this same hook, so the hook has to stand down completely or
    /// it would read a click on a menu item as a click on the notch.
    static MENU_OPEN: AtomicBool = AtomicBool::new(false);
    /// Set while we swallow a notch click, so the matching button-up is
    /// swallowed too and the application underneath never sees half a click.
    static SWALLOW_L_UP: AtomicBool = AtomicBool::new(false);
    /// A right-press on the collapsed notch, waiting for its release.
    static PENDING_R_UP: AtomicBool = AtomicBool::new(false);

    pub fn set_panel_open(open: bool) {
        OPEN.store(open, Ordering::Relaxed);
        if !open {
            SWALLOW_L_UP.store(false, Ordering::Relaxed);
        }
    }

    pub fn set_menu_open(open: bool) {
        MENU_OPEN.store(open, Ordering::Relaxed);
    }

    pub(crate) fn is_open() -> bool {
        OPEN.load(Ordering::Relaxed)
    }

    pub(crate) fn target_hwnd() -> HWND {
        HWND(TARGET_HWND.load(Ordering::Relaxed))
    }

    pub(crate) fn window_rect() -> Option<RECT> {
        let raw = TARGET_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return None;
        }
        let mut rect = RECT::default();
        unsafe { GetWindowRect(HWND(raw), &mut rect).ok()? };
        Some(rect)
    }

    /// The hook thread must stay allocation- and IPC-free, so a signal is just
    /// handed to the emitter thread and forgotten.
    fn notify(signal: Signal) {
        if let Some(tx) = NOTIFY.get() {
            let _ = tx.send(signal);
        }
    }

    /// Runs on the hook thread.
    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && !MENU_OPEN.load(Ordering::Relaxed) {
            let message = wparam.0 as u32;

            if message == WM_LBUTTONDOWN || message == WM_RBUTTONDOWN {
                if let Some(info) = unsafe { (lparam.0 as *const MSLLHOOKSTRUCT).as_ref() } {
                    let POINT { x, y } = info.pt;
                    if let Some(rect) = window_rect() {
                        // The silhouette is the panel while it is open and the
                        // notch bar while it is collapsed, so one rect answers
                        // both questions.
                        let (pl, pt, pr, pb) = super::notch_geometry::rect(&rect);
                        let inside = x >= pl && x < pr && y >= pt && y < pb;

                        if OPEN.load(Ordering::Relaxed) {
                            // The window has transparent margins for the spring
                            // overshoot, so "outside the window" is not the same
                            // as "outside the panel".
                            if !inside {
                                notify(Signal::Outside);
                            }
                        } else if super::notch_geometry::is_collapsed()
                            && !super::autohide::is_hidden()
                            && inside
                        {
                            // The collapsed window is click-through, so this
                            // click never reaches the webview: swallow it so it
                            // does not reach the window below either. A right
                            // press only arms the release; the menu is opened
                            // there, because a menu shown while the button is
                            // still down can dismiss itself immediately.
                            //
                            // While the notch is auto-hidden there is no notch
                            // to click: the press must fall through to whatever
                            // application is on top, exactly like the WPF
                            // original did.
                            if message == WM_RBUTTONDOWN {
                                PENDING_R_UP.store(true, Ordering::Relaxed);
                            } else {
                                notify(Signal::Press);
                                SWALLOW_L_UP.store(true, Ordering::Relaxed);
                            }
                            return LRESULT(1);
                        }
                    }
                }
            } else if message == WM_LBUTTONUP && SWALLOW_L_UP.swap(false, Ordering::Relaxed) {
                return LRESULT(1);
            } else if message == WM_RBUTTONUP && PENDING_R_UP.swap(false, Ordering::Relaxed) {
                notify(Signal::Context);
                return LRESULT(1);
            }
        }
        unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
    }

    pub fn install(app: &tauri::AppHandle) {
        if let Some(window) = app.get_webview_window("main") {
            if let Some(hwnd) = super::win::raw(&window) {
                TARGET_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
            }
        }

        let (tx, rx) = std::sync::mpsc::channel::<Signal>();
        let _ = NOTIFY.set(tx);

        let emitter = app.clone();
        std::thread::spawn(move || {
            for signal in rx {
                let event = match signal {
                    Signal::Outside => OUTSIDE_EVENT,
                    Signal::Press => PRESS_EVENT,
                    Signal::Context => CONTEXT_EVENT,
                };
                let _ = emitter.emit(event, ());
            }
        });

        std::thread::spawn(|| unsafe {
            let module = match GetModuleHandleW(None) {
                Ok(module) => module,
                Err(_) => return,
            };
            let hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), HINSTANCE(module.0), 0)
            {
                Ok(hook) => hook,
                Err(_) => return,
            };

            let mut msg = MSG::default();
            // GetMessageW returns 0 on WM_QUIT and -1 on error: stop on both.
            while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = UnhookWindowsHookEx(hook);
        });
    }
}

/// Autohide, ported from the WPF original (`MainWindow.CheckCollision`): while
/// the foreground window covers the collapsed notch, the notch slides away, and
/// it comes back when the cursor is bumped against the very top edge inside the
/// notch's width. Any foreground window counts, not just maximised ones.
///
/// Two deliberate differences from the WPF version:
///
/// * The WPF window was focusable, so clicking the notch made it the foreground
///   window and its `fg == myHwnd` early return is what kept an open panel from
///   hiding. This window is `WS_EX_NOACTIVATE` and is *never* foreground, so
///   the equivalent rule is stated directly: an open panel does not autohide.
/// * The state lives here as a flag rather than being applied by the monitor,
///   because the webview owns the animation. The monitor only reports what it
///   sees; the webview applies it, animates, and calls back with the result.
#[cfg(target_os = "windows")]
mod autohide {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use tauri::Emitter;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect,
    };

    pub const HIDDEN_EVENT: &str = "notch-autohide";

    static HIDDEN: AtomicBool = AtomicBool::new(false);

    /// Whether the webview is currently showing the notch.
    pub fn is_hidden() -> bool {
        HIDDEN.load(Ordering::Relaxed)
    }

    /// Called once the webview has actually applied (and animated to) the state.
    pub fn set_hidden(hidden: bool) {
        HIDDEN.store(hidden, Ordering::Relaxed);
    }

    /// Desktop, taskbar and the shell's own overlay windows are not "an
    /// application covering the notch" - same list as the WPF original.
    const EXCLUDED_CLASSES: [&str; 5] = [
        "WorkerW",
        "Progman",
        "Shell_TrayWnd",
        "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow",
    ];

    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    /// True when the notch should be out of the way.
    fn should_hide() -> bool {
        // No autohide while the panel is open - see the note above.
        if super::mouse_hook::is_open() {
            return false;
        }

        let Some(my) = super::mouse_hook::window_rect() else {
            return false;
        };

        let fg = unsafe { GetForegroundWindow() };
        if fg.0 == 0 || fg == super::mouse_hook::target_hwnd() {
            return false;
        }
        if EXCLUDED_CLASSES.contains(&class_of(fg).as_str()) {
            return false;
        }

        let mut fg_rect = RECT::default();
        if unsafe { GetWindowRect(fg, &mut fg_rect) }.is_err() {
            return false;
        }

        let (left, top, right, bottom) = super::notch_geometry::rect(&my);
        // 2px of slack, as in the original: a window that only just touches the
        // notch should not count.
        let overlaps = fg_rect.left < right + 2
            && fg_rect.right > left - 2
            && fg_rect.top < bottom + 2
            && fg_rect.bottom > top - 2;
        if !overlaps {
            return false;
        }

        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            return false;
        }

        // Bumping the absolute top edge is the only way back once hidden;
        // while visible, merely being inside the notch also keeps it out.
        let bumping = cursor.y <= my.top && cursor.x >= left && cursor.x <= right;
        let inside = cursor.y >= my.top
            && cursor.y <= my.top + (bottom - top) + 5
            && cursor.x >= left
            && cursor.x <= right;
        let wants_show = if is_hidden() { bumping } else { bumping || inside };

        !wants_show
    }

    pub fn install(app: &tauri::AppHandle) {
        let emitter = app.clone();
        std::thread::spawn(move || {
            let mut reported = false;
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let hide = should_hide();
                if hide != reported {
                    reported = hide;
                    let _ = emitter.emit(HIDDEN_EVENT, hide);
                }
            }
        });
    }
}

/// Kept as a plain function so `setup` and the commands share one code path.
#[cfg(target_os = "windows")]
#[tauri::command]
fn set_panel_open(open: bool) {
    mouse_hook::set_panel_open(open);
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn tray_set_active(active: bool) {
    keyboard::set_tray_active(active);
}

/// The webview reporting that it has applied the autohide state. Only needed so
/// the mouse hook knows whether there is a notch to click.
#[cfg(target_os = "windows")]
#[tauri::command]
fn set_notch_hidden(hidden: bool) {
    autohide::set_hidden(hidden);
}

/// Menu id for the exit entry, matched in the menu event handler below.
const EXIT_MENU_ID: &str = "exit";

/// Show the notch context menu at the cursor. Deliberately synchronous so it
/// runs on the main thread - `TrackPopupMenu` needs the thread that owns the
/// window. Configuration opens in its own focusable window.
#[tauri::command]
fn show_notch_menu(window: WebviewWindow, keyboard: Option<bool>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    mouse_hook::set_menu_open(true);
    #[cfg(not(target_os = "linux"))]
    let _ = keyboard;

    let shown = (|| -> tauri::Result<()> {
        let exit = MenuItem::with_id(window.app_handle(), EXIT_MENU_ID, "Keluar", true, None::<&str>)?;
        let settings = MenuItem::with_id(window.app_handle(), "settings", "Konfigurasi NotchApp…", true, None::<&str>)?;
        let menu = Menu::with_items(window.app_handle(), &[&settings, &exit])?;
        #[cfg(target_os = "linux")]
        if keyboard == Some(true) {
            use gtk::prelude::WidgetExt;
            let x = f64::from(window.gtk_window()?.allocated_width()) / 2.0;
            return window.popup_menu_at(&menu, tauri::LogicalPosition::new(x, INITIAL_NOTCH.1));
        }
        window.popup_menu(&menu)
    })();

    #[cfg(target_os = "windows")]
    mouse_hook::set_menu_open(false);

    shown.map_err(|e| e.to_string())
}

/// The webview's media transport buttons. The worker owns the WinRT session and
/// runs the action on its own apartment, then polls again immediately.
#[cfg(target_os = "windows")]
#[tauri::command]
fn media_control(control: tauri::State<'_, media::Control>, action: String) -> Result<(), String> {
    media::command(&control, &action)
}

/// A seek is a *request*: the panel shows it optimistically, and the worker
/// verifies it against the player before reporting back on `media-seek`.
#[cfg(target_os = "windows")]
#[tauri::command]
fn media_seek(
    control: tauri::State<'_, media::Control>,
    position_ms: u64,
    token: Option<u64>,
    expected: Option<media::ExpectedTrack>,
) -> Result<(), String> {
    media::seek(&control, position_ms, token, expected)
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn media_shuffle(control: tauri::State<'_, media::Control>, active: bool) {
    media::shuffle(&control, active);
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn media_repeat(control: tauri::State<'_, media::Control>) {
    media::repeat(&control, true);
}

/// "The panel just opened": send the whole state, artwork included, instead of
/// waiting for the next poll to notice a change.
#[cfg(target_os = "windows")]
#[tauri::command]
fn media_snapshot(control: tauri::State<'_, media::Control>) {
    media::snapshot(&control);
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn media_polling(control: tauri::State<'_, media::Control>, active: bool) {
    media::set_polling(&control, active);
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn sysinfo_stats() -> sysinfo::SystemStats {
    sysinfo::get_stats()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn quicksettings_get() -> sysinfo::QuickSettingsState {
    sysinfo::get_quick_settings()
}

#[cfg(target_os = "windows")]
#[tauri::command]
async fn brightness_set(value: i32) -> Result<(), String> {
    // The write waits for the panel to settle; keep that off the IPC thread.
    let result = tauri::async_runtime::spawn_blocking(move || sysinfo::set_brightness(value))
        .await
        .map_err(|error| error.to_string())?;
    if result.is_ok() {
        // The watcher is about to see this value; it must not mistake our own
        // write for an Fn-key press.
        hud::note_brightness(value);
    }
    result
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn dnd_toggle() -> Result<bool, String> {
    sysinfo::toggle_dnd()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn system_lock() -> Result<(), String> {
    sysinfo::action_lock()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn system_sleep() -> Result<(), String> {
    sysinfo::action_sleep()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn system_hibernate() -> Result<(), String> {
    sysinfo::action_hibernate()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn system_shutdown() -> Result<(), String> {
    sysinfo::action_shutdown()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn volume_get() -> Result<volume::Volume, String> {
    volume::get()
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn volume_set(level: f32, muted: bool) -> Result<(), String> {
    volume::set(level, muted)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "settings" { config::open(app); }
            if event.id().as_ref() == EXIT_MENU_ID {
                app.exit(0);
            }
        })
        .setup(|app| {
            let window = app
                .get_webview_window("main")
                .ok_or("main window missing")?;

            #[cfg(target_os = "windows")]
            {
                let config = config::load(app.handle());
                win::apply_styles(&window);
                mouse_hook::install(app.handle());
                autohide::install(app.handle());
                if config.features.activity { activity::install(app.handle()); }
                keyboard::install(app.handle());
                hud::install(app.handle());
                if config.features.media { app.manage(media::install(app.handle().clone())); }
                if config.features.tray { app.manage(tray::Store::load(app.handle()).map_err(std::io::Error::other)?); }
                if config.features.sharing { app.manage(sharing::Store::new(app.handle().clone()).map_err(std::io::Error::other)?); }
                if config.features.notifications { app.manage(notifications::install(app.handle().clone())); }
                if config.features.tray { tray_drop::install(app.handle()); }

                // Position it before the first frame so it doesn't flash elsewhere.
                set_notch_size(window.clone(), INITIAL_WIDTH, INITIAL_HEIGHT)
                    .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
                let (w, h) = INITIAL_NOTCH;
                win::set_click_through(&window, true);
                let scale = window.scale_factor().unwrap_or(1.0);
                notch_geometry::set(true, (w * scale).round() as i32, (h * scale).round() as i32);
            }

            #[cfg(target_os = "linux")]
            {
                let config = config::load(app.handle());
                if config.features.tray { app.manage(tray::Store::load(app.handle()).map_err(std::io::Error::other)?); }
                if config.features.sharing { app.manage(sharing::Store::new(app.handle().clone()).map_err(std::io::Error::other)?); }
                if config.features.media { app.manage(linux::media::install(app.handle().clone())); }
                if config.features.activity { linux::activity::install(app.handle().clone()); }
                linux::desktop::setup(app)?;
                linux::setup(&window)?;
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            config::config_get,
            config::config_save,
            config::config_open,
            #[cfg(target_os = "linux")]
            linux::set_notch_hit,
            #[cfg(any(windows, target_os = "linux"))]
            weather::weather_search,
            #[cfg(any(windows, target_os = "linux"))]
            weather::weather_get,
            #[cfg(any(windows, target_os = "linux"))]
            weather::weather_windows_location,
            #[cfg(any(windows, target_os = "linux"))]
            weather::weather_open_source,
            #[cfg(target_os = "windows")]
            set_notch_size,
            #[cfg(target_os = "windows")]
            set_notch_hit,
            #[cfg(target_os = "windows")]
            set_panel_open,
            #[cfg(target_os = "windows")]
            set_notch_hidden,
            #[cfg(target_os = "windows")]
            media_control,
            #[cfg(target_os = "linux")]
            linux::media::media_control,
            #[cfg(target_os = "windows")]
            media_seek,
            #[cfg(target_os = "linux")]
            linux::media::media_seek,
            #[cfg(target_os = "windows")]
            media_shuffle,
            #[cfg(target_os = "linux")]
            linux::media::media_shuffle,
            #[cfg(target_os = "windows")]
            media_repeat,
            #[cfg(target_os = "linux")]
            linux::media::media_repeat,
            #[cfg(target_os = "windows")]
            media_snapshot,
            #[cfg(target_os = "linux")]
            linux::media::media_snapshot,
            #[cfg(target_os = "windows")]
            media_polling,
            #[cfg(target_os = "linux")]
            linux::media::media_polling,
            #[cfg(any(windows, target_os = "linux"))]
            tray::tray_snapshot,
            #[cfg(target_os = "windows")]
            tray_preview::tray_preview,
            #[cfg(target_os = "linux")]
            linux::tray::tray_preview,
            #[cfg(target_os = "windows")]
            tray_set_active,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_snapshot,
            #[cfg(target_os = "windows")]
            sharing_clipboard::sharing_add_peer_clipboard,
            #[cfg(target_os = "linux")]
            linux::tray::sharing_add_peer_clipboard,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_active,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_refresh,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_add_peer,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_send,
            #[cfg(any(windows, target_os = "linux"))]
            sharing::sharing_cancel,
            #[cfg(target_os = "windows")]
            notifications::notifications_snapshot,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_snapshot,
            #[cfg(target_os = "windows")]
            notifications::notifications_refresh,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_refresh,
            #[cfg(target_os = "windows")]
            notifications::notifications_request_access,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_request_access,
            #[cfg(target_os = "windows")]
            notifications::notifications_dismiss,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_dismiss,
            #[cfg(target_os = "windows")]
            notifications::notifications_clear,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_clear,
            #[cfg(target_os = "windows")]
            notifications::notifications_open,
            #[cfg(target_os = "linux")]
            linux::shell::notifications_open,
            #[cfg(target_os = "windows")]
            notifications::notifications_settings,
            #[cfg(any(windows, target_os = "linux"))]
            tray::tray_add_paths,
            #[cfg(any(windows, target_os = "linux"))]
            tray::tray_add_text,
            #[cfg(any(windows, target_os = "linux"))]
            tray::tray_remove,
            #[cfg(any(windows, target_os = "linux"))]
            tray::tray_clear,
            #[cfg(target_os = "windows")]
            tray::tray_open,
            #[cfg(target_os = "linux")]
            linux::tray::tray_open,
            #[cfg(target_os = "windows")]
            tray::tray_reveal,
            #[cfg(target_os = "linux")]
            linux::tray::tray_reveal,
            #[cfg(target_os = "windows")]
            tray::tray_copy,
            #[cfg(target_os = "linux")]
            linux::tray::tray_copy,
            #[cfg(target_os = "windows")]
            tray::tray_paste,
            #[cfg(target_os = "linux")]
            linux::tray::tray_paste,
            #[cfg(target_os = "windows")]
            tray::tray_pick_files,
            #[cfg(target_os = "linux")]
            linux::tray::tray_pick_files,
            #[cfg(target_os = "windows")]
            tray::tray_start_drag,
            #[cfg(target_os = "windows")]
            volume_get,
            #[cfg(target_os = "linux")]
            linux::controls::volume_get,
            #[cfg(target_os = "windows")]
            volume_set,
            #[cfg(target_os = "linux")]
            linux::controls::volume_set,
            #[cfg(target_os = "windows")]
            sysinfo_stats,
            #[cfg(target_os = "linux")]
            linux::controls::sysinfo_stats,
            #[cfg(target_os = "windows")]
            quicksettings_get,
            #[cfg(target_os = "linux")]
            linux::controls::quicksettings_get,
            #[cfg(target_os = "windows")]
            brightness_set,
            #[cfg(target_os = "linux")]
            linux::controls::brightness_set,
            #[cfg(target_os = "windows")]
            dnd_toggle,
            #[cfg(target_os = "linux")]
            linux::controls::dnd_toggle,
            #[cfg(target_os = "windows")]
            system_lock,
            #[cfg(target_os = "linux")]
            linux::controls::system_lock,
            #[cfg(target_os = "windows")]
            system_sleep,
            #[cfg(target_os = "linux")]
            linux::controls::system_sleep,
            #[cfg(target_os = "windows")]
            system_hibernate,
            #[cfg(target_os = "linux")]
            linux::controls::system_hibernate,
            #[cfg(target_os = "windows")]
            system_shutdown,
            #[cfg(target_os = "linux")]
            linux::controls::system_shutdown,
            show_notch_menu
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
