# Correcte on Windows

Correcte targets Windows 11 x64 and uses the system Microsoft Edge WebView2 Runtime. Download and run **Correcte-Setup-VERSION-x86_64.exe** from GitHub Releases. Setup installs for the current Windows user in **%LOCALAPPDATA%\Programs\Correcte** and adds a Start menu shortcut. The desktop shortcut is optional. Windows may show a SmartScreen warning because the Setup and app are unsigned.

Open Correcte from Start. On first launch, Correcte downloads and verifies its 2.1 GB model. After that, correction runs offline. To assign a keyboard shortcut, right-click the Correcte shortcut, open **Properties**, then set **Shortcut key**. If Correcte is open, launching the shortcut reuses the active window and reads the clipboard again.

Close Correcte before running a newer Setup. A running copy of Correcte or its engine blocks replacement. To remove the app, use **Settings → Apps → Installed apps → Correcte → Uninstall**. Setup and uninstall preserve these user files.

| Data | Location |
| --- | --- |
| Configuration | `%APPDATA%\Correcte\config.toml` |
| Downloaded models | `%LOCALAPPDATA%\Correcte\models` |
| Logs | `%LOCALAPPDATA%\Correcte\logs` |

## Build on Windows

Install the LunarG Vulkan SDK 1.4.313.2 for compilation and make its `Bin` available in PATH with `VULKAN_SDK` pointing to its root. This version includes the SPIRV-Headers CMake package required by the engine. The CI downloads that pinned SDK and checks its LunarG Authenticode signature before extraction. It does not install GPU drivers or register SDK layers.

The bundle keeps `ggml-vulkan.dll` under `backends/` and includes it in the relative DLL inventory. Correcte loads it explicitly in automatic mode. CPU mode never loads that module. The Vulkan loader (`vulkan-1.dll`) and hardware driver come from the user's GPU driver installation; missing them leaves CPU correction available. No SDK is required on the user's machine. `engine_mode = "cpu"` in `config.toml` forces CPU for troubleshooting.

Install Visual Studio 2022 Build Tools with **Desktop development with C++**, the Windows SDK, Git, Rustup, PowerShell 7.4 or newer, Node.js 24, CMake and Ninja. Use an x64 Developer PowerShell from the repository root. The root toolchain file pins the Rust compiler. The Windows build clears the previous CMake output and builds baseline x64 and CPU-specific backend DLLs. The Rust executable uses a static runtime; the engine DLLs share the dynamic MSVC runtime because they exchange CRT file streams. Staging recursively collects the required x64 runtime DLLs from Visual Studio's `VCToolsRedistDir`, includes them in the bundle inventory and checks the engine's UTF-8 manifest. No separately installed VC redistributable is required. App-local runtime updates require rebuilding and redistributing Correcte.

```powershell
./packaging/windows/enter-msvc.ps1
rustup target add x86_64-pc-windows-msvc
$revision = (Get-Content -Raw packaging/engine-revision.txt).Trim()
git clone https://github.com/ggml-org/llama.cpp.git ../llama.cpp
git -C ../llama.cpp checkout --detach $revision
$env:CMAKE_BUILD_PARALLEL_LEVEL = '4'
./packaging/windows/build.ps1 -EngineSource ../llama.cpp
$version = ((cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).packages | Where-Object name -EQ 'correcte').version
./packaging/windows/stage.ps1 -Application target/x86_64-pc-windows-msvc/release/correcte.exe -EngineDirectory target/dist/windows-x86_64/llama/bin -EngineSource ../llama.cpp -Version $version -EngineRevision $revision
```

To package a staged bundle on any Windows build machine, install the pinned Inno Setup 6.7.0. Add ISCC.exe to PATH for a custom Inno install location. Copy or download the whole bundle directory. The packager verifies the target, metadata, notices, DLL inventory, and file hashes before invoking ISCC. Setup preserves the prior inventory until it removes obsolete bundle DLLs. If a DLL is locked, close the program that holds it and run Setup again.

```powershell
./packaging/windows/package-inno.ps1 -BundleDirectory target/dist/windows-x86_64/bundle -OutputDirectory dist
```

The build script installs the locked frontend dependencies with Node.js 24
and builds `ui/dist` before Cargo embeds it. For a development build, run
`npm.cmd ci --prefix ui` and `npm.cmd run build --prefix ui` before running
Cargo. A debug executable looks for `llama-server.exe` beside itself, then
falls back to `PATH` if that file is absent. Keep the engine libraries with
the engine executable.

The same bundle can be used to rebuild Setup without Cargo, CMake, or llama.cpp source. GitHub Actions downloads Inno Setup upstream and checks the published installer hash. Qualify the result on a fresh Windows 11 profile before release. See the [Windows and Debian validation guide](VALIDATION.md) in the repository.

CI passes the exact compiler path returned by the verified Inno installation. For a local build, use `-CompilerPath 'C:/path/to/ISCC.exe'` to select an installation explicitly. Without this option, the packager selects the first `ISCC.exe` in PATH, then checks the standard Inno Setup 6 location. An invalid explicit path causes an error instead of falling back to another compiler.
