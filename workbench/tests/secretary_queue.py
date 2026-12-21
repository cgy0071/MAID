"""Isolated bridge fixture. Never connects to a running host."""
import json
import sys
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from secretary_adapters import WorkChat
from secretary_worker import tick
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
        chat = WorkChat(peer, binding)
        payloads = []

        def process():
            return tick(db, chat, queue=queue, resolve=lambda *args: current,
                        submit=lambda payload: payloads.append(payload) or "accepted", now=601)

        if data["revoke"]:
            channel.revoke(db, binding)
            state, = process().keys()
            print(json.dumps(dict(status=state, **(queue.cancellation or {}))))
            sys.exit(0)
        if record["status"] == "done":
            if data["claim"] and peer.channel == "weixin":
                allowed, = db.execute("SELECT target FROM previews").fetchone()
                chat.preview(db, dict(message_type=1, from_user_id="owner", message_id=3,
                                      context_token="local", item_list=[dict(type=1, text_item=dict(
                                          text="draft\nother.svg\nother"))]),
                             target=allowed, current=current, now=601)
            stats = process()
            if "private" in json.dumps(payloads):
                raise AssertionError("Report content leaked")
            print(json.dumps(dict(stats=stats, notifications=len(payloads))))
            sys.exit(0)
        result = dispatch.approve_local(db, peer, binding, current, confirmation,
                                        now=601, queue=queue)
        print(json.dumps(result))
