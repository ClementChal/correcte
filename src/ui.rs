mod clipboard;
mod commands;
mod correction_diff;
mod editor;
mod error_messages;
mod model_setup;
mod shortcuts;
mod view;

use std::{
    io::{self, ErrorKind},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tauri::{Manager, RunEvent, WebviewWindow, ipc::Channel};

use crate::{
    config::{Config, Theme},
    correction::{CorrectionWorker, EngineTimeouts, valid_model_path},
    i18n::Localizer,
    model::{default_model_path, downloaded_model_exists},
    platform::{
        activation::ActivationListener,
        desktop::{self, InitialPlacement},
        shutdown::ShutdownSignal,
    },
};

use self::{
    editor::Editor,
    model_setup::ModelSetup,
    shortcuts::ShortcutBindings,
    view::{ModelView, Update},
};

pub(crate) struct RuntimePaths {
    pub(crate) model_directory: io::Result<PathBuf>,
    pub(crate) engine_program: io::Result<PathBuf>,
}

enum Runtime {
    Unavailable(String),
    Setup(ModelSetup),
    Ready(CorrectionWorker),
}

struct Desktop {
    runtime: Runtime,
    editor: Editor,
    model: Option<ModelView>,
    localizer: Localizer,
    theme: Theme,
    shortcuts: ShortcutBindings,
    updates: Option<Channel<Update>>,
    ready: bool,
    preparing: bool,
    animations: bool,
    started_at: Instant,
    timeouts: EngineTimeouts,
    prompt: &'static str,
}

impl Desktop {
    fn snapshot(&self, replace_text: bool, focus: bool) -> Update {
        Update {
            editor: self.editor.view(&self.localizer, self.preparing),
            model: self.model.clone(),
            activation: self.editor.activation,
            revision: self.editor.revision,
            text: replace_text.then(|| self.editor.text().to_owned()),
            correction_diff: None,
            focus,
            animations: self.animations,
        }
    }

    fn publish(&self, replace_text: bool, focus: bool) {
        self.send_update(self.snapshot(replace_text, focus));
    }

    fn send_update(&self, update: Update) {
        if let Some(channel) = &self.updates
            && channel.send(update).is_err()
        {
            log::warn!("ui_update_failed");
        }
    }

    fn activate(&mut self, window: &WebviewWindow) {
        self.editor.open_clipboard(&self.localizer);
        if let Runtime::Unavailable(error) = &self.runtime {
            self.editor.status.clone_from(error);
        }
        self.publish(true, true);
        if let Err(error) = desktop::activate_window(window) {
            log::warn!("window_activation_failed error={error}");
        }
    }

    fn poll(&mut self) {
        match &mut self.runtime {
            Runtime::Setup(setup) => {
                let model = self.model.as_mut().expect("model setup view");
                let previous = model.clone();
                if let Some(worker) = setup.poll(model, self.timeouts, self.prompt, &self.localizer)
                {
                    self.preparing = worker.is_preparing();
                    self.runtime = Runtime::Ready(worker);
                    self.model = None;
                    self.publish(false, true);
                } else if *model != previous {
                    let focus = model.error != previous.error;
                    self.publish(false, focus);
                }
            }
            Runtime::Ready(worker) => {
                let preparing = worker.is_preparing();
                let changed = self.preparing != preparing;
                self.preparing = preparing;
                if let Some(diff) = self.editor.poll_correction(worker, &self.localizer) {
                    let mut update = self.snapshot(!diff.is_empty(), true);
                    update.correction_diff = (!diff.is_empty()).then_some(diff);
                    self.send_update(update);
                } else if changed {
                    self.publish(false, false);
                }
            }
            Runtime::Unavailable(_) => (),
        }
    }

    fn start_model_setup(&mut self) {
        if let Runtime::Setup(setup) = &mut self.runtime {
            let model = self.model.as_mut().expect("model setup view");
            setup.start_attempt(model, self.timeouts, self.prompt, &self.localizer);
            self.publish(false, true);
        }
    }

    fn close(&mut self) -> Runtime {
        self.editor.close();
        std::mem::replace(&mut self.runtime, Runtime::Unavailable(String::new()))
    }
}

pub(crate) fn run(
    activation_listener: ActivationListener,
    started_at: Instant,
    config: io::Result<Config>,
    paths: RuntimePaths,
    timeouts: EngineTimeouts,
    localizer: Localizer,
    prompt: &'static str,
) -> Result<(), Box<dyn std::error::Error>> {
    let placement = InitialPlacement::capture();
    let terminating = ShutdownSignal::install()
        .map_err(|error| localizer.with_arg("shutdown-setup-failed", "detail", error))?;
    let mut editor = Editor::default();
    editor.open_clipboard(&localizer);
    let config = config.map_err(|error| {
        log::warn!("config_failed error={:?}", error.kind());
        localizer.text(match error.kind() {
            ErrorKind::InvalidData => "config-invalid",
            _ => "config-unavailable",
        })
    });
    let theme = config.as_ref().map(Config::theme).unwrap_or_default();
    let shortcuts = config.as_ref().map_or_else(
        |_| ShortcutBindings::default(),
        |config| {
            ShortcutBindings::from_config(&config.shortcuts).unwrap_or_else(|setting| {
                log::warn!("shortcut_config_invalid setting={setting}");
                editor.status = localizer.with_arg("shortcuts-invalid", "setting", setting);
                ShortcutBindings::default()
            })
        },
    );
    let runtime =
        start_runtime(config, paths, timeouts, prompt, &localizer).unwrap_or_else(|error| {
            editor.status.clone_from(&error);
            Runtime::Unavailable(error)
        });
    let model = matches!(runtime, Runtime::Setup(_)).then(|| ModelView {
        status: localizer.text("model-setup-waiting"),
        ..ModelView::default()
    });

    let preparing = matches!(runtime, Runtime::Ready(_));
    let exit_code = tauri::Builder::default()
        .manage(Mutex::new(Desktop {
            runtime,
            editor,
            model,
            localizer,
            theme,
            shortcuts,
            updates: None,
            ready: false,
            preparing,
            animations: false,
            started_at,
            timeouts,
            prompt,
        }))
        .setup(move |app| {
            let window = app.get_webview_window("editor").expect("configured editor");
            placement.center_window(&window);
            let app_handle = app.handle().clone();
            let tick_pending = Arc::new(AtomicBool::new(false));
            thread::Builder::new()
                .name("desktop-events".into())
                .spawn(move || {
                    let activation_listener = Arc::new(activation_listener);
                    let mut animations = Some(desktop::animations_enabled());
                    loop {
                        thread::sleep(Duration::from_millis(50));
                        if terminating.is_requested() {
                            app_handle.exit(0);
                            break;
                        }
                        if tick_pending.swap(true, Ordering::Relaxed) {
                            continue;
                        }
                        let window = window.clone();
                        let pending = Arc::clone(&tick_pending);
                        let listener = Arc::clone(&activation_listener);
                        let animations = animations.take();
                        if app_handle
                            .run_on_main_thread(move || {
                                let state = window.state::<Mutex<Desktop>>();
                                let mut desktop = state.lock().expect("desktop state");
                                if let Some(enabled) = animations {
                                    desktop.animations = enabled;
                                    if desktop.ready {
                                        desktop.publish(false, false);
                                    }
                                }
                                if desktop.ready {
                                    match listener.activation_pending() {
                                        Ok(true) => desktop.activate(&window),
                                        Ok(false) => (),
                                        Err(error) => log::warn!(
                                            "activation_receive_failed error={:?}",
                                            error.kind()
                                        ),
                                    }
                                    desktop.poll();
                                }
                                pending.store(false, Ordering::Relaxed);
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connect,
            commands::frontend_ready,
            commands::editor_action,
            commands::read_clipboard,
            commands::write_clipboard,
            commands::close_editor,
        ])
        .build(tauri::generate_context!())?
        .run_return(|app, event| {
            if let RunEvent::Exit = event {
                let runtime = app
                    .state::<Mutex<Desktop>>()
                    .lock()
                    .expect("desktop state")
                    .close();
                match runtime {
                    Runtime::Setup(setup) => setup.shutdown(),
                    Runtime::Ready(worker) => stop_correction_worker(worker),
                    Runtime::Unavailable(_) => (),
                }
            }
        });
    if exit_code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("desktop exit code {exit_code}")).into())
    }
}

fn start_runtime(
    config: Result<Config, String>,
    paths: RuntimePaths,
    timeouts: EngineTimeouts,
    prompt: &'static str,
    localizer: &Localizer,
) -> Result<Runtime, String> {
    let config = config?;
    let mode = config.engine_mode();
    let engine_program = paths
        .engine_program
        .map_err(|error| error_messages::worker_start_error(&error, localizer))?;
    let path = if let Some(path) = config.model_path {
        if !valid_model_path(&path) {
            return Err(localizer.text("correction-invalid-model-path"));
        }
        path
    } else {
        let directory = paths
            .model_directory
            .map_err(|_| localizer.text("model-directory-missing"))?;
        let path = default_model_path(&directory);
        if !downloaded_model_exists(&path) {
            return Ok(Runtime::Setup(ModelSetup::new(path, engine_program, mode)));
        }
        path
    };
    CorrectionWorker::start(path, engine_program, timeouts, prompt, mode)
        .map(Runtime::Ready)
        .map_err(|error| error_messages::worker_start_error(&error, localizer))
}

fn stop_correction_worker(worker: CorrectionWorker) {
    if worker.shutdown().is_err() {
        log::error!("correction_worker_panicked");
    }
}
