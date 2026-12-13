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
Assert-True ($names.Count -eq 19) "19 tools, got $($names.Count)"
foreach ($tool in @('server_info','throughput_info','list_directory','read_file','read_files','write_file','apply_patch','find_files','search_text','git_status','git_diff','git_branch','git_snapshot','run_process','run_powershell','process_status','process_output','process_wait','kill_process')) {
    Assert-True ($tool -in $names) "tool $tool exposed"
}
$readOnly = @('server_info','throughput_info','list_directory','read_file','read_files','find_files','search_text','git_status','git_diff','git_branch','git_snapshot','process_status','process_output','process_wait')
foreach ($tool in $listing.tools) {
    $ro = $tool.name -in $readOnly
    $world = $tool.name -in @('run_process','run_powershell')
    $a = $tool.annotations
    Assert-True ($null -ne $a -and $a.readOnlyHint -is [bool] -and $a.destructiveHint -is [bool] -and $a.openWorldHint -is [bool] -and $a.readOnlyHint -eq $ro -and $a.destructiveHint -eq (-not $ro) -and $a.openWorldHint -eq $world) "annotations $($tool.name)"
}
$info = Invoke-Tool 'server_info' @{}
Assert-True ($info.name -eq 'chat-devkit') 'server identity'
$git = Invoke-Tool 'git_branch' @{repo='.'}
Assert-True ($git.return_code -eq 0 -and $git.head) 'git current branch and HEAD'
$snapshot = Invoke-Tool 'git_snapshot' @{repo='.';include_diff=$true}
Assert-True ($snapshot.return_code -eq 0 -and $snapshot.output_truncated -is [bool] -and $snapshot.return_codes.diff -eq 0 -and $snapshot.return_codes.staged_diff -eq 0) 'snapshot command metadata'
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
    # Regression: diff-like file content, exact hunk counts and Windows line endings.
    $null=Invoke-Tool 'write_file' @{path=$tempName;content="-- old`r`nlast`r`n";create=$false}
    $null=Invoke-Tool 'apply_patch' @{path=$tempName;patch="@@ -1 +1 @@`n--- old`n+++ new"}
    Assert-True ([IO.File]::ReadAllText($temp) -ceq "++ new`r`nlast`r`n") 'patch header-like content and CRLF'
    $rejected=$false
    try { $null=Invoke-Tool 'apply_patch' @{path=$tempName;patch="@@ -1,2 +1,2 @@`n-++ new`n+bad"} } catch { $rejected=$true }
    Assert-True $rejected 'incomplete hunk rejected'
    Assert-True ([IO.File]::ReadAllText($temp) -ceq "++ new`r`nlast`r`n") 'malformed patch left bytes unchanged'
    $null=Invoke-Tool 'apply_patch' @{path=$tempName;patch="@@ -2 +2 @@`n-last`n+end`n\ No newline at end of file"}
    Assert-True ([IO.File]::ReadAllText($temp) -ceq "++ new`r`nend") 'patch no final newline'
    $proc = Invoke-Tool 'run_process' @{executable='git';args=@('--version');cwd='.'}
    Assert-True ([bool]$proc.task_id) 'run_process task ID'
    $end = Invoke-Tool 'process_wait' @{task_id=$proc.task_id;timeout_seconds=15;tail_lines=20}
    Assert-True (-not $end.running -and $end.return_code -eq 0 -and $end.output_complete -eq $true) 'process exit zero and complete drain'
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
    # An independent descendant can inherit pipes after the direct child exits.
    # It self-exits; DevKit must release the task without killing the descendant.
    $parent=Invoke-Tool 'run_process' @{executable='python';args=@('-c',"import subprocess,sys;subprocess.Popen([sys.executable,'-c','import time;time.sleep(8)']);print('parent done',flush=True)");cwd='.'}
    $finished=Invoke-Tool 'process_wait' @{task_id=$parent.task_id;timeout_seconds=4;tail_lines=20}
    Assert-True (-not $finished.running -and $finished.return_code -eq 0 -and -not $finished.wait_timed_out) 'direct child completes despite inherited pipes'
    Assert-True ($finished.output_complete -eq $false -and $finished.output_truncated -eq $true -and $finished.output -match 'parent done') 'incomplete drain reported'
    $again=Invoke-Tool 'kill_process' @{task_id=$parent.task_id}
    Assert-True (-not $again.running -and $again.return_code -eq 0) 'completed task cancellation idempotent'
    Write-Output "MCP_E2E_PASS assertions=$script:passed tools=$($names.Count) protocol=$($init.protocolVersion) port=$Url"
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Force }
}
