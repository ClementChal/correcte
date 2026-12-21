[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BundleDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$CompilerPath
)

$ErrorActionPreference = 'Stop'
$packager = "$PSScriptRoot/../windows/package-inno.ps1"
$bundle = (Resolve-Path -LiteralPath $BundleDirectory).Path
$scratch = Join-Path ([IO.Path]::GetTempPath()) "Correcte bundle $([guid]::NewGuid())"
$null = New-Item -ItemType Directory -Path $scratch
function Get-BundleHashes {
    Get-ChildItem -LiteralPath $bundle -Recurse -File | Sort-Object FullName | ForEach-Object {
        "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)"
    }
}

try {
    Copy-Item -LiteralPath $bundle -Destination "$scratch/incomplete" -Recurse
    Copy-Item -LiteralPath $bundle -Destination "$scratch/incompatible" -Recurse
    Copy-Item -LiteralPath $bundle -Destination "$scratch/invalid-inventory" -Recurse
    Copy-Item -LiteralPath $bundle -Destination "$scratch/missing-font-licenses" -Recurse
    Copy-Item -LiteralPath $bundle -Destination "$scratch/missing-vulkan" -Recurse
    $manifestPath = "$scratch/missing-vulkan/bundle.json"
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json -AsHashtable
    $manifest.files.Remove('backends/ggml-vulkan.dll')
    Remove-Item -LiteralPath "$scratch/missing-vulkan/backends/ggml-vulkan.dll"
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestPath
    $manifestPath = "$scratch/missing-font-licenses/bundle.json"
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json -AsHashtable
    @($manifest.files.Keys | Where-Object { $_ -like 'licenses/fonts/*' }) | ForEach-Object {
        $manifest.files.Remove($_)
    }
    Remove-Item -LiteralPath "$scratch/missing-font-licenses/licenses/fonts" -Recurse -Force
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestPath
    Remove-Item -LiteralPath "$scratch/incomplete/llama-server.exe"
    $manifestPath = "$scratch/incompatible/bundle.json"
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    $manifest.target = 'incompatible'
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestPath
    $invalidInventory = "$scratch/invalid-inventory/engine-dlls.txt"
    Set-Content -LiteralPath $invalidInventory -Value @('ggml-cpu-x64.dll', '../unrelated.dll') -Encoding ascii
    $manifestPath = "$scratch/invalid-inventory/bundle.json"
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json -AsHashtable
    $manifest.files['engine-dlls.txt'] = (Get-FileHash -LiteralPath $invalidInventory).Hash.ToLowerInvariant()
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $manifestPath
    foreach ($case in 'incomplete', 'incompatible', 'invalid-inventory', 'missing-font-licenses', 'missing-vulkan') {
        $rejected = $false
        try { & $packager -BundleDirectory "$scratch/$case" -OutputDirectory "$scratch/output" -CompilerPath $CompilerPath }
        catch {
            $expected = @{
                incomplete = 'differs from its manifest'
                incompatible = 'bundle metadata'
                'invalid-inventory' = 'DLL inventory'
                'missing-font-licenses' = 'no font licenses'
                'missing-vulkan' = 'Required file missing from manifest'
            }
            if ($_.Exception.Message -notmatch $expected[$case]) { throw }
            $rejected = $true
        }
        if (-not $rejected) { throw "Packager accepted the $case bundle." }
    }

    $before = Get-BundleHashes
    & $packager -BundleDirectory $bundle -OutputDirectory "$scratch/repeat" -CompilerPath $CompilerPath
    & $packager -BundleDirectory $bundle -OutputDirectory $OutputDirectory -CompilerPath $CompilerPath
    if (Compare-Object $before (Get-BundleHashes)) { throw 'Packager modified the source bundle.' }
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
