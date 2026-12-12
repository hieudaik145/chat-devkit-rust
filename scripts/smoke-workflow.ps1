param(
    [string]$Url = 'http://127.0.0.1:8813/mcp',
    [string]$ServerBinary = ''
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$serverBinary = if ($ServerBinary) { (Resolve-Path -LiteralPath $ServerBinary).Path } else { Join-Path $root 'target\debug\chat-devkit.exe' }
if (-not (Test-Path -LiteralPath $serverBinary -PathType Leaf)) {
    throw "Build the updated debug Rust binary first: $serverBinary"
}
$runtime = Join-Path $root '.runtime'
New-Item -ItemType Directory -Force $runtime | Out-Null
$repo = Join-Path $runtime ('workflow-smoke-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force (Join-Path $repo 'src') | Out-Null
$fixture = Join-Path $root 'tests\fixtures\workflow-smoke'
foreach ($name in @('Cargo.toml','.gitignore','src\main.rs')) {
    Copy-Item -LiteralPath (Join-Path $fixture $name) -Destination (Join-Path $repo $name)
}
$headers = @{Accept='application/json, text/event-stream';'MCP-Protocol-Version'='2025-11-25'}
$script:i=0
$script:passed=0
function Call-Tool([string]$name,$arguments) {
    $script:i++
    $request = @{
        jsonrpc = '2.0'
        id = $script:i
        method = 'tools/call'
        params = @{name=$name;arguments=$arguments}
    } | ConvertTo-Json -Depth 24 -Compress
    $res = Invoke-RestMethod -Method Post -Uri $script:Url -Headers $headers -ContentType 'application/json' -Body $request -TimeoutSec 35
    if ($res.error -or $res.result.isError) {throw "MCP $name failed: $($res | ConvertTo-Json -Compress -Depth 8)"}
    return $res.result.structuredContent
}
function Assert([bool]$value,[string]$name) {
    if(-not $value){throw "ASSERT_FAILED: $name"}
    $script:passed++
}
function Free-Port {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    return $port
}
$port=Free-Port
$hostPort=Free-Port
$base='http://127.0.0.1:' + $hostPort
$myUrl=$base+'/mcp'
$health='http://127.0.0.1:'+$port+'/healthz'
$server=$null
$taskId=$null
$dotnetTaskId=$null
try {
    & git -C $repo init -q
    if($LASTEXITCODE -ne 0){throw 'git init failed'}
    & git -C $repo config user.email 'devkit-smoke@example.invalid'
    & git -C $repo config user.name 'DevKit Smoke'
    & git -C $repo add .
    & git -C $repo commit -qm 'test fixture'
    if($LASTEXITCODE -ne 0){throw 'git commit failed'}
    $env:CHAT_DEVKIT_HOST='127.0.0.1'
    $env:CHAT_DEVKIT_PORT=[string]$hostPort
    $env:CHAT_DEVKIT_ALLOWED_ROOTS=$root
    $env:CHAT_DEVKIT_BYPASS_PERMISSIONS='true'
    $env:CHAT_DEVKIT_ENABLE_POWERSHELL='true'
    $server=Start-Process -FilePath $serverBinary -WorkingDirectory $root -PassThru -WindowStyle Hidden -RedirectStandardOutput (Join-Path $runtime 'workflow-server.stdout.log') -RedirectStandardError (Join-Path $runtime 'workflow-server.stderr.log')
    $ready=$false
    foreach($n in 1..60){
        try{
            $r=Invoke-WebRequest -UseBasicParsing -TimeoutSec 1 -Uri ($base+'/healthz')
            if($r.StatusCode -eq 200){$ready=$true;break}
        }catch{}
        if($server.HasExited){break}
        Start-Sleep -Milliseconds 200
    }
    Assert $ready 'debug MCP startup health'
    $script:Url=$myUrl
    $script:i++
    $payload=@{jsonrpc='2.0';id=$script:i;method='tools/list';params=@{}} | ConvertTo-Json -Depth 10 -Compress
    $tools=Invoke-RestMethod -Uri $myUrl -Headers $headers -Method Post -ContentType 'application/json' -Body $payload
    $names=@($tools.result.tools|ForEach-Object{$_.name})
    Assert ($names.Count -eq 26) '26 tools exposed'
    # Run existing MCP catalog and .NET wrappers on this exact candidate.
    & (Join-Path $PSScriptRoot 'smoke-mcp.ps1') -Url $myUrl -Root $root
    if (-not $?) { throw 'MCP tool regression failed on candidate' }
    & (Join-Path $PSScriptRoot 'smoke-dotnet.ps1') -Url $myUrl
    if (-not $?) { throw 'Dotnet wrapper regression failed on candidate' }
    foreach($tool in @('build_validate','validation_status','release_run','release_status')){
        Assert ($tool -in $names) "exposes $tool"
    }
    $started=Call-Tool 'build_validate' @{repo=$repo;kind='cargo';configuration='Release';artifact='target/release/workflow-smoke.exe'}
    Assert ($started.status -eq 'RUNNING') 'validation started asynchronously'
    $validationId=[string]$started.validation_id
    $status=$null
    foreach($n in 1..600){
        $status=Call-Tool 'validation_status' @{validation_id=$validationId}
        if($status.status -ne 'RUNNING'){break}
        Start-Sleep -Milliseconds 200
    }
    if($status.status -ne 'PASS'){
       throw "Validation failed: status=$($status.status), error=$($status.error), steps=$($status.steps|ConvertTo-Json -Compress)"
    }
    Assert ($status.steps.Count -eq 4) 'cargo fmt/clippy/test/build'
    Assert (@($status.steps|Where-Object{$_.status -eq 'PASS'}).Count -eq 4) 'all validation steps passed'
    Assert ($status.tests_passed -ge 1) 'real test executed'
    Assert ([bool]$status.artifact_sha256) 'artifact digest recorded'
    Assert (Test-Path -LiteralPath $status.evidence_path) 'validation evidence persisted'
    $artifact=[string]$status.artifact
    $data=[IO.File]::ReadAllBytes($artifact)
    try {
        $modified=New-Object byte[] ($data.Length+1)
        [Array]::Copy($data,$modified,$data.Length)
        $modified[$data.Length]=123
        [IO.File]::WriteAllBytes($artifact,$modified)
        $rejected=$false
        try {
            $null=Call-Tool 'release_run' @{validation_id=$validationId;health_url=$health;args=@([string]$port);health_timeout_seconds=6}
        } catch { $rejected=$true }
        Assert $rejected 'artifact SHA tamper denied'
    } finally {
        [IO.File]::WriteAllBytes($artifact,$data)
    }
    $release=Call-Tool 'release_run' @{validation_id=$validationId;health_url=$health;args=@([string]$port);health_timeout_seconds=10}
    $taskId=[string]$release.task_id
    Assert ($release.status -eq 'RUNNING' -and $release.health -eq 'PASS') 'release healthy'
    $readback=Call-Tool 'release_status' @{release_id=$release.release_id}
    Assert ($readback.release.status -eq 'RUNNING' -and $readback.release.health -eq 'PASS') 'release status healthy'
    Assert (Test-Path -LiteralPath $readback.release.evidence_path) 'release evidence exists'
    $dupRejected=$false
    try {
       $null=Call-Tool 'release_run' @{validation_id=$validationId;health_url=$health;args=@([string]$port)}
    } catch {$dupRejected=$true}
    Assert $dupRejected 'duplicate release denied'
    $killed=Call-Tool 'kill_process' @{task_id=$taskId}
    Assert ($killed.running -eq $false) 'release terminated through process manager'
    $taskId=$null
    $stopped=Call-Tool 'release_status' @{release_id=$release.release_id}
    Assert ($stopped.release.status -eq 'EXITED') 'status reflects stopped'
    # Health timeout must kill only the new process, never the running MCP.
    $wrongPort=Free-Port
    $badHealth='http://127.0.0.1:'+$wrongPort+'/healthz'
    $rolled=Call-Tool 'release_run' @{validation_id=$validationId;health_url=$badHealth;args=@([string]$port);health_timeout_seconds=1}
    Assert ($rolled.status -eq 'ROLLED_BACK' -and $rolled.health -eq 'FAIL') 'health failure rolls back owned new process'
    $rolledStatus=Call-Tool 'release_status' @{release_id=$rolled.release_id}
    Assert ($rolledStatus.release.status -eq 'ROLLED_BACK' -and $rolledStatus.process.running -eq $false) 'failed release terminated and persisted'
    # A new source commit invalidates prior validation even if the artifact digest is unchanged.
    Add-Content -LiteralPath (Join-Path $repo 'src/main.rs') -Value '// changed after validation'
    & git -C $repo add .
    & git -C $repo commit -qm 'change source after validation'
    if($LASTEXITCODE -ne 0){throw 'source change commit failed'}
    $headRejected=$false
    try {$null=Call-Tool 'release_run' @{validation_id=$validationId;health_url=$health;args=@([string]$port)}} catch {$headRejected=$true}
    Assert $headRejected 'stale Git HEAD release rejected'

    # .NET workflow uses a separate real MSTest project and releases a framework-dependent DLL.
    $dotnetRepo=Join-Path $runtime ('workflow-dotnet-'+[guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force (Join-Path $dotnetRepo 'SmokeTests') | Out-Null
    $dotnetFixture=Join-Path $root 'tests\fixtures\workflow-dotnet'
    foreach($name in @('.gitignore','SmokeApp.csproj','Program.cs','SmokeTests\SmokeTests.csproj','SmokeTests\ArithmeticTests.cs')){
        Copy-Item -LiteralPath (Join-Path $dotnetFixture $name) -Destination (Join-Path $dotnetRepo $name)
    }
    & git -C $dotnetRepo init -q
    & git -C $dotnetRepo config user.email 'devkit-smoke@example.invalid'
    & git -C $dotnetRepo config user.name 'DevKit Smoke'
    & git -C $dotnetRepo add .
    & git -C $dotnetRepo commit -qm 'test dotnet fixture'
    if($LASTEXITCODE -ne 0){throw 'dotnet fixture git commit failed'}
    $dotVal=Call-Tool 'build_validate' @{
        repo=$dotnetRepo;kind='dotnet';configuration='Release';
        project='SmokeApp.csproj';test_project='SmokeTests/SmokeTests.csproj';
        artifact='bin/Release/net8.0/SmokeApp.dll'
    }
    $dotStatus=$null
    foreach($n in 1..600) {
       $dotStatus=Call-Tool 'validation_status' @{validation_id=$dotVal.validation_id}
       if($dotStatus.status -ne 'RUNNING'){break}
       Start-Sleep -Milliseconds 200
    }
    if($dotStatus.status -ne 'PASS'){throw "dotnet validation failed: $($dotStatus.error), steps=$($dotStatus.steps|ConvertTo-Json -Compress)"}
    Assert (@($dotStatus.steps|Where-Object{$_.status -eq 'PASS'}).Count -eq 2) 'dotnet build plus real test passed'
    Assert ($dotStatus.tests_passed -ge 1) 'real MSTest discovered and passed'
    Assert ([bool]$dotStatus.artifact_sha256) 'dotnet DLL SHA recorded'
    $dotnetPort=Free-Port
    $dotHealth='http://127.0.0.1:'+$dotnetPort+'/healthz'
    $dotRelease=Call-Tool 'release_run' @{validation_id=$dotVal.validation_id;health_url=$dotHealth;args=@([string]$dotnetPort);health_timeout_seconds=10}
    $dotnetTaskId=[string]$dotRelease.task_id
    Assert ($dotRelease.status -eq 'RUNNING' -and $dotRelease.health -eq 'PASS') 'dotnet framework-dependent DLL release healthy'
    $dotRunStatus=Call-Tool 'release_status' @{release_id=$dotRelease.release_id}
    Assert ($dotRunStatus.release.health -eq 'PASS') 'dotnet release_status healthy'
    $dotKilled=Call-Tool 'kill_process' @{task_id=$dotnetTaskId}
    Assert ($dotKilled.running -eq $false) 'dotnet release stopped'
    $dotnetTaskId=$null
    Write-Output "DOTNET_WORKFLOW_E2E_PASS validation=$($dotVal.validation_id) release=$($dotRelease.release_id) tests=$($dotStatus.tests_passed)"
    # A normal .NET library without tests must not be reported as validated.
    $noTestsRepo=Join-Path $runtime ('workflow-no-tests-'+[guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force $noTestsRepo | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'tests\fixtures\dotnet-smoke\Smoke.csproj') -Destination (Join-Path $noTestsRepo 'Smoke.csproj')
    Set-Content -LiteralPath (Join-Path $noTestsRepo '.gitignore') -Value @('bin/','obj/')
    & git -C $noTestsRepo init -q
    & git -C $noTestsRepo config user.email 'devkit-smoke@example.invalid'
    & git -C $noTestsRepo config user.name 'DevKit Smoke'
    & git -C $noTestsRepo add .
    & git -C $noTestsRepo commit -qm 'no test fixture'
    if($LASTEXITCODE -ne 0){throw 'no-tests fixture git commit failed'}
    $noTestVal=Call-Tool 'build_validate' @{
       repo=$noTestsRepo;kind='dotnet';configuration='Release';
       project='Smoke.csproj';artifact='bin/Release/net8.0/Smoke.dll'
    }
    $noTestStatus=$null
    foreach($n in 1..600){
       $noTestStatus=Call-Tool 'validation_status' @{validation_id=$noTestVal.validation_id}
       if($noTestStatus.status -ne 'RUNNING'){break}
       Start-Sleep -Milliseconds 200
    }
    Assert ($noTestStatus.status -eq 'FAIL' -and $noTestStatus.error -like '*no executed tests*') 'zero real tests never validates green'

    Write-Output "WORKFLOW_E2E_PASS assertions=$script:passed validation=$validationId release=$($release.release_id) checks=artifact_sha,git,test,evidence,health,duplicate,stop"
} finally {
    if($dotnetTaskId -and $server -and -not $server.HasExited){
        try { $null=Call-Tool 'kill_process' @{task_id=$dotnetTaskId} } catch {}
    }
    if($taskId -and $server -and -not $server.HasExited){
        try { $null=Call-Tool 'kill_process' @{task_id=$taskId} } catch {}
    }
    if($server -and -not $server.HasExited){
        $actual=(Get-Process -Id $server.Id -ErrorAction SilentlyContinue).Path
        if($actual -and [string]::Equals([IO.Path]::GetFullPath($actual),[IO.Path]::GetFullPath($serverBinary),[StringComparison]::OrdinalIgnoreCase)){
            Stop-Process -Id $server.Id -Force
        }
    }
    Write-Output "WORKFLOW_E2E_AUDIT_FIXTURE=$repo"
}