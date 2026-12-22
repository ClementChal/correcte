![Correcte logo](ui/assets/ghost-spectral.svg#gh-dark-mode-only)

# Correcte

**Correcte is a desktop spelling and grammar checker powered by local AI.** Copy a draft from any app, open Correcte with a keyboard shortcut, review the spelling, grammar, and punctuation fixes, then paste the result back where you were writing.

**One model download, then fully offline.** Every correction runs on your computer, so your drafts stay private on your device. Running the model locally avoids the network transfers and cloud computing that an online correction would use for each request.

[Install](#install) · [Configure](#configure) · [GitHub Releases](https://github.com/ClementChal/correcte/releases)

| Graphite | Light |
| --- | --- |
| ![Correcte in Graphite with a French draft and a word count](assets/correcte-editor.png) | ![Correcte in the light theme with a draft and the Correct button](assets/correcte-editor-light.png) |

## Install

Correcte targets **Debian 13 amd64** with GNOME on X11 and **Windows 11 x64**. Both packages include the correction engine with automatic Vulkan GPU acceleration and CPU fallback. A compatible GPU driver enables acceleration; no GPU or SDK is required to correct on CPU. See [GitHub Releases](https://github.com/ClementChal/correcte/releases) for published packages.

### Debian

Download the `.deb` and install it with `sudo apt install ./correcte_0.1.0-1_amd64.deb` from the download directory, using the downloaded filename. Launch `/usr/bin/correcte`. See the [Debian build guide](packaging/README.md#build-the-debian-package) to build the package yourself.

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

Enter inserts a line break and Ctrl+C copies the current selection.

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

The frontend uses TypeScript, Tailwind CSS and daisyUI. Component markup and behavior live in [`ui/src/components/`](ui/src/components/). Adjust Graphite and Light colors in [`ui/src/theme/`](ui/src/theme/) and rebuild the frontend before rebuilding Rust. The frontend assets are embedded in the desktop executable.

For local correction with a development build, put a `llama-server` executable with Unix socket support on your `PATH`.

Correcte reads an optional `.env` from the directory it launches in. Exported variables take precedence, and missing or invalid values use the defaults below. Restart Correcte after making changes.

```dotenv
CORRECTE_LOG_LEVEL=info
CORRECTE_ENGINE_STARTUP_TIMEOUT_SECS=15
CORRECTE_ENGINE_REQUEST_TIMEOUT_SECS=120
```

Use `off`, `error`, `warn`, `info`, `debug`, or `trace` for the log level and positive whole seconds for each timeout.

Correcte preloads the engine after the first window display. Startup gets 15 seconds per attempt by default. If automatic startup exits or times out, Correcte retries once on CPU with a fresh 15-second budget, then keeps CPU for the session. Opening Correcte again retries automatic placement when `engine_mode` is `auto`. No GPU is a normal CPU startup, not a failure. A crash during correction reports the error without replaying the request; the next correction uses CPU. The 120-second request timeout is separate.

On Linux, logs are stored in `$XDG_STATE_HOME/correcte/logs/`, usually `~/.local/state/correcte/logs/`. On Windows, logs are in `%LOCALAPPDATA%\Correcte\logs`. Correcte keeps the current log and one archive, rotating at around 1 MiB. Logs record timings and error categories. Clipboard text, prompts, model output and raw engine logs are excluded. Correcte can still run when the log directory is unavailable or another instance owns the log.

## Roadmap

- Evaluate Flatpak for broader Linux distribution after the first release.
- Release Correcte for macOS.
- Add in-app settings.
- Let users choose the local correction model from the app.
- Offer adjustable correction strictness.
- Add text rephrasing.
