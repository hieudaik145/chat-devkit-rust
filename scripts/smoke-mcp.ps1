param(
  [string]$Url = 'http://127.0.0.1:8776/mcp',
  [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
)
$ErrorActionPreference = 'Stop'
$headers = @{ Accept = 'application/json, text/event-stream'; 'MCP-Protocol-Version' = '2025-11-25' }
$script:requestId = 0
$script:passed = 0
function Invoke-DevMcp([string]$method, $parameters) {
    $script:requestId++
    $payload = @{ jsonrpc='2.0'; id=$script:requestId; method=$method; params=$parameters } | ConvertTo-Json -Depth 30 -Compress
    $res = Invoke-RestMethod -Uri $Url -Headers $headers -Method Post -ContentType 'application/json' -Body $payload
    if ($res.error) { throw "MCP $method failed: $($res.error | ConvertTo-Json -Compress)" }
    if ($res.result.isError) { throw "MCP $method returned isError" }
    return $res.result
}
function Invoke-Tool([string]$name, $arguments) {
    $r = Invoke-DevMcp 'tools/call' @{ name=$name; arguments=$arguments }
    if ($null -ne $r.structuredContent) { return $r.structuredContent }
    if ($r.content.Count -ge 1) { return ($r.content[0].text | ConvertFrom-Json) }
    throw "Missing tool content for $name"
}
function Assert-True([bool]$value, [string]$message) {
    if (-not $value) { throw "ASSERT FAILED: $message" }
    $script:passed++
}
$init = Invoke-DevMcp 'initialize' @{
    protocolVersion='2025-11-25'
    capabilities=@{}
    clientInfo=@{name='chat-devkit-smoke';version='1.0'}
}
Assert-True ($null -ne $init.serverInfo) 'initialize'
$listing = Invoke-DevMcp 'tools/list' @{}
$names = @($listing.tools | ForEach-Object { $_.name })
Assert-True ($names.Count -eq 26) "26 tools, got $($names.Count)"
foreach ($tool in @('server_info','throughput_info','list_directory','read_file','read_files','write_file','apply_patch','find_files','search_text','git_status','git_diff','git_branch','git_snapshot','run_process','run_powershell','process_status','process_output','process_wait','kill_process','dotnet_build','dotnet_test','msbuild','build_validate','validation_status','release_run','release_status')) {
    Assert-True ($tool -in $names) "tool $tool exposed"
}
$info = Invoke-Tool 'server_info' @{}
Assert-True ($info.name -eq 'chat-devkit') 'server identity'
$git = Invoke-Tool 'git_branch' @{repo='.'}
Assert-True ($git.branch -eq 'main') 'git current branch'
$found = Invoke-Tool 'search_text' @{root='.';query='Chat DevKit';pattern='*.md';limit=5}
Assert-True (@($found.result).Count -gt 0) 'text search'
$files = Invoke-Tool 'find_files' @{root='.';pattern='*.md';limit=5}
Assert-True (@($files.result).Count -gt 0) 'file search'
$tempName = "tests/.devkit-smoke-$([Guid]::NewGuid().ToString('N')).txt"
$temp = Join-Path $Root $tempName
try {
    $write = Invoke-Tool 'write_file' @{path=$tempName;content="alpha`nbeta`n";create=$true}
    Assert-True ([bool]$write.created) 'write created'
    $read = Invoke-Tool 'read_file' @{path=$tempName;start_line=1;end_line=2}
    Assert-True ($read.content -eq "alpha`nbeta") 'read content'
    Assert-True ($read.sha256 -eq $write.new_sha256) 'read SHA'
    $batch = Invoke-Tool 'read_files' @{paths=@($tempName, 'README.md');start_line=1;end_line=2}
    Assert-True ($batch.count -eq 2) 'batch read'
    $patch = Invoke-Tool 'apply_patch' @{path=$tempName;patch="@@ -1,2 +1,2 @@`n alpha`n-beta`n+gamma"}
    Assert-True ($patch.hunks -eq 1) 'patch applied'
    $patched = Invoke-Tool 'read_file' @{path=$tempName}
    Assert-True ($patched.content -eq "alpha`ngamma") 'patch content'
    $conflict = $false
    try {
        $null=Invoke-Tool 'write_file' @{path=$tempName;content='INVALID';expected_sha256='stale'}
    } catch { $conflict = $true }
    Assert-True $conflict 'stale SHA write rejected'
    $unchanged = Invoke-Tool 'read_file' @{path=$tempName}
    Assert-True ($unchanged.content -eq "alpha`ngamma") 'stale write left original'
    $proc = Invoke-Tool 'run_process' @{executable='git';args=@('--version');cwd='.'}
    Assert-True ([bool]$proc.task_id) 'run_process task ID'
    $end = Invoke-Tool 'process_wait' @{task_id=$proc.task_id;timeout_seconds=15;tail_lines=20}
    Assert-True ($end.return_code -eq 0) 'process exit zero'
    Assert-True ($end.output -like '*git version*') 'process output drained'
    $status=Invoke-Tool 'process_status' @{task_id=$proc.task_id}
    Assert-True (-not $status.running) 'process_status completed'
    $output=Invoke-Tool 'process_output' @{task_id=$proc.task_id;tail_lines=10}
    Assert-True ($output.output -like '*git version*') 'process_output'
    # Cancellation uses an innocuous long-lived Python process, scoped to DevKit.
    $long=Invoke-Tool 'run_process' @{executable='python';args=@('-c','import time;time.sleep(30)');cwd='.'}
    Assert-True ([bool]$long.task_id) 'long process started'
    $stopped=Invoke-Tool 'kill_process' @{task_id=$long.task_id}
    Assert-True (-not $stopped.running) 'kill_process stopped task'
    Write-Output "MCP_E2E_PASS assertions=$script:passed tools=$($names.Count) protocol=$($init.protocolVersion) port=$Url"
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Force }
}
