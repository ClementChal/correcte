mod clipboard;
mod config;
mod llama_server;
mod session;
mod ui;

fn main() -> Result<(), slint::PlatformError> {
    ui::run()
}
