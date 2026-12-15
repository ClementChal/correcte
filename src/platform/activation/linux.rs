use std::{
    env,
    io::{self, ErrorKind},
    os::linux::net::SocketAddrExt,
    os::unix::net::{SocketAddr, UnixListener, UnixStream},
};

use nix::{
    sys::socket::{getsockopt, sockopt::PeerCredentials},
    unistd::geteuid,
};

pub(crate) struct ActivationListener {
    socket: UnixListener,
    uid: u32,
}

pub(crate) fn listen_or_activate() -> io::Result<Option<ActivationListener>> {
    let uid = geteuid().as_raw();
    let display = env::var("DISPLAY").unwrap_or_default();
    let address = SocketAddr::from_abstract_name(format!("correcte-{uid}-{display}"))?;
    listen_or_activate_at(&address, uid)
}

fn listen_or_activate_at(address: &SocketAddr, uid: u32) -> io::Result<Option<ActivationListener>> {
    for _ in 0..3 {
        // The kernel releases an abstract address when the listening socket closes.
        match UnixListener::bind_addr(address) {
            Ok(socket) => {
                socket.set_nonblocking(true)?;
                return Ok(Some(ActivationListener { socket, uid }));
            }
            Err(error) if error.kind() == ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }

        match UnixStream::connect_addr(address) {
            Ok(stream) => {
                if getsockopt(&stream, PeerCredentials)?.uid() != uid {
                    return Err(io::Error::from(ErrorKind::PermissionDenied));
                }
                return Ok(None);
            }
            // The editor may have closed between bind and connect.
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::from(ErrorKind::AddrInUse))
}

impl ActivationListener {
    pub(crate) fn activation_pending(&self) -> io::Result<bool> {
        let mut pending = false;
        loop {
            match self.socket.accept() {
                Ok((stream, _)) => {
                    pending |= getsockopt(&stream, PeerCredentials)
                        .is_ok_and(|credentials| credentials.uid() == self.uid);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(pending),
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/activation_linux.rs"]
mod tests;
