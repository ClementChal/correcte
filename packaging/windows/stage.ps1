[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Application,
    [Parameter(Mandatory)][string]$EngineDirectory,
    [Parameter(Mandatory)][string]$EngineSource,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$EngineRevision
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$project = (Resolve-Path "$PSScriptRoot/../..").Path
$metadata = cargo metadata --manifest-path "$project/Cargo.toml" --locked --no-deps --format-version 1 |
    ConvertFrom-Json
$cargoVersion = ($metadata.packages | Where-Object name -CEQ 'correcte').version
if ($Version -cne $cargoVersion -or $Version -cnotmatch '^\d+\.\d+\.\d+$') {
    throw "Invalid bundle version: $Version (Cargo: $cargoVersion)."
}
$revision = (Get-Content -Raw "$PSScriptRoot/../engine-revision.txt").Trim()
if ($EngineRevision -cne $revision -or (git -C $EngineSource rev-parse HEAD) -cne $revision -or
    (git -C $EngineSource status --porcelain --untracked-files=no)) {
    throw "Use an unmodified llama.cpp checkout at $revision."
}

$destination = "$project/target/dist/windows-x86_64/bundle"
$scratch = "$destination.$([guid]::NewGuid())"
$EngineDirectory = (Resolve-Path -LiteralPath $EngineDirectory).Path
try {
    $null = New-Item -ItemType Directory -Force "$scratch/licenses"
    Copy-Item -LiteralPath $Application -Destination "$scratch/correcte.exe"
    Copy-Item -LiteralPath "$EngineDirectory/llama-server.exe" -Destination $scratch

    $embeddedManifest = "$scratch/engine.manifest"
    mt.exe -nologo "-inputresource:$scratch/llama-server.exe;#1" "-out:$embeddedManifest"
    $engineManifest = [xml](Get-Content -Raw -LiteralPath $embeddedManifest)
    $namespaces = [Xml.XmlNamespaceManager]::new($engineManifest.NameTable)
    $namespaces.AddNamespace('v1', 'urn:schemas-microsoft-com:asm.v1')
    $namespaces.AddNamespace('v3', 'urn:schemas-microsoft-com:asm.v3')
    $namespaces.AddNamespace('settings', 'http://schemas.microsoft.com/SMI/2019/WindowsSettings')
    $codePage = $engineManifest.SelectSingleNode('/v1:assembly/v3:application/v3:windowsSettings/settings:activeCodePage', $namespaces)
    if ($codePage.InnerText -cne 'UTF-8') { throw 'The packaged engine must embed a UTF-8 active code page.' }
    Remove-Item -LiteralPath $embeddedManifest

    # Vulkan is loaded explicitly; CPU fallback must not discover it next to the executable.
    $null = New-Item -ItemType Directory -Path "$scratch/backends"
    Copy-Item -LiteralPath "$EngineDirectory/ggml-vulkan.dll" -Destination "$scratch/backends"
    # Follow PE dependencies from both executables and every dynamically loaded backend.
    $backends = @(Get-ChildItem -LiteralPath $EngineDirectory -Filter 'ggml-cpu-*.dll' -File)
    if ('ggml-cpu-x64.dll' -notin $backends.Name -or $backends.Count -lt 2) {
        throw 'Missing generic or optimized ggml CPU backends.'
    }
    $backends | Copy-Item -Destination $scratch
    if (-not $env:VCToolsRedistDir) { throw 'MSVC redistributable directory is unavailable. Enter the x64 Developer PowerShell first.' }
    $runtimeDirectory = Join-Path $env:VCToolsRedistDir 'x64/Microsoft.VC143.CRT'
    if (-not (Test-Path -LiteralPath $runtimeDirectory -PathType Container)) {
        throw "MSVC x64 redistributables not found: $runtimeDirectory."
    }
    $pending = [System.Collections.Generic.Queue[System.IO.FileInfo]]::new()
    Get-ChildItem -LiteralPath $scratch -Recurse -File | ForEach-Object { $pending.Enqueue($_) }
    while ($pending.Count -gt 0) {
        $binary = $pending.Dequeue()
        $imports = & dumpbin.exe /headers /dependents $binary.FullName
        if (-not ($imports -match '8664 machine')) {
            throw "$($binary.Name) is not an x86-64 PE executable."
        }
        $imports | Where-Object { $_ -match '^\s+[\w.\-]+\.dll\s*$' } | ForEach-Object {
            $dll = $_.Trim()
            if ($binary.Name -ieq 'ggml-vulkan.dll' -and $dll -ieq 'vulkan-1.dll') {
                # The optional loader belongs to the GPU driver; missing it leaves CPU usable.
            } elseif ($dll -match '^(msvcp\d|vcruntime\d|concrt\d|vcomp\d)') {
                # Never satisfy VC runtime imports using the build host's System32.
                $runtime = Join-Path $runtimeDirectory $dll
                if (-not (Test-Path -LiteralPath $runtime -PathType Leaf)) {
                    throw "$($binary.Name) imports a runtime absent from the MSVC redistributables: $dll."
                }
                if (-not (Test-Path -LiteralPath "$scratch/$dll")) {
                    Copy-Item -LiteralPath $runtime -Destination $scratch
                    $pending.Enqueue((Get-Item -LiteralPath "$scratch/$dll"))
                }
            } elseif (Test-Path -LiteralPath "$EngineDirectory/$dll" -PathType Leaf) {
                if (-not (Test-Path -LiteralPath "$scratch/$dll")) {
                    Copy-Item -LiteralPath "$EngineDirectory/$dll" -Destination $scratch
                    $pending.Enqueue((Get-Item -LiteralPath "$scratch/$dll"))
                }
            } elseif ($dll -notmatch '^(api|ext)-ms-' -and
                      -not (Test-Path -LiteralPath "$env:SystemRoot/System32/$dll" -PathType Leaf)) {
                throw "$($binary.Name) imports missing $dll."
            }
        }
    }
    Get-ChildItem -LiteralPath $scratch -Filter '*.dll' -Recurse -File | Sort-Object FullName |
        ForEach-Object { [IO.Path]::GetRelativePath($scratch, $_.FullName).Replace('\', '/') } |
        Set-Content -LiteralPath "$scratch/engine-dlls.txt" -Encoding ascii

    Copy-Item -LiteralPath "$EngineSource/LICENSE" -Destination "$scratch/licenses/llama.cpp-LICENSE"
    Copy-Item -LiteralPath "$EngineSource/licenses/LICENSE-jsonhpp" -Destination "$scratch/licenses/llama.cpp-LICENSE-jsonhpp"
    Copy-Item -LiteralPath "$EngineSource/vendor/cpp-httplib/LICENSE" -Destination "$scratch/licenses/llama.cpp-LICENSE-httplib"
    Get-ChildItem -LiteralPath "$project/packaging/licenses" -Filter '*-LICENSE' -File |
        Copy-Item -Destination "$scratch/licenses"
    $fontLicenses = @(Get-ChildItem -LiteralPath "$project/ui/assets/fonts" -Filter '*-LICENSE.txt' -File)
    if (-not $fontLicenses.Count) { throw 'No font licenses found in ui/assets/fonts.' }
    $null = New-Item -ItemType Directory -Path "$scratch/licenses/fonts"
    $fontLicenses | Copy-Item -Destination "$scratch/licenses/fonts"
    Copy-Item -LiteralPath "$PSScriptRoot/README.md" -Destination "$scratch/README.md"

    $previousPath = $env:PATH
    try {
        $env:PATH = "$env:SystemRoot/System32;$env:SystemRoot"
        $appVersion = & "$PSScriptRoot/read-app-version.ps1" -Application "$scratch/correcte.exe"
        if ($appVersion -cne "correcte $Version") {
            throw "Application version does not identify $Version."
        }
        $engineVersion = & "$scratch/llama-server.exe" --version 2>&1 | Out-String
        if ($engineVersion -notmatch [regex]::Escape($revision.Substring(0, 7))) {
            throw "Engine version does not identify $revision."
        }
        Write-Host $engineVersion
    } finally {
        $env:PATH = $previousPath
    }

    $files = [ordered]@{}
    Get-ChildItem -LiteralPath $scratch -Recurse -File | Sort-Object FullName | ForEach-Object {
        $relative = [IO.Path]::GetRelativePath($scratch, $_.FullName).Replace('\', '/')
        $files[$relative] = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    [ordered]@{
        version = $Version
        target = 'x86_64-pc-windows-msvc'
        engine_revision = $revision
        files = $files
    } | ConvertTo-Json -Depth 3 | Set-Content -LiteralPath "$scratch/bundle.json" -Encoding utf8

    if (Test-Path -LiteralPath $destination) { Remove-Item -LiteralPath $destination -Recurse -Force }
    Move-Item -LiteralPath $scratch -Destination $destination
    Write-Host "Bundle: $destination"
} finally {
    if (Test-Path -LiteralPath $scratch) {
        try { Remove-Item -LiteralPath $scratch -Recurse -Force }
        catch { Write-Warning "Temporary bundle cleanup failed: $($_.Exception.Message)" }
    }
}
