use super::{ActivationListener, listen_or_activate_at};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::SocketAddr;

#[test]
fn repeated_launches_activate_the_same_listener() {
    let uid = nix::unistd::geteuid().as_raw();
    let address =
        SocketAddr::from_abstract_name(format!("correcte-test-{}", std::process::id())).unwrap();
    let listener: ActivationListener = listen_or_activate_at(&address, uid).unwrap().unwrap();
    assert!(!listener.activation_pending().unwrap());

    assert!(listen_or_activate_at(&address, uid).unwrap().is_none());
    assert!(listen_or_activate_at(&address, uid).unwrap().is_none());
    assert!(listener.activation_pending().unwrap());
    assert!(!listener.activation_pending().unwrap());

    drop(listener);
    assert!(listen_or_activate_at(&address, uid).unwrap().is_some());
}
