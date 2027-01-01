use super::Session;

#[test]
fn local_revert_preserves_global_undo_until_the_original_is_restored() {
    for restore_globally in [true, false] {
        let mut session = Session::default();
        session.open("A B".into());
        let correction = session.start_correction().unwrap();
        session.complete_correction(correction.id, Ok("X Y".into()));

        assert!(session.apply_local_revert("X Y", "A Y".into()));
        assert_eq!(session.text(), "A Y");
        assert!(session.can_undo_correction());
        if restore_globally {
            assert!(session.undo_correction());
        } else {
            assert!(session.apply_local_revert("A Y", "A B".into()));
        }
        assert_eq!(session.text(), "A B");
        assert!(!session.can_undo_correction());
    }
}

#[test]
fn local_revert_checks_the_current_draft_after_manual_edit() {
    let mut session = Session::default();
    assert!(!session.apply_local_revert("", "A".into()));
    session.open("A B".into());
    let correction = session.start_correction().unwrap();
    assert!(!session.apply_local_revert("A B", "too early".into()));
    session.complete_correction(correction.id, Ok("X Y".into()));
    session.edit("manual Y".into());
    assert!(!session.can_undo_correction());
    assert!(!session.apply_local_revert("X Y", "A Y".into()));
    assert_eq!(session.text(), "manual Y");
    assert!(session.apply_local_revert("manual Y", "manual B".into()));
    assert_eq!(session.text(), "manual B");
}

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

#[test]
fn word_count_splits_on_unicode_whitespace() {
    let mut session = Session::default();
    for (text, count) in [
        ("", 0),
        (" \n\t\u{a0}", 0),
        ("Salut, monde !", 3),
        ("un\u{a0}deux\u{202f}trois", 3),
    ] {
        session.open(text.into());
        assert_eq!(session.word_count(), count, "{text:?}");
    }
}

fn complete(session: &mut Session, result: Result<&str, ()>) {
    let request = session.start_correction().expect("correction can start");
    assert!(!session.can_undo_correction());
    assert!(!session.undo_correction());
    assert!(
        session
            .complete_correction(request.id, result.map(str::to_owned))
            .is_some()
    );
}

#[test]
fn undo_restores_only_the_text_before_the_most_recent_change() {
    let mut session = Session::default();
    session.open("one".into());
    complete(&mut session, Ok("one two"));
    complete(&mut session, Ok("one two three"));

    assert_eq!(session.word_count(), 3);
    assert!(session.can_undo_correction());
    assert!(session.undo_correction());
    assert_eq!(session.text(), "one two");
    assert_eq!(session.word_count(), 2);
    assert!(!session.can_undo_correction());
    assert!(!session.undo_correction());
}

#[test]
fn unchanged_and_failed_corrections_preserve_previous_undo() {
    let mut session = Session::default();
    session.open("source".into());
    complete(&mut session, Ok("source"));
    assert!(!session.can_undo_correction());

    complete(&mut session, Ok("corrected"));
    complete(&mut session, Ok("corrected"));
    complete(&mut session, Err(()));
    assert!(session.undo_correction());
    assert_eq!(session.text(), "source");
}

#[test]
fn late_result_cannot_replace_the_latest_undo() {
    let mut session = Session::default();
    session.open("previous clipboard".into());
    let previous = session.start_correction().expect("correction can start");
    session.open("new clipboard".into());
    complete(&mut session, Ok("new correction"));

    assert_eq!(
        session.complete_correction(previous.id, Ok("obsolete".into())),
        None
    );
    assert_eq!(session.text(), "new correction");
    assert!(session.undo_correction());
    assert_eq!(session.text(), "new clipboard");
}

#[test]
fn editing_reactivation_and_closing_discard_undo() {
    let mut session = Session::default();
    session.open("first".into());
    complete(&mut session, Ok("corrected"));
    session.edit("manual edit".into());
    assert_eq!(session.word_count(), 2);
    assert!(!session.can_undo_correction());

    complete(&mut session, Ok("corrected"));
    session.open("reactivated".into());
    assert_eq!(session.word_count(), 1);
    assert!(!session.can_undo_correction());

    complete(&mut session, Ok("corrected"));
    session.close();
    assert_eq!(session.word_count(), 0);
    assert!(!session.undo_correction());
}
