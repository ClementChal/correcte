# Qualification before publication

Record the build commit, tag, artifact SHA-256, Windows version, architecture, and test results. Confirm both operating systems passed the qualified packaging run and retain its reports.

## Windows 11 x64

Start from a fresh Windows 11 x64 VM and sign in as a standard local user. Use a fresh profile with a space and non-ASCII character in the profile path if available. Use a VM without Rust, Visual Studio, or separately installed MSVC redistributables. Keep the network available for the first download and disable the virtual network adapter for offline inference. The CI worker checks installer mechanics, local CPU DLL loading, and verified GGUF inference, while this VM checks the desktop and runtime environment.

1. Copy the Setup and verify its SHA-256 against SHA256SUMS with Get-FileHash. Run Setup interactively. Confirm no UAC prompt, current-user registration in Installed apps, the default installation under %LOCALAPPDATA%\Programs\Correcte, and the Start menu shortcut. Check the optional desktop shortcut on both a selected and an unselected install. Verify Setup returns to an idle desktop with neither Correcte nor llama-server running.
2. Launch from Start. Confirm first-run progress and verify download retry by disconnecting during transfer, reconnecting, and selecting **Retry**. Check config, logs, and model in the documented Known Folders. Close the app and disable the virtual network adapter.
3. Copy **She have a dog.** in Notepad. Open Correcte from its shortcut, press Ctrl+Enter, and confirm **She has a dog.** Copy with Ctrl+Shift+C and paste in Notepad. Test Ctrl+Z, Ctrl+W, Escape, and the window close button. Confirm Task Manager shows the engine only while Correcte needs it, and that closing during loading or inference stops the engine.
4. Assign a shortcut key through the .lnk properties. Verify two activations reuse the same window and refresh clipboard text. Repeat with the window minimized, on another monitor, and at different scaling factors. Confirm typing works immediately after activation. Test system light/dark theme, a supported display language, and the system animation preference. Check explicit TOML theme, language, and custom shortcuts on relaunch.
5. With Correcte and its engine running, launch the same Setup or a higher-version Setup. Confirm the interactive installer asks you to close them. Try /VERYSILENT /SUPPRESSMSGBOXES /NORESTART with the app running and verify a nonzero exit code and unchanged binaries. Quit Correcte and retry. Confirm successful update, the same shortcut paths, one uninstall entry, and unchanged config/model SHA-256.
6. Uninstall through Installed apps. Confirm the executables, DLLs, Start menu shortcut, optional desktop shortcut, and current-user uninstall entry disappear. Confirm config, model, and logs remain. Reinstall and repeat an offline correction using the preserved model.

Optional scripted installer smoke from a clean standard profile with PowerShell 7 and a previously verified model copied into the VM. Leave the VM offline during this check. Use paths to the installer and extracted Windows bundle from the same run.

```powershell
./packaging/tests/windows-smoke.ps1 -Installer ./Correcte-Setup-0.1.0-x86_64.exe -BundleDirectory ./bundle -ReportDirectory ./reports -Model C:/fixtures/model.gguf
```

The script uses a disposable Unicode installation directory and creates user-data witness files. It locks an obsolete bundle DLL to check that an update reports the cleanup failure, then unlocks it and verifies that a retry removes it and preserves a user-owned DLL. It copies the verified model to a Unicode path, tests HTTP 401 without a key and HTTP 400 with a key from a Unicode path, then runs the correction. Run it on a separate fresh profile or before the interactive steps, then reset the profile.

## Debian 13 amd64 GNOME/X11

Run the [installed package smoke and desktop checks](../README.md#check-the-desktop-workflow-in-a-vm). In addition, compare first-window focus, repeat activation, two-monitor placement, custom shortcuts, system theme, model error/retry, and engine cleanup during correction against the previous Debian build.

## GPU selection and fallback

For GPU qualification on both platforms, use a synthetic correction corpus and record the driver, hardware, engine revision and startup/correction times. Start in default `auto` mode, verify the device actually used, then repeat with `engine_mode = "cpu"` above `[shortcuts]` in `config.toml`. Logs record the requested mode, which alone does not prove GPU use. The standalone engine needs `GGML_BACKEND_PATH` pointing to its installed `backends/` Vulkan module for an explicit GPU diagnostic.

Confirm correction without a GPU or SDK, CPU mode without loading the Vulkan module, bounded automatic failure followed by one CPU attempt, no replay of a failed correction, and CPU retention through first-run **Retry**. Reopening the app must restore automatic selection. Use a disposable engine copy for failure injection; do not damage installed drivers. Startup defaults to 15 seconds per attempt (up to two budgets), separate from the 120-second request timeout. Include cold-storage VM startup: local Docker Desktop qualification observed a CPU load around 25 seconds, so record timeout failures and any explicit timeout override.

## Release workflow checks

Open a test PR and inspect both native CI jobs and the downloaded package artifacts. Run Packages manually with qualification enabled and inspect the real-model smoke reports. Use a test repository or a disposable main-history version/tag to check three release cases.

- A matching tag with green checks produces exactly one draft with both installers, SHA256SUMS, and build-info.txt. Rerunning the same tag updates only those draft assets.
- Force a Windows smoke failure in the test branch. Verify the draft job is skipped and no draft exists for that tag.
- In the test repository, rerun against an already published release. Confirm the draft job refuses changes and asset IDs and hashes remain unchanged.

Publish the production draft only after the clean Windows profile and Debian GNOME/X11 checks pass. Avoid publishing while a run for the same tag is active.
