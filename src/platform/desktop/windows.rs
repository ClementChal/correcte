use std::io;

use windows_sys::Win32::{
    Foundation::RECT,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        WindowsAndMessaging::{
            GetForegroundWindow, GetWindowRect, SPI_GETCLIENTAREAANIMATION, SetForegroundWindow,
            SystemParametersInfoW,
        },
    },
};

use super::{Error, PhysicalSize, Rectangle, WebviewWindow};

pub(super) fn active_window_bounds() -> Option<Rectangle> {
    let mut bounds = RECT::default();
    // SAFETY: Capture precedes Tauri initialization. Temporarily use physical
    // coordinates so the captured rectangle can be compared with Tauri's monitors.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: GetWindowRect writes to bounds and rejects a missing window.
    let success = unsafe { GetWindowRect(GetForegroundWindow(), &mut bounds) };
    if !previous.is_null() {
        // SAFETY: The previous context was returned for this thread.
        unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    (success != 0).then(|| {
        Rectangle::new(
            bounds.left,
            bounds.top,
            bounds.right.saturating_sub(bounds.left).max(0) as u32,
            bounds.bottom.saturating_sub(bounds.top).max(0) as u32,
        )
    })
}

pub(super) fn fallback_screen_bounds() -> Option<Rectangle> {
    None
}

pub(super) fn activate_window(window: &WebviewWindow) -> Result<(), Box<dyn Error>> {
    let hwnd = window.hwnd()?.0;
    // SAFETY: Windows may decline the foreground request under its focus policy.
    if unsafe { SetForegroundWindow(hwnd) } == 0 {
        return Err(io::Error::other("Windows denied foreground activation").into());
    }
    Ok(())
}

pub(crate) fn animations_enabled() -> bool {
    let mut enabled = 0i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes a Win32 BOOL to the provided output pointer.
    let success = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    success != 0 && enabled != 0
}

pub(super) fn outer_size_on_monitor(
    window: &WebviewWindow,
    target: Rectangle,
) -> tauri::Result<PhysicalSize<u32>> {
    let size = window.outer_size()?;
    let source_scale = window.scale_factor()?;
    let target_scale = window
        .available_monitors()?
        .into_iter()
        .find(|monitor| *monitor.position() == target.origin)
        .map_or(source_scale, |monitor| monitor.scale_factor());
    Ok(size
        .to_logical::<f64>(source_scale)
        .to_physical(target_scale))
}
