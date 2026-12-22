# Windows CI review — 2026-12-15

Historical review of the December 15 CI snapshot. The workflow names, draft
publication, and remaining checks below describe that snapshot. For the
current workflow, see [CI and releases](../.github/CI.md) and the
[qualification checklist](windows/VALIDATION.md).

## Scope and evidence

Reviewed `ci.yml`, `packages.yml`, `release.yml`, all Windows build/staging/packaging scripts, and installer/engine qualification scripts. The latest hosted screenshot confirms successful Debian and Windows checks, both bundle builds, Debian installation tests, and native Inno compilation. Windows packaging reached the final shortcut assertion after the lock-handling and DLL-cleanup scenarios. It did not reach uninstall or model qualification.

Earlier fixes addressed separate failures: Git ownership in the Debian container, process lifetime when capturing a Windows GUI executable's version, ambiguous compiler discovery, path spelling in a fixture, and unsupported local constants in Pascal Script. Local contract mocks and compilation alone could not prove the subsequent native installer scenarios. These are distinct evidence levels, not equivalent passing results.

## Findings and corrections

1. **Shortcut test compared input spelling instead of persisted state.** `CTRL+ALT+K` was assigned through WSH, then compared literally after several installations. The assertion could fail for an equivalent returned ordering, without any installer corruption. The test now reloads the shortcut immediately, validates its three key tokens, and records the returned value and file SHA-256. Every subsequent Setup invocation must preserve both. Errors identify the first failing scenario and expected/actual key strings. The Inno shortcut-preservation implementation remains unchanged.
2. **Intermediate Cargo failures could be hidden.** The Windows check step runs several native commands in one PowerShell process. GitHub's `$ErrorActionPreference = 'Stop'` does not by itself turn every native nonzero exit into a terminating error. The preference set inside the separate MSVC script is not a substitute for setting it in the caller. The CI step now explicitly sets `$PSNativeCommandUseErrorActionPreference = $true` before its Cargo commands.

## Pipeline contract reviewed

| Stage | Contract and assessment |
| --- | --- |
| Source checks | Pinned Rust, locked dependencies, formatting, unit tests, Clippy, release build on Debian and Windows; native command failures now explicitly terminate Windows checks. |
| Engine build | Pinned clean engine source; MSVC x64; static runtime; generic and optimized CPU backends; UTF-8 manifest for Unicode paths. |
| Staging | PE dependency traversal, system/runtime checks, file hashes, exact DLL inventory, app/engine versions, flat installer-independent bundle. Hosted staging passed. |
| Installer compilation | Verified Inno download and explicit compiler path; input bundle metadata/hashes/inventory validated; output outside source; compiler invoked twice; source bundle must remain unchanged. Hosted compilation passed. |
| Installed checks | Current-user registration, paths with spaces/accents, shortcuts, installed hashes, executable/inventory locks, failed cleanup journal, retry, unrelated DLL and user-data preservation. Shortcut assertion corrected; remaining native assertions must run. |
| Uninstall | Installed binaries, inventories, shortcuts and registration must disappear; unrelated files and external user data must survive. Not reached in the latest hosted run. |
| Qualification | Optional pinned model size/hash, Unicode model/key paths, engine-local backend modules, HTTP authentication, offline inference with executable egress blocked. Enabled for release and qualifying manual package runs. |
| Release | Exact tagged source tested and packaged before checksums and draft creation; version and main ancestry verified; published releases are not replaced. Publication remains manual. |

## Local checks performed

- Actionlint 1.7.7 accepted all three workflows.
- PowerShell 7.5.4 parsed all 12 packaging scripts without errors.
- A focused check extracted the actual `Run-Setup` function and substituted process/COM results: unchanged persisted shortcut accepted; cleared hotkey rejected; replaced shortcut bytes rejected. Equivalent modifier ordering accepted, missing modifier rejected. These are controlled contract tests, not Windows COM execution.
- Prior ISCC 6.7.0 testing under Wine reproduced the original Pascal error and compiled the corrected complete installer. Wine 10's WSH shortcut hotkey accessor is unimplemented; it cannot establish native COM behavior.

## Remaining proof and limits

- Push these changes and require the complete native `windows-package` job, including uninstall, to pass. Download `windows-smoke` logs if any scenario fails; the shortcut diagnostics now identify when state changes.
- Run Packages with `qualify: true` before release; PR packaging intentionally omits the 2.1 GB model.
- The update scenario reinstalls the same version with simulated prior DLL ownership. It does not prove a transition between two distinct historical release installers.
- GUI focus, clipboard, keyboard activation, DPI, IME and accessibility still require the real-desktop checklist in `windows/VALIDATION.md`. A successful `--version` command does not validate GUI interaction.
- Deprecated Node action-runtime warnings are separate from the observed failure. Action upgrades were not bundled into this behavioral fix.

## Reference documentation

- [GitHub workflow shell/error behavior](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idstepsshell)
- [GitHub hosted runners and fresh job environments](https://docs.github.com/en/actions/concepts/runners/github-hosted-runners)
- [Microsoft PowerShell native-command error preference](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_preference_variables#psnativecommanduseerroractionpreference)
- [Microsoft WSH shortcut creation and hotkey assignment](https://learn.microsoft.com/en-us/troubleshoot/windows-client/admin-development/create-desktop-shortcut-with-wsh)
- [Inno shortcut parameters](https://jrsoftware.org/inno-setup/documentation/topic_iconssection.htm)
- [Inno installation events and custom exit codes](https://jrsoftware.org/inno-setup/documentation/topic_scriptevents.htm)
- [Inno exit-code meanings](https://jrsoftware.org/inno-setup/documentation/topic_setupexitcodes.htm)
- [Wine 10 WSH implementation](https://github.com/wine-mirror/wine/blob/wine-10.0/dlls/wshom.ocx/shell.c)
