mod clipboard;
mod config;
mod correction_worker;
mod llama_server;
mod logging;
mod session;
mod ui;

fn main() -> Result<(), slint::PlatformError> {
    let _logging = logging::init();
    log::info!("application_started pid={}", std::process::id());
    let result = ui::run();
    if result.is_err() {
        log::error!("application_failed error=platform");
    } else {
        log::info!("application_stopped");
    }
    result
}
