[CmdletBinding()]
param([Parameter(Mandatory)][string]$BundleDirectory)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$bundle = (Resolve-Path -LiteralPath $BundleDirectory).Path
$source = Join-Path $PSScriptRoot 'windows-crt-stream.cpp'
$work = Join-Path ([IO.Path]::GetTempPath()) "Correcte CRT $([guid]::NewGuid())"
$null = New-Item -ItemType Directory -Path $work
Push-Location $work
try {
    Get-ChildItem -LiteralPath $bundle -Filter '*.dll' -File | Copy-Item -Destination $work
    cl.exe /nologo /MD /EHsc $source /Fe:crt-stream.exe /Fo:crt-stream.obj
    # Test with only bundled VC runtime DLLs plus Windows system libraries in the search path.
    $probe = Start-Process -FilePath "$work/crt-stream.exe" -WorkingDirectory $work -PassThru -Wait
    if ($probe.ExitCode -ne 0) { throw "Cross-DLL CRT stream test failed: $($probe.ExitCode)." }
    Write-Host 'Packaged ggml-base FILE* can be sought, read, and closed by another /MD module.'
} finally {
    Pop-Location
    Remove-Item -LiteralPath $work -Recurse -Force
}
