use std::sync::Mutex;

use tauri::{State, WebviewWindow, ipc::Channel};

use crate::{config::Theme, platform::desktop};

use super::{
    Desktop, Runtime, editor,
    view::{self, Bootstrap, Update},
};

#[tauri::command]
pub(super) fn connect(state: State<'_, Mutex<Desktop>>, updates: Channel<Update>) -> Bootstrap {
    let mut desktop = state.lock().expect("desktop state");
    desktop.updates = Some(updates);
    let theme = match desktop.theme {
        Theme::System => "system",
        Theme::Light => "light",
        Theme::Dark => "graphite",
    };
    Bootstrap {
        language: desktop.localizer.language_code(),
        theme,
        shortcuts: desktop.shortcuts.clone(),
        labels: view::labels(&desktop.localizer, &desktop.shortcuts),
        initial: desktop.snapshot(true, true),
    }
}

#[tauri::command]
pub(super) fn frontend_ready(
    window: WebviewWindow,
    state: State<'_, Mutex<Desktop>>,
) -> Result<(), String> {
    let mut desktop = state.lock().expect("desktop state");
    if desktop.ready {
        return Ok(());
    }
    window.show().map_err(|error| error.to_string())?;
    if let Err(error) = desktop::activate_window(&window) {
        log::warn!("window_activation_failed error={error}");
    }
    desktop.ready = true;
    log::info!(
        "window_ready ui_ms={}",
        desktop.started_at.elapsed().as_millis()
    );
    match &desktop.runtime {
        Runtime::Ready(worker) => {
            worker.preload();
        }
        Runtime::Setup(_) => {
            desktop.start_model_setup();
            return Ok(());
        }
        Runtime::Unavailable(_) => (),
    }
    desktop.publish(false, true);
    Ok(())
}

#[tauri::command]
pub(super) fn editor_action(
    state: State<'_, Mutex<Desktop>>,
    activation: u32,
    revision: u32,
    action: editor::Action,
) {
    let mut desktop = state.lock().expect("desktop state");
    // A queued copy can follow undo. Draft mutations need the exact revision.
    if activation != desktop.editor.activation
        || matches!(
            action,
            editor::Action::Edit { .. } | editor::Action::RevertCorrectionSegment { .. }
        ) && revision != desktop.editor.revision
    {
        return;
    }
    if matches!(action, editor::Action::Retry) {
        desktop.start_model_setup();
    } else if desktop.model.is_none() {
        let Desktop {
            runtime,
            editor,
            localizer,
            preparing,
            ..
        } = &mut *desktop;
        let replace_text = editor.apply(action, runtime, localizer, *preparing);
        desktop.publish(replace_text, replace_text);
    }
}

#[tauri::command]
pub(super) fn read_clipboard(state: State<'_, Mutex<Desktop>>) -> Result<Option<String>, String> {
    let mut desktop = state.lock().expect("desktop state");
    desktop.editor.read_clipboard().map_err(|_| {
        log::warn!("clipboard_read_failed");
        desktop.localizer.text("clipboard-read-failed")
    })
}

#[tauri::command]
pub(super) fn write_clipboard(
    state: State<'_, Mutex<Desktop>>,
    text: String,
) -> Result<(), String> {
    let mut desktop = state.lock().expect("desktop state");
    desktop.editor.write_clipboard(&text).map_err(|_| {
        log::warn!("clipboard_write_failed");
        desktop.localizer.text("clipboard-write-failed")
    })
}

#[tauri::command]
pub(super) fn close_editor(window: WebviewWindow, state: State<'_, Mutex<Desktop>>) {
    if let Err(error) = window.close() {
        log::warn!("window_close_failed error={error}");
        let mut desktop = state.lock().expect("desktop state");
        desktop.editor.status = desktop.localizer.text("window-close-failed");
        desktop.publish(false, false);
    }
}
