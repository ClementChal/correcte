#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    CacheDirectoryGuard, config_file, create_private_cache_directory, engine_executable,
    log_directory, model_directory, open_cache_file, private_cache_directory,
    prompt_cache_directory, prompt_cache_file_identity, publish_cache_directory,
};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(crate) use windows::{
    CacheDirectoryGuard, config_file, create_private_cache_directory, engine_executable,
    log_directory, model_directory, open_cache_file, private_cache_directory,
    prompt_cache_directory, prompt_cache_file_identity, publish_cache_directory,
};
