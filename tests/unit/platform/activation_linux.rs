use super::{ActivationListener, listen_or_activate_at};
use std::io::ErrorKind;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::thread;
use std::time::{Duration, Instant};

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
    // Other tests can fork and retain the listener until exec closes it.
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match UnixListener::bind_addr(&address) {
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::AddrInUse && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("could not reclaim the abstract activation address: {error}"),
        }
    }
}
