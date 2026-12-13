[CmdletBinding()]
param([string]$CompilerPath)

$ErrorActionPreference = 'Stop'
if ($CompilerPath) {
    if (-not (Test-Path -LiteralPath $CompilerPath -PathType Leaf)) {
        throw "Inno Setup compiler not found: $CompilerPath"
    }
    (Resolve-Path -LiteralPath $CompilerPath).Path
    return
}
$iscc = Get-Command ISCC.exe -CommandType Application -All -ErrorAction SilentlyContinue |
    Select-Object -First 1
if ($iscc) {
    $iscc.Source
} else {
    $compiler = "$([Environment]::GetFolderPath('ProgramFilesX86'))\Inno Setup 6\ISCC.exe"
    if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) {
        throw 'Install Inno Setup 6.7.0 or put ISCC.exe on PATH.'
    }
    $compiler
}
