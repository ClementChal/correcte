use super::{application_path, config_file, installed_engine, log_directory, model_directory};
use std::path::Path;

#[test]
fn known_folder_layout_does_not_depend_on_the_working_directory() {
    let config = config_file().unwrap();
    let models = model_directory().unwrap();
    let logs = log_directory().unwrap();
    assert!(config.is_absolute() && config.ends_with(r"Correcte\config.toml"));
    assert!(models.is_absolute() && models.ends_with(r"Correcte\models"));
    assert!(logs.is_absolute() && logs.ends_with(r"Correcte\logs"));
}

#[test]
fn paths_accept_spaces_and_unicode_and_require_absolute_folders() {
    let base = Path::new(r"C:\Utilisateurs\Élise ici");
    assert_eq!(
        application_path(base, "models").unwrap(),
        base.join(r"Correcte\models")
    );
    assert!(application_path(Path::new("relative"), "logs").is_err());
    assert_eq!(
        installed_engine(&base.join("correcte.exe")),
        base.join("llama-server.exe")
    );
}
