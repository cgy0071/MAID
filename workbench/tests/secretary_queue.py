"""Isolated bridge fixture. Never connects to a running host."""
import json
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import secretary_channel as channel
import secretary_dispatch as dispatch
import secretary_drafts as drafts


class Queue:
    def enqueue(self, **packet):
        if record is not None:
            raise AssertionError("Replayed enqueue")
        self.packet = packet
        raise TimeoutError("Simulated lost acknowledgement")

    cancellation = None

    def cancel_queued(self, *, task, window):
        self.cancellation = dict(task=task, window=window)
        raise TimeoutError("Rust driver applies the request after process exit")

    def lookup(self, key):
        if record["to"] != target or record["from"] != source:
            raise AssertionError("Wrong bridge endpoints")
        return dict(key=record["key"], target=current, delivery=record["id"],
                    status=record["status"],
                    **{k: record[k] for k in ("seq", "report") if k in record})


data = json.load(sys.stdin)
record = data.get("record")
source, target = data["source"], data["target"]
peer = channel.Peer(data["channel"], "work", "owner", "owner", True)
window = target["session_id"]
current = ("fixture", window, "draw", data["launch"])
queue = Queue()
with closing(channel.open_store(Path(data["store"]))) as db:
    if record is None:
        drafts.initialize(db)
        dispatch.initialize(db)
        binding = channel.bind(db, peer, {"fixture": [window]}, queries={"fixture": ["tasks"]})
        allowed = drafts.allow_local(db, binding, *current)
        preview = drafts.record(db, peer, allowed, "1", current=current, now=0,
                                body="\u8c03\u56fe\n10 ms", output="new.svg")
        receipt = drafts.record(db, peer, allowed, "2", current=current, now=1,
                                confirm=preview["preview"])
        try:
            dispatch.approve_local(db, peer, binding, current, receipt["confirmation"],
                                   now=2, queue=queue)
        except TimeoutError:
            print(json.dumps(queue.packet))
    else:
        binding, confirmation = db.execute(
            "SELECT binding,confirmation FROM draft_targets JOIN previews ON target=draft_targets.id"
        ).fetchone()
        if data["revoke"]:
            channel.revoke(db, binding)
            key, = dispatch.revoked_keys(db)
            state = dispatch.sweep_revoked(db, queue=queue)[key]
            print(json.dumps(dict(status=state, **(queue.cancellation or {}))))
            sys.exit(0)
        result = dispatch.approve_local(db, peer, binding, current, confirmation,
                                        now=601, queue=queue)
        if data["claim"]:
            result["notification"] = dispatch.claim_receipt(db, peer, binding, current, confirmation)
        print(json.dumps(result))
