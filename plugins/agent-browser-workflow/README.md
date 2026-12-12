# Agent Browser Workflow

Browser automation through your own Chat DevKit MCP connection and the
locally installed `agent-browser` CLI. No extra server or bundled browser.

Follow the [shared workflow setup](../README.md) for installing the CLI,
connecting DevKit and loading the skill. Select `-Workflow Browser`
when you only need browser automation.

Start with an independent session. Download its browser once with
`agent-browser.cmd install` if needed. Attaching to an existing browser
is optional: the skill verifies browser/profile/target identity and
requires approval where applicable. Never expose CDP publicly.

[Skill source](skills/agent-browser-devkit/SKILL.md) |
[Upstream CLI installation](https://agent-browser.dev/installation)
