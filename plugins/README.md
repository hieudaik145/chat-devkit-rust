# Optional workflow plugins

Choose Browser, Desktop, or both. These independent skills-only packages use
the same Chat DevKit MCP connection; neither supplies new MCP tools.

## 1. Install the CLI once

Install [Node.js](https://nodejs.org/) (supported LTS, with npm). In Windows
PowerShell, choose one:

| Workflow | Commands |
| --- | --- |
| Browser | `npm.cmd install -g agent-browser`, then `agent-browser.cmd install` |
| Desktop | `npm.cmd install -g agent-desktop` |
| Both | `npm.cmd install -g agent-browser agent-desktop`, then `agent-browser.cmd install` |

Skip installs for CLIs you already have. The browser download is needed for
the independent browser session workflow. Reopen PowerShell if npm's global
command directory is not yet on PATH.

Upstream installation references:
[agent-browser](https://agent-browser.dev/installation) and
[agent-desktop](https://github.com/vercel-labs/agent-desktop/blob/main/docs/install.md).

## 2. Start DevKit

From the repository root on first setup:

```powershell
.\scripts\setup.ps1 -Workflow Browser,Desktop
```

Use `-Workflow Browser` or `-Workflow Desktop` for just one. This explicitly
enables PowerShell for trusted automation, checks the selected CLI, verifies
MCP and reads the CLI's live skill through DevKit. No UI action is performed.

If you previously set up without PowerShell, edit your `.env` to set
`CHAT_DEVKIT_ENABLE_POWERSHELL=true` (leave bypass false), clear any conflicting
process environment override, and stop the owned server before rerunning:

```powershell
.\scripts\stop-all.ps1
.\scripts\setup.ps1 -Workflow Browser,Desktop
```

Keep the server private. Shell commands run with the Windows user's
permissions; root scoping is not a shell sandbox.

## 3. Connect and load the skill

Connect your own MCP endpoint as described in the [main README](../README.md).
Confirm `server_info`, `run_powershell` and `process_wait` are available in
your client's actual DevKit connection.

| Package | Standalone skill |
| --- | --- |
| [agent-browser-workflow](agent-browser-workflow/README.md) | [SKILL.md](agent-browser-workflow/skills/agent-browser-devkit/SKILL.md) |
| [agent-desktop-workflow](agent-desktop-workflow/README.md) | [SKILL.md](agent-desktop-workflow/skills/agent-desktop-devkit/SKILL.md) |

Import the selected package directory using your client's supported portable
plugin installation flow, or import the indicated skill folder into a client
that supports standalone skills. If a client accepts only project instructions,
use the skill as project instructions alongside your MCP connection.

For local Codex, a simple installation without a plugin marketplace is to
copy the selected skill directory (not just its manifest) to
`$HOME/.agents/skills/` for user-wide use, or to `.agents/skills/` in the
target project. Do not overwrite an existing skill without reviewing it.
Start a new session after installation. See the
[official skill location reference](https://developers.openai.com/api/reference/cli).

For ChatGPT Web, separately [register your own authenticated remote MCP
integration](https://developers.openai.com/api/docs/guides/custom-mcp-server),
then load these instructions using a supported skill/plugin installation flow. Source folders do not register a cloud plugin. No fixed
App ID or hosted endpoint is included; installation depends on your client
and available account features.

## 4. First test in the target client

- Browser: "Use Agent Browser via Chat DevKit to open example.com in a new,
  isolated browser session, verify its title, and close only that session."
- Desktop: "Use Agent Desktop via Chat DevKit to read status and count open
  Windows windows without clicking or changing anything."

A setup PASS proves the local server and live CLI skill lookup, not installation
in a new client or successful UI automation. Verify the requested state in
that client. Do not bypass browser approval or Windows access controls.
