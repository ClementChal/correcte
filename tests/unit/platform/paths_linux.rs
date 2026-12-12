use super::{resolve_config, resolve_logs, resolve_models};
use std::path::Path;

#[test]
fn absolute_xdg_directories_take_precedence_over_home() {
    let base = Path::new("/dossier/écrit ici");
    let xdg = Some(base);
    let home = Some(Path::new("/home/user"));
    assert_eq!(
        resolve_config(xdg, home).unwrap(),
        base.join("correcte/config.toml")
    );
    assert_eq!(
        resolve_models(xdg, home).unwrap(),
        base.join("correcte/models")
    );
    assert_eq!(resolve_logs(xdg, home).unwrap(), base.join("correcte/logs"));
}

#[test]
fn relative_xdg_directories_fall_back_to_absolute_home() {
    let xdg = Some(Path::new("relative"));
    let base = Path::new("/home/user");
    let home = Some(base);
    assert_eq!(
        resolve_config(xdg, home).unwrap(),
        base.join(".config/correcte/config.toml")
    );
    assert_eq!(
        resolve_models(xdg, home).unwrap(),
        base.join(".local/share/correcte/models")
    );
    assert_eq!(
        resolve_logs(xdg, home).unwrap(),
        base.join(".local/state/correcte/logs")
    );
}

#[test]
fn missing_absolute_directories_fail_independently() {
    let relative = Some(Path::new("relative"));
    assert_eq!(
        resolve_config(None, relative).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(
        resolve_models(relative, None).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert!(resolve_logs(relative, relative).is_none());
}
