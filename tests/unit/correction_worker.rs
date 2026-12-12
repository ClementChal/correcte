use std::sync::mpsc;

use super::{PreparationError, PreparationReply, WorkerRequest};

#[test]
fn preparation_reports_a_refused_request() {
    let (requests, queued) = mpsc::channel();
    drop(queued);

    assert!(matches!(
        PreparationReply::request(&requests),
        Err(PreparationError::RequestRejected)
    ));
}

#[test]
fn preparation_reports_disconnection_without_a_correction_request() {
    let (requests, queued) = mpsc::channel();
    let reply = PreparationReply::request(&requests).unwrap();
    assert!(reply.poll().is_none());

    let WorkerRequest::Prepare(response) = queued.recv().unwrap() else {
        panic!("expected a preparation request");
    };
    drop(response);

    assert!(matches!(
        reply.poll(),
        Some(Err(PreparationError::WorkerStopped))
    ));
}
