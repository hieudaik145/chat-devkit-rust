# Chat DevKit — configuration and advanced usage

For first-time installation, see the [quick start](../README.md).

## Run

    $env:CHAT_DEVKIT_ALLOWED_ROOTS = (Get-Location).Path
    .\target\release\chat-devkit.exe

You can start the verified release binary through the launcher:

    .\scripts\start-devkit.ps1 -AllowedRoots (Get-Location).Path -Port 8776

If another process is using `target/release/chat-devkit.exe`, do **not** terminate it
just to build. Use a separate output directory, port, and binary path:

    cargo build --release --target-dir .target-validation
    .\scripts\start-devkit.ps1 -BinaryPath '.\.target-validation\release\chat-devkit.exe' -Port 8780 -AllowedRoots (Get-Location).Path

Local acceptance commands for a running server on its configured port:

    .\scripts\smoke-mcp.ps1 -Url 'http://127.0.0.1:8780/mcp'

Default root is the current directory. Change CHAT_DEVKIT_ALLOWED_ROOTS to a semicolon-separated list of authorized development roots. Other options:

| Variable | Default |
| --- | --- |
| CHAT_DEVKIT_HOST | 127.0.0.1 |
| CHAT_DEVKIT_PORT | 8776 |
| CHAT_DEVKIT_ALLOWED_ROOTS | process working directory |
| CHAT_DEVKIT_EXECUTABLES | git,cargo,rustc,dotnet,msbuild,cmake,make,ninja,rg,python,node,npm |
| CHAT_DEVKIT_ENABLE_POWERSHELL | false |
| CHAT_DEVKIT_BYPASS_PERMISSIONS | false |
| CHAT_DEVKIT_MAX_FILE_BYTES | 536870912 |
| CHAT_DEVKIT_MAX_OUTPUT_BYTES | 262144 |
| CHAT_DEVKIT_MAX_LINE_BYTES | 65536 |
| CHAT_DEVKIT_MAX_PROCESSES | 16 |
| CHAT_DEVKIT_BLOCKING_TASKS | 8 |
| CHAT_DEVKIT_CONCURRENT_SEARCHES | 4 |
| CHAT_DEVKIT_SEARCH_THREADS | 1 |
| CHAT_DEVKIT_WORK_TIMEOUT_SECONDS | 30 |

File reads stream SHA-256 and line counts while retaining only the requested
character range. Exact hashes and line counts still require a full scan; files
larger than `CHAT_DEVKIT_MAX_FILE_BYTES` are rejected. Process and Git output are
drained continuously but retained within byte budgets. Process status/output
expose `output_truncated`, `buffered_bytes` (including line-separator budget) and
`max_output_bytes`. Oversized process lines retain their prefix; older complete
lines are evicted first. Git retains the tail of stdout/stderr. Up to 128 process
records are retained, with active records protected from eviction.
`output_complete` means both streams were drained to EOF; buffered output
can still be truncated by the configured limits. `process_wait` reports
`running` and `wait_timed_out` independently of output completeness.
`kill_process` targets the direct child owned by its task, not the whole
process tree. After that child exits, pipe draining has a one-second grace
period. Inherited pipes that remain open are closed, the task completes
with `output_complete=false` and `output_truncated=true`, and independent
child processes are not automatically terminated. Do not assume stopping a
DevKit task stops every descendant or detached service.

`apply_patch` accepts exact single-file unified diff hunks (optionally with
one ordinary Git diff preamble). Hunk counts, old/new positions, context and
newline markers must match; malformed or multi-file patches are rejected
before any write. Unchanged lines keep their original terminators; newly
added lines use the first existing line-ending style (LF for empty files).
Use `\ No newline at end of file` when the affected line has no terminator.
Patch targets must be valid UTF-8 and within the configured file byte limit.

`git_branch` and `git_snapshot` return aggregate `return_code`,
`output_truncated`, `truncated_fields` and individual `return_codes`.
A zero exit code does not imply complete output. Read-only Git commands
avoid optional index writes, fsmonitor and external diff/textconv drivers.

Search respects ignore files and skips generated directories by default. Pass
`include_ignored=true` to `search_text` or `find_files` to include them (`.git`
internals remain excluded). One search thread avoids worker startup for small
trees; configure more threads for large workspaces after benchmarking. Search
and filesystem/Git work have separate concurrency pools, each with an admission
limit of eight times its worker count. Excess calls return a retryable busy error;
queued calls time out. Running file reads and searches cooperatively check the
configured execution deadline and request cancellation. The server admits up to
128 tool calls and 16 active managed processes by default.
The process limit is configurable; the request limit is fixed.

`throughput_info` reports limits plus measured per-tool p50/p95/p99, mean/max,
queue time, errors, cancellations and in-flight counts. Percentiles use the last
256 completed calls per tool; aggregate counters and histogram counts cover the
server lifetime. Logs use JSON completion events with request ID and local call
ID; arguments and payloads are not logged. Duration covers local dispatch and
result conversion, excluding HTTP serialization, tunnel and model time.
`result_json_bytes` measures the successful MCP result before transport encoding;
error/cancelled calls report zero. `server_info` includes the build profile and
Git revision (`+dirty` indicates uncommitted Rust/build inputs).

All limits must be positive integers. Set them in the process environment or the
managed launcher's `.env` and restart to apply. Default logging is
`RUST_LOG=warn,chat_devkit=info`; standard `RUST_LOG` overrides are supported.
The release profile uses ThinLTO and one codegen unit. Native CPU-specific code
generation and panic-abort behavior are not enabled.

## Performance measurement

Use the included benchmark harness to measure performance on your own machine.

The benchmark discovers the managed endpoint from `.runtime/devkit.pid.json`,
or accepts an explicit URL. Comparison with another server is optional:

```powershell
.\scripts\benchmark-local.ps1 -Iterations 100 -Warmup 10
.\scripts\benchmark-local.ps1 -Url http://127.0.0.1:8814/mcp -Workload all -Concurrency 4
.\scripts\benchmark-local.ps1 -Url http://127.0.0.1:8814/mcp -CompareUrl http://127.0.0.1:8815/mcp -Workload read,search
```

Use `-Root`, `-ReadPath` and `-OutputPath` to select inputs and the report path.
Reports under `.runtime/benchmarks/` contain raw samples, error counts, workload
arguments and server identities. The client reuses HttpClient connections and
measures asynchronous HTTP/body completion; PowerShell JSON validation is outside
the per-request timer. This differs from the historical Invoke-RestMethod client.
Compare binaries using the same harness and inputs; short warm local samples are
not a production p99/SLO or a tunnel-latency measurement.

## Bypass permissions / Allow All (opt-in)

`chat-devkit` supports an explicit, high-trust local development mode:

    cargo build --release --target-dir .target-validation
    .\scripts\start-devkit.ps1 -BypassPermissions -BinaryPath '.\.target-validation\release\chat-devkit.exe' -Port 8780 -AllowedRoots (Get-Location).Path

Equivalent environment setting for direct binary startup:

    $env:CHAT_DEVKIT_BYPASS_PERMISSIONS = 'true'
    .\.target-validation\release\chat-devkit.exe

In this mode: filesystem roots are **not enforced** (including read/write/search and process cwd), arbitrary executables including absolute executable paths are permitted, and `run_powershell` is enabled automatically. `server_info` reports `bypass_permissions: true`. This setting defaults to **false**; `-EnablePowerShell` alone is not bypass.

Bypass does **not** elevate Windows privileges or remove operating-system ACLs. It does not disable protective checks against writes to `.env*`, credential key files or Git `.git/config` / `.git/hooks`, and `expected_sha256` still prevents unintended overwrites. Shell commands can themselves write files outside those checks; use this mode only with a trusted local client and intentionally authorized repositories.

Verify both modes with independent running servers on separate ports:

    .\scripts\smoke-bypass.ps1 -DefaultUrl 'http://127.0.0.1:8787/mcp' -BypassUrl 'http://127.0.0.1:8788/mcp'

PowerShell is available only after explicit trusted-session opt-in:

    $env:CHAT_DEVKIT_ENABLE_POWERSHELL = 'true'

Executable names are allowlisted, but child-process arguments and opted-in shell scripts are **not an OS-level sandbox**. Keep the server bound to loopback and use trusted clients and repositories. DevKit blocks writes to typical credential files and Git config/hooks, even inside allowed roots. A server restart ends the in-memory process registry.

## Build and test from an MCP client

Use `run_process` for project-specific commands. For example, launch
Cargo tests with arguments `{"executable":"cargo","args":["test","--all-targets","--locked"],"cwd":"."}`,
then pass the returned `task_id` to `process_wait`. Check the actual exit
code and test output. DevKit manages the process; the client or project CI
chooses the commands and defines the verification and release policy.

For other installed toolchains, use the same `run_process` interface:

| Executable | Example arguments |
| --- | --- |
| `dotnet` | `["build","MyApp.csproj"]`, `["test","MyTests.csproj"]` |
| `dotnet` | `["msbuild","MyApp.csproj"]` (SDK MSBuild) |
| `msbuild` | `["MyApp.sln"]` (standalone MSBuild on PATH) |
| `python` | `["-m","pytest"]` |

Select an allowed working directory containing the project and verify each
command's exit status and output completeness via `process_wait`. Install the toolchain and add its
executable to the allowlist if needed. DevKit does not automatically choose
or fall back between build tools. For Windows `.cmd` launchers such as
`npm.cmd`, use `run_powershell` if explicitly enabled.

## Managed configuration and smoke tests

Managed scripts read the repository's ignored `.env` or explicit `-EnvFile`.
Nonempty process environment settings take precedence. Without an allowed-root
setting, the managed launcher uses the repository root. The foreground launcher
does not load `.env`. Logs and PID records live under ignored `.runtime/`.
Stop and restart commands verify PID, creation time and executable path before
termination. Setup validates the running server's tool catalog, annotations,
permissions, executable allowlist and configurable resource limits. A reused
binary can still be older than the checkout: check the reported revision and
rebuild explicitly after source updates.

For the MCP smoke test, start a server with the repository root
allowed on an isolated port, then run:

```powershell
.\scripts\smoke-mcp.ps1 -Url 'http://127.0.0.1:8780/mcp'
```

The MCP smoke test uses Python for process cancellation. Python is not required
for normal server setup.
