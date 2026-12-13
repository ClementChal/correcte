$ErrorActionPreference = 'Stop'
$resolver = "$PSScriptRoot/../windows/resolve-inno-compiler.ps1"
$work = Join-Path ([IO.Path]::GetTempPath()) "Correcte compiler épreuve $([guid]::NewGuid())"
$previousPath = $env:PATH
try {
    $null = New-Item -ItemType Directory -Path "$work/first", "$work/second"
    $first = Join-Path $work 'first/ISCC.exe'
    $second = Join-Path $work 'second/ISCC.exe'
    # Discovery only: these fixtures are never executed.
    foreach ($path in $first, $second) {
        Set-Content -LiteralPath $path -Value ''
        if (-not $IsWindows) { chmod +x $path }
    }
    $separator = [IO.Path]::PathSeparator
    $env:PATH = "$work/first$separator$work/second$separator$previousPath"
    $candidates = @(Get-Command ISCC.exe -CommandType Application -All)
    if ($first -notin $candidates.Source -or $second -notin $candidates.Source) {
        throw 'The test requires two discoverable ISCC executables.'
    }

    $resolved = @(& $resolver)
    if ($resolved.Count -ne 1 -or $resolved[0] -cne $first) {
        throw 'PATH resolution must return exactly the first compiler.'
    }
    $resolved = @(& $resolver -CompilerPath $second)
    if ($resolved.Count -ne 1 -or $resolved[0] -cne $second) {
        throw 'The explicit compiler must take precedence over PATH.'
    }
    foreach ($invalid in "$work/missing/ISCC.exe", "$work/first") {
        $rejected = $false
        try { & $resolver -CompilerPath $invalid }
        catch {
            if ($_.Exception.Message -notlike '*Inno Setup compiler not found*') { throw }
            $rejected = $true
        }
        if (-not $rejected) { throw 'An invalid explicit compiler must not fall back to PATH.' }
    }
    Write-Host 'Explicit compiler, competing PATH executables, and invalid path checks passed.'
} finally {
    $env:PATH = $previousPath
    Remove-Item -LiteralPath $work -Recurse -Force
}
