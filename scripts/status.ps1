param([string]$EnvFile = '')
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p=Get-DevKitPaths
$loaded=Read-DevKitEnv -EnvFile $EnvFile
$c=$loaded.Values
$port=[int](Get-DevKitValue $c 'CHAT_DEVKIT_PORT' '8776')
$mcp=Get-DevKitManagedProcess -PidFile $p.DevKitPid
[pscustomobject]@{
    Config = if($loaded.Path){$loaded.Path}else{'(defaults / environment)'}
    McpEndpoint = "http://127.0.0.1:$port/mcp"
    McpOwnedPid = if($mcp){$mcp.Id}else{$null}
    McpHealth = Get-DevKitHealth "http://127.0.0.1:$port/healthz"
    McpUnmanagedListener = (-not $mcp) -and (Test-DevKitListener '127.0.0.1' $port)
    RuntimeLogs = $p.Logs
} | Format-List
