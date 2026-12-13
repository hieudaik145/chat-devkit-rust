$ErrorActionPreference = 'Stop'
$hostName = 'org.chatdevkit.continue_helper_logger'
$braveKey = "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$hostName"
$chromeCompatibleKey = "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName"
if (Test-Path $braveKey) { Remove-Item -Path $braveKey -Recurse -Force }
if (Test-Path $chromeCompatibleKey) { Remove-Item -Path $chromeCompatibleKey -Recurse -Force }
$chromiumKey = "HKCU:\Software\Chromium\NativeMessagingHosts\$hostName"
$edgeKey = "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName"
foreach ($key in @($chromiumKey,$edgeKey)) {
  if (Test-Path $key) { Remove-Item -LiteralPath $key -Recurse -Force }
}

$installRoot = Join-Path $env:LOCALAPPDATA 'ChatDevKitContinueHelper\native-host'
$buildRoot = Join-Path $env:LOCALAPPDATA 'ChatDevKitContinueHelper\native-host-build'
if (Test-Path $installRoot) { Remove-Item -Path $installRoot -Recurse -Force }
if (Test-Path $buildRoot) { Remove-Item -Path $buildRoot -Recurse -Force }

Write-Host 'Removed Continue Helper diagnostic native host registration and binaries.'
Write-Host "Logs were preserved at: $env:LOCALAPPDATA\ChatDevKitContinueHelper\logs"
