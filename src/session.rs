#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestId(u64);

pub(crate) struct Correction {
    pub(crate) id: RequestId,
    pub(crate) text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Completion {
    Corrected,
    Failed,
}

#[derive(Default, PartialEq, Eq)]
enum State {
    #[default]
    Closed,
    Editing,
    Correcting(RequestId),
}

#[derive(Default)]
pub(crate) struct Session {
    state: State,
    text: String,
    text_before_correction: Option<String>,
    last_request: u64,
}

impl Session {
    pub(crate) fn open(&mut self, text: String) {
        self.text = text;
        self.text_before_correction = None;
        self.state = State::Editing;
    }

    pub(crate) fn close(&mut self) {
        self.text.clear();
        self.text_before_correction = None;
        self.state = State::Closed;
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn word_count(&self) -> usize {
        self.text.split_whitespace().count()
    }

    pub(crate) fn edit(&mut self, text: String) {
        if self.state == State::Editing {
            self.text = text;
            self.text_before_correction = None;
        }
    }

    pub(crate) fn apply_local_revert(&mut self, expected_text: &str, text: String) -> bool {
        if self.state != State::Editing || self.text != expected_text {
            return false;
        }
        self.text = text;
        if self.text_before_correction.as_ref() == Some(&self.text) {
            self.text_before_correction = None;
        }
        true
    }

    pub(crate) fn text_before_correction(&self) -> Option<&str> {
        self.text_before_correction.as_deref()
    }

    pub(crate) fn can_start_correction(&self) -> bool {
        self.state == State::Editing && !self.text.trim().is_empty()
    }

    pub(crate) fn can_undo_correction(&self) -> bool {
        self.state == State::Editing && self.text_before_correction.is_some()
    }

    pub(crate) fn undo_correction(&mut self) -> bool {
        if self.state == State::Editing
            && let Some(previous) = self.text_before_correction.take()
        {
            self.text = previous;
            true
        } else {
            false
        }
    }

    pub(crate) fn active_request(&self) -> Option<RequestId> {
        match self.state {
            State::Correcting(id) => Some(id),
            State::Closed | State::Editing => None,
        }
    }

    pub(crate) fn start_correction(&mut self) -> Option<Correction> {
        if !self.can_start_correction() {
            return None;
        }

        self.last_request += 1;
        let id = RequestId(self.last_request);
        self.state = State::Correcting(id);
        Some(Correction {
            id,
            text: self.text.clone(),
        })
    }

    pub(crate) fn complete_correction(
        &mut self,
        id: RequestId,
        result: Result<String, ()>,
    ) -> Option<Completion> {
        if self.state != State::Correcting(id) {
            return None;
        }

        self.state = State::Editing;
        Some(match result {
            Ok(corrected) => {
                if corrected != self.text {
                    self.text_before_correction =
                        Some(std::mem::replace(&mut self.text, corrected));
                }
                Completion::Corrected
            }
            Err(()) => Completion::Failed,
        })
    }
}

#[cfg(test)]
#[path = "../tests/unit/session.rs"]
mod tests;
