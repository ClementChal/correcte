# Build and test Correcte on Debian

Run these commands from the Correcte repository root on Debian 13 amd64. Use a disposable Debian VM if you want to keep build dependencies and package installs off your workstation.

## Build the Debian package

Install a Rust toolchain that can build the project, then install the native build and packaging tools:

```sh
sudo apt update
sudo apt install build-essential pkg-config libfontconfig-dev ca-certificates \
  curl cmake binutils dpkg-dev git
```

Clone llama.cpp once and check out the engine revision used by Correcte. If you already have a clean checkout at this revision, pass its path to the build script.

```sh
git clone https://github.com/ggml-org/llama.cpp.git ../llama.cpp
git -C ../llama.cpp checkout --detach e5cd6e34ba1070a3e39c49d2388d7f188ef4fe35
CMAKE_BUILD_PARALLEL_LEVEL=4 ./packaging/build-deb.sh ../llama.cpp
```

[The build script](build-deb.sh) compiles the CPU engine with CMake and the Correcte release binary with Cargo. It bundles the engine and its shared libraries under `/usr/lib/correcte/`, installs the app under `/usr/bin/`, and calculates the Debian library dependencies. The archive is written to `target/debian/`. Its version comes from `Cargo.toml` with Debian revision `-1`.

```sh
package=target/debian/correcte_0.1.0-1_amd64.deb
dpkg-deb --info "$package"
dpkg-deb --contents "$package"
```

The GGUF is downloaded and verified on first launch or read from the explicit `model_path` in the user's configuration. Corrections go to the bundled engine over a private Unix socket.

## Run the automated tests

### Rust tests

`cargo test --locked` covers the app logic, including configuration, session transitions, and rejection of incomplete or corrupt model files. Use `cargo test --locked --offline` once Cargo has cached the dependencies.

### Installed package smoke tests

Use a Debian 13 amd64 container with Docker. The test image installs the generated `.deb` and the tools needed by the two smoke tests. Set `model` to the absolute path of an existing Qwen 2.5 3B Instruct Q4_K_M GGUF that the test user can read. The tests mount that file read-only and use disposable containers with networking disabled. Adjust the archive name if the package version changes.

```sh
model=/absolute/path/to/qwen2.5-3b-instruct-q4_k_m.gguf
context=$(mktemp -d)
cp target/debian/correcte_0.1.0-1_amd64.deb "$context/correcte.deb"

docker build -t correcte-smoke -f - "$context" <<'DOCKERFILE'
FROM debian:13-slim
COPY correcte.deb /tmp/correcte.deb
RUN apt-get update && apt-get install -y --no-install-recommends \
    /tmp/correcte.deb xvfb xauth openbox x11-utils xdotool xclip procps \
    iproute2 fonts-dejavu-core \
    && useradd --create-home tester \
    && rm -rf /var/lib/apt/lists/* /tmp/correcte.deb
USER tester
DOCKERFILE
rm -rf -- "$context"
```

Run the [app smoke test](tests/container-smoke.sh). It opens the English interface under Xvfb, corrects `She have a dog.` to `She has a dog.`, and checks that Correcte uses the packaged engine and stops it on close.

```sh
docker run --rm --init --network none \
  --mount "type=bind,source=$model,target=/test-model.gguf,readonly" \
  --mount "type=bind,source=$PWD/packaging/tests,target=/tests,readonly" \
  correcte-smoke xvfb-run -a /tests/container-smoke.sh
```

Run the [engine smoke test](tests/engine-smoke.sh) to send the same correction directly to the packaged engine over its Unix socket. Generate the request from the repository root with Python 3.

```sh
mkdir -p target
python3 - <<'PY' > target/request.json
import json
from pathlib import Path

print(json.dumps({
    "messages": [
        {"role": "system", "content": Path("src/correction/prompts/strict.en.md").read_text(encoding="utf-8")},
        {"role": "user", "content": "She have a dog."},
    ],
    "stream": False,
    "temperature": 0,
}))
PY

docker run --rm --network none \
  --mount "type=bind,source=$model,target=/test-model.gguf,readonly" \
  --mount "type=bind,source=$PWD/packaging/tests,target=/tests,readonly" \
  --mount "type=bind,source=$PWD/target/request.json,target=/request.json,readonly" \
  correcte-smoke /tests/engine-smoke.sh
```

## Check the desktop workflow in a VM

Use a Debian 13 amd64 VM with GNOME on X11. Copy in the `.deb` and install it with `sudo apt install ./correcte_0.1.0-1_amd64.deb` from its directory. In GNOME Keyboard settings, bind a shortcut such as `Ctrl+Alt+K` to `/usr/bin/correcte`.

1. Open Correcte with a fresh VM user profile and check that the model starts downloading automatically. The first download needs internet access and about 2.1 GB of storage. To test a failed transfer, disconnect the VM's network during the download, check the error, reconnect, and activate **Retry** in the same window. The Rust tests cover corrupt files separately.
2. Quit Correcte and disconnect the VM's network. In a text editor, copy `She have a dog.`, open Correcte with the GNOME shortcut, correct with `Ctrl+Enter`, and copy with `Ctrl+Shift+C`. Close with `Ctrl+W` and paste in the original editor. Repeat using the window close button. Check that closing during model loading or a correction stops the engine.
3. With two virtual displays, launch from an active app on each display. Move and minimize Correcte, copy new text on the other display, and use the GNOME shortcut again. The same window should return to its previous position with the new text and keyboard focus in the editor.
4. To check a package update, configure a custom GGUF path and shortcuts. Reinstall the same version, then install a higher version. After each operation, compare `config.toml` and the GGUF against their original checksums, then relaunch and try the configured shortcuts.
5. For a release startup check, measure 50 launches with Correcte stopped between runs and system caches in normal use. Time from the GNOME shortcut to the active editor showing the clipboard text. Confirm each run with a keystroke without clicking. Count failures after measured runs when ranking results and check that the 48th result is at most 300 ms.

When finished, shut down the VM and discard its test profile and disk or snapshot. This also removes the model downloaded for that test.
