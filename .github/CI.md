# CI and releases

CI checks Correcte on Linux and Windows, builds packages, and tests their
installation. Release preparation adds qualification with the real AI model
and creates a GitHub Release draft. Publication remains manual.

## Triggers

| Event | Workflow | Expected result |
| --- | --- | --- |
| Pull request | [CI](workflows/ci.yml), then [Packages](workflows/packages.yml) | Native checks, packages, and installation tests without downloading the model. |
| Push to `main` | [CI](workflows/ci.yml) | Native checks; this path does not trigger packaging. |
| Manual Packages run | [Packages](workflows/packages.yml) | Packages and tests; `qualify` enables AI qualification and defaults to `true`. |
| Push of a `v*` tag | [Draft release](workflows/release.yml) | Tag verification, native checks, qualification, and a release draft. |
| Manual Draft release run from `main` | [Draft release](workflows/release.yml) | The same process for an existing tag supplied as an input. |

The release workflow only accepts `vMAJOR.MINOR.PATCH` tags whose version matches
`Cargo.toml` and whose commit belongs to the history of `main`. A tag such as
`v0.2.0-beta.1` therefore fails this validation.

## 1. Check the code

### Fast local checks

From the repository root, before pushing a CI change:

```bash
bash packaging/tests/ci-preflight.sh v0.1.2
```

The preflight requires Bash, Git, jq, Python 3.11 or newer, `dpkg-deb`,
`sha256sum`, and Actionlint. A missing required tool causes an explicit failure.
On GitHub, the job installs Actionlint 1.7.7 and verifies its archive checksum.
Locally, add Actionlint to `PATH` or specify its executable:

```bash
ACTIONLINT=/chemin/vers/actionlint bash packaging/tests/ci-preflight.sh v0.1.2
```

The tag must exist locally. Another commit can be supplied; the default is
`HEAD`. The check uses a clean Git archive of that commit without changing local
files. It verifies Cargo versions, the supplied tag, shell syntax, and workflows
with Actionlint. Tests call release scripts directly, using real Git repositories
and Debian packages in temporary directories, then controlled API responses for
upload scenarios. Cases include invalid checksums, a moved tag, pagination, API
errors, and refusal to modify a published release.

These checks do not compile Correcte, download the model, or write to GitHub.
They do not replace native builds and tests, or validation of permissions and
real draft visibility with the GitHub token. No shell code is extracted from
YAML, and no custom parser attempts to interpret GitHub Actions expressions.

### Checks on GitHub

The `workflow-checks` job validates release scripts from the workflow commit
(`github.workflow_sha`). Application jobs separately use `source_sha`, when
provided, to test the exact release code. This separation allows an older tag
to be rerun with a corrected workflow, even if the tag does not contain the
workflow's new tests.

The preflight runs before compilation: the `debian` and `windows` jobs wait for
it to succeed. A failure is therefore reported before spending time on a full
native build.

The `debian` and `windows` jobs in `ci.yml` run in parallel:

- **Preparation**: fetch the code, install tools, and restore the Cargo dependency
  cache. Rust is pinned by `rust-toolchain.toml`.
- **Formatting**: `cargo fmt --check` rejects formatting differences.
- **Tests**: `cargo test --locked` runs native tests for the platform.
- **Analysis**: Clippy rejects warnings with `-D warnings`.
- **Build**: compile the application in release mode.

Linux uses Debian 13 in a container. Windows uses the `windows-2022` runner,
MSVC x64, and the statically linked C runtime. Two additional Windows tests check
version capture from a GUI executable and Inno Setup compiler selection. Native
command failures stop the PowerShell step.

On a PR, `workflow-checks`, `debian`, and `windows` must succeed before Packages starts.

## 2. Build and stage files

The `debian-build` and `windows-build` jobs in `packages.yml` independently build
the application and the `llama-server` engine. The engine revision is pinned in
[engine-revision.txt](../packaging/engine-revision.txt).

Each platform separates responsibilities:

| Step | Linux | Windows | Responsibility |
| --- | --- | --- | --- |
| Build | [build.sh](../packaging/linux/build.sh) | [build.ps1](../packaging/windows/build.ps1) | Compile the application and CPU engine. |
| Stage | [stage.sh](../packaging/linux/stage.sh) | [stage.ps1](../packaging/windows/stage.ps1) | Gather executables, libraries, and licenses, then verify versions. |
| Package | [package.sh](../packaging/linux/debian/package.sh) | [package-inno.ps1](../packaging/windows/package-inno.ps1) | Turn staged files into a `.deb` or Windows installer. |

Windows staging also checks executable dependencies, the engine's UTF-8 manifest,
and CPU backends. It produces a bundle with a DLL inventory and a `bundle.json`
manifest containing versions and file checksums. This bundle is independent of
Inno Setup.

Font licenses are collected automatically from `ui/assets/fonts/*-LICENSE.txt`.
When changing fonts, update the assets, Slint references, and corresponding
licenses without changing the scripts. License filenames use ASCII letters,
digits, `_`, `.`, or `-`. Packaging requires at least one license but cannot
verify whether it legally covers a font.

## 3. Test packages

After building, both validation paths run in parallel.

### Debian: `debian-test`

[debian-smoke.sh](../packaging/tests/debian-smoke.sh) installs the `.deb` and its
dependencies in a disposable Debian image. Installed-package checks then run
without networking: application version, engine startup, and engine ownership
by the package.

### Windows: `windows-package`

The job downloads the bundle, installs the verified Inno Setup version, and
explicitly passes its compiler path to the packager.

- [windows-package-smoke.ps1](../packaging/tests/windows-package-smoke.ps1)
  checks rejection of invalid bundles, compiles the installer twice, and verifies
  that the source bundle has not changed.
- [windows-smoke.ps1](../packaging/tests/windows-smoke.ps1) installs the package
  into a path containing spaces and accented characters. It checks installed
  files, current-user registration, shortcuts, and versions.
- The same script tests locked files, obsolete DLL cleanup, retry after blocked
  cleanup, and preservation of user data and the customized shortcut. It ends
  with uninstallation.

The update scenario reinstalls the same version with a simulated previous DLL
inventory. It does not by itself validate migration between two distinct
historical releases.

## 4. Qualify local inference

With `qualify: true`, each platform downloads the approximately 2.1 GB model
defined in [model.env](../packaging/tests/model.env). Tests verify its size and
SHA-256 before use.

- **Linux**: test the engine over a Unix socket, then correct clipboard text in
  the UI under Xvfb and verify that the engine stops when the app closes.
  Test containers have no network access.
- **Windows**: test the installed engine with Unicode paths, HTTP authentication,
  DLL loading from the installation directory, and correction of the fixture
  text. A firewall rule blocks the engine's outbound connections during this test.

PR runs omit this qualification to avoid downloading the model every time.
Release preparation always enables it.

## 5. Gather deliverables

`package-checksums` waits for `debian-test` and `windows-package` to succeed.
It verifies version consistency, calculates `SHA256SUMS`, and writes
`build-info.txt`: version, commit, engine revision, and qualification status.

Artifacts are available on the GitHub Actions run page:

| Artifact | Contents |
| --- | --- |
| `debian-package` | The `.deb` package. |
| `windows-bundle` | Executables, DLLs, licenses, and manifest before installer creation. |
| `windows-installer` | `Correcte-Setup-<version>-x86_64.exe`. |
| `debian-smoke` | Debian package test log. |
| `windows-smoke` | Inno Setup installation, reinstallation, and uninstallation logs. |
| `release-files` | `.deb`, Windows installer, `SHA256SUMS`, and `build-info.txt`. |

Logs are uploaded even after a failure if the files have already been created.
Later steps and success artifacts may be missing if a job fails.

## 6. Prepare a release

The logic lives in `packaging/release/` and can be called from any directory.
Workflows pass parameters and manage permissions and artifacts.

| Script | Arguments | Result |
| --- | --- | --- |
| `verify-tag.sh` | Tag, Git repository, optional push-event SHA | Verify the tag, Cargo versions, and ancestry in `origin/main`; write `tag`, `sha`, and `version` to stdout. |
| `record-packages.sh` | Package directory, application SHA, engine revision, qualification `true` or `false` | Verify names and versions; write checksums and metadata to that directory. |
| `prepare-draft.sh` | Package directory, tag, version, application SHA | Verify files and remote tag, then create or complete the draft. Requires `GH_REPO` and `GH_TOKEN`. |

Metadata and draft jobs retrieve tools at `github.workflow_sha`. The application
SHA is passed separately: the tools' commit must never be recorded in its place
in `build-info.txt`. Script diagnostics go to stderr; no script writes directly
to `GITHUB_OUTPUT`.

`release.yml` runs four jobs in sequence:

1. **`verify-tag`**: verify the tag format, its Cargo version, and its commit.
2. **`test-source`**: call CI on the exact tagged commit.
3. **`qualified-packages`**: build and qualify both packages on that commit.
4. **`draft`**: recheck versions, commit, and checksums, then create or update
   the draft with the four files from `release-files`.

This workflow does not replace an already published release. Before publishing
the draft, follow the [Windows checklist](../packaging/windows/VALIDATION.md)
and the [Linux desktop checks](../packaging/README.md#check-the-desktop-workflow-in-a-vm).
Passing CI does not replace testing focus, shortcuts, clipboard, DPI, IME, and
accessibility on a real desktop.

## Where should changes go?

- **Triggers, runners, job dependencies, and artifacts**: the workflows.
- **Compilation and staging of distributed content**: the `build` and `stage` scripts.
- **Debian package format or installer behavior**: the packagers and
  [correcte.iss](../packaging/windows/inno/correcte.iss).
- **Installed-product checks**: `packaging/tests/`.
- **Local build commands**: the [packaging guide](../packaging/README.md).

To diagnose a failure, start with the first failing job and step. Skipped
downstream jobs are usually a consequence of that failure. Then inspect the
run logs and available test artifacts.
