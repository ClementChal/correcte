use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{CorrectionError, LlamaServer, request_correction, wait_until_ready};
use crate::correction::worker::prepare_server;
use crate::{correction::prompt_for, i18n::Language};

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
fn waits_for_model_and_sends_prompt_separately_from_text() {
    let text = "Elle a vus.\nÇa va ?";
    let languages = [
        (
            Language::English,
            include_str!("../../src/correction/prompts/strict.en.md"),
        ),
        (
            Language::French,
            include_str!("../../src/correction/prompts/strict.fr.md"),
        ),
        (
            Language::Spanish,
            include_str!("../../src/correction/prompts/strict.es.md"),
        ),
        (
            Language::German,
            include_str!("../../src/correction/prompts/strict.de.md"),
        ),
    ];
    with_server(
        |listener| {
            for (status, body) in [
                ("503 Service Unavailable", "{}"),
                ("200 OK", r#"{"status":"ok"}"#),
            ] {
                let stream = accept(&listener);
                assert!(read_request(&stream).0.starts_with("GET /health "));
                respond(stream, status, body);
            }
            for (language, expected_prompt) in languages {
                let stream = accept(&listener);
                let (request, body) = read_request(&stream);
                assert!(request.starts_with("POST /v1/chat/completions "));
                let request: Value = serde_json::from_slice(&body).expect("request JSON");
                assert_eq!(request["messages"][0]["role"], "system");
                assert_eq!(
                    request["messages"][0]["content"], expected_prompt,
                    "{language:?}"
                );
                assert_eq!(request["messages"][1]["role"], "user");
                assert_eq!(request["messages"][1]["content"], text);
                assert_eq!(request["stream"], false);
                respond(
                    stream,
                    "200 OK",
                    r#"{"choices":[{"finish_reason":"stop","message":{"content":"Elle a vu.\nÇa va ?"}}]}"#,
                );
            }
        },
        |socket| {
            let mut check = || Ok(());
            wait_until_ready(socket, Duration::from_secs(2), &mut check)
                .expect("ready after retry");
            for (language, _) in languages {
                assert_eq!(
                    request_correction(
                        socket,
                        prompt_for(language),
                        text,
                        Duration::from_secs(2),
                        &mut check
                    )
                    .expect("complete correction"),
                    "Elle a vu.\nÇa va ?"
                );
            }
        },
    );
}

#[test]
fn rejects_http_errors_invalid_json_and_truncated_results() {
    for (status, body, expected) in [
        ("500 Internal Server Error", "{}", CorrectionError::Http),
        ("200 OK", "broken JSON", CorrectionError::InvalidResponse),
        (
            "200 OK",
            r#"{"choices":[{"finish_reason":"length","message":{"content":"Texte tronqué"}}]}"#,
            CorrectionError::IncompleteResponse,
        ),
    ] {
        with_server(
            |listener| {
                let stream = accept(&listener);
                read_request(&stream);
                respond(stream, status, body);
            },
            |socket| {
                let error = request_correction(
                    socket,
                    prompt_for(Language::English),
                    "Texte original",
                    Duration::from_secs(2),
                    &mut || Ok(()),
                )
                .expect_err("correction rejected");
                assert_eq!(
                    std::mem::discriminant(&error),
                    std::mem::discriminant(&expected)
                );
                assert!(error.can_reuse_server());
            },
        );
    }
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
            let error = request_correction(
                socket,
                prompt_for(Language::English),
                "Texte original",
                Duration::from_millis(100),
                &mut || Ok(()),
            )
            .expect_err("request timeout");
            assert!(matches!(error, CorrectionError::RequestTimeout));
            assert!(!error.can_reuse_server());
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
            let result = request_correction(
                socket,
                prompt_for(Language::English),
                "Texte original",
                Duration::from_secs(2),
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
    let child = Command::new("sleep")
        .arg("30")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let process = std::path::PathBuf::from(format!("/proc/{}", child.id()));
    let socket_directory = tempfile::tempdir_in("/tmp").unwrap();
    let socket_path = socket_directory.path().to_path_buf();
    let mut server = Some(LlamaServer {
        child,
        socket_directory,
    });

    let result = prepare_server(
        &mut server,
        Path::new("unused.gguf"),
        Duration::from_millis(150),
        &AtomicBool::new(false),
    );

    assert!(matches!(result, Err(CorrectionError::StartupTimeout)));
    assert!(server.is_none());
    assert!(!process.exists());
    assert!(!socket_path.exists());
}
