use std::{
    cell::RefCell,
    env,
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{self, TryRecvError},
    thread,
    time::Duration,
};

use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};

use crate::{
    clipboard::Clipboard,
    config::{config_path, load_or_create},
    llama_server::{self, CorrectionError, LlamaServer},
    session::{Completion, RequestId, Session},
};

slint::include_modules!();

pub(crate) fn run() -> Result<(), slint::PlatformError> {
    let editor = Editor::new()?;
    let mut clipboard = Clipboard::default();
    let mut session = Session::default();

    let text = match clipboard.read_text() {
        Ok(Some(text)) if !text.is_empty() => text,
        Ok(_) => {
            editor.set_status("Le presse-papiers ne contient pas de texte.".into());
            String::new()
        }
        Err(_) => {
            editor.set_status("Impossible de lire le presse-papiers.".into());
            String::new()
        }
    };
    session.open(text);
    editor.set_editor_text(session.text().into());

    let xdg_config_home = env::var_os("XDG_CONFIG_HOME");
    let home = env::var_os("HOME");
    let config = config_path(
        xdg_config_home.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
    .and_then(|path| load_or_create(&path))
    .map(|config| config.model_path)
    .map_err(|error| match error.kind() {
        ErrorKind::InvalidData => "Le fichier config.toml est invalide.",
        _ => "Impossible de charger ou de créer config.toml.",
    });
    if let Err(status) = config {
        editor.set_status(status.into());
    }

    let session = Rc::new(RefCell::new(session));
    let server = Rc::new(RefCell::new(None));
    let correction_timer = Rc::new(Timer::default());
    connect_editing(&editor, &session);
    connect_correction(&editor, &session, &server, &correction_timer, config);
    connect_copy(&editor, &session, clipboard);
    connect_close(&editor, &session);
    editor.invoke_focus_editor();
    let result = editor.run();
    correction_timer.stop();
    server.borrow_mut().take();
    result
}

fn connect_editing(editor: &Editor, session: &Rc<RefCell<Session>>) {
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_edit_text(move |text| {
        session.borrow_mut().edit(text.into());
        if let Some(editor) = editor_ref.upgrade() {
            editor.set_status("".into());
        }
    });
}

fn connect_correction(
    editor: &Editor,
    session: &Rc<RefCell<Session>>,
    server: &Rc<RefCell<Option<LlamaServer>>>,
    timer: &Rc<Timer>,
    model_path: Result<Option<PathBuf>, &'static str>,
) {
    let session = Rc::clone(session);
    let server = Rc::clone(server);
    let timer = Rc::clone(timer);
    let editor_ref = editor.as_weak();
    editor.on_correct_text(move || {
        let Some(editor) = editor_ref.upgrade() else {
            return;
        };
        let model_path = match &model_path {
            Ok(Some(path)) => path,
            Ok(None) => {
                editor.set_status(
                    "Renseigne model_path dans config.toml puis relance Correcte.".into(),
                );
                return;
            }
            Err(status) => {
                editor.set_status((*status).into());
                return;
            }
        };
        let Some(correction) = session.borrow_mut().start_correction() else {
            return;
        };

        editor.set_correcting(true);
        editor.set_status("Correction locale en cours…".into());

        let socket = {
            let mut server = server.borrow_mut();
            if server.as_mut().is_some_and(|server| !server.is_running()) {
                server.take();
            }
            if server.is_none() {
                match LlamaServer::start(model_path) {
                    Ok(started) => *server = Some(started),
                    Err(error) => {
                        finish_correction(&editor, &session, correction.id, Err(error));
                        return;
                    }
                }
            }
            server.as_ref().expect("server started").socket()
        };

        let (sender, receiver) = mpsc::channel();
        let id = correction.id;
        if thread::Builder::new()
            .spawn(move || {
                let _ = sender.send(llama_server::correct(&socket, &correction.text));
            })
            .is_err()
        {
            server.borrow_mut().take();
            finish_correction(&editor, &session, id, Err(CorrectionError::Transport));
            return;
        }

        let session = Rc::clone(&session);
        let server = Rc::clone(&server);
        let timer_ref = Rc::downgrade(&timer);
        let editor_ref = editor.as_weak();
        timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => Err(CorrectionError::Transport),
                Err(TryRecvError::Empty) => {
                    if server
                        .borrow_mut()
                        .as_mut()
                        .is_some_and(LlamaServer::is_running)
                    {
                        return;
                    }
                    Err(CorrectionError::Server)
                }
            };
            if let Some(timer) = timer_ref.upgrade() {
                timer.stop();
            }
            if result.is_err() {
                server.borrow_mut().take();
            }
            if let Some(editor) = editor_ref.upgrade() {
                finish_correction(&editor, &session, id, result);
            }
        });
    });
}

fn finish_correction(
    editor: &Editor,
    session: &RefCell<Session>,
    id: RequestId,
    result: Result<String, CorrectionError>,
) {
    let mut session = session.borrow_mut();
    let error = result.as_ref().err().map(correction_error_message);
    match session.complete_correction(id, result.map_err(|_| ())) {
        Some(Completion::Corrected) => {
            editor.set_editor_text(session.text().into());
            editor.set_status("Correction terminée.".into());
        }
        Some(Completion::Failed) => {
            editor.set_status(error.unwrap_or("La correction a échoué.").into());
        }
        None => return,
    }
    editor.set_correcting(false);
    editor.invoke_focus_editor();
}

fn correction_error_message(error: &CorrectionError) -> &'static str {
    match error {
        CorrectionError::InvalidModelPath => {
            "model_path doit désigner un fichier GGUF local existant."
        }
        CorrectionError::MissingServer => "llama-server est introuvable dans le PATH.",
        CorrectionError::MissingCurl => "curl est introuvable dans le PATH.",
        CorrectionError::Server => "Le moteur local n’a pas pu démarrer ou s’est arrêté.",
        CorrectionError::StartupTimeout => "Le moteur local met trop de temps à démarrer.",
        CorrectionError::RequestTimeout => "La correction dépasse le délai autorisé.",
        CorrectionError::Http => "Le moteur local a refusé la correction.",
        CorrectionError::InvalidResponse => "Le moteur local a renvoyé une réponse invalide.",
        CorrectionError::IncompleteResponse => "Le moteur local a renvoyé un résultat incomplet.",
        CorrectionError::Transport => "Impossible de communiquer avec le moteur local.",
    }
}

fn connect_copy(editor: &Editor, session: &Rc<RefCell<Session>>, clipboard: Clipboard) {
    let clipboard = RefCell::new(clipboard);
    let session = Rc::clone(session);
    let editor_ref = editor.as_weak();
    editor.on_copy_text(move || {
        if let Some(editor) = editor_ref.upgrade() {
            let status = match clipboard.borrow_mut().write_text(session.borrow().text()) {
                Ok(()) => "Copié",
                Err(_) => "Impossible de copier le texte.",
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
