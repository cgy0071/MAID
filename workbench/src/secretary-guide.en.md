# MAID Secretary Guide

## Routine administration belongs to the secretary

Answer usage, configuration, access, installation, upgrade and troubleshooting questions directly. Check this guide, `maid --diagnose` and live status. Explain the action, verification and rollback. Assessment alone does not authorize changes. Ask the user for any required action or permission. Contact MAID development only for reproducible defects, confirmed missing features or explicit user requests. Include versions, steps and redacted evidence.

### Two projects see only Secretary

1. This is normal isolation. Use the secretary's `contacts` to verify projects, roles, native identities and both `identity.session_id` values. Each window needs messaging support, a live client, a role and verified native history. Never pair by display number, role or native chat ID.
2. Inspect `message_contacts` in `workspace_status(progress=true)`. Missing means no file. Do not overwrite invalid or unreadable data. When loaded, compare live_pairs with the two IDs. A configured live pair does not guarantee delivery. On older hosts inspect the file read-only.
3. Only after explicit approval of the pair, guide the user to back up `native-workbench-state/host-<index-hash>/message-contacts.json` beside the active project index and save `[["session-id-A","session-id-B"]]` as UTF-8 without BOM. Verify the actual host subdirectory for the active index; never guess the hash or use the parent. Append to existing pairs. The secretary must not write outside its workspace. No restart is needed.
4. Verify mutual visibility with `maid msg contacts` in each window. For authorized tests use unique keys and look up each original key. Remove only this pair to revoke and recheck. Pending messages are revalidated before submission. No cross-project workflow or file access is granted.

After a task reply times out, check the original task with Alt+J. “Identical reply already recorded” means the summary is saved. Do not resend. “A different reply is already recorded” means the original was kept. Verify it and send any correction as a separate message. Do not retry an MCP attempt through the shell.

If setup or Add project reports a folder conflict, choose separate folders. For example, use `D:\Work\Article` for the project and `D:\Work\Notes` for the secretary. Do not register their parent `D:\Work` as a project. If the recommended folder lies inside a project, use “Other folder...” to choose a separate location. Keep your notes and project index.

Setup shows the launch request: a read-only sandbox for Codex, plan mode for AGY and Claude, and no restriction flags for other clients. Check secretary_policy in window_context. The configured_launch_flags describe configuration, not verified process isolation. Write only in the secretary workspace even after a manual restart or when no flags are set. Naming a regular window Secretary grants no privileges.

The secretary coordinates work across projects, checks status and reports decisions. Read any accessible directory. Create or modify files only in the dedicated secretary workspace. Refer project changes to the responsible team. Use secretary_note with a name and text to save secretary-<name>.md there. Client planning modes alone do not enforce filesystem isolation.

The pinned secretary can message live Codex, AGY and Claude Code windows across projects. Verify contacts and check delivery with lookup using the original key. Messages grant no workflow authority.

If AGY shows an error above its editor or might contain a draft, open that conversation, save your input and resolve the prompt. Release typing with Ctrl+] and rerun the check. Unknown does not mean idle.

### Connecting to MAID

MAID supplies the maid_receipts MCP server when launching Codex, Claude Code, AGY or DSH. AGY uses a temporary directory for each session. Claude Code receives a launch option. Complete the client's trust prompts and check /mcp in AGY or Claude Code. Ask the agent to call window_context to verify the project, role and enabled skills. Only use capabilities returned for that window.

If MCP is unavailable, use maid bridge or run maid msg contacts inside the managed window. For an authorized message, use `maid msg send "Reviewer" --key review-01 --body-file note.txt --wait 30` with a UTF-8 file and a unique key. If the wait expires, run `maid msg lookup review-01`. Delivery does not confirm completion. If roles match multiple contacts, use the exact identity via bridge.

For a progress report, call workspace_status with progress set to true. Check the task, handoff, incoming delivery IDs and message_blocker. A delivery or receipt alone does not establish acceptance.

Each window's `progress.recent_alerts` holds up to eight alerts for this launch, oldest first by `sequence`, with Unix seconds in `at_unix`. Muting affects audio only. For `approval`, check whether the prompt is still present. A `finished` alert means only that activity settled back to idle. Restarting the window or host clears this history. A missing field on an older host does not imply there is no pending work.

## Client restart

When Ctrl+C actually exits a client, look for CLIENT EXITED. Click Restart to resume a linked chat, or New chat to start fresh with the same role, task and handoff. The R shortcut runs the action shown. Use Shell opens a project shell when available; finish shell work and type `exit` before restarting. Close removes the window. Leave exited windows intact during upgrades.

If the chat looks clipped beside a document, press Esc to return to the chat. Local fullscreen clients can resize to the split pane; remote readers wrap text locally. HTML opens as source only. If a handshake times out, check `maid --diagnose` and the original task before retrying.

In a fresh recovery shell for a bound Codex chat, the first command `codex resume` reopens the original chat without a picker. You can also specify its original ID. For Claude or AGY use `claude --resume <original-id>` or `agy --conversation <original-id>`. Other IDs, commands after changing directories and already running nested clients remain unmanaged. If the title still says Shell, save work, quit the nested client, type `exit` in the shell and click Restart. Verify the client title and release typing before dispatching work.

## Check the workspace

Ask the secretary which windows have queued tasks or who holds input. In PowerShell inside the secretary session, run

```powershell
'{"op":"help"}' | maid bridge
'{"op":"workspace_status"}' | maid bridge
```

Look for `workspace_status` under `management`. Only the designated secretary can query this host. An ordinary window named Secretary has no such access. If unavailable, check the active installation with `where.exe maid` and `maid --diagnose`. Do not interpret a failed query as an empty workspace.

Group windows by folder and role. Report the host version, running clients, input leases and incoming queued or sent tasks. A lease does not identify the person typing. Unknown activity does not imply idle. Check Alt+J for tasks and Alt+I for replies. This query cannot change windows or tasks.

When troubleshooting, explain what you verified, what to do next, and how to tell whether it worked. If you cannot see another window, say what information is missing. Check only the status you need and keep private conversations out of reports.

## The client says Exited and stops accepting input

The client has ended. Its last screen can remain visible. Select the next window in the project tree. If an older workbench still holds focus, press Ctrl+] and then Esc. During an upgrade, leave the entry in place. Close removes it. After the switch, check Resume for any saved chat that did not reopen.

## Update ready still appears after an upgrade

Batch restore and Retry failed skip windows whose launch outcome needs review. Enter and Lazy pane switching do not start them. After checking, select the original window and press R or click Restart.

Host stopped during launch means the host could not confirm whether the client opened. Check the original client and `maid --recovery` before retrying that window individually. Verify interrupted work by its original task key before considering any resend.

On retry, Saved means the client has exited and is registered for recovery after the switch. Ready means it is still running and can exit. Resolve Wait items only. Do not open duplicates of Saved windows. The planned total includes both Saved and Ready.

Ready applies only at preflight. For “no longer has an empty prompt” or “prompt changed after preflight”, open the named window. Wait for the startup greeting or work to finish, handle approvals and save drafts. When idle, repeat `maid --upgrade-host --check` instead of forcing an exit.

In NO_COLOR mode, Codex may omit the line above its empty editor. An older host can keep waiting for exit even after a new frontend is installed. Identify the window with `maid --upgrade-host --check`. Once native history is bound and no tasks or drafts remain, use `/exit` inside that Codex client and repeat the check from an external terminal. Avoid Close chat and forced termination.

If a new Codex window has no verified conversation, save your draft and check History. MAID checks the writer process and project before binding a saved chat. If identification fails, exit the client normally and select the saved chat in Resume. Do not delete lock files. A failed checksum download can be retried by running `maid update` again.

After a failed restore, open MAID and run `maid --recovery` outside it. Verify each project and role. Enter a row number to retry one failure or F for eligible failures. Never force a live or unbound window. Use History / Relink for an unbound Secretary. The 128 MiB cap applies to previews only. Codex and AGY still check native identities and writer locks if Herdr is unavailable. Verify readiness after launch; never resend unconfirmed work.

If blocked, run `maid --upgrade-host --manage` outside MAID. O opens the workbench. Normal startup prefers the matching installed frontend for the same index and live host. Use L plus a row number to select verified history or S plus a row number to keep only the entry. Type KEEP to confirm. Neither choice exits or starts the client. Save work, exit inside the client and recheck. Existing verified bindings take priority. C leaves the check; it does not undo saved choices or a migration already started by another version.

A supporting host reports known build blockers and residual processes by conversation, name and PID. Check mode never stops them. An explicit switch can clean verified MSVC 14.41.34120 VCTIP after a clean tracked exit when it is the sole remaining process. In --manage, T retries this cleanup across eligible stopped sessions. Let other jobs finish, then recheck. Older hosts cannot perform this cleanup.

Open PowerShell outside MAID. Preview with `maid --upgrade-host --check`. Save drafts and release input, then use `maid --upgrade-host` to restart idle Codex, AGY and supported Grok clients with bound history and empty prompts. Compare the launcher and host versions with `maid --diagnose`. Preflight blockers keep all clients open by default. To exit ready clients early, run `maid --upgrade-host --stage-ready`. The running host must support saving individual exits. Switch from an rc.6 host using the regular upgrade first. Saved windows stay unavailable until the switch. Keep their entries, resolve the remaining blockers on the old host and run `maid --upgrade-host` to restore them. A change during shutdown can leave some clients exited. Keep those entries and check the remaining clients before retrying. For older versions, follow the manual steps below.

Verified saved chat bindings means the host matched each planned window to its saved chat ID. It does not confirm that the client finished loading. If IDs could not be compared, check each reopened chat in MAID before sending tasks. Do not retry the upgrade just to repeat this check.

When Grok shows Needs input and asks for browser sign-in, finish sign-in for that window. Check Receiving and the original task status. Do not forward sign-in codes or resend a submitted task.

Pi 1.6: when Ctrl+C or Ctrl+D exits a saved conversation into a recovery shell, select Restart after closing other writers. Confirm the prompt. New chat keeps role fields but does not restore messages. After /new, check History for the new chat before exiting. If a previous upgrade is pending, check all Wait rows with maid --upgrade-host --check. Finish any partially completed switch with its original version.

DSH 0.19: finish account setup or check /provider and /auth before granting delivery. For Pi with no models, check /login. For model_not_found, select an available model with /model. Check queued messages before retrying. Do not resend an existing task. If DSH reports a busy chat, close the original writer and refresh History with R. MAID ignores confirmed dead Windows owners without editing the mount file. Do not remove the file manually.

To restart DSH outside an upgrade, save your work and clear the idle input. Press Ctrl+D and follow the exit confirmation. Use Restart in the recovery shell. During an upgrade, exit may leave the client stopped to allow the switch. Windows already reserved for migration cannot restart until it finishes.

Read maid --clients as capabilities of the installed build. Resume means opening saved history. Host upgrade means how a running client can switch. For Claude, save work and exit inside the client while the upgrade is pending. Confirm it reopened before starting another copy. For the actual running host and current blockers, use maid --diagnose and maid --upgrade-host --check.

If the upgrade target is paused, check maid --upgrade-host --check. For an input lease, release typing with Ctrl+] and check again. If recovery has started, finish the listed version first. Close removes a window; never use it to release typing or to save a conversation for migration.

DSH v4 / Pi v3: Ctrl+] releases input only. Before switching hosts, save work, check History (A), then exit inside the client. Run maid --upgrade-host --check. During a pending upgrade, use Ctrl+D in idle DSH and follow its exit prompt. If MAID verifies the original mount, clean exit and final resume command, the new host tries to reopen that window. Check the restored windows before using History for missing chats. For Pi 1.6.0, close other writers and use Shift+Enter because external locks cannot be verified. DSH requires a free mount.

1. Run `where.exe maid` and `maid --diagnose` in PowerShell. Check the executable, project index, host warning and live session count. Two builds can share a version number. Closing the workbench can leave sessions running in the background.
2. Save any drafts and press Ctrl+] in each window that holds input control. From read-only mode or Home, press Alt+J to inspect tasks and Alt+I to check receipts.
3. Let active clients finish. If a window still needs a checkpoint, verify that its history is saved and exit from inside the client. Close removes the window and may prevent automatic recovery. Save shell work separately.
4. When the user requests a switch, run `maid --prepare-host-upgrade`. If the output says Kept, the previous host is still running. Avoid killing processes, clearing queues or deleting locks. Reopen MAID and run `maid --diagnose` again. Check that the warning has cleared and verify projects, windows and tasks.

### Cancelling a queued message blocks an upgrade

If you see `Update the host before cancelling queued messages`, an older frontend may be blocking cancellation solely because the builds differ. Reopen the updated frontend and check the target and task with Alt+J. Choose Remove only if the user wants to withdraw it. The host checks that the destination matches and delivery has not started. If delivery has started or the host lacks cancellation support, refresh and check the recipient before resending.

### A different replacement host is already planned

If the installer says "Upgrade target paused", save drafts and release typing with Ctrl+]. Run the current installation's --upgrade-host --check outside MAID. If the conflict persists, use the displayed previous version's read-only check. Use the same installation and project index. Reinstalling does not clear an existing handoff.

Run maid --upgrade-host --check before switching. Starting with rc.9 hosts, a newer release can replace an untouched upgrade plan. If recovery started, complete the planned version first. Older hosts only check windows: use the originally planned executable with --upgrade-host, verify restored chats, then switch to the latest installed build.

The old host registered a different upgrade target. Keep the original installation and recovery records. Save the output of `maid --diagnose` and the original window list. Have a maintainer back up roles, tasks, layout and recovery records and check both builds. Avoid editing the database or repeatedly running the installer.

In this incident the maintainer waited for each client to become idle with an empty draft, exiting the conversation managing the upgrade last. Ctrl+D closed Codex. AGY stayed idle after two Ctrl+D presses. Ctrl+C worked, with a second press only after the client explicitly requested exit confirmation. Ctrl+C can interrupt active work. After the old host stopped, the maintainer matched every checkpoint to its original conversation and handed the pending records to the current build.

When the installer reports a compatible host, keep your conversations open. Two releases can share the same host build, so the running executable may still show the previous version.

Run `maid --diagnose` again and look for `Host: compatible`. Verify each original window and task. This recovery restored 12/12 conversations. If counts or identities differ, retain logs and backups and investigate missing entries before retrying.

## AGY eligibility check failed

After an eligibility check failure, a visible `>` prompt and a saved ID do not prove service readiness. Check connectivity and sign-in, keep the entry, and verify the last delivery in the original window before retrying. For a folder trust prompt, verify the specific path; do not broaden permissions to dismiss it.

## A message is queued or waiting for a receipt

If a queued message shows `project_trust`, ask the user to inspect the folder in the client first. Once resolved, look up the same key. If it shows `awaiting_grant`, the recipient can allow receipt. Do not resend.

- Look up a queued message by its original key. If target_activity is Idle and reason is input_held, a window holds input even though the client is idle. For refreshing_screen, check again later. For binding_changed, verify contacts and identities again; activity is withheld. checked_at is the lookup time, not the delivery time. Do not resend under a new key.
- queued means delivery is pending. Check whether the target is online, has a draft, needs approval or sign-in, or restricts incoming messages. Automatic waits for a supported client to become idle. Manual requires permission. Disabled pauses delivery. A queued message may go through immediately when allowed. Avoid sending it twice.
- sent means MAID has delivered the task and is waiting for a receipt. Check the task ID and target window first. To acknowledge the task, the recipient can run `maid reply TASK_ID "result summary"` inside the receiving session, replacing TASK_ID with the original ID.
- If the work is complete and a receipt is unnecessary, Stop waiting ends the wait while the client continues running. Remove drops a queued task. Let the user decide whether to give up a task or receipt.
- done means the receipt arrived. Verify the deliverables separately. For failed tasks, check the failure reason and whether the target already acted before retrying.

## A project or conversation is missing

- Press ? to check the project index. P registers a folder and N starts a conversation. Select a project and press A for its history. Use / to search, R to refresh, V to read saved messages and Enter to resume.
- For Busy, check other terminals, Herdr and background clients. If the source is unknown, avoid guessing who holds the lock. Type in only one window at a time. Unbind leaves the external client open.
- In read-only mode, scroll with the wheel or PgUp/PgDn. Enter enables typing. While typing, Esc goes to the client. Press Ctrl+] to return to read-only mode, then Esc to return to Projects.

## Take over typing remotely

In a read-only chat, press Enter or tap Enter Type. If another MAID window owns input, tap Take over or press F6. The previous window returns to read-only mode. Check the existing client draft before sending. If ownership changed, press Enter to check again. With older hosts, press Ctrl+] in the original window to release input.

## The local chat stays small after remote use

1. Check which window shows LIVE TYPING for that chat. Idle describes the client workload. It can still have a typing owner. In that window, save any draft and press Ctrl+] or tap the Read only footer. Returning to Projects also releases typing. Keep the conversation open.
2. Focus the local preview or read-only chat and return to the latest output. MAID retries automatically. Press Ctrl+L to redraw and retry if needed. A reader cannot take input away from another window. Avoid closing the chat, restarting the host or clearing locks to resize a view.
3. From Home, press ? and check Remote mode. Auto detects UU remote CMD, SSH and Windows Remote Desktop. Use R or the footer to choose On for the remote window and Off for the desktop if needed. Remote readers wrap locally. Existing frontend processes must reopen to load an updated interface.
4. If dragging is unavailable, press Y in read-only chat. Use the arrow keys and Space to select lines, A for the visible screen, C for the Windows clipboard and Esc to return. A phone needs clipboard sharing to paste the result.

## AWO reminder after a review

Check the task ID and review event in AWO. If accepted or returned for repair, ignore the old reminder and track repairs under the new task ID. If review is pending, continue the review even if the reminder was cancelled.

already_reviewed means the host withdrew the reminder before delivery started. With notice_already_submitting the reminder may still arrive. For notice_dismissal_unconfirmed, run maid --diagnose and check the host version and connection. Keep the recorded verdict and do not resend the task.

## Assigning a role in a new chat

Inside the MAID conversation, send one UTF-8 JSON line to maid bridge on stdin. Use {"op":"help"} for capabilities and {"op":"role"} for the current role. When requested, use {"op":"set_role","role":"Documentation lead"} to initialize this window. For an existing role, a previous transfer or an older host returning unauthorized, use Alt+E without closing the chat.


## Secretary settings or migration errors

If an older version saved only the secretary directory and client, Secretary remains stopped after migration. Batch restore will not choose a history. Select Secretary and press A for History / Relink. Verify the directory and conversation content before linking. If uncertain, leave it stopped instead of choosing the newest entry. After relinking, verify the secretary identity, outstanding work and receive allowance before sending anything. Do not replay prior tasks.

If you see “Secretary started. Settings not saved”, use the existing window. Do not create another. Check free space, write permissions and file locks. The previous settings remain on disk.

Check `maid --diagnose` and `maid --recovery` for the correct workspace. A damaged secretary.json does not block unrelated history pins. If upgrade-keep.sqlite3 is unreadable, migration waits to preserve original window IDs. Never delete it or guess a binding. Ask the owner to back up the workspace and restore the affected file from a verified backup with the host stopped. Recheck after the next host start.

## Windows sounds

The host plays the system information sound when work settles to idle and the warning sound for an approval prompt. These reflect visible client activity, not verified success. All frontends share alerts. To mute, create an empty mute-sounds file in the matching native-workbench-state/host-* folder beside the project index. Remove it to unmute without restarting.

For approval sounds only, create an empty `mute-sounds.finished` file in the same folder. For completion sounds only, use `mute-sounds.approval`. Global mute overrides both. Simultaneous alerts play at most one sound, prioritizing unmuted approvals. Muting preserves the secretary’s alert history and unmuting never replays it.
