use super::{Config, RuntimeSettings, config_path, load_or_create};
use std::{fs, io::ErrorKind, path::Path, time::Duration};

#[test]
fn loads_local_settings_and_prefers_process_environment() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let path = temp.path().join(".env");
    fs::write(
        &path,
        "# Local overrides\nCORRECTE_LOG_LEVEL=debug\nCORRECTE_ENGINE_STARTUP_TIMEOUT_SECS=70\nCORRECTE_ENGINE_REQUEST_TIMEOUT_SECS=180\n",
    )
    .expect("write local settings");

    let settings = RuntimeSettings::load(&path, |name| {
        (name == "CORRECTE_ENGINE_REQUEST_TIMEOUT_SECS").then(|| "200".to_owned())
    });

    assert_eq!(settings.log_level, log::LevelFilter::Debug);
    assert_eq!(settings.engine_timeouts.startup, Duration::from_secs(70));
    assert_eq!(settings.engine_timeouts.request, Duration::from_secs(200));
}

#[test]
fn missing_or_invalid_local_settings_keep_the_defaults() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let path = temp.path().join(".env");
    let assert_defaults = || {
        let settings = RuntimeSettings::load(&path, |_| None);
        assert_eq!(settings.log_level, log::LevelFilter::Info);
        assert_eq!(settings.engine_timeouts.startup, Duration::from_secs(45));
        assert_eq!(settings.engine_timeouts.request, Duration::from_secs(120));
    };

    assert_defaults();
    fs::write(
        &path,
        "CORRECTE_LOG_LEVEL=invalid\nCORRECTE_ENGINE_STARTUP_TIMEOUT_SECS=0\nCORRECTE_ENGINE_REQUEST_TIMEOUT_SECS=-1\n",
    )
    .expect("write invalid settings");
    assert_defaults();
}

#[test]
fn shortcut_overrides_keep_the_other_defaults() {
    let defaults = toml::from_str::<Config>("").expect("empty config is valid");
    let customized = toml::from_str::<Config>("[shortcuts]\ncopy_all = 'Control+Shift+Y'")
        .expect("custom shortcuts are valid TOML");
    let defaults = defaults
        .shortcuts
        .bindings()
        .expect("valid default bindings");
    let customized = customized
        .shortcuts
        .bindings()
        .expect("valid custom bindings");

    assert_eq!(customized.correct, defaults.correct);
    assert_eq!(customized.close, defaults.close);
    assert_eq!(
        customized.copy_all,
        slint::Keys::from_parts(["Control", "Shift", "Y"]).expect("valid shortcut")
    );
}

#[test]
fn rejects_conflicting_shortcuts_and_preserves_builtin_editing_keys() {
    for settings in [
        "copy_all = 'Control+W'",
        "copy_all = 'Control+C'",
        "correct = 'Return'",
        "close = 'W'",
        "close = 'Control+Unknown'",
    ] {
        let config = toml::from_str::<Config>(&format!("[shortcuts]\n{settings}"))
            .expect("shortcut config is valid TOML");
        assert!(config.shortcuts.bindings().is_err(), "{settings}");
    }
}

#[test]
fn parses_model_path_without_system_prompt() {
    let toml_text = r#"
model_path = "/tmp/modele.gguf"
"#;

    let config = toml::from_str::<Config>(toml_text).expect("le TOML du test doit être valide");

    assert_eq!(
        config.model_path.as_deref(),
        Some(Path::new("/tmp/modele.gguf"))
    );
    assert_eq!(config.language, None);
}

#[test]
fn reads_language_alongside_existing_preferences() {
    let config: Config = toml::from_str(
        "language = 'de'\nmodel_path = '/tmp/model.gguf'\n[shortcuts]\ncopy_all = 'Control+Shift+Y'\n",
    )
    .expect("valid config with a language");
    assert_eq!(config.language.as_deref(), Some("de"));
    assert_eq!(
        config.model_path.as_deref(),
        Some(Path::new("/tmp/model.gguf"))
    );
    assert!(config.shortcuts.bindings().is_ok());
}

#[test]
fn uses_absolute_xdg_config_home() {
    let path = config_path(Some(Path::new("/custom/config")), None)
        .expect("an absolute XDG path is sufficient");

    assert_eq!(path, Path::new("/custom/config/correcte/config.toml"));
}

#[test]
fn falls_back_to_home_for_missing_empty_or_relative_xdg_config_home() {
    let home = Path::new("/home/test");
    for xdg in [None, Some(Path::new("")), Some(Path::new("relative"))] {
        let path = config_path(xdg, Some(home)).expect("HOME is available");
        assert_eq!(path, home.join(".config/correcte/config.toml"));
    }
}

#[test]
fn reports_missing_config_directory() {
    assert_eq!(
        config_path(None, None)
            .expect_err("no config directory")
            .kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn creates_default_config_when_missing() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let path = config_path(Some(temp.path()), None).expect("config path");

    let config = load_or_create(&path).expect("default config is created");
    let saved = fs::read_to_string(path).expect("default config is saved");
    let parsed: Config = toml::from_str(&saved).expect("saved config is valid");

    assert!(config.model_path.is_none());
    assert!(!saved.contains("system_prompt"));
    assert_eq!(parsed.model_path, config.model_path);
}

#[test]
fn loads_existing_config_with_legacy_prompt_without_rewriting_it() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let path = temp.path().join("config.toml");
    let original =
        "# Keep this comment\nmodel_path = '/tmp/custom.gguf'\nsystem_prompt = 'Custom prompt'\n";
    fs::write(&path, original).expect("write custom config");

    let config = load_or_create(&path).expect("custom config loads");

    assert_eq!(
        config.model_path.as_deref(),
        Some(Path::new("/tmp/custom.gguf"))
    );
    assert_eq!(
        fs::read_to_string(&path).expect("read custom config"),
        original
    );
}

#[test]
fn rejects_invalid_config_without_rewriting_it() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let path = temp.path().join("config.toml");
    let invalid = "model_path = [";
    fs::write(&path, invalid).expect("write invalid config");

    let error = load_or_create(&path).expect_err("TOML is invalid");

    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(
        fs::read_to_string(&path).expect("read invalid config"),
        invalid
    );
}
