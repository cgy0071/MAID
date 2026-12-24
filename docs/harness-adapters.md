# Built-in harness adapters

MAID compiles client support into the executable. Users do not install plugins. Run `maid --clients` for the installed build and `maid --diagnose` for the running host. A saved conversation is not proof that it is safe to stop a client.

## Secretary and bridge access

The setup form and the designated secretary's `window_context.secretary_policy.configured_launch_flags` use the adapter's launch flags. Fresh and resumed launches request the same limits; only fresh chats receive the initial brief when supported. These flags do not attest to filesystem isolation. The secretary writes only in its own workspace.

`BridgeAccess::Messages` (Claude) supports ordinary messaging. `Workflow` (Codex and AGY) also supports workflow operations. Capability alone grants no authorization.

## Adding a client

AGY and Claude Code receive a request to use the native maid_receipts reply tool first. The quoted shell command is only for sessions where the tool is absent. A denial, timeout or uncertain result is not permission to submit a second receipt. This is an instruction to the client, not a guarantee that it loaded the tool.

Set `receipt` on the adapter for ordinary tasks: `CodexTool` and `DshTool` name their MCP tools, `Bash` quotes the executable for Claude and Pi, and the default uses PowerShell. This setting does not grant bridge access. Plain messages, direct Shell input and checked workflow packets bypass this formatter.

Register an `editor` probe before enabling follow-up delivery. Codex and AGY
inspect visible rows for drafts, active work and blocking prompts. DSH checks
the complete editor frame, including continuation lines. Windows Shell relies
on host cursor and path checks. Only Codex and AGY declare `automatic=true`;
this requires an editor probe and never overrides host policy or input leases.

Declare mouse behavior with `pointer`. Without a profile, no native selection, forwarded click or client history in read-only mode is enabled. Codex opts into all three. Claude opts into native selection only; scrolling during a drag belongs to that selection. AGY shows the local copy hint. Mouse reporting alone does not establish clipboard support. Keep live-frame, viewport, input lease and mouse protocol checks at the call sites.

The optional `escape` sequence replaces a plain Windows Esc press. AGY receives a down/up pair and handles rewind timing itself. `eof_interrupt=true` lets Pi and DSH treat a single Ctrl+D as a possible interruption, like Ctrl+C. Neither flag authorizes a keypress or proves that the client exited.

Register optional capabilities on the client row. `idle` recognizes an empty composer; without it the probe returns false. `prompt_limit` defaults to 20 visible lines; AGY needs the entire screen for startup menus. `windows_input` transforms bytes for manual and queued input on Windows only. Preserve paste boundaries and non-text bytes. The host owns submission checks and the final Enter key.

1. Register the executable and optional package in [adapters.rs](../workbench/src/adapters.rs). Start with plain launch, one task at a time, no resume and no handoff. Discovery must not start a client.
2. Add read-only probes under [adapters](../workbench/src/adapters). Use current visible rows in display order. Check stale prompts, wrapping, drafts and another client's output. Unknown state is not idle. Hold blocks submission; Reset also requires a new receive grant.
3. For history, implement exact project filtering and ownership checks in [history.rs](../workbench/src/history.rs). ID arguments and verified file paths are distinct. Test duplicates, moved logs and mismatched projects.
   Declare `history` in the adapter row. AGY and Claude share Owned. Grok assigns an ID only on a new launch. Pi and DSH can switch chats in process and drop stale bindings when verification fails. Only Pi polls bound sessions, using its observer to skip redundant catalog scans. The host acquires resume locks and persists results.
4. Enable managed handoff only after isolated tests prove empty input, clean exit, identity continuity and a single restored window. Manual exit and manual recovery remain separate capabilities.

The host controls permissions, grants, credentials, process lifetime and writes. A probe never authorizes input. New launch strategies require review in [session.rs](../workbench/src/session.rs). Include embedded runtime assets in the host digest in [build.rs](../workbench/build.rs). Adapter source files are included automatically.

Run `cargo test --locked --manifest-path workbench/Cargo.toml` from the repository root. Run client-specific ignored tests separately in isolated profiles. Never use active project windows as fixtures.
