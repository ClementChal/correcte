# Correcte

Correcte is a Rust desktop utility for correcting clipboard text locally. A keyboard shortcut opens a single editor with the current clipboard text. You can edit it, run a correction, and copy the result back into another application.

## Current status

The Slint prototype has been validated on Debian 13, GNOME on X11, and x86-64. It runs local correction with a CPU build of `llama-server` and a configured GGUF model.

- The editor receives keyboard focus on opening. It becomes read-only during a correction, then the result replaces the text and editing resumes.
- Copy leaves the window open. Escape and the window close button discard the session. The next opening loads the current clipboard contents.
- Copying and pasting after closing has been verified on the reference machine. Release startup performance remains to be measured.

## Build and try the prototype

On Debian, install a Rust toolchain, the build dependencies, and `curl` for local HTTP requests:

```sh
sudo apt install build-essential pkg-config libfontconfig-dev curl
cargo build --locked
```

Copy some text and run `./target/debug/correcte`. To open it from any application, add a custom shortcut in GNOME Keyboard settings and set the command to the absolute path of that executable.

To try a correction, put a `llama-server` executable with Unix socket support on the application's `PATH`. Open Correcte once to create `~/.config/correcte/config.toml` (or `$XDG_CONFIG_HOME/correcte/config.toml`), then set the absolute path to your existing model:

```toml
model_path = "/absolute/path/to/qwen2.5-3b-instruct-q4_k_m.gguf"
```

Restart Correcte and click **Corriger**. After drawing the window, Correcte starts the server and loads the model in the background, even when the editor is empty. A correction waits for the server to be ready and sends the prompt and text over a private Unix socket. Correcte reuses the server until it exits.

## Test layout

Application code lives in `src/`. Unit tests live in `tests/unit/`, with one file per tested module.

```text
tests/
└── unit/
    ├── config.rs
    ├── llama_server.rs
    ├── logging.rs
    └── session.rs
```

Each source module uses `#[cfg(test)]` and `#[path]` to load its test file as a child module. This keeps private functions accessible to the tests through `super`. Cargo uses top-level files such as `tests/example.rs` for separate integration test targets.

Run the Rust tests with `cargo test --locked`.

## Local diagnostics

Correcte keeps an `INFO` text log with the current file and one archive. Rotation starts around 1 MiB per file. The logs contain timings and error categories. Clipboard text, prompts, model output and raw engine logs are excluded.

| Platform | Log directory |
|---|---|
| Linux | `$XDG_STATE_HOME/correcte/logs/`, or `~/.local/state/correcte/logs/` by default |
| macOS | `~/Library/Logs/Correcte/` |
| Windows | `%LOCALAPPDATA%\Correcte\logs\` |

Linux is the current validation target. Correcte can still run when the log directory is unavailable or another instance owns the log.

## Planned V1

- **Startup** · target 300 ms at the 95th percentile from triggering the shortcut to typing in the editor. If cold starts pass and the copied result remains available after exit, Correcte exits on close. Otherwise, it stays running with the window hidden.
- **Local correction** · the Debian package will include a CPU build of `llama-server`. Initial setup will download a GGUF model. The default prompt will correct spelling, grammar, and punctuation offline while preserving the language, tone, and line breaks. Sentences that would require reordering words stay unchanged.
- **Settings** · `~/.config/correcte/config.toml` on Debian by default. The file stores the model path and can hold choices such as prompt language and correction level once presets are available. Correcte supplies the prompt text.

Flatpak is the preferred option to evaluate for broader Linux distribution after the V1.
