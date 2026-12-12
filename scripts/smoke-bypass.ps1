param(
    [string]$DefaultUrl='http://127.0.0.1:8787/mcp',
    [string]$BypassUrl='http://127.0.0.1:8788/mcp'
)
$ErrorActionPreference='Stop'
$headers=@{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
$script:requestId=400
$script:assertions=0
function Invoke-DevTool([string]$url,[string]$name,$arguments) {
    $script:requestId++
    $body=@{jsonrpc='2.0';id=$script:requestId;method='tools/call';params=@{name=$name;arguments=$arguments}} | ConvertTo-Json -Depth 25 -Compress
    $result=Invoke-RestMethod -Method Post -Uri $url -Headers $headers -ContentType 'application/json' -Body $body
    if($result.error) {throw "RPC $name error: $($result.error.message)"}
    if($result.result.isError) {throw "Tool $name failed: $($result.result.content[0].text)"}
    return $result.result.structuredContent
}
function Assert([bool]$ok,[string]$label) {
    if(-not $ok) {throw "ASSERT_FAILED: $label"}
    $script:assertions++
}
function Rejects([string]$url,[string]$name,$arguments,[string]$label) {
    $rejected=$false
    try {$null=Invoke-DevTool $url $name $arguments} catch {$rejected=$true}
    Assert $rejected $label
}
$restricted=Invoke-DevTool $DefaultUrl 'server_info' @{}
$enabled=Invoke-DevTool $BypassUrl 'server_info' @{}
Assert ($restricted.bypass_permissions -eq $false) 'default bypass false'
Assert ($restricted.powershell_enabled -eq $false) 'default shell false'
Assert ($enabled.bypass_permissions -eq $true) 'bypass reported true'
Assert ($enabled.powershell_enabled -eq $true) 'bypass auto shell'
# All tests outside allowed root use a new dedicated temp directory and owned files.
$outside=Join-Path ([System.IO.Path]::GetTempPath()) ("chat-devkit-bypass-"+[guid]::NewGuid().ToString('N'))
$null=New-Item -ItemType Directory -Path $outside -ErrorAction Stop
$read=Join-Path $outside 'proof.txt'
$write=Join-Path $outside 'created.txt'
$secret=Join-Path $outside '.env'
try {
    [System.IO.File]::WriteAllText($read,'outside proof')
    Rejects $DefaultUrl 'read_file' @{path=$read} 'default outside read blocked'
    $opened=Invoke-DevTool $BypassUrl 'read_file' @{path=$read}
    Assert ($opened.content -eq 'outside proof') 'bypass outside read'
    Rejects $DefaultUrl 'write_file' @{path=$write;content='proof'} 'default outside write blocked'
    $saved=Invoke-DevTool $BypassUrl 'write_file' @{path=$write;content='bypass write proof';create=$true}
    Assert ($saved.created -eq $true) 'bypass outside write'
    Assert ((Get-Content -LiteralPath $write -Raw) -eq 'bypass write proof') 'outside content correct'
    Rejects $BypassUrl 'write_file' @{path=$secret;content='do not write'} 'credential write still denied'
    Rejects $BypassUrl 'write_file' @{path=$write;content='unwanted';expected_sha256='invalid'} 'SHA conflict preserved'
    Assert ((Get-Content -LiteralPath $write -Raw) -eq 'bypass write proof') 'conflict preserved data'
    Rejects $DefaultUrl 'run_powershell' @{cwd=$outside;script='Write-Output DENIED'} 'default shell denied'
    $cmd=(Get-Command cmd.exe -ErrorAction Stop).Source
    Rejects $DefaultUrl 'run_process' @{executable=$cmd;args=@('/c','echo','DENIED');cwd='.'} 'default arbitrary exe blocked'
    $launch=Invoke-DevTool $BypassUrl 'run_process' @{executable=$cmd;args=@('/c','echo','BYPASS_CMD_PROOF');cwd=$outside}
    $finished=Invoke-DevTool $BypassUrl 'process_wait' @{task_id=$launch.task_id;timeout_seconds=20;tail_lines=25}
    Assert ($finished.return_code -eq 0) 'bypass arbitrary exe completed'
    Assert ($finished.output -match 'BYPASS_CMD_PROOF') 'bypass arbitrary exe output'
    $power=Invoke-DevTool $BypassUrl 'run_powershell' @{script='Write-Output BYPASS_PS_PROOF';cwd=$outside}
    $done=Invoke-DevTool $BypassUrl 'process_wait' @{task_id=$power.task_id;timeout_seconds=20;tail_lines=25}
    Assert ($done.return_code -eq 0) 'bypass Powershell completed'
    Assert ($done.output -match 'BYPASS_PS_PROOF') 'bypass Powershell output'
    Write-Output "BYPASS_E2E_PASS assertions=$script:assertions mode_pair=restricted+bypass"
} finally {
    if(Test-Path -LiteralPath $outside) {
        Remove-Item -LiteralPath $outside -Force -Recurse
    }
}
