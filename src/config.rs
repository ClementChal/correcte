use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

const DEFAULT_CONFIG: &str = r#"# Set this to the absolute path of your GGUF model.
# model_path = "/path/to/model.gguf"
"#;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Config {
    pub(crate) model_path: Option<PathBuf>,
}

pub(crate) fn config_path(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> io::Result<PathBuf> {
    let directory = xdg_config_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        })
        .ok_or_else(|| {
            io::Error::new(ErrorKind::NotFound, "no absolute XDG_CONFIG_HOME or HOME")
        })?;

    Ok(directory.join("correcte").join("config.toml"))
}

pub(crate) fn load_or_create(path: &Path) -> io::Result<Config> {
    match fs::read_to_string(path) {
        Ok(text) => return parse_config(&text),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let defaults = parse_config(DEFAULT_CONFIG)?;
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;

    // Publish the complete file without replacing a concurrent writer's config.
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(DEFAULT_CONFIG.as_bytes())?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(defaults),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            parse_config(&fs::read_to_string(path)?)
        }
        Err(error) => Err(error.error),
    }
}

fn parse_config(text: &str) -> io::Result<Config> {
    toml::from_str(text).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests {
    use super::{Config, config_path, load_or_create};
    use std::{fs, io::ErrorKind, path::Path};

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
        let original = "# Keep this comment\nmodel_path = '/tmp/custom.gguf'\nsystem_prompt = 'Custom prompt'\n";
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
}
