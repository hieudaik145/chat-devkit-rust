param(
    [string]$EnvFile = 'tests\fixtures\lifecycle.env',
    [int]$StartupTimeoutSeconds = 15
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p = Get-DevKitPaths
if (Test-Path -LiteralPath $p.DevKitPid) { throw "Refusing lifecycle smoke with existing managed PID record: $($p.DevKitPid)" }
$keys = @(
    'CHAT_DEVKIT_HOST','CHAT_DEVKIT_PORT','CHAT_DEVKIT_ALLOWED_ROOTS',
    'CHAT_DEVKIT_BINARY_PATH','CHAT_DEVKIT_EXECUTABLES',
    'CHAT_DEVKIT_BYPASS_PERMISSIONS','CHAT_DEVKIT_ENABLE_POWERSHELL',
    'CHAT_DEVKIT_MAX_FILE_BYTES','CHAT_DEVKIT_MAX_OUTPUT_BYTES','CHAT_DEVKIT_MAX_LINE_BYTES',
    'CHAT_DEVKIT_MAX_PROCESSES','CHAT_DEVKIT_BLOCKING_TASKS','CHAT_DEVKIT_CONCURRENT_SEARCHES',
    'CHAT_DEVKIT_SEARCH_THREADS','CHAT_DEVKIT_WORK_TIMEOUT_SECONDS'
)
$previous = @{}
foreach ($name in $keys) {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name,'Process')
    [Environment]::SetEnvironmentVariable($name,$null,'Process')
}
$steps = 0
try {
    $l = Read-DevKitEnv -EnvFile $EnvFile
    $port = [int](Get-DevKitValue $l.Values 'CHAT_DEVKIT_PORT' '8807')
    if (Test-DevKitListener -HostName '127.0.0.1' -Port $port) { throw "Test port $port is occupied" }
    & (Join-Path $PSScriptRoot 'start-all.ps1') -EnvFile $EnvFile -StartupTimeoutSeconds $StartupTimeoutSeconds
    if (-not $?) { throw 'start-all failed' }
    $first = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $first) { throw 'PID ownership not recorded' }
    $steps++
    if (-not (Get-DevKitHealth "http://127.0.0.1:$port/healthz")) { throw 'MCP health unavailable' }
    $steps++
    & (Join-Path $PSScriptRoot 'start-all.ps1') -EnvFile $EnvFile -StartupTimeoutSeconds $StartupTimeoutSeconds
    $same = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $same -or $same.Id -ne $first.Id) { throw 'start-all was not idempotent' }
    $steps++
    $h=@{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
    $payload='{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"server_info","arguments":{}}}'
    $res=Invoke-RestMethod -Uri "http://127.0.0.1:$port/mcp" -Method Post -ContentType 'application/json' -Headers $h -Body $payload
    if ($res.result.structuredContent.bypass_permissions -ne $true) { throw 'File config bypass flag not loaded' }
    $steps++
    $payload='{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"throughput_info","arguments":{}}}'
    $res=Invoke-RestMethod -Uri "http://127.0.0.1:$port/mcp" -Method Post -ContentType 'application/json' -Headers $h -Body $payload
    $expectedBytes=[int](Get-DevKitValue $l.Values 'CHAT_DEVKIT_MAX_OUTPUT_BYTES' '262144')
    $expectedLine=[int](Get-DevKitValue $l.Values 'CHAT_DEVKIT_MAX_LINE_BYTES' '65536')
    if ($res.result.structuredContent.max_output_bytes -ne $expectedBytes -or $res.result.structuredContent.max_line_bytes -ne $expectedLine) { throw 'File config performance limits not loaded' }
    $steps++
    & (Join-Path $PSScriptRoot 'restart-all.ps1') -EnvFile $EnvFile -StartupTimeoutSeconds $StartupTimeoutSeconds
    if (-not $?) { throw 'restart failed' }
    $second = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $second -or $second.Id -eq $first.Id) { throw 'restart failed to replace managed process' }
    $steps++
    & (Join-Path $PSScriptRoot 'doctor.ps1') -EnvFile $EnvFile
    if (-not $?) { throw 'doctor failed' }
    $steps++
    & (Join-Path $PSScriptRoot 'stop-all.ps1')
    if (Test-Path -LiteralPath $p.DevKitPid) { throw 'PID record was not removed' }
    $steps++
    if (Get-DevKitHealth "http://127.0.0.1:$port/healthz") { throw 'MCP is still healthy after stop' }
    $steps++
    # A stale PID record must never authorize stopping another process.
    [IO.File]::WriteAllText($p.DevKitPid,'{"pid":99999999,"startTicks":"1","executable":"C:\\wrong.exe"}')
    & (Join-Path $PSScriptRoot 'stop-all.ps1')
    if (Test-Path -LiteralPath $p.DevKitPid) { throw 'Stale PID record was not cleaned' }
    $steps++
    Write-Output "DEVKIT_LIFECYCLE_PASS checks=$steps config_file=$EnvFile port=$port"
} finally {
    # Can only stop a PID recorded as owned by these scripts.
    if (Test-Path -LiteralPath $p.DevKitPid) {
        & (Join-Path $PSScriptRoot 'stop-all.ps1')
    }
    foreach ($name in $keys) {
        [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process')
    }
}
