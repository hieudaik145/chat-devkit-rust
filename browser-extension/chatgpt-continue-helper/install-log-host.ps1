param(
  [Parameter(Mandatory = $true)]
  [ValidatePattern('^[a-p]{32}$')]
  [string[]]$ExtensionId
)

$ErrorActionPreference = 'Stop'

$hostName = 'org.chatdevkit.continue_helper_logger'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$project = Join-Path $repoRoot 'tools\continue-helper-log-host\ContinueHelperLogHost.csproj'
$installRoot = Join-Path $env:LOCALAPPDATA 'ChatDevKitContinueHelper\native-host'
$buildRoot = Join-Path $env:LOCALAPPDATA 'ChatDevKitContinueHelper\native-host-build'
$intermediateRoot = (Join-Path $buildRoot 'obj') + '/'
$manifestPath = Join-Path $installRoot ($hostName + '.json')
$exePath = Join-Path $installRoot 'ContinueHelperLogHost.exe'

if (-not (Test-Path $project)) { throw "Native log host project not found: $project" }
New-Item -ItemType Directory -Force -Path $installRoot,$buildRoot,$intermediateRoot | Out-Null

& dotnet publish $project -c Release -r win-x64 --self-contained false -o $installRoot -p:BaseIntermediateOutputPath=$intermediateRoot
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed with exit code $LASTEXITCODE" }
if (-not (Test-Path $exePath)) { throw "Native log host executable was not produced: $exePath" }

$allowedOrigins = @($ExtensionId | ForEach-Object { "chrome-extension://$_/" })
$manifest = [ordered]@{
  name = $hostName
  description = 'Append-only daily JSONL diagnostics for ChatGPT Continue Helper'
  path = $exePath
  type = 'stdio'
  allowed_origins = $allowedOrigins
}
$manifestJson = $manifest | ConvertTo-Json -Depth 4
[IO.File]::WriteAllText($manifestPath, $manifestJson, (New-Object System.Text.UTF8Encoding($false)))

$braveKey = "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$hostName"
$chromeCompatibleKey = "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName"
$chromiumKey = "HKCU:\Software\Chromium\NativeMessagingHosts\$hostName"
$edgeKey = "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName"

New-Item -Path $braveKey -Force | Out-Null
Set-Item -Path $braveKey -Value $manifestPath

# Brave on Windows resolves Native Messaging hosts through the Chrome-compatible
# registry location on current builds. Register both locations by default.
New-Item -Path $chromeCompatibleKey -Force | Out-Null
Set-Item -Path $chromeCompatibleKey -Value $manifestPath

# Upstream Chromium uses its own registry root, not Google's Chrome root.
New-Item -Path $chromiumKey -Force | Out-Null
Set-Item -Path $chromiumKey -Value $manifestPath
New-Item -Path $edgeKey -Force | Out-Null
Set-Item -Path $edgeKey -Value $manifestPath

Write-Host 'Installed Continue Helper diagnostic native host.'
Write-Host "Manifest: $manifestPath"
Write-Host "Executable: $exePath"
Write-Host "Daily logs: $env:LOCALAPPDATA\ChatDevKitContinueHelper\logs\YYYY-MM-DD.jsonl"
Write-Host "Allowed extension IDs: $($ExtensionId -join ', ')"
