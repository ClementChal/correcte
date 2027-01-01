# Correcte

**Correcte is a desktop spelling and grammar checker powered by local AI.** Copy a draft from any app, open Correcte with a keyboard shortcut, review the spelling, grammar, and punctuation fixes, then paste the result back where you were writing.

**One model download, then fully offline.** Every correction runs on your computer, so your drafts stay private on your device. Running the model locally avoids the network transfers and cloud computing that an online correction would use for each request.

[Install](#install) · [Configure](#configure) · [GitHub Releases](https://github.com/ClementChal/correcte/releases)

| Graphite | Light |
| --- | --- |
| ![Correcte in Graphite with a French draft and a word count](assets/correcte-editor.png) | ![Correcte in the light theme with the same draft](assets/correcte-editor-light.png) |

Frontend previews with sample text.

## Install

Correcte targets **Debian 13 amd64** with GNOME on X11 and **Windows 11 x64**. Both packages include the correction engine with automatic Vulkan GPU acceleration and CPU fallback. A compatible GPU driver enables acceleration; no GPU or SDK is required to correct on CPU. See [GitHub Releases](https://github.com/ClementChal/correcte/releases) for published packages.

### Debian

Download the `.deb` and install it from the download directory with `sudo apt install ./correcte_VERSION-1_amd64.deb`, substituting the downloaded filename. Launch `/usr/bin/correcte`. See the [Debian build guide](packaging/README.md#build-the-debian-package) to build the package yourself.

### Windows

Download and run `Correcte-Setup-VERSION-x86_64.exe`. Setup installs for your Windows user and creates a Start menu shortcut. The desktop shortcut is optional. Windows may show a SmartScreen warning for the unsigned installer. Open **Correcte** from Start. Remove it through **Settings → Apps → Installed apps → Correcte → Uninstall**. Your settings, models and logs stay in your profile. See the [Windows build guide](packaging/windows/README.md).

On first launch, Correcte downloads and verifies its default Qwen 2.5 3B model (2.1 GB) unless a model is already installed or configured. When the engine is ready, the editor opens. If setup fails, select **Retry**.

## Use Correcte

1. In GNOME **Settings → Keyboard**, create a custom shortcut for `/usr/bin/correcte`. On Windows, open **Properties** on the Correcte shortcut and set **Shortcut key**.
2. Copy the text you want to correct, then press your shortcut. If Correcte is already open, the shortcut brings it forward and reloads the clipboard.
3. Edit the text if needed, then select **Correct** or press **Ctrl+Enter**.
4. Review the result. Select **Copy** or press **Ctrl+Shift+C** to copy the full text, then paste it back into your original app.

| Shortcut | Action |
| --- | --- |
| Ctrl+Enter | Correct the current text |
| Ctrl+Shift+C | Copy the entire text |
| Ctrl+Z | Undo the last correction when available |
| Ctrl+W or Escape | Close Correcte |

Enter inserts a line break and Ctrl+C copies the current selection. While a correction runs, placeholders follow the visible lines of the draft. The **Copy** button shows a checkmark after a successful copy.

## Configure

Correcte creates `~/.config/correcte/config.toml` on Debian or `%APPDATA%\Correcte\config.toml` on Windows. If you set `XDG_CONFIG_HOME` on Debian, use `$XDG_CONFIG_HOME/correcte/config.toml`. Close and reopen Correcte after making changes.

```toml
theme = "system"
language = "system"
# engine_mode = "cpu" # Optional: force CPU for troubleshooting.
# model_path = "/absolute/path/to/model.gguf"

[shortcuts]
correct = "Control+Return"
copy_all = "Control+Shift+C"
close = "Control+W"
```

| Setting | Options |
| --- | --- |
| `theme` | `system` follows your desktop. Choose `light` for the light theme or `dark` for Graphite. Graphite is the fallback when the desktop reports no preference. |
| `language` | `system` follows the first supported system language and falls back to English. Choose `en`, `fr`, `es`, or `de` to set the interface and the correction instructions. Correcte preserves the language of your text. |
| `model_path` | Optional absolute path to a compatible local GGUF. Default location on Debian is `$XDG_DATA_HOME/correcte/models/`, usually `~/.local/share/correcte/models/`. On Windows it is `%LOCALAPPDATA%\Correcte\models`. Use a TOML literal string for a Windows path like `'C:\models\model.gguf'`. |
| `[shortcuts]` | Override editing-window shortcuts. Omitted values keep their defaults. Configure the launcher shortcut in GNOME or Windows. |
| `engine_mode` | `auto` (default) lets the engine use a compatible GPU or the CPU. `cpu` disables the packaged Vulkan backend. Missing or invalid values use `auto`. |

Keep `theme`, `language`, `model_path`, and `engine_mode` above `[shortcuts]`. Use `Control` with a letter or `Return`, optionally with `Shift`, or use `F1` through `F12` with optional `Control` and `Shift`. Correcte rejects duplicate combinations and reserves standard editing shortcuts. Invalid combinations trigger a message and restore the defaults. Escape remains available in addition to the configured close shortcut.

### Prompt cache

Correcte can save the engine state for its built-in correction instructions. The first launch for a new model or configuration can take longer to prepare because the engine processes those instructions and saves the result. Later launches can reuse the saved state. Drafts and corrections are excluded from this cache.

On Debian, the cache lives in `$XDG_CACHE_HOME/correcte/`, usually `~/.cache/correcte/`. On Windows, it lives in `%LOCALAPPDATA%\Correcte\cache`. Quit Correcte before deleting that directory. Correcte can recreate it on a later launch.

Correction remains available when the cache is missing, unusable, or unsupported. Correcte skips persistence for split GGUF models.

Cache logs record stage starts and outcomes, elapsed time, and whether persistence is enabled for each engine launch. If the engine exits during startup with caching enabled or cache preparation leaves it unusable, Correcte retries once without persistence with a fresh startup budget. Persistence then stays disabled for the session. The logs record the retry budget and omit cache paths, prompts, and user text.

## Build and troubleshoot

The [packaging guide](packaging/README.md) covers Debian and Windows builds, desktop tests, and automatic releases. For a development build on Debian, install Rustup, Node.js 24 and the following dependencies, then run these commands from the repository root.

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libdbus-1-dev ca-certificates curl
npm ci --prefix ui
npm run build --prefix ui
cargo build --locked
cargo test --locked
./target/debug/correcte
```

Tauri hosts the Vite frontend in WebKitGTK on Debian and WebView2 on Windows. The frontend uses TypeScript, Tailwind CSS and daisyUI. Component markup and behavior live in [`ui/src/components/`](ui/src/components/). The [theme directory](ui/src/theme/) contains the Graphite and Light palettes, shared design tokens, and typography. Source Sans 3 and Fraunces are bundled from [the font assets](ui/assets/fonts/) with their licenses. Rebuild the frontend before rebuilding Rust, which embeds the frontend assets in the desktop executable.

On Debian, put a `llama-server` executable with Unix socket support on your `PATH`, or point the build at an existing engine. From the repository root, after staging a Debian build, run:

```sh
CORRECTE_PACKAGED_LLAMA_SERVER="$PWD/target/dist/linux-x86_64/stage/usr/lib/correcte/llama-server" \
  cargo run --locked
```

Correcte starts the engine itself. Use the absolute path when running a staged
engine, so Correcte can find the accompanying Vulkan backend. Cargo reads
`CORRECTE_PACKAGED_LLAMA_SERVER` at compile time. If you keep it in `.env`,
export it in your shell before running Cargo.

Correcte reads an optional `.env` from the directory it launches in. Exported variables take precedence, and missing or invalid values use the defaults below. Restart Correcte after making changes.

```dotenv
CORRECTE_LOG_LEVEL=info
CORRECTE_ENGINE_STARTUP_TIMEOUT_SECS=15
CORRECTE_ENGINE_REQUEST_TIMEOUT_SECS=120
```

Use `off`, `error`, `warn`, `info`, `debug`, or `trace` for the log level and positive whole seconds for each timeout.

Correcte preloads the engine after the first window display. Startup gets 15 seconds per attempt by default. If automatic startup still fails after any applicable cache retry, Correcte can retry on CPU with a fresh 15-second budget, then keeps CPU for the session. Opening Correcte again retries automatic placement when `engine_mode` is `auto`. No GPU is a normal CPU startup, not a failure. A crash during correction reports the error without replaying the request; the next correction uses CPU. The 120-second request timeout is separate.

On Linux, logs are stored in `$XDG_STATE_HOME/correcte/logs/`, usually `~/.local/state/correcte/logs/`. On Windows, logs are in `%LOCALAPPDATA%\Correcte\logs`. Correcte keeps the current log and one archive, rotating at around 1 MiB. Logs record timings and error categories. Clipboard text, prompts, model output and raw engine logs are excluded. Correcte can still run when the log directory is unavailable or another instance owns the log.

See the [Rust and Tauri follow-up tasks](docs/tauri-follow-ups.md) for planned desktop maintenance.

## Roadmap

- Evaluate Flatpak for broader Linux distribution after the first release.
- Release Correcte for macOS.
- Add in-app settings.
- Let users choose the local correction model from the app.
- Offer adjustable correction strictness.
- Add text rephrasing.
