# Correcte

Correcte is a Rust desktop utility for correcting clipboard text locally. A keyboard shortcut opens a single editor with the current clipboard text. You can edit it, run a correction, and copy the result back into another application.

## Install and try

The Debian package is validated on Debian 13 amd64 with GNOME on X11. It installs Correcte and its CPU correction engine. From the project root, install the package produced by the [build guide](packaging/README.md#build-the-debian-package):

```sh
sudo apt install ./target/debian/correcte_0.1.0-1_amd64.deb
```

Open `/usr/bin/correcte`. On the first launch, Correcte automatically downloads the default model if you have no installed or configured model. If setup fails, select **Retry** to resume setup from the failed step. Correcte verifies the Qwen 2.5 3B Instruct Q4_K_M model (2.1 GB) and saves it in `$XDG_DATA_HOME/correcte/models/`, which defaults to `~/.local/share/correcte/models/`. The editor opens once the correction engine is ready. After that, correction works offline. If you already have a compatible GGUF, set its absolute path in `~/.config/correcte/config.toml` (or `$XDG_CONFIG_HOME/correcte/config.toml`):

```toml
model_path = "/absolute/path/to/qwen2.5-3b-instruct-q4_k_m.gguf"
```

In GNOME Keyboard settings, add a custom shortcut that runs `/usr/bin/correcte`. Copy some text in another app, open Correcte with the shortcut, correct the text, then copy and paste the result back. If Correcte is already open, the shortcut brings it forward and reloads the clipboard. A new window opens on the active app's screen.

## Build and test

For a quick development build on Debian, install a Rust toolchain and the following dependencies, then run Cargo from the project root:

```sh
sudo apt install build-essential pkg-config libfontconfig-dev ca-certificates curl
cargo build --locked
cargo test --locked
```

Run `./target/debug/correcte` to try the editor. For local correction with a development build, put a `llama-server` executable with Unix socket support on the application's `PATH`.

Correcte reads an optional `.env` from the directory it is launched in. Git ignores the file at the project root. Use these settings to override the defaults shown below:

```dotenv
CORRECTE_LOG_LEVEL=info
CORRECTE_ENGINE_STARTUP_TIMEOUT_SECS=45
CORRECTE_ENGINE_REQUEST_TIMEOUT_SECS=120
```

Use `off`, `error`, `warn`, `info`, `debug`, or `trace` for the log level and positive whole seconds for each timeout. Exported variables take precedence over `.env`. Missing or invalid values use the defaults. Restart Correcte to apply changes.

See the [build and test guide](packaging/README.md) to create the `.deb`, run the automated smoke tests, and validate the desktop workflow in an isolated GNOME/X11 VM.

## Language

Correcte uses the first supported language from your system preferences, with English as the fallback. To override it, add `language = "fr"` at the top level of `config.toml`, before `[shortcuts]`, and restart Correcte. Use `en` for English, `fr` for French, `es` for Spanish, `de` for German, or `system` to follow the system preferences.

The setting selects the interface language and the language of the correction instructions. Correcte preserves the language of the text you give it.

## Appearance

Correcte follows your desktop appearance by default and uses the dark Graphite palette when the desktop has no preference. To choose a palette, add `theme = "light"` or `theme = "dark"` at the top level of `config.toml`, before `[shortcuts]`, and restart Correcte. Use `theme = "system"` to follow the desktop again.

## Keyboard shortcuts

| Default | Action |
|---|---|
| Ctrl+Enter | Correct the current text |
| Ctrl+Shift+C | Copy the entire text |
| Ctrl+W or Escape | Close Correcte |

Enter inserts a line break and Ctrl+C copies the current selection. The shortcut that opens or focuses Correcte is configured in GNOME Keyboard settings.

To customize window shortcuts, add any of these settings to `config.toml` and restart Correcte. Omitted settings keep their defaults.

```toml
[shortcuts]
correct = "Control+Return"
copy_all = "Control+Shift+C"
close = "Control+W"
```

Use `Control` with a letter or `Return`, optionally with `Shift`, or use `F1` through `F12` with optional modifiers `Control` and `Shift`. Correcte rejects duplicate combinations and reserves the standard editing shortcuts. If a combination is invalid, Correcte displays a message and uses the defaults. Escape remains available in addition to the configured close shortcut.

## Local diagnostics

Correcte keeps an `INFO` text log with the current file and one archive. Rotation starts around 1 MiB per file. The logs contain timings and error categories. Clipboard text, prompts, model output and raw engine logs are excluded.

| Platform | Log directory |
|---|---|
| Linux | `$XDG_STATE_HOME/correcte/logs/`, or `~/.local/state/correcte/logs/` by default |
| macOS | `~/Library/Logs/Correcte/` |
| Windows | `%LOCALAPPDATA%\Correcte\logs\` |

Linux is the current validation target. Correcte can still run when the log directory is unavailable or another instance owns the log.

## Roadmap

Flatpak is the preferred option to evaluate for broader Linux distribution after the V1.
