$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$setup = Join-Path $env:RUNNER_TEMP 'innosetup-6.7.0.exe'
$directory = Join-Path $env:RUNNER_TEMP 'Inno Setup 6.7.0'
Invoke-WebRequest -Uri 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_0/innosetup-6.7.0.exe' -OutFile $setup
$expected = 'F45C7D68D1E660CF13877EC36738A5179CE72A33414F9959D35E99B68C52A697'
if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -cne $expected) {
    throw 'Inno Setup download failed SHA-256 verification.'
}
$result = Start-Process -FilePath $setup -ArgumentList @(
    '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', ('/DIR="{0}"' -f $directory)
) -PassThru -Wait
if ($result.ExitCode -ne 0 -or -not (Test-Path -LiteralPath "$directory/ISCC.exe")) {
    throw "Inno Setup installation failed: exit $($result.ExitCode)."
}
"compiler_path=$(Join-Path $directory 'ISCC.exe')" >> $env:GITHUB_OUTPUT
