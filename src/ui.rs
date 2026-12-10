use std::{
    cell::RefCell,
    env,
    error::Error,
    io::ErrorKind,
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};

use i_slint_backend_winit::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};

use crate::{
    activation::ActivationListener,
    clipboard::Clipboard,
    config::{config_path, load_or_create},
    correction_worker::{CorrectionWorker, WorkerRequest},
    llama_server::CorrectionError,
    session::{Completion, RequestId, Session},
    shortcuts::ShortcutBindings,
    window_placement::{InitialPlacement, x11_window_id},
};

slint::include_modules!();

pub(crate) fn run(activation_listener: ActivationListener) -> Result<(), slint::PlatformError> {
    let started_at = Instant::now();
    let initial_placement = InitialPlacement::capture();
    let terminating = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&terminating))
        .map_err(|error| format!("Impossible de préparer l’arrêt de Correcte ({error})."))?;
    let editor = Editor::new()?;
    let clipboard = Rc::new(RefCell::new(Clipboard::default()));
    let session = Rc::new(RefCell::new(Session::default()));
    load_clipboard(&editor, &session, &clipboard);

    let xdg_config_home = env::var_os("XDG_CONFIG_HOME");
    let home = env::var_os("HOME");
    let config = config_path(
        xdg_config_home.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
    .and_then(|path| load_or_create(&path))
    .map_err(|error| {
        log::warn!("config_failed error={:?}", error.kind());
        match error.kind() {
            ErrorKind::InvalidData => "Le fichier config.toml est invalide.",
            _ => "Impossible de charger ou de créer config.toml.",
        }
    });
    if let Err(status) = config {
        editor.set_status(status.into());
    }
    let shortcuts = config.as_ref().map_or_else(
        |_| ShortcutBindings::default(),
        |config| {
            config.shortcuts.bindings().unwrap_or_else(|setting| {
                log::warn!("shortcut_config_invalid setting={setting}");
                editor.set_status(
                    format!("Raccourcis par défaut utilisés. Vérifie {setting} dans config.toml.")
                        .into(),
                );
                ShortcutBindings::default()
            })
        },
    );
    editor.set_correct_shortcut(shortcuts.correct);
    editor.set_copy_all_shortcut(shortcuts.copy_all);
    editor.set_close_shortcut(shortcuts.close);

    let worker = config
        .and_then(|config| {
            config
                .model_path
                .ok_or("Renseigne model_path dans config.toml puis relance Correcte.")
        })
        .map_err(str::to_owned)
        .and_then(|path| {
            CorrectionWorker::start(path).map_err(|error| {
                log::error!("correction_worker_start_failed error={:?}", error.kind());
                format!("Impossible de démarrer le traitement de correction ({error}).")
            })
        });
    let (worker, results, send_correction) = match worker {
        Ok((worker, results)) => {
            let sender = worker.requests.clone();
            (Some(worker), Some(results), Ok(sender))
        }
        Err(error) => (None, None, Err(error)),
    };

    connect_editing(&editor, &session);
    connect_initial_window_events(
        &editor,
        send_correction.as_ref().ok().cloned(),
        started_at,
        initial_placement,
    );
    connect_correction(&editor, &session, send_correction);
    connect_copy(&editor, &session, Rc::clone(&clipboard));
    connect_close(&editor, &session);

    let timer = Timer::default();
    let editor_ref = editor.as_weak();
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
                load_clipboard(&editor, &session, &clipboard);
                editor.invoke_focus_editor();
                if let Err(error) = activate_window(&editor) {
                    log::warn!("window_activation_failed error={error}");
                }
            }
            Ok(false) => {}
            Err(error) => log::warn!("activation_receive_failed error={:?}", error.kind()),
        }
        if let Some(results) = &results {
            match results.try_recv() {
                Ok((id, result)) => finish_correction(&editor, &session, id, result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let id = session.borrow().active_request();
                    if let Some(id) = id {
                        finish_correction(
                            &editor,
                            &session,
                            id,
                            Err(CorrectionError::WorkerStopped),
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
    if let Some(worker) = worker
        && worker.shutdown().is_err()
    {
        log::error!("correction_worker_panicked");
    }
    result
}

fn load_clipboard(editor: &Editor, session: &RefCell<Session>, clipboard: &RefCell<Clipboard>) {
    let (text, status) = match clipboard.borrow_mut().read_text() {
        Ok(Some(text)) if !text.is_empty() => (text, ""),
        Ok(_) => (String::new(), "Le presse-papiers ne contient pas de texte."),
        Err(_) => {
            log::warn!("clipboard_read_failed");
            (String::new(), "Impossible de lire le presse-papiers.")
        }
    };
    let mut session = session.borrow_mut();
    session.open(text);
    editor.set_editor_text(session.text().into());
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.set_status(status.into());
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
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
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
        editor.set_status("Correction locale en cours…".into());
        let id = correction.id;
        if requests.send(WorkerRequest::Correct(correction)).is_err() {
            finish_correction(&editor, &session, id, Err(CorrectionError::WorkerStopped));
        }
    });
}

fn finish_correction(
    editor: &Editor,
    session: &RefCell<Session>,
    id: RequestId,
    result: Result<String, CorrectionError>,
) {
    if matches!(result, Err(CorrectionError::WorkerStopped)) {
        log::error!("correction_failed request_id={id:?} error=worker_stopped");
    }
    let mut session = session.borrow_mut();
    let error = result.as_ref().err().map(correction_error_message);
    match session.complete_correction(id, result.map_err(|_| ())) {
        Some(Completion::Corrected) => {
            editor.set_editor_text(session.text().into());
            editor.set_status("Correction terminée.".into());
        }
        Some(Completion::Failed) => {
            editor.set_status(
                error
                    .unwrap_or_else(|| "La correction a échoué.".into())
                    .into(),
            );
        }
        None => return,
    }
    editor.set_correcting(false);
    editor.set_can_correct(session.can_start_correction());
    editor.invoke_focus_editor();
}

fn correction_error_message(error: &CorrectionError) -> String {
    match error {
        CorrectionError::InvalidModelPath => "model_path doit désigner un fichier GGUF local existant.",
        CorrectionError::SocketDirectory(error) => {
            return format!("Impossible de créer le répertoire du moteur local ({error}).");
        }
        CorrectionError::StartServer(error) if error.kind() == ErrorKind::NotFound => {
            "llama-server est introuvable dans le PATH."
        }
        CorrectionError::StartServer(error) => {
            return format!("Impossible de lancer llama-server ({error}).");
        }
        CorrectionError::MonitorServer(error) => {
            return format!("Impossible de vérifier l’état de llama-server ({error}).");
        }
        CorrectionError::ServerExited(status) => {
            return format!("llama-server s’est arrêté ({status}). Vérifie le fichier GGUF et les dépendances du moteur.");
        }
        CorrectionError::MissingCurl => "curl est introuvable dans le PATH.",
        CorrectionError::CurlIo(error) => {
            return format!("Erreur d’E/S de la correction locale ({error}).");
        }
        CorrectionError::StartupTimeout => "Le moteur local met trop de temps à démarrer.",
        CorrectionError::RequestTimeout => "La correction dépasse le délai autorisé.",
        CorrectionError::Http => "Le moteur local a refusé la correction.",
        CorrectionError::InvalidResponse => "Le moteur local a renvoyé une réponse invalide.",
        CorrectionError::IncompleteResponse => "Le moteur local a renvoyé un résultat incomplet.",
        CorrectionError::CurlExited(status) => {
            return format!("Impossible de communiquer avec le moteur local ({status}).");
        }
        CorrectionError::WorkerStopped => "Le traitement de correction s’est arrêté. Relance Correcte.",
        CorrectionError::Cancelled => "Correction annulée.",
    }.into()
}

fn connect_copy(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    clipboard: Rc<RefCell<Clipboard>>,
) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_copy_text(move || {
        if let Some(editor) = editor_ref.upgrade() {
            let status = if clipboard
                .borrow_mut()
                .write_text(session.borrow().text())
                .is_ok()
            {
                "Copié"
            } else {
                log::warn!("clipboard_write_failed");
                "Impossible de copier le texte."
            };
            editor.set_status(status.into());
        }
    });
}

fn connect_close(editor: &Editor, session: &Rc<RefCell<Session>>) {
    let window_session = Rc::clone(session);
    editor.window().on_close_requested(move || {
        window_session.borrow_mut().close();
        CloseRequestResponse::HideWindow
    });

    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_close_editor(move || {
        if let Some(editor) = editor_ref.upgrade() {
            match editor.hide() {
                Ok(()) => session.borrow_mut().close(),
                Err(_) => editor.set_status("Impossible de fermer la fenêtre.".into()),
            }
        }
    });
}
