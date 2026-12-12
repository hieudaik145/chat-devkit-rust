param(
    [ValidateRange(1,100000)][int]$Iterations = 100,
    [ValidateRange(0,1000)][int]$Warmup = 10,
    [ValidateRange(1,128)][int]$Concurrency = 1,
    [string]$Url = '',
    [string]$CompareUrl = '',
    [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path,
    [string]$ReadPath = '',
    [ValidateSet('read','batch','search','find','git','all')][string[]]$Workload = @('read'),
    [string]$OutputPath = ''
)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $Url) {
    $record = Join-Path $repoRoot '.runtime/devkit.pid.json'
    $Url = if (Test-Path -LiteralPath $record) { (Get-Content -LiteralPath $record -Raw | ConvertFrom-Json).endpoint } else { 'http://127.0.0.1:8776/mcp' }
}
if (-not $ReadPath) { $ReadPath = Join-Path $Root 'README.md' }
if (-not $OutputPath) { $OutputPath = Join-Path $repoRoot ('.runtime/benchmarks/' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff') + '.json') }
if ('all' -in $Workload) { $Workload = @('read','batch','search','find','git') }

Add-Type -AssemblyName System.Net.Http
if (-not ('ChatDevKitBenchmarkClient' -as [type])) {
    Add-Type -ReferencedAssemblies System.Net.Http -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Net.Http;
using System.Text;
using System.Threading.Tasks;
public sealed class ChatDevKitBenchmarkSample {
    public double ElapsedMs;
    public int Status;
    public int Bytes;
    public string Body;
    public string Error;
}
public static class ChatDevKitBenchmarkClient {
    private static async Task<ChatDevKitBenchmarkSample> Send(HttpClient client, string url, string body) {
        var watch = Stopwatch.StartNew();
        try {
            using (var request = new HttpRequestMessage(HttpMethod.Post, url)) {
                request.Content = new StringContent(body, Encoding.UTF8, "application/json");
                using (var response = await client.SendAsync(request).ConfigureAwait(false)) {
                    var content = await response.Content.ReadAsStringAsync().ConfigureAwait(false);
                    watch.Stop();
                    return new ChatDevKitBenchmarkSample { ElapsedMs = watch.Elapsed.TotalMilliseconds,
                        Status = (int)response.StatusCode, Body = content, Bytes = Encoding.UTF8.GetByteCount(content) };
                }
            }
        } catch (Exception error) {
            return new ChatDevKitBenchmarkSample { ElapsedMs = watch.Elapsed.TotalMilliseconds, Error = error.Message };
        }
    }
    public static ChatDevKitBenchmarkSample[] Batch(HttpClient client, string url, string[] bodies) {
        var tasks = new Task<ChatDevKitBenchmarkSample>[bodies.Length];
        for (int i = 0; i < bodies.Length; i++) tasks[i] = Send(client, url, bodies[i]);
        return Task.WhenAll(tasks).GetAwaiter().GetResult();
    }
}
'@
}

$endpoints = @(@{Name='primary';Url=$Url})
if ($CompareUrl) { $endpoints += @{Name='comparison';Url=$CompareUrl} }
$cases = @{
    read = @{Tool='read_file';Arguments=@{path=$ReadPath;start_line=1;end_line=30}}
    batch = @{Tool='read_files';Arguments=@{paths=@(Get-ChildItem -LiteralPath (Join-Path $Root 'src') -Filter '*.rs' -File -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -First 20 | ForEach-Object FullName);start_line=1;end_line=30}}
    search = @{Tool='search_text';Arguments=@{root=$Root;query='PERF_BENCH_ABSENT_7af2c91f';pattern='*.rs';limit=200}}
    find = @{Tool='find_files';Arguments=@{root=$Root;pattern='*.rs';limit=200}}
    git = @{Tool='git_status';Arguments=@{repo=$Root}}
}
$script:BenchmarkId = 700000
function New-Request([string]$Tool, $Arguments) {
    $script:BenchmarkId++
    return (@{jsonrpc='2.0';id=$script:BenchmarkId;method='tools/call';params=@{name=$Tool;arguments=$Arguments}} | ConvertTo-Json -Compress -Depth 20)
}
function Get-Response($Sample) {
    if ($Sample.Error) { throw $Sample.Error }
    if ($Sample.Status -ne 200) { throw "HTTP $($Sample.Status)" }
    $response = $Sample.Body | ConvertFrom-Json
    if ($response.error -or $response.result.isError) { throw 'MCP tool failed' }
    return $response.result
}
function Percentile([double[]]$Data,[double]$Quantile) {
    if (-not $Data.Count) { return $null }
    $sorted = @($Data | Sort-Object)
    return [Math]::Round($sorted[[Math]::Floor(($sorted.Count - 1) * $Quantile)],3)
}

$previousConnectionLimit = [Net.ServicePointManager]::DefaultConnectionLimit
[Net.ServicePointManager]::DefaultConnectionLimit = [Math]::Max(128,$Concurrency)
$handler = [Net.Http.HttpClientHandler]::new()
$handler.UseProxy = $false
$client = [Net.Http.HttpClient]::new($handler)
$client.Timeout = [TimeSpan]::FromSeconds(95)
$client.DefaultRequestHeaders.TryAddWithoutValidation('Accept','application/json, text/event-stream') | Out-Null
$client.DefaultRequestHeaders.TryAddWithoutValidation('MCP-Protocol-Version','2025-11-25') | Out-Null
$rows = [Collections.Generic.List[object]]::new()
$identities = @{}
$failures = 0
try {
    foreach ($endpoint in $endpoints) {
        $probe = [ChatDevKitBenchmarkClient]::Batch($client,$endpoint.Url,@((New-Request 'server_info' @{})))[0]
        $info = Get-Response $probe
        $identities[$endpoint.Name] = if ($info.structuredContent) { $info.structuredContent } else { $info.content[0].text | ConvertFrom-Json }
    }
    foreach ($name in $Workload) {
        $case = $cases[$name]
        foreach ($endpoint in $endpoints) {
            for ($i=0; $i -lt $Warmup; $i++) {
                $probe = [ChatDevKitBenchmarkClient]::Batch($client,$endpoint.Url,@((New-Request $case.Tool $case.Arguments)))[0]
                $null = Get-Response $probe
            }
            $samples = [Collections.Generic.List[double]]::new()
            $bytes = [Collections.Generic.List[int]]::new()
            $errors = 0
            $watch = [Diagnostics.Stopwatch]::StartNew()
            for ($offset=0; $offset -lt $Iterations; $offset += $Concurrency) {
                $count = [Math]::Min($Concurrency,$Iterations - $offset)
                $bodies = @(for ($i=0; $i -lt $count; $i++) { New-Request $case.Tool $case.Arguments })
                foreach ($sample in [ChatDevKitBenchmarkClient]::Batch($client,$endpoint.Url,$bodies)) {
                    try { $null = Get-Response $sample; $samples.Add($sample.ElapsedMs); $bytes.Add($sample.Bytes) }
                    catch { $errors++ }
                }
            }
            $watch.Stop()
            $failures += $errors
            $row = [ordered]@{
                endpoint_name=$endpoint.Name;url=$endpoint.Url;workload=$name;tool=$case.Tool;arguments=$case.Arguments
                attempted=$Iterations;successful=$samples.Count;errors=$errors;warmup=$Warmup;concurrency=$Concurrency
                p50_ms=(Percentile $samples.ToArray() 0.50);p95_ms=(Percentile $samples.ToArray() 0.95);p99_ms=(Percentile $samples.ToArray() 0.99)
                mean_ms=if($samples.Count){[Math]::Round(($samples | Measure-Object -Average).Average,3)}else{$null}
                response_bytes_mean=if($bytes.Count){[Math]::Round(($bytes | Measure-Object -Average).Average,0)}else{$null}
                observed_successful_calls_per_second=[Math]::Round($samples.Count / $watch.Elapsed.TotalSeconds,2)
                samples_ms=$samples.ToArray()
            }
            $rows.Add($row)
            Write-Output ('BENCH endpoint={0} workload={1} n={2} concurrency={3} errors={4} p50_ms={5} p95_ms={6} mean_ms={7}' -f $endpoint.Name,$name,$samples.Count,$Concurrency,$errors,$row.p50_ms,$row.p95_ms,$row.mean_ms)
        }
    }
    $report = [ordered]@{
        measured_utc=[DateTime]::UtcNow.ToString('o');client='HttpClient reused connections; async batches; timer includes response body and UTF-8 decoding, excludes PowerShell JSON validation'
        note='Warm local HTTP measurements; no tunnel/model time. Batch throughput includes harness overhead and is not server capacity. Percentiles use sorted floor((n-1)*q).'
        servers=$identities;results=$rows.ToArray()
    }
    $absoluteOutput = [IO.Path]::GetFullPath($OutputPath)
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($absoluteOutput)) | Out-Null
    $report | ConvertTo-Json -Depth 30 | Set-Content -LiteralPath $absoluteOutput -Encoding UTF8
    Write-Output "Saved $absoluteOutput"
    if ($failures) { throw "$failures benchmark requests failed; see the saved report" }
} finally {
    $client.Dispose()
    [Net.ServicePointManager]::DefaultConnectionLimit = $previousConnectionLimit
}
