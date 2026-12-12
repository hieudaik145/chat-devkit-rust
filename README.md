# Chat DevKit Rust

A standalone native Rust MCP development toolkit: files, search, Git, processes,
build/test and validated release workflows. Optional browser and desktop skills
reuse the same 26 MCP tools, without extra MCP servers.

## Quick start (Windows)

**Prerequisites:** Git for Windows, [Rust stable](https://rustup.rs/) (1.99 or
later; Windows x64 MSVC tested), Visual Studio C++ Build Tools/Windows SDK,
and Windows PowerShell 5.1 or later. No Python, Node.js or .NET is required
to build the core server.

From PowerShell in the cloned repository:

```powershell
.\scripts\setup.ps1
```

Setup creates an ignored `.env` if absent, builds the locked Rust release
using Cargo's build cache, starts the local server, and verifies MCP tool
discovery and identity. Run it again to reuse a matching owned server
without rebuilding or restarting. The first build needs access to uncached
Cargo dependencies.

| Want to... | Command |
| --- | --- |
| Use another workspace | `.\scripts\setup.ps1 -AllowedRoots 'D:\projects'` |
| Use multiple roots | `.\scripts\setup.ps1 -AllowedRoots 'D:\projects;D:\work'` |
| Use another port | `.\scripts\setup.ps1 -Port 8780` |
| Enable trusted PowerShell | `.\scripts\setup.ps1 -EnablePowerShell` |
| Use an existing release binary | `.\scripts\setup.ps1 -UseExistingBinary` |

Persistent options apply on first setup. Existing configs are never overwritten.
To change settings, edit `.env`, clear conflicting process environment
overrides and explicitly restart the owned server. Nonempty environment values
take precedence over file settings. Setup rejects conflicting options,
unmanaged port collisions and bypass mode. `-UseExistingBinary` skips the build;
it does not establish source freshness.

If Windows blocks the trusted script, inspect its source, then use
`powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\setup.ps1`
for that invocation only, not a machine-wide policy change.

## Connect your AI client

| Setting | Value |
| --- | --- |
| Transport | Streamable HTTP |
| MCP URL | `http://127.0.0.1:8776/mcp` |
| Health | `http://127.0.0.1:8776/healthz` |

Use the actual URL printed by setup. Register it in a compatible local MCP
client, then call `server_info` to check allowed roots and permissions.
Try: **"Use Chat DevKit to list files in my allowed root."**

For a locally running Codex CLI, register the server once:

```powershell
codex mcp add chat-devkit --url http://127.0.0.1:8776/mcp
codex mcp list
```

Substitute your configured port. See the [official client setup reference](https://developers.openai.com/learn/docs-mcp) for other MCP clients.

ChatGPT Web or another cloud client cannot access your PC's loopback address
directly. Configure your own authenticated HTTPS transport and register its
endpoint with your client. A hosted tunnel or cloud app registration is not
included.

**Security:** this MCP endpoint has no built-in authentication. Never expose
it directly to the internet or untrusted networks. Allow only trusted clients.
Root and executable checks are application-level controls, not an OS sandbox.
PowerShell and bypass are off by default. Enabling shell permits commands
with the permissions of the Windows account running DevKit.

## Browser and desktop automation (optional)

Install only the CLI(s) you need. The [workflow setup guide](plugins/README.md)
has client setup and first-test instructions.

```powershell
# Both workflows; skip CLI installation if already installed.
npm.cmd install -g agent-browser agent-desktop
agent-browser.cmd install
.\scripts\setup.ps1 -Workflow Browser,Desktop
```

Choose `-Workflow Browser` or `-Workflow Desktop` for just one.
Selecting a workflow explicitly opts into PowerShell on first setup.
Setup checks CLI availability and reads the live CLI skill through MCP;
it does not install software automatically or perform UI actions. For an
existing config with PowerShell disabled, enable it deliberately and restart
as described in the [workflow guide](plugins/README.md#2-start-devkit).

## Manage your local server

```powershell
.\scripts\status.ps1
.\scripts\doctor.ps1
.\scripts\restart-all.ps1
.\scripts\stop-all.ps1
```

Use `-EnvFile` consistently if you choose a custom config file.
`stop-all.ps1` uses the repository's owned PID record.
Only owned processes are stopped; an occupied port is not silently reused.
Logs: `.runtime/logs/`.

## Troubleshooting

| Symptom | Action |
| --- | --- |
| Cargo/linker missing | Install Rust/MSVC C++ Build Tools and reopen PowerShell. |
| Port occupied | Choose a free port on first setup or change the existing config. Do not stop another service. |
| CLI missing | Install its npm package and ensure its `.cmd` is on PATH. |
| PowerShell disabled | Set `CHAT_DEVKIT_ENABLE_POWERSHELL=true` in `.env` only for trusted use, clear overrides, restart. |
| Running server has old settings | Stop/restart the owned server; check `server_info`. |
| Startup/health failure | Run `doctor.ps1` and inspect `.runtime/logs/devkit.stderr.log`. |
| Local checks pass but cloud client fails | Check remote transport/authentication; call `server_info` from that client. |

## Development and reference

- [Configuration, performance and advanced workflows](docs/reference.md)
- [Architecture and tool catalog](docs/high-level-design.md)
- [Optional skill packages](plugins/README.md)

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo build --release --locked
.\scripts\smoke-setup.ps1
.\scripts\smoke-lifecycle.ps1
```

Setup/lifecycle smoke tests require a built release and isolated local ports.
Stop this repository's managed instance before running them.
See the reference for additional MCP, .NET and workflow smoke tests.
Windows x64 is the primary tested platform; other platforms have not been
validated for this distribution.

## License

MIT — see [LICENSE](LICENSE). Independently installed upstream CLIs retain
their own licenses.
