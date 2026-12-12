param(
    [string]$EnvFile = '',
    [int]$StartupTimeoutSeconds = 20
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$paths = Get-DevKitPaths
$loaded = Read-DevKitEnv -EnvFile $EnvFile
$cfg = $loaded.Values
$hostName = Get-DevKitValue $cfg 'CHAT_DEVKIT_HOST' '127.0.0.1'
if ($hostName -eq 'localhost') { $hostName = '127.0.0.1' }
if ($hostName -ne '127.0.0.1') { throw 'Managed lifecycle requires 127.0.0.1; use the Rust binary directly for other interfaces' }
$port = [int](Get-DevKitValue $cfg 'CHAT_DEVKIT_PORT' '8776')
if ($port -lt 1 -or $port -gt 65535) { throw 'Invalid CHAT_DEVKIT_PORT' }
$mcpUrl = "http://127.0.0.1:$port/mcp"
$healthUrl = "http://127.0.0.1:$port/healthz"
$binary = Resolve-DevKitPath -Root $paths.Root -Value (Get-DevKitValue $cfg 'CHAT_DEVKIT_BINARY_PATH' 'target\release\chat-devkit.exe')
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "Rust binary missing: $binary (cargo build --release)" }
New-Item -ItemType Directory -Path $paths.Logs -Force | Out-Null
$managed = Get-DevKitManagedProcess -PidFile $paths.DevKitPid
if ($managed) {
    $recordedEndpoint = (Get-Content -LiteralPath $paths.DevKitPid -Raw | ConvertFrom-Json).endpoint
    if ($recordedEndpoint -ne $mcpUrl) { throw "Managed MCP PID $($managed.Id) belongs to $recordedEndpoint, not $mcpUrl; use restart-all or original configuration" }
    if (-not (Get-DevKitHealth $healthUrl)) { throw "Managed MCP PID $($managed.Id) exists but health is not ready at $healthUrl" }
    Write-Host "[DevKit] already running PID $($managed.Id) at $mcpUrl"
} else {
    if (Test-Path -LiteralPath $paths.DevKitPid) {
        # Old PID records survive Windows reboot. Only clear them when the
        # endpoint is free; never claim or kill an unrelated running process.
        if (Test-DevKitListener -HostName '127.0.0.1' -Port $port) {
            throw "[DevKit] stale/mismatched PID record and port $port occupied; refusing to reuse or stop listener."
        }
        Write-Warning "[DevKit] stale PID record with free port $port; clearing record without stopping any process."
        Remove-Item -LiteralPath $paths.DevKitPid -Force -ErrorAction Stop
    }
    if (Test-DevKitListener -HostName '127.0.0.1' -Port $port) {
        throw "[DevKit] port $port occupied by unmanaged process. Refusing to stop or reuse it."
    }
    $envForServer = @{}
    foreach ($name in @(
        'CHAT_DEVKIT_HOST','CHAT_DEVKIT_PORT','CHAT_DEVKIT_ALLOWED_ROOTS','CHAT_DEVKIT_EXECUTABLES',
        'CHAT_DEVKIT_ENABLE_POWERSHELL','CHAT_DEVKIT_BYPASS_PERMISSIONS','RUST_LOG',
        'CHAT_DEVKIT_MAX_FILE_BYTES','CHAT_DEVKIT_MAX_OUTPUT_BYTES','CHAT_DEVKIT_MAX_LINE_BYTES',
        'CHAT_DEVKIT_MAX_PROCESSES','CHAT_DEVKIT_BLOCKING_TASKS','CHAT_DEVKIT_CONCURRENT_SEARCHES',
        'CHAT_DEVKIT_SEARCH_THREADS','CHAT_DEVKIT_WORK_TIMEOUT_SECONDS'
    )) {
        $v = Get-DevKitValue $cfg $name ''
        if ($v -ne '') { $envForServer[$name] = $v }
    }
    $envForServer['CHAT_DEVKIT_HOST'] = $hostName
    $envForServer['CHAT_DEVKIT_PORT'] = [string]$port
    if (-not $envForServer.ContainsKey('CHAT_DEVKIT_ALLOWED_ROOTS')) { $envForServer['CHAT_DEVKIT_ALLOWED_ROOTS'] = $paths.Root }
    $process = Start-DevKitLoggedProcess -Executable $binary -Arguments @() -WorkingDirectory $paths.Root -StdOut (Join-Path $paths.Logs 'devkit.stdout.log') -StdErr (Join-Path $paths.Logs 'devkit.stderr.log') -Environment $envForServer
    Save-DevKitPid -PidFile $paths.DevKitPid -Process $process -Executable $binary -Url $mcpUrl
    $ready = $false
    $until = [DateTime]::UtcNow.AddSeconds($StartupTimeoutSeconds)
    while ([DateTime]::UtcNow -lt $until) {
        if (Get-DevKitHealth $healthUrl) { $ready = $true; break }
        if ($process.HasExited) { break }
        Start-Sleep -Milliseconds 250
    }
    if (-not $ready) {
        Write-Host "[DevKit] stderr tail:"
        Get-Content -LiteralPath (Join-Path $paths.Logs 'devkit.stderr.log') -Tail 20 -ErrorAction SilentlyContinue
        if (-not $process.HasExited) { Stop-DevKitManaged -PidFile $paths.DevKitPid -Name 'DevKit' }
        else { Remove-Item -LiteralPath $paths.DevKitPid -Force -ErrorAction SilentlyContinue }
        throw "Rust DevKit failed readiness check at $healthUrl"
    }
    Write-Host "[DevKit] READY PID $($process.Id) $mcpUrl"
}
