param(
    [ValidateSet('Browser','Desktop')][string[]]$Workflow = @(),
    [switch]$Build
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p = Get-DevKitPaths
if (Test-Path -LiteralPath $p.DevKitPid) { throw 'Stop this repository''s owned server before running smoke-setup.' }
# Isolate process overrides; restore them even on a failed test.
$previous = @{}
foreach ($entry in @(Get-ChildItem Env: | Where-Object {$_.Name -like 'CHAT_DEVKIT_*'})) {
    $previous[$entry.Name] = $entry.Value
    [Environment]::SetEnvironmentVariable($entry.Name,$null,'Process')
}
$dir = Join-Path $p.Runtime ('setup-smoke-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir -Force | Out-Null
$cfg = Join-Path $dir 'config.env'
$socket = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback,0)
$socket.Start()
$port = ([Net.IPEndPoint]$socket.LocalEndpoint).Port
$socket.Stop()
$setup = Join-Path $PSScriptRoot 'setup.ps1'
function Expect-Rejection([scriptblock]$Action,[string]$Pattern) {
    try { & $Action } catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw }
        return
    }
    throw "Expected rejection: $Pattern"
}
try {
    & $setup -EnvFile $cfg -Port $port -Workflow $Workflow -UseExistingBinary:(-not $Build)
    $first = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $first) { throw 'Setup did not start an owned server' }
    $hash = (Get-FileHash -LiteralPath $cfg).Hash
    & $setup -EnvFile $cfg -Workflow $Workflow
    $second = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $second -or $first.Id -ne $second.Id -or (Get-FileHash -LiteralPath $cfg).Hash -ne $hash) {
        throw 'Repeated setup did not preserve PID/config'
    }
    # A reused server must not report READY under different effective permissions or limits.
    $env:CHAT_DEVKIT_EXECUTABLES='git'
    Expect-Rejection { & $setup -EnvFile $cfg } 'executable allowlist differs'
    Remove-Item Env:CHAT_DEVKIT_EXECUTABLES
    $env:CHAT_DEVKIT_MAX_OUTPUT_BYTES='65536'
    Expect-Rejection { & $setup -EnvFile $cfg } 'resource limit CHAT_DEVKIT_MAX_OUTPUT_BYTES differs'
    Remove-Item Env:CHAT_DEVKIT_MAX_OUTPUT_BYTES
    $unchanged = Get-DevKitManagedProcess -PidFile $p.DevKitPid
    if (-not $unchanged -or $unchanged.Id -ne $first.Id) { throw 'Rejected setup changed the owned process' }
    $wrongPort = if ($port -eq 65535) { $port - 1 } else { $port + 1 }
    Expect-Rejection { & $setup -EnvFile $cfg -Port $wrongPort } 'conflict'
    if (-not $Workflow.Count) {
        Expect-Rejection { & $setup -EnvFile $cfg -EnablePowerShell } 'conflict'
    }
    $env:CHAT_DEVKIT_BYPASS_PERMISSIONS='true'
    Expect-Rejection { & $setup -EnvFile $cfg } 'refuses bypass'
    Remove-Item Env:CHAT_DEVKIT_BYPASS_PERMISSIONS
    & (Join-Path $PSScriptRoot 'stop-all.ps1')
    $socket = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback,0)
    $socket.Start()
    $busyPort = ([Net.IPEndPoint]$socket.LocalEndpoint).Port
    try {
        $busyCfg = Join-Path $dir 'busy.env'
        Expect-Rejection { & $setup -EnvFile $busyCfg -Port $busyPort -UseExistingBinary } 'occupied by an unmanaged listener'
        if ((Test-Path -LiteralPath $busyCfg) -or (Test-Path -LiteralPath $p.DevKitPid)) {
            throw 'Collision must not create config or server'
        }
    } finally { $socket.Stop() }
    if ((Get-FileHash -LiteralPath $cfg).Hash -ne $hash) { throw 'Existing config changed' }
    Write-Output 'DEVKIT_SETUP_SMOKE_PASS'
} finally {
    if (Test-Path -LiteralPath $p.DevKitPid) { & (Join-Path $PSScriptRoot 'stop-all.ps1') }
    foreach ($name in @('CHAT_DEVKIT_BYPASS_PERMISSIONS','CHAT_DEVKIT_EXECUTABLES','CHAT_DEVKIT_MAX_OUTPUT_BYTES') + @($previous.Keys)) {
        [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process')
    }
    Remove-Item -LiteralPath $dir -Recurse -Force
}
