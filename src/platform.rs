pub(crate) mod activation;
pub(crate) mod child_process;
pub(crate) mod desktop;
pub(crate) mod paths;
pub(crate) mod shutdown;
#[cfg(target_os = "windows")]
pub(crate) mod windows_security;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
compile_error!("Correcte supports Linux and Windows.");
