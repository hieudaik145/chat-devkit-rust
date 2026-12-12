param(
    [string]$AllowedRoots = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path,
    [int]$Port = 8776,
    [string]$BinaryPath = (Join-Path $PSScriptRoot '..\target\release\chat-devkit.exe'),
    [switch]$EnablePowerShell,
    [switch]$BypassPermissions
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $BinaryPath -ErrorAction Stop).Path
if (-not (Test-Path -LiteralPath $exe)) { throw "Rust binary not found: $exe" }
$env:CHAT_DEVKIT_ALLOWED_ROOTS = $AllowedRoots
$env:CHAT_DEVKIT_HOST = '127.0.0.1'
$env:CHAT_DEVKIT_PORT = [string]$Port
$env:CHAT_DEVKIT_ENABLE_POWERSHELL = if ($EnablePowerShell -or $BypassPermissions) { 'true' } else { 'false' }
$env:CHAT_DEVKIT_BYPASS_PERMISSIONS = if ($BypassPermissions) { 'true' } else { 'false' }
Write-Host "Starting Rust Chat DevKit on 127.0.0.1:$Port for $AllowedRoots (BypassPermissions=$([bool]$BypassPermissions))"
& $exe
exit $LASTEXITCODE
