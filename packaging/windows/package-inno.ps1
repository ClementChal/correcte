[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BundleDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$CompilerPath
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$bundle = (Resolve-Path -LiteralPath $BundleDirectory).Path
$manifest = Get-Content -Raw -LiteralPath "$bundle/bundle.json" | ConvertFrom-Json -AsHashtable
if ($manifest.version -isnot [string] -or $manifest.version -cnotmatch '^\d+\.\d+\.\d+$' -or
    $manifest.target -cne 'x86_64-pc-windows-msvc' -or
    $manifest.engine_revision -cnotmatch '^[0-9a-f]{40}$' -or
    $manifest.files -isnot [System.Collections.IDictionary]) {
    throw 'Invalid or incompatible bundle metadata.'
}
$required = @(
    'correcte.exe', 'llama-server.exe', 'ggml-cpu-x64.dll', 'backends/ggml-vulkan.dll', 'README.md', 'engine-dlls.txt',
    'licenses/llama.cpp-LICENSE', 'licenses/llama.cpp-LICENSE-jsonhpp',
    'licenses/llama.cpp-LICENSE-httplib', 'licenses/Vulkan-Headers-LICENSE', 'licenses/SPIRV-Headers-LICENSE'
)
foreach ($file in $required) {
    if (-not $manifest.files.Contains($file)) { throw "Required file missing from manifest: $file." }
}
if (-not @($manifest.files.Keys | Where-Object { $_ -cmatch '^licenses/fonts/[\w.-]+-LICENSE\.txt$' }).Count) {
    throw 'Bundle contains no font licenses.'
}
$entries = @(Get-ChildItem -LiteralPath $bundle -Recurse -Force)
if ($entries.Where({ $_.Attributes -band ([IO.FileAttributes]::Hidden -bor [IO.FileAttributes]::ReparsePoint) }).Count) {
    throw 'Bundle contains a hidden file or filesystem link.'
}
$manifestPath = Join-Path $bundle 'bundle.json'
$payload = @($entries.Where({ -not $_.PSIsContainer -and $_.FullName -ne $manifestPath }))
if ($payload.Count -ne $manifest.files.Count) { throw 'Bundle differs from its manifest.' }
foreach ($file in $payload) {
    $relative = [IO.Path]::GetRelativePath($bundle, $file.FullName).Replace('\', '/')
    if ($relative -cnotmatch '^(correcte\.exe|llama-server\.exe|README\.md|engine-dlls\.txt|backends/ggml-vulkan\.dll|[A-Za-z0-9][A-Za-z0-9_.-]*\.dll|licenses/[\w.-]+|licenses/fonts/[\w.-]+-LICENSE\.txt)$' -or
        $manifest.files[$relative] -cnotmatch '^[0-9a-f]{64}$' -or
        (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ine $manifest.files[$relative]) {
        throw "Unexpected or modified bundle file: $relative."
    }
}
$inventory = @(Get-Content -LiteralPath "$bundle/engine-dlls.txt")
$dlls = @(Get-ChildItem -LiteralPath $bundle -Filter '*.dll' -Recurse -File |
    ForEach-Object { [IO.Path]::GetRelativePath($bundle, $_.FullName).Replace('\', '/') })
if ($inventory.Count -ne $dlls.Count -or
    $inventory.Where({ $_ -cnotmatch '^(backends/ggml-vulkan\.dll|[A-Za-z0-9][A-Za-z0-9_.-]*\.dll)$' }).Count -or
    (Compare-Object $dlls $inventory)) {
    throw 'DLL inventory must list exactly the DLLs in the bundle.'
}

$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { $output = (Resolve-Path -LiteralPath $output).Path }
$relativeOutput = [IO.Path]::GetRelativePath($bundle, $output)
if ($relativeOutput -eq '.' -or
    ($relativeOutput -notmatch '^\.\.([\\/]|$)' -and -not [IO.Path]::IsPathRooted($relativeOutput))) {
    throw 'Output directory must be outside the bundle.'
}
$null = New-Item -ItemType Directory -Force -Path $output
$compiler = & "$PSScriptRoot/resolve-inno-compiler.ps1" -CompilerPath $CompilerPath

& $compiler "/O$output" "/DAppVersion=$($manifest.version)" "/DBundleDirectory=$bundle" "$PSScriptRoot/inno/correcte.iss"
$setup = "$output/Correcte-Setup-$($manifest.version)-x86_64.exe"
if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'ISCC did not create an installer.' }
Write-Host "Installer: $setup"
