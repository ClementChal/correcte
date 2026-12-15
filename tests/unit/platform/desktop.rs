use super::{Rectangle, centered_position, monitor_with_most_overlap};
use i_slint_backend_winit::winit::dpi::{PhysicalPosition, PhysicalSize};

#[test]
fn selects_the_monitor_with_most_of_the_active_window() {
    let left = Rectangle::new(0, 531, 1920, 1080);
    let right = Rectangle::new(1920, 0, 2560, 1440);
    let active = Rectangle::new(1600, 700, 900, 600);

    assert_eq!(
        monitor_with_most_overlap(active, [left, right]),
        Some(right)
    );
    assert_eq!(
        monitor_with_most_overlap(Rectangle::new(300, 800, 700, 500), [left, right]),
        Some(left)
    );
    assert_eq!(
        monitor_with_most_overlap(Rectangle::new(100, 100, 300, 300), [left, right]),
        None
    );
}

#[test]
fn centers_using_monitor_offset_and_keeps_oversized_windows_at_the_edge() {
    let monitor = Rectangle::new(-1920, 531, 1920, 1080);

    assert_eq!(
        centered_position(monitor, PhysicalSize::new(620, 420)),
        PhysicalPosition::new(-1270, 861)
    );
    assert_eq!(
        centered_position(monitor, PhysicalSize::new(2200, 1200)),
        PhysicalPosition::new(-1920, 531)
    );
}
