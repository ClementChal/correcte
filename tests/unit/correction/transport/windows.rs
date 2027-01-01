use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use super::{CHAT_ENDPOINT, Connection, CorrectionError, MAX_RESPONSE_BYTES};
use crate::correction::{CorrectionErrorCategory as Category, protocol::decode_correction};

const TIMEOUT: Duration = Duration::from_secs(2);

#[test]
fn transport_errors_preserve_io_kind_and_keep_diagnostics_private() {
    let error = super::transport_error(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "confidential diagnostic",
    ));
    assert!(matches!(&error, CorrectionError::TransportIo(cause)
        if cause.kind() == std::io::ErrorKind::ConnectionReset));
    assert_eq!(error.to_string(), "communication kind=ConnectionReset");
}

#[test]
fn closed_connection_is_reported_as_a_disconnect_while_server_process_is_alive() {
    with_listener(
        |listener, _| {
            let stream = accept(&listener);
            read_request(&stream);
        },
        |connection| {
            let error = connection
                .exchange(
                    process::id(),
                    CHAT_ENDPOINT,
                    TIMEOUT,
                    Some("{}".to_owned()),
                    &mut || Ok(()),
                )
                .err()
                .expect("a closed connection must fail");
            assert!(matches!(error, CorrectionError::TransportIo(cause)
                if matches!(cause.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset)));
        },
    );
}

fn with_listener(
    serve: impl FnOnce(std::net::TcpListener, &str) + Send,
    run: impl FnOnce(&Connection),
) {
    let mut connection = Connection::new().unwrap();
    let listener = connection.reservation.take().unwrap();
    listener.set_nonblocking(true).unwrap();
    let token = &connection.token;
    thread::scope(|scope| {
        scope.spawn(move || serve(listener, token));
        run(&connection);
    });
}

fn accept(listener: &std::net::TcpListener) -> TcpStream {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(TIMEOUT)).unwrap();
                stream.set_write_timeout(Some(TIMEOUT)).unwrap();
                return stream;
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("expected loopback connection: {error}"),
        }
    }
}

fn read_request(stream: &TcpStream) -> (String, Vec<u8>) {
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let line = line.trim_end();
        if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = size.trim().parse().unwrap();
        }
        headers.push_str(line);
        headers.push('\n');
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (headers, body)
}

fn assert_disconnected(stream: &mut TcpStream) {
    match stream.read(&mut [0]) {
        Ok(0) => (),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => (),
        result => panic!("expected closed connection, got {result:?}"),
    }
}

fn respond(mut stream: TcpStream, status: u16, body: &str) {
    write!(
        stream,
        "HTTP/1.1 {status} Fake\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

#[test]
fn readiness_requires_unauthenticated_refusal_and_authenticated_acceptance() {
    with_listener(
        |listener, token| {
            for (status, authenticated) in [(503, false), (401, false), (400, true)] {
                let stream = accept(&listener);
                let (headers, body) = read_request(&stream);
                assert!(headers.starts_with("POST /v1/chat/completions "));
                assert_eq!(body, b"{}");
                assert_eq!(headers.contains("authorization:"), authenticated);
                if authenticated {
                    assert!(headers.contains(&format!("authorization: Bearer {token}\n")));
                }
                respond(stream, status, "{}");
            }
        },
        |connection| {
            assert!(
                !connection
                    .probe(process::id(), TIMEOUT, &mut || Ok(()))
                    .unwrap()
            );
            assert!(
                connection
                    .probe(process::id(), TIMEOUT, &mut || Ok(()))
                    .unwrap()
            );
        },
    );
}

#[test]
fn readiness_rejects_an_engine_which_disregards_authentication() {
    with_listener(
        |listener, _| {
            let stream = accept(&listener);
            assert!(!read_request(&stream).0.contains("authorization:"));
            respond(stream, 400, "{}");
        },
        |connection| {
            assert!(matches!(
                connection.probe(process::id(), TIMEOUT, &mut || Ok(())),
                Err(CorrectionError::TransportIo(error))
                    if error.kind() == std::io::ErrorKind::PermissionDenied
            ));
        },
    );
}

#[test]
fn wrong_listener_owner_prevents_request() {
    let connection = Connection::new().unwrap();
    assert!(matches!(
        connection.probe(0, TIMEOUT, &mut || Ok(())),
        Err(CorrectionError::EndpointInUse)
    ));
    assert!(matches!(
        connection.exchange(
            0,
            CHAT_ENDPOINT,
            TIMEOUT,
            Some("secret".to_owned()),
            &mut || Ok(())
        ),
        Err(CorrectionError::EndpointUnavailable)
    ));
}

#[test]
fn passes_http_statuses_and_invalid_or_incomplete_body_to_protocol() {
    let cases = [
        (401, "{}", Category::Http),
        (500, "{}", Category::Http),
        (200, "invalid JSON", Category::InvalidResponse),
        (
            200,
            r#"{"choices":[{"finish_reason":"length","message":{"content":"short"}}]}"#,
            Category::IncompleteResponse,
        ),
    ];
    with_listener(
        |listener, token| {
            for (status, body, _) in cases {
                let stream = accept(&listener);
                let (headers, received) = read_request(&stream);
                assert!(headers.contains(&format!("authorization: Bearer {token}\n")));
                assert_eq!(received, b"input");
                respond(stream, status, body);
            }
        },
        |connection| {
            for (status, _, expected) in cases {
                let response = connection
                    .exchange(
                        process::id(),
                        CHAT_ENDPOINT,
                        TIMEOUT,
                        Some("input".to_owned()),
                        &mut || Ok(()),
                    )
                    .unwrap();
                assert_eq!(response.status, status);
                assert_eq!(
                    decode_correction(response).unwrap_err().category(),
                    expected
                );
            }
        },
    );
}

#[test]
fn deadline_applies_while_the_response_body_stalls() {
    with_listener(
        |listener, _| {
            let mut stream = accept(&listener);
            read_request(&stream);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n{{").unwrap();
            assert_disconnected(&mut stream);
        },
        |connection| {
            assert!(matches!(
                connection.exchange(
                    process::id(),
                    CHAT_ENDPOINT,
                    Duration::from_millis(250),
                    Some("{}".to_owned()),
                    &mut || Ok(())
                ),
                Err(CorrectionError::RequestTimeout)
            ));
        },
    );
}

#[test]
fn monitor_stops_an_active_request_after_cancellation_or_exit() {
    use crate::platform::child_process::ManagedChild;
    use std::process::Command;

    let comspec = std::env::var_os("ComSpec").expect("Windows command processor");
    for cancel in [true, false] {
        let mut child =
            ManagedChild::spawn(Command::new(&comspec).args(["/d", "/c", "exit", "42"])).unwrap();
        let aborted = AtomicBool::new(false);
        with_listener(
            |listener, _| {
                let mut stream = accept(&listener);
                read_request(&stream);
                aborted.store(true, Ordering::Relaxed);
                assert_disconnected(&mut stream);
            },
            |connection| {
                let result = connection.exchange(
                    process::id(),
                    CHAT_ENDPOINT,
                    TIMEOUT,
                    Some("{}".to_owned()),
                    &mut || {
                        if aborted.load(Ordering::Relaxed) {
                            if cancel {
                                return Err(CorrectionError::Cancelled);
                            }
                            if let Some(status) = child.try_wait().unwrap() {
                                return Err(CorrectionError::ServerExited(status));
                            }
                        }
                        Ok(())
                    },
                );
                let expected = if cancel {
                    Category::Cancelled
                } else {
                    Category::EngineExited
                };
                assert_eq!(result.err().unwrap().category(), expected);
            },
        );
    }
}

#[test]
fn rejects_a_transport_truncated_response() {
    with_listener(
        |listener, _| {
            let mut stream = accept(&listener);
            read_request(&stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{{"
            )
            .unwrap();
        },
        |connection| {
            assert!(
                connection
                    .exchange(
                        process::id(),
                        CHAT_ENDPOINT,
                        TIMEOUT,
                        Some("{}".to_owned()),
                        &mut || Ok(())
                    )
                    .is_err()
            );
        },
    );
}

#[test]
fn bounds_response_without_content_length() {
    with_listener(
        |listener, _| {
            let mut stream = accept(&listener);
            read_request(&stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
            )
            .unwrap();
            let block = [b'a'; 16_384];
            for _ in 0..MAX_RESPONSE_BYTES / block.len() {
                write!(stream, "{:x}\r\n", block.len()).unwrap();
                stream.write_all(&block).unwrap();
                stream.write_all(b"\r\n").unwrap();
            }
            stream.write_all(b"1\r\na\r\n").unwrap();
            // The limit must take effect before the terminator and while the connection remains open.
            assert_disconnected(&mut stream);
        },
        |connection| {
            assert!(matches!(
                connection.exchange(
                    process::id(),
                    CHAT_ENDPOINT,
                    TIMEOUT,
                    Some("{}".to_owned()),
                    &mut || Ok(())
                ),
                Err(CorrectionError::InvalidResponse)
            ));
        },
    );
}

#[test]
fn creates_a_fresh_key_and_passes_only_its_filename_to_the_engine() {
    let mut first = Connection::new().unwrap();
    let second = Connection::new().unwrap();
    assert!(
        first.token != second.token,
        "each engine must use a fresh key"
    );
    let file = first.key_file.to_path_buf();
    assert!(std::fs::read_to_string(&file).unwrap().trim() == first.token);
    let mut command = std::process::Command::new("llama-server.exe");
    first.configure(&mut command);
    let mut args = command.get_args();
    assert_eq!(args.next().unwrap(), "--host");
    assert_eq!(args.next().unwrap(), "127.0.0.1");
    assert_eq!(args.next().unwrap(), "--port");
    assert_eq!(args.next().unwrap(), first.port.to_string().as_str());
    assert_eq!(args.next().unwrap(), "--api-key-file");
    assert_eq!(args.next().unwrap(), file.as_os_str());
    assert_eq!(args.next().unwrap(), "--log-disable");
    assert_eq!(args.next(), None);
    drop(first);
    assert!(!file.exists());
}

#[test]
fn replacing_the_listener_after_precheck_receives_no_http_bytes() {
    use crate::platform::child_process::ManagedChild;

    let mut connection = Connection::new().unwrap();
    let mut expected_listener = connection.reservation.take();
    let fixture = tempfile::tempdir().unwrap();
    let marker = fixture.path().join("ready");
    let mut replacement = None;
    let mut checks = 0;
    let result = connection.exchange(
        process::id(),
        CHAT_ENDPOINT,
        PROCESS_TIMEOUT,
        Some("confidential editor text".to_owned()),
        &mut || {
            checks += 1;
            if checks == 2 {
                // send() has verified the listener PID. Replace it before TCP connect.
                drop(expected_listener.take());
                let mut command = fake_command("capture", &connection, &marker);
                replacement = Some(ManagedChild::spawn(&mut command).unwrap());
                wait_for_pid(&marker);
            }
            Ok(())
        },
    );
    assert!(matches!(result, Err(CorrectionError::EndpointUnavailable)));
    let capture = marker.with_extension("bytes");
    wait_for_file(&capture);
    assert_eq!(std::fs::read_to_string(capture).unwrap(), "0");
}

const PROCESS_TIMEOUT: Duration = Duration::from_secs(8);

#[test]
fn slot_requests_post_the_fixed_filename_with_the_private_key() {
    use crate::correction::protocol::SlotAction::{Restore, Save};

    let fixture = tempfile::tempdir().unwrap();
    let (mut server, _, _) = spawn_fake("slots", &fixture.path().join("slots"));
    let cancelled = AtomicBool::new(false);
    for (action, count) in [(Save, 42), (Restore, 21)] {
        assert_eq!(
            server
                .exchange_slot(action, PROCESS_TIMEOUT, &cancelled)
                .unwrap(),
            count
        );
    }
}

#[test]
fn preparation_failure_reaps_the_listening_engine_and_removes_its_key() {
    use crate::correction::worker::prepare_server;

    let fixture = tempfile::tempdir().unwrap();
    let mut server = None;
    let mut engine = None;
    let result = prepare_server(
        &mut server,
        &mut || {
            let (fake, key, handle) = spawn_fake("reject", &fixture.path().join("reject"));
            engine = Some((key, handle));
            Ok(fake)
        },
        PROCESS_TIMEOUT,
        &AtomicBool::new(false),
    );
    assert!(matches!(
        result,
        Err(CorrectionError::TransportIo(error))
            if error.kind() == std::io::ErrorKind::PermissionDenied
    ));
    assert!(server.is_none());
    let (key, handle) = engine.unwrap();
    assert_reaped(&handle);
    assert!(!key.exists());
}

#[test]
fn preparation_retries_a_port_conflict_and_restarts_an_exited_engine() {
    use crate::correction::worker::prepare_server;

    let fixture = tempfile::tempdir().unwrap();
    let mut server = None;
    let mut engines = Vec::new();
    let cancelled = AtomicBool::new(false);
    let mut start = || {
        let attempt = engines.len();
        let marker = fixture.path().join(format!("engine-{attempt}"));
        let (fake, key, handle) =
            spawn_fake(if attempt == 0 { "conflict" } else { "ready" }, &marker);
        engines.push((marker, key, handle));
        Ok(fake)
    };
    prepare_server(&mut server, &mut start, PROCESS_TIMEOUT, &cancelled)
        .expect("retry with a new endpoint after the port conflict");
    assert_eq!(engines.len(), 2);
    assert_reaped(&engines[0].2);
    assert!(!engines[0].1.exists());
    assert!(engines[1].1.exists());

    std::fs::write(engines[1].0.with_extension("exit"), []).unwrap();
    assert_reaped(&engines[1].2);
    prepare_server(
        &mut server,
        &mut || {
            let marker = fixture.path().join("engine-2");
            let (fake, key, handle) = spawn_fake("ready", &marker);
            engines.push((marker, key, handle));
            Ok(fake)
        },
        PROCESS_TIMEOUT,
        &cancelled,
    )
    .expect("restart after the listening engine exits");
    assert_eq!(engines.len(), 3);
    assert!(!engines[1].1.exists());
    assert!(engines[2].1.exists());
    drop(server);
    assert_reaped(&engines[2].2);
    assert!(!engines[2].1.exists());
}

fn fake_command(
    mode: &str,
    connection: &Connection,
    marker: &std::path::Path,
) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "correction::transport::windows::tests::fake_engine_process",
            "--ignored",
        ])
        .env("CORRECTE_FAKE_ENGINE_MODE", mode)
        .env("CORRECTE_FAKE_ENGINE_PORT", connection.port.to_string())
        .env("CORRECTE_FAKE_ENGINE_KEY", connection.key_file.as_os_str())
        .env("CORRECTE_FAKE_ENGINE_MARKER", marker)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

fn spawn_fake(
    mode: &str,
    marker: &std::path::Path,
) -> (
    crate::correction::llama_server::LlamaServer,
    std::path::PathBuf,
    std::os::windows::io::OwnedHandle,
) {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

    let mut connection = Connection::new().unwrap();
    let mut command = fake_command(mode, &connection, marker);
    let key = connection.key_file.to_path_buf();
    if mode != "conflict" {
        drop(connection.reservation.take());
    }
    let engine =
        crate::correction::llama_server::LlamaServer::spawn(&mut command, connection, None)
            .unwrap();
    let pid = wait_for_pid(marker);
    // SAFETY: The live helper PID is obtained via its ready marker. The returned handle is owned.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!handle.is_null());
    // SAFETY: OpenProcess returned an owned valid handle on success.
    (engine, key, unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn assert_reaped(handle: &std::os::windows::io::OwnedHandle) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

    // SAFETY: The live handle owns PROCESS_SYNCHRONIZE access.
    let result =
        unsafe { WaitForSingleObject(handle.as_raw_handle(), PROCESS_TIMEOUT.as_millis() as u32) };
    assert_eq!(result, WAIT_OBJECT_0, "fake engine did not exit");
}

fn wait_for_pid(marker: &std::path::Path) -> u32 {
    wait_for_file(marker);
    std::fs::read_to_string(marker).unwrap().parse().unwrap()
}

fn wait_for_file(path: &std::path::Path) {
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for fake engine"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn publish(path: &std::path::Path, value: &str) {
    let temporary = path.with_extension("writing");
    std::fs::write(&temporary, value).unwrap();
    std::fs::rename(temporary, path).unwrap();
}

#[test]
#[ignore = "helper invoked as a managed process by Windows correction tests"]
fn fake_engine_process() {
    let Ok(mode) = std::env::var("CORRECTE_FAKE_ENGINE_MODE") else {
        return;
    };
    let marker = std::path::PathBuf::from(std::env::var_os("CORRECTE_FAKE_ENGINE_MARKER").unwrap());
    let port: u16 = std::env::var("CORRECTE_FAKE_ENGINE_PORT")
        .unwrap()
        .parse()
        .unwrap();
    if mode == "conflict" {
        // The parent intentionally retains the reservation. Simulate an engine about to bind.
        publish(&marker, &process::id().to_string());
        thread::sleep(Duration::from_secs(30));
        return;
    }
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
    listener.set_nonblocking(true).unwrap();
    publish(&marker, &process::id().to_string());
    if mode == "capture" {
        let mut stream = accept(&listener);
        let received = match stream.read(&mut [0; 1024]) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => 0,
            Err(error) => panic!("replacement listener receive failed: {error}"),
        };
        publish(&marker.with_extension("bytes"), &received.to_string());
        return;
    }

    let key =
        std::fs::read_to_string(std::env::var_os("CORRECTE_FAKE_ENGINE_KEY").unwrap()).unwrap();
    let auth = format!("authorization: Bearer {}\n", key.trim());
    if mode == "slots" {
        for (endpoint, response) in [
            (
                "/slots/0?action=save",
                r#"{"id_slot":0,"filename":"slot.bin","n_saved":42,"n_written":1024,"timings":{"save_ms":1}}"#,
            ),
            (
                "/slots/0?action=restore",
                r#"{"id_slot":0,"filename":"slot.bin","n_restored":21,"n_read":512,"timings":{"restore_ms":1}}"#,
            ),
        ] {
            let stream = accept(&listener);
            let (headers, body) = read_request(&stream);
            assert!(headers.starts_with(&format!("POST {endpoint} ")));
            assert!(headers.contains(&auth));
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                serde_json::json!({"filename": "slot.bin"})
            );
            respond(stream, 200, response);
        }
        // Keep the child alive until the parent reads the final response and drops it.
        thread::sleep(PROCESS_TIMEOUT);
        return;
    }
    let exit = marker.with_extension("exit");
    while !exit.exists() {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(TIMEOUT)).unwrap();
                let (headers, body) = read_request(&stream);
                assert_eq!(body, b"{}");
                let status = if mode == "reject" || headers.contains(&auth) {
                    400
                } else {
                    401
                };
                respond(stream, status, "{}");
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(error) => panic!("fake engine accept failed: {error}"),
        }
    }
}
