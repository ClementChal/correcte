use super::Session;

#[test]
fn correction_uses_current_text_and_prevents_edits_until_result() {
    let mut session = Session::default();
    session.open("copied".into());
    session.edit("edited\nà".into());

    let correction = session
        .start_correction()
        .expect("edited text is available");
    assert_eq!(correction.text, "edited\nà");
    session.edit("too late".into());
    assert_eq!(session.text(), "edited\nà");
    assert!(session.start_correction().is_none());

    session.complete_correction(correction.id, Ok("corrected\nà".into()));
    assert_eq!(session.text(), "corrected\nà");
    session.edit("edited again".into());
    assert_eq!(session.text(), "edited again");
}

#[test]
fn failed_correction_preserves_text_and_allows_retry() {
    let mut session = Session::default();
    session.open("source".into());
    let failed = session
        .start_correction()
        .expect("source text is available");

    session.complete_correction(failed.id, Err(()));

    assert_eq!(session.text(), "source");
    assert!(session.start_correction().is_some());
}

#[test]
fn reopening_discards_edits_and_ignores_old_results_during_new_correction() {
    for result in [Ok("obsolete correction".into()), Err(())] {
        let mut session = Session::default();
        session.open("clipboard before closing".into());
        session.edit("abandoned edit".into());
        let first = session
            .start_correction()
            .expect("first correction can start");
        session.close();
        assert!(session.text().is_empty());
        session.open("current clipboard".into());
        let second = session.start_correction().expect("new session can start");
        assert_ne!(first.id, second.id);

        assert_eq!(session.complete_correction(first.id, result), None);
        assert_eq!(session.text(), "current clipboard");
        assert!(session.start_correction().is_none());

        session.complete_correction(second.id, Ok("current correction".into()));
        assert_eq!(session.text(), "current correction");
    }
}

#[test]
fn empty_or_closed_session_cannot_start_a_correction() {
    let mut session = Session::default();
    assert!(!session.can_start_correction());
    assert!(session.start_correction().is_none());

    session.open(" \n\u{a0}".into());
    assert!(!session.can_start_correction());
    assert!(session.start_correction().is_none());

    session.edit("text".into());
    assert!(session.can_start_correction());
    session.close();
    assert!(session.start_correction().is_none());
}
