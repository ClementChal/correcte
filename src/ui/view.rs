use std::collections::BTreeMap;

use serde::Serialize;

use crate::i18n::Localizer;

use super::correction_diff::CorrectionSegment;
use super::shortcuts::ShortcutBindings;

#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ModelView {
    pub(super) status: String,
    pub(super) progress: Option<f32>,
    pub(super) error: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EditorView {
    pub(super) status: String,
    pub(super) word_count: String,
    pub(super) can_correct: bool,
    pub(super) can_undo: bool,
    pub(super) can_copy: bool,
    pub(super) copy_succeeded: bool,
    pub(super) correcting: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Update {
    pub(super) editor: EditorView,
    pub(super) model: Option<ModelView>,
    pub(super) activation: u32,
    pub(super) revision: u32,
    pub(super) text: Option<String>,
    pub(super) correction_diff: Option<Vec<CorrectionSegment>>,
    pub(super) focus: bool,
    pub(super) animations: bool,
}

#[derive(Serialize)]
pub(super) struct Bootstrap {
    pub(super) language: String,
    pub(super) theme: &'static str,
    pub(super) shortcuts: ShortcutBindings,
    pub(super) labels: BTreeMap<&'static str, String>,
    pub(super) initial: Update,
}

pub(super) fn labels(
    localizer: &Localizer,
    shortcuts: &ShortcutBindings,
) -> BTreeMap<&'static str, String> {
    let mut labels: BTreeMap<_, _> = [
        "model-setup-retry",
        "model-setup-title",
        "model-setup-description",
        "model-progress-label",
        "text-to-correct",
        "editor-menu-undo",
        "editor-menu-redo",
        "editor-menu-cut",
        "editor-menu-copy",
        "editor-menu-paste",
        "editor-menu-select-all",
        "correct-action",
        "correcting-action",
        "copy-all-action",
        "undo-correction-action",
        "undo-correction-help",
        "correction-detail",
        "correction-before",
        "correction-after",
        "correction-no-text",
        "correction-deletion",
        "close-action",
        "correction-failed",
    ]
    .into_iter()
    .map(|message| (message, localizer.text(message)))
    .collect();
    for (message, shortcut) in [
        ("correct-button", &shortcuts.correct),
        ("copy-button", &shortcuts.copy_all),
        ("close-help", &shortcuts.close),
    ] {
        let shortcut = shortcut
            .replace("Control", "Ctrl")
            .replace("Return", "Enter");
        labels.insert(message, localizer.with_arg(message, "shortcut", shortcut));
    }
    labels
}
