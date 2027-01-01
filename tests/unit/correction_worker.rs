use std::sync::mpsc;

use super::{CorrectionWorker, PreparationError, PreparationReply, WorkerRequest, WorkerState};

use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

use crate::correction::{
    CorrectionError, EngineMode, EngineTimeouts,
    llama_server::LlamaServer,
    prompt_cache::{PromptCacheLaunch, SLOT_FILENAME},
    transport::Connection,
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn fake_engine(behavior: &str, paths: &mut Vec<PathBuf>) -> LlamaServer {
    spawn_fake_engine(behavior, paths, None)
}

fn spawn_fake_engine(
    behavior: &str,
    paths: &mut Vec<PathBuf>,
    cache_control: Option<(&Path, Option<PromptCacheLaunch>)>,
) -> LlamaServer {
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
    if let Some((control, cache)) = cache_control {
        command.env("CORRECTE_TEST_CACHE_CONTROL", control);
        if let Some(cache) = &cache {
            command.env(
                "CORRECTE_TEST_SLOT",
                cache.staging_directory().join(SLOT_FILENAME),
            );
        }
        LlamaServer::spawn_with_cache(&mut command, connection, cache).unwrap()
    } else {
        LlamaServer::spawn(&mut command, connection).unwrap()
    }
}

const CACHE_TEST_PROMPT: &str = "Correct the text.";

fn cache_fixture() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let control = directory.path();
    std::fs::write(control.join("model.gguf"), "synthetic model").unwrap();
    std::fs::write(control.join("engine"), "synthetic engine").unwrap();
    std::thread::sleep(Duration::from_millis(110));
    directory
}

const CACHE_TEST_TIMEOUTS: EngineTimeouts = EngineTimeouts {
    startup: TIMEOUT,
    request: TIMEOUT,
};

fn start_cache_worker(control: &Path) -> CorrectionWorker {
    start_cache_worker_with(control, EngineMode::Cpu, CACHE_TEST_TIMEOUTS)
}

fn start_cache_worker_with(
    control: &Path,
    mode: EngineMode,
    timeouts: EngineTimeouts,
) -> CorrectionWorker {
    let (requests, queued) = mpsc::channel();
    let (replies, results) = mpsc::channel();
    let state = Arc::new(WorkerState::default());
    let thread_state = Arc::clone(&state);
    let control = control.to_owned();
    let thread = std::thread::spawn(move || {
        super::run(
            mode,
            &mut |mode, persistence| {
                let mut attempts = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(control.join("attempts"))
                    .unwrap();
                writeln!(attempts, "{mode:?} {persistence}").unwrap();
                let cache = persistence.then(|| {
                    PromptCacheLaunch::snapshot(
                        &control.join("model.gguf"),
                        &control.join("engine"),
                        mode,
                    )
                    .unwrap()
                });
                let mut server = spawn_fake_engine(
                    if mode == EngineMode::Auto
                        && (control.join("fail-auto").exists()
                            || !persistence && control.join("fail-auto-without-cache").exists())
                    {
                        "exit"
                    } else if persistence && control.join("reject-cache").exists() {
                        "reject-cache"
                    } else {
                        "ready"
                    },
                    &mut Vec::new(),
                    Some((&control, cache)),
                );
                let root_control = control.clone();
                server.resolve_cache_root = Some(Box::new(move || cache_root(&root_control)));
                Ok(server)
            },
            timeouts,
            CACHE_TEST_PROMPT,
            &queued,
            &replies,
            &thread_state,
        );
    });
    CorrectionWorker {
        requests,
        replies: results,
        state,
        thread,
    }
}

fn cache_root(control: &Path) -> PathBuf {
    if control.join("block-cache-open").exists() {
        std::fs::write(control.join("opening-cache"), "").unwrap();
        wait_for(
            || control.join("release").exists(),
            "cache initialization barrier not released",
        );
    }
    control.join("cache")
}

#[test]
fn cache_failure_does_not_disable_correction() {
    let directory = cache_fixture();
    let control = directory.path();
    std::fs::write(control.join("reject-cache"), "").unwrap();
    let worker = start_cache_worker(control);
    let ready = worker.request_preparation().unwrap();

    ready.0.recv_timeout(TIMEOUT).unwrap().unwrap();
    wait_for(
        || !worker.is_preparing(),
        "cache retry must release correction",
    );
    assert!(read_cache_trace(control).is_empty());

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    let attempts: Vec<_> = read_attempts(control)
        .lines()
        .map(|line| line.ends_with(" true"))
        .collect();
    let real_requests = read_cache_trace(control)
        .lines()
        .filter(|&line| line == "correct")
        .count();
    assert_eq!(attempts, [true, false]);
    assert_eq!(real_requests, 1);
    assert!(!worker.is_preparing());
    worker.shutdown().unwrap();
}

fn read_attempts(control: &Path) -> String {
    std::fs::read_to_string(control.join("attempts")).unwrap()
}

fn write_test_cache(control: &Path) {
    std::fs::write(control.join("release"), "").unwrap();
    let worker = start_cache_worker(control);
    worker.preload();
    wait_for(|| !worker.is_preparing(), "cache creation must finish");
    assert_eq!(read_cache_trace(control), "warmup\nsave\n");
    worker.shutdown().unwrap();
    for file in ["trace", "attempts"] {
        std::fs::remove_file(control.join(file)).unwrap();
    }
}

#[test]
fn partial_restore_restarts_before_correction() {
    let directory = cache_fixture();
    let control = directory.path();
    write_test_cache(control);
    std::fs::write(control.join("partial-restore"), "").unwrap();
    let worker = start_cache_worker(control);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "restore failure must release correction",
    );
    assert_eq!(read_cache_trace(control), "restore\n");

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_attempts(control), "Cpu true\nCpu false\n");
    assert_eq!(read_cache_trace(control), "restore\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn write_refusal_keeps_the_healthy_engine() {
    let directory = cache_fixture();
    let control = directory.path();
    std::fs::write(control.join("release"), "").unwrap();
    std::fs::write(control.join("deny-slot-write"), "").unwrap();
    let worker = start_cache_worker(control);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "write refusal must release correction",
    );

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_attempts(control), "Cpu true\n");
    assert_eq!(read_cache_trace(control), "warmup\nsave\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn unavailable_slots_keep_the_healthy_engine() {
    let directory = cache_fixture();
    let control = directory.path();
    write_test_cache(control);
    std::fs::write(control.join("no-slots"), "").unwrap();
    let worker = start_cache_worker(control);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "unsupported restore must release correction",
    );

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_attempts(control), "Cpu true\n");
    assert_eq!(read_cache_trace(control), "restore\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn shutdown_cancels_restore_without_relaunching() {
    let directory = cache_fixture();
    let control = directory.path();
    write_test_cache(control);
    std::fs::write(control.join("block-restore"), "").unwrap();
    let worker = start_cache_worker(control);
    let ready = worker.request_preparation().unwrap();
    ready.0.recv_timeout(TIMEOUT).unwrap().unwrap();
    wait_for(
        || read_cache_trace(control) == "restore\n",
        "restore must be pending",
    );
    assert!(worker.is_preparing());

    let started = Instant::now();
    worker.shutdown().unwrap();
    assert!(started.elapsed() < TIMEOUT / 2);
    assert_eq!(read_attempts(control), "Cpu true\n");
    assert_eq!(read_cache_trace(control), "restore\n");
}

#[test]
fn restore_timeout_can_recover_within_remaining_startup_budget() {
    let directory = cache_fixture();
    let control = directory.path();
    write_test_cache(control);
    std::fs::write(control.join("block-restore"), "").unwrap();
    let worker = start_cache_worker_with(
        control,
        EngineMode::Cpu,
        EngineTimeouts {
            startup: TIMEOUT,
            request: Duration::from_millis(250),
        },
    );
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "restore timeout must release correction",
    );
    assert_eq!(read_attempts(control), "Cpu true\nCpu false\n");
    assert_eq!(read_cache_trace(control), "restore\n");

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_cache_trace(control), "restore\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn rejected_cache_option_stays_disabled_during_cpu_fallback() {
    let directory = cache_fixture();
    let control = directory.path();
    for file in ["reject-cache", "fail-auto-without-cache"] {
        std::fs::write(control.join(file), "").unwrap();
    }
    let worker = start_cache_worker_with(control, EngineMode::Auto, CACHE_TEST_TIMEOUTS);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "CPU fallback must release correction",
    );

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_attempts(control), "Auto true\nAuto false\nCpu false\n");
    assert_eq!(read_cache_trace(control), "correct\n");
    worker.shutdown().unwrap();
}

#[test]
fn cpu_fallback_after_unhealthy_cache_starts_without_persistence() {
    let directory = cache_fixture();
    let control = directory.path();
    // Withhold the warmup release until the request times out.
    std::fs::write(control.join("fail-auto-without-cache"), "").unwrap();
    let worker = start_cache_worker_with(
        control,
        EngineMode::Auto,
        EngineTimeouts {
            startup: TIMEOUT,
            request: Duration::from_millis(250),
        },
    );
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "CPU fallback must release correction",
    );
    assert_eq!(read_attempts(control), "Auto true\nAuto false\nCpu false\n");
    assert_eq!(read_cache_trace(control), "warmup\n");

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_cache_trace(control), "warmup\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn unrelated_auto_startup_failure_uses_cpu_cache_identity() {
    let directory = cache_fixture();
    let control = directory.path();
    write_test_cache(control);
    std::fs::write(control.join("fail-auto"), "").unwrap();
    let worker = start_cache_worker_with(control, EngineMode::Auto, CACHE_TEST_TIMEOUTS);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "CPU restore must release correction",
    );

    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_attempts(control), "Auto true\nCpu true\n");
    assert_eq!(read_cache_trace(control), "restore\ncorrect\n");
    worker.shutdown().unwrap();
}

#[test]
fn engine_readiness_precedes_persistent_cache_initialization() {
    let directory = cache_fixture();
    let control = directory.path();
    std::fs::write(control.join("block-cache-open"), "").unwrap();
    let worker = start_cache_worker(control);
    let ready = worker.request_preparation().unwrap();

    wait_for(
        || control.join("opening-cache").exists(),
        "cache initialization must start",
    );
    let ready_before_cache = ready.poll();
    let pending = worker.is_preparing();
    std::fs::write(control.join("release"), "").unwrap();
    worker.shutdown().unwrap();

    assert!(matches!(ready_before_cache, Some(Ok(()))));
    assert!(pending);
}

fn wait_for(mut condition: impl FnMut() -> bool, message: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "{message}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read_cache_trace(control: &Path) -> String {
    std::fs::read_to_string(control.join("trace")).unwrap_or_default()
}

fn correct(worker: &CorrectionWorker, session: &mut crate::session::Session) -> String {
    worker
        .requests
        .send(WorkerRequest::Correct(session.start_correction().unwrap()))
        .unwrap();
    worker.replies.recv_timeout(TIMEOUT).unwrap().1.unwrap()
}

#[test]
fn cache_is_sealed_before_user_input() {
    let directory = cache_fixture();
    let control = directory.path();
    let worker = start_cache_worker(control);
    let ready = worker.request_preparation().unwrap();

    ready
        .0
        .recv_timeout(TIMEOUT)
        .expect("engine readiness must precede warmup completion")
        .unwrap();
    wait_for(
        || read_cache_trace(control) == "warmup\n",
        "missing synthetic warmup",
    );
    let pending_before_release = worker.is_preparing();
    let mut session = crate::session::Session::default();
    session.open(String::new());
    session.edit("Draft".to_owned());
    session.edit("She have a dog.".to_owned());

    std::fs::write(control.join("release"), "").unwrap();
    wait_for(|| !worker.is_preparing(), "cache readiness not published");
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    session.open("He have a cat.".to_owned());
    assert_eq!(correct(&worker, &mut session), "He has a cat.");

    let trace = read_cache_trace(control);
    let events: Vec<_> = trace.lines().collect();
    assert!(pending_before_release);
    assert_eq!(events, ["warmup", "save", "correct", "correct"]);
    assert!(!worker.is_preparing());
    worker.shutdown().unwrap();
}

#[test]
fn later_instance_restores_the_published_cache() {
    let directory = cache_fixture();
    let control = directory.path();
    let mut session = crate::session::Session::default();
    let writer = start_cache_worker(control);
    // The correction path must also prepare a newly started engine.
    session.open("She have a dog.".to_owned());
    writer
        .requests
        .send(WorkerRequest::Correct(session.start_correction().unwrap()))
        .unwrap();
    wait_for(
        || read_cache_trace(control) == "warmup\n",
        "the first correction must prepare its engine",
    );
    assert!(writer.is_preparing());
    std::fs::write(control.join("release"), "").unwrap();
    assert_eq!(
        writer.replies.recv_timeout(TIMEOUT).unwrap().1.unwrap(),
        "She has a dog."
    );
    assert_eq!(read_cache_trace(control), "warmup\nsave\ncorrect\n");
    writer.shutdown().unwrap();
    std::fs::remove_file(control.join("trace")).unwrap();

    let reader = start_cache_worker(control);
    reader.preload();
    wait_for(
        || !reader.is_preparing(),
        "restore must make correction available",
    );
    session.open("He have a cat.".to_owned());
    assert_eq!(correct(&reader, &mut session), "He has a cat.");
    assert_eq!(read_cache_trace(control), "restore\ncorrect\n");
    reader.shutdown().unwrap();
}

#[test]
fn shutdown_cancels_warmup_and_leaves_other_workers_pending() {
    let abandoned = cache_fixture();
    let active = cache_fixture();
    let old_worker = start_cache_worker(abandoned.path());
    let current_worker = start_cache_worker(active.path());
    old_worker.preload();
    current_worker.preload();
    for control in [abandoned.path(), active.path()] {
        wait_for(
            || read_cache_trace(control) == "warmup\n",
            "warmup must be pending",
        );
    }

    let started = Instant::now();
    old_worker.shutdown().unwrap();
    assert!(started.elapsed() < TIMEOUT / 2);
    assert_eq!(read_cache_trace(abandoned.path()), "warmup\n");
    assert!(current_worker.is_preparing());
    current_worker.shutdown().unwrap();
}

#[test]
fn warmup_failure_unblocks_a_healthy_engine_without_saving() {
    let directory = cache_fixture();
    let control = directory.path();
    std::fs::write(control.join("fail-warmup"), "").unwrap();
    let worker = start_cache_worker(control);
    worker.preload();
    wait_for(
        || !worker.is_preparing(),
        "failed warmup must release correction",
    );
    let mut session = crate::session::Session::default();
    session.open("She have a dog.".to_owned());
    assert_eq!(correct(&worker, &mut session), "She has a dog.");
    assert_eq!(read_cache_trace(control), "warmup\ncorrect\n");
    worker.shutdown().unwrap();
}

fn prepare_engine<'a>(
    server: &'a mut Option<LlamaServer>,
    mode: &mut EngineMode,
    start: &mut impl FnMut(EngineMode) -> Result<LlamaServer, CorrectionError>,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<&'a mut LlamaServer, CorrectionError> {
    super::prepare_engine(
        server,
        mode,
        &mut |mode, _| start(mode),
        EngineTimeouts {
            startup: timeout,
            request: timeout,
        },
        CACHE_TEST_PROMPT,
        cancelled,
        &mut None,
    )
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
        prepare_engine(&mut server, &mut mode, &mut start, timeout, &cancelled).unwrap();
        prepare_engine(&mut server, &mut mode, &mut start, timeout, &cancelled).unwrap();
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
    prepare_engine(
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
    let result = prepare_engine(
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
    prepare_engine(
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
    let result = prepare_engine(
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
        let result = prepare_engine(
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
        &mut |mode, _| {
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
        &WorkerState::default(),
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
    } else if let Some(control) = std::env::var_os("CORRECTE_TEST_CACHE_CONTROL").map(PathBuf::from)
    {
        let mut trace = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(control.join("trace"))
            .unwrap();
        if headers.starts_with("post /slots/0?action=save ") {
            writeln!(trace, "save").unwrap();
            if control.join("deny-slot-write").exists() {
                ("500 Internal Server Error", "{}")
            } else {
                std::fs::write(
                    std::env::var_os("CORRECTE_TEST_SLOT").unwrap(),
                    "synthetic slot",
                )
                .unwrap();
                ("200 OK", r#"{"id_slot":0,"n_saved":5}"#)
            }
        } else if headers.starts_with("post /slots/0?action=restore ") {
            writeln!(trace, "restore").unwrap();
            assert_eq!(
                std::fs::read_to_string(std::env::var_os("CORRECTE_TEST_SLOT").unwrap()).unwrap(),
                "synthetic slot"
            );
            if control.join("block-restore").exists() {
                std::thread::sleep(Duration::from_secs(30));
            }
            if control.join("no-slots").exists() {
                ("501 Not Implemented", "{}")
            } else if control.join("partial-restore").exists() {
                ("500 Internal Server Error", "{}")
            } else {
                ("200 OK", r#"{"id_slot":0,"n_restored":5}"#)
            }
        } else {
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let text = request["messages"][1]["content"].as_str().unwrap();
            if request["max_tokens"] == 1 {
                assert_eq!(text, ".");
                writeln!(trace, "warmup").unwrap();
                if control.join("fail-warmup").exists() {
                    ("500 Internal Server Error", "{}")
                } else {
                    wait_for(
                        || control.join("release").exists(),
                        "warmup barrier not released",
                    );
                    (
                        "200 OK",
                        r#"{"choices":[{"finish_reason":"length","message":{"content":""}}]}"#,
                    )
                }
            } else {
                writeln!(trace, "correct").unwrap();
                let response = match text {
                    "She have a dog." => {
                        r#"{"choices":[{"finish_reason":"stop","message":{"content":"She has a dog."}}]}"#
                    }
                    "He have a cat." => {
                        r#"{"choices":[{"finish_reason":"stop","message":{"content":"He has a cat."}}]}"#
                    }
                    _ => panic!("unexpected correction input"),
                };
                ("200 OK", response)
            }
        }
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
    if behavior == "reject-cache" {
        writeln!(
            std::io::stderr(),
            "error: invalid argument: --slot-save-path"
        )
        .unwrap();
        std::process::exit(1);
    }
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
