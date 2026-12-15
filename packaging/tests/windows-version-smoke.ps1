$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$work = Join-Path ([IO.Path]::GetTempPath()) "Correcte version épreuve $([guid]::NewGuid())"
$null = New-Item -ItemType Directory -Path $work
$previousFailure = $env:CORRECTE_VERSION_FIXTURE_FAIL
try {
    $source = Join-Path $work 'version.rs'
    $application = Join-Path $work 'correcte GUI.exe'
    @'
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
fn main() {
    assert_eq!(std::env::args().nth(1).as_deref(), Some("--version"));
    std::thread::sleep(std::time::Duration::from_millis(150));
    if std::env::var_os("CORRECTE_VERSION_FIXTURE_FAIL").is_some() {
        eprintln!("fixture failure");
        std::process::exit(7);
    }
    println!("correcte 0.1.0");
}
'@ | Set-Content -LiteralPath $source -Encoding utf8
    rustc --edition 2024 --crate-name version_fixture $source -o $application
    $env:CORRECTE_VERSION_FIXTURE_FAIL = $null
    $reader = "$PSScriptRoot/../windows/read-app-version.ps1"
    foreach ($attempt in 1..2) {
        $version = & $reader -Application $application
        if ($version -cne 'correcte 0.1.0') { throw "Incorrect version: $version" }
    }
    # An early return would leave the GUI executable locked on Windows.
    $renamed = Join-Path $work 'renamed GUI.exe'
    Move-Item -LiteralPath $application -Destination $renamed
    $env:CORRECTE_VERSION_FIXTURE_FAIL = '1'
    $rejected = $false
    try { & $reader -Application $renamed }
    catch {
        if ($_.Exception.Message -notlike '*exit code 7*fixture failure*') { throw }
        $rejected = $true
    }
    if (-not $rejected) { throw 'A failed version process was accepted.' }
    Remove-Item -LiteralPath $renamed
    Write-Host 'GUI version capture, process exit, and failure propagation passed.'
} finally {
    $env:CORRECTE_VERSION_FIXTURE_FAIL = $previousFailure
    Remove-Item -LiteralPath $work -Recurse -Force
}
