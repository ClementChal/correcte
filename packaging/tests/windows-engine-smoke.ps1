[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Engine,
    [Parameter(Mandatory)][string]$Model,
    [string]$ReportDirectory,
    [switch]$IsolateEngine
)

$ErrorActionPreference = 'Stop'
$Engine = (Resolve-Path -LiteralPath $Engine).Path
$Model = (Resolve-Path -LiteralPath $Model).Path
$identity = ConvertFrom-StringData (Get-Content -Raw "$PSScriptRoot/model.env")
if ((Get-Item -LiteralPath $Model).Length -ne [long]$identity.MODEL_BYTES -or
    (Get-FileHash -LiteralPath $Model -Algorithm SHA256).Hash -ine $identity.MODEL_SHA256) {
    throw 'Smoke model differs from its pinned size or SHA-256.'
}
$work = Join-Path ([IO.Path]::GetTempPath()) "Correcte épreuve 東京 $([guid]::NewGuid())"
$null = New-Item -ItemType Directory -Path $work
$previousPath = $env:PATH
$client = [Net.Http.HttpClient]::new()
$client.Timeout = [TimeSpan]::FromSeconds(120)
$process = $null
$rule = $null
try {
    $modelPath = Join-Path $work 'modèle 東京.gguf'
    $keyPath = Join-Path $work 'clé 東京.txt'
    Copy-Item -LiteralPath $Model -Destination $modelPath
    if ($IsolateEngine) {
        # Block this executable's egress while keeping the runner connected. Windows loopback stays local.
        $rule = New-NetFirewallRule -DisplayName "Correcte smoke $([guid]::NewGuid())" -Program $Engine -Direction Outbound -Action Block
    }
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try { $port = $listener.LocalEndpoint.Port } finally { $listener.Stop() }
    $key = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
    Set-Content -LiteralPath $keyPath -Value $key -Encoding ascii
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $process = Start-Process -FilePath $Engine -ArgumentList @(
        '--host', '127.0.0.1', '--port', $port,
        '--api-key-file', ('"{0}"' -f $keyPath), '--model', ('"{0}"' -f $modelPath),
        '--offline', '--device', 'none', '--n-gpu-layers', '0', '--ctx-size', '4096', '--parallel', '1', '--no-webui'
    ) -WorkingDirectory $work -PassThru -RedirectStandardOutput "$work/stdout.log" -RedirectStandardError "$work/stderr.log"
    $base = "http://127.0.0.1:$port"
    $deadline = (Get-Date).AddSeconds(120)
    do {
        if ($process.HasExited) { throw "Engine exited with code $($process.ExitCode)." }
        $ready = $false
        try {
            $health = $client.GetAsync("$base/health").GetAwaiter().GetResult()
            $ready = $health.IsSuccessStatusCode
            $health.Dispose()
        } catch [Net.Http.HttpRequestException] {
            # Socket may not have been bound yet.
        }
        if ($ready) { break }
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $deadline)
    if (-not $ready) { throw 'Engine health timed out.' }

    foreach ($expected in 401, 400) {
        if ($expected -eq 400) {
            $client.DefaultRequestHeaders.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $key)
        }
        $probe = [Net.Http.StringContent]::new('{}', [Text.Encoding]::UTF8, 'application/json')
        try {
            $response = $client.PostAsync("$base/v1/chat/completions", $probe).GetAwaiter().GetResult()
            try {
                if ([int]$response.StatusCode -ne $expected) {
                    throw "Engine authentication probe expected HTTP $expected, got $([int]$response.StatusCode)."
                }
            } finally { $response.Dispose() }
        } finally { $probe.Dispose() }
    }

    $process.Refresh()
    if (@($process.Modules | Where-Object ModuleName -EQ 'ggml-vulkan.dll').Count) {
        throw 'CPU qualification must not load the Vulkan backend.'
    }
    $loadedBackends = @($process.Modules | Where-Object ModuleName -Like 'ggml-cpu-*.dll')
    if (-not $loadedBackends -or
        $loadedBackends.Where({ $_.FileName -ine (Join-Path (Split-Path -Parent $Engine) $_.ModuleName) }).Count) {
        throw 'Engine did not load a CPU backend from its installed directory.'
    }
    $loadedRuntimes = @($process.Modules | Where-Object ModuleName -Match '^(msvcp\d|vcruntime\d|concrt\d|vcomp\d)')
    if (-not $loadedRuntimes.Count -or
        $loadedRuntimes.Where({ $_.FileName -ine (Join-Path (Split-Path -Parent $Engine) $_.ModuleName) }).Count) {
        throw 'Engine must load its VC runtime DLLs from the installed bundle.'
    }
    $prompt = Get-Content -Raw "$PSScriptRoot/../../src/correction/prompts/strict.en.md"
    $body = @{
        messages = @(@{ role = 'system'; content = $prompt }, @{ role = 'user'; content = 'She have a dog.' })
        stream = $false
        temperature = 0
    } | ConvertTo-Json -Depth 4 -Compress
    $content = [Net.Http.StringContent]::new($body, [Text.Encoding]::UTF8, 'application/json')
    $response = $client.PostAsync("$base/v1/chat/completions", $content).GetAwaiter().GetResult()
    $null = $response.EnsureSuccessStatusCode()
    $result = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
    if ($result.choices[0].message.content.Trim() -cne 'She has a dog.') {
        throw 'Offline inference returned an unexpected correction.'
    }
    Write-Host 'Offline engine authenticated and corrected the fixture with Unicode model and key paths.'
} catch {
    Get-Content "$work/stderr.log" -Tail 30 -ErrorAction SilentlyContinue
    if ($ReportDirectory) {
        $null = New-Item -ItemType Directory -Force -Path $ReportDirectory
        foreach ($name in 'stdout', 'stderr') {
            if (Test-Path -LiteralPath "$work/$name.log") {
                Copy-Item -LiteralPath "$work/$name.log" -Destination "$ReportDirectory/engine-$name.log"
            }
        }
    }
    throw
} finally {
    $client.Dispose()
    if ($process -and -not $process.HasExited) { $process.Kill(); $process.WaitForExit() }
    if ($rule) { Remove-NetFirewallRule -Name $rule.Name }
    $env:PATH = $previousPath
    Remove-Item -LiteralPath $work -Recurse -Force
}
