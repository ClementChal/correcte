use std::{
    fs,
    io::{self, ErrorKind, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::correction::{EngineMode, EngineTimeouts};

const DEFAULT_CONFIG: &str = r#"# Set this to use a specific local GGUF model.
# model_path = "/path/to/model.gguf"

# Language for the interface and correction prompt: system, en, fr, es, or de.
language = "system"

# Window appearance: system, light, or dark.
theme = "system"

# Engine placement: auto, or cpu to disable GPU acceleration.
# engine_mode = "auto"

# Optional window shortcuts
# [shortcuts]
# correct = "Control+Return"
# copy_all = "Control+Shift+C"
# close = "Control+W"
"#;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Config {
    pub(crate) language: Option<String>,
    pub(crate) model_path: Option<PathBuf>,
    theme: Option<toml::Value>,
    engine_mode: Option<toml::Value>,
    #[serde(default)]
    pub(crate) shortcuts: ShortcutConfig,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Config {
    pub(crate) fn engine_mode(&self) -> EngineMode {
        match self.engine_mode.as_ref().and_then(toml::Value::as_str) {
            Some("cpu") => EngineMode::Cpu,
            Some("auto") => EngineMode::Auto,
            _ => {
                if self.engine_mode.is_some() {
                    log::warn!("engine_mode_config_invalid");
                }
                EngineMode::Auto
            }
        }
    }

    pub(crate) fn theme(&self) -> Theme {
        match self.theme.as_ref().and_then(toml::Value::as_str) {
            Some("light") => Theme::Light,
            Some("dark") => Theme::Dark,
            Some("system") => Theme::System,
            _ => {
                if self.theme.is_some() {
                    log::warn!("theme_config_invalid");
                }
                Theme::System
            }
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShortcutConfig {
    pub(crate) correct: Option<String>,
    pub(crate) copy_all: Option<String>,
    pub(crate) close: Option<String>,
}

pub(crate) struct RuntimeSettings {
    pub(crate) log_level: log::LevelFilter,
    pub(crate) engine_timeouts: EngineTimeouts,
}

impl RuntimeSettings {
    pub(crate) fn load(path: &Path, env_var: impl Fn(&str) -> Option<String>) -> Self {
        let contents = fs::read_to_string(path).unwrap_or_default();
        let setting = |name| {
            env_var(name).or_else(|| {
                contents.lines().rev().find_map(|line| {
                    let assignment = line.split('#').next()?;
                    let (key, value) = assignment.split_once('=')?;
                    (key.trim() == name).then(|| value.trim().to_owned())
                })
            })
        };
        let timeout = |name, default| {
            setting(name)
                .and_then(|value| value.parse::<NonZeroU32>().ok())
                .map_or(default, |seconds| {
                    Duration::from_secs(u64::from(seconds.get()))
                })
        };
        let default_timeouts = EngineTimeouts::default();

        Self {
            log_level: setting("CORRECTE_LOG_LEVEL")
                .and_then(|value| value.parse().ok())
                .unwrap_or(log::LevelFilter::Info),
            engine_timeouts: EngineTimeouts {
                startup: timeout(
                    "CORRECTE_ENGINE_STARTUP_TIMEOUT_SECS",
                    default_timeouts.startup,
                ),
                request: timeout(
                    "CORRECTE_ENGINE_REQUEST_TIMEOUT_SECS",
                    default_timeouts.request,
                ),
            },
        }
    }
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
