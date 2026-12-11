mod clipboard;
mod editor;
mod error_messages;
mod model_setup;
mod shortcuts;
mod window;

use std::{
    cell::RefCell,
    env,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};

use i_slint_backend_winit::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::{
    activation::ActivationListener,
    config::Config,
    correction::{
        CorrectionError, CorrectionReply, CorrectionWorker, EngineTimeouts, WorkerRequest,
    },
    i18n::Localizer,
    model_download::{ModelDownload, default_model_path, downloaded_model_exists},
    session::Session,
};

use self::{
    clipboard::Clipboard,
    editor::{
        connect_close, connect_copy, connect_correction, connect_editing, finish_correction,
        load_clipboard,
    },
    shortcuts::ShortcutBindings,
    window::{InitialPlacement, activate_window},
};

slint::include_modules!();

struct Runtime {
    correction: Option<(CorrectionWorker, Receiver<CorrectionReply>)>,
    download: Option<ModelDownload>,
    engine_timeouts: EngineTimeouts,
    prompt: &'static str,
}

pub(crate) fn run(
    activation_listener: ActivationListener,
    started_at: Instant,
    config: io::Result<Config>,
    engine_timeouts: EngineTimeouts,
    localizer: Localizer,
    prompt: &'static str,
) -> Result<(), slint::PlatformError> {
    let initial_placement = InitialPlacement::capture();
    let terminating = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&terminating))
        .map_err(|error| localizer.with_arg("shutdown-setup-failed", "detail", error))?;
    let editor = Editor::new()?;
    let localizer = Rc::new(localizer);
    let clipboard = Rc::new(RefCell::new(Clipboard::default()));
    let session = Rc::new(RefCell::new(Session::default()));
    load_clipboard(&editor, &session, &clipboard, &localizer);

    let config = config.map_err(|error| {
        log::warn!("config_failed error={:?}", error.kind());
        localizer.text(match error.kind() {
            ErrorKind::InvalidData => "config-invalid",
            _ => "config-unavailable",
        })
    });
    if let Err(status) = &config {
        editor.set_status(status.as_str().into());
    }
    let shortcuts = config.as_ref().map_or_else(
        |_| ShortcutBindings::default(),
        |config| {
            ShortcutBindings::from_config(&config.shortcuts).unwrap_or_else(|setting| {
                log::warn!("shortcut_config_invalid setting={setting}");
                editor.set_status(
                    localizer
                        .with_arg("shortcuts-invalid", "setting", setting)
                        .into(),
                );
                ShortcutBindings::default()
            })
        },
    );
    editor.set_download_model_label(localizer.text("download-model").into());
    editor.set_editor_label(localizer.text("text-to-correct").into());
    editor.set_correct_label(
        localizer
            .with_arg("correct-button", "shortcut", &shortcuts.correct)
            .into(),
    );
    editor.set_copy_label(
        localizer
            .with_arg("copy-button", "shortcut", &shortcuts.copy_all)
            .into(),
    );
    editor.set_correct_shortcut(shortcuts.correct);
    editor.set_copy_all_shortcut(shortcuts.copy_all);
    editor.set_close_shortcut(shortcuts.close);

    let runtime = Rc::new(RefCell::new(Runtime {
        correction: None,
        download: None,
        engine_timeouts,
        prompt,
    }));
    let send_correction = match config {
        Err(status) => Err(status),
        Ok(config) => match config.model_path {
            Some(path) => start_correction_worker(&mut runtime.borrow_mut(), path, &localizer),
            None => {
                let data_home = env::var_os("XDG_DATA_HOME");
                let home = env::var_os("HOME");
                match default_model_path(
                    data_home.as_deref().map(Path::new),
                    home.as_deref().map(Path::new),
                ) {
                    Some(path) if downloaded_model_exists(&path) => {
                        start_correction_worker(&mut runtime.borrow_mut(), path, &localizer)
                    }
                    Some(path) => {
                        model_setup::connect_model_download(
                            &editor,
                            Rc::clone(&runtime),
                            path,
                            &localizer,
                        );
                        Err(localizer.text("model-required"))
                    }
                    None => Err(localizer.text("model-directory-missing")),
                }
            }
        },
    };

    connect_editing(&editor, &session);
    connect_initial_window_events(
        &editor,
        send_correction.as_ref().ok().cloned(),
        started_at,
        initial_placement,
    );
    connect_correction(&editor, &session, send_correction, &localizer);
    connect_copy(&editor, &session, Rc::clone(&clipboard), &localizer);
    connect_close(&editor, &session, &localizer);

    let timer = Timer::default();
    let editor_ref = editor.as_weak();
    let timer_runtime = Rc::clone(&runtime);
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        if terminating.load(Ordering::Relaxed) {
            let _ = slint::quit_event_loop();
            return;
        }
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        match activation_listener.activation_pending() {
            Ok(true) => {
                load_clipboard(&editor, &session, &clipboard, &localizer);
                editor.invoke_focus_editor();
                if let Err(error) = activate_window(editor.window()) {
                    log::warn!("window_activation_failed error={error}");
                }
            }
            Ok(false) => {}
            Err(error) => log::warn!("activation_receive_failed error={:?}", error.kind()),
        }
        let mut runtime = timer_runtime.borrow_mut();
        if let Some(path) = model_setup::poll_download(&editor, &mut runtime.download, &localizer) {
            let requests = start_correction_worker(&mut runtime, path, &localizer);
            match &requests {
                Ok(requests) => {
                    let _ = requests.send(WorkerRequest::Preload);
                    editor.set_status(localizer.text("model-ready").into());
                }
                Err(status) => editor.set_status(status.as_str().into()),
            }
            connect_correction(&editor, &session, requests, &localizer);
            editor.set_model_setup_required(false);
            editor.invoke_focus_editor();
        }
        if let Some((_, results)) = &runtime.correction {
            match results.try_recv() {
                Ok((id, result)) => finish_correction(&editor, &session, id, result, &localizer),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let id = session.borrow().active_request();
                    if let Some(id) = id {
                        finish_correction(
                            &editor,
                            &session,
                            id,
                            Err(CorrectionError::WorkerStopped),
                            &localizer,
                        );
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            }
        }
    });
    editor.invoke_focus_editor();
    let result = editor.run();
    drop(timer);
    let mut runtime = runtime.borrow_mut();
    if let Some(download) = runtime.download.take() {
        download.cancel();
    }
    if let Some((worker, _)) = runtime.correction.take()
        && worker.shutdown().is_err()
    {
        log::error!("correction_worker_panicked");
    }
    result
}

fn start_correction_worker(
    runtime: &mut Runtime,
    path: PathBuf,
    localizer: &Localizer,
) -> Result<Sender<WorkerRequest>, String> {
    let (worker, results) = CorrectionWorker::start(path, runtime.engine_timeouts, runtime.prompt)
        .map_err(|error| {
            log::error!("correction_worker_start_failed error={:?}", error.kind());
            localizer.with_arg("correction-worker-start-failed", "detail", error)
        })?;
    let requests = worker.requests.clone();
    runtime.correction = Some((worker, results));
    Ok(requests)
}

fn connect_initial_window_events(
    editor: &Editor,
    requests: Option<Sender<WorkerRequest>>,
    started_at: Instant,
    initial_placement: InitialPlacement,
) {
    let mut initial_placement = Some(initial_placement);
    let mut first_redraw = Some(requests);
    editor.window().on_winit_window_event(move |window, event| {
        // Winit reports the initial focus state when the X11 window is mapped.
        if matches!(event, WindowEvent::Focused(_))
            && let Some(placement) = initial_placement.take()
        {
            let _ = window.with_winit_window(|window| placement.center_window(window));
        }
        if matches!(event, WindowEvent::RedrawRequested)
            && let Some(requests) = first_redraw.take()
        {
            // Winit calls this hook before Slint draws.
            let _ = slint::invoke_from_event_loop(move || {
                log::info!("window_ready ui_ms={}", started_at.elapsed().as_millis());
                if let Some(requests) = requests {
                    let _ = requests.send(WorkerRequest::Preload);
                }
            });
        }
        EventResult::Propagate
    });
}
