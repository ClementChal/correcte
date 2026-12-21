use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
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
    let directory = tempfile::tempdir().unwrap();
    let engine = directory.path().join("engine");
    let model = directory.path().join("model.gguf");
    std::fs::write(&model, "").unwrap();
    std::fs::write(
        &engine,
        r#"#!/bin/sh
printf '%s' "$$" > ./pid
while [ "$1" != --host ]; do shift; done
printf '%s' "$2" > ./socket
exec sleep 30
"#,
    )
    .unwrap();
    std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut server = None;
    let result = prepare_server(
        &mut server,
        &mut || LlamaServer::start(&model, &engine, crate::correction::EngineMode::Cpu),
        Duration::from_millis(500),
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(CorrectionError::StartupTimeout)));
    assert!(server.is_none());
    let pid = std::fs::read_to_string(directory.path().join("pid")).unwrap();
    let socket = std::fs::read_to_string(directory.path().join("socket")).unwrap();
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    assert!(!Path::new(&socket).parent().unwrap().exists());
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
    )
    .unwrap();
    assert!(matches!(
        server.wait_until_ready(Duration::from_secs(2), &AtomicBool::new(false)),
        Err(CorrectionError::ServerExited(_))
    ));
}
