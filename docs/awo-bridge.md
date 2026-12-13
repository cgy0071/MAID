# MAID host bridge for AWO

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

On restart, stop and revalidate the host identity. Outstanding work fails closed. Never match a replacement conversation by display name. The bridge does not migrate authorization between host instances.
