use std::error::Error;

use i_slint_backend_winit::WinitWindowAccessor;
use i_slint_backend_winit::winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    monitor::MonitorHandle,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rectangle {
    origin: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

impl Rectangle {
    fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            origin: PhysicalPosition::new(x, y),
            size: PhysicalSize::new(width, height),
        }
    }

    fn from_monitor(monitor: MonitorHandle) -> Self {
        Self {
            origin: monitor.position(),
            size: monitor.size(),
        }
    }

    fn overlap_area(self, other: Self) -> u64 {
        fn overlap(start: i32, size: u32, other_start: i32, other_size: u32) -> u64 {
            let start = i64::from(start);
            let other_start = i64::from(other_start);
            let end = (start + i64::from(size)).min(other_start + i64::from(other_size));
            (end - start.max(other_start)).max(0) as u64
        }

        overlap(
            self.origin.x,
            self.size.width,
            other.origin.x,
            other.size.width,
        ) * overlap(
            self.origin.y,
            self.size.height,
            other.origin.y,
            other.size.height,
        )
    }
}

pub(super) struct InitialPlacement {
    active_window: Option<Rectangle>,
}

impl InitialPlacement {
    pub(super) fn capture() -> Self {
        Self {
            active_window: active_window_bounds(),
        }
    }

    pub(super) fn center_window(self, window: &Window) {
        let target = self
            .active_window
            .and_then(|active| {
                monitor_with_most_overlap(
                    active,
                    window.available_monitors().map(Rectangle::from_monitor),
                )
            })
            .or_else(|| {
                window
                    .primary_monitor()
                    .filter(|monitor| monitor.video_modes().next().is_some())
                    .or_else(|| window.available_monitors().next())
                    .map(Rectangle::from_monitor)
            })
            .or_else(x11_screen_bounds);
        if let Some(target) = target {
            window.set_outer_position(centered_position(target, window.outer_size()));
        }
    }
}

fn active_window_bounds() -> Option<Rectangle> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let active_window = connection
        .intern_atom(true, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
    if active_window == x11rb::NONE {
        return None;
    }
    let property = connection
        .get_property(false, root, active_window, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let window = property.value32()?.next().filter(|&id| id != x11rb::NONE)?;
    let geometry = connection.get_geometry(window).ok()?;
    let origin = connection.translate_coordinates(window, root, 0, 0).ok()?;
    let geometry = geometry.reply().ok()?;
    let origin = origin.reply().ok()?;
    origin.same_screen.then(|| {
        Rectangle::new(
            i32::from(origin.dst_x),
            i32::from(origin.dst_y),
            u32::from(geometry.width),
            u32::from(geometry.height),
        )
    })
}

fn x11_screen_bounds() -> Option<Rectangle> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let screen = &connection.setup().roots[screen];
    Some(Rectangle::new(
        0,
        0,
        u32::from(screen.width_in_pixels),
        u32::from(screen.height_in_pixels),
    ))
}

pub(super) fn activate_window(window: &slint::Window) -> Result<(), Box<dyn Error>> {
    let window = window
        .with_winit_window(x11_window_id)
        .flatten()
        .ok_or("Fenêtre X11 indisponible.")?;
    let (connection, _) = x11rb::connect(None)?;
    let root = connection.get_geometry(window)?.reply()?.root;
    let atom = connection
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
        .reply()?
        .atom;
    // EWMH source 2 identifies activation requested directly by the user.
    let event = ClientMessageEvent::new(32, window, atom, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
    connection
        .send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
            event,
        )?
        .check()?;
    Ok(())
}

fn x11_window_id(window: &Window) -> Option<u32> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

fn monitor_with_most_overlap(
    active: Rectangle,
    monitors: impl IntoIterator<Item = Rectangle>,
) -> Option<Rectangle> {
    monitors
        .into_iter()
        .map(|monitor| (monitor, monitor.overlap_area(active)))
        .filter(|&(_, overlap)| overlap > 0)
        .max_by_key(|&(_, overlap)| overlap)
        .map(|(monitor, _)| monitor)
}

fn centered_position(monitor: Rectangle, size: PhysicalSize<u32>) -> PhysicalPosition<i32> {
    PhysicalPosition::new(
        monitor
            .origin
            .x
            .saturating_add((monitor.size.width.saturating_sub(size.width) / 2) as i32),
        monitor
            .origin
            .y
            .saturating_add((monitor.size.height.saturating_sub(size.height) / 2) as i32),
    )
}

#[cfg(test)]
#[path = "../../tests/unit/window_placement.rs"]
mod tests;
