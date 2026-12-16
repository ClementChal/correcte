[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$BundleDirectory,
    [Parameter(Mandatory)][string]$ReportDirectory,
    [string]$Model,
    [switch]$IsolateEngine
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$bundle = (Resolve-Path -LiteralPath $BundleDirectory).Path
$manifest = Get-Content -Raw -LiteralPath "$bundle/bundle.json" | ConvertFrom-Json -AsHashtable
$reports = [IO.Path]::GetFullPath($ReportDirectory)
$null = New-Item -ItemType Directory -Force $reports
$target = Join-Path $env:LOCALAPPDATA 'Programs\Correcte épreuve'
$identity = '{0498AD60-9D53-4AD4-8E79-CB3160667B6B}_is1'
$currentUser = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$allUsers = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$shortcutPaths = @(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Correcte.lnk'),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Correcte.lnk')
)
$witnesses = @(
    (Join-Path $env:APPDATA 'Correcte\config.toml'),
    (Join-Path $env:LOCALAPPDATA 'Correcte\models\qualification.gguf'),
    (Join-Path $env:LOCALAPPDATA 'Correcte\logs\qualification.log')
)
if ((Test-Path -LiteralPath $target) -or (Test-Path "$currentUser\$identity")) {
    throw 'Run this smoke test under a disposable clean Windows profile.'
}
foreach ($file in $witnesses + $shortcutPaths) {
    if (Test-Path -LiteralPath $file) { throw "Smoke test would overwrite an existing file: $file." }
}
foreach ($file in $witnesses) {
    $null = New-Item -ItemType Directory -Force (Split-Path -Parent $file)
    Set-Content -LiteralPath $file -Value '# Correcte qualification witness'
}

function Run-Setup([string]$Name, [bool]$ExpectSuccess) {
    $arguments = @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
        ('/DIR="{0}"' -f $target), '/TASKS=desktopicon', ('/LOG="{0}\{1}.log"' -f $reports, $Name)
    )
    $setup = Start-Process -FilePath $Installer -ArgumentList $arguments -PassThru -Wait
    if (($setup.ExitCode -eq 0) -ne $ExpectSuccess) { throw "$Name failed: exit $($setup.ExitCode)." }
    if ($shortcutHash) {
        $actualHotkey = $wscript.CreateShortcut($shortcutPaths[0]).Hotkey
        if ($actualHotkey -ine $savedHotkey -or
            (Get-FileHash -LiteralPath $shortcutPaths[0]).Hash -cne $shortcutHash) {
            throw "$Name changed the Start menu shortcut (expected '$savedHotkey', got '$actualHotkey')."
        }
    }
}

function Assert-Witnesses {
    foreach ($file in $witnesses) {
        if ((Get-Content -LiteralPath $file -Raw).Trim() -cne '# Correcte qualification witness') {
            throw "Installer changed user data: $file."
        }
    }
}

function Assert-InstalledFiles {
    foreach ($relative in $manifest.files.Keys) {
        $file = Join-Path $target $relative
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ine $manifest.files[$relative]) {
            throw "Installed file differs from the bundle: $relative."
        }
    }
}

Run-Setup 'install' $true
$app = Join-Path $target 'correcte.exe'
$engine = Join-Path $target 'llama-server.exe'
$wscript = New-Object -ComObject WScript.Shell
foreach ($shortcut in $shortcutPaths) {
    if (-not (Test-Path -LiteralPath $shortcut) -or $wscript.CreateShortcut($shortcut).TargetPath -ine $app) {
        throw "Shortcut missing or points outside the installation: $shortcut."
    }
}
$startShortcut = $wscript.CreateShortcut($shortcutPaths[0])
$startShortcut.Hotkey = 'CTRL+ALT+K'
$startShortcut.Save()
$savedHotkey = $wscript.CreateShortcut($shortcutPaths[0]).Hotkey
# WSH may reorder modifiers when returning the saved key combination.
if (Compare-Object @('ALT', 'CTRL', 'K') @($savedHotkey.ToUpperInvariant().Split('+') | Sort-Object)) {
    throw "Shortcut fixture did not save CTRL+ALT+K: '$savedHotkey'."
}
$shortcutHash = (Get-FileHash -LiteralPath $shortcutPaths[0]).Hash
Write-Host "Saved shortcut hotkey: '$savedHotkey'; SHA-256: $shortcutHash"
$entry = Get-ItemProperty -LiteralPath "$currentUser\$identity"
if ((Test-Path "$allUsers\$identity") -or $entry.DisplayVersion -cne $manifest.version) {
    throw 'Setup did not register the expected current-user uninstall entry.'
}
if (Get-Process -Name 'correcte', 'llama-server' -ErrorAction SilentlyContinue) {
    throw 'Setup started Correcte or its engine.'
}
Assert-InstalledFiles

$previousPath = $env:PATH
Push-Location $env:TEMP
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    if ((& "$PSScriptRoot/../windows/read-app-version.ps1" -Application $app) -cne "correcte $($manifest.version)") {
        throw 'The packaged app did not report the expected Cargo version.'
    }
    $engineVersion = & $engine --version 2>&1 | Out-String
    if ($engineVersion -notmatch [regex]::Escape($manifest.engine_revision.Substring(0, 7))) {
        throw 'The packaged engine did not report the expected source revision.'
    }
    Write-Host $engineVersion
} finally {
    $env:PATH = $previousPath
    Pop-Location
}

foreach ($file in $app, $engine) {
    $open = [IO.File]::Open($file, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try { Run-Setup "blocked-$([IO.Path]::GetFileNameWithoutExtension($file))" $false }
    finally { $open.Dispose() }
}
$inventory = Join-Path $target 'engine-dlls.txt'
$open = [IO.File]::Open($inventory, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
try { Run-Setup 'blocked-inventory' $false }
finally { $open.Dispose() }
$oldBackendName = 'ggml-cpu-obsolete-qualification.dll'
$oldBackend = Join-Path $target $oldBackendName
$userDll = Join-Path $target 'personal.dll'
Copy-Item -LiteralPath (Join-Path $target 'ggml-cpu-x64.dll') -Destination $oldBackend
Set-Content -LiteralPath $userDll -Value 'user-owned file'
$oldInventory = @(Get-Content -LiteralPath $inventory | ForEach-Object { $_.ToUpperInvariant() })
Set-Content -LiteralPath $inventory -Value ($oldInventory + $oldBackendName + '.\personal.dll') -Encoding ascii
$pendingInventory = Join-Path $target 'engine-dlls.pending'
$pendingTemporary = "$pendingInventory.tmp"
$open = [IO.File]::Open($oldBackend, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
try { Run-Setup 'blocked-obsolete-dll' $false }
finally { $open.Dispose() }
if (-not (Test-Path -LiteralPath $oldBackend) -or
    $oldBackendName -notin (Get-Content -LiteralPath $pendingInventory)) {
    throw 'Failed update lost the obsolete backend ownership record.'
}
Assert-InstalledFiles
Run-Setup 'update' $true
if ((Test-Path -LiteralPath $oldBackend) -or (Test-Path -LiteralPath $pendingInventory) -or
    (Test-Path -LiteralPath $pendingTemporary) -or
    (Get-Content -LiteralPath $userDll -Raw).Trim() -cne 'user-owned file') {
    throw 'Update did not remove the obsolete bundle-owned backend or preserve unrelated files.'
}
Assert-InstalledFiles
Assert-Witnesses
if ($Model) {
    & "$PSScriptRoot/windows-engine-smoke.ps1" -Engine $engine -Model $Model -ReportDirectory $reports -IsolateEngine:$IsolateEngine
}
Set-Content -LiteralPath $pendingInventory -Value 'ggml-cpu-x64.dll' -Encoding ascii
Set-Content -LiteralPath $pendingTemporary -Value 'ggml-cpu-x64.dll' -Encoding ascii
$uninstall = $entry.UninstallString.Trim('"')
$uninstaller = Start-Process -FilePath $uninstall -ArgumentList @(
    '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', ('/LOG="{0}\uninstall.log"' -f $reports)
) -PassThru -Wait
if ($uninstaller.ExitCode) { throw "Uninstall failed: exit $($uninstaller.ExitCode)." }
foreach ($file in @($app, $engine, $inventory, $pendingInventory, $pendingTemporary, "$currentUser\$identity") + $shortcutPaths) {
    if (Test-Path -LiteralPath $file) { throw "Uninstall left $file." }
}
if ((Get-Content -LiteralPath $userDll -Raw).Trim() -cne 'user-owned file') {
    throw 'Uninstall changed the user-owned file.'
}
Assert-Witnesses
Write-Host 'Installer install, update, lock handling, and uninstall passed.'
