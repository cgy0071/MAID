# Changelog

## v0.12.0-rc.36 - Preview 2026-12-24 (changes since rc.31)

- Restore native client colors even when the host inherited NO_COLOR. Keep true color locally and map RGB to 256 colors in remote mode.
- Identify blocking Windows job processes before migration. Only retire a verified standalone MSVC telemetry helper after client exit. This requires a supporting source host.
- Wait longer for AGY to exit without sending duplicate keystrokes.
- Add read-only contact diagnostics and bilingual guidance for routine Secretary administration.

- Tap **Type** in a managed chat. When another frontend holds input, choose **Take over** (F6) or retry without taking control. Stale takeover requests cannot displace a new owner.
- Preserve Windows smart quotes and clarify when a paste cannot be delivered.
- Reject stale Pi restart confirmations after a saved chat changes. Keep manually confirmed sessions out of batch recovery.
- Register fallback Windows launch paths for Codex, DSH, OpenCode and Pi in their adapters.
- Ignore CRLF versus LF in Rust sources when checking host compatibility. A change to host code can still require migration.

## v0.12.0-rc.31 - Preview candidate

- Clarify Move role choices for keeping or closing the old chat, including the post-transfer confirmation.
- Forward preview installer options so isolated installs honor -InstallDir, -DataDir and -NoPath.

## v0.12.0-rc.30 - Preview candidate

- Make offline QQ and Weixin private channels list only explicitly authorized projects.
- Reject stale queued observations after a verified submission and migrate the new dispatch ledger table on reopen.

## v0.12.0-rc.29 - Preview candidate

- Save Secretary settings by replacing the file after a successful write. A failed save keeps the existing settings and the newly started window.
- Continue importing pinned histories when Secretary settings cannot be parsed. Defer migration if retained window identities cannot be read.

## v0.12.0-rc.28 - Preview candidate

- Explicit host upgrades recognize an empty NO_COLOR Codex editor without a divider. The cursor, placeholder, status and footer must match before the upgrade proceeds.

## v0.12.0-rc.27 - Preview candidate

- Show already saved windows separately on upgrade retry and explain changes after preflight.
- Require explicit Restart for uncertain launches after a host interruption. Bulk recovery, Lazy navigation and Enter leave them pending review.

## v0.12.0-rc.26 - Preview candidate

- Recognize idle Codex editors without a divider in NO_COLOR mode during host upgrades. Check the cursor, editor, native status and footer before automatic exit.
- Explain how to exit a verified, idle client when the previous host still waits. See the English and Chinese secretary guides.

## v0.12.0-rc.20 - Preview candidate

- Restart an exited client directly from the document split. Open recovery still offers additional actions.
- Play distinct Windows system sounds for work returning to idle and for approval prompts. See the secretary guide for workspace mute instructions.
- Restore the Chinese project review and client discovery instructions in the portable guide.

- Show CLIENT EXITED and clickable recovery shortcuts after client exit. Refresh the first frame after restarting in the same window.
- Fit local fullscreen clients beside documents and keep centered composer borders intact on narrow displays.
- Recognize the Codex composer border when checking the pinned model after a long paste.
- Detect Grok browser sign-in and block delivery until the user finishes setup and checks Receiving.
- Allow six seconds for startup handshakes without retrying input.

## v0.12.0-rc.19 - Preview

- Keep read-only chats current after text selection and recover from missed mouse releases. Use Ctrl+L to redraw or Y to copy without dragging.
- Adjust refresh for remote terminals and keep the chat visible alongside Markdown and math previews on wide screens.
- Recognize wrapped Codex status lines after a long paste and verify the selected model and reasoning level before submission.
- Recognize Antigravity sessions that recorded a temporary MAID MCP directory alongside the project.

## v0.12.0-rc.18 - Preview

- Show how to release typing before retrying a host upgrade. Offer a read-only check for a previous plan only when its executable shares the installation and project index.
- The installer in this tag suggests preflight only when the target is blocked. Existing installers retain their own prompts. A running host still controls session handoff.

## v0.12.0-rc.17 - Preview

- Closing a window now removes only its own pending upgrade tracking. If storage fails, the window and its tasks stay intact.
- Upgrade checks distinguish input locks from a handoff already in progress. Existing hosts still enforce their own upgrade rules.

## v0.12.0-rc.16 - Preview

- Show history support and host upgrade behavior separately in maid --clients. Diagnostics and upgrade preflight now share manual exit guidance.
- Separate Pi history file arguments from UUID-based resume commands. Include the Pi extension in background host compatibility checks.
- Register launch settings, prompt blockers and activity probes in built-in client adapters. No external plugins or extra installation steps.
- Run maid --upgrade-host --check outside MAID before switching. Save work first. Older hosts may require manual recovery from History.

## v0.12.0-rc.15 - Preview

- DSH: during a pending upgrade, save work and exit idle DSH with Ctrl+D following its confirmation prompt. MAID can reopen the same window after verifying the original mount, clean exit and matching resume command.
- Pi: keep tasks queued on model_not_found. Select a working model with /model before allowing delivery.
- Both features require an updated running host. Older hosts cannot retroactively save the handoff. Check History before exiting and verify restored windows after switching. Pi still requires manual exit and confirmation.

## v0.12.0-rc.14 - Preview

- Ignore stale DSH mounts only when the owning Windows process has exited. Recognize the compact editor and keep drafts protected.
- Hold delivery during DSH onboarding and missing-provider errors or when Pi reports no models.
- Allow an unreserved recovery shell to restart during a pending upgrade. Release the exited window's own claim before checking other hosts.
- Pi and DSH still require manual exit for host replacement.

## v0.12.0-rc.13 - Preview

- Pi 1.6: follow native session changes, reject stale history after /new, and confirm before restarting a saved chat from a recovery shell.
- Show window blockers during host preflight even when an earlier upgrade target is still pending. Pi and DSH still require manual exit before host replacement.

## v0.12.0-rc.12 - Preview

- Resume saved Pi v3 and DSH v4 chats from project History. Check DSH mounts and confirm uncertain Pi occupancy explicitly. Both clients still require manual exit before upgrading.
- Verify saved identities before the first upgrade exit key.

## v0.12.0-rc.11 - Preview

- Compare saved chat IDs per window across host upgrades. Use committed handoff records for older hosts when available and report missing verification explicitly.

## v0.12.0-rc.10 - Preview

- Explain uncertain AGY editor states during diagnostics and host checks without printing drafts or treating an unverified prompt as idle.

## v0.12.0-rc.9 - Preview

- Check the planned host target before switching. Hosts running rc.9 or later can advance an untouched plan to a newer version. Complete earlier upgrades first on older hosts.

## v0.12.0-rc.8 - Preview

- Identify conversations by project and sidebar role in host upgrade checks and diagnostics. Keep numbers only when needed to distinguish windows.

## v0.12.0-rc.7 - Preview

- Installed sessions prefer the channel launcher over stale release directories. Find update and channel commands in both --help and the workbench guide.

- Bind new Codex chats when the saved history and writer can be verified. Detect Grok activity and support native Grok resume and graceful upgrades.
- Retry harmless redraws before exiting. Show host and client versions, separate planned and additional windows, and archive matching recovery failures.
- Use `maid --upgrade-host --stage-ready` to save ready windows while other clients remain open. This requires a running rc.7 or newer host. Finish with `maid --upgrade-host` after resolving blockers.

## v0.12.0-rc.6 - Preview

- A new Codex chat can be reopened after a host upgrade or Ctrl+C exit when MAID can verify its writer process, saved thread and project. The running host must already contain this fix.
- Limit recovery warnings to the target build and preserve an audit record for resolved failures.
- Retry release metadata downloads up to three times, including the checksum file.

## v0.12.0-rc.5 - Preview

- Initialize an empty role with set_role. Named windows in the same project can exchange ordinary messages before resuming a saved chat. Workflow dispatch still requires verified identities.
- Add MCP setup for Antigravity and Claude, maid msg commands, and a secretary activity indicator. Preserve smart quotes and UTF-8 message files on Windows.
- Verify reviewer and executor models separately. Live end-to-end workflow validation is pending.
- Run `maid install preview` after publication. Check `maid --diagnose` for a pending host upgrade before testing new host features.

## v0.11.2 - 2026-12-15

- In a fresh recovery shell for a bound chat, entering the original resume command first restores MAID management and keeps the window's role and input lease. Bare `codex resume` reopens the bound chat without a picker. Other IDs remain unmanaged.
- Updated both secretary guides with recovery steps for clients already running inside a shell.

## v0.11.1 - 2026-12-14

- When Ctrl+C exits the client, MAID opens a project shell. Restart resumes a bound conversation. New chat starts fresh while retaining role, task and handoff. Finish any shell work and type exit before restarting.
- Managed windows can inspect their own context through the bridge and MCP. Eligible windows can list contacts, send ordinary messages and check delivery.
- The Windows ZIP includes the optional maid-workbench skill. Pass -InstallSkill to the latest installer to install it without overwriting an existing skill.

## v0.10.0 - 2026-12-14

- The pinned secretary can check host version, activity, input leases and task counts across managed windows with a read-only workspace_status query.
- English and Chinese secretary guides ship in the portable ZIP and remain available through maid --secretary-guide.
- The installer explains when a compatible background host can keep running.

## v0.9.1 - 2026-12-14

- Fix stuck keyboard focus when a client exits while typing. Return to the tree and keep the last output available.
- Fix pending host upgrades for idle saved Codex and AGY conversations. Run `maid --upgrade-host --check` outside MAID to inspect blockers, then `maid --upgrade-host` to switch.
- Retry the connection when another frontend is replacing the host. Verify restored windows without replaying input.

## v0.9.0 - 2026-12-14

- Drag across screens to select conversation text. Scroll with the wheel or hold the pointer at an edge, then press Ctrl+C.
- Use the bridge to initialize a new conversation's role without reopening it. Existing roles and transfers are protected.
- Send ordinary messages between authorized contacts. Workflow dispatch remains limited to the same project.
- Pin a visible model and reasoning level for checked AWO deliveries. Unknown or changed models block input. A status line cannot verify which backend executed a request.
- Withdraw queued review reminders when a verdict has already been recorded.
- Add English and Chinese troubleshooting guides through `maid --secretary-guide`.

## v0.8.0 - 2026-12-14

- Restore conversation sizing when switching between two MAID terminals without taking input away from the writer.
- Add the [AWO bridge](docs/awo-bridge.md) for role-based dispatch, structured reports and review notifications.
- Send plain messages without requiring a receipt. Track tasks and replies independently.
- Codex and Antigravity receive new messages automatically at an empty, idle prompt. Use Receiving to hold, limit or disable delivery. Existing queued items keep their original rules.
- Recognize Antigravity's busy footer and wait until the client is ready.
- Read full replies in Inbox, manage pending tasks and search conversations by project.
- Improve Windows clipboard handling, multiline paste and read-only scrolling.

## v0.7.1 - 2026-12-13

- Click a writable conversation to type directly. Keyboard navigation still opens in read-only mode.
- Use the mouse to close Codex sidebar tabs and drag to copy text within a single pane.
- See newly registered projects and role changes across open workbenches without restarting.
- Scan aligned project summaries and color-coded status labels in Search, Inbox and Tasks.

## v0.7.0 - 2026-12-13

- Drag to select terminal text and press Ctrl+C to copy it, including Chinese characters.
- In typing mode, Esc and modified arrow keys go to the client. Press Ctrl+] to return to read-only mode.
- Keep the terminal area steady when changing focus and synchronize screen updates to reduce flicker.
- Choose a custom secretary folder and start supported AI secretaries with an introductory brief.

## v0.6.1 - 2026-12-13

- Resize the terminal preview when the window grows and simplify conversation labels.
- Show Occupied when Codex asks you to close another instance. MAID blocks task delivery until the chat is available. Close the original chat and press R in typing mode to retry.
- Resolve Codex history files with two identifiers using the conversation ID in the log.

## v0.6.0 - 2026-12-12

- Open project history with A. Read saved Codex and Claude messages with V, search with /, and pin or link with L. Reading does not require a Herdr terminal.
- Press Enter to resume Codex even when open elsewhere. Avoid typing in two windows at once. MAID reuses its own live window and retains single-writer control.
- For occupied Claude or Antigravity chats, Shift+Enter requests native resume. The client decides whether it can open concurrently.
- Herdr integration is limited to discovery and occupancy hints. No keyboard forwarding or terminal capture.

## v1.0.0 - Multi-project workbench

- Press / from Home or a read-only conversation to switch projects. Alt+I opens the inbox and Alt+J opens recent tasks. Esc restores the previous conversation.
- Pin a conversation with Alt+V, open another and use Tab to swap panes. Ctrl+F searches retained terminal history.
- Use Alt+D to inspect tracked changes. W creates a worktree from HEAD. V queues a review with another AI session in the same project. Reviewers see the live workspace, which may change after submission.
- Run maid --clients to check client capabilities and maid --diagnose to inspect the active installation.
- Claude Code folder trust prompts now block task delivery until the user makes a choice.

## v0.5.10 - Clearer workbench navigation

- Resume and External read-only are the two conversation lists. Press R to refresh both or click Refresh at the right of the footer.
- Send task shows shortcuts for the focused field. Canceling a new transfer target returns to the previous selection.
- Scroll the quick guide with the wheel, arrows or page keys without moving the conversation.

## v0.5.9 - Refresh idle conversations on resize

- Project previews and read-only conversations now redraw when you maximize, restore, or toggle full screen, even if Windows Terminal delays or drops the resize event. No keypress or scrolling is required.

## v0.5.8 - Workbench delivery safeguards

- Check the current Codex update or AGY/Pi folder trust menu before delivery. Older menu text above a fresh input prompt no longer blocks the queue.
- Show an AGY eligibility check failure on the affected task and point to the target window for follow-up. The task still needs a receipt.
- Codex receipt approval keeps the remaining receive allowance when choosing with 1, 2 or 3.

## v0.5.7 - Workbench recovery and task delivery

- Expanding a focused live conversation now grows its terminal even in Read only. Narrow read-only views still fit the output locally, and another frontend's input lease keeps control of its terminal size.
- Short or narrow terminal views keep the latest output visible. Wheel and keyboard scrolling can reveal rows clipped by the smaller viewport before moving into terminal history.
- If the background host stops answering, the workbench keeps cached output read-only, lets the user leave the view, and reconnects in the background without repeating interrupted actions.
- Resume distinguishes a chat managed by MAID, a client lock, and an unverifiable lock. Different MAID hosts reserve the same saved chat before either client can start, and upgrades wait for client descendants to exit.
- The workbench shows Submitting until the terminal writer confirms delivery. If a client prompt interrupts submission, MAID does not press Enter or retry automatically.
- Review receipt lets the user stop waiting for an unconfirmed task without closing its conversation. It keeps the original record and requires permission again before any queued task can be sent.
- Upgrades check the background host for the installation's project index. Other installations and trial hosts no longer produce warnings or get retirement requests from this installer.

## v0.5.6 - Stable terminal scrolling and focus

- Switching between Read only and Typing keeps the current terminal frame and scroll position without clearing the screen.
- The project tree shows focus during preview. The conversation frame shows focus when it receives keyboard input.
- Scrolling past either end no longer queues extra motion. Changing direction moves immediately.
- Narrowing a split view keeps a conversation open while you are browsing its history. Returning from Projects restores the same scroll position.
- Read-only views fit the window locally and leave the child terminal's size alone. This avoids losing scrollback during a Windows console repaint.
- Terminal resizes preserve valid cursor and wide-cell boundaries. MAID labels the cached frame if the host can no longer read the terminal.

## v0.5.5 - Safe background host restart and resume

- A replacement host can reopen a saved conversation under its original workbench identity, preserving its role, task, handoff note and receipt history.
- Try one graceful quit for an idle, untouched Codex window opened through Resume when its saved conversation and empty composer are verified. Otherwise keep the original host until the client can exit normally. Input leases and unfinished tasks block retirement.
- Older hosts without checkpoint support stay active until their windows are finished. Unconfirmed restores are not replayed.

## v0.5.4 - Automatic background host upgrades

- Leave live conversations running during an upgrade. Once the previous host has no live conversations, the open workbench switches to the new host automatically.
- Resolve stable Windows releases through public GitHub download endpoints and verify the ZIP against the published SHA-256 file.


## v0.5.3 - Workbench updates and session cleanup

- Closed native conversations disappear from connected frontends after the host refreshes.
- The workbench checks for newer stable releases in the background at startup. Set MAID_NO_UPDATE_CHECK to skip the check.
- The Windows installer reports other background hosts and retires compatible idle hosts for the project index being upgraded. Live conversations remain available.

## v0.5.2 - Refresh saved conversations

- Press R or click Refresh to recheck saved conversations and external windows while keeping the same selection when available.
- Resume now reports when a client session lock cannot be checked.

## v0.5.1 - Workbench navigation and queue controls

- Drag the divider to resize the sidebar. Assigned roles appear in session lists and target selectors.
- Edit form text at the cursor and scroll the panel under the mouse.
- Allow queued tasks by count or time, or until stopped. Startup dialogs pause delivery, and Codex receipt approval preserves the remaining allowance.

## v0.5.0 - Resume project conversations

- Use **A / Resume** to find Codex, Claude Code, and Antigravity CLI conversations for the selected project folder and reopen them in the MAID host. **N / New chat** starts a fresh conversation. **External read-only** keeps external windows visible without taking over their input.
- Install or update the Windows workbench with one PowerShell command. The installer checks the release ZIP's SHA-256 and keeps project data in one folder across upgrades.
- **Allow next task** replaces **Ready**. The confirmation explains that one queued task can run immediately and defaults to **Cancel**.

## v0.4.2 - Narrow terminal layout

- Below 72 columns, show one full-width pane with click controls to switch between projects and the read-only conversation.
- Wrap action buttons without overlapping terminal output. Align wrapped form fields and size the PTY to the conversation pane.

## v0.4.0 - Windows workbench

Portable Windows x64 application with Rust source, persistent conversations, role handoff and queued task receipts. Python workflows remain optional.

## v0.2.1

Document plain-language reporting to the Owner. Pair with AWO v1.1.1 for updated secretary prompts.

## v0.2.0

Pair with AWO v1.1.0 for scoped knowledge in requests, project scheduling and session lookup. Basic commands retain the legacy v1.0.0 backend path.
