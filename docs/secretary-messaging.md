# Secretary private messages: offline QQ and Weixin demo

[中文](secretary-messaging.zh-CN.md)

Run from the source root with Python 3.10+. This demo uses a disposable project and simulated work accounts. It does not log in, contact the production host or use an entertainment bot. Temporary data is discarded on exit. The Windows package does not include this tool.

```powershell
python -B tools/secretary_demo.py both
```

```text
qq projects
weixin files demo
qq tasks demo
weixin reviews demo
qq draft new.md Write report
weixin confirm
qq confirm
:pending qq
```

The first four requests list authorized projects, registered file metadata, recent task counts and review rounds. File snapshots expose relative names, byte counts and UTC modification times only. Registration does not imply approval. Task receipts are separate from AWO acceptance. Also try `qq status demo` and `weixin alerts demo`.

Weixin cannot confirm the QQ draft: expect No current draft. QQ confirmation still reports No task dispatched. Run `:pending qq` locally to check the target, output and expiry. Copy the printed `:simulate qq …` command to simulate dispatch and a receipt, or use `:reject qq … reason` to reject it. Colon commands are local only. Enter `quit` to exit.

## Connector contract

The offline worker looks up the original task key without dispatching again. While tasks stay queued or sent, the polling delay increases from one to five seconds. An accepted receipt resets it to one second. Idle workers and workers waiting only for missing receipts on completed tasks back off to 15 seconds. These delays exclude lookup time.

- Bind the work account, platform, sender and private chat locally. Grant queries per project. Accept direct text from the bound peer only. The message body cannot select the connection.
- Submit five strings: channel, bindingId, chatId, eventId and text. The first four form the deduplication key. Reject changed text under the same key. Rebinding issues a new ID. Correlate by requestId and claim by replyId. Never forward across platforms.
- QQ replies use the original event ID. Keep Weixin context in the connector; after expiry wait for fresh contact on the same binding. Retry only known non-submissions. Reconcile uncertain outcomes. Acceptance is not proof of reading.
- If a restart loses the inbound cursor, an exact replay of a saved draft returns the original record even after expiry. Advance the cursor without sending another preview. The replay cannot renew Weixin context or extend the ten-minute confirmation window.
- Stop outbound replies on revocation. Reconcile tasks by original key after restart without dispatching again. File transfers, unsolicited push and real delivery are outside this demo.
- After a binding or target is revoked, request cancellation only if the host still confirms the task is queued. Observe sent tasks without cancelling them. Pending cancellations and outstanding sent tasks back off to five seconds. If only unverifiable records remain, the delay can reach 15 seconds.

For a local audit, call `chat.unresolved_replies(db)` on the original WorkChat binding. Each row contains only the request ID, kind (query, draft or confirm), state and attempt count. Check task receipts separately with `chat.unresolved_receipts(db)`. Both include revoked bindings. A sending reply may still be in flight; unknown means delivery is uncertain. Neither state authorizes a resend.

[Offline tests](../tools/test_secretary_channel.py) · [Work endpoint](../tools/secretary_worker.py)
