param([string]$EnvFile = '')
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p=Get-DevKitPaths
$l=Read-DevKitEnv -EnvFile $EnvFile
$c=$l.Values
$binary=Resolve-DevKitPath (Get-DevKitValue $c 'CHAT_DEVKIT_BINARY_PATH' 'target\release\chat-devkit.exe') $p.Root
$port=[int](Get-DevKitValue $c 'CHAT_DEVKIT_PORT' '8776')
$mcp=Get-DevKitManagedProcess -PidFile $p.DevKitPid
$checks=@(
    [pscustomobject]@{Check='Rust binary exists';Ok=(Test-Path -LiteralPath $binary -PathType Leaf);Detail=$binary},
    [pscustomobject]@{Check='Port valid';Ok=($port -gt 0 -and $port -le 65535);Detail=$port},
    [pscustomobject]@{Check='MCP PID record';Ok=((-not (Test-Path -LiteralPath $p.DevKitPid)) -or $null -ne $mcp);Detail='stale PID = FAIL'},
    [pscustomobject]@{Check='MCP health if managed';Ok=((-not $mcp) -or (Get-DevKitHealth "http://127.0.0.1:$port/healthz"));Detail="127.0.0.1:$port"},
    [pscustomobject]@{Check='No unowned listener on configured port';Ok=($mcp -or -not (Test-DevKitListener '127.0.0.1' $port));Detail=$port}
)
$checks | Format-Table -AutoSize
if (@($checks | Where-Object {-not $_.Ok}).Count -gt 0) { throw 'Chat DevKit doctor reported failures' }
Write-Host 'DEVKIT_DOCTOR_PASS'
