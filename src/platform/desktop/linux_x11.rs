use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{Error, Rectangle, WebviewWindow};

use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
};

pub(super) fn active_window_bounds() -> Option<Rectangle> {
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

pub(super) fn fallback_screen_bounds() -> Option<Rectangle> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let screen = &connection.setup().roots[screen];
    Some(Rectangle::new(
        0,
        0,
        u32::from(screen.width_in_pixels),
        u32::from(screen.height_in_pixels),
    ))
}

pub(super) fn activate_window(window: &WebviewWindow) -> Result<(), Box<dyn Error>> {
    let Some(window) = x11_window_id(window) else {
        return window.set_focus().map_err(Into::into);
    };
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

fn x11_window_id(window: &WebviewWindow) -> Option<u32> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

pub(crate) fn animations_enabled() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout == b"true\n")
}

pub(super) fn outer_size_on_monitor(
    window: &WebviewWindow,
    _: Rectangle,
) -> tauri::Result<super::PhysicalSize<u32>> {
    window.outer_size()
}
