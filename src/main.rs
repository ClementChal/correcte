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
    let _logging = logging::init();
    log::info!("application_started pid={}", std::process::id());
    let result = ui::run(activation_listener);
    if result.is_err() {
        log::error!("application_failed error=platform");
    } else {
        log::info!("application_stopped");
    }
    result
}
