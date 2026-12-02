mod clipboard;
mod config;
mod correction_worker;
mod llama_server;
mod session;
mod ui;

fn main() -> Result<(), slint::PlatformError> {
    ui::run()
}
