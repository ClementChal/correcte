# Build and qualify Correcte

See the [CI and release guide](../.github/CI.md) for workflow triggers, build
stages, package checks, qualification and downloadable artifacts.

Find Windows instructions in the [Windows build guide](windows/README.md). Run the Debian commands from the Correcte repository root on Debian 13 amd64. Use a disposable Debian VM if you want to keep build dependencies and package installs off your workstation.

## Build the Debian package

Install Rustup for the compiler pinned in the root toolchain file and Node.js 24, then install the native build and packaging tools.

```sh
sudo apt update
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libdbus-1-dev ca-certificates \
  curl cmake binutils dpkg-dev git libvulkan-dev glslc spirv-headers
```

Clone llama.cpp once and check out the engine revision used by Correcte. If you already have a clean checkout at this revision, pass its path to the build script.

```sh
git clone https://github.com/ggml-org/llama.cpp.git ../llama.cpp
git -C ../llama.cpp checkout --detach "$(cat packaging/engine-revision.txt)"
CMAKE_BUILD_PARALLEL_LEVEL=4 ./packaging/build-deb.sh ../llama.cpp
```

The wrapper runs the same three steps as CI. The build script installs the
locked frontend dependencies and builds `ui/dist` before compiling the Tauri
executable.

```sh
packaging/linux/build.sh ../llama.cpp
packaging/linux/stage.sh ../llama.cpp
packaging/linux/debian/package.sh target/dist/linux-x86_64/stage target/debian
```

Staging puts the engine and its shared libraries under `/usr/lib/correcte/` and the app under `/usr/bin/`. The Debian packager copies this tree, calculates the library dependencies and adds Debian metadata. It writes the archive under `target/debian/`. The archive version uses the Cargo version and Debian revision `-1`.

The engine includes portable CPU variants and Vulkan. Staging installs `libggml-vulkan.so` into `backends/`; Correcte loads it explicitly only in automatic mode, so CPU fallback never initializes a GPU driver. Debian installs the Vulkan loader through the generated dependencies. The hardware driver comes from the user's system; no SDK is required at runtime. Third-party header notices are shipped from `packaging/licenses/`.

```sh
package=target/debian/correcte_VERSION-1_amd64.deb
dpkg-deb --info "$package"
dpkg-deb --contents "$package"
```

Replace `VERSION` in the example with the Cargo version used for the build.

The GGUF is downloaded and verified on first launch or read from the explicit `model_path` in the user's configuration. Corrections go to the bundled engine over a private Unix socket.

## Run the automated tests

### Rust tests

On a clean checkout, run `npm ci --prefix ui` and `npm run build --prefix ui`
before the Rust tests. `cargo test --locked` covers the app logic, including
configuration, session transitions, and rejection of incomplete or corrupt
model files. Use `cargo test --locked --offline` once Cargo has cached the
dependencies and `ui/dist` is available.

### Installed package smoke tests

Run the smoke script with Docker and Python 3 on Linux. It installs the generated archive in a disposable Debian 13 amd64 image. With the optional GGUF argument, the script verifies the file against the pinned model and tests the installed engine over its Unix socket. It also launches Correcte in Xvfb, corrects the clipboard fixture and verifies engine cleanup. The containers run without network access after the image build.

```sh
packaging/tests/debian-smoke.sh target/debian/correcte_VERSION-1_amd64.deb \
  /absolute/path/to/qwen2.5-3b-instruct-q4_k_m.gguf
```

## Check the desktop workflow in a VM

Use a Debian 13 amd64 VM with GNOME on X11. Copy in the `.deb` and install it
with `sudo apt install ./correcte_VERSION-1_amd64.deb` from its directory,
using the actual filename. In GNOME Keyboard settings, bind a shortcut such
as `Ctrl+Alt+K` to `/usr/bin/correcte`.

1. Open Correcte with a fresh VM user profile and check that the model starts downloading automatically. The first download needs internet access and about 2.1 GB of storage. To test a failed transfer, disconnect the VM's network during the download, check the error, reconnect, and activate **Retry** in the same window. The Rust tests cover corrupt files separately.
2. Quit Correcte and disconnect the VM's network. In a text editor, copy `She have a dog.`, open Correcte with the GNOME shortcut, correct with `Ctrl+Enter`, and copy with `Ctrl+Shift+C`. Close with `Ctrl+W` and paste in the original editor. Repeat using the window close button. Check that closing during model loading or a correction stops the engine.
3. With two virtual displays, launch from an active app on each display. Move and minimize Correcte, copy new text on the other display, and use the GNOME shortcut again. The same window should return to its previous position with the new text and keyboard focus in the editor.
4. To check a package update, configure a custom GGUF path and shortcuts. Reinstall the same version, then install a higher version. After each operation, compare `config.toml` and the GGUF against their original checksums, then relaunch and try the configured shortcuts.
5. For a release startup check, measure 50 launches with Correcte stopped between runs and system caches in normal use. Time from the GNOME shortcut to the active editor showing the clipboard text. Confirm each run with a keystroke without clicking. Count failures after measured runs when ranking results and check that the 48th result is at most 300 ms.

When finished, shut down the VM and discard its test profile and disk or snapshot. This also removes the model downloaded for that test.

For frontend checks in the installed WebKitGTK window, also follow the
[shared WebView checklist](windows/VALIDATION.md#webview-checks-on-both-platforms).

## Build packages on GitHub Actions

1. Push a branch and open a PR. The **CI** workflow runs tests, builds both packages, and checks their installation. Download **debian-package**, **windows-installer**, and test reports from the run's **Artifacts** section. PRs and pushes to `main` do not download the AI model or publish a release.
2. Before tagging, perform the [manual desktop validation](windows/VALIDATION.md) and Linux VM checks above. Merge the changes and a matching Cargo version update into `main`.
3. Create a new annotated `vMAJOR.MINOR.PATCH` tag on that main commit and push it. The tag must match `Cargo.toml` and `Cargo.lock`. Never move an existing release tag. See the [CI guide](../.github/CI.md#3-publish-a-release-from-a-new-tag) for commands.
4. The same workflow tests and builds the tagged commit, adds real offline model qualification on both platforms, then automatically publishes a GitHub Release with the tested `.deb`, `Setup.exe`, **SHA256SUMS**, and **build-info.txt**. No separate workflow dispatch or draft publication is needed.

The first package releases are unsigned. The Windows installer does not update the app automatically.
