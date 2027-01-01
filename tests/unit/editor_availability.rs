use crate::i18n::{Language, Localizer};

use super::Editor;

#[test]
fn pending_cache_keeps_editor_usable() {
    let localizer = Localizer::new(Language::French);
    let mut editor = Editor::default();
    editor.session.open("Texte".to_owned());

    let view = editor.view(&localizer, true);
    assert!(!view.can_correct && !view.correcting);
    assert!(view.can_copy);
    assert_eq!(editor.text(), "Texte");
    assert!(editor.can_correct(false));
}

#[test]
fn empty_editor_cannot_correct() {
    let localizer = Localizer::new(Language::French);
    let mut editor = Editor::default();
    editor.session.open(String::new());

    for preparing in [true, false] {
        assert!(!editor.can_correct(preparing));
        assert!(!editor.view(&localizer, preparing).can_correct);
    }
}

#[test]
fn pending_cache_rejects_correction_and_accepts_edits() {
    use crate::correction::CorrectionWorker;

    use super::{Action, Runtime};

    let localizer = Localizer::new(Language::French);
    let mut editor = Editor::default();
    editor.session.open("Texte".to_owned());
    let worker = CorrectionWorker::start(
        Default::default(),
        Default::default(),
        Default::default(),
        "",
        Default::default(),
    )
    .unwrap();
    let runtime = Runtime::Ready(worker);

    let correction_started = editor.apply(Action::Correct, &runtime, &localizer, true);
    editor.apply(
        Action::Edit {
            text: "Texte modifié".to_owned(),
        },
        &runtime,
        &localizer,
        true,
    );
    let Runtime::Ready(worker) = runtime else {
        unreachable!();
    };
    worker.shutdown().unwrap();

    assert!(!correction_started);
    assert_eq!(editor.text(), "Texte modifié");
}
