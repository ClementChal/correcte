use std::{error::Error, io};

use super::{CorrectionError, CorrectionErrorCategory};

#[test]
fn communication_keeps_the_cause_out_of_display() {
    let source = "untrusted diagnostic containing confidential text";
    let error = CorrectionError::TransportIo(io::Error::other(source));
    assert_eq!(error.category(), CorrectionErrorCategory::Communication);
    assert_eq!(error.source().unwrap().to_string(), source);
    assert_eq!(error.to_string(), "communication kind=Other");
}
