param()
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p=Get-DevKitPaths
Stop-DevKitManaged -PidFile $p.DevKitPid -Name 'DevKit'
Write-Host 'Managed Chat DevKit processes stopped; unrelated instances untouched.'
