param([string]$Url='http://127.0.0.1:8776/mcp')
$ErrorActionPreference='Stop'
$headers=@{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
$script:i=0
function Call([string]$name,$arguments) {
  $script:i++
  $body=@{jsonrpc='2.0';id=$script:i;method='tools/call';params=@{name=$name;arguments=$arguments}}|ConvertTo-Json -Depth 15 -Compress
  $r=Invoke-RestMethod -Uri $Url -Headers $headers -ContentType 'application/json' -Method Post -Body $body
  if($r.error -or $r.result.isError){throw "MCP $name failed: $($r|ConvertTo-Json -Depth 5 -Compress)"}
  return $r.result.structuredContent
}
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\tests\fixtures\dotnet-smoke\Smoke.csproj')).Path
$build=Call 'dotnet_build' @{project=$project;configuration='Debug';no_restore=$false}
if(-not $build.task_id) { throw 'dotnet_build did not return task_id' }
$finished=Call 'process_wait' @{task_id=$build.task_id;timeout_seconds=60;tail_lines=60}
if($finished.running){$finished=Call 'process_wait' @{task_id=$build.task_id;timeout_seconds=60;tail_lines=60}}
if($finished.return_code -ne 0){throw "dotnet_build failed: $($finished.output)"}
$test=Call 'dotnet_test' @{project=$project;configuration='Debug';no_build=$true}
if(-not $test.task_id){throw 'dotnet_test did not return task_id'}
$checked=Call 'process_wait' @{task_id=$test.task_id;timeout_seconds=60;tail_lines=60}
if($checked.running){$checked=Call 'process_wait' @{task_id=$test.task_id;timeout_seconds=60;tail_lines=60}}
if($checked.return_code -ne 0){throw "dotnet_test failed: $($checked.output)"}
$msbuild=Call 'msbuild' @{project=$project;configuration='Debug';restore=$false}
if(-not $msbuild.task_id){throw 'msbuild did not return task_id'}
$compiled=Call 'process_wait' @{task_id=$msbuild.task_id;timeout_seconds=60;tail_lines=60}
if($compiled.running){$compiled=Call 'process_wait' @{task_id=$msbuild.task_id;timeout_seconds=60;tail_lines=60}}
if($compiled.return_code -ne 0){throw "msbuild failed: $($compiled.output)"}
Write-Output "DOTNET_MCP_PASS build=$($finished.return_code) test=$($checked.return_code) msbuild=$($compiled.return_code) tasks=3"