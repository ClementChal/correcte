mod private_key;

use std::{
    fmt::Write,
    io,
    mem::{offset_of, size_of, size_of_val},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener},
    process::Command,
    ptr::null_mut,
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Full};
use hyper::{
    Method, Request,
    body::{Body, Bytes, Incoming},
    client::conn::http1,
    header::{AUTHORIZATION, CONNECTION, CONTENT_TYPE, HOST, HeaderValue},
};
use hyper_util::rt::TokioIo;
use tempfile::TempPath;
use tokio::{net::TcpStream, runtime::Runtime, time::sleep};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_CONNECTIONS, TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::AF_INET,
};

use super::{MAX_RESPONSE_BYTES, PROCESS_POLL_INTERVAL, Response};
use crate::correction::{CorrectionError, protocol::CHAT_ENDPOINT};

pub(in crate::correction) struct Connection {
    reservation: Option<TcpListener>,
    port: u16,
    runtime: Runtime,
    token: String,
    key_file: TempPath,
}

impl Connection {
    pub(in crate::correction) fn new() -> Result<Self, CorrectionError> {
        let reservation = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(CorrectionError::TransportIo)?;
        let port = reservation
            .local_addr()
            .map_err(CorrectionError::TransportIo)?
            .port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(CorrectionError::TransportIo)?;
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|_| {
            CorrectionError::TransportIo(io::Error::other("random key generation failed"))
        })?;
        let mut token = String::with_capacity(random.len() * 2);
        for byte in random {
            write!(token, "{byte:02x}").expect("writing to a String cannot fail");
        }
        let key_file = private_key::write(&token).map_err(CorrectionError::TransportIo)?;
        Ok(Self {
            reservation: Some(reservation),
            port,
            runtime,
            token,
            key_file,
        })
    }

    pub(in crate::correction) fn configure(&mut self, command: &mut Command) {
        command
            .args(["--host", "127.0.0.1", "--port"])
            .arg(self.port.to_string())
            .arg("--api-key-file")
            .arg(self.key_file.as_os_str())
            .arg("--log-disable");
        // Keep the reservation until immediately before spawning the engine.
        drop(self.reservation.take());
    }

    pub(in crate::correction) fn has_port_conflict(
        &self,
        pid: u32,
    ) -> Result<bool, CorrectionError> {
        self.listener_owner()
            .map(|owner| owner.is_some_and(|owner| owner != pid))
    }

    fn listener_owner(&self) -> Result<Option<u32>, CorrectionError> {
        listener_owner(self.port).map_err(CorrectionError::TransportIo)
    }

    pub(in crate::correction) fn probe(
        &self,
        pid: u32,
        timeout: Duration,
        check: &mut impl FnMut() -> Result<(), CorrectionError>,
    ) -> Result<bool, CorrectionError> {
        check()?;
        match self.listener_owner()? {
            Some(owner) if owner == pid => (),
            Some(_) => return Err(CorrectionError::EndpointInUse),
            None => return Ok(false),
        }
        let deadline = Instant::now() + timeout;
        // The pinned engine rejects unauthenticated chat with 401 and authenticated invalid JSON
        // with 400. Both requests contain no user data and never invoke inference.
        let probe = || Exchange {
            endpoint: CHAT_ENDPOINT,
            body: Some("{}".to_owned()),
            deadline,
        };
        let unauthenticated = self.send(pid, probe(), Authentication::Omit, check)?;
        match unauthenticated.status {
            503 => return Ok(false),
            401 => (),
            _ => return Err(authentication_error()),
        }
        let authenticated = self.send(pid, probe(), Authentication::Bearer, check)?;
        match authenticated.status {
            400 => Ok(true),
            503 => Ok(false),
            _ => Err(authentication_error()),
        }
    }

    pub(in crate::correction) fn exchange(
        &self,
        pid: u32,
        endpoint: &str,
        timeout: Duration,
        body: Option<String>,
        check: &mut impl FnMut() -> Result<(), CorrectionError>,
    ) -> Result<Response, CorrectionError> {
        self.send(
            pid,
            Exchange {
                endpoint,
                body,
                deadline: Instant::now() + timeout,
            },
            Authentication::Bearer,
            check,
        )
    }

    fn send(
        &self,
        pid: u32,
        exchange: Exchange<'_>,
        authentication: Authentication,
        check: &mut impl FnMut() -> Result<(), CorrectionError>,
    ) -> Result<Response, CorrectionError> {
        check()?;
        if self.listener_owner()? != Some(pid) {
            return Err(CorrectionError::EndpointUnavailable);
        }
        check()?;
        let Exchange {
            endpoint,
            body,
            deadline,
        } = exchange;
        let peer = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port);
        let operation = async {
            let stream = TcpStream::connect(peer).await.map_err(|error| {
                if error.kind() == io::ErrorKind::ConnectionRefused {
                    CorrectionError::EndpointUnavailable
                } else {
                    CorrectionError::TransportIo(error)
                }
            })?;
            let local = stream.local_addr().map_err(CorrectionError::TransportIo)?;
            let SocketAddr::V4(local) = local else {
                return Err(CorrectionError::EndpointUnavailable);
            };
            let owner =
                established_peer_owner(peer, local).map_err(CorrectionError::TransportIo)?;
            if owner != Some(pid) {
                return Err(CorrectionError::EndpointUnavailable);
            }

            // Hyper uses this exact connected socket. A port rebind cannot reroute the request.
            let mut request = Request::builder()
                .method(if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                })
                .uri(endpoint)
                .header(HOST, peer.to_string())
                .header(CONNECTION, "close");
            if let Authentication::Bearer = authentication {
                let mut value = HeaderValue::try_from(format!("Bearer {}", self.token))
                    .map_err(transport_error)?;
                value.set_sensitive(true);
                request = request.header(AUTHORIZATION, value);
            }
            if body.is_some() {
                request = request.header(CONTENT_TYPE, "application/json");
            }
            let request = request
                .body(Full::new(Bytes::from(body.unwrap_or_default())))
                .map_err(transport_error)?;
            send_http(stream, request).await
        };
        self.runtime.block_on(async {
            let monitor = async {
                loop {
                    check()?;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(CorrectionError::RequestTimeout);
                    }
                    sleep(remaining.min(PROCESS_POLL_INTERVAL)).await;
                }
            };
            tokio::select! {
                biased;
                error = monitor => error,
                response = operation => {
                    check()?;
                    response
                }
            }
        })
    }
}

struct Exchange<'a> {
    endpoint: &'a str,
    body: Option<String>,
    deadline: Instant,
}

enum Authentication {
    Omit,
    Bearer,
}

async fn send_http(
    stream: TcpStream,
    request: Request<Full<Bytes>>,
) -> Result<Response, CorrectionError> {
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(transport_error)?;
    let response = async {
        let response = sender
            .send_request(request)
            .await
            .map_err(transport_error)?;
        read_response(response).await
    };
    tokio::pin!(response);
    // Keep ownership of the socket within this request. A dropped or cancelled exchange closes it.
    tokio::select! {
        biased;
        response = &mut response => response,
        connection = connection => {
            connection.map_err(transport_error)?;
            response.await
        }
    }
}

async fn read_response(response: hyper::Response<Incoming>) -> Result<Response, CorrectionError> {
    let status = response.status().as_u16();
    let mut incoming = response.into_body();
    if incoming
        .size_hint()
        .exact()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err(CorrectionError::InvalidResponse);
    }
    let mut body = Vec::new();
    while let Some(frame) = incoming.frame().await {
        if let Ok(chunk) = frame.map_err(transport_error)?.into_data() {
            if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
                return Err(CorrectionError::InvalidResponse);
            }
            body.extend_from_slice(&chunk);
        }
    }
    Ok(Response { status, body })
}

fn authentication_error() -> CorrectionError {
    CorrectionError::TransportIo(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "engine authentication failed",
    ))
}

fn transport_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> CorrectionError {
    let error = error.into();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error.as_ref());
    let mut kind = io::ErrorKind::Other;
    while let Some(current) = cause {
        if let Some(io) = current.downcast_ref::<io::Error>() {
            kind = io.kind();
            break;
        }
        if let Some(hyper) = current.downcast_ref::<hyper::Error>()
            && (hyper.is_closed() || hyper.is_incomplete_message())
        {
            kind = io::ErrorKind::UnexpectedEof;
            break;
        }
        cause = current.source();
    }
    CorrectionError::TransportIo(io::Error::new(kind, error))
}

fn listener_owner(port: u16) -> io::Result<Option<u32>> {
    let loopback = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    tcp_owner(TCP_TABLE_OWNER_PID_LISTENER, |row| {
        u16::from_be(row.dwLocalPort as u16) == port
            && (row.dwLocalAddr == loopback || row.dwLocalAddr == 0)
    })
}

fn established_peer_owner(server: SocketAddrV4, client: SocketAddrV4) -> io::Result<Option<u32>> {
    let server_ip = u32::from_ne_bytes(server.ip().octets());
    let client_ip = u32::from_ne_bytes(client.ip().octets());
    tcp_owner(TCP_TABLE_OWNER_PID_CONNECTIONS, |row| {
        row.dwState == MIB_TCP_STATE_ESTAB as u32
            && row.dwLocalAddr == server_ip
            && u16::from_be(row.dwLocalPort as u16) == server.port()
            && row.dwRemoteAddr == client_ip
            && u16::from_be(row.dwRemotePort as u16) == client.port()
    })
}

fn tcp_owner(
    table_class: TCP_TABLE_CLASS,
    matches_endpoint: impl Fn(&MIB_TCPROW_OWNER_PID) -> bool,
) -> io::Result<Option<u32>> {
    let mut buffer = Vec::<u32>::new();
    // The TCP table can grow between sizing and retrieval. Retry to accommodate concurrent binds.
    for _ in 0..4 {
        let mut bytes = u32::try_from(size_of_val(buffer.as_slice())).map_err(io::Error::other)?;
        let pointer = if buffer.is_empty() {
            null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        // SAFETY: pointer is null for a sizing call or aligned and valid for bytes bytes.
        let result = unsafe {
            GetExtendedTcpTable(pointer, &mut bytes, 0, u32::from(AF_INET), table_class, 0)
        };
        match result {
            ERROR_INSUFFICIENT_BUFFER => {
                buffer.resize((bytes as usize).div_ceil(size_of::<u32>()), 0);
            }
            NO_ERROR => return owner_in_table(&buffer, matches_endpoint),
            error => return Err(io::Error::from_raw_os_error(error as i32)),
        }
    }
    Err(io::Error::other("TCP ownership table kept growing"))
}

fn owner_in_table(
    buffer: &[u32],
    matches_endpoint: impl Fn(&MIB_TCPROW_OWNER_PID) -> bool,
) -> io::Result<Option<u32>> {
    let header = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let Some(&count) = buffer.first() else {
        return Ok(None);
    };
    let buffer_bytes = size_of_val(buffer);
    if count as usize > buffer_bytes.saturating_sub(header) / size_of::<MIB_TCPROW_OWNER_PID>() {
        return Err(io::Error::other("invalid TCP listener table"));
    }
    // SAFETY: The row offset and count are checked against the initialized aligned buffer.
    let rows = unsafe {
        std::slice::from_raw_parts(
            buffer
                .as_ptr()
                .cast::<u8>()
                .add(header)
                .cast::<MIB_TCPROW_OWNER_PID>(),
            count as usize,
        )
    };
    let mut candidates = rows.iter().filter(|row| matches_endpoint(row));
    let owner = candidates.next().map(|row| row.dwOwningPid);
    if candidates.any(|row| Some(row.dwOwningPid) != owner) {
        return Err(io::Error::other("ambiguous engine socket ownership"));
    }
    Ok(owner)
}

#[cfg(test)]
#[path = "../../../tests/unit/correction/transport/windows.rs"]
mod tests;
