mod activation;
mod clipboard;
mod config;
mod correction_worker;
mod i18n;
mod llama_server;
mod logging;
mod model_download;
mod session;
mod shortcuts;
mod ui;
mod window_placement;

use std::{env, path::Path, time::Instant};

use i18n::{Language, Localizer};

fn main() -> Result<(), slint::PlatformError> {
    let Some(activation_listener) = activation::listen_or_activate().map_err(|error| {
        Localizer::new(Language::system()).with_arg("activation-failed", "detail", error)
    })?
    else {
        return Ok(());
    };
    let started_at = Instant::now();
    let settings = config::RuntimeSettings::load(Path::new(".env"), |name| env::var(name).ok());
    let xdg_config_home = env::var_os("XDG_CONFIG_HOME");
    let home = env::var_os("HOME");
    let config = config::config_path(
        xdg_config_home.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
    .and_then(|path| config::load_or_create(&path));
    let preference = Language::configured(
        config
            .as_ref()
            .ok()
            .and_then(|config| config.language.as_deref()),
    );
    let language = preference.ok().flatten().unwrap_or_else(Language::system);
    let localizer = Localizer::new(language);
    let _logging = logging::init(settings.log_level, &localizer);
    log::info!("application_started pid={}", std::process::id());
    if let Err(code) = preference {
        log::warn!("language_config_invalid code={code:?}");
    }
    let result = ui::run(
        activation_listener,
        started_at,
        config,
        settings.engine_timeouts,
        localizer,
        language.prompt(),
    );
    if result.is_err() {
        log::error!("application_failed error=platform");
    } else {
        log::info!("application_stopped");
    }
    result
}
