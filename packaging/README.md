# Build and qualify Correcte

See the [CI and release guide](../.github/README.md) for workflow triggers, build
stages, package checks, qualification and downloadable artifacts.

Find Windows instructions in the [Windows build guide](windows/README.md). Run the Debian commands from the Correcte repository root on Debian 13 amd64. Use a disposable Debian VM if you want to keep build dependencies and package installs off your workstation.

## Build the Debian package

Install Rustup for the compiler pinned in the root toolchain file, then install the native build and packaging tools.

```sh
sudo apt update
sudo apt install build-essential pkg-config libfontconfig-dev ca-certificates \
  curl cmake binutils dpkg-dev git
```

Clone llama.cpp once and check out the engine revision used by Correcte. If you already have a clean checkout at this revision, pass its path to the build script.

```sh
git clone https://github.com/ggml-org/llama.cpp.git ../llama.cpp
git -C ../llama.cpp checkout --detach "$(cat packaging/engine-revision.txt)"
CMAKE_BUILD_PARALLEL_LEVEL=4 ./packaging/build-deb.sh ../llama.cpp
```

The wrapper runs the same three steps as CI.

```sh
packaging/linux/build.sh ../llama.cpp
packaging/linux/stage.sh ../llama.cpp
packaging/linux/debian/package.sh target/dist/linux-x86_64/stage target/debian
```

Staging puts the engine and its shared libraries under `/usr/lib/correcte/` and the app under `/usr/bin/`. The Debian packager copies this tree, calculates the library dependencies and adds Debian metadata. It writes the archive under `target/debian/`. The archive version uses the Cargo version and Debian revision `-1`.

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

Run the smoke script with Docker and Python 3 on Linux. It installs the generated archive in a disposable Debian 13 amd64 image. With the optional GGUF argument, the script verifies the file against the pinned model and tests the installed engine over its Unix socket. It also launches Correcte in Xvfb, corrects the clipboard fixture and verifies engine cleanup. The containers run without network access after the image build.

```sh
packaging/tests/debian-smoke.sh target/debian/correcte_0.1.0-1_amd64.deb \
  /absolute/path/to/qwen2.5-3b-instruct-q4_k_m.gguf
```

## Check the desktop workflow in a VM

Use a Debian 13 amd64 VM with GNOME on X11. Copy in the `.deb` and install it with `sudo apt install ./correcte_0.1.0-1_amd64.deb` from its directory. In GNOME Keyboard settings, bind a shortcut such as `Ctrl+Alt+K` to `/usr/bin/correcte`.

1. Open Correcte with a fresh VM user profile and check that the model starts downloading automatically. The first download needs internet access and about 2.1 GB of storage. To test a failed transfer, disconnect the VM's network during the download, check the error, reconnect, and activate **Retry** in the same window. The Rust tests cover corrupt files separately.
2. Quit Correcte and disconnect the VM's network. In a text editor, copy `She have a dog.`, open Correcte with the GNOME shortcut, correct with `Ctrl+Enter`, and copy with `Ctrl+Shift+C`. Close with `Ctrl+W` and paste in the original editor. Repeat using the window close button. Check that closing during model loading or a correction stops the engine.
3. With two virtual displays, launch from an active app on each display. Move and minimize Correcte, copy new text on the other display, and use the GNOME shortcut again. The same window should return to its previous position with the new text and keyboard focus in the editor.
4. To check a package update, configure a custom GGUF path and shortcuts. Reinstall the same version, then install a higher version. After each operation, compare `config.toml` and the GGUF against their original checksums, then relaunch and try the configured shortcuts.
5. For a release startup check, measure 50 launches with Correcte stopped between runs and system caches in normal use. Time from the GNOME shortcut to the active editor showing the clipboard text. Confirm each run with a keystroke without clicking. Count failures after measured runs when ranking results and check that the 48th result is at most 300 ms.

When finished, shut down the VM and discard its test profile and disk or snapshot. This also removes the model downloaded for that test.


## Build packages on GitHub Actions

1. Push a branch from Linux and open a PR. In the **CI** run, inspect both native jobs and the Windows package job. The success artifacts include **windows-bundle**, **windows-installer** and **release-files**. The PR runs smoke tests without downloading the model.
2. Run **Packages → Run workflow** on the branch with qualification enabled to download the pinned model and run offline inference on both operating systems. Download the packages and reports from the completed run. GitHub requires sign-in and repository read access for workflow artifact downloads. Dispatching a workflow requires repository write access and a workflow present on the default branch.
3. After merge and version bump, create an annotated tag on the tested main commit matching the Cargo version, for example `git tag -a v0.1.0 -m 'Correcte 0.1.0'`. Push it with `git push origin v0.1.0`. Use tag protection rules to restrict who can create or change release tags. To repeat an existing tag build, dispatch **Draft release** from main with that tag.
4. The tag workflow verifies the exact source SHA, runs both native checks, qualifies both packages and creates or updates a release draft. The draft includes **SHA256SUMS** and **build-info.txt**. Check the SHA-256 files and run the [manual desktop validation](windows/VALIDATION.md) before publishing from GitHub Releases. Release editors can access the draft while it is private.

The first package releases are unsigned. The Windows installer does not update the app automatically.
