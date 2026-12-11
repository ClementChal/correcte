use std::{cell::RefCell, rc::Rc, sync::mpsc::Sender};

use slint::{CloseRequestResponse, ComponentHandle};

use crate::{
    correction::{CorrectionError, WorkerRequest},
    i18n::Localizer,
    session::{Completion, RequestId, Session},
};

use super::{Editor, clipboard::Clipboard, error_messages};

pub(super) fn load_clipboard(
    editor: &Editor,
    session: &RefCell<Session>,
    clipboard: &RefCell<Clipboard>,
    localizer: &Localizer,
) {
    let (text, status) = match clipboard.borrow_mut().read_text() {
        Ok(Some(text)) if !text.is_empty() => (text, None),
        Ok(_) => (String::new(), Some("clipboard-empty")),
        Err(_) => {
            log::warn!("clipboard_read_failed");
            (String::new(), Some("clipboard-read-failed"))
        }
    };
    let mut session = session.borrow_mut();
    session.open(text);
    editor.set_editor_text(session.text().into());
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.set_status(
        status
            .map(|message| localizer.text(message).into())
            .unwrap_or_default(),
    );
}

pub(super) fn connect_editing(editor: &Editor, session: &Rc<RefCell<Session>>) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_edit_text(move |text| {
        session.borrow_mut().edit(text.into());
        if let Some(editor) = editor_ref.upgrade() {
            editor.set_can_correct(session.borrow().can_start_correction());
            editor.set_status("".into());
        }
    });
}

pub(super) fn connect_correction(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    requests: Result<Sender<WorkerRequest>, String>,
    localizer: &Rc<Localizer>,
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_correct_text(move || {
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        let requests = match &requests {
            Ok(requests) => requests,
            Err(status) => {
                editor.set_status(status.as_str().into());
                return;
            }
        };
        let Some(correction) = session.borrow_mut().start_correction() else {
            return;
        };

        editor.set_can_correct(false);
        editor.set_correcting(true);
        editor.set_status(localizer.text("correction-in-progress").into());
        let id = correction.id;
        if requests.send(WorkerRequest::Correct(correction)).is_err() {
            finish_correction(
                &editor,
                &session,
                id,
                Err(CorrectionError::WorkerStopped),
                &localizer,
            );
        }
    });
}

pub(super) fn finish_correction(
    editor: &Editor,
    session: &RefCell<Session>,
    id: RequestId,
    result: Result<String, CorrectionError>,
    localizer: &Localizer,
) {
    if matches!(result, Err(CorrectionError::WorkerStopped)) {
        log::error!("correction_failed request_id={id:?} error=worker_stopped");
    }
    let mut session = session.borrow_mut();
    let error = result
        .as_ref()
        .err()
        .map(|error| error_messages::correction_error(error, localizer));
    match session.complete_correction(id, result.map_err(|_| ())) {
        Some(Completion::Corrected) => {
            editor.set_editor_text(session.text().into());
            editor.set_status(localizer.text("correction-completed").into());
        }
        Some(Completion::Failed) => {
            editor.set_status(
                error
                    .unwrap_or_else(|| localizer.text("correction-failed"))
                    .into(),
            );
        }
        None => return,
    }
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.invoke_focus_editor();
}

pub(super) fn connect_copy(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    clipboard: Rc<RefCell<Clipboard>>,
    localizer: &Rc<Localizer>,
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_copy_text(move || {
        if let Some(editor) = editor_ref.upgrade() {
            let status = if clipboard
                .borrow_mut()
                .write_text(session.borrow().text())
                .is_ok()
            {
                "clipboard-copied"
            } else {
                log::warn!("clipboard_write_failed");
                "clipboard-write-failed"
            };
            editor.set_status(localizer.text(status).into());
        }
    });
}

pub(super) fn connect_close(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    localizer: &Rc<Localizer>,
) {
    let window_session = Rc::clone(session);
    editor.window().on_close_requested(move || {
        window_session.borrow_mut().close();
        CloseRequestResponse::HideWindow
    });

    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_close_editor(move || {
        if let Some(editor) = editor_ref.upgrade() {
            match editor.hide() {
                Ok(()) => session.borrow_mut().close(),
                Err(_) => editor.set_status(localizer.text("window-close-failed").into()),
            }
        }
    });
}
