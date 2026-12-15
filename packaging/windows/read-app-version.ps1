[CmdletBinding()]
param([Parameter(Mandatory)][string]$Application)

$ErrorActionPreference = 'Stop'
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = (Resolve-Path -LiteralPath $Application).Path
$start.ArgumentList.Add('--version')
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardOutput = $true
$start.RedirectStandardError = $true
$process = [Diagnostics.Process]::new()
$process.StartInfo = $start
try {
    # Keep both pipes open until this GUI-subsystem executable has actually exited.
    $null = $process.Start()
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(10000)) {
        $process.Kill($true)
        $process.WaitForExit()
        throw 'Correcte --version did not exit within 10 seconds.'
    }
    $version = $output.GetAwaiter().GetResult()
    $details = $errors.GetAwaiter().GetResult()
    if ($process.ExitCode -ne 0) {
        throw "Correcte --version failed with exit code $($process.ExitCode): $details"
    }
    $version.TrimEnd("`r", "`n")
} finally {
    $process.Dispose()
}
