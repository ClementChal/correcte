# CI and releases

[ci.yml](workflows/ci.yml) is the only workflow. It runs on pull requests,
pushes to `main`, and pushes of `v*` tags. Every job uses the triggering commit;
there are no reusable workflows, separate source revisions, or manual release inputs.

| Event | Tests | Packages and installation checks | Model qualification | Publish release |
| --- | --- | --- | --- | --- |
| Pull request | Linux and Windows | `.deb` and `Setup.exe` | No | No |
| Push to `main` | Linux and Windows | `.deb` and `Setup.exe` | No | No |
| Push of a `vMAJOR.MINOR.PATCH` tag | Linux and Windows | `.deb` and `Setup.exe` | Both platforms | Automatically after all checks pass |

## 1. Test

`workflow-checks` runs the fast local preflight before native jobs start. It checks
workflow syntax with pinned Actionlint 1.7.7, shell syntax, Cargo version consistency,
and the release helper tests. For tags it also checks the tag format, version,
identity with the checked commit, and membership in the history of `origin/main`.
Errors stop the workflow before expensive builds.

The `debian` and `windows` jobs run in parallel. Each uses Node.js 24 and
`npm ci` with the frontend lockfile, then builds the frontend with its
TypeScript checks before running Rust formatting, tests, and Clippy with
warnings treated as errors. The Rust build needs `ui/dist` to embed the
frontend. Linux uses Debian 13 and the WebKitGTK development libraries.
Windows uses Windows Server 2022 and MSVC x64. The
[`rust-toolchain.toml`](../rust-toolchain.toml) file pins Rust. Windows also tests
GUI version capture and Inno compiler selection.

## 2. Build packages

Both package jobs wait for both native test jobs. The packaging scripts
rebuild the frontend before compiling the application in release mode.
They also build the CPU/Vulkan engine pinned in
[engine-revision.txt](../packaging/engine-revision.txt).

- `debian-build`: compile, stage files, create the `.deb`, and upload `debian-package`.
- `debian-test`: download that package and test its installation in a disposable
  Debian container without networking. This separate Ubuntu job provides Docker.
- `windows-package`: compile, stage the bundle, verify CRT streams across engine
  DLLs, build the Inno Setup installer, and test installation, reinstallation,
  shortcuts, data preservation, and uninstallation. Build and packaging share
  one runner; no intermediate Windows bundle transfer is needed.

Platform build, staging, and package scripts remain separate in `packaging/linux/`
and `packaging/windows/`. Inno Setup consumes the staged bundle; replacing it
still does not require changing the application or engine build.

Font licenses are collected from `ui/assets/fonts/*-LICENSE.txt`. Updating fonts
and their licenses does not require changing the workflow.

On tags, installation tests also download the approximately 2.1 GB model from
[model.env](../packaging/tests/model.env), verify its size and checksum, and run
real offline inference. Linux checks engine and UI correction inside containers
without networking. Its Xvfb/Openbox smoke test checks correction, copy, undo,
focus on reactivation, and engine shutdown on close. Windows checks Unicode
paths, authentication, installed DLLs, and inference with outbound engine
traffic blocked. Qualification failures prevent publication.

Packages and reports appear under **Actions → CI → the run → Artifacts**:

| Artifact | Contents |
| --- | --- |
| `debian-package` | `correcte_<version>-1_amd64.deb` |
| `windows-installer` | `Correcte-Setup-<version>-x86_64.exe` |
| `debian-smoke` | Debian installation and qualification log |
| `windows-smoke` | Windows installation and qualification reports |

Artifacts are ZIP downloads; extract them to obtain the installer or Debian package.
Reports are uploaded after failures when the underlying files exist.

## 3. Publish a release from a new tag

After merging a version change into `main`, use an unused version whose value
matches both `Cargo.toml` and the Correcte entry in `Cargo.lock`:

```bash
git switch main
git pull --ff-only origin main
git tag -a vX.Y.Z -m "Correcte vX.Y.Z"
git push origin vX.Y.Z
```

Run each command only after the previous one succeeds. Replace `X.Y.Z` with the
actual version. Keep release tags immutable: do not move an old tag to new code.
The tagged commit must contain this workflow. Older tags retain their old workflows.

The tag starts the same tests and builds as a PR, with model qualification enabled.
The final `release` job downloads the two packages from this exact run, without
rebuilding. `record-packages.sh` checks their versions and names, then writes
`SHA256SUMS` and `build-info.txt` with the commit, engine revision, and qualification
status. `publish.sh` checks metadata and checksums before invoking
[`gh release create`](https://cli.github.com/manual/gh_release_create) with the
four files, generated release notes, and `--verify-tag`.

Publication is automatic: there is no draft approval step. Only this final job has
`contents: write`. PRs and ordinary branch pushes cannot publish releases.
The workflow does not update existing releases or overwrite their assets.
For a transient failure, rerun failed jobs on the same commit. If creation/upload
partially succeeded, inspect Releases before retrying. The workflow has no
custom repair or retry loop. For a code change, use a new version and tag.

Desktop checks such as focus, clipboard, display scaling, IME, and accessibility
still need a real machine. Follow the [Windows checklist](../packaging/windows/VALIDATION.md)
and [Linux desktop checks](../packaging/README.md#check-the-desktop-workflow-in-a-vm)
before tagging a release. The installer is unsigned and has no automatic updater.

## Verify locally before pushing

From the repository root:

```bash
ACTIONLINT=/path/to/actionlint bash packaging/tests/ci-preflight.sh
npm ci --prefix ui
npm run build --prefix ui
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The preflight requires Bash, Git, Python 3.11+, `dpkg-deb`, `sha256sum`, and
Actionlint. Add Actionlint to `PATH` instead of setting `ACTIONLINT` if preferred.
Supply a local tag as an optional argument to validate a release candidate:
`bash packaging/tests/ci-preflight.sh vX.Y.Z`. It must point to `HEAD` and belong
to `origin/main`. The default checks the working tree, including uncommitted CI edits.

Tests call production release helpers with temporary Git repositories and real
Debian package fixtures. Publication tests simulate only the GitHub CLI call:
invalid metadata or files must fail before it is invoked. No local preflight
publishes a release, downloads the model, or compiles the application.

For native packaging and qualification commands, see the
[packaging guide](../packaging/README.md). Linux cannot validate native MSVC,
Windows installer behavior, or GitHub token permissions. Those remain checks for
the hosted run; local success does not prove them.
