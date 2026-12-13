$ErrorActionPreference = 'Stop'
$resolver = "$PSScriptRoot/../windows/resolve-inno-compiler.ps1"
$work = Join-Path ([IO.Path]::GetTempPath()) "Correcte compiler épreuve $([guid]::NewGuid())"
$previousPath = $env:PATH
try {
    $firstDirectory = Join-Path $work 'first'
    $secondDirectory = Join-Path $work 'second'
    $null = New-Item -ItemType Directory -Path $firstDirectory, $secondDirectory
    $first = Join-Path $firstDirectory 'ISCC.exe'
    $second = Join-Path $secondDirectory 'ISCC.exe'
    # Discovery only: these fixtures are never executed.
    foreach ($path in $first, $second) {
        Set-Content -LiteralPath $path -Value ''
        if (-not $IsWindows) { chmod +x $path }
    }
    $first = (Resolve-Path -LiteralPath $first).ProviderPath
    $second = (Resolve-Path -LiteralPath $second).ProviderPath
    $separator = [IO.Path]::PathSeparator
    $env:PATH = "$firstDirectory$separator$secondDirectory$separator$previousPath"
    $candidates = @(Get-Command ISCC.exe -CommandType Application -All)
    $candidatePaths = @($candidates | ForEach-Object {
        (Resolve-Path -LiteralPath $_.Source).ProviderPath
    })
    if ($first -notin $candidatePaths -or $second -notin $candidatePaths) {
        throw "The test requires two discoverable ISCC executables. Expected: $first; $second. Found: $($candidatePaths -join '; ')"
    }

    $resolved = @(& $resolver)
    if ($resolved.Count -ne 1 -or (Resolve-Path -LiteralPath $resolved[0]).ProviderPath -cne $first) {
        throw 'PATH resolution must return exactly the first compiler.'
    }
    # Discovery may preserve a different spelling of the same filesystem path.
    $alternateFirst = [IO.Path]::Combine($firstDirectory, '.')
    $env:PATH = "$alternateFirst$separator$secondDirectory$separator$previousPath"
    $resolved = @(& $resolver)
    if ($resolved.Count -ne 1 -or (Resolve-Path -LiteralPath $resolved[0]).ProviderPath -cne $first) {
        throw 'Equivalent PATH spellings must identify the same compiler.'
    }
    $resolved = @(& $resolver -CompilerPath $second)
    if ($resolved.Count -ne 1 -or (Resolve-Path -LiteralPath $resolved[0]).ProviderPath -cne $second) {
        throw 'The explicit compiler must take precedence over PATH.'
    }
    $missing = Join-Path (Join-Path $work 'missing') 'ISCC.exe'
    foreach ($invalid in $missing, $firstDirectory) {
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
