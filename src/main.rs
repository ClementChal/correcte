mod clipboard;
mod config;
mod session;
mod ui;

fn main() -> Result<(), slint::PlatformError> {
    ui::run()
}
