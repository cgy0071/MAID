# MAID for Windows x64

## Ask the secretary to check the workspace

Press S, choose an AI client that can run commands and ask "Which projects have queued tasks? Which windows are waiting for receipts?" The pinned secretary can check window roles, activity and input leases on the current host. The read-only query excludes chat text. Renaming a regular window does not grant access.

If the installer reports a compatible host, keep your conversations open. If the query is unavailable, check the running host version. Run `maid --secretary-guide en` for offline help.

## Compare and search conversations

On a managed conversation in preview or read-only mode, press Alt+V to pin it. Select another conversation to see both. Tab or a click on the lower pane swaps them. The lower pane cannot type or resize its client. Scroll each pane independently. Alt+V removes the pin. Below 72 columns or 17 rows the second pane hides automatically.

Ctrl+F searches a snapshot of the active terminal buffer, newest first, up to 1 MiB. Select a result and press Ctrl+C to copy the complete line. Esc returns to live output. While typing, these keys belong to the client. Normal exit saves the sidebar width and managed window identities locally; reopening never restores input rights or relaunches a missing client.

## Share a chat with a remote terminal

Press `?` on the home screen. The guide shows the remote mode for this window. Press `R` or click **Remote mode** in the footer to switch between Auto, On and Off. Auto detects UU remote CMD, SSH and Windows Remote Desktop. Set `MAID_LOW_TRAFFIC=1` or `0` before launch to start with On or Off.

If the sidebar has color but chats appear gray, switch remote mode to On. This maps true color to the 256-color palette in this frontend only. Off restores the original palette. Changing modes cannot restore colors the client never emitted.

**Can't type over a remote connection?** Open the running managed chat and tap **Type** in the footer or press Enter. If another frontend holds input, tap **Take over** or press F6 to move control here. The previous frontend becomes read-only. To wait for release instead, press Enter (**Retry**). Check the existing draft before sending. If the owner changed, check the window again before taking over. For a stopped chat, choose **Restart** first. For a read-only external window, type in the original client.

A remote reader wraps the shared terminal locally. Typing gives that window control of the client size. To restore the desktop view, press `Ctrl+]` or tap **Read only** in the typing window, then focus the desktop chat at the latest output. Use `Ctrl+L` to retry from preview or read-only mode. Keep the chat open.

If you cannot drag to select text, press `Y` in read-only chat. Use the arrow keys and `Space` to mark rows or `A` for the visible screen. Press `C` to copy to Windows and `Esc` to return. Pasting on another device requires clipboard sharing.

## Install or update from PowerShell

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/cgy0071/MAID/main/install.ps1 | iex"
```

New installations start on stable. Launch either channel with `maid`. Run `maid install preview` to try a release candidate, `maid install stable` to switch back, or `maid update` to update the current channel. Both use your live workspace. Use `maid --demo` for isolated examples.

These commands require the managed `maid.cmd` launcher. Run the installer above once to upgrade older launchers. You can also pass `-Channel preview` to the installer. Switching channels does not roll back data or force a host restart. If `maid --diagnose` reports a newer host, return to preview until work finishes before downgrading.

Open a new terminal and run `maid --version`, then `maid`. The installer verifies the SHA-256 published by GitHub for the Windows ZIP on the selected channel before switching the launcher. Rerun the same command to update. It installs under `%LOCALAPPDATA%\MAID\workbench` and keeps the project index and session data in the same `maid-data` folder across versions. An older host with live sessions can continue running.

When a previous MAID host supports saved checkpoints, the updated workbench first tries to quit idle Codex conversations that were opened with Resume and have not received any input or tasks since opening. The new host reopens the same saved conversation, role, and handoff details in read-only mode. For other saved conversations, finish your work and exit inside the client to reopen them after the update. The workbench's Close action removes the window instead.

An active input lease, unfinished task, or older host without checkpoint support can delay the switch. The installer checks only the background host for this installation's project index. Open the workbench to see what still needs attention. MAID does not close or take over external Herdr windows.

If `maid --version` still shows the old version, use `where.exe maid` or `Get-Command maid -All` to locate an older launcher, alias, or function. You can run the new launcher directly at `%LOCALAPPDATA%\MAID\workbench\bin\maid.cmd`.

For a custom installation, [download and inspect install.ps1](../install.ps1), then run it locally with `-InstallDir 'D:\Tools\MAID'`. On the first install, use `-DataDir 'D:\OldMAID\maid-data'` to reuse an existing portable installation's data **in place**. Subsequent runs must use the same installation directory. `-NoPath` leaves PATH alone. `-Version v0.4.1` selects a particular stable release.

## Use the portable ZIP

Open the MAID repository's Releases page and choose the Windows workbench ZIP (not the older migration verification kit). Extract the whole ZIP into a folder you can write to. Open maid.exe, or run .\maid.exe from PowerShell there. No installation, Python, AWO, Herdr or AI account is required to try Local Shell. To use the command maid from any directory, add the extracted folder to your user PATH and open a new terminal.

Choose **+ Add project**, pick a folder and open a **Local Shell** with **N**. Enter opens the conversation read-only; Enter again enables typing. Ctrl+] releases input. Esc returns to the tree. Closing the frontend leaves active sessions in the local host; reopening the same installation reconnects. Press ? for help.

**Secretary and session controls.** Select Secretary and press Enter: if the secretary is running, its conversation opens read-only; otherwise, its setup opens. Closing a native conversation (**Close**) ends its process. Unlinking an external window (**Unbind**) leaves that client open. **Delete** on a project removes only its listing and keeps its files.

### New, resume, and external windows

- **N / New chat** starts a fresh conversation in the selected project folder.
- **A / Resume** lists saved Codex, Claude Code, and Antigravity CLI conversations for that exact folder. Select one and press Enter to restore it in the MAID host. It opens read-only; press Enter again to type. The session stays available when you close the frontend, and supports roles and Send task like a new MAID conversation.
- **A / External read-only** links a window from a configured external source, such as Herdr. Use Tab or click the section name. Type in the original window.

Opening the picker reads local history and does not send any prompts. **In MAID** means a MAID host already manages the chat; Enter opens its existing view if it belongs to this host. **Client in use** means the original client still reports it in use, which can happen after a terminal pane closes. **Lock unverified** means MAID could not check the lock. Check the original client or access to its data, then press **R** to refresh. MAID rechecks before starting a client and never deletes client lock files. Some external clients may not expose their active session ID. The picker skips records without a verified project folder.

The confirmation dialog starts on **Cancel**. Enter alone cancels. To proceed, click the named action (**Close**, **Unbind** or **Remove**), or select it with Left/Right and press Enter.

For a separate sample workspace use `maid --demo`. It keeps its sample projects beside the executable in maid-demo-data. Ordinary first launch creates maid-data unless you explicitly configure another index. Keep the installation in a private user-writable directory. Close sessions before removing the workbench; back up your local data before changing versions.

**Try a round trip.** Create two Local Shell conversations in the demo. Select the first, click Send task, choose the second, enable Auto-return, and enter exactly `maid reply {task_id} demo-ok`. Confirm Send. The receiving shell runs that command and the source sees the returned summary. Use synthetic shells: text sent to a shell is an executable command. A locked destination waits; a partially typed command must not be interrupted. `maid --pty-smoke` checks the terminal without a model.

**Allow queued tasks.** In the target conversation, check that the input is empty and the client is idle, release typing with Ctrl+], then choose **Allow next task**. The default is one task within five minutes. Codex, DSH and the Windows Local Shell can accept multiple tasks, including **Unlimited** with **Until stopped**. The first queued task may be delivered immediately. Each follow-up requires the previous receipt and a recognized empty prompt; clients without a verified prompt stay on single-task confirmation. **Stop receiving** revokes future delivery. Typing, closing the session, or restarting the host also clears permission; an already delivered task can still finish.

**Optional workflows.** The Python tools remain in the repository. For study, request and other workflow commands, follow docs/setup.md in the repository. To forward these commands from the native executable, set MAID_PYTHON and MAID_CLI_SCRIPT to the absolute paths of your Python executable and this checkout's maid.py. For the v1.3 evidence workflow set MAID_AWO_ROOT to an AWO v1.3.0 checkout; PDF study also needs pypdf. The native workbench does not install these components or sign you into AI clients.

**Build from source.** In workbench/ on Windows x64 with Rust stable MSVC and the Visual Studio C++ build tools, run `cargo test --locked` and `cargo build --release --locked`. The executable is target/release/maid.exe. From the repository root, run python tools/package_windows.py to build the release with remapped paths and assemble the ZIP with license notices and a checksum.

## Checking a pending receipt

While MAID writes the task to the terminal, the workbench shows **Submitting**. **Sent** means that terminal input was written; it does not confirm that a model accepted or completed the task. If a trust, update, or approval prompt interrupts submission, inspect the target for an unsent draft before retrying.

From a source checkout, run `python tools/observe_receipt.py <window-tasks.sqlite3> <original-task-id>` to check an existing task. Use the database from the same workspace that sent it. Add `--expect "demo-ok"` to compare a test reply without printing its contents. This command does not start the host, send input or retry the task. Exit codes: 0 = completed (and matched, if requested); 1 = failed or mismatched; 2 = task or database unavailable; 3 = queued or sent, with no receipt yet.

If the sender says the target client is asking for approval, open the target conversation and check whether it is requesting the receipt tool. To submit this summary, allow that one call in the client, then check the original task in the sender. Do not resend while waiting. The task changes to done only when a matching receipt arrives.

If a task has no receipt and you have checked the target, select **Review receipt** in that target conversation (or Alt+R in read-only mode). **Keep waiting** is the default. **Stop waiting** records no verified completion, keeps the conversation open and sends no input. Review the target prompt and choose **Allow next task** again before sending any queued work.

## Recover a conversation after exit

The client handles Ctrl+C. When **CLIENT EXITED** appears, click **Restart** in the chat pane. In a document split, click **Open recovery** or press Esc for more options. **New chat** means the original history could not be verified. A new chat keeps the role, task and handoff. Check History first if you need the original messages. **Close** removes the window.

## File links in chat

Click a project path such as `src/main.rs:42`, `src/main.rs:42:8` or `notes.md#L42` to see line 42 in the read-only source viewer. The column is accepted but not highlighted. Markdown without a line number opens in preview. Press `V` to switch views.

## Notification sounds

The host plays the Windows information sound when work settles to idle and the warning sound for an approval prompt. Idle does not mean the task passed review. Run `maid --secretary-guide en` for mute instructions.

## Review project changes

Select a repository root or its conversation and press Alt+D. R refreshes the tracked diff. Untracked files appear by name only. W and Enter create a new branch and worktree at HEAD next to the project index. Existing edits stay in the original folder.

From a live project conversation, press V, choose another managed AI session in the same project and confirm. MAID checks the preview again before queuing instructions. The reviewer sees a live workspace that may change while queued. This does not freeze files or grant approval.

## Check installed clients

Run `maid --clients` to see which launchers MAID finds, which support history resume and which can receive multiple tasks after explicit permission. Discovery does not test sign-in or model access. Relative config and index entries in maid-install.json resolve from the executable directory.
