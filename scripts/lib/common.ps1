Set-StrictMode -Version Latest

function Get-DevKitRoot {
    return (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
}
function Read-DevKitEnv {
    param([string]$EnvFile = '')
    $root = Get-DevKitRoot
    if (-not $EnvFile) { $EnvFile = Join-Path $root '.env' }
    elseif (-not [IO.Path]::IsPathRooted($EnvFile)) { $EnvFile = Join-Path $root $EnvFile }
    $values = @{}
    if (-not (Test-Path -LiteralPath $EnvFile -PathType Leaf)) {
        if ($EnvFile -ne (Join-Path $root '.env')) { throw "Configuration file not found: $EnvFile" }
        return @{ Path = ''; Values = $values }
    }
    $lineNumber = 0
    foreach ($raw in [IO.File]::ReadAllLines($EnvFile)) {
        $lineNumber++
        $line = $raw.Trim()
        if (-not $line -or $line.StartsWith('#')) { continue }
        if ($line.StartsWith('export ')) { $line = $line.Substring(7).Trim() }
        if ($line -notmatch '^([A-Za-z_][A-Za-z0-9_]*)\s*=') { throw "Invalid .env entry at line $lineNumber" }
        $key = $Matches[1]
        $v = $line.Substring($line.IndexOf('=') + 1).Trim()
        if ($v.Length -ge 2 -and (($v[0] -eq '"' -and $v[-1] -eq '"') -or ($v[0] -eq "'" -and $v[-1] -eq "'"))) {
            $v = $v.Substring(1, $v.Length - 2)
        }
        $values[$key] = $v
    }
    return @{ Path = (Resolve-Path -LiteralPath $EnvFile).Path; Values = $values }
}
function Get-DevKitValue {
    param([hashtable]$Config,[string]$Name,[string]$Default = '')
    $processValue = [Environment]::GetEnvironmentVariable($Name, 'Process')
    if ($null -ne $processValue -and $processValue -ne '') { return $processValue }
    if ($Config.ContainsKey($Name)) { return [string]$Config[$Name] }
    return $Default
}
function Resolve-DevKitPath {
    param([string]$Value,[string]$Root)
    if (-not [IO.Path]::IsPathRooted($Value)) { $Value = Join-Path $Root $Value }
    return [IO.Path]::GetFullPath($Value)
}
function Get-DevKitPaths {
    $root = Get-DevKitRoot
    $runtime = Join-Path $root '.runtime'
    return @{
        Root = $root
        Runtime = $runtime
        Logs = (Join-Path $runtime 'logs')
        DevKitPid = (Join-Path $runtime 'devkit.pid.json')
    }
}
function Get-DevKitManagedProcess {
    param([string]$PidFile)
    if (-not (Test-Path -LiteralPath $PidFile -PathType Leaf)) { return $null }
    try {
        $entry = Get-Content -LiteralPath $PidFile -Raw | ConvertFrom-Json
        if (-not $entry.pid -or -not $entry.startTicks -or -not $entry.executable) { return $null }
        $proc = Get-Process -Id ([int]$entry.pid) -ErrorAction Stop
        $started = $proc.StartTime.ToUniversalTime().Ticks
        if ([string]$started -ne [string]$entry.startTicks) { return $null }
        $actual = $proc.Path
        if (-not $actual) { return $null }
        if (-not [string]::Equals([IO.Path]::GetFullPath($actual),[IO.Path]::GetFullPath([string]$entry.executable),[StringComparison]::OrdinalIgnoreCase)) { return $null }
        return $proc
    } catch { return $null }
}
function Save-DevKitPid {
    param([System.Diagnostics.Process]$Process,[string]$PidFile,[string]$Executable,[string]$Url)
    $value = @{pid=$Process.Id; startTicks=$Process.StartTime.ToUniversalTime().Ticks.ToString(); executable=[IO.Path]::GetFullPath($Executable); endpoint=$Url; recordedUtc=[DateTime]::UtcNow.ToString('o') }
    $value | ConvertTo-Json -Compress | Set-Content -LiteralPath $PidFile -NoNewline -Encoding UTF8
}
function Stop-DevKitManaged {
    param([string]$PidFile,[string]$Name)
    $proc = Get-DevKitManagedProcess -PidFile $PidFile
    if ($proc) {
        Write-Host "[$Name] stopping owned PID $($proc.Id)"
        Stop-Process -Id $proc.Id -Force -ErrorAction Stop
        try { $proc.WaitForExit(5000) | Out-Null } catch { }
    } elseif (Test-Path -LiteralPath $PidFile) {
        Write-Warning "[$Name] stale/mismatched PID record; refusing to kill unrelated process"
    }
    if (Test-Path -LiteralPath $PidFile) { Remove-Item -LiteralPath $PidFile -Force }
}
function Get-DevKitHealth {
    param([string]$Url)
    try {
        $r = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 2 -ErrorAction Stop
        return ($r.StatusCode -eq 200 -and $r.Content.Trim() -eq 'ok')
    } catch { return $false }
}
function Test-DevKitListener {
    param([string]$HostName,[int]$Port)
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $async = $client.BeginConnect($HostName,$Port,$null,$null)
        if (-not $async.AsyncWaitHandle.WaitOne(300)) { return $false }
        $client.EndConnect($async)
        return $true
    } catch { return $false }
    finally { $client.Close() }
}
function Quote-DevKitArgument {
    param([string]$Argument)
    # Start-Process on Windows PowerShell joins ArgumentList; preserve paths with spaces.
    if ($Argument -notmatch '[\s"]') { return $Argument }
    return '"' + $Argument.Replace('"','\"') + '"'
}
function Start-DevKitLoggedProcess {
    param([string]$Executable,[string[]]$Arguments,[string]$WorkingDirectory,[string]$StdOut,[string]$StdErr,[hashtable]$Environment = @{})
    $previous = @{}
    foreach ($name in $Environment.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name,'Process')
    }
    try {
        foreach ($name in $Environment.Keys) {
            [Environment]::SetEnvironmentVariable($name,[string]$Environment[$name],'Process')
        }
        $joined = ($Arguments | ForEach-Object { Quote-DevKitArgument $_ }) -join ' '
        $params = @{
            FilePath = $Executable
            WorkingDirectory = $WorkingDirectory
            RedirectStandardOutput = $StdOut
            RedirectStandardError = $StdErr
            PassThru = $true
            WindowStyle = 'Hidden'
            ErrorAction = 'Stop'
        }
        if ($joined) { $params['ArgumentList'] = $joined }
        return Start-Process @params
    } finally {
        foreach ($name in $Environment.Keys) {
            [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process')
        }
    }
}
