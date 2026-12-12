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
    path::Path,
    process::Command,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread,
    time::{Duration, Instant},
};

use i_slint_backend_winit::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::{
    activation::ActivationListener,
    config::{Config, Theme},
    correction::{
        CorrectionError, CorrectionWorker, EngineTimeouts, WorkerRequest, valid_model_path,
    },
    i18n::Localizer,
    model_download::{default_model_path, downloaded_model_exists},
    session::Session,
};

use self::{
    clipboard::Clipboard,
    editor::{
        connect_close, connect_copy, connect_correction, connect_editing, load_clipboard,
        poll_correction,
    },
    model_setup::ModelSetup,
    shortcuts::ShortcutBindings,
    window::{InitialPlacement, activate_window},
};

slint::include_modules!();

enum Runtime {
    Unavailable,
    Setup(ModelSetup),
    Ready(CorrectionWorker),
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
    match config
        .as_ref()
        .map_or_else(|_| Theme::default(), Config::theme)
    {
        Theme::System => (),
        Theme::Light => editor.invoke_force_light_theme(),
        Theme::Dark => editor.invoke_force_dark_theme(),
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
    editor::set_window_labels(&editor, &localizer, shortcuts);

    let startup = start_runtime(config, &editor, engine_timeouts, prompt, &localizer);
    let open_error = startup.as_ref().err().cloned();
    let preload = match &startup {
        Ok(Runtime::Ready(worker)) => {
            connect_correction(&editor, &session, Ok(worker.requests.clone()), &localizer);
            Some(worker.requests.clone())
        }
        Err(status) => {
            editor.set_status(status.as_str().into());
            connect_correction(&editor, &session, Err(status.clone()), &localizer);
            None
        }
        Ok(_) => None,
    };
    let runtime = Rc::new(RefCell::new(startup.unwrap_or(Runtime::Unavailable)));
    {
        let runtime = Rc::clone(&runtime);
        let editor_ref = editor.as_weak();
        let localizer = Rc::clone(&localizer);
        editor.on_start_model_setup(move || {
            if let Some(editor) = editor_ref.upgrade()
                && let Runtime::Setup(setup) = &mut *runtime.borrow_mut()
            {
                setup.start_attempt(&editor, engine_timeouts, prompt, &localizer);
            }
        });
    }

    connect_editing(&editor, &session, &localizer);
    connect_initial_window_events(&editor, preload, started_at, initial_placement);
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
                if let Some(status) = &open_error {
                    editor.set_status(status.as_str().into());
                }
                editor.invoke_focus_editor();
                if let Err(error) = activate_window(editor.window()) {
                    log::warn!("window_activation_failed error={error}");
                }
            }
            Ok(false) => {}
            Err(error) => log::warn!("activation_receive_failed error={:?}", error.kind()),
        }
        let mut runtime = timer_runtime.borrow_mut();
        if let Runtime::Setup(setup) = &mut *runtime
            && let Some(worker) = setup.poll(&editor, engine_timeouts, prompt, &localizer)
        {
            connect_correction(&editor, &session, Ok(worker.requests.clone()), &localizer);
            *runtime = Runtime::Ready(worker);
            editor.set_model_setup_required(false);
            editor.invoke_focus_editor();
        }
        if let Runtime::Ready(worker) = &*runtime {
            poll_correction(&editor, &session, worker, &localizer);
        }
    });
    editor.invoke_focus_editor();
    load_desktop_animation_preference(&editor);
    let result = editor.run();
    drop(timer);
    match std::mem::replace(&mut *runtime.borrow_mut(), Runtime::Unavailable) {
        Runtime::Setup(setup) => setup.shutdown(),
        Runtime::Ready(worker) => stop_correction_worker(worker),
        Runtime::Unavailable => (),
    }
    result
}

fn start_runtime(
    config: Result<Config, String>,
    editor: &Editor,
    timeouts: EngineTimeouts,
    prompt: &'static str,
    localizer: &Localizer,
) -> Result<Runtime, String> {
    let path = if let Some(path) = config?.model_path {
        if !valid_model_path(&path) {
            return Err(error_messages::correction_error(
                &CorrectionError::InvalidModelPath,
                localizer,
            ));
        }
        path
    } else {
        let data_home = env::var_os("XDG_DATA_HOME");
        let home = env::var_os("HOME");
        let path = default_model_path(
            data_home.as_deref().map(Path::new),
            home.as_deref().map(Path::new),
        )
        .ok_or_else(|| localizer.text("model-directory-missing"))?;
        if !downloaded_model_exists(&path) {
            return Ok(Runtime::Setup(ModelSetup::new(editor, path, localizer)));
        }
        path
    };
    CorrectionWorker::start(path, timeouts, prompt)
        .map(Runtime::Ready)
        .map_err(|error| error_messages::worker_start_error(&error, localizer))
}

fn load_desktop_animation_preference(editor: &Editor) {
    let gnome = env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
        desktop
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("GNOME"))
    });
    if !gnome {
        return;
    }
    let editor = editor.as_weak();
    if let Err(error) = thread::Builder::new()
        .name("animation-preference".into())
        .spawn(move || {
            let enabled = Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", "enable-animations"])
                .output()
                .is_ok_and(|output| output.status.success() && output.stdout == b"true\n");
            let _ = editor.upgrade_in_event_loop(move |editor| {
                editor.set_animations_enabled(enabled);
            });
        })
    {
        log::warn!("animation_preference_thread_failed error={error}");
    }
}

fn stop_correction_worker(worker: CorrectionWorker) {
    if worker.shutdown().is_err() {
        log::error!("correction_worker_panicked");
    }
}

fn connect_initial_window_events(
    editor: &Editor,
    requests: Option<Sender<WorkerRequest>>,
    started_at: Instant,
    initial_placement: InitialPlacement,
) {
    let mut initial_placement = Some(initial_placement);
    let mut first_redraw = Some(requests);
    let editor_ref = editor.as_weak();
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
            let _ = editor_ref.upgrade_in_event_loop(move |editor| {
                log::info!("window_ready ui_ms={}", started_at.elapsed().as_millis());
                if let Some(requests) = requests {
                    let _ = requests.send(WorkerRequest::Preload);
                } else if editor.get_model_setup_required() {
                    editor.invoke_start_model_setup();
                }
            });
        }
        EventResult::Propagate
    });
}
