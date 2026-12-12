# Chat DevKit - High-level design

## Scope

Standalone Rust MCP toolkit, with 26 general-purpose development tools:

- Information: `server_info`, `throughput_info`.
- Files: `list_directory`, `read_file`, `read_files`, `write_file`, `apply_patch`.
- Search: `find_files`, `search_text`.
- Git: `git_status`, `git_diff`, `git_branch`, `git_snapshot`.
- Processes: `run_process`, `run_powershell`, `process_status`, `process_output`, `process_wait`, `kill_process`.
- Build/test: `dotnet_build`, `dotnet_test`, `msbuild`.
- Validated workflows: `build_validate`, `validation_status`, `release_run`, `release_status`.

## Architecture

```text
MCP client -> Streamable HTTP /mcp -> rmcp / Axum tool router
    -> Config: roots, executable allowlist, limits
    -> File operations / search / Git (bounded blocking work)
    -> Tokio process manager (bounded output and task registry)
    -> Validation and release workflows
    -> Per-tool telemetry
```

`src/main.rs` hosts the HTTP service; `server.rs` declares tool schemas and
dispatches requests. Shared registries survive individual HTTP requests but not
server restarts. `config.rs`, `files.rs`, `search.rs`, `git.rs`, `process.rs`,
`output.rs`, `work.rs`, `workflow.rs` and `telemetry.rs` implement their
respective behavior.

## Contracts and safety

- The default bind is loopback; no built-in client authentication is provided.
  Do not expose the endpoint to untrusted networks. Shell/process calls are
  not sandboxed at OS level.
- File paths are canonicalized and scoped to configured roots unless bypass
  is explicitly enabled. File-write tools reject credential and Git control
  paths. Conditional SHA-256 writes and exact-context patches protect
  against stale or partial modifications.
- Search respects ignore files. File scans, outputs and operation admission
  are bounded. The process manager tracks and cancels only its own tasks.
- Build validation records step results, executed test counts, Git HEAD and
  artifact SHA-256. Release requires a matching clean Git revision and
  artifact, available loopback health endpoint and successful health check.
  Failed startup stops only the newly launched process.
- Persisted validation/release records in `.runtime/workflows` are evidence,
  not automatic process recovery or adoption.
- Per-tool telemetry uses bounded samples and omits arguments and payloads.

## Local runtime

The optional Windows PowerShell launcher loads local configuration, starts
the server, checks health and tracks PID ownership and logs under ignored
`.runtime/`. Stop/restart only affect the owned server. Remote transport
and authentication are external to this project.

See [README](../README.md) for configuration, reproducible tests and benchmarks.
