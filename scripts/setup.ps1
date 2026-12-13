param(
    [string]$EnvFile = '',
    [string]$AllowedRoots = '',
    [ValidateRange(1,65535)][int]$Port = 8776,
    [switch]$EnablePowerShell,
    [ValidateSet('Browser','Desktop')][string[]]$Workflow = @(),
    [switch]$UseExistingBinary
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'lib\common.ps1')
$p = Get-DevKitPaths
$wantShell = $EnablePowerShell.IsPresent -or $Workflow.Count -gt 0
if (-not $EnvFile) { $EnvFile = Join-Path $p.Root '.env' }
else { $EnvFile = Resolve-DevKitPath $EnvFile $p.Root }
$hasConfig = Test-Path -LiteralPath $EnvFile
if ($hasConfig -and -not (Test-Path -LiteralPath $EnvFile -PathType Leaf)) { throw 'EnvFile must be a file' }
if ($hasConfig) {
    $cfg = (Read-DevKitEnv -EnvFile $EnvFile).Values
} else {
    if (-not (Test-Path -LiteralPath (Split-Path $EnvFile -Parent) -PathType Container)) {
        throw 'Config directory does not exist'
    }
    $cfg = (Read-DevKitEnv -EnvFile 'config\example.env').Values
    $cfg['CHAT_DEVKIT_PORT'] = [string]$Port
    if ($AllowedRoots) { $cfg['CHAT_DEVKIT_ALLOWED_ROOTS'] = $AllowedRoots }
    if ($wantShell) { $cfg['CHAT_DEVKIT_ENABLE_POWERSHELL'] = 'true' }
}
$portValue = [int](Get-DevKitValue $cfg 'CHAT_DEVKIT_PORT' '8776')
if ($portValue -lt 1 -or $portValue -gt 65535) { throw 'Invalid CHAT_DEVKIT_PORT' }
if ((Get-DevKitValue $cfg 'CHAT_DEVKIT_HOST' '127.0.0.1') -notin @('127.0.0.1','localhost')) {
    throw 'Setup requires loopback CHAT_DEVKIT_HOST'
}
$roots = Get-DevKitValue $cfg 'CHAT_DEVKIT_ALLOWED_ROOTS' $p.Root
$shell = (Get-DevKitValue $cfg 'CHAT_DEVKIT_ENABLE_POWERSHELL' 'false') -in @('true','1')
$bypass = (Get-DevKitValue $cfg 'CHAT_DEVKIT_BYPASS_PERMISSIONS' 'false') -in @('true','1')
if ($bypass) { throw 'Setup refuses bypass mode. Clear CHAT_DEVKIT_BYPASS_PERMISSIONS or use the explicit advanced launcher.' }
if ($shell -and (-not $cfg.ContainsKey('CHAT_DEVKIT_ENABLE_POWERSHELL') -or $cfg['CHAT_DEVKIT_ENABLE_POWERSHELL'] -notin @('true','1'))) {
    throw 'PowerShell is enabled by an environment override, not the setup config. Clear the override or explicitly enable it in the config.'
}
if (($PSBoundParameters.ContainsKey('Port') -and $portValue -ne $Port) -or
    ($AllowedRoots -and $roots -ne $AllowedRoots) -or ($wantShell -and -not $shell)) {
    throw "Requested options conflict with existing config or process environment. Edit $EnvFile, clear conflicting overrides, and retry. Setup never overwrites an existing config."
}
function Get-RootKeys([string[]]$paths) {
    foreach ($path in $paths) {
        if ($path.StartsWith('\\?\UNC\')) { $path = '\\' + $path.Substring(8) }
        elseif ($path.StartsWith('\\?\')) { $path = $path.Substring(4) }
        if (-not [IO.Path]::IsPathRooted($path) -or -not (Test-Path -LiteralPath $path -PathType Container)) {
            throw "Allowed root must be an existing absolute directory: $path"
        }
        (Resolve-Path -LiteralPath $path).Path.TrimEnd('\').ToUpperInvariant()
    }
}
$rootList = @($roots.Split(';') | ForEach-Object {$_.Trim()} | Where-Object {$_})
$expectedRoots = @(Get-RootKeys $rootList)
if (-not $expectedRoots.Count) { throw 'At least one allowed root is required' }
if (-not (Get-Command git -ErrorAction SilentlyContinue)) { throw 'Install Git for Windows: https://git-scm.com/download/win' }
foreach ($item in $Workflow) {
    $cli = if ($item -eq 'Browser') { 'agent-browser' } else { 'agent-desktop' }
    if (-not (Get-Command "$cli.cmd" -ErrorAction SilentlyContinue)) {
        throw "Missing $cli.cmd on PATH. Install Node.js, then run: npm install -g $cli (see plugins/README.md). Reopen PowerShell if PATH changed."
    }
}
$binary = Resolve-DevKitPath (Get-DevKitValue $cfg 'CHAT_DEVKIT_BINARY_PATH' 'target\release\chat-devkit.exe') $p.Root
$defaultBinary = Resolve-DevKitPath 'target\release\chat-devkit.exe' $p.Root
$url = "http://127.0.0.1:$portValue/mcp"
$managed = Get-DevKitManagedProcess -PidFile $p.DevKitPid
if (-not $managed -and (Test-DevKitListener '127.0.0.1' $portValue)) {
    throw "Port $portValue is occupied by an unmanaged listener. Choose an unused -Port on first setup, or edit CHAT_DEVKIT_PORT in your existing config."
}
if ($managed) {
    $entry = Get-Content -LiteralPath $p.DevKitPid -Raw | ConvertFrom-Json
    if ($entry.endpoint -ne $url -or $managed.Path -ne $binary) {
        throw 'Owned instance uses a different endpoint or executable. Stop it explicitly before changing setup.'
    }
    Write-Host '[Setup] Reusing owned server without rebuilding or restarting.'
} elseif ($UseExistingBinary) {
    if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "Existing binary not found: $binary" }
    Write-Host '[Setup] Using existing binary; source freshness is not verified.'
} else {
    if ($binary -ne $defaultBinary) { throw 'Custom binary path: specify -UseExistingBinary or reset CHAT_DEVKIT_BINARY_PATH.' }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Install Rust with rustup: https://rustup.rs/ (Windows MSVC build tools required).' }
    Push-Location $p.Root
    try {
        & cargo build --release --locked --target-dir target
        if ($LASTEXITCODE -ne 0) { throw 'Cargo build failed. Check Rust/MSVC toolchain and Cargo output.' }
    } finally { Pop-Location }
}
if (-not $hasConfig) {
    $configText = [IO.File]::ReadAllText((Join-Path $p.Root 'config\example.env'))
    $configText = $configText.Replace('CHAT_DEVKIT_PORT=8776',"CHAT_DEVKIT_PORT=$portValue")
    $configText = $configText.Replace('CHAT_DEVKIT_ENABLE_POWERSHELL=false',("CHAT_DEVKIT_ENABLE_POWERSHELL="+$shell.ToString().ToLowerInvariant()))
    if ($roots -ne $p.Root) { $configText = $configText.Replace('# CHAT_DEVKIT_ALLOWED_ROOTS=D:\workspace',"CHAT_DEVKIT_ALLOWED_ROOTS=$roots") }
    if ($binary -ne $defaultBinary) { $configText = $configText.Replace('CHAT_DEVKIT_BINARY_PATH=target\release\chat-devkit.exe',"CHAT_DEVKIT_BINARY_PATH=$binary") }
    # CreateNew prevents overwriting a config created by another invocation.
    $stream = [IO.File]::Open($EnvFile,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($configText)
        $stream.Write($bytes,0,$bytes.Length)
    } finally { $stream.Dispose() }
    Write-Host "[Setup] Created $EnvFile"
}
& (Join-Path $PSScriptRoot 'start-all.ps1') -EnvFile $EnvFile
if (-not $?) { throw 'DevKit start failed' }
$headers = @{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
$script:setupRequestId = 0
function Invoke-SetupMcp([string]$method,$parameters) {
    $script:setupRequestId++
    $payload = @{jsonrpc='2.0';id=$script:setupRequestId;method=$method;params=$parameters} | ConvertTo-Json -Depth 15 -Compress
    $response = Invoke-RestMethod -Uri $url -Method Post -Headers $headers -ContentType 'application/json' -Body $payload -TimeoutSec 40
    if ($response.PSObject.Properties['error'] -and $response.error) { throw "MCP $method failed: $($response.error.message)" }
    if (-not $response.PSObject.Properties['result'] -or -not $response.result) { throw "Missing MCP $method result" }
    if ($response.result.PSObject.Properties['isError'] -and $response.result.isError) { throw "MCP $method returned a tool error" }
    $response.result
}
function Invoke-SetupTool([string]$name,$arguments) {
    $r = Invoke-SetupMcp 'tools/call' @{name=$name;arguments=$arguments}
    if (-not $r.PSObject.Properties['structuredContent']) { throw "Missing structured result: $name" }
    $r.structuredContent
}
$init = Invoke-SetupMcp 'initialize' @{protocolVersion='2025-11-25';capabilities=@{};clientInfo=@{name='chat-devkit-setup';version='1.0'}}
$tools = @((Invoke-SetupMcp 'tools/list' @{}).tools)
$names = @($tools | ForEach-Object {$_.name})
$readOnly = @('server_info','throughput_info','list_directory','read_file','read_files','find_files','search_text','git_status','git_diff','git_branch','git_snapshot','process_status','process_output','process_wait')
$mutating = @('write_file','apply_patch','run_process','run_powershell','kill_process')
$expected = @($readOnly + $mutating)
if ($names.Count -ne $expected.Count -or (Compare-Object ($expected | Sort-Object) ($names | Sort-Object))) {
    throw 'MCP tool catalog differs from this checkout. Stop the owned server, rebuild, and run setup again.'
}
foreach ($tool in $tools) {
    $ro = $tool.name -in $readOnly
    $world = $tool.name -in @('run_process','run_powershell')
    if (-not $tool.PSObject.Properties['annotations']) { throw 'MCP tool metadata is outdated; rebuild and restart.' }
    $annotations = $tool.annotations
    foreach ($key in @('readOnlyHint','destructiveHint','openWorldHint')) {
        if (-not $annotations -or -not $annotations.PSObject.Properties[$key]) { throw "Missing MCP annotation $key for $($tool.name); rebuild and restart." }
    }
    if ($annotations.readOnlyHint -ne $ro -or $annotations.destructiveHint -ne (-not $ro) -or $annotations.openWorldHint -ne $world) {
        throw "Unexpected MCP annotations for $($tool.name); rebuild and restart."
    }
}
$info = Invoke-SetupTool 'server_info' @{}
$owned = Get-DevKitManagedProcess -PidFile $p.DevKitPid
if (-not $owned -or $info.name -ne 'chat-devkit' -or $info.pid -ne $owned.Id -or $info.endpoint -ne $url) {
    throw 'MCP identity does not match the managed server'
}
$actualRoots = @(Get-RootKeys @($info.allowed_roots))
if (($expectedRoots -join ';') -ne ($actualRoots -join ';') -or $info.powershell_enabled -ne $shell -or $info.bypass_permissions) {
    throw 'Running server permissions differ from effective config. Explicitly restart the owned instance with the intended settings.'
}
$exeDefault = 'git,cargo,rustc,dotnet,msbuild,cmake,make,ninja,rg,python,node,npm'
$expectedExecutables = @((Get-DevKitValue $cfg 'CHAT_DEVKIT_EXECUTABLES' $exeDefault).Split(',') | ForEach-Object {$_.Trim().ToLowerInvariant()} | Where-Object {$_} | Sort-Object -Unique)
$actualExecutables = @($info.allowed_executables | Sort-Object -Unique)
if (($expectedExecutables -join ',') -ne ($actualExecutables -join ',')) {
    throw 'Running server executable allowlist differs from effective config. Explicitly restart the owned instance.'
}
$limits = Invoke-SetupTool 'throughput_info' @{}
$checks = @(
    @('CHAT_DEVKIT_MAX_FILE_BYTES','max_file_bytes','536870912'),
    @('CHAT_DEVKIT_MAX_OUTPUT_BYTES','max_output_bytes','262144'),
    @('CHAT_DEVKIT_MAX_LINE_BYTES','max_line_bytes','65536'),
    @('CHAT_DEVKIT_MAX_PROCESSES','max_active_processes','16'),
    @('CHAT_DEVKIT_BLOCKING_TASKS','blocking_tasks','8'),
    @('CHAT_DEVKIT_CONCURRENT_SEARCHES','concurrent_searches','4'),
    @('CHAT_DEVKIT_SEARCH_THREADS','search_threads','1'),
    @('CHAT_DEVKIT_WORK_TIMEOUT_SECONDS','work_timeout_seconds','30')
)
foreach ($check in $checks) {
    $wanted = [long](Get-DevKitValue $cfg $check[0] $check[2])
    if (-not $limits.PSObject.Properties[$check[1]] -or [long]$limits.($check[1]) -ne $wanted) {
        throw "Running server resource limit $($check[0]) differs from effective config. Explicitly restart the owned instance."
    }
}
# A matching catalog/config is readiness, not proof that a reused binary was
# built from today's checkout (for example after a Git pull).
$revision = (& git -C $p.Root rev-parse --short=12 HEAD 2>$null)
if ($LASTEXITCODE -eq 0 -and $revision -and $info.git_revision -ne $revision) {
    Write-Warning "Binary revision $($info.git_revision) differs from checkout $revision. For a source update, stop the owned server and rerun setup without -UseExistingBinary."
}
foreach ($item in $Workflow) {
    $probe = if ($item -eq 'Browser') {
        '$cli=(Get-Command agent-browser.cmd -ErrorAction Stop).Source; $ErrorActionPreference="Continue"; $r=& $cli skills get core 2>&1 | Out-String; if($LASTEXITCODE -ne 0 -or -not $r.Trim()){throw "Browser skill unavailable"}'
    } else {
        '$cli=(Get-Command agent-desktop.cmd -ErrorAction Stop).Source; $ErrorActionPreference="Continue"; foreach($spec in @("desktop","platform")){$r=& $cli skills get $spec 2>&1 | Out-String; if($LASTEXITCODE -ne 0){throw "Desktop skill unavailable"}; $j=$r | ConvertFrom-Json -ErrorAction Stop; if(-not $j.ok -or -not $j.data.content){throw "Desktop skill response invalid"}}'
    }
    $task = Invoke-SetupTool 'run_powershell' @{cwd=$rootList[0];script=$probe}
    $end = Invoke-SetupTool 'process_wait' @{task_id=$task.task_id;timeout_seconds=20;tail_lines=5}
    if ($end.running -or $null -eq $end.return_code -or $end.return_code -ne 0) {
        throw "$item CLI skill probe failed or timed out. Server remains running; check PATH/CLI documentation. Task: $($task.task_id)"
    }
    Write-Host "[Setup] $item CLI skill lookup PASS (no UI interaction)"
}
Write-Host "[Setup] READY: $url ($($names.Count) tools; PowerShell=$shell; bypass=false)"
Write-Host "[Setup] Allowed roots: $roots"
Write-Host '[Setup] Next: connect your private ChatGPT Web custom MCP plugin (README.md), then call server_info. See plugins/README.md for optional skills.'
Write-Output 'DEVKIT_SETUP_PASS'
