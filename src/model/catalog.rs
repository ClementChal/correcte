pub(super) const MODEL_FILENAME: &str = "qwen2.5-3b-instruct-q4_k_m.gguf";
pub(super) const MODEL_URL: &str = concat!(
    "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/",
    "cc1e68eea5f05f88f41a6de1fc73110178f23715/qwen2.5-3b-instruct-q4_k_m.gguf"
);
pub(super) const MODEL_BYTES: u64 = 2_104_932_768;
pub(super) const MODEL_SHA256: &str =
    "626b4a6678b86442240e33df819e00132d3ba7dddfe1cdc4fbb18e0a9615c62d";

pub(crate) fn default_model_path(directory: &std::path::Path) -> std::path::PathBuf {
    directory.join(MODEL_FILENAME)
}

pub(crate) fn downloaded_model_exists(path: &std::path::Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == MODEL_BYTES)
}
