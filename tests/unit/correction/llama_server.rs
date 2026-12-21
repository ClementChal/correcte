use std::{ffi::OsStr, path::Path};

use super::{EngineMode, engine_command};

#[test]
fn automatic_placement_loads_only_the_isolated_backend_and_cpu_never_loads_it() {
    let fixture = tempfile::tempdir().unwrap();
    let engine = fixture.path().join("llama-server");
    let backends = fixture.path().join("backends");
    std::fs::create_dir(&backends).unwrap();
    let backend = backends.join(if cfg!(target_os = "windows") {
        "ggml-vulkan.dll"
    } else {
        "libggml-vulkan.so"
    });
    std::fs::write(&backend, []).unwrap();

    for mode in [EngineMode::Auto, EngineMode::Cpu] {
        let command = engine_command(Path::new("/model.gguf"), &engine, mode);
        assert_eq!(command.get_current_dir(), Some(fixture.path()));
        let arguments: Vec<_> = command.get_args().collect();
        assert!(
            arguments
                .windows(2)
                .any(|args| args == ["--ctx-size", "4096"])
        );
        assert!(arguments.windows(2).any(|args| args == ["--parallel", "1"]));
        let layers = if mode == EngineMode::Cpu { "0" } else { "auto" };
        assert!(
            arguments
                .windows(2)
                .any(|args| args == ["--n-gpu-layers", layers])
        );
        let backend_env = command
            .get_envs()
            .find(|(name, _)| *name == "GGML_BACKEND_PATH")
            .unwrap()
            .1;
        assert_eq!(
            backend_env,
            (mode == EngineMode::Auto).then_some(backend.as_os_str())
        );
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == "LLAMA_API_KEY" && value.is_none())
        );
        if mode == EngineMode::Cpu {
            assert!(
                arguments
                    .windows(2)
                    .any(|args| args == ["--device", "none"])
            );
        }
    }
    std::fs::remove_file(backend).unwrap();
    let command = engine_command(Path::new("/model.gguf"), &engine, EngineMode::Auto);
    assert!(
        command
            .get_envs()
            .any(|(name, value)| name == OsStr::new("GGML_BACKEND_PATH") && value.is_none())
    );
}
