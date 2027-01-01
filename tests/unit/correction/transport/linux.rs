use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::{
        fd::OwnedFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use super::{Connection, CorrectionError, run_curl};
use crate::correction::{
    llama_server::LlamaServer, protocol::CHAT_ENDPOINT, worker::prepare_server,
};

fn read_request(stream: &UnixStream) -> (String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("test socket timeout");
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).expect("request line");
    let mut content_length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).expect("header"), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = length.trim().parse().expect("content length");
        }
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).expect("request body");
    (request_line, body)
}

fn respond(mut stream: UnixStream, status: &str, body: &str) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .expect("send test HTTP response");
}

fn with_server<T>(serve: impl FnOnce(UnixListener) + Send, run: impl FnOnce(&Path) -> T) -> T {
    let directory = tempfile::tempdir_in("/tmp").expect("temporary socket directory");
    let socket = directory.path().join("test.sock");
    let listener = UnixListener::bind(&socket).expect("bind fake server");
    listener.set_nonblocking(true).expect("nonblocking accept");
    thread::scope(|scope| {
        let server = scope.spawn(|| serve(listener));
        let result = run(&socket);
        server.join().expect("fake server");
        result
    })
}

fn accept(listener: &UnixListener) -> UnixStream {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).expect("blocking test stream");
                return stream;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("expected a test connection: {error}"),
        }
    }
}

#[test]
fn readiness_retries_while_the_model_loads() {
    let connection = Connection::new().unwrap();
    let listener = UnixListener::bind(connection.directory.path().join("llama.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            for (status, body) in [
                ("503 Service Unavailable", "{}"),
                ("200 OK", r#"{"status":"ok"}"#),
            ] {
                let stream = accept(&listener);
                assert!(read_request(&stream).0.starts_with("GET /health "));
                respond(stream, status, body);
            }
        });
        let mut check = || Ok(());
        assert!(
            !connection
                .probe(0, Duration::from_secs(2), &mut check)
                .unwrap()
        );
        assert!(
            connection
                .probe(0, Duration::from_secs(2), &mut check)
                .unwrap()
        );
    });
}

#[test]
fn returns_actual_http_status_and_body() {
    with_server(
        |listener| {
            let stream = accept(&listener);
            let (request, body) = read_request(&stream);
            assert!(request.starts_with("POST /v1/chat/completions "));
            assert_eq!(body, br#"{"test":true}"#);
            respond(stream, "500 Internal Server Error", "{}");
        },
        |socket| {
            let response = run_curl(
                socket,
                CHAT_ENDPOINT,
                Duration::from_secs(2),
                Some(r#"{"test":true}"#),
                &mut || Ok(()),
            )
            .unwrap();
            assert_eq!(response.status, 500);
            assert_eq!(response.body, b"{}");
        },
    );
}

#[test]
fn rejects_an_oversized_response() {
    with_server(
        |listener| {
            let mut stream = accept(&listener);
            read_request(&stream);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
        },
        |socket| {
            assert!(matches!(
                run_curl(
                    socket,
                    CHAT_ENDPOINT,
                    Duration::from_secs(2),
                    Some("{}"),
                    &mut || Ok(())
                ),
                Err(CorrectionError::InvalidResponse)
            ));
        },
    );
}

#[test]
fn times_out_when_server_never_replies() {
    with_server(
        |listener| {
            let mut stream = accept(&listener);
            read_request(&stream);
            let mut byte = [0];
            assert_eq!(stream.read(&mut byte).expect("client closed connection"), 0);
        },
        |socket| {
            assert!(matches!(
                run_curl(
                    socket,
                    CHAT_ENDPOINT,
                    Duration::from_millis(100),
                    Some("{}"),
                    &mut || Ok(())
                ),
                Err(CorrectionError::RequestTimeout)
            ));
        },
    );
}

#[test]
fn cancellation_closes_an_active_request() {
    let cancelled = AtomicBool::new(false);
    with_server(
        |listener| {
            let mut stream = accept(&listener);
            read_request(&stream);
            cancelled.store(true, Ordering::Relaxed);
            assert_eq!(stream.read(&mut [0]).expect("client closed connection"), 0);
        },
        |socket| {
            let result = run_curl(
                socket,
                CHAT_ENDPOINT,
                Duration::from_secs(2),
                Some("{}"),
                &mut || {
                    if cancelled.load(Ordering::Relaxed) {
                        Err(CorrectionError::Cancelled)
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(matches!(result, Err(CorrectionError::Cancelled)));
        },
    );
}

#[test]
fn preparation_timeout_reaps_the_running_server_and_removes_its_socket_directory() {
    let connection = Connection::new().unwrap();
    let socket_directory = connection.directory.path().to_path_buf();
    let (pid_reader, pid_writer) = UnixStream::pair().unwrap();
    pid_reader
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", r#"printf '%s\n' "$$"; exec /usr/bin/sleep 30"#])
        .stdout(Stdio::from(OwnedFd::from(pid_writer)));
    let mut server = Some(LlamaServer::spawn(&mut command, connection, None).unwrap());
    drop(command);
    let mut pid = String::new();
    BufReader::new(pid_reader).read_line(&mut pid).unwrap();
    let process = Path::new("/proc").join(pid.trim().parse::<u32>().unwrap().to_string());
    assert!(process.is_dir());
    let result = prepare_server(
        &mut server,
        &mut || panic!("expected the running test engine to be reused"),
        Duration::from_millis(500),
        &AtomicBool::new(false),
    );
    let error = result.err().expect("expected startup to time out");
    assert!(
        matches!(error, CorrectionError::StartupTimeout),
        "{error:?}"
    );
    assert!(server.is_none());
    assert!(!process.exists());
    assert!(!socket_directory.exists());
}

#[test]
fn detects_engine_exit_before_readiness() {
    let directory = tempfile::tempdir().unwrap();
    let model = directory.path().join("model.gguf");
    std::fs::write(&model, "").unwrap();
    let mut server = LlamaServer::start(
        &model,
        Path::new("/usr/bin/false"),
        crate::correction::EngineMode::Cpu,
        false,
    )
    .unwrap();
    assert!(matches!(
        server.wait_until_ready(Duration::from_secs(2), &AtomicBool::new(false)),
        Err(CorrectionError::ServerExited(_))
    ));
}

#[test]
fn slot_requests_post_the_fixed_filename_over_the_private_socket() {
    use crate::correction::protocol::SlotAction::{Restore, Save};

    let connection = Connection::new().unwrap();
    let listener = UnixListener::bind(connection.directory.path().join("llama.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut command = Command::new("/usr/bin/sleep");
    command.arg("30");
    let mut server = LlamaServer::spawn(&mut command, connection, None).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            for (endpoint, response) in [
                ("/slots/0?action=save", r#"{"id_slot":0,"filename":"slot.bin","n_saved":42,"n_written":1024,"timings":{"save_ms":1}}"#),
                ("/slots/0?action=restore", r#"{"id_slot":0,"filename":"slot.bin","n_restored":21,"n_read":512,"timings":{"restore_ms":1}}"#),
            ] {
                let stream = accept(&listener);
                let (request, body) = read_request(&stream);
                assert!(request.starts_with(&format!("POST {endpoint} ")));
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                    serde_json::json!({"filename": "slot.bin"})
                );
                respond(stream, "200 OK", response);
            }
        });
        let cancelled = AtomicBool::new(false);
        for (action, count) in [(Save, 42), (Restore, 21)] {
            assert_eq!(
                server
                    .exchange_slot(action, Duration::from_secs(2), &cancelled)
                    .unwrap(),
                count
            );
        }
    });
}
