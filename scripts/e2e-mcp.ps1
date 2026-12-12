param([string]$Url='http://127.0.0.1:8776/mcp')
$ErrorActionPreference='Stop'
$headers=@{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
$script:RequestId=100
function Invoke-Tool([string]$Name, $Arguments) {
    $script:RequestId++
    $json=@{jsonrpc='2.0';id=$script:RequestId;method='tools/call';params=@{name=$Name;arguments=$Arguments}} | ConvertTo-Json -Depth 20 -Compress
    $response=Invoke-RestMethod -Method Post -Uri $Url -Headers $headers -ContentType 'application/json' -Body $json
    if ($response.error) { throw "MCP JSON-RPC failure: $($response.error.message)" }
    if ($response.result.isError) { throw "Tool $Name failed: $($response.result.content[0].text)" }
    return $response.result.structuredContent
}
$testFile='tests/mcp-e2e.tmp'
$fullFile=Join-Path (Get-Location) $testFile
if (Test-Path $fullFile) {throw "Refusing to overwrite existing test file: $testFile"}
try {
    $write=Invoke-Tool 'write_file' @{path=$testFile;content="alpha`nbeta`n";create=$true}
    if (-not $write.created) {throw 'Expected created=true'}
    $read=Invoke-Tool 'read_file' @{path=$testFile}
    if ($read.content -ne "alpha`nbeta") {throw "Read mismatch: $($read.content)"}
    $search=Invoke-Tool 'search_text' @{root='tests';query='beta';pattern='*.tmp';limit=10}
    if (@($search.result).Count -lt 1) {throw 'Search did not find beta'}
    $conflict=$false
    try { $null=Invoke-Tool 'write_file' @{path=$testFile;content='bad';expected_sha256='invalid'} }
    catch { $conflict=$true }
    if (-not $conflict) {throw 'SHA precondition conflict was not rejected'}
    $patch=Invoke-Tool 'apply_patch' @{path=$testFile;patch="@@ -1,2 +1,2 @@`n alpha`n-beta`n+gamma"}
    $after=Invoke-Tool 'read_file' @{path=$testFile}
    if ($after.content -ne "alpha`ngamma") {throw 'Patch mismatch'}
    $started=Invoke-Tool 'run_process' @{executable='git';args=@('--version');cwd='.'}
    if (-not $started.task_id) {throw 'Missing task_id'}
    $waited=Invoke-Tool 'process_wait' @{task_id=$started.task_id;timeout_seconds=15;tail_lines=100}
    if ($waited.return_code -ne 0 -or $waited.output -notmatch 'git version') {throw "Process wait failed: $($waited | ConvertTo-Json -Depth 8)"}
    Write-Output "MCP_E2E_PASS file_write_read_search_sha_conflict_patch process_start_wait task_id=$($started.task_id)"
}
finally {
    if (Test-Path $fullFile) {Remove-Item -LiteralPath $fullFile -Force}
}
