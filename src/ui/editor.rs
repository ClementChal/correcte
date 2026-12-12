use std::{
    cell::RefCell,
    rc::Rc,
    sync::mpsc::{Sender, TryRecvError},
};

use slint::{CloseRequestResponse, ComponentHandle, Keys};

use crate::{
    correction::{CorrectionError, CorrectionWorker, WorkerRequest},
    i18n::Localizer,
    session::{Completion, RequestId, Session},
};

use super::{
    Editor, EditorMenuLabels, clipboard::Clipboard, error_messages, shortcuts::ShortcutBindings,
};

pub(super) fn set_window_labels(
    editor: &Editor,
    localizer: &Localizer,
    shortcuts: ShortcutBindings,
) {
    let text = |message| localizer.text(message).into();
    let shortcut_help =
        |message, shortcut: &Keys| localizer.with_arg(message, "shortcut", shortcut).into();
    editor.set_retry_model_label(text("model-setup-retry"));
    editor.set_model_setup_title(text("model-setup-title"));
    editor.set_model_setup_description(text("model-setup-description"));
    editor.set_model_progress_label(text("model-progress-label"));
    editor.set_editor_label(text("text-to-correct"));
    editor.set_editor_menu_labels(EditorMenuLabels {
        undo: text("editor-menu-undo"),
        redo: text("editor-menu-redo"),
        cut: text("editor-menu-cut"),
        copy: text("editor-menu-copy"),
        paste: text("editor-menu-paste"),
        select_all: text("editor-menu-select-all"),
    });
    editor.set_correct_label(text("correct-action"));
    editor.set_correcting_label(text("correcting-action"));
    editor.set_correct_help(shortcut_help("correct-button", &shortcuts.correct));
    editor.set_copy_label(text("copy-all-action"));
    editor.set_copy_help(shortcut_help("copy-button", &shortcuts.copy_all));
    editor.set_undo_label(text("undo-correction-action"));
    editor.set_undo_help(text("undo-correction-help"));
    editor.set_close_label(text("close-action"));
    editor.set_close_help(shortcut_help("close-help", &shortcuts.close));
    editor.set_correct_shortcut(shortcuts.correct);
    editor.set_copy_all_shortcut(shortcuts.copy_all);
    editor.set_close_shortcut(shortcuts.close);
}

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
    render_session(editor, &session, localizer);
    editor.set_correcting(false);
    editor.set_status(
        status
            .map(|message| localizer.text(message).into())
            .unwrap_or_default(),
    );
}

fn render_session(editor: &Editor, session: &Session, localizer: &Localizer) {
    if editor.get_editor_text().as_str() != session.text() {
        editor.set_editor_text(session.text().into());
    }
    editor.set_can_correct(session.can_start_correction());
    editor.set_can_undo(session.can_undo_correction());
    editor.set_word_count(localizer.word_count(session.word_count()).into());
}

pub(super) fn connect_editing(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    localizer: &Rc<Localizer>,
) {
    let edit_session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let edit_localizer = Rc::clone(localizer);
    editor.on_edit_text(move |text| {
        if let Some(editor) = editor_ref.upgrade() {
            let mut session = edit_session.borrow_mut();
            session.edit(text.into());
            render_session(&editor, &session, &edit_localizer);
            editor.set_status("".into());
        }
    });

    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_undo_correction(move || {
        if let Some(editor) = editor_ref.upgrade() {
            let mut session = session.borrow_mut();
            if session.undo_correction() {
                render_session(&editor, &session, &localizer);
                editor.set_status("".into());
                editor.invoke_focus_editor();
            }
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

pub(super) fn poll_correction(
    editor: &Editor,
    session: &RefCell<Session>,
    worker: &CorrectionWorker,
    localizer: &Localizer,
) {
    let (id, result) = match worker.replies.try_recv() {
        Ok(reply) => reply,
        Err(TryRecvError::Disconnected) => {
            let Some(id) = session.borrow().active_request() else {
                return;
            };
            (id, Err(CorrectionError::WorkerStopped))
        }
        Err(TryRecvError::Empty) => return,
    };
    finish_correction(editor, session, id, result, localizer);
}

fn finish_correction(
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
    render_session(editor, &session, localizer);
    editor.set_correcting(false);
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
