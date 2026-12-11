mod messages;

use std::{
    cell::RefCell,
    env,
    error::Error,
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
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};

use crate::{
    activation::ActivationListener,
    clipboard::Clipboard,
    config::{Config, EngineTimeouts},
    correction_worker::{CorrectionReply, CorrectionWorker, WorkerRequest},
    i18n::Localizer,
    llama_server::CorrectionError,
    model_download::{ModelDownload, default_model_path, downloaded_model_exists},
    session::{Completion, RequestId, Session},
    shortcuts::ShortcutBindings,
    window_placement::{InitialPlacement, x11_window_id},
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
            config.shortcuts.bindings().unwrap_or_else(|setting| {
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
                        connect_model_download(&editor, Rc::clone(&runtime), path, &localizer);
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
                if let Err(error) = activate_window(&editor) {
                    log::warn!("window_activation_failed error={error}");
                }
            }
            Ok(false) => {}
            Err(error) => log::warn!("activation_receive_failed error={:?}", error.kind()),
        }
        let mut runtime = timer_runtime.borrow_mut();
        update_model_download(&editor, &session, &mut runtime, &localizer);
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

fn connect_model_download(
    editor: &Editor,
    runtime: Rc<RefCell<Runtime>>,
    destination: PathBuf,
    localizer: &Rc<Localizer>,
) {
    editor.set_model_setup_required(true);
    editor.set_model_status(localizer.text("model-download-invitation").into());
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_download_model(move || {
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        let mut runtime = runtime.borrow_mut();
        if runtime.download.is_some() {
            return;
        }
        match ModelDownload::start(destination.clone()) {
            Ok(download) => {
                runtime.download = Some(download);
                log::info!("model_download_started");
                editor.set_download_progress(0.0);
                editor.set_downloading_model(true);
                editor.set_model_status(localizer.text("model-downloading").into());
            }
            Err(error) => {
                log::warn!(
                    "model_download_failed error=worker_start kind={:?}",
                    error.kind()
                );
                editor.set_model_status(localizer.text("model-download-start-failed").into());
            }
        }
    });
}

fn update_model_download(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    runtime: &mut Runtime,
    localizer: &Rc<Localizer>,
) {
    let Some(download) = &runtime.download else {
        return;
    };
    let progress = download.progress();
    if editor.get_download_progress() < 1.0 && progress >= 1.0 {
        editor.set_model_status(localizer.text("model-verifying").into());
    }
    editor.set_download_progress(progress);
    if !download.is_finished() {
        return;
    }
    let Some(download) = runtime.download.take() else {
        return;
    };
    editor.set_downloading_model(false);
    match download.finish() {
        Ok(path) => {
            log::info!("model_download_completed");
            let requests = start_correction_worker(runtime, path, localizer);
            match &requests {
                Ok(requests) => {
                    let _ = requests.send(WorkerRequest::Preload);
                    editor.set_status(localizer.text("model-ready").into());
                }
                Err(status) => editor.set_status(status.as_str().into()),
            }
            connect_correction(editor, session, requests, localizer);
            editor.set_model_setup_required(false);
            editor.invoke_focus_editor();
        }
        Err(error) => {
            log::warn!("model_download_failed error={}", error.category());
            editor.set_model_status(messages::download_error(error, localizer).into());
        }
    }
}

fn load_clipboard(
    editor: &Editor,
    session: &RefCell<Session>,
    clipboard: &RefCell<Clipboard>,
    localizer: &Localizer,
) {
    let (text, status) = match clipboard.borrow_mut().read_text() {
        Ok(Some(text)) if !text.is_empty() => (text, None),
        Ok(_) => (String::new(), Some("clipboard-empty")),
        Err(_) => {
            log::warn!("clipboard_read_failed");
            (String::new(), Some("clipboard-read-failed"))
        }
    };
    let mut session = session.borrow_mut();
    session.open(text);
    editor.set_editor_text(session.text().into());
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.set_status(
        status
            .map(|message| localizer.text(message).into())
            .unwrap_or_default(),
    );
}

fn activate_window(editor: &Editor) -> Result<(), Box<dyn Error>> {
    let window = editor
        .window()
        .with_winit_window(x11_window_id)
        .flatten()
        .ok_or("Fenêtre X11 indisponible.")?;
    let (connection, _) = x11rb::connect(None)?;
    let root = connection.get_geometry(window)?.reply()?.root;
    let atom = connection
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
        .reply()?
        .atom;
    // EWMH source 2 identifies activation requested directly by the user.
    let event = ClientMessageEvent::new(32, window, atom, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
    connection
        .send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT,
            event,
        )?
        .check()?;
    Ok(())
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

fn connect_editing(editor: &Editor, session: &Rc<RefCell<Session>>) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_edit_text(move |text| {
        session.borrow_mut().edit(text.into());
        if let Some(editor) = editor_ref.upgrade() {
            editor.set_can_correct(session.borrow().can_start_correction());
            editor.set_status("".into());
        }
    });
}

fn connect_correction(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    requests: Result<Sender<WorkerRequest>, String>,
    localizer: &Rc<Localizer>,
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_correct_text(move || {
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        let requests = match &requests {
            Ok(requests) => requests,
            Err(status) => {
                editor.set_status(status.as_str().into());
                return;
            }
        };
        let Some(correction) = session.borrow_mut().start_correction() else {
            return;
        };

        editor.set_can_correct(false);
        editor.set_correcting(true);
        editor.set_status(localizer.text("correction-in-progress").into());
        let id = correction.id;
        if requests.send(WorkerRequest::Correct(correction)).is_err() {
            finish_correction(
                &editor,
                &session,
                id,
                Err(CorrectionError::WorkerStopped),
                &localizer,
            );
        }
    });
}

fn finish_correction(
    editor: &Editor,
    session: &RefCell<Session>,
    id: RequestId,
    result: Result<String, CorrectionError>,
    localizer: &Localizer,
) {
    if matches!(result, Err(CorrectionError::WorkerStopped)) {
        log::error!("correction_failed request_id={id:?} error=worker_stopped");
    }
    let mut session = session.borrow_mut();
    let error = result
        .as_ref()
        .err()
        .map(|error| messages::correction_error(error, localizer));
    match session.complete_correction(id, result.map_err(|_| ())) {
        Some(Completion::Corrected) => {
            editor.set_editor_text(session.text().into());
            editor.set_status(localizer.text("correction-completed").into());
        }
        Some(Completion::Failed) => {
            editor.set_status(
                error
                    .unwrap_or_else(|| localizer.text("correction-failed"))
                    .into(),
            );
        }
        None => return,
    }
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.invoke_focus_editor();
}

fn connect_copy(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    clipboard: Rc<RefCell<Clipboard>>,
    localizer: &Rc<Localizer>,
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_copy_text(move || {
        if let Some(editor) = editor_ref.upgrade() {
            let status = if clipboard
                .borrow_mut()
                .write_text(session.borrow().text())
                .is_ok()
            {
                "clipboard-copied"
            } else {
                log::warn!("clipboard_write_failed");
                "clipboard-write-failed"
            };
            editor.set_status(localizer.text(status).into());
        }
    });
}

fn connect_close(editor: &Editor, session: &Rc<RefCell<Session>>, localizer: &Rc<Localizer>) {
    let window_session = Rc::clone(session);
    editor.window().on_close_requested(move || {
        window_session.borrow_mut().close();
        CloseRequestResponse::HideWindow
    });

    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    let localizer = Rc::clone(localizer);
    editor.on_close_editor(move || {
        if let Some(editor) = editor_ref.upgrade() {
            match editor.hide() {
                Ok(()) => session.borrow_mut().close(),
                Err(_) => editor.set_status(localizer.text("window-close-failed").into()),
            }
        }
    });
}
