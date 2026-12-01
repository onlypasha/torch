pub mod desktop;
pub mod activity;
pub mod controls;
pub mod media;
pub mod shell;
pub mod tray;
use std::sync::{Arc, Mutex};

use gtk::prelude::*;
use tauri::{Emitter, Manager, WebviewWindow, WindowEvent};

use super::{INITIAL_HEIGHT, INITIAL_NOTCH, INITIAL_WIDTH};

#[derive(Clone, Copy)]
struct InputArea {
    width: f64,
    height: f64,
    radius: f64,
    attached: bool,
    open: bool,
}

impl InputArea {
    fn region(self, width: i32, height: i32) -> gtk::cairo::Region {
        use gtk::cairo::{RectangleInt, Region};

        if self.attached && !self.open {
            return Region::create();
        }
        let input_width = (self.width.ceil() as i32).min(width);
        let input_height = (self.height.ceil() as i32).min(height);
        let left = (width - input_width) / 2;
        let radius = (self.radius.round() as i32)
            .min(input_width / 2)
            .min(input_height);
        let straight_height = input_height - radius;
        let mut rows = vec![RectangleInt::new(left, 0, input_width, straight_height)];
        // The CSS body rounds only the lower corners. The ears are decorative.
        for row in 0..radius {
            let r = f64::from(radius);
            let y = f64::from(row) + 0.5;
            let inset = (r - (r * r - y * y).sqrt()).round() as i32;
            rows.push(RectangleInt::new(
                left + inset,
                straight_height + row,
                input_width - 2 * inset,
                1,
            ));
        }
        Region::create_rectangles(&rows)
    }
}

fn place(window: &gtk::ApplicationWindow) {
    let display = window.display();
    if let Some(monitor) = display.primary_monitor().or_else(|| display.monitor(0)) {
        let area = monitor.workarea();
        let width = (INITIAL_WIDTH as i32).min(area.width());
        let height = (INITIAL_HEIGHT as i32).min(area.height());
        if window.is_mapped() {
            if window.size() != (width, height) {
                window.resize(width, height);
            }
        } else {
            window.set_default_size(width, height);
        }
        let x = area.x() + (area.width() - width) / 2;
        window.move_(x, area.y());
    }
}

fn apply_input_area(
    window: &gtk::ApplicationWindow,
    width: i32,
    height: i32,
    area: &Mutex<InputArea>,
) {
    let area = *area.lock().unwrap();
    window.input_shape_combine_region(Some(&area.region(width, height)));
}

pub fn setup(window: &WebviewWindow) -> tauri::Result<()> {
    let gtk_window = window.gtk_window()?;
    let input = Arc::new(Mutex::new(InputArea {
        width: INITIAL_NOTCH.0,
        height: INITIAL_NOTCH.1,
        radius: 14.0,
        attached: false,
        open: false,
    }));
    window.manage(input.clone());
    apply_input_area(
        &gtk_window,
        INITIAL_WIDTH as i32,
        INITIAL_HEIGHT as i32,
        &input,
    );
    gtk_window.connect_size_allocate({
        let input = input.clone();
        move |window, allocation| {
            apply_input_area(window, allocation.width(), allocation.height(), &input);
        }
    });
    gtk_window.set_focus_on_map(false);
    gtk_window.connect_map(|window| {
        let window = window.downgrade();
        gtk::glib::idle_add_local_once(move || {
            if let Some(window) = window.upgrade() {
                place(&window);
            }
        });
    });
    let weak = gtk_window.downgrade();
    gtk_window
        .display()
        .default_screen()
        .connect_monitors_changed(move |_| {
            if let Some(window) = weak.upgrade() {
                place(&window);
            }
        });
    gtk_window.connect_scale_factor_notify(move |window| {
        place(window);
        apply_input_area(
            window,
            window.allocated_width(),
            window.allocated_height(),
            &input,
        );
    });
    window.on_window_event({
        let app = window.app_handle().clone();
        move |event| {
            if matches!(event, WindowEvent::Focused(false)) {
                let _ = app.emit("notch-click-outside", ());
            }
        }
    });
    place(&gtk_window);
    shell::install(
        window,
        super::config::load(window.app_handle())
            .features
            .notifications,
    );
    window.show()
}

#[tauri::command]
pub fn set_notch_hit(
    window: WebviewWindow,
    width: f64,
    height: f64,
    radius: f64,
    focus: Option<bool>,
    click_through: Option<bool>,
) -> Result<(), String> {
    if window.label() != "main"
        || !width.is_finite()
        || width <= 0.0
        || width > INITIAL_WIDTH
        || !height.is_finite()
        || height <= 0.0
        || height > INITIAL_HEIGHT
        || !radius.is_finite()
        || radius < 0.0
        || radius > width.min(height)
    {
        return Err("Ukuran area klik notch tidak valid.".into());
    }

    let gtk_window = window.gtk_window().map_err(|error| error.to_string())?;
    let input = window.state::<Arc<Mutex<InputArea>>>();
    let input = input.inner();
    {
        let mut area = input.lock().unwrap();
        *area = InputArea {
            width,
            height,
            radius,
            attached: area.attached,
            open: click_through == Some(false),
        };
        shell::geometry(*area);
    }
    apply_input_area(
        &gtk_window,
        gtk_window.allocated_width(),
        gtk_window.allocated_height(),
        input,
    );
    if focus == Some(true) {
        window.set_focus().map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::InputArea;

    #[test]
    fn input_region_leaves_margins_and_rounded_corners_clear() {
        let input = InputArea {
            width: 200.0,
            height: 34.0,
            radius: 14.0,
            attached: false,
            open: false,
        };
        let region = input.region(800, 320);
        assert!(region.contains_point(300, 0));
        assert!(region.contains_point(400, 33));
        assert!(!region.contains_point(299, 0));
        assert!(!region.contains_point(300, 33));
        assert!(!region.contains_point(499, 33));
        assert!(!region.contains_point(400, 34));
    }
}
