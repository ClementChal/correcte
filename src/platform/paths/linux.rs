use std::{
    env, io,
    path::{Path, PathBuf},
};

mod cache;
pub(crate) use cache::{
    CacheDirectoryGuard, create_private_cache_directory, open_cache_file, private_cache_directory,
    prompt_cache_file_identity, publish_cache_directory,
};

fn xdg_path(
    xdg_home: Option<&Path>,
    home: Option<&Path>,
    default_subdirectory: &str,
) -> Option<PathBuf> {
    xdg_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|path| path.is_absolute())
                .map(|path| path.join(default_subdirectory))
        })
}

fn resolve_config(xdg_home: Option<&Path>, home: Option<&Path>) -> io::Result<PathBuf> {
    xdg_path(xdg_home, home, ".config")
        .map(|directory| directory.join("correcte/config.toml"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no absolute XDG_CONFIG_HOME or HOME",
            )
        })
}

pub(crate) fn config_file() -> io::Result<PathBuf> {
    resolve_config(
        env::var_os("XDG_CONFIG_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
    )
}

fn resolve_models(xdg_home: Option<&Path>, home: Option<&Path>) -> io::Result<PathBuf> {
    xdg_path(xdg_home, home, ".local/share")
        .map(|directory| directory.join("correcte/models"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no absolute XDG_DATA_HOME or HOME"))
}

pub(crate) fn model_directory() -> io::Result<PathBuf> {
    resolve_models(
        env::var_os("XDG_DATA_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
    )
}

fn resolve_logs(xdg_home: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    xdg_path(xdg_home, home, ".local/state").map(|directory| directory.join("correcte/logs"))
}

pub(crate) fn log_directory() -> Option<PathBuf> {
    resolve_logs(
        env::var_os("XDG_STATE_HOME").as_deref().map(Path::new),
        env::home_dir().as_deref(),
    )
}

pub(crate) fn prompt_cache_directory() -> Option<PathBuf> {
    xdg_path(
        env::var_os("XDG_CACHE_HOME").as_deref().map(Path::new),
        env::var_os("HOME").as_deref().map(Path::new),
        ".cache",
    )
    .map(|directory| directory.join("correcte"))
}

pub(crate) fn engine_executable() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        option_env!("CORRECTE_PACKAGED_LLAMA_SERVER").unwrap_or("llama-server"),
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/platform/paths_linux.rs"]
mod tests;
