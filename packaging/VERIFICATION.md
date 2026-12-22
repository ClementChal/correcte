# Windows port verification

This file records past verification runs. For current Tauri build commands,
release procedures, and desktop acceptance checks, see the
[build guide](README.md), [CI and releases](../.github/CI.md), and the
[qualification checklist](windows/VALIDATION.md).

## Single CI workflow — 2026-12-16

The current flow replaces the three nested workflows and draft lifecycle with one
`ci.yml`: native tests, packages and installation checks, then automatic publication
only for version tags after real-model qualification. Every job uses the triggering
commit. Package compilation is no longer repeated in the unit-test jobs; Windows
build and installer validation share one runner. Older sections below record
historical implementations, not the current release procedure. See
[CI and releases](../.github/CI.md).

Local evidence for this change:

- Actionlint with ShellCheck, direct ShellCheck on the release helpers, shell syntax,
  Rust formatting, Clippy with warnings denied, and all 57 Linux unit tests passed.
  Unix socket tests needed execution outside the socket-restricting sandbox.
- Tag and package fixtures passed, including annotated/lightweight tags, invalid
  versions, mismatched commits, lock versions, commits outside main, package headers,
  file names, and checksums. Eight publication cases passed against the actual helper
  with only the external GitHub CLI call simulated. Invalid files/metadata fail before
  that call; existing-release/API failures propagate without update attempts.
- A clean temporary copy of the complete candidate passed the tag preflight. A
  working-tree Cargo version mismatch was rejected. Removing the qualification
  metadata check in an isolated copy made publication tests fail as expected.
- The production Linux build, staging and Debian packaging completed on Debian 13
  with the pinned engine checkout and cached dependencies. The resulting 0.1.2
  package passed installation, real-model engine inference and UI correction inside
  disposable Docker containers without networking. The UI returned `She has a dog.`
  and its engine stopped after closing the application.
- No live release was created, updated, or published. Native Windows execution,
  hosted artifact transfer, and GitHub token permissions still require the first
  hosted run. The existing native Windows/CRT and offline qualification scripts
  remain in the workflow; no qualification test was disabled.

Implementation branch: `feat/windows-port-ci`. These results describe local verification of the port. They do not certify a native Windows build or an executed GitHub Actions run.

## Checks completed

- Rust formatting and Linux Clippy with warnings denied passed.
- The Linux test suite passed 57 tests, including common protocol, model integrity, cancellation, configuration, session and native adapter cases. Unix socket tests require permission to bind local sockets.
- All Windows MSVC application and test targets passed cross-target Clippy with warnings denied. This checks types and lints; it does not link or execute Windows programs.
- The refactored Debian build completed on Debian 13 amd64, including a clean llama.cpp CPU build at the pinned revision. The resulting package contains the application, engine, CPU backends and license notices.
- The installed package passed the Debian Docker smoke with networking disabled. Both the engine and the Xvfb/Openbox application corrected the real-model fixture. The application used the packaged engine despite a decoy in PATH and stopped it on close.
- A separate isolated X11 application check passed correction, copy, undo, secondary activation with clipboard reload, one-engine behavior and shutdown. It was repeated inside a network namespace without external networking. Logs excluded the synthetic input.
- Actionlint 1.7.12 and the shell and PowerShell syntax checks passed. PowerShell was checked with version 7.7.1.
- Portable Windows bundle checks rejected incomplete and incompatible bundles and confirmed that repeated packaging leaves the source bundle unchanged, using a simulated ISCC executable.
- A simulated GitHub API validated draft creation and repeat uploads, and rejection of published releases and unqualified artifacts. No GitHub publication or tag was performed.

## Independent review fixes

- Windows HTTP now uses Hyper on an explicitly connected Tokio socket. Its exact server-side TCP tuple and process ID are checked before any HTTP bytes. The socket is retained for the request, avoiding a port-replacement race between validation and transmission. Reqwest was replaced only inside this adapter.
- Added Windows regressions for replacement listeners receiving no confidential bytes, failed preparation cleanup, and engine restart after a conflict or exit.
- Windows subprocesses inherit an editor-owned kill-on-close Job at process creation, before assignment to their individual Jobs. Tests cover abrupt editor exit, including the suspended startup interval.
- Activation retries a vanished Windows pipe server within its bounded startup deadline while retaining executable and logon identity checks.

- The Windows engine build embeds a UTF-8 executable manifest so the pinned C++ engine can open model and key-file paths outside the default Windows code page. The installed engine smoke exercises those paths.
- Windows engine builds start from a clean output directory; CI does not restore cached engine executables or DLLs. Updates remove obsolete DLLs only from the prior validated ownership inventory. A flushed, atomically replaced pending inventory preserves ownership through failed cleanup; a locked-DLL retry is covered by the native installer smoke.
- The log-directory lock explicitly unlocks before closing, including when a duplicate descriptor remains open. A deterministic regression covers this case. The Linux activation test waits for bounded kernel socket release after concurrent fork/exec instead of assuming immediate release.

The Windows regressions have been cross-checked, not executed natively.

## Design choices

- One application crate and capability-specific adapters keep native details outside session and protocol logic. Work was grouped by subsystem on a dedicated local branch to avoid overlapping edits; the branch remains available for review.
- Hyper replaced Reqwest inside the Windows adapter to validate the actual connected socket before sending confidential data. Reverting that choice requires equivalent socket-ownership protection.
- The flat Windows bundle is independent of Inno Setup. A future installer can consume it without changing application code, but must preserve existing installation identity and ownership cleanup during migration.
- Windows engine outputs are rebuilt rather than accepted from a binary cache. This costs build time and avoids trusting unvalidated DLLs.
- Installer cleanup retains a durable ownership journal until completion. Unknown user files and all external model/configuration data remain outside deletion scope.

## Checks still required at the time of the Windows port

This list records what was pending after the initial port. Use the current
[qualification checklist](windows/VALIDATION.md) before publishing.

1. Run the native Windows CI tests, MSVC build, real Inno Setup compilation and installer smokes.
2. Qualify Windows 11 with a standard clean user profile, without Rust, Visual Studio or a separately installed MSVC runtime.
3. Check shortcut focus, minimized restoration, mixed DPI, themes, languages, IME and accessibility on a real Windows desktop.
4. Check first download and retry, correction with the network disconnected, updates and uninstall with model/configuration preserved.
5. Check Debian GNOME/X11 behavior and opening latency on the reference desktop. Xvfb/Openbox does not qualify GNOME-specific focus or performance.
6. Exercise GitHub Actions with a PR and a test tag. The original port used draft releases. The [current workflow](../.github/CI.md#3-publish-a-release-from-a-new-tag) publishes after qualification and refuses to replace assets on an existing release.

The installer is unsigned and automatic updates are outside this version's scope. No Arch, Wayland or macOS support is declared by this verification.

## CI packaging regressions — 2026-12-13

- The first hosted Debian packaging run failed at the maintainer lookup with Git exit 128 (dubious repository ownership). The packaging script now trusts only its own resolved repository path for that single Git command, without modifying global Git configuration. With global/system config disabled and `GIT_TEST_ASSUME_DIFFERENT_OWNER=1`, the original package command failed with 128; the corrected command generated the Debian package with its version and maintainer intact.
- Windows staging reported a closed stdout pipe and then an executable still locked during cleanup. App version reads now use an explicitly owned process with redirected stdout/stderr, a bounded wait, and an exit-code check. Both staging and installed-app validation use the same reader. Temporary-bundle cleanup no longer masks the original failure.
- `packaging/tests/windows-version-smoke.ps1` builds a delayed version fixture, checks successful output, verifies the executable can immediately be renamed, and checks propagation of a failing exit code and stderr. This passed locally under PowerShell on Linux, as did reading the real Linux application version. On Windows the fixture is compiled with the GUI subsystem to exercise the failing CI case. That native check is now part of the Windows CI job and still needs a hosted rerun.
- Actionlint, PowerShell syntax analysis and whitespace checks passed after these changes. The Node.js deprecation warning in the hosted logs was separate from the two packaging failures.
- A later hosted run reached Windows installer creation but failed because discovery returned two `ISCC.exe` paths, which the invocation treated as a single command. CI now exports the exact verified compiler path as a step output and passes it explicitly to the packager. Local discovery selects one executable in PATH order; an invalid explicit path fails without fallback.
- `packaging/tests/inno-compiler-smoke.ps1` first failed against the former multi-result resolver, then passed with the correction. It covers competing executable paths, explicit-path precedence and missing/directory rejection. The regression is included in Windows CI. Portable staging and package-contract checks also passed; with a failing mock compiler first in PATH, both packaging invocations used the explicitly selected mock compiler. These checks do not execute native Inno Setup.
- The next Windows run passed GUI version capture but stopped in the compiler test's fixture-discovery assertion. The fixture mixed provider-built paths with raw slash-concatenated PATH entries and compared their string representations. The test now builds native directory paths and normalizes both expected and discovered paths through `Resolve-Path`. A local reproduction confirmed that discovery can preserve `/./`, making raw comparison fail for the same file. The regression now checks this equivalent spelling explicitly; it still requires two distinct discovered executables and does not skip the assertion. The updated test and PowerShell/workflow checks passed locally. A Windows rerun is still required.

## Inno Setup compilation regression — 2026-12-14

- The hosted Windows checks and bundle build passed, but ISCC 6.7.0 rejected a local `const` block at installer line 69 with `'BEGIN' expected`. Both local constant blocks now use the global `[Code]` constant section; installer behavior is unchanged.
- Reproduced the exact line-69 error and exit code 2 with the official ISCC 6.7.0 under Wine 10 in an isolated Debian container. The compiler installer SHA-256 matched the value pinned in `install-inno-ci.ps1`. The corrected complete script compiled successfully (exit 0) and generated `Correcte-Setup-0.1.0-x86_64.exe` using a minimal fixture payload. Whitespace validation passed.
- The existing `windows-package-smoke.ps1` compiles this same complete script twice against the real bundle in CI. The local Wine check proves compilation, not native installation, upgrade, DLL cleanup, or uninstallation. Those checks still require the Windows packaging job to pass.

## Engine CRT boundary correction — 2026-12-15

- Hosted release run `49554751698`, Windows job `152606999679`, passed installer creation and the shortcut checks, then exited with `0xC0000409` during model loading. It enabled qualification, unlike PR packaging. This establishes a native fail-fast but not its subcode or stack trace.
- Source inspection at engine revision `e5cd6e34ba1070a3e39c49d2388d7f188ef4fe35` found an invalid CRT boundary: `ggml/src/ggml.c`, `ggml_fopen`, opens a `FILE*` inside `ggml-base.dll`; `src/llama-mmap.cpp`, `llama_file::impl::init_fp`, consumes that stream with `_fseeki64`/`_ftelli64` in `llama.dll`. The former `/MT` engine build gave those DLLs separate CRT instances. Microsoft documents this exact class of file-stream error: [CRT objects across DLL boundaries](https://learn.microsoft.com/en-us/cpp/c-runtime-library/potential-errors-passing-crt-objects-across-dll-boundaries).
- The engine now uses `/MD` throughout its CMake build. Rust's separate executable remains statically linked. Staging follows VC runtime imports recursively from the toolchain's x64 redistributable directory, validates their PE architecture, hashes them, and records them in the same ownership inventory as the engine DLLs. It fails on missing redistributables instead of relying on the runner's installed runtime. Windows provides the UCRT; application-local VC runtime updates require a new application distribution. See [Microsoft deployment guidance](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files).
- New native `windows-crt-smoke.ps1` compiles a `/MD` consumer against the actual staged `ggml-base.dll`, exercising open, seek, tell, read and close across that boundary before uploading the bundle. This catches the CRT problem without downloading a model. The real model qualification remains mandatory for releases, with Unicode paths, CPU backend loading, authentication, egress blocking and exact correction assertions intact. It additionally checks loaded VC runtime locations. Complete engine stdout/stderr are retained in the test reports on failure.
- Local checks passed: recursive runtime collection using controlled dependency output, copied-file hash equality, inventory inclusion, rejection of missing transitive runtime DLLs, PowerShell syntax, Actionlint and whitespace validation. These are contract checks under PowerShell on Linux, not native PE execution.
- Native compilation of the new probe and the model-loading regression must still pass on Windows. The source-level CRT defect is established, but attributing the hosted fail-fast exclusively to it requires native before/after execution or a crash dump. No test was disabled and no successful Windows qualification is claimed here.

## Draft creation response — 2026-12-16

- Release run `49754243468` passed qualified packaging, then created a draft URL and stopped before asset upload. The script immediately listed releases again and reported the combined "published or ambiguous" error. That message did not establish publication; the list response was not logged.
- New drafts now use the JSON object returned by the REST creation request instead of depending on immediate visibility in a subsequent list. Existing releases still undergo uniqueness checks. Both paths verify draft state and tag association, including before each asset upload. No published release is overwritten.
- `packaging/tests/release-draft-smoke.sh` exercises the actual workflow block against controlled GitHub responses. The old block fails when the list stays stale after creation. The corrected block passes six scenarios: fresh draft with stale listing, existing draft, published release rejection, duplicate rejection, wrong-tag rejection, and rejection if publication happens before upload. This regression runs in the Debian CI job. Actionlint and whitespace checks passed; no release was created, uploaded or published during local validation.
- The updated workflow still requires a hosted run. After merging it, dispatch **Draft release** from `main` with the existing `v0.1.2` tag; rerunning the old failed execution would retain its old workflow definition.

## Workflow scripts versus tagged source — 2026-12-16

- The next release replay failed before Rust tests: the new CI definition ran `release-draft-smoke.sh` after checking out the older `source_sha`, where that script did not exist. This was an integration defect in the draft fix, not a missing file in the release tag.
- Workflow regressions now run in a separate `workflow-checks` job with checkout pinned to `github.workflow_sha`. Debian and Windows application jobs retain their tagged `source_sha`. PR packaging requires all three checks. No existence-based skip was added, and full release qualification is unchanged.
- Reproduced exit 127 from a clean archive of `v0.1.2`; the same six draft scenarios pass from a clean workflow-source archive. Actionlint and whitespace validation pass for the separated jobs. The GitHub contexts documentation defines `workflow_sha` as the workflow file's commit, and local reusable workflows use the caller's commit: [GitHub context](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts), [reusable workflows](https://docs.github.com/en/actions/reference/workflows-and-actions/reusing-workflow-configurations).
- Hosted validation remains required. Merge the fix, then dispatch Draft release from main with tag `v0.1.2`; do not move the tag or rerun the previous workflow definition.

## Local release preflight — 2026-12-16

- The review found that the original draft mock exercised only the final release-list/upload block, assuming artifact metadata, checksums and tag identity were already correct. It now executes the full production step, including those checks, against fixture package files and controlled API responses.
- Sixteen scenarios pass: new/existing drafts, lightweight tags, paginated lists, published/duplicate/wrong-tag releases, publication before upload, a moved tag, corrupt or missing packages, unqualified builds, version/commit mismatches, API failure and upload failure. Invalid artifact/tag cases must fail before release creation or asset upload. Upload failures stop subsequent uploads.
- `ci-preflight.sh` validates a clean Git archive of the requested app revision against the current workflow entry-point scripts, checks Cargo versions and optional tag/version consistency, parses shell syntax, runs Actionlint when provided, and runs all draft cases. It requires the workflow-check job to use `github.workflow_sha`. It makes no GitHub writes and performs no compilation.
- Both the actual `v0.1.2` revision and HEAD pass locally in approximately one second with Actionlint. An isolated repository copy with a workflow entry point absent from the old tag fails as expected; wiring workflow checks to the old source also fails. Native jobs now depend on the preflight rather than starting in parallel with it.
- The existing successful native CRT/model qualification remains the evidence for the Windows engine. No new native build was necessary for these CI-only edits. Real GitHub authentication, draft visibility, API behavior and the final upload still require hosted integration validation; local mocks do not prove them. No claim is made that all future pipeline failures are impossible.

## Release script extraction — 2026-12-16

- Extracted tag verification, package metadata generation and draft preparation into `packaging/release/`. Workflows only pass explicit inputs and adapt tag outputs to `GITHUB_OUTPUT`. Metadata and draft jobs check out the workflow revision; package metadata receives the application SHA explicitly and reads the engine revision from that application commit. Publication stays manual.
- Removed shell extraction and path scanning of YAML from local checks. Tests call the production scripts directly, with real temporary Git repositories and Debian packages. The draft tests consume metadata generated by the production package recorder, with only GitHub API calls simulated.
- Verified annotated and lightweight tags, missing and wrong-version tags, push-event mismatch, Cargo lock mismatch, commits outside main, and a source tree without release tooling. Verified real package headers/checksums, preservation of the supplied application SHA, true/false qualification, and missing/duplicate/incompatible package sets. Existing 16 draft/upload scenarios pass, including failure before remote writes for invalid inputs.
- The preflight passes against the actual `v0.1.2` tag using current tooling, from directories containing spaces and from outside the repository. Removing checksum validation in an isolated copy makes the regression fail. Actionlint with ShellCheck enabled, direct ShellCheck on the changed scripts, and whitespace validation pass. Actionlint is now required; CI installs version 1.7.7 with its pinned archive SHA-256 rather than silently skipping YAML validation.
- Application code, native build settings and qualification tests are unchanged. Existing successful native model qualification remains applicable to the unchanged engine fix. Actual GitHub token permissions and draft/asset API operations require a hosted run; no live release was created, modified or published during local checks.
