# Chat DevKit

A standalone native Rust MCP server for software development, covering filesystem, search, Git, process management, build/test and validated release workflows.

## Project

- High-level design: docs/high-level-design.md
- Endpoint: http://127.0.0.1:8776/mcp (Streamable HTTP)
- Health: http://127.0.0.1:8776/healthz
- Development tool catalog: 26 tools covering files, parallel search, Git, shell/process, build/test and validated release workflows.
- Rust stable 1.99 or later; Windows x64 is the primary deployment target.

## Build

Open PowerShell in this repository:

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test --all-targets
    cargo build --release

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
    .\scripts\smoke-dotnet.ps1 -Url 'http://127.0.0.1:8780/mcp'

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

Search respects ignore files and skips generated directories by default. Pass
`include_ignored=true` to `search_text` or `find_files` to include them (`.git`
internals remain excluded). One search thread avoids worker startup for small
trees; configure more threads for large workspaces after benchmarking. Search
and filesystem/Git work have separate concurrency pools, each with an admission
limit of eight times its worker count. Excess calls return a retryable busy error;
queued calls time out. Running file reads and searches cooperatively check the
configured execution deadline and request cancellation. The server admits up to
128 tool calls, 16 active managed processes and two build validations by default.
The process limit is configurable; the request and validation limits are fixed.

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

## MSBuild compatibility

The `msbuild` MCP tool prefers standalone `msbuild.exe` when available.
On .NET SDK-only Windows installations where `msbuild.exe` is not on
`PATH`, it falls back to `dotnet msbuild` with the same project/configuration
arguments. Only an executable-not-found error triggers the fallback; build
failures and permission errors are returned to the caller.

## Build, validate and release from an MCP client

The new workflow tools supplement the existing low-level build/process tools:

1. Call `build_validate` with `repo`, `kind` (`cargo` or `dotnet`), and an
   expected build output path in `artifact`. For .NET use `project` and
   optionally `test_project` if tests are in a different project. Choose
   `configuration` as `Release` or `Debug` (default `Release`).
   Example: `{"repo":"D:\\workspace\\myapp","kind":"cargo","artifact":"target/release/myapp.exe"}`.
2. Receive `validation_id`. Poll `validation_status` until `PASS` or
   `FAIL`. Cargo runs fmt, Clippy, actual unit tests, and build. .NET runs
   build followed by `dotnet test` with the selected test project. A 0 exit
   code with **no verifiable executed tests is FAIL**, not a green result.
   Every step has a separate managed process task and exit code. Final
   validation includes repository Git HEAD, artifact SHA-256 and persisted
   JSON evidence under `.runtime/workflows`.
3. Call `release_run` with the PASS `validation_id`, `health_url` such as
   `http://127.0.0.1:9000/healthz`, and `args` for the compiled application.
   It refuses changed Git HEAD, dirty worktrees, mismatched artifact hash, a
   health endpoint already in use, and an attempt to run the currently serving
   DevKit binary. Native executables run directly; .NET DLLs run via
   `dotnet <artifact.dll>`. The new process must produce HTTP 200 on the
   loopback health endpoint; otherwise it is stopped and marked
   `ROLLED_BACK`. It never overwrites or stops an unrelated existing service.
4. Call `release_status` with the `release_id` to check process and health.
   The returned `task_id` can be stopped using the existing `kill_process`
   tool. Release admission is serialized to avoid concurrent duplicate runs.

Workflow IDs/process management are **session-scoped** to the Rust server;
JSON evidence survives restart but active workflows are not resumed/adopted.
No automatic release swap or migration of an existing service is performed.
The `allow_dirty=true` option permits exploratory validation of WIP, but
`release_run` still requires a clean matching Git HEAD; commit and rerun
validation before release. This avoids claiming an uncommitted build is a
verified release.

Full E2E proof (isolated Git repositories and local health servers, no
production impact):

```powershell
cargo build
.\scripts\smoke-workflow.ps1
```


## Managed local runtime (Windows)

The PowerShell lifecycle scripts load an ignored repository-root `.env`
(or an explicit `-EnvFile` path). Nonempty process environment settings take
precedence over the file. If no allowed roots are configured, the managed
launcher uses this repository.

```powershell
Copy-Item .\config\example.env .\.env
# Edit allowed roots and port if needed.
cargo build --release
.\scripts\start-all.ps1
.\scripts\status.ps1
.\scripts\doctor.ps1
.\scripts\restart-all.ps1
.\scripts\stop-all.ps1
```

The scripts track only processes they start, checking PID, creation time and
executable path before stopping. Logs and PID records are under ignored
`.runtime/`. An unmanaged listener is not stopped or reused. The foreground
launcher (`start-devkit.ps1`) does not load `.env`.

## Connect an MCP client

Use Streamable HTTP with `http://127.0.0.1:8776/mcp`; the health endpoint is
`http://127.0.0.1:8776/healthz`. No external service or account is required
for local use.

**Security:** the MCP endpoint has no built-in authentication. Anyone able to
call it can invoke development tools. Do not expose it directly to the internet
or an untrusted network. Remote clients require independently configured,
authenticated HTTPS transport restricted to authorized users; that infrastructure
is not included. The allowed roots and executable allowlist are application-level
controls, not an OS sandbox. Keep bypass and PowerShell disabled unless deliberately
needed.

## Tests

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo build --release --locked
.\scripts\smoke-lifecycle.ps1
```

Python is needed only by the MCP smoke test to exercise process cancellation;
the .NET SDK is needed for optional .NET smoke tests. The validated workflow
also has a separate integration test described above. Windows x64 is the
primary target; other platforms have not been validated for this distribution.

## License

MIT — see [LICENSE](LICENSE).
