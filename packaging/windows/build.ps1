[CmdletBinding()]
param([Parameter(Mandatory)][string]$EngineSource)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$EngineSource = (Resolve-Path -LiteralPath $EngineSource).Path
$project = (Resolve-Path "$PSScriptRoot/../..").Path
$revision = (Get-Content -Raw "$PSScriptRoot/../engine-revision.txt").Trim()
if ((git -C $EngineSource rev-parse HEAD) -cne $revision -or
    (git -C $EngineSource status --porcelain --untracked-files=no)) {
    throw "Use an unmodified llama.cpp checkout at $revision."
}
if ($env:VSCMD_ARG_TGT_ARCH -ne 'x64') {
    throw 'Run this script in an x64 Developer PowerShell for Visual Studio.'
}

npm.cmd ci --prefix "$project/ui"
npm.cmd run build --prefix "$project/ui"

$build = "$project/target/dist/windows-x86_64/llama"
if (Test-Path -LiteralPath $build) { Remove-Item -LiteralPath $build -Recurse -Force }
$cmakeFlags = @(
    # ggml-base returns FILE* to llama: all engine DLLs must share the same CRT.
    '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL',
    '-DBUILD_SHARED_LIBS=ON', '-DGGML_NATIVE=OFF', '-DGGML_BACKEND_DL=ON',
    '-DGGML_CPU_ALL_VARIANTS=ON', '-DGGML_OPENMP=OFF',
    '-DGGML_VULKAN=ON', '-DGGML_CUDA=OFF', '-DGGML_HIP=OFF', '-DGGML_SYCL=OFF',
    '-DLLAMA_OPENSSL=OFF', '-DLLAMA_BUILD_UI=OFF', '-DLLAMA_USE_PREBUILT_UI=OFF', '-DLLAMA_BUILD_APP=OFF',
    '-DLLAMA_BUILD_TESTS=OFF', '-DLLAMA_BUILD_EXAMPLES=OFF'
)
cmake -S $EngineSource -B $build -G Ninja @cmakeFlags
cmake --build $build --target llama-server
# The engine receives model and key paths through narrow argv.
mt.exe -nologo -manifest "$PSScriptRoot/engine.manifest" "-updateresource:$build/bin/llama-server.exe;#1"

Push-Location $project
$previousFlags = $env:RUSTFLAGS
try {
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked --target x86_64-pc-windows-msvc --target-dir "$project/target"
} finally {
    $env:RUSTFLAGS = $previousFlags
    Pop-Location
}
