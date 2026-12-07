# Multi-Agent Inter-harness Dispatch - Your Multi-Agent Project Secretary

English | [Chinese](README.zh-CN.md)

When you juggle several coding or research projects at once, you should not have to hop across a dozen terminals to track what each AI changed. **MAID is your multi-agent project secretary**: talk to one secretary about your goals and boundaries, review a clear task draft before any work begins, and get concise, evidence-backed reports when independent review finishes.

**Developer verification kit (not the MAID application):** [Run the offline migration checks](https://github.com/cgy0071/MAID/releases/tag/native-host-m3-preview.1). Download the ZIP and run a sample migration. No Python installation or account required.

Study a personal PDF, Markdown note, or authorized project document with [MAID study mode](docs/study.md). Choose a source, ask follow-up questions, and open a cited passage before saving your own notes.

## Windows Native Terminal Workbench (v0.4.0)

**MAID v0.4.0** is published on [GitHub Releases (v0.4.0)](https://github.com/cgy0071/MAID/releases/tag/v0.4.0) as a lightweight Rust native terminal workbench (TUI). See the [Windows guide](docs/windows-workbench.md) or build from the [Rust source](workbench/):

1. Download `MAID-0.4.0-windows-x64.zip` from the release page and **extract the full archive**.
2. Double-click `maid.exe` to launch (or run `maid.exe --demo` for isolated sample projects and `maid.exe --pty-smoke` for a local terminal self-check).
3. Choose **Local Shell** to try it without Python, AWO, Herdr, or a model account, or launch installed Codex CLI, Claude Code, or Antigravity CLI clients directly.

### Interface overview

The workbench uses a minimal **3-object split layout** (pinned Secretary, Projects, and Conversations). Main panels contain only data and controls, while contextual key hints live in a dedicated 1-line footer that updates with focus:

```text
+- MAID -------------------------+ +- App / shell #1 ------------------------------------+
|   !1 Secretary                 | | [Send task] [Open] [Role] [Transfer] [Close] [Ready]|
| Projects (2)                   | | Running | Planner                                   |
|   App                          | | Reply: demo-ok                                      |
| > !1   * shell #1              | | -- Terminal preview ------------------------------- |
|   Docs                         | | MAID local shell ready.                             |
|     * shell #2                 | |                                                     |
|   + Add project                | | E:\workspace\App>                                   |
+--------------------------------+ +-----------------------------------------------------+
 Enter Open   E Role   T Transfer   Delete Close/unbind   PgUp/Dn Scroll   ? Help   Q Quit
```

When you enter a conversation, the **left sidebar stays open by default**, and three visual states keep MAID controls distinct from live terminal output:
- **Management & preview**: cool cyan rounded thin border with a subtle slate panel tint, separated from terminal output by `-- Terminal preview --`.
- **Focused read-only**: **amber double-line border** (`LIVE - READ ONLY`) over the native terminal background to prevent accidental typing.
- **Focused typing**: press `Enter` to switch to a **bright green double-line border** (`LIVE - TYPING`), press `Ctrl+]` to return to read-only, and press `Ctrl+B` to toggle the left sidebar.

### Key workbench features and shortcuts

- **Persistent background host**: live sessions keep running after you close the workbench; reopening or connecting a second frontend reattaches seamlessly with single-writer lease protection.
- **Free secretary folder selection**: press `S` to configure the secretary; cycle between the recommended folder and registered projects with `Left/Right`, or press `Enter` to browse any folder (`[Use this folder]`, `.. (Parent folder)`, `.. (Drives)`, and `Ctrl+L` address input).
- **Click-to-dispatch tasks with automatic reply return**: click `[Send task]`, click any writable target window in the left sidebar, and send messages with `{task_id}` auto-substitution and busy-window queueing. When the target runs `maid reply <task_id> <summary>`, the summary returns to the source window (`Reply: ...`) and highlights `!1` without injecting text into the source prompt.
- **Roles and cross-project handoff**: press `E` to edit `Role`, `Task`, and `Handoff note`; press `T` to transfer them across projects to an existing or newly created window (refusing silent overwrites).
- **Safety guardrails**: press `A` to attach external conversations read-only (`[Unbind]` vs native `[Close]`), press `Delete` with `Enter/Esc` confirmation, and press `?` to inspect shortcuts and the active `projects.json` index path.

| Shortcut | Action |
|---|---|
| `Up/Down`, `Left/Right` | Navigate tree and form fields / cycle choices; in folder browser, `Left` opens parent (drives at root) |
| `Enter` / `Esc` | Enter conversation, unlock typing, confirm choice / return to previous view |
| `Ctrl+]` / `Ctrl+B` / `Ctrl+L` | Return to read-only / toggle left sidebar / edit folder address |
| `N` / `S` / `P` / `A` | New conversation / Secretary setup / Add project folder / Attach external read-only |
| `E` / `T` / `Delete` | Edit role & task / Transfer across projects / Close session or remove project index (with confirm) |
| `PgUp/PgDn` / Mouse wheel | Scroll the right conversation and preview pane without hijacking the sidebar |
| `?` / `Q` | Open quick guide and index path / Detach and quit from home (sessions stay alive) |

> The Python tools below are optional for study mode and AWO workflows.

## How it works

![From request to independent review](docs/images/maid-overview.svg)

Tell your secretary which project you mean and what you want to achieve. It prepares a **task draft** spelling out the goal, the files that may change, and how success will be verified. Send the draft back if the scope is off; **nothing is dispatched until you explicitly approve it**. Execution and independent review can run on a compatible backend engine such as [AWO](https://github.com/cgy0071/agent-workflow-orchestrator), and your secretary reports the verdict and evidence ID back to you.

> MAID and AWO are two independent projects with separate releases; the documented dispatch-and-review workflow pairs MAID with a compatible AWO checkout.

## Let your AI set this up

You do not need to type setup commands by hand. Copy this prompt into your local AI assistant (Codex, Claude Code, Antigravity CLI (agy), or Cursor) to install and verify MAID safely:

~~~text
Help me set up Multi-Agent Inter-harness Dispatch (MAID) by following docs/setup.md in this repository.
First check Git, Python 3.10+, and installed AI clients. Ask me which folder to use, and install the documented release into a fresh subdirectory.
Run only maid.py doctor to verify the compatible backend.
Do not modify my existing projects, accounts, or keys, and do not make paid model calls or dispatch real work.
Report the check results and the next command, then wait for my decision.
~~~

## Core modules and usage

### 1. Flexible secretary interface, direct terminal escape hatch
Choose the local client you want as your secretary. From the MAID repository root, run **one** of the commands below. Antigravity CLI (agy) has a built-in selector; Claude Code and Codex CLI use the supplied JSON command profiles. You can still open an executor terminal directly.

~~~powershell
python maid.py --thread ./chat-agy chat --secretary agy
python maid.py --thread ./chat-claude chat --secretary ./examples/secretary-claude.json
python maid.py --thread ./chat-codex chat --secretary ./examples/secretary-codex.json
~~~

### 2. Draft-first approval gate
Every request produces an undispatched draft (`dispatched: false`) listing the target repository, allowed file scope, and verification check. No code is touched and no paid execution runs until you confirm.

```powershell
python maid.py request --profile <PROFILE> --thread <THREAD_DIR> --secretary agy "Fix sum in app.py"
python maid.py --thread <THREAD_DIR> start --confirm-execute # dispatch only after you approve the draft
python maid.py --thread <THREAD_DIR> status                  # check verdict and evidence ID without resending
```

### 3. Multi-project index and shared scheduling
A local index maps project and task names to their working directories so you can switch projects freely and reopen status checks after a terminal restart. When a project uses a shared AWO controller, multiple tasks can also share workers, budgets, and file-write guards.

```powershell
python maid.py runs --index <INDEX.json> --project research --run analysis status
python maid.py shared --index <INDEX.json> --project research status --task T-A
```

![Switch projects without losing a task](docs/images/maid-multiproject.svg)

### 4. Authorized read-only project knowledge
Attach an authorized published document to `request` via `--directory <CATALOG.json> --project <PROJECT_KEY> --material <DOC_KEY>`. Version and permission checks run during both drafting and task preparation; once access is revoked, future reads are blocked.

![Read access is checked twice](docs/images/maid-knowledge.svg)

### 5. Plain-language reporting
Your secretary leads with what happened and what it means for your project, translates internal jargon into plain language, and preserves exact numbers, verbatim quotes, evidence IDs, and open items (see [Secretary reporting rules](SECRETARY.md)).

## What to say to your AI

| I want to... | Say this |
|---|---|
| Find my tools | Scan the native CLIs on this computer and create a private `lanes.json`. If it already exists, show me the available lanes without overwriting it. |
| Learn without starting a task | Open the knowledge library for study only. I understand cache hits; teach me when to evict an entry. Separate cited passages from your explanations, then quiz me. Do not dispatch work. |
| Turn a passage into a draft | Use the original passage I selected, not your analogy. Check that the target task may read it. Show me a draft with its source and location; do not start it. |
| Scope a task by topic | Find authorized performance reports about caching and show me the matches. After I select the evidence, draft a task for the executor lane I name. Limit edits to `src/app.py`; wait for my confirmation before dispatch. |
| Check results and request a repair | Show me what changed, what was tested, and what remains open. Was it delivered or accepted? If the reviewer requested repairs, prepare a linked attempt for just those items and keep the previous review visible. |
| Take over interrupted work | Inspect the last receipt and uncommitted changes without changing anything. Tell me whether the old worker can still write. Show which options are available: continue, take over manually, or reassign to another lane. Wait for my choice. |

## Everyday tasks: from research to handoff

**Discover local tools**: `python -B maid.py doctor --lanes`

Scan local CLIs. To check the names in an existing file, run `python -B maid.py doctor --lanes lanes.json`. Discovery grants no permissions.

**Study before assigning work**: `python -B maid.py study --library library.json --target target.json --draft-out draft.json`

Choose a source and a learning goal. Use `ask QUESTION` to follow up, `open 1` to revisit the original, and `draft 1` to select it for a task. Only original passages qualify; the target task must have its own grant. Omit the target and draft options to study only.

**Find evidence by topic**: `python -B maid.py request --query "inference latency" --target target.json --out draft.json`

Keep the displayed passage numbers, enter `all`, or `cancel`. No document ID is needed. Use a new output filename; no matches means no draft.

**Choose a worker for an ordinary request**: `python -B maid.py request --profile profile.json --thread THREAD --lanes lanes.json --lane codex-default "Review the examples"`

Use a configured executor lane. This secretary request and the `--query` evidence request above are separate commands; do not combine the flags.

Append each operation below to the same command: `python -B maid.py runs --index projects.json --project PROJECT --run RUN`. Replace PROJECT and RUN with keys from your index. See the [study guide](docs/study.md) for local file formats.

| Operation | When to use it |
|---|---|
| `prepare` | Prepare the indexed run first; its spec needs an evidence route for a draft with citations. |
| `start --confirm-execute --draft draft.json --draft-digest SHA256` | After reviewing the selection, use its displayed `draft_sha256` to confirm dispatch. |
| `status` | Read changes, checks and remaining issues. Delivery, review and merge are separate outcomes. |
| `session --action records` | Find the delivery and workspace. Use `focus` or `resume` only when the bound session supports it. |
| `rework` | After a repair verdict, prepare a linked attempt from the review. Inspect it with `status --rework-attempt`; dispatch with `start --rework-attempt --confirm-execute`. |
| `recover` | Inspect the last receipt, changes and available handoffs before choosing an action. |
| `recover --handoff reassign --state-version VERSION --lanes lanes.json --reassign-lane LANE --confirm-execute` | Use the version just displayed and an eligible replacement lane. Inspect the replacement with `status --handoff-attempt` before starting it. |

## Three things that always stay in your hands

1. **Independent role choices**: pick your secretary separately from the worker that edits code.
2. **Explicit file boundaries**: each task gets its own thread, and you approve which files may change.
3. **Review before done**: never take a worker's word for it; wait for the independent review verdict and evidence ID.

## Further reading

- [Manual setup and walkthrough](docs/setup.md): full steps for installation, binding a Git repo, and profile setup
- [Multi-project indexing, shared scheduling, and troubleshooting](docs/setup.md#troubleshooting): index format, session recovery, and common fixes
- [Secretary reporting rules](SECRETARY.md): plain-language reporting and verbatim citation rules
- [AWO backend workflow and review engine](https://github.com/cgy0071/agent-workflow-orchestrator#readme): how isolated execution, independent review, and knowledge search work under the hood

## Secretary inbox

Use the repository command instead of a custom listener: `python maid.py inbox wait --dir INBOX --archive INBOX/read`. Wait locally for one UTF-8 Markdown or JSON report, archive it, and return its contents. Call again for the next report. Use unique filenames and publish by atomic rename. Both directories must share a filesystem with hard-link support. Exit codes: 0 received, 1 timed out, 2 error. If interrupted before reporting to the user, recover the report from the archive. This command requires an AWO backend advertising inbox support.
