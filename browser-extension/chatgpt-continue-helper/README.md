# Continue Helper Standalone

An optional Chromium Manifest V3 extension for continuing long ChatGPT Web coding sessions. It works independently of the Chat DevKit MCP server. The helper manages browser-side conversation continuity; ChatGPT and your authorized tools still own the actual coding work.

## Install

1. Clone or download this repository and open `chrome://extensions`, `brave://extensions`, or `edge://extensions` in your browser.
2. Enable Developer mode, choose **Load unpacked**, and select `browser-extension/chatgpt-continue-helper` (this directory contains `manifest.json`).
3. Pin the extension, open a supported ChatGPT conversation, and refresh that page once after installation or an extension update.
4. Turn on **Auto Monitor & Send**, then explicitly select **Monitor this tab**. New conversations are not automatically enrolled. Do not monitor the same conversation with another automation extension at the same time.

No MCP server, remote debugging port, database, browser CLI or native host is required. The optional log host is described below. This is an independent community extension, not an official ChatGPT feature.

## Continuation protocol

Use your existing ChatGPT custom MCP plugin or normal Chat conversation. To opt into automatic continuation, add this instruction to the task or its Project instructions:

```text
Continue only the authorized task. Respect permissions and account limits.
At the end of each response, emit exactly one of these as the final line:
CONTINUE_HELPER_STATUS: CONTINUE_REQUIRED
CONTINUE_HELPER_STATUS: READY_FOR_RUNTIME_TEST
CONTINUE_HELPER_STATUS: BLOCKED_NEEDS_USER
Use CONTINUE_REQUIRED only if there is more work you can safely do.
Use READY_FOR_RUNTIME_TEST only when the requested work and required checks
are complete. Use BLOCKED_NEEDS_USER when you need input or permission.
```

Only a final, standalone protocol line is recognized; prose about context size or tool budgets is not a continuation signal. A visible, known transient rendering/stream error may also request continuation after an observed user turn. Ambiguous message delivery timeouts, account limits, approval dialogs, attachments and user drafts require attention rather than automatic replay.

| Control | Behavior |
| --- | --- |
| Silent Monitor (default on) | Inspect selected tabs without activating the browser window or switching tabs. A quiet renderer probe may attempt browser lifecycle recovery. |
| Auto Refresh (default off) | With separate per-tab opt-in, refresh idle pages on the configured interval (1–120 min). In silent mode, only a background tab with a visible load error and verified safe composer qualifies. Unknown renderer health requires manual checking. |
| Custom Continue Prompt | Optional per-tab override for ordinary auto/manual continuation and non-ambiguous transient-error continuation. Enable **Use Custom Continue Prompt**, enter multiline text and save; blank or disabled uses the default. Reset clears it. Changes apply to the next continuation without reloading. Queue items, Goal Gate and handoff requests remain independent. |
| Max continues | Default 12, configurable from 1 to 50. Applies to confirmed continuation sends in the current queued task; a confirmed queued prompt starts a new task. |
| Wake & check | Explicitly focus the selected tab and check whether its renderer responds. |
| Continue / Refresh now | Explicit request, with the same route, generation, draft, attachment, approval and pending-action guards. |
| Tab monitor | Inspect all supported open ChatGPT tabs, select individual tabs, focus, wake, refresh, continue and queue prompts. |
| Prompt queue | Store up to 40 prompts per conversation; send the next item only on READY and remove it only after confirmed delivery. The included Generic Feature Review pack has five ordered review prompts. |
| Goal Gate | On READY, request a review against the saved goal before releasing the next queued task. A new READY response is required after the review. The marker is not independent proof of completion. |

## Conversation handoff

Supported routes are ordinary `/c/<conversation-id>` threads and Project `/g/g-p-…/c/<conversation-id>` threads, plus their matching new-chat landing pages. Unsupported or changed routes are not automated.

- **Automatic:** a visible native conversation-length error opens a new conversation with the bounded recent-context snapshot, without sending another request to the exhausted source. A settled assistant response consisting of the known length-limit notice alone may also simulate migration: it requests a verified summary from the still-responsive source using the existing one-shot handoff lane. It is not treated as a native error and cannot authorize a native fallback on its own. Estimated tokens, remaining context, quotas, message limits and prose quoting the notice do not trigger migration.
- **Manual:** **Handoff to new chat** requests a summary from a responsive source. The helper waits for a summary tagged with the unique request ID. If a native length error prevents completion after delivery of the request was confirmed, the existing snapshot is the fallback. A missing or ambiguous receipt is held.
- A new tab is opened in the same browser. Project handoff first opens the source route and follows a verified visible Project link; it does not send a prompt on an unrelated Project or an occupied composer. If the Project link cannot be verified, navigate the target tab to the correct Project home manually.
- The queue, goal, custom continuation prompt (including its enabled flag) and monitoring settings transfer only after the matching user message is observed in a new conversation of the same Project (or a new ordinary chat). The source chat is preserved; no chat is deleted.

The snapshot is historical context, not a verified checkpoint. Missing messages, virtualized history or a very large exchange may prevent a complete handoff. The helper stops for review if it cannot construct a usable snapshot or establish the destination and delivery.

## Local data and safety

- Global automation, per-tab selection, persistent diagnostics and recent-context capture are off by default. Silent mode is on. Automation is restricted to supported non-incognito ChatGPT tabs.
- **Recent context cache** is a separate opt-in, including when Monitor is off. It stores the five most recent complete user/assistant exchanges plus a possible pending user message; individual messages are not silently cut. The cache is capped at 512 KiB per conversation, 16 conversations and approximately 3 MiB overall. Disable capture and choose **Clear cached context** to remove it. Without capture, handoff can still temporarily store the visible recent snapshot.
- Queue text, goal text, custom continuation prompts, cached conversation text and unresolved handoff state are stored in local extension storage. They may contain sensitive information; avoid sensitive conversations or leave capture and automation off. Removing the extension clears its browser-local data. No additional chat archive or context estimator is used.
- The `debugger` permission is used for short-lived lifecycle recovery and verified UI clicks on the selected/authorized tab. It does not connect to an external debugger or emulate user activity. No credentials, approval clicks or private service endpoints are required.
- A send receipt is persisted before a trusted click. Only a matching new user turn confirms delivery; a cleared composer alone does not. If delivery is unclear, inspect the actual conversation and use **Pause unresolved send or handoff** before enabling automation again. A held queue item must be deliberately edited/saved or deleted. There is no automatic second click.
- Selections are restored for the same tab and conversation after extension/service-worker reload. Browser restart clears tab selections because tab IDs may be reused; unresolved sends/handoffs are held. Changing to a different existing conversation requires selection again. A selected empty landing may bind its first thread.

## Optional local diagnostics (Windows)

Only fixed event metadata is appended to daily JSONL logs. No prompts, responses, drafts or credentials are written by the log host. You need the .NET 8 SDK to build/install the host and the .NET 8 runtime to run it. Find the unpacked extension ID on the browser's extensions page, then from the repository root run:

```powershell
.\browser-extension\chatgpt-continue-helper\install-log-host.ps1 -ExtensionId '<your-extension-id>'
```

The installer registers a current-user Native Messaging host for the explicitly supplied extension ID(s). Turn on **Persistent diagnostics**, grant the optional browser permission, and click **Check log host**. Logs are under `%LOCALAPPDATA%\ChatDevKitContinueHelper\logs`. The extension continues working if the host is absent.

To remove the host without deleting diagnostic logs:

```powershell
.\browser-extension\chatgpt-continue-helper\uninstall-log-host.ps1
```

## Development and verification

The portable decision rules live in `core.js`, the browser workflow and durable receipts in `background.js`, and DOM inspection/composer guards in `content.js`. Popup and dashboard use extension-only messages bound to the current route. There are no additional MCP tools.

From the repository root (Node.js 22+ and optional .NET 8 SDK):

```powershell
node --test tests/continue-helper/*.test.cjs
dotnet build tools/continue-helper-log-host/ContinueHelperLogHost.csproj -c Release
```

The regression suite covers routing, protocol decisions, queue and goal gates, cache limits, worker reload, restart holds and home/Project migration with simulated browser APIs. These tests do not establish compatibility with every live ChatGPT DOM version. For browser acceptance, load the extension in a disposable profile, confirm off-by-default behavior, exercise a harmless status-marked conversation, queue a harmless prompt, and verify manual handoff, draft protection, silent behavior and native log status. To test simulated migration without consuming a conversation limit, have the assistant return exactly: "You've reached the maximum length for this conversation, but you can keep talking by starting a new chat." Verify a source handoff request, one destination, and restored per-tab prompt settings. Do not force a real conversation or account limit.
