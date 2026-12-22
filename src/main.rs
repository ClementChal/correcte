#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod config;
mod correction;
mod i18n;
mod logging;
mod model;
mod platform;
mod session;
mod ui;

use std::{env, path::Path, time::Instant};

use i18n::{Language, Localizer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("correcte {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let Some(activation_listener) =
        platform::activation::listen_or_activate().map_err(|error| {
            Localizer::new(Language::system()).with_arg("activation-failed", "detail", error)
        })?
    else {
        return Ok(());
    };
    let started_at = Instant::now();
    let settings = config::RuntimeSettings::load(Path::new(".env"), |name| env::var(name).ok());
    let config = platform::paths::config_file().and_then(|path| config::load_or_create(&path));
    let model_directory = platform::paths::model_directory();
    let engine_program = platform::paths::engine_executable();
    let preference = Language::configured(
        config
            .as_ref()
            .ok()
            .and_then(|config| config.language.as_deref()),
    );
    let language = preference.ok().flatten().unwrap_or_else(Language::system);
    let localizer = Localizer::new(language);
    let log_directory = platform::paths::log_directory();
    let _logging = logging::init(log_directory.as_deref(), settings.log_level, &localizer);
    log::info!("application_started pid={}", std::process::id());
    if let Err(code) = preference {
        log::warn!("language_config_invalid code={code:?}");
    }
    let result = ui::run(
        activation_listener,
        started_at,
        config,
        ui::RuntimePaths {
            model_directory,
            engine_program,
        },
        settings.engine_timeouts,
        localizer,
        correction::prompt_for(language),
    );
    if result.is_err() {
        log::error!("application_failed error=platform");
    } else {
        log::info!("application_stopped");
    }
    result
}
