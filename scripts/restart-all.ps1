param([string]$EnvFile = '',[int]$StartupTimeoutSeconds = 20)
$ErrorActionPreference='Stop'
& (Join-Path $PSScriptRoot 'stop-all.ps1')
if (-not $?) { throw 'Stop failed; restart aborted' }
& (Join-Path $PSScriptRoot 'start-all.ps1') -EnvFile $EnvFile -StartupTimeoutSeconds $StartupTimeoutSeconds
if (-not $?) { throw 'Start failed during restart' }
