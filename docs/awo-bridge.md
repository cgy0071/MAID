# MAID host bridge for AWO

The pinned secretary can also send `{"op":"workspace_status"}` through `maid bridge` without resuming a chat. Check `management` in the help response first. The reply contains `host_version` and `windows` with folder basename, name, role, secretary, alive, activity, input_held, queued and sent. Counts cover incoming tasks per window. Folder names may repeat. This read-only operation grants no AWO dispatch rights. See the [secretary guide](../workbench/src/secretary-guide.en.md).

Run the matching native executable inside a MAID-resumed Codex or AGY conversation. Pass one UTF-8 JSON object on standard input (65,536 bytes maximum). The command writes one JSON value to stdout. Treat nonzero exit as unavailable or rejected. On rejection, read the JSON error fields `code`, `retryable` and `message` from stderr. Retry transient failures with the original key and identical payload. Never log the child environment or include credentials in a packet.

```python
import json, os, subprocess

def call(op, **fields):
    data = json.dumps(dict(op=op, **fields), ensure_ascii=False).encode()
    result = subprocess.run([os.environ["MAID_REPLY_EXE"], "bridge"],
                            input=data, stdout=subprocess.PIPE,
                            check=True, timeout=10)
    return json.loads(result.stdout)

lead = call("caller")
agents = call("agents")
```

Only live resumed windows in the same launch directory participate. Use the host identity unchanged. The branch identifier is the native resume ID. AWO must verify unique roles and the frozen assignment before dispatch. The host pins roles at enqueue and checks for changes before submission. Start the host with the correct role ledger. The first frontend chooses that ledger for the host lifetime.

- Queue with `call("queue", **{"key": digest, "from": lead, "to": worker, "packet": packet})`. Both endpoints need roles. The packet carries task_id, nonce, maid and completion. The serialized envelope plus instructions must fit 16,000 bytes. Use the same request after a timeout. Reusing the key with different data fails.
- Poll `call("lookup", key=digest)`. Only JSON null means no matching delivery for that window. AWO tasks and review notifications require an explicit receive grant. They wait while another frontend holds input or a draft is present. AWO deliveries disable automatic UI return.
- In a managed Codex window, use the `maid_receipts.awo_report` tool with the delivery ID, summary, paths, checks and issues. For clients with the bridge environment, use `call("report", delivery=record["id"], report=dict(summary="Checked", paths=["drawing.svg"], checks="passed", issues=[]))`. Maximum serialized report size is 32,000 UTF-8 bytes with a single-line summary of at most 4,096 bytes. Repeating an identical report returns the same sequence number.
- In the source window use `call("events", after=0)` for up to 64 completion events. Advance the cursor to the last sequence processed. Re-read each delivery by key and independently check the binding artifact and output files.
- Use `call("notify", event=event_id, lead=lead, task=task_id)["status"]` for a completed AWO task. Repeat with the same event until sent or failed. The status changes to sent only after terminal submission. Notifications consume the same receive grants and do not wait for a reply.
- For a model-constrained reviewer, include `constraint={"models":[approved_model],"reasoning":approved_effort}` on every identical `notify` call. MAID checks the reviewer's live footer on enqueue and again before submission. A mismatch detected in the queue fails the notice before spending its grant. If the host rejects the constraint, stop and inspect the error. Omitting it requests an unconstrained notification.

On restart, stop and revalidate the host identity. Outstanding work fails closed. Never match a replacement conversation by display name. The bridge does not migrate authorization between host instances.

## Two-round integration test on Windows

Set AWO_ROOT to the absolute path of an AWO checkout containing scripts/awo_agent.py
and docs/maid-isolated-svg.json. Set AWO_PYTHON to the absolute Python executable.
Run from the MAID repository root.

```powershell
cargo test --locked --manifest-path workbench/Cargo.toml awo_two_round_contract -- --ignored
```

The test runs the AWO Python controller against the Rust host in a temporary
project. It verifies duplicate reports, review notifications under an input lease,
repair and acceptance, and rejection of altered first-round evidence. Window
identities and terminal acknowledgements are simulated. It does not validate
live client startup, credential inheritance or model execution.

A queued message removed in MAID returns cancelled. AWO records a terminal
delivery failure with the cancellation reason. Cancelling a review notification
leaves the review pending. Neither action triggers automatic redelivery.

## Review completed before notification

After recording a verdict, AWO calls `dismiss_notice` with the original event, task and lead identity. The host checks the caller and frozen reviewer binding. Only queued notices with delivery_started=0 change to cancelled with reason already_reviewed. Repeating the call returns the current state. An unsupported operation or timeout leaves the verdict intact.

In the isolated AGY and Codex run, AGY requested a unit and accepted the revised SVG. The late reminder surfaced in that run. The two-round contract test covers its withdrawal with simulated terminal acknowledgements.

The Windows `awo_codex_continuous_contract` test gives a temporary Codex home
only the `awo_report` tool from MAID and sets approval for that tool alone.
Each of the three loopback model requests must advertise exactly that MAID
tool. An approval prompt fails the test; the driver sends no approval keys.
The real CLI returns the acknowledgement to the local provider. The reviewer,
model decisions and artifacts are scripted, and the stdio relay uses an
in-process test hub. This does not configure unattended production access.

## M03 messages and model checks

For an ordinary check-in, use the MAID MCP tools when available. Read `window_context` first. If the user assigned a role and the current role is empty, call `set_role` with that name. Repeating the same name is safe. Use Alt+E to change an existing role. Two named live windows in the same project can exchange messages before either has saved history. A `window_message` identity only addresses ordinary messages. Workflow dispatch still requires verified resume identities.

Call `contacts`, match exactly one recipient, and pass its entire identity object as `to` in `message`. Check `lookup` with the original key. A queued message is still pending. If the recipient changes roles while waiting, check the current contacts before considering a new send. The host derives the sender.

For the CLI, run `maid bridge` with one UTF-8 JSON object on stdin, starting with `{"op":"window_context"}`. The Python adapter also supports messaging.

The pinned secretary can exchange ordinary messages across projects with live Codex and AGY windows without pair configuration or role labels. Check the host-provided secretary flag. Fresh windows use a window_message address valid only for messaging. Other pairs still require verified resumed windows and assigned roles. Disabled recipients are omitted. Workflow identity and same-project checks remain mandatory.

```python
from maid_rpc import MaidRPC
host = MaidRPC()
target, = [c for c in host.contacts() if c["role"] == "AWO manager"]
result = host.message("design-m03-01", target["identity"], "Please review the M03 contract.")
status = host.lookup("design-m03-01")
```

To send a Chinese check-in from Windows PowerShell, save a single line in a UTF-8 file. MAID accepts an optional BOM and one final LF or CRLF. Embedded line breaks are rejected. Use a unique key per message and check that same key if the wait expires.

```powershell
maid msg contacts
maid msg send Planner --key check-in-53 --body-file check-in.txt --wait 10
maid msg lookup check-in-53
```

The wire request is `{"op":"message","key":"design-m03-01","to":{},"body":"Please review M03."}`. Replace the empty object with the selected identity. Reuse the key only for an identical retry. Send printable single-line text. The 16000-byte limit includes the sender label. Delivered means terminal submission completed. No report is expected.

Same-project contacts are visible by default. To enable one cross-project pair, put `[["session-id-A","session-id-B"]]` in `message-contacts.json` inside the host state directory. Each party can get its own session_id with `{"op":"caller"}`. This allows messages in either direction. Removing the pair invalidates pending cross-project messages before submission. Workflow tasks remain project-local.

For constrained tasks use `queue_checked` with all queue fields and `"constraint":{"models":["gpt-primary","gpt-test"],"reasoning":"high"}`. Older hosts reject the operation. Never retry with an unconstrained queue. AWO pins the selected approved model. The host checks the idle footer at admission, before submission and at the PTY writer. A changed or unverifiable model blocks input. Lookup exposes preflight with observed_at in Unix seconds. This records the last preflight attempt, including failed attempts. No execution model is asserted.

Synthetic examples of agent fields outside identity:

```json
[
  {"model":"gpt-test","reasoning":"high","model_source":"live_footer"},
  {"model":"Gemini 4 Hydrogen","reasoning":"medium","model_source":"live_footer"},
  {"model":null,"reasoning":null,"model_source":"unverified"}
]
```

Only recognized idle status lines are supported. Busy, ambiguous, truncated or customized footers may return unknown. Display labels cannot verify the backend provider.

### Candidate progress queries

Bridge access is declared per client in the adapter registry. Codex and AGY support workflow operations and ordinary messages. Claude Code supports ordinary messages only: expect `awaiting_grant` until the user allows receipt. A project trust prompt invalidates the grant. An empty blocker is not proof of delivery; check the original key for `delivered`.

Queued ordinary messages expose `target_activity` and `reason` from one screen observation when both bindings and contact permissions still match. `checked_at` timestamps the lookup, not a delivery attempt. A stale binding can return `queued` with `binding_changed` before the scheduler records failure. Lookup never triggers dispatch.

The pinned secretary can request `{"op":"workspace_status","progress":true}` for the current task, handoff, five recent incoming records per window and a current message blocker. A delivery ID identifies a record, not approval. Queued lookups include checked_at (Unix seconds). Retain the original key when waiting for input echo, an empty prompt or screen refresh.

On Home, Alt+K selects the file management skill for a project or managed chat. Enter toggles it. Delete removes a window override. Project defaults persist, window overrides last until the host exits. Read window_context to obtain enabled instructions. Clients must actually consult the context to apply them.
