# MAID - Multi-Agent Inter-harness Dispatch

English | [中文](README.zh-CN.md)

[Secretary guide](workbench/src/secretary-guide.en.md) covers workspace status, upgrades and task delivery.

[Offline QQ and Weixin demo](docs/secretary-messaging.md) (source only; no live accounts).

**A lightweight multi-project AI terminal workbench and project secretary.**

When juggling multiple coding or research projects, you should not have to hop across a dozen terminals to track what each AI changed. MAID offers two modes that work independently or together:

- **Windows Native Terminal Workbench (start here)**: a fast single-binary Rust TUI. Extract and run with **no Python, AWO, or Herdr required** to manage a pinned secretary, multiple projects, and persistent background sessions.
- **Optional Python CLI & AWO Workflows**: for **read-only knowledge study** ([study](docs/study.md)), **draft-first approval gates**, and **independent review with evidence IDs**, paired with a compatible backend such as [AWO](https://github.com/cgy0071/agent-workflow-orchestrator).

---

## 1. Windows Native Terminal Workbench

### Installation and version management

New installations default to **stable**. Run this command in PowerShell on Windows x64. No administrator access is needed.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1 | iex"
```

Open a new PowerShell or CMD window and run `maid`. **Upgrading an older installation?** If it does not recognize `install` or `update`, rerun the installer above once and open a new terminal.

**Still seeing old upgrade instructions?** `maid update` uses a cached PowerShell manager. To refresh only that script, run this once in PowerShell. It leaves the client version, channel, project index and running host unchanged. For a custom installation, append `-InstallDir 'D:\your-install-folder'`.

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1))) -RefreshManagerOnly
```

| Action | Command |
|---|---|
| Start the current version | `maid` |
| Update without changing channels | `maid update` |
| Download and switch to the latest preview | `maid install preview` |
| Download and return to the latest stable release | `maid install stable` |
| Show the current version | `maid --version` |
| Check the executable path, project index and background host | `maid --diagnose` |
| Try isolated sample projects | `maid --demo` |

**Preview** gives you early access to features that may still have bugs. Both channels use your live projects and sessions. Switching back to stable does not undo data changes. To explore the interface separately, run `maid --demo`.

`maid update` stays on the current channel. If only an older version is available or the feed lists no preview for a preview installation, the installed version stays active. Use `maid install stable` to switch explicitly.

After switching channels, run `maid --diagnose`. If it reports `Host: compatible`, continue working. For `Update ready`, see [Switching the background host](#switching-the-background-host). If the host is newer than the workbench after a downgrade, run `maid install preview` and finish active work before downgrading again.

### Portable ZIP and first steps

Download `MAID-<version>-windows-x64.zip` from [GitHub Releases](https://github.com/cgy0071/MAID/releases/latest) to run without installation. The `install` and `update` commands require the installer's `maid.cmd` launcher. For portable copies, download each new release manually.

1. **Extract the full ZIP** and double-click `maid.exe` (or run `maid.exe --demo` for isolated examples and `maid.exe --pty-smoke` for a local terminal self-check).
2. Choose **Local Shell** to try multi-window orchestration immediately without Python, AWO, Herdr, or a model account, or launch installed Codex CLI, Claude Code, or Antigravity CLI clients directly.
3. See the [Windows guide](docs/windows-workbench.md) for details, or build from the [Rust source](workbench/).

Run `maid --diagnose` to identify the executable, project index and host, or `maid --clients` to compare history, receiving and host upgrade support. See [built-in adapters](docs/harness-adapters.md) for the extension contract. On Home, press `/` to find a project, client or role, `Alt+I` for the inbox or `Alt+J` for recent tasks. Switch views with Tab. In Resume, `/` searches saved titles in this project.

### Window context and restart

Use the [optional skill](skills/maid-workbench/SKILL.md) with the installer switch `-InstallSkill`. In a managed client, send `{"op":"window_context"}` to `maid bridge` or call the MCP tool of the same name. It returns your current role, task and handoff. When Ctrl+C actually exits a client, look for CLIENT EXITED. Click Restart to resume a linked chat, or New chat to start fresh with the same role, task and handoff. The R shortcut runs the action shown. Use Shell opens a project shell when available; finish shell work and type `exit` before restarting. Close removes the window.

### Ask the secretary to check the workspace

Press S, choose an AI client that can run commands and ask "Which projects have queued tasks? Which windows are waiting for receipts?" The pinned secretary can check window roles, activity and input leases on the current host. The read-only query excludes chat text. Renaming a regular window does not grant access.

```mermaid
flowchart LR
    A[Pinned secretary] -->|Read only| B[Current host]
    B --> C[Queued] --> E[Alt+J Check delivery]
    B --> D[Sent] --> F[Alt+I Check receipts]
```

If the installer reports a compatible host, keep your conversations open. If the query is unavailable, check the running host version. Run `maid --secretary-guide en` for offline help.

### Switching the background host

After installation, open PowerShell outside MAID and run `maid --diagnose`. If the host is compatible, keep working. If an update is pending, save drafts, finish tasks and release input with `Ctrl+]`. Run `maid --upgrade-host --check` for a read-only check.

- **Ready** means MAID can restart the idle client with verified history. When all windows are ready, run `maid --upgrade-host` and verify the restored chats.
- **Wait** gives the reason for each blocked window. For missing history, check Resume before exiting. For working clients, wait for completion and check again.
- **Preview rc.7** adds Grok recovery. If the running host offers `maid --upgrade-host --stage-ready`, this optional command exits ready clients now. Keep their entries. They remain unavailable until you resolve the remaining blockers and run `maid --upgrade-host`. A running rc.6 host requires the regular switch first.

**Manual fallback** if automatic recovery is unavailable. Closing the workbench leaves clients running. [中文说明](README.zh-CN.md#更新后台宿主)

1. Save drafts and Shell work. Press `Ctrl+]` to release input. Check tasks with `Alt+J` and replies with `Alt+I`. Wait for work to finish.
2. Even idle clients count as live. For clients still running, verify that history is saved and exit from inside each client. **Close** removes the window and can prevent automatic recovery. Shell processes cannot be restored.
3. Quit old workbenches. In a fresh PowerShell outside MAID, check the binary and index with `maid --diagnose`, then run `maid --prepare-host-upgrade` for the installed workspace. If it reports **Kept**, check the reason before retrying. Leave newer or unverified hosts alone.
4. Start `maid`. In another terminal run `maid --diagnose` and look for **Host: compatible**. Check restored conversations and tasks. Use Resume for saved chats that did not reopen. See `maid --secretary-guide en` for troubleshooting.

### Interface and visual hierarchy

The workbench uses a minimal **3-object split layout** (pinned Secretary, Projects, and Conversations). Main panels show only data and controls, while contextual key hints live in a dedicated 1-line footer that updates with focus:

![MAID v0.11.2 Windows Native Terminal Workbench live screenshot](docs/images/workbench-overview.png)

The screenshots show MAID running in Windows with sample projects and conversations.

At 72 columns or wider, the left sidebar stays open by default. Below 72 columns, MAID shows one full-width pane at a time. Click **[Conversation]** in the project tree or **[Projects]** in a conversation to switch. The conversation opens read-only.

Three border styles distinguish MAID controls from live terminal output:
- **Management & preview**: cool cyan rounded thin border with a subtle slate tint, separated from output by `-- Terminal preview --`.
- **Focused read-only**: **amber double-line border** (`LIVE - READ ONLY`) over the native terminal canvas to prevent accidental typing.
- **Focused typing**: press `Enter` for a **bright green double-line border** (`LIVE - TYPING`), `Ctrl+]` to return to read-only, and `Ctrl+B` to toggle the left sidebar.

![Focused live terminal with bright green double-line border and persistent project tree](docs/images/workbench-live-typing.png)

### Remote terminals

On the home screen press `?` to see **Remote mode**. Press `R` or click the footer control to cycle through Auto, On and Off for this window. Auto detects UU remote CMD, SSH and Windows Remote Desktop. To override detection at launch, set `MAID_LOW_TRAFFIC=1` for On or `MAID_LOW_TRAFFIC=0` for Off.

Remote mode slows refresh when idle. A remote reader wraps the chat locally. Once you start typing, the client fits that window. To use the larger local display again, tap **Ctrl+] Read only** in the typing window or press `Ctrl+]`. Keep the local chat at the latest output and bring it to the foreground. It retries automatically. Use `Ctrl+L` in the local preview or read-only chat to redraw and retry.

The installed `maid.cmd` launcher requests Codex copy-on-select and Claude flicker reduction on both channels. It preserves existing settings for `MAID_CODEX_COPY_ON_SELECT` and `CLAUDE_CODE_NO_FLICKER`. Set the former to `0` before starting the host to leave copying to Codex's own configuration. Launching `maid.exe` directly skips the launcher defaults.

If dragging is unavailable, press `Y` in a read-only chat. Use the arrow keys and `Space` to mark rows or `A` for the visible screen, then `C` to copy to the Windows clipboard. Press `Esc` to return. Copying to a phone depends on clipboard sharing in the remote client.

### Key capabilities

- **Send messages across windows** with `Ctrl+K` or `[Send message]`. Click a target in the sidebar. Choose `Message` for plain text, `Task` for a receipt or `Task + return` to see the summary in the source window. Codex and AGY receive new messages automatically at an empty, idle prompt. For other clients, choose `Allow limited` under `[Receiving]` in the target window. Tasks queued before upgrading keep their original rules.

![Cross-window Send message form with click-to-select target and Message, Task, and Task + return modes](docs/images/workbench-send-task.png)

- **Roles and cross-project handoff**: press `Alt+E` to edit `Role`, `Task`, and `Handoff note` in a clean 3-section form with concrete example placeholders; assigned roles appear directly as badges in the sidebar and target pickers, and `Alt+T` transfers them across projects to an existing or newly created window (refusing silent overwrites).

![Edit role and task 3-section form with distinct input wells and example placeholders](docs/images/workbench-edit-role.png)

- **Persistent background host with version auto-upgrade**: live sessions keep running after you close the workbench; reopening or connecting a second frontend reattaches seamlessly with single-writer lease protection. Newer frontends automatically replace idle older hosts on launch, and idle background hosts exit automatically.
- **Truecolor inheritance, draggable divider, and responsive pane sizing**: child clients inherit frontend truecolor preference, drag the divider to resize the sidebar, and read-only views redraw automatically on maximize/fullscreen and keep scrollback intact when narrowed.
- **Split panes, terminal search, and git change review**: pin a conversation with `Alt+V` and swap panes with `Tab`, search retained terminal history with `Ctrl+F`, and press `Alt+D` to inspect tracked git changes (`W` creates a worktree from `HEAD`, `V` queues a review with another AI session).
- **Free secretary folder selection**: press `S` to configure the secretary; cycle between the recommended folder and registered projects with `Left/Right`, or press `Enter` to browse any folder (`[Use this folder]`, `.. (Parent folder)`, `.. (Drives)`, and `Ctrl+L` address input).
- **New or resume**: `N` starts a fresh chat. Press `A` to find saved conversations in this project. For an occupied Codex chat, press `Enter` to resume. For occupied Claude Code or Antigravity CLI chats, press `Shift+Enter` to request native resume. Avoid sending messages from both windows at once.
- **Read or link**: `V` reads saved Codex or Claude messages. `L` pins a chat or links it to the selected sidebar entry. External helps identify open windows; MAID does not capture Herdr screens.

![Claude Code conversation in use: Enter reads saved messages, Shift+Enter requests native resume](docs/images/workbench-resume.png)

### Shortcuts

| Shortcut | Action |
|---|---|
| `Up/Down`, `Left/Right` | Move across tree and form fields / cycle choices; in folder browser, `Left` opens parent (drives at root) |
| `Enter` / `Esc` | Enter conversation, unlock typing, confirm choice / return to previous view |
| `Ctrl+]` / `Ctrl+B` / `Ctrl+L` | Return to read-only / toggle left sidebar / redraw preview or read-only chat, or edit the folder address while browsing |
| `Y` | Open copy view in a read-only chat |
| `N` / `S` / `P` / `A` | Start a fresh chat / Secretary setup / Add project folder / Find saved conversations |
| `Alt+E` / `Alt+T` / `Delete` | Edit role & task / Transfer across projects / Close session or remove project index (with confirm) |
| `/` / `Alt+I` / `Alt+J` | Search projects, clients, or roles (or saved titles in Resume) / Open inbox / Recent tasks |
| `Alt+V` + `Tab` / `Ctrl+F` / `Alt+D` | Pin & swap split panes / Search terminal history / Inspect git changes (`W` worktree, `V` review) |
| `V` / `L` / `Shift+Enter` / `R` (in `A`) | Read saved messages / Pin or link history / Request native resume on occupied chats / Refresh |
| `PgUp/PgDn` / Mouse wheel | Scroll the pane under the cursor without hijacking the sidebar |
| `?` / `Q` | Open quick guide and index path / Detach and quit from home (sessions stay alive) |

---

## 2. Optional Python CLI & AWO Workflows

**Local progress report (source only)**: Pipe the UTF-8 JSON result of an authorized `workspace_status` query with `progress=true` to `python -X utf8 tools/secretary_progress.py`. This lists tasks among the five latest incoming records per non-secretary window, with role, delivery ID, reason and next step. A reply is not approval. Raw JSON cannot establish a review verdict; only the local controller can join verified AWO evidence. Keep the detailed report local.

Add `--handoff` to group the same snapshot by window, including offline windows. Each entry separates current task and handoff notes from recent deliveries. `no_recent_task_evidence` means the five most recent incoming records contain no tasks; older work may still exist. Keep these notes out of private chat.

On the local reviewer, pass the result of `review_snapshot` to `progress_report` or `handoff_report` after checking AWO evidence against host receipts. The resulting `review_evidence` identifies the task, receipt sequence, event and generation. Conflicting parent evidence leaves the repair unverified. The JSON CLI ignores supplied review claims.

**Offline private chat demo (source only)**: From the repository root, run `python -X utf8 tools/secretary_demo.py qq` with Python 3.10+. Replace `qq` with `weixin` to simulate Weixin. Use `both` to share a temporary ledger across two independent work chats. Prefix each private message with the platform, e.g. `qq draft q.md Write report` then `weixin confirm`. Weixin cannot confirm the QQ draft. Use `qq confirm` to confirm it locally.

In `both` mode, try `qq projects` or `weixin projects`, then `qq status demo`, `qq tasks demo` or `weixin files demo`. Only project names explicitly listed at local binding time with at least one remaining query permission appear. Existing bindings default to no listing.

After confirming, type `:pending qq` or `:pending weixin` in the local console. Check the work account, sender, destination, task, output and seconds remaining before copying the displayed simulation command. The list excludes expired drafts, changed target instances and previously approved attempts, even when the queue acknowledgement is missing.

To decline one draft, use `:reject qq <ID> <reason>` or substitute weixin. The reason stays in the local ledger. Replaying the confirmation cannot reverse rejection. Submit a new draft to reconsider. The demo deletes its temporary ledger on exit.

After rebinding a private chat, send a new message. The offline ledger rejects events already recorded for that work account and peer under a previous binding, even after restart. Other accounts can use the same event number independently.

For custom offline bindings, use the exact registered project ID, including internal spaces. For example, `status Design Team` queries only `Design Team`, never `Design`. Do not add quotes or leading/trailing spaces.

For a returned task, the local report links the next verified round by window and delivery ID. The original verdict stays visible. If the link is missing or ambiguous, the report keeps the follow-up open. Private replies contain counts only for review queries.

Single-platform examples:

```text
status demo
tasks demo
reviews demo
alerts demo
files demo
draft new.md Write the project report
confirm
quit
```

`tasks demo` counts replies, not approvals. The separately granted `reviews demo` counts AWO rounds awaiting review, returned for repair, accepted or unknown. Both look at the last five incoming records per authorized window. A returned figure and its accepted revision count as two rounds. Missing review evidence stays unknown. The demo simulates one pending review.

`alerts demo` counts up to eight recent events per authorized window. Returning to idle does not mean review passed. Approval prompts are historical; use `status demo` for current activity. The demo explicitly grants this query.

The project and ledger are temporary. File queries return registered metadata only. `confirm` confirms the latest valid draft without dispatching it. Exiting removes the demo data. No login, platform connection or local host is required.

To simulate local approval and a receipt, copy the ID after `confirmed:` and enter `:simulate qq <ID>` or `:simulate weixin <ID>` in the demo console. Do not add a platform prefix, even in dual mode. Only the original chat receives the simulated receipt, once. This does not execute the task, create its output or approve a review.

> Enable this layer when you want **read-only knowledge study, draft-first approval gates, shared scheduling, and independent review with evidence IDs**. MAID and [AWO](https://github.com/cgy0071/agent-workflow-orchestrator) are separate projects with independent releases.

### Workflow overview

![From request to independent review](docs/images/maid-overview.svg)

Describe your goal and scope to your secretary. It drafts an **undispatched task** listing the target project, allowed files, and verification check; **nothing runs until you confirm**. Execution and independent review can run on a compatible AWO backend, and your secretary summarizes the verdict and evidence ID per [Secretary reporting rules](SECRETARY.md).

### Let your AI set up the Python CLI

Copy this prompt into your local AI assistant (Codex, Claude Code, Antigravity CLI, or Cursor) to install and verify safely:

~~~text
Help me set up Multi-Agent Inter-harness Dispatch (MAID) by following docs/setup.md in this repository.
First check Git, Python 3.10+, and installed AI clients. Ask me which folder to use, and install the documented release into a fresh subdirectory.
Run only maid.py doctor to verify the compatible backend.
Do not modify my existing projects, accounts, or keys, and do not make paid model calls or dispatch real work.
Report the check results and the next command, then wait for my decision.
~~~

### What to say to your AI

| I want to... | Say this |
|---|---|
| Find my tools | Scan the native CLIs on this computer and create a private `lanes.json`. If it already exists, show me the available lanes without overwriting it. |
| Learn without starting a task | Open the knowledge library for study only. I understand cache hits; teach me when to evict an entry. Separate cited passages from your explanations, then quiz me. Do not dispatch work. |
| Turn a passage into a draft | Use the original passage I selected, not your analogy. Check that the target task may read it. Show me a draft with its source and location; do not start it. |
| Scope a task by topic | Find authorized performance reports about caching and show me the matches. After I select the evidence, draft a task for the executor lane I name. Limit edits to `src/app.py`; wait for my confirmation before dispatch. |
| Check results and request a repair | Show me what changed, what was tested, and what remains open. Was it delivered or accepted? If the reviewer requested repairs, prepare a linked attempt for just those items and keep the previous review visible. |
| Take over interrupted work | Inspect the last receipt and uncommitted changes without changing anything. Tell me whether the old worker can still write. Show which options are available: continue, take over manually, or reassign to another lane. Wait for my choice. |

### Core modules and everyday commands

1. **Multi-client secretary chat** (built-in `agy`, plus bundled JSON profiles for Claude Code and Codex CLI):
   ~~~powershell
   python maid.py --thread ./chat-agy chat --secretary agy
   python maid.py --thread ./chat-claude chat --secretary ./examples/secretary-claude.json
   python maid.py --thread ./chat-codex chat --secretary ./examples/secretary-codex.json
   ~~~
2. **Draft-first approval gate**:
   ```powershell
   python maid.py request --profile <PROFILE> --thread <THREAD_DIR> --secretary agy "Fix sum in app.py"
   python maid.py --thread <THREAD_DIR> start --confirm-execute # dispatch only after you approve
   python maid.py --thread <THREAD_DIR> status                  # check verdict and evidence ID
   ```
3. **Tool discovery, knowledge study, and topic-scoped requests** (see [study guide](docs/study.md) for local file formats):
   - Discover lanes: `python -B maid.py doctor --lanes` (pass `lanes.json` to validate names without granting permissions)
   - Study mode: `python -B maid.py study --library library.json --target target.json --draft-out draft.json` (`ask QUESTION`, `open 1`, `draft 1`; omit target and draft options to study only)
   - Find evidence by topic: `python -B maid.py request --query "inference latency" --target target.json --out draft.json`
   - Select a lane for an ordinary request: `python -B maid.py request --profile profile.json --thread THREAD --lanes lanes.json --lane codex-default "Review the examples"` (do not combine `--lane` with `--query`)
4. **Multi-project runs, rework, and interruption recovery**:
   Append each operation below to `python -B maid.py runs --index projects.json --project PROJECT --run RUN`:

   | Operation | When to use it |
   |---|---|
   | `prepare` | Prepare the indexed run (needs `evidence_route` to attach citations) |
   | `start --confirm-execute --draft draft.json --draft-digest SHA256` | Confirm dispatch using the displayed `draft_sha256` |
   | `status` | Read changes, checks, and remaining issues (delivery, review, and merge shown separately) |
   | `session --action records` | Locate delivery records and workspace (`focus` or `resume` when supported) |
   | `rework` | Prepare a linked repair attempt from review comments; inspect with `status --rework-attempt` |
   | `recover` | Inspect the last receipt, uncommitted changes, and allowed handoff options |
   | `recover --handoff reassign --state-version VERSION --lanes lanes.json --reassign-lane LANE --confirm-execute` | Prepare a lane reassignment; inspect with `status --handoff-attempt` before starting |

   ![Switch projects without losing a task](docs/images/maid-multiproject.svg)

   ![Read access is checked twice](docs/images/maid-knowledge.svg)

5. **Shared scheduling and secretary inbox**:
   - Shared controller status: `python maid.py shared --index <INDEX.json> --project research status --task T-A`
   - Secretary inbox (requires an AWO backend with inbox support): `python maid.py inbox wait --dir INBOX --archive INBOX/read` (waits for one UTF-8 Markdown/JSON report and archives it atomically; exit codes: `0` received, `1` timed out, `2` error)

---

## 3. Three things that always stay in your hands

1. **Independent role choices**: pick your secretary separately from the workers that execute tasks.
2. **Explicit boundaries**: you approve which files and projects are in scope.
3. **Verified outcomes**: rely on explicit task receipts, independent review verdicts, and evidence IDs rather than unverified claims.

## Further reading

- [Windows workbench guide](docs/windows-workbench.md) - [Rust workbench source](workbench/)
- [Python CLI setup and troubleshooting](docs/setup.md) - [Troubleshooting](docs/setup.md#troubleshooting)
- [Knowledge study guide](docs/study.md) - [Secretary reporting rules](SECRETARY.md)
- [AWO backend workflow and review engine](https://github.com/cgy0071/agent-workflow-orchestrator#readme)


## Windows sounds

The host plays the system information sound when work settles to idle and the warning sound for an approval prompt. These reflect visible client activity, not verified success. All frontends share alerts. To mute, create an empty mute-sounds file in the matching native-workbench-state/host-* folder beside the project index. Remove it to unmute without restarting.

For approval sounds only, create an empty `mute-sounds.finished` file in the same folder. For completion sounds only, use `mute-sounds.approval`. Global mute overrides both. Simultaneous alerts play at most one sound, prioritizing unmuted approvals. Muting preserves the secretary’s alert history and unmuting never replays it.
