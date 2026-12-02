use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{CorrectionError, SYSTEM_PROMPT, request_correction, wait_until_ready};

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
            let stream = accept(&listener);
            let (request, body) = read_request(&stream);
            assert!(request.starts_with("POST /v1/chat/completions "));
            let request: Value = serde_json::from_slice(&body).expect("request JSON");
            assert_eq!(request["messages"][0]["role"], "system");
            assert_eq!(request["messages"][0]["content"], SYSTEM_PROMPT);
            assert_eq!(request["messages"][1]["role"], "user");
            assert_eq!(request["messages"][1]["content"], text);
            assert_eq!(request["stream"], false);
            respond(
                stream,
                "200 OK",
                r#"{"choices":[{"finish_reason":"stop","message":{"content":"Elle a vu.\nÇa va ?"}}]}"#,
            );
        },
        |socket| {
            wait_until_ready(socket, Duration::from_secs(2)).expect("ready after retry");
            assert_eq!(
                request_correction(socket, text, Duration::from_secs(2)),
                Ok("Elle a vu.\nÇa va ?".into())
            );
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
                assert_eq!(
                    request_correction(socket, "Texte original", Duration::from_secs(2)),
                    Err(expected)
                );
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
            assert_eq!(
                request_correction(socket, "Texte original", Duration::from_millis(100)),
                Err(CorrectionError::RequestTimeout)
            );
        },
    );
}
