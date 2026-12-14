# Windows port verification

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

## Checks still required

Follow the [qualification checklist](windows/VALIDATION.md) before publishing. In particular:

1. Run the native Windows CI tests, MSVC build, real Inno Setup compilation and installer smokes.
2. Qualify Windows 11 with a standard clean user profile, without Rust, Visual Studio or a separately installed MSVC runtime.
3. Check shortcut focus, minimized restoration, mixed DPI, themes, languages, IME and accessibility on a real Windows desktop.
4. Check first download and retry, correction with the network disconnected, updates and uninstall with model/configuration preserved.
5. Check Debian GNOME/X11 behavior and opening latency on the reference desktop. Xvfb/Openbox does not qualify GNOME-specific focus or performance.
6. Exercise GitHub Actions with a PR and a test tag. Confirm failures block the draft, reruns update drafts only, and published assets remain unchanged.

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
