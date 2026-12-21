use std::sync::mpsc;

use super::{PreparationError, PreparationReply, WorkerRequest};

use std::{
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use crate::correction::{
    CorrectionError, EngineMode, EngineTimeouts, llama_server::LlamaServer, transport::Connection,
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn fake_engine(behavior: &str, paths: &mut Vec<PathBuf>) -> LlamaServer {
    let mut connection = Connection::new().unwrap();
    let mut endpoint = Command::new("unused");
    connection.configure(&mut endpoint);
    let arguments: Vec<String> = endpoint
        .get_args()
        .map(|arg| arg.to_str().unwrap().to_owned())
        .collect();
    for flag in ["--host", "--api-key-file"] {
        if let Some(position) = arguments.iter().position(|arg| arg == flag) {
            let path = PathBuf::from(&arguments[position + 1]);
            if path.is_absolute() {
                paths.push(path);
            }
        }
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        "correction::worker::tests::fake_engine_process",
        "--ignored",
    ]);
    command
        .env(
            "CORRECTE_TEST_ENGINE_ARGUMENTS",
            serde_json::to_string(&arguments).unwrap(),
        )
        .env("CORRECTE_TEST_ENGINE_BEHAVIOR", behavior)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    LlamaServer::spawn(&mut command, connection).unwrap()
}

#[test]
fn startup_failure_falls_back_once_and_reuses_cpu() {
    for behavior in ["exit", "hang"] {
        let mut paths = Vec::new();
        let mut modes = Vec::new();
        let mut mode = EngineMode::Auto;
        let mut server = None;
        let cancelled = AtomicBool::new(false);
        let timeout = Duration::from_millis(700);
        let started = Instant::now();
        let mut start = |mode| {
            modes.push(mode);
            Ok(fake_engine(
                if mode == EngineMode::Auto {
                    behavior
                } else {
                    "ready"
                },
                &mut paths,
            ))
        };
        super::prepare_engine(&mut server, &mut mode, &mut start, timeout, &cancelled).unwrap();
        super::prepare_engine(&mut server, &mut mode, &mut start, timeout, &cancelled).unwrap();
        assert_eq!(modes, [EngineMode::Auto, EngineMode::Cpu]);
        assert_eq!(mode, EngineMode::Cpu);
        assert!(
            started.elapsed() < TIMEOUT,
            "startup retries must stay bounded"
        );
        drop(server);
        assert!(
            paths.iter().all(|path| !path.exists()),
            "endpoints and keys must be removed"
        );
    }
}

#[test]
fn exited_preloaded_engine_switches_to_cpu_before_restart() {
    let mut paths = Vec::new();
    let mut server = Some(fake_engine("exit", &mut paths));
    let deadline = Instant::now() + TIMEOUT;
    while server.as_mut().unwrap().exit_status().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut mode = EngineMode::Auto;
    super::prepare_engine(
        &mut server,
        &mut mode,
        &mut |mode| {
            assert_eq!(mode, EngineMode::Cpu);
            Ok(fake_engine("ready", &mut paths))
        },
        TIMEOUT,
        &AtomicBool::new(false),
    )
    .unwrap();
    drop(server);
    assert!(paths.iter().all(|path| !path.exists()));
}

#[test]
fn two_blocked_startups_stop_after_the_cpu_budget() {
    let mut paths = Vec::new();
    let mut modes = Vec::new();
    let mut mode = EngineMode::Auto;
    let mut server = None;
    let timeout = Duration::from_millis(300);
    let started = Instant::now();
    let result = super::prepare_engine(
        &mut server,
        &mut mode,
        &mut |mode| {
            modes.push(mode);
            Ok(fake_engine("hang", &mut paths))
        },
        timeout,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(CorrectionError::StartupTimeout)));
    assert_eq!(modes, [EngineMode::Auto, EngineMode::Cpu]);
    assert!(
        started.elapsed() >= timeout * 2,
        "CPU must receive its own budget"
    );
    assert!(started.elapsed() < TIMEOUT);
    assert!(server.is_none());
    assert!(paths.iter().all(|path| !path.exists()));
    super::prepare_engine(
        &mut server,
        &mut mode,
        &mut |mode| {
            assert_eq!(mode, EngineMode::Cpu, "retry stays on CPU for this session");
            Ok(fake_engine("ready", &mut paths))
        },
        TIMEOUT,
        &AtomicBool::new(false),
    )
    .unwrap();
    drop(server);
}

#[test]
fn cancellation_and_configuration_errors_do_not_trigger_fallback() {
    let mut mode = EngineMode::Auto;
    let mut server = None;
    let result = super::prepare_engine(
        &mut server,
        &mut mode,
        &mut |_| panic!("cancelled startup must not spawn"),
        TIMEOUT,
        &AtomicBool::new(true),
    );
    assert!(matches!(result, Err(CorrectionError::Cancelled)));

    for error in [
        CorrectionError::InvalidModelPath,
        CorrectionError::StartServer(std::io::ErrorKind::PermissionDenied.into()),
        CorrectionError::TransportIo(std::io::ErrorKind::PermissionDenied.into()),
        CorrectionError::TransportIo(std::io::ErrorKind::InvalidData.into()),
    ] {
        let mut error = Some(error);
        let result = super::prepare_engine(
            &mut server,
            &mut mode,
            &mut |_| Err(error.take().expect("only one attempt")),
            TIMEOUT,
            &AtomicBool::new(false),
        );
        assert!(result.is_err());
        assert_eq!(mode, EngineMode::Auto);
    }
}

#[test]
fn inference_crash_is_not_replayed_and_next_correction_uses_cpu() {
    assert_inference_failure_switches_to_cpu("exit_on_correction");
}

#[test]
fn lost_connection_while_engine_is_alive_switches_next_correction_to_cpu() {
    assert_inference_failure_switches_to_cpu("disconnect_on_correction");
}

fn assert_inference_failure_switches_to_cpu(behavior: &str) {
    use crate::session::Session;

    let (requests, queued) = mpsc::channel();
    let (replies, results) = mpsc::channel();
    let mut session = Session::default();
    session.open("She have a dog.".to_owned());
    let first = session.start_correction().unwrap();
    let first_id = first.id;
    session.complete_correction(first_id, Err(()));
    let second = session.start_correction().unwrap();
    let second_id = second.id;
    requests.send(WorkerRequest::Correct(first)).unwrap();
    requests.send(WorkerRequest::Correct(second)).unwrap();
    requests.send(WorkerRequest::Shutdown).unwrap();
    let mut paths = Vec::new();
    let mut modes = Vec::new();
    super::run(
        EngineMode::Auto,
        &mut |mode| {
            modes.push(mode);
            Ok(fake_engine(
                if mode == EngineMode::Auto {
                    behavior
                } else {
                    "ready"
                },
                &mut paths,
            ))
        },
        EngineTimeouts {
            startup: TIMEOUT,
            request: TIMEOUT,
        },
        "Correct the text.",
        &queued,
        &replies,
        &AtomicBool::new(false),
    );
    let (first, failed) = results.recv().unwrap();
    assert_eq!(first, first_id);
    assert!(failed.is_err());
    let (second, corrected) = results.recv().unwrap();
    assert_eq!(second, second_id);
    assert_eq!(corrected.unwrap(), "She has a dog.");
    assert_eq!(modes, [EngineMode::Auto, EngineMode::Cpu]);
    assert!(results.try_recv().is_err(), "one reply per correction");
    assert!(paths.iter().all(|path| !path.exists()));
}

fn respond(mut stream: impl Read + Write, behavior: &str, key: Option<&str>) {
    let mut reader = BufReader::new(&mut stream);
    let mut headers = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        headers.push_str(&line.to_ascii_lowercase());
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let authorized =
        key.is_none_or(|key| headers.contains(&format!("authorization: bearer {key}\r\n")));
    let (status, response) = if !authorized {
        ("401 Unauthorized", "{}")
    } else if body == b"{}" {
        ("400 Bad Request", "{}")
    } else if headers.starts_with("get /health ") {
        ("200 OK", r#"{"status":"ok"}"#)
    } else {
        if behavior == "exit_on_correction" {
            std::process::exit(1);
        }
        if behavior == "disconnect_on_correction" {
            drop(reader);
            drop(stream);
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        (
            "200 OK",
            r#"{"choices":[{"finish_reason":"stop","message":{"content":"She has a dog."}}]}"#,
        )
    };
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
}

#[test]
#[ignore = "helper invoked as a managed process by engine lifecycle tests"]
fn fake_engine_process() {
    let Ok(behavior) = std::env::var("CORRECTE_TEST_ENGINE_BEHAVIOR") else {
        return;
    };
    if behavior == "exit" {
        std::process::exit(1);
    }
    if behavior == "hang" {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let arguments: Vec<String> =
        serde_json::from_str(&std::env::var("CORRECTE_TEST_ENGINE_ARGUMENTS").unwrap()).unwrap();
    let argument = |flag| {
        arguments
            .iter()
            .position(|arg| arg == flag)
            .map(|index| arguments[index + 1].as_str())
    };
    let key = argument("--api-key-file").map(|path| {
        std::fs::read_to_string(path)
            .unwrap()
            .trim()
            .to_ascii_lowercase()
    });
    #[cfg(target_os = "linux")]
    let listener = std::os::unix::net::UnixListener::bind(argument("--host").unwrap()).unwrap();
    #[cfg(target_os = "windows")]
    let listener = std::net::TcpListener::bind((
        "127.0.0.1",
        argument("--port").unwrap().parse::<u16>().unwrap(),
    ))
    .unwrap();
    for stream in listener.incoming() {
        respond(stream.unwrap(), &behavior, key.as_deref());
    }
}

#[test]
#[ignore = "requires CORRECTE_TEST_ENGINE and CORRECTE_TEST_MODEL pointing to a packaged engine and GGUF"]
fn packaged_engine_corrects_with_both_modes() {
    let engine = PathBuf::from(std::env::var_os("CORRECTE_TEST_ENGINE").expect("engine path"));
    let model = PathBuf::from(std::env::var_os("CORRECTE_TEST_MODEL").expect("model path"));
    for mode in [EngineMode::Auto, EngineMode::Cpu] {
        let started = Instant::now();
        let worker = super::CorrectionWorker::start(
            model.clone(),
            engine.clone(),
            EngineTimeouts::default(),
            include_str!("../../src/correction/prompts/strict.en.md"),
            mode,
        )
        .unwrap();
        let mut session = crate::session::Session::default();
        session.open("She have a dog.".to_owned());
        worker
            .requests
            .send(WorkerRequest::Correct(session.start_correction().unwrap()))
            .unwrap();
        let reply = worker.replies.recv_timeout(Duration::from_secs(155));
        worker.shutdown().unwrap();
        assert_eq!(reply.unwrap().1.unwrap().trim(), "She has a dog.");
        println!(
            "packaged engine mode={mode:?} elapsed_s={:.3}",
            started.elapsed().as_secs_f64()
        );
    }
}

#[test]
fn preparation_reports_a_refused_request() {
    let (requests, queued) = mpsc::channel();
    drop(queued);

    assert!(matches!(
        PreparationReply::request(&requests),
        Err(PreparationError::RequestRejected)
    ));
}

#[test]
fn preparation_reports_disconnection_without_a_correction_request() {
    let (requests, queued) = mpsc::channel();
    let reply = PreparationReply::request(&requests).unwrap();
    assert!(reply.poll().is_none());

    let WorkerRequest::Prepare(response) = queued.recv().unwrap() else {
        panic!("expected a preparation request");
    };
    drop(response);

    assert!(matches!(
        reply.poll(),
        Some(Err(PreparationError::WorkerStopped))
    ));
}
