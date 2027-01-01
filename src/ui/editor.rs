use std::sync::mpsc::TryRecvError;

use serde::Deserialize;

use crate::{
    correction::{CorrectionError, CorrectionWorker, WorkerRequest},
    i18n::Localizer,
    session::{Completion, RequestId, Session},
};

use super::correction_diff::{CorrectionSegment, diff_correction};
use super::{Runtime, clipboard::Clipboard, error_messages, view::EditorView};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(super) enum Action {
    Edit {
        text: String,
    },
    RevertCorrectionSegment {
        #[serde(rename = "expectedText")]
        expected_text: String,
        text: String,
    },
    Correct,
    Copy,
    Undo,
    Retry,
}

#[derive(Default)]
pub(super) struct Editor {
    session: Session,
    clipboard: Clipboard,
    copy_succeeded: bool,
    pub(super) status: String,
    pub(super) revision: u32,
    pub(super) activation: u32,
}

impl Editor {
    pub(super) fn open_clipboard(&mut self, localizer: &Localizer) {
        let (text, message) = match self.read_clipboard() {
            Ok(Some(text)) if !text.is_empty() => (text, None),
            Ok(_) => (String::new(), Some("clipboard-empty")),
            Err(_) => {
                log::warn!("clipboard_read_failed");
                (String::new(), Some("clipboard-read-failed"))
            }
        };
        self.session.open(text);
        self.copy_succeeded = false;
        self.activation += 1;
        self.revision += 1;
        self.status = message.map_or_else(String::new, |key| localizer.text(key));
    }

    pub(super) fn read_clipboard(&mut self) -> Result<Option<String>, arboard::Error> {
        self.clipboard.read_text()
    }

    pub(super) fn write_clipboard(&mut self, text: &str) -> Result<(), arboard::Error> {
        self.clipboard.write_text(text)
    }

    pub(super) fn close(&mut self) {
        self.session.close();
        self.clipboard = Clipboard::default();
    }

    pub(super) fn text(&self) -> &str {
        self.session.text()
    }

    pub(super) fn view(&self, localizer: &Localizer, preparing: bool) -> EditorView {
        let correcting = self.session.active_request().is_some();
        EditorView {
            status: self.status.clone(),
            word_count: localizer.word_count(self.session.word_count()),
            can_correct: !preparing && self.session.can_start_correction(),
            can_undo: self.session.can_undo_correction(),
            can_copy: !correcting && !self.text().is_empty(),
            copy_succeeded: self.copy_succeeded,
            correcting,
        }
    }

    pub(super) fn apply(
        &mut self,
        action: Action,
        runtime: &Runtime,
        localizer: &Localizer,
        preparing: bool,
    ) -> bool {
        if self.session.active_request().is_some() {
            return false;
        }
        self.copy_succeeded = false;
        match action {
            Action::Edit { text } => {
                self.session.edit(text);
                self.status.clear();
            }
            Action::RevertCorrectionSegment {
                expected_text,
                text,
            } => {
                if !self.session.apply_local_revert(&expected_text, text) {
                    self.revision += 1;
                    return true;
                }
                self.status.clear();
            }
            Action::Correct => match runtime {
                Runtime::Ready(worker) => {
                    if preparing {
                        return false;
                    }
                    let Some(correction) = self.session.start_correction() else {
                        return false;
                    };
                    let id = correction.id;
                    self.status = localizer.text("correction-in-progress");
                    if worker
                        .requests
                        .send(WorkerRequest::Correct(correction))
                        .is_err()
                    {
                        self.finish_correction(id, Err(CorrectionError::WorkerStopped), localizer);
                    }
                    self.revision += 1;
                    return true;
                }
                Runtime::Unavailable(error) => self.status.clone_from(error),
                Runtime::Setup(_) => (),
            },
            Action::Copy if !self.text().is_empty() => {
                self.copy_succeeded = self.clipboard.write_text(self.session.text()).is_ok();
                let message = if self.copy_succeeded {
                    "clipboard-copied"
                } else {
                    log::warn!("clipboard_write_failed");
                    "clipboard-write-failed"
                };
                self.status = localizer.text(message);
            }
            Action::Undo if self.session.undo_correction() => {
                self.status.clear();
                self.revision += 1;
                return true;
            }
            _ => (),
        }
        false
    }

    pub(super) fn poll_correction(
        &mut self,
        worker: &CorrectionWorker,
        localizer: &Localizer,
    ) -> Option<Vec<CorrectionSegment>> {
        let (id, result) = match worker.replies.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Disconnected) => (
                self.session.active_request()?,
                Err(CorrectionError::WorkerStopped),
            ),
            Err(TryRecvError::Empty) => return None,
        };
        self.finish_correction(id, result, localizer)
    }

    fn finish_correction(
        &mut self,
        id: RequestId,
        result: Result<String, CorrectionError>,
        localizer: &Localizer,
    ) -> Option<Vec<CorrectionSegment>> {
        if matches!(result, Err(CorrectionError::WorkerStopped)) {
            log::error!("correction_failed request_id={id:?} error=worker_stopped");
        }
        let replaced = result.as_ref().is_ok_and(|text| text != self.text());
        let error = result
            .as_ref()
            .err()
            .map(|error| error_messages::correction_error(error, localizer));
        self.status = match self
            .session
            .complete_correction(id, result.map_err(|_| ()))?
        {
            Completion::Corrected => localizer.text("correction-completed"),
            Completion::Failed => error.unwrap_or_else(|| localizer.text("correction-failed")),
        };
        if replaced {
            self.revision += 1;
            return Some(diff_correction(
                self.session.text_before_correction()?,
                self.text(),
            ));
        }
        Some(Vec::new())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/editor_availability.rs"]
mod tests;
