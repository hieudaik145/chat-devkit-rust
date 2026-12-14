# Chat DevKit Rust

**Use ChatGPT Web as a coding agent for your own Windows development machine.**

Chat DevKit is an open-source Rust MCP server designed to connect to ChatGPT
as a custom MCP plugin. In a normal Chat conversation, ChatGPT can inspect
your actual repositories, edit source code, run terminal commands, debug
issues, build and test projects, review changes, and perform Git operations
with your authorization.

The goal is a Codex-like, end-to-end coding workflow inside ChatGPT Web,
using your local files and installed toolchains rather than a separate
cloud checkout or manual copy/paste.

```text
ChatGPT Web (Chat mode)
    -> Your private Chat DevKit MCP plugin
    -> Secure MCP Tunnel (or authenticated remote connection)
    -> Chat DevKit Rust on your Windows PC
    -> Local repositories, Git, terminal, build/test tools
    -> Optional browser and desktop CLI workflows
```

ChatGPT provides the reasoning and decides the next development action;
DevKit provides the actual tools and execution results. It is not a
replacement model, a bundled Codex runtime, an IDE, or a CI/CD service.
It supports other compatible MCP clients as well, but ChatGPT Web is the
primary intended workflow.

## What you can do in ChatGPT

| Coding lifecycle | Example capability |
| --- | --- |
| Understand and plan | Explore repositories, search symbols, inspect Git history and current changes. |
| Implement and fix | Read and edit real local files; apply targeted patches. |
| Debug and validate | Reproduce problems, inspect logs, run builds and tests using your existing toolchains. |
| Review | Inspect diffs and test output, identify regressions, refine the implementation. |
| Git and delivery | Create commits, manage branches or push changes using Git commands when authorized. |
| UI testing (optional) | Use the Browser/Desktop skills to inspect and verify running applications. |

DevKit is language-agnostic: Rust, .NET, Python, Node.js and other
installed toolchains run through the same process tools. Project-specific
build, test and release decisions remain with you and the coding agent.

## Key features

- Native Rust MCP server with bounded file reads, parallel search and process output.
- Scoped filesystem access, allowlisted executables and opt-in PowerShell.
- Run project-specific build and test commands through managed processes.
- Optional browser and Windows desktop workflows using the same MCP connection.
- Optional [Continue Helper Standalone](browser-extension/chatgpt-continue-helper/README.md) browser extension for selected ChatGPT conversations: guarded continuation with per-tab custom prompts, prompt queue, goal review and conversation handoff (native length errors or simulated limit notices). No additional MCP tools or server required.

## Available MCP tools (19)

| Category | Tools | What you can do | Count |
| --- | --- | --- | ---: |
| Server & diagnostics | `server_info`, `throughput_info` | Inspect server identity, permissions, resource limits and runtime metrics. | 2 |
| Filesystem | `list_directory`, `read_file`, `read_files`, `write_file`, `apply_patch` | List, read and edit files with bounded reads, atomic writes and optional hash checks. | 5 |
| Search | `find_files`, `search_text` | Find files by glob and search workspace text with regex/glob filters. | 2 |
| Git | `git_status`, `git_diff`, `git_branch`, `git_snapshot` | Inspect branch, HEAD, status and diffs without changing repository history. | 4 |
| Process & shell | `run_process`, `run_powershell`, `process_status`, `process_output`, `process_wait`, `kill_process` | Launch commands and manage DevKit-owned tasks with bounded output. | 6 |
| **Total** | | | **19** |

`run_powershell` requires explicit PowerShell opt-in (or the separately opted-in
bypass mode); it is disabled by default. Use `run_process` with your installed
toolchains for build and test commands. Browser and desktop automation use
these existing tools through optional skills, not additional MCP tools.

The MCP client can discover the current tool schemas through `tools/list`.
See [the server implementation](src/server.rs) and
[configuration and command examples](docs/reference.md) for details.

## Quick start (Windows)

**Prerequisites:** Git for Windows, [Rust stable](https://rustup.rs/) (1.99 or
later; Windows x64 MSVC tested), Visual Studio C++ Build Tools/Windows SDK,
and Windows PowerShell 5.1 or later. No Python, Node.js or .NET is required
to build the core server.

From Windows PowerShell:

```powershell
git clone https://github.com/hieudaik145/chat-devkit-rust.git
cd chat-devkit-rust
.\scripts\setup.ps1 -AllowedRoots 'D:\projects'
```

Replace `D:\projects` with your existing development directory (or a
specific repository). Omit `-AllowedRoots` only if you want the DevKit
repository itself to be the allowed root. Add `-EnablePowerShell` only if
you deliberately need trusted PowerShell execution.

Setup creates an ignored `.env` if absent, builds the locked Rust release
using Cargo's build cache, starts the local server, and verifies identity,
all 19 tool names and annotations, allowed roots, executable allowlist,
PowerShell/bypass settings and resource limits. Run it again to reuse a
matching owned server without rebuilding or restarting. The first build
needs access to uncached Cargo dependencies.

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

## Connect ChatGPT Web (primary use case)

After local setup, DevKit listens on a private loopback endpoint:

| Setting | Value |
| --- | --- |
| Transport | Streamable HTTP |
| Local MCP URL | `http://127.0.0.1:8776/mcp` |
| Health | `http://127.0.0.1:8776/healthz` |

Use the actual endpoint printed by setup if you changed the port.

### 1. Connect the private server to ChatGPT

ChatGPT Web cannot call your PC's loopback address directly.
The recommended connection is OpenAI's
[Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels),
where available. Create a tunnel in your own OpenAI Platform organization
and associate it with the ChatGPT workspace you intend to use. You need
the relevant tunnel permissions and a runtime API key. Download the
[official tunnel-client](https://github.com/openai/tunnel-client/releases/latest)
and follow its `help quickstart` and the HTTP-server setup in the official
guide. Set its upstream MCP URL to the local URL printed by DevKit setup.
Keep API keys in your local credential/configuration mechanism, not in
this repository or ChatGPT prompts.

After configuring a named profile (for example `chat-devkit`), verify it
and start the connection in a separate PowerShell window:

```powershell
tunnel-client doctor --profile chat-devkit --explain
tunnel-client run --profile chat-devkit
```

Use your actual profile name and installed executable path. Keep DevKit
and the tunnel client running while using ChatGPT. This is an outbound
private connection, not a public plugin distribution endpoint.

Alternatively, use your own authenticated HTTPS MCP endpoint that securely
forwards to DevKit. Do not expose the unauthenticated DevKit server
directly on a public URL or open an inbound port for it.

The server, setup scripts and optional workflow skills are included here.
Tunnel credentials, account connections, hosted infrastructure and a
preinstalled ChatGPT plugin are not included.

### 2. Create your own custom MCP plugin

In ChatGPT Web, with an account/workspace permitted to create and use
custom MCP plugins:

1. Open **Plugins**, choose **+**, then **Add custom MCP server**.
2. Name the connection `Chat DevKit`.
3. Select **Tunnel** and choose your own configured tunnel, or enter your
   authenticated remote MCP URL. Configure authentication for your connection.
4. Review the elevated-risk warning and create the plugin only if you
   understand and trust the server and its access.
5. Install the plugin in your account or authorized workspace.

See the current [OpenAI custom MCP setup guide](https://developers.openai.com/api/docs/guides/custom-mcp-server)
and [account/workspace requirements](https://help.openai.com/en/articles/12584461-connecting-custom-mcp-servers-in-chatgpt).
Account availability, tool permissions and confirmation behavior depend on
the client and workspace policy.

### 3. Start coding in Chat mode

Open a normal ChatGPT conversation (not Deep Research), type `@` and select
your installed Chat DevKit plugin. Start with a read-only check:

> Use Chat DevKit's server_info to verify the allowed roots, then list my
> project directory and inspect its Git status. Do not modify anything yet.

Confirm the actual tool results refer to your intended Windows workspace.
Then use a development prompt such as:

> Use Chat DevKit to investigate the bug in this repository. Inspect the
> source and reproduce the problem, make the smallest correct fix, run
> the relevant tests, review the Git diff and report the actual results.
> Do not commit, push or deploy unless I ask.

ChatGPT can call the tools repeatedly within a conversation to carry out
this lifecycle. No Codex installation is required. Tool availability,
model behavior, confirmations and conversation limits still apply; this is
not a guarantee of identical capabilities or autonomous operation to Codex.

### Security and connection boundaries

The local MCP endpoint has no built-in authentication. Connect only
trusted clients and restrict the tunnel or authenticated remote endpoint
to authorized users. Root and executable checks are application-level
controls, not an OS sandbox. PowerShell and bypass are off by default;
enabling shell permits commands with the permissions of the Windows
account running DevKit. Tool inputs and results travel to the AI client;
do not use it on data that you are not authorized to share.

Public GitHub source does not mean your personal development machine is a
public MCP service. Each user creates their own private connection.

### Updating DevKit

After updating the source, finish any active development tasks, then from
this repository run:

```powershell
.\scripts\stop-all.ps1
git pull --ff-only
.\scripts\setup.ps1
```

If using a custom `-EnvFile`, pass it to setup again. Do not use
`-UseExistingBinary` when you intend to rebuild from source. Setup warns
about a revision mismatch and rejects incompatible tool metadata or runtime
configuration. In ChatGPT Plugins, refresh the installed custom MCP server
connection after changing tools, schemas or annotations; reconnect/select
it in a new chat if needed. Check `server_info` before continuing.
See the [OpenAI plugin quickstart](https://developers.openai.com/plugins/build/app-quickstart).

### Other MCP clients (optional)

A compatible local MCP client can connect directly to the Streamable HTTP
loopback URL without a remote tunnel. For example, in a local Codex CLI:

```powershell
codex mcp add chat-devkit --url http://127.0.0.1:8776/mcp
codex mcp list
```

Use your configured port. Call `server_info` to verify the connection.
This is an alternative client, not a prerequisite for ChatGPT Web.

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
| Running server has old settings or tool metadata | Stop the owned server, run setup with the intended configuration and refresh the ChatGPT plugin connection. |
| Startup/health failure | Run `doctor.ps1` and inspect `.runtime/logs/devkit.stderr.log`. |
| Local checks pass but ChatGPT cannot call tools | Check the tunnel client is ready and linked to the intended workspace (or verify your authenticated HTTPS connection), plugin installation and permissions. Call `server_info` from ChatGPT. |

## CI-built binary (optional)

The [Windows CI workflow](.github/workflows/ci.yml) builds and tests the
server, then uploads a `chat-devkit-windows-x64` artifact containing
`chat-devkit.exe` and `SHA256.txt` after successful checks. Once a successful
run is available, select the artifact for the same commit as your checkout,
verify the executable's SHA-256 against the included checksum, and place it
at `target\release\chat-devkit.exe` in the checkout. Run:

```powershell
Get-FileHash .\target\release\chat-devkit.exe -Algorithm SHA256
.\scripts\setup.ps1 -AllowedRoots 'D:\projects' -UseExistingBinary
```

Compare the hash before running setup. Git and PowerShell are still needed;
a compiler is not needed when using a compatible existing binary.
CI artifacts are not tagged GitHub Releases and may expire. Do not assume
a release download exists until one has been published.

## Development and reference

- [Configuration, performance and advanced usage](docs/reference.md)
- [Architecture and safety contracts](docs/high-level-design.md)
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
See the reference for the additional MCP smoke test.
Windows x64 is the primary tested platform; other platforms have not been
validated for this distribution.

## License

MIT — see [LICENSE](LICENSE). Independently installed upstream CLIs retain
their own licenses.
