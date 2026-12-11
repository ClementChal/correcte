mod activation;
mod clipboard;
mod config;
mod correction_worker;
mod llama_server;
mod logging;
mod model_download;
mod session;
mod shortcuts;
mod ui;
mod window_placement;

fn main() -> Result<(), slint::PlatformError> {
    let Some(activation_listener) = activation::listen_or_activate()
        .map_err(|error| format!("Impossible d’activer Correcte ({error})."))?
    else {
        return Ok(());
    };
    let settings = config::RuntimeSettings::load(std::path::Path::new(".env"), |name| {
        std::env::var(name).ok()
    });
    let _logging = logging::init(settings.log_level);
    log::info!("application_started pid={}", std::process::id());
    let result = ui::run(activation_listener, settings.engine_timeouts);
    if result.is_err() {
        log::error!("application_failed error=platform");
    } else {
        log::info!("application_stopped");
    }
    result
}
