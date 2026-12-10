use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::shortcuts::ShortcutConfig;

const DEFAULT_CONFIG: &str = r#"# Set this to the absolute path of your GGUF model.
# model_path = "/path/to/model.gguf"

# Optional window shortcuts
# [shortcuts]
# correct = "Control+Return"
# copy_all = "Control+Shift+C"
# close = "Control+W"
"#;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Config {
    pub(crate) model_path: Option<PathBuf>,
    #[serde(default)]
    pub(crate) shortcuts: ShortcutConfig,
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
#[path = "../tests/unit/config.rs"]
mod tests;
