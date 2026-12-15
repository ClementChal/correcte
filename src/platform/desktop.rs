use std::error::Error;

use i_slint_backend_winit::WinitWindowAccessor;
use i_slint_backend_winit::winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    monitor::MonitorHandle,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
#[cfg(target_os = "linux")]
mod linux_x11;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux_x11 as native;
#[cfg(target_os = "windows")]
use windows as native;

pub(crate) use native::animations_enabled;
use native::{active_window_bounds, fallback_screen_bounds};

pub(crate) fn activate_window(window: &slint::Window) -> Result<(), Box<dyn Error>> {
    native::activate_window(window)
}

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

pub(crate) struct InitialPlacement {
    active_window: Option<Rectangle>,
}

impl InitialPlacement {
    pub(crate) fn capture() -> Self {
        Self {
            active_window: active_window_bounds(),
        }
    }

    pub(crate) fn center_window(self, window: &Window) {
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
            .or_else(fallback_screen_bounds);
        if let Some(target) = target {
            window.set_outer_position(centered_position(
                target,
                native::outer_size_on_monitor(window, target),
            ));
        }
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
#[path = "../../tests/unit/platform/desktop.rs"]
mod tests;
