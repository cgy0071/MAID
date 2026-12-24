import json
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from dataclasses import replace
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import secretary_channel as sc
from secretary_adapters import QQ, WorkChat


import secretary_drafts as drafts
import secretary_dispatch as dispatch
from secretary_worker import WorkEndpoint, receive_and_reply, reply_pending, serve, tick
from secretary_review import review_snapshot, review_summary
from secretary_progress import handoff_report, progress_report


class ReviewContract(unittest.TestCase):
    def test_local_handoff_separates_notes_from_delivery_evidence(self):
        script = Path(__file__).with_name("secretary_progress.py")
        first = dict(secretary=False, folder="same", role="draw", activity="Idle", alive=True,
                     progress=dict(window="first", recent_incoming=[dict(mode="awo", id="one", status="done")],
                                   task="画图", handoff="自述已验收"))
        second = dict(secretary=False, folder="same", name="second client", alive=False,
                      progress=dict(window="second", recent_incoming=[dict(mode="message", status="done")],
                                    handoff="请核对原图", message_blocker="offline"))
        snapshot = dict(windows=[first, second, dict(secretary=True)], reviews={"one": {"review": "accepted"}})
        def invoke(*args):
            return subprocess.run([sys.executable, "-B", "-X", "utf8", str(script), *args],
                                  input=json.dumps(snapshot), encoding="utf-8", capture_output=True,
                                  timeout=10, check=True).stdout
        self.assertNotIn("notes", json.loads(invoke())[0])
        text = invoke("--handoff")
        self.assertIn("请核对原图", text)
        a, b = json.loads(text)
        self.assertEqual(a["notes"]["task"], "画图")
        self.assertEqual(a["recent_tasks"][0]["review"], "unknown")
        self.assertEqual(b["owner"], "second client")
        self.assertEqual(b["message_blocker"], "offline")
        self.assertEqual(b["evidence"], "no_recent_task_evidence")
        self.assertEqual(b["recent_tasks"], [])
        with self.assertRaises(ValueError):
            handoff_report(dict(windows=[first, first]))

    def test_local_progress_keeps_delivery_and_review_distinct(self):
        incoming = [dict(id="one", mode="awo", status="done", review="accepted"),
                    dict(id="two", mode="legacy", status="sent"),
                    dict(id="three", mode="awo", status="queued", reason="busy"),
                    dict(id="msg", mode="message", status="done")]
        incoming.append(incoming[0].copy())
        row = dict(secretary=False, folder="same", role="draw",
                   progress=dict(window="w", recent_incoming=incoming, handoff="private"))
        snapshot = dict(windows=[row, dict(secretary=True)],
                        reviews={("other", "one"): {"review": "accepted"}})
        report = progress_report(snapshot)
        self.assertEqual([r["delivery"] for r in report], ["one", "two", "three"])
        self.assertEqual([r["next_step"] for r in report],
                         ["verify_review", "wait_for_receipt", "check_blocker"])
        self.assertEqual(report[0]["status"], "replied")
        self.assertEqual(report[0]["review"], "unknown")
        self.assertEqual(report[2]["reason"], "busy")
        self.assertNotIn("private", repr(report))
        incoming[1]["status"] = "accepted"
        self.assertEqual(progress_report(snapshot)[1]["status"], "unknown")
        snapshot["reviews"]["w", "one"] = {"review": "pending_review"}
        self.assertEqual(progress_report(snapshot)[0]["next_step"], "await_reviewer")
        incoming[-1]["reason"] = "conflict"
        with self.assertRaises(ValueError):
            progress_report(snapshot)

    def test_repair_chain_to_private_channels_without_awo_checkout(self):
        from secretary_demo import event

        def run(seq=9, key="second", target="w", parent="a", pending=False, fork=False,
                parent_assignment="a", parent_pending=False, reverse=False, changed_event=False,
                hidden_middle=False):
            chain = []
            pages = {}
            records = {}
            for index, (task, number, original, verdict) in enumerate(
                    [("a", 5, "first", "repair"), ("b", seq, key, "accept")], 1):
                delivery = "delivery-" + task
                report = dict(summary="private " + task)
                chain.append(dict(task=task, generation=index, parent=None if index == 1 else parent,
                                  seq=number, delivery=delivery, event="event-" + task, report=report,
                                  phase="repair" if index == 1 else "accepted", review=dict(verdict=verdict)))
                pages[number - 1] = [dict(seq=number, id=delivery, key=original)]
                records[original] = dict(pages[number - 1][0], to=dict(session_id=target),
                                         status="done", report=report)
            if pending:
                chain[-1].update(phase="pending_review", review=None)
            if fork:
                chain.append(dict(chain[-1], task="c", delivery="delivery-c", event="event-c", seq=10))
                pages[9] = [dict(seq=10, id="delivery-c", key="third")]
                records["third"] = dict(records[key], **pages[9][0])
            incoming = [dict(mode="awo", status="done", id=r["delivery"]) for r in chain]
            if hidden_middle:
                chain[1].update(phase="repair", review=dict(verdict="repair"))
                chain.append(dict(chain[-1], task="d", parent="b", generation=3,
                                  phase="accepted", review=dict(verdict="accept"),
                                  delivery="delivery-d", event="event-d", seq=11))
                pages[10] = [dict(seq=11, id="delivery-d", key="fourth")]
                records["fourth"] = dict(records[key], **pages[10][0])
                incoming[1]["id"] = "delivery-d"
            snapshot = dict(windows=[dict(secretary=False, progress=dict(window="w", recent_incoming=incoming))])
            if reverse:
                incoming.reverse()
            assignments = {("w", r["delivery"]): r["task"] for r in chain}
            assignments["w", "delivery-a"] = parent_assignment

            def evidence(t):
                if changed_event and t == "a":
                    return [dict(chain[0], event="different-event")]
                if parent_pending and t == "a":
                    return [dict(chain[0], phase="pending_review", review=None)]
                lineage = ("a", "b", t) if t == "d" else ("a", t)
                return [r for r in chain if r["task"] in lineage]

            return review_snapshot(snapshot, assignments, evidence=evidence,
                                   events=pages.get, lookup=records.get)

        for reverse in (False, True):
            for change in (dict(parent_assignment="unrelated"), dict(parent_pending=True), dict(changed_event=True)):
                conflict = run(reverse=reverse, **change)
                self.assertNotIn("review_evidence", next(r for r in progress_report(conflict)
                                                         if r["delivery"] == "delivery-b"))
                self.assertEqual(conflict["reviews"]["w", "delivery-b"], {"review": "unknown"})
                self.assertNotIn("successor", conflict["reviews"]["w", "delivery-a"])
                self.assertIn(" accepted=0 ", sc.recent_reviews("p", conflict["windows"], conflict["reviews"]))

        for changes in (dict(seq=3), dict(seq=5), dict(seq=2**63), dict(parent="other"),
                        dict(target="replacement"), dict(key="first")):
            self.assertEqual(run(**changes)["reviews"]["w", "delivery-b"], {"review": "unknown"})
        snapshot = run()
        original, repaired = progress_report(snapshot)
        self.assertEqual(repaired["review_evidence"],
                         dict(task="b", receipt_seq=9, event="event-b", generation=2))
        self.assertEqual(handoff_report(snapshot)[0]["recent_tasks"][0]["review_evidence"],
                         dict(task="a", receipt_seq=5, event="event-a", generation=1))
        self.assertEqual(original["review"], "repair")
        self.assertEqual(original["successor_delivery"], repaired["delivery"])
        self.assertEqual(original["successor_window"], "w")
        self.assertEqual([original["next_step"], repaired["next_step"]], ["none", "none"])
        unresolved, unverified = progress_report(run(parent="other"))
        self.assertEqual(unresolved["next_step"], "check_linked_repair")
        self.assertNotIn("successor_delivery", unresolved)
        self.assertEqual(unverified["next_step"], "verify_review")
        original, pending = progress_report(run(pending=True))
        self.assertEqual(original["next_step"], "none")
        self.assertEqual(pending["next_step"], "await_reviewer")
        for reverse in (False, True):
            forked = run(fork=True, reverse=reverse)
            rows = {r["delivery"]: r for r in progress_report(forked)}
            ambiguous = rows["delivery-a"]
            self.assertEqual(ambiguous["next_step"], "check_linked_repair")
            self.assertNotIn("successor_delivery", ambiguous)
            for child in ("delivery-b", "delivery-c"):
                self.assertEqual(rows[child]["next_step"], "verify_review")
                self.assertNotIn("review_evidence", rows[child])
            self.assertIn("accepted=0 unknown=2", sc.recent_reviews("p", forked["windows"], forked["reviews"]))
            hidden = run(fork=True, reverse=reverse, hidden_middle=True)
            for child in ("delivery-c", "delivery-d"):
                self.assertEqual(hidden["reviews"]["w", child], {"review": "unknown"})
            linear = run(reverse=reverse, hidden_middle=True)
            self.assertEqual(linear["reviews"]["w", "delivery-d"]["review"], "accepted")
            self.assertNotIn("successor", linear["reviews"]["w", "delivery-a"])
        for platform in ("qq", "weixin"):
            with closing(sc.open_store(":memory:")) as db:
                peer = sc.Peer(platform, "work", "owner", "owner", True)
                binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["reviews"]})
                chat = WorkChat(peer, binding)
                sent = []
                request = chat.ingest(db, event(platform, 1, "reviews p"), snapshot)
                chat.deliver(db, request, lambda payload: sent.append(payload) or "accepted", now=1)
                payload, = sent
                text = payload["text"] if platform == "qq" else payload["msg"]["item_list"][0]["text_item"]["text"]
                self.assertEqual(text, "p: AWO rounds in last 5 incoming/window: "
                                 "pending_review=0 repair=1 accepted=1 unknown=0")
                pending = chat.ingest(db, event(platform, 2, "reviews p"), snapshot)
                sc.revoke_query(db, binding, "p", "reviews")
                with self.assertRaises(PermissionError):
                    chat.deliver(db, pending, self.fail, now=2)

    def test_review_requires_both_sources_and_consistent_verdict(self):
        event = dict(seq=1, key="original", id="delivery")
        report = dict(summary="private")
        receipt = dict(event, status="done", report=report)
        row = dict(seq=1, task="t", event="e", parent=None, generation=1, delivery="delivery",
                   report=report, phase="accepted", review=dict(verdict="accept"))

        def check(item=row, page=(event,), record=receipt):
            return review_summary("t", evidence=lambda task: [item], events=lambda after: page,
                                  lookup=lambda key: record)

        self.assertEqual(check(), {"review": "accepted", "rounds": 1})
        for change in (dict(parent="missing"), dict(generation=2), dict(phase="pending_review"),
                       dict(review=None), dict(review=dict(verdict="repair"))):
            self.assertEqual(check(item=dict(row, **change)), {"review": "unknown"})
        for change in (dict(seq=True), dict(status="sent"), dict(key="other"),
                       dict(id="other"), dict(report=dict(summary="changed"))):
            self.assertEqual(check(record=dict(receipt, **change)), {"review": "unknown"})
        self.assertEqual(check(page=[]), {"review": "unknown"})


class DraftContract(unittest.TestCase):
    def test_offline_private_chat_entry(self):
        script = Path(__file__).with_name("secretary_demo.py")
        for platform in ("qq", "weixin"):
            commands = ("status demo\ntasks demo\nreviews demo\nalerts demo\nfiles demo\nstatus other\n"
                        "draft old.md old\ndraft incomplete\nconfirm\n"
                        "draft new.md 撰写报告\nconfirm\nconfirm\nquit\nstatus demo\n")
            result = subprocess.run([sys.executable, "-X", "utf8", "-B", str(script), platform],
                                    input=commands, encoding="utf-8", capture_output=True,
                                    check=True, timeout=10)
            output = result.stdout
            for marker in ("replied=1", "review=unknown", "report.md", "Rejected: No active work chat grant", "撰写报告"):
                self.assertIn(marker, output)
            self.assertEqual(output.count("live=1/1"), 1)
            self.assertIn("idle_after_work=1 approval_prompts=1", output)
            self.assertIn("pending_review=1 repair=0 accepted=0 unknown=0", output)
            self.assertEqual(output.count("No current draft."), 2)
            self.assertEqual(output.count("No task dispatched."), 1)

    def test_shared_demo_keeps_concurrent_drafts_separate(self):
        import re
        script = Path(__file__).with_name("secretary_demo.py")
        result = subprocess.run([sys.executable, "-X", "utf8", "-B", str(script), "both"],
                                input="qq draft q.md 甲\nweixin confirm\nweixin draft w.md 乙\n"
                                      "qq confirm\nweixin confirm\nqq confirm\nquit\n",
                                encoding="utf-8", capture_output=True, check=True, timeout=10)
        output = result.stdout
        self.assertIn("[weixin] No current draft.", output)
        self.assertIn("[qq] No current draft.", output)
        ids = re.findall(r"draft only: confirm (\w+)", output)
        self.assertEqual(len(set(ids)), 2)
        self.assertEqual(re.findall(r"Draft (\w+) confirmed:", output), ids)
        self.assertEqual(output.count("No task dispatched."), 2)

    def test_offline_local_receipts_return_to_origin_once(self):
        from contextlib import redirect_stdout
        from io import StringIO
        from secretary_demo import session
        output = StringIO()
        ids = {}

        def commands():
            for name in ("qq", "weixin"):
                yield name + " draft new.md Write a report"
                yield name + " confirm"
                ids[name] = output.getvalue().rsplit(" confirmed: ", 1)[1].split()[0]
            yield ":simulate qq " + ids["weixin"]
            yield "weixin :simulate qq " + ids["qq"]
            self.assertNotIn("receipt received", output.getvalue())
            self.assertEqual(db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (0,))
            for name in ("weixin", "qq"):
                for _ in range(2):
                    yield f":simulate {name} {ids[name]}"

        with tempfile.TemporaryDirectory() as tmp, closing(sc.open_store(":memory:")) as db:
            with redirect_stdout(output):
                session(db, Path(tmp), "both", commands())
            self.assertFalse((Path(tmp) / "new.md").exists())
            self.assertEqual(db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (2,))
        for name, cid in ids.items():
            self.assertEqual(output.getvalue().count(f"[{name} simulation] Task {cid}: receipt received"), 1)
        self.assertEqual(output.getvalue().count("receipt received"), 2)

    def test_worker_loop_recovers_and_retires_terminal_attempts(self):
        class Stop:
            def __init__(self):
                self.delays = []

            def is_set(self):
                return len(self.delays) >= 6

            def wait(self, delay):
                self.delays.append(delay)
                return self.is_set()

        class Queue:
            reads = 0

            def enqueue(self, **packet):
                raise TimeoutError

            def lookup(self, key):
                self.reads += 1
                if self.reads <= 2:
                    raise ConnectionError
                return dict(key=key, target=current, delivery="id", status="failed")

        peer = sc.Peer("qq", "work", "owner", "owner", True)
        current = ("p", "w", "draw", "original")
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "loop.db"
            with closing(sc.open_store(path)) as db:
                drafts.initialize(db)
                dispatch.initialize(db)
                binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["tasks"]})
                chat = WorkChat(peer, binding)
                target = drafts.allow_local(db, binding, *current)
                preview = drafts.record(db, peer, target, "1", current=current, now=0,
                                        body="draw", output="new.svg")
                cid = drafts.record(db, peer, target, "2", current=current, now=1,
                                    confirm=preview["preview"])["confirmation"]
                queue = Queue()
                with self.assertRaises(TimeoutError):
                    dispatch.approve_local(db, peer, binding, current, cid, now=2, queue=queue)
                args = dict(queue=queue, resolve=lambda *args: current, submit=self.fail)
                db.execute("PRAGMA busy_timeout=0")
                with closing(sc.open_store(path)) as writer:
                    writer.execute("BEGIN IMMEDIATE")

                    class ReleaseWriter(Stop):
                        def wait(self, delay):
                            if queue.reads == 3:
                                writer.rollback()
                            return super().wait(delay)

                    stop = ReleaseWriter()
                    self.assertEqual(serve(db, chat, **args, stop=stop),
                                     {"unknown": 2, "store_busy": 1, "failed": 1})
                    self.assertEqual(stop.delays, [1, 2, 4, 1, 2, 4])
            with closing(sc.open_store(path)) as db:
                self.assertEqual(serve(db, chat, **args, stop=Stop()), {})
                sc.revoke(db, binding)
                self.assertEqual(serve(db, chat, **args, stop=Stop()), {})
                self.assertEqual(queue.reads, 4)
            with closing(sqlite3.connect(":memory:")) as empty:
                with self.assertRaisesRegex(sqlite3.OperationalError, "no such table"):
                    serve(empty, chat, **args, stop=Stop())

    def test_worker_scopes_revocations_and_rechecks_live_identity(self):
        current = ("p", "w", "draw", "original")
        peer = sc.Peer("qq", "work", "owner", "owner", True)

        class Queue:
            def __init__(self):
                self.keys = []
                self.reads = []

            def enqueue(self, **packet):
                self.keys.append(packet["key"])
                raise TimeoutError

            def lookup(self, key):
                self.reads.append(key)
                return dict(key=key, delivery=key, target=current, seq=7, status="done",
                            report={"summary": "internal"})

        queue = Queue()
        with closing(sc.open_store(":memory:")) as db:
            drafts.initialize(db)
            dispatch.initialize(db)
            chats = []
            for account in ("one", "two", "three"):
                owner = replace(peer, account=account)
                binding = sc.bind(db, owner, {"p": ["w"]}, queries={"p": ["tasks"]})
                chats.append(WorkChat(owner, binding))
                target = drafts.allow_local(db, binding, *current)
                preview = drafts.record(db, owner, target, "1", current=current, now=0,
                                        body="test", output="file")
                cid = drafts.record(db, owner, target, "2", current=current, now=1,
                                    confirm=preview["preview"])["confirmation"]
                with self.assertRaises(TimeoutError):
                    dispatch.approve_local(db, owner, binding, current, cid, now=2, queue=queue)
                if account != "three":
                    sc.revoke(db, binding)
            args = dict(queue=queue, submit=self.fail, now=3)
            with self.assertRaises(PermissionError):
                tick(db, WorkChat(peer, binding), resolve=self.fail, **args)
            self.assertEqual(tick(db, chats[0], resolve=self.fail, **args), {"revoked_done": 1})
            self.assertEqual(queue.reads, queue.keys[:1])
            identities = iter([current, (*current[:3], "other")])
            self.assertEqual(tick(db, chats[2], resolve=lambda *a: next(identities), **args),
                             {"identity_changed": 1})
            self.assertEqual(queue.reads, [queue.keys[0], queue.keys[2]])
            self.assertEqual(dispatch.pending_receipts(db, owner, binding, current), [cid])
            drafts.revoke_local(db, binding, target)
            self.assertEqual(tick(db, chats[2], resolve=self.fail, **args), {})
            self.assertEqual(queue.reads, [queue.keys[0], queue.keys[2]])
            with self.assertRaises(PermissionError):
                chats[2].deliver_receipt(db, cid, self.fail, current=current, now=4)

    def test_shared_event_numbers_lost_ack_and_one_revoked_work_account(self):
        from secretary_demo import event

        class Queue:
            def __init__(self):
                self.rows = {}
                self.cancelled = []

            def enqueue(self, *, key, target, **fields):
                delivery = f"job-{len(self.rows)}"
                self.rows[key] = dict(key=key, target=target, delivery=delivery, status="queued")
                raise TimeoutError("lost acknowledgement")

            def lookup(self, key):
                return self.rows[key].copy()

            def cancel_queued(self, *, task, window):
                self.cancelled.append((task, window))
                next(row for row in self.rows.values() if row["delivery"] == task)["status"] = "cancelled"

        current = ("p", "w", "draw", "original")
        for retired in ("qq", "weixin"):
            with self.subTest(retired=retired), tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / "shared.db"
                queue = Queue()
                records = {}
                with closing(sc.open_store(path)) as db:
                    drafts.initialize(db)
                    dispatch.initialize(db)
                    for platform in ("qq", "weixin"):
                        peer = sc.Peer(platform, "work", "owner", "owner", True)
                        binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["tasks"]})
                        chat = WorkChat(peer, binding)
                        args = dict(target=drafts.allow_local(db, binding, *current), current=current)
                        preview = chat.preview(db, event(platform, "001", "draft\nfigure.svg\ndraw"),
                                               now=1, **args)
                        confirm = event(platform, "002", "confirm " + preview["preview"])
                        cid = chat.preview(db, confirm, now=2, **args)["confirmation"]
                        with self.assertRaises(TimeoutError):
                            dispatch.approve_local(db, peer, binding, current, cid, now=3, queue=queue)
                        key, delivery = db.execute(
                            "SELECT dispatch_key,delivery FROM direct_attempts WHERE confirmation=?", (cid,)
                        ).fetchone()
                        self.assertIsNone(delivery)
                        records[platform] = peer, binding, cid, queue.rows[key]
                active = "weixin" if retired == "qq" else "qq"
                peer, binding, cid, row = records[active]
                old_peer, old_binding, old_cid, old_row = records[retired]
                self.assertNotEqual(cid, old_cid)
                row.update(status="done", seq=9, report={"summary": "private"})
                with closing(sc.open_store(path)) as db:
                    sc.revoke(db, old_binding)
                    old = WorkChat(old_peer, old_binding)
                    chat = WorkChat(peer, binding)
                    sent = []
                    options = dict(queue=queue, resolve=lambda *_: current,
                                   submit=lambda p: sent.append(p) or "accepted", now=5)
                    self.assertEqual(tick(db, old, queue=queue, resolve=self.fail,
                                          submit=self.fail, now=4), {"revoked_cancelled": 1})
                    if active == "weixin":
                        self.assertEqual(tick(db, chat, **options), {"waiting": 1})
                        self.assertFalse(sent)
                        progress = dict(window="w", recent_incoming=[])
                        chat.ingest(db, event(active, "003", "tasks p"),
                                    {"windows": [dict(secretary=False, progress=progress)]})
                    self.assertEqual(tick(db, chat, **options), {"accepted": 1})
                    self.assertEqual(tick(db, chat, **options), {})
                    self.assertEqual(tick(db, old, **options), {})
                    self.assertEqual(queue.cancelled, [(old_row["delivery"], "w")])
                    self.assertEqual(len(queue.rows), 2)
                    self.assertEqual(len(sent), 1)
                    self.assertIn(cid, str(sent))
                    self.assertNotIn(old_cid, str(sent))
                    self.assertNotIn("private", str(sent))
                    if active == "qq":
                        self.assertEqual(sent[0]["target"]["msgId"], "002")
                    else:
                        self.assertEqual(sent[0]["msg"]["context_token"], "demo-003")

    def test_receipt_outbound_retry_and_interrupted_worker(self):
        class Queue:
            def enqueue(self, **packet):
                self.row = dict(key=packet["key"], target=packet["target"], delivery="id",
                                status="done", seq=7, report={"summary": "private"})

            def lookup(self, key):
                return self.row

        for channel in ("qq", "weixin"):
            with self.subTest(channel=channel), tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / "worker.db"
                peer = sc.Peer(channel, "work", "owner", "owner", True)
                current = ("p", "w", "draw", "original")
                with closing(sc.open_store(path)) as db:
                    drafts.initialize(db)
                    dispatch.initialize(db)
                    binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["tasks"]})
                    chat = WorkChat(peer, binding)
                    target = drafts.allow_local(db, binding, *current)

                    def receive(n, text):
                        if channel == "qq":
                            raw = dict(scope="c2c", senderId="owner", peerId="owner", messageId=n, text=text)
                        else:
                            raw = dict(message_type=1, from_user_id="owner", message_id=n,
                                       context_token="local", item_list=[dict(type=1, text_item=dict(text=text))])
                        return chat.preview(db, raw, target=target, current=current, now=n)

                    preview = receive(1, "draft\nnew.svg\ndraw")
                    confirm = "confirm " + preview["preview"]
                    cid = receive(2, confirm)["confirmation"]
                    dispatch.approve_local(db, peer, binding, current, cid, now=3, queue=Queue())
                    payloads = []
                    result = chat.deliver_receipt(db, cid, lambda p: payloads.append(p) or "not_submitted",
                                                  current=current, now=4)
                    self.assertEqual(result, "not_submitted")
                    self.assertNotIn("private", str(payloads))
                    self.assertEqual(dispatch.pending_receipts(db, peer, binding, current, now=5), [])
                with closing(sc.open_store(path)) as db:
                    chat = WorkChat(peer, binding)
                    self.assertEqual(dispatch.pending_receipts(db, peer, binding, current, now=6), [cid])
                    if channel == "weixin":
                        self.assertIsNone(chat.deliver_receipt(db, cid, self.fail, current=current, now=6))
                        db.execute("PRAGMA busy_timeout=0")
                        with closing(sc.open_store(path)) as writer:
                            writer.execute("BEGIN IMMEDIATE")
                            result = tick(db, chat, queue=Queue(), resolve=lambda *_: current,
                                          submit=self.fail, now=6)
                            self.assertEqual(result, {"waiting": 1})
                            self.assertEqual(dispatch.pending_receipts(db, peer, binding, current, now=6), [cid])
                        receive(7, confirm)
                        with closing(sc.open_store(path)) as writer:
                            def accept_then_lock(payload):
                                payloads.append(payload)
                                writer.execute("BEGIN IMMEDIATE")
                                return "accepted"

                            with self.assertRaises(sqlite3.OperationalError):
                                chat.deliver_receipt(db, cid, accept_then_lock, current=current, now=8)
                            self.assertEqual(chat.unresolved_receipts(db), [(cid, "sending", 2)])
                            writer.rollback()
                        args = dict(queue=Queue(), resolve=self.fail, submit=self.fail, now=12)
                        self.assertEqual(tick(db, chat, **args), {"accepted": 1})
                        self.assertEqual(tick(db, chat, **args), {})
                        self.assertEqual(payloads[0], payloads[1])
                    else:
                        attempt = dispatch.claim_outbound(db, peer, binding, current, cid,
                                                          now=8, context_request=None)
                        self.assertEqual(attempt["attempt"], 2)
                with closing(sc.open_store(path)) as db:
                    self.assertEqual(sc.recover_after_worker_exit(db, channel=channel, account="other"), 0)
                    self.assertEqual(sc.recover_after_worker_exit(db, channel=channel, account="work"),
                                     int(channel == "qq"))
                    state = db.execute("SELECT state FROM replies JOIN receipt_routes USING(reply)").fetchone()
                    self.assertEqual(state[0], "unknown" if channel == "qq" else "accepted")
                    self.assertEqual(chat.unresolved_receipts(db),
                                     [(cid, "unknown", 2)] if channel == "qq" else [])
                    other = WorkChat(replace(peer, account="other"), binding)
                    self.assertEqual(other.unresolved_receipts(db), [])
                    self.assertIsNone(chat.deliver_receipt(db, cid, self.fail, current=current, now=30))

    def test_worker_backs_off_during_long_task_then_delivers_once(self):
        current = ("p", "w", "draw", "original")
        peer = sc.Peer("qq", "work", "owner", "private", True)
        delays, sent, keys = [], [], []

        class Queue:
            def enqueue(self, **packet):
                keys.append(packet["key"])

            def lookup(self, key):
                self_key, = keys
                if key != self_key:
                    raise AssertionError("Unexpected dispatch key")
                row = dict(key=key, target=current, delivery="delivery", status="queued")
                if len(delays) >= 3:
                    row.update(status="sent")
                if len(delays) >= 6:
                    row.update(status="done", seq=1, report={"summary": "ready"})
                return row

        class Stop:
            def is_set(self):
                return len(delays) >= 8

            def wait(self, seconds):
                delays.append(seconds)
                return self.is_set()

        with closing(sc.open_store(":memory:")) as db:
            drafts.initialize(db)
            dispatch.initialize(db)
            binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["tasks"]})
            target = drafts.allow_local(db, binding, *current)
            item = drafts.record(db, peer, target, "1", current=current, now=0,
                                 body="draw", output="new.svg")
            cid = drafts.record(db, peer, target, "2", current=current, now=1,
                                confirm=item["preview"])["confirmation"]
            queue = Queue()
            dispatch.approve_local(db, peer, binding, current, cid, now=2, queue=queue)
            counts = serve(db, WorkChat(peer, binding), queue=queue, resolve=lambda *a: current,
                           submit=lambda payload: sent.append(payload) or "accepted", stop=Stop())
            self.assertEqual(counts, {"queued": 3, "sent": 3, "accepted": 1})
            self.assertEqual((len(keys), len(sent)), (1, 1))
            self.assertEqual(delays, [1, 2, 4, 5, 5, 5, 1, 2])

    def test_receipt_recovery_checks_sequence_and_current_permissions(self):
        current = ("p", "w", "draw", "instance")
        peer = sc.Peer("qq", "work", "owner", "private", True)

        class Queue:
            def enqueue(self, **packet):
                self.row = dict(key=packet["key"], target=current, delivery="delivery", status="done")

            def lookup(self, key):
                return self.row

        queue = Queue()
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "receipts.db"
            with closing(sc.open_store(path)) as db:
                drafts.initialize(db)
                dispatch.initialize(db)
                binding = sc.bind(db, peer, {"p": ["w"]}, queries={"p": ["tasks"]})
                target = drafts.allow_local(db, binding, *current)
                preview = drafts.record(db, peer, target, "1", current=current, now=0,
                                        body="draw", output="new.svg")
                receipt = drafts.record(db, peer, target, "2", current=current, now=1,
                                        confirm=preview["preview"])
                args = (peer, binding, current, receipt["confirmation"])
                dispatch.approve_local(db, *args, now=2, queue=queue)
                self.assertIsNone(dispatch.claim_receipt(db, *args))
            with closing(sc.open_store(path)) as db:
                class Stop:
                    delays = []

                    def is_set(self):
                        return len(self.delays) >= 6

                    def wait(self, delay):
                        self.delays.append(delay)
                        return self.is_set()

                stop = Stop()
                self.assertEqual(serve(db, WorkChat(peer, binding), queue=queue, stop=stop,
                                       resolve=lambda *a: current, submit=self.fail),
                                 {"waiting_receipt": 6})
                self.assertEqual(stop.delays, [1, 2, 4, 8, 15, 15])
                for stale in ("queued", "sent", "failed", "cancelled"):
                    queue.row.update(status=stale)
                    with self.assertRaises(ValueError):
                        dispatch.reconcile(db, *args, queue=queue)
                queue.row.update(status="done", seq=4, report={"summary": "private", "paths": ["secret"]})
                # Identity changes after lookup: retain the late receipt for
                # the original window, but never send it to the replacement.
                identities = iter([current, (*current[:3], "other")])
                self.assertEqual(tick(db, WorkChat(peer, binding), queue=queue, now=3,
                                      resolve=lambda *a: next(identities), submit=self.fail),
                                 {"identity_changed": 1})
                queue.row.update(seq=5)
                with self.assertRaises(ValueError):
                    dispatch.reconcile(db, *args, queue=queue)
                for stale in ("queued", "sent", "failed", "cancelled"):
                    queue.row = dict(key=queue.row["key"], target=current, delivery="delivery", status=stale)
                    with self.assertRaises(ValueError):
                        dispatch.reconcile(db, *args, queue=queue)
                self.assertEqual(db.execute("SELECT delivery,outcome FROM terminal_attempts").fetchall(),
                                 [("delivery", "done")])
            with closing(sc.open_store(path)) as db:
                self.assertEqual(dispatch.pending_receipts(db, *args[:3]), [args[-1]])
                self.assertEqual(dispatch.pending_receipts(db, peer, binding,
                                                           (*current[:3], "other")), [])
                sc.revoke_query(db, binding, "p", "tasks")
                with self.assertRaises(PermissionError):
                    dispatch.claim_receipt(db, *args)
                with self.assertRaises(PermissionError):
                    dispatch.pending_receipts(db, *args[:3])

    def test_revoked_batch_recovers_lost_cancel_and_isolates_bad_records(self):
        class Queue:
            def __init__(self):
                self.rows = {}
                self.calls = []

            def enqueue(self, *, key, target, **fields):
                self.rows[key] = dict(key=key, target=target, delivery=str(len(self.rows)),
                                      status="queued")
                raise TimeoutError

            def lookup(self, key):
                return self.rows[key]

            def cancel_queued(self, *, task, window):
                self.calls.append((task, window))
                if task == "2":
                    self.rows[keys[2]]["status"] = "cancelled"
                raise TimeoutError

        queue = Queue()
        current = ("p", "w", "draw", "original")
        peer = sc.Peer("qq", "work", "owner", "private", True)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batch.db"
            with closing(sc.open_store(path)) as db:
                drafts.initialize(db)
                dispatch.initialize(db)
                binding = sc.bind(db, peer, {"p": ["w"]})
                target = drafts.allow_local(db, binding, *current)
                for n in range(3):
                    preview = drafts.record(db, peer, target, f"d{n}", current=current,
                                            now=0, body="test", output="new.svg")
                    receipt = drafts.record(db, peer, target, f"c{n}", current=current,
                                            now=1, confirm=preview["preview"])
                    with self.assertRaises(TimeoutError):
                        dispatch.approve_local(db, peer, binding, current,
                                               receipt["confirmation"], now=2, queue=queue)
                keys = list(queue.rows)
                drafts.allow_local(db, binding, "p", "w", "draw", "replacement")
            with closing(sc.open_store(path)) as db:
                queue.rows[keys[0]] = []
                states = dispatch.sweep_revoked(db, queue=queue)
                self.assertEqual([states[k] for k in keys], ["unverified", "pending", "cancelled"])
                self.assertCountEqual(queue.calls, [("1", "w"), ("2", "w")])
                queue.rows[keys[0]] = dict(key=keys[0], target=current, delivery="0", status="sent")
                self.assertEqual(dispatch.cancellation_intent(db, keys[0], queue=queue), {"status": "sent"})
                # One sent task, one cancellation still unacknowledged. Neither
                # should keep an unattended worker spinning at one-second intervals.
                delays = []

                class Stop:
                    def is_set(self):
                        return len(delays) >= 5

                    def wait(self, seconds):
                        delays.append(seconds)
                        return self.is_set()

                counts = serve(db, WorkChat(peer, binding), queue=queue, resolve=self.fail,
                               submit=self.fail, stop=Stop())
                self.assertEqual(counts, {"revoked_sent": 5, "revoked_pending": 5})
                self.assertEqual(queue.calls[2:], [("1", "w")] * 5)
                self.assertEqual(delays, [1, 2, 4, 5, 5])
                calls_before_restart = len(queue.calls)
            with closing(sc.open_store(path)) as db:
                queue.rows[keys[0]]["status"] = "queued"
                queue.rows[keys[1]]["delivery"] = "changed"
                states = dispatch.sweep_revoked(db, queue=queue)
                self.assertEqual(states[keys[0]], "unverified")
                self.assertEqual(states[keys[1]], "unverified")
                self.assertEqual(len(queue.calls), calls_before_restart)
                # Another worker settles the same key while this lookup is in flight.
                queue.rows[keys[1]]["delivery"] = "1"

                def delayed_lookup(key):
                    if key == keys[1]:
                        stale = queue.rows[key].copy()
                        queue.rows[key]["status"] = "cancelled"
                        with closing(sc.open_store(path)) as other:
                            dispatch.cancellation_intent(other, key, queue=queue)
                        return stale
                    return queue.lookup(key)

                class SlowQueue:
                    lookup = staticmethod(delayed_lookup)
                    cancel_queued = self.fail

                self.assertEqual(dispatch.sweep_revoked(db, queue=SlowQueue())[keys[1]], "unverified")
                self.assertNotIn(keys[1], dispatch.revoked_keys(db))

    def test_lost_dispatch_ack_only_reconciles_after_restart(self):
        class Queue:
            packet = None
            status = None

            def enqueue(self, **packet):
                if self.packet is not None:
                    raise AssertionError("Duplicate enqueue")
                self.packet = packet
                raise TimeoutError("Lost acknowledgement")

            def lookup(self, key):
                return self.status

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "test.db"
            peer = sc.Peer("weixin", "work", "owner", "owner", True)
            current = ("p", "w", "draw", "new")
            queue = Queue()
            with closing(sc.open_store(path)) as db:
                drafts.initialize(db)
                dispatch.initialize(db)
                binding = sc.bind(db, peer, {"p": ["w"]})
                target = drafts.allow_local(db, binding, *current)
                preview = drafts.record(db, peer, target, "1", current=current, now=0,
                                        body="调图", output="new.svg")
                receipt = drafts.record(db, peer, target, "2", current=current, now=1,
                                        confirm=preview["preview"])
                args = (peer, binding, current, receipt["confirmation"])
                with self.assertRaises(PermissionError):
                    dispatch.reconcile(db, *args, queue=queue)
                with self.assertRaises(ValueError):
                    dispatch.approve_local(db, *args, now=600, queue=queue)
                with self.assertRaises(PermissionError):
                    dispatch.approve_local(db, peer, binding, (*current[:3], "other"),
                                           args[-1], now=2, queue=queue)
                with self.assertRaises(TimeoutError):
                    dispatch.approve_local(db, *args, now=2, queue=queue)
                # Simulate the previous ledger format after an unacknowledged enqueue.
                db.execute("DROP TABLE sent_attempts")
            with closing(sc.open_store(path)) as db:
                self.assertEqual(dispatch.approve_local(db, *args, now=601, queue=queue)["status"], "unknown")
                queue.status = dict(key=queue.packet["key"], target=current, delivery="a", status="queued")
                self.assertEqual(dispatch.reconcile(db, *args, queue=queue)["delivery"], "a")
                queue.status.update(status="sent")
                self.assertEqual(dispatch.reconcile(db, *args, queue=queue)["status"], "sent")
            with closing(sc.open_store(path)) as db:
                self.assertEqual(db.execute("PRAGMA foreign_key_check").fetchall(), [])
                queue.status.update(status="queued")
                with self.assertRaises(ValueError):
                    dispatch.reconcile(db, *args, queue=queue)
                queue.status.update(delivery="b")
                with self.assertRaises(ValueError):
                    dispatch.reconcile(db, *args, queue=queue)
                queue.status.update(delivery="a", status="done")
                self.assertEqual(dispatch.approve_local(db, *args, now=602, queue=queue)["status"], "done")
                key = queue.packet["key"]
                self.assertEqual(dispatch.revoked_keys(db), [])
                with self.assertRaises(PermissionError):
                    dispatch.cancellation_intent(db, key, queue=queue)
                sc.revoke(db, binding)
                self.assertEqual(dispatch.revoked_keys(db), [])
                queue.status.update(status="queued")
                self.assertEqual(dispatch.sweep_revoked(db, queue=queue), {})
                with self.assertRaises(ValueError):
                    dispatch.cancellation_intent(db, key, queue=queue)
                queue.status.update(status="done")
                self.assertEqual(dispatch.cancellation_intent(db, key, queue=queue), {"status": "done"})
                queue.status.update(delivery="other", status="queued")
                with self.assertRaises(ValueError):
                    dispatch.cancellation_intent(db, key, queue=queue)
                queue.status = None
                self.assertEqual(dispatch.cancellation_intent(db, key, queue=queue), {"status": "unknown"})
                with self.assertRaises(PermissionError):
                    dispatch.reconcile(db, *args, queue=queue)

    def test_replay_and_rebinding(self):
        for channel in ("qq", "weixin"):
            with self.subTest(channel=channel), tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / "preview.db"
                peer = sc.Peer(channel, "work", "owner", "private", True)
                current = ("p", "w", "Draw", "instance1")
                content = dict(body="补上单位 10 ms", output="new.svg")
                with closing(sc.open_store(path)) as db:
                    drafts.initialize(db)
                    binding = sc.bind(db, peer, {"p": ["w"]})
                    target = drafts.allow_local(db, binding, *current)
                    args = dict(current=current, now=10)
                    item = drafts.record(db, peer, target, "1", **args, **content)
                    self.assertIsNone(item["confirmation"])
                    self.assertEqual(item, drafts.record(db, peer, target, "1", **args, **content))
                    with self.assertRaises(ValueError):
                        drafts.record(db, peer, target, "1", **args, body="edit", output="new.svg")
                    args.update(confirm=item["preview"])
                    for field in ("account", "chat", "sender"):
                        with self.assertRaises(PermissionError):
                            drafts.record(db, replace(peer, **{field: "other"}), target, "2", **args)
                    with self.assertRaises(PermissionError):
                        drafts.record(db, peer, target, "2", **dict(args, current=(*current[:3], "new")))
                    with self.assertRaises(ValueError):
                        drafts.record(db, peer, target, "2", **dict(args, now=610))
                    result = drafts.record(db, peer, target, "2", **args)
                    self.assertTrue(result["confirmation"])
                with closing(sc.open_store(path)) as db:
                    for event in ("2", "3"):
                        self.assertEqual(result, drafts.record(db, peer, target, event, **args))
                    drafts.allow_local(db, binding, *current)
                    with self.assertRaises(PermissionError):
                        drafts.record(db, peer, target, "4", **args)
                    self.assertEqual(db.execute("SELECT count(*) FROM previews").fetchone(), (1,))


class Contract(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "work.sqlite"
        self.db = sc.open_store(self.path)
        self.addCleanup(self.db.close)
        self.peer = sc.Peer("qq", "work", "owner", "chat", True)
        self.binding = sc.bind(self.db, self.peer, {"p": ["w1"], "other": ["w2"]},
                               queries={"p": ["status", "tasks"], "other": ["status"]})
        self.event = dict(channel="qq", bindingId=self.binding, chatId="chat",
                          eventId="001", text="status p")
        self.snapshot = dict(windows=[
            dict(folder="same", secretary=False, alive=True, queued=1, sent=2, activity="Approval",
                 progress=dict(window="w1", task="private")),
            dict(folder="same", secretary=False, alive=True, queued=55, sent=33,
                 progress=dict(window="w2", handoff="secret"))])

    def receive(self):
        return sc.receive(self.db, self.peer, self.event, self.snapshot)

    def adapter(self, channel):
        peer = replace(self.peer, channel=channel, chat="owner")
        return WorkChat(peer, sc.bind(self.db, peer, {"p": ["w1"]}, queries={"p": ["status", "tasks"]}))

    def test_project_directory_is_opt_in_and_rechecked_before_reply(self):
        from secretary_demo import event
        with self.assertRaises(PermissionError):
            sc.receive(self.db, self.peer, self.event | {"text": "projects"}, {})
        for platform in ("qq", "weixin"):
            peer = replace(self.peer, channel=platform, chat="owner")
            binding = sc.bind(self.db, peer, {"A B": ["w1"], "hidden": ["w2"], "论文": ["w3"]},
                              listed=["A B", "论文"])
            chat = WorkChat(peer, binding)
            request = chat.ingest(self.db, event(platform, 1, "projects"), {})
            self.assertEqual(chat.pending(self.db, 1), [request])
            sc.revoke_query(self.db, binding, "A B", "status")
            self.assertEqual(chat.pending(self.db, 2), [])
            with self.assertRaises(PermissionError):
                chat.deliver(self.db, request, self.fail, now=2)
            fresh = chat.ingest(self.db, event(platform, 2, "projects"), {})
            sent = []
            chat.deliver(self.db, fresh, lambda payload: sent.append(payload) or "accepted", now=3)
            text = sent[0]["text"] if platform == "qq" else sent[0]["msg"]["item_list"][0]["text_item"]["text"]
            self.assertEqual(text, "Projects:\n论文")

    def test_private_query_replay_finishes_locked_result_without_dispatch_worker(self):
        drafts.initialize(self.db)
        self.db.execute("PRAGMA busy_timeout=0")
        for platform, event in [
            ("qq", dict(scope="c2c", senderId="owner", peerId="owner",
                        messageId="q1", text="status p")),
            ("weixin", dict(message_type=1, from_user_id="owner", message_id=12,
                            context_token="local", item_list=[dict(type=1, text_item=dict(text="status p"))])),
        ]:
            chat = self.adapter(platform)
            sent = []
            with closing(sc.open_store(self.path)) as writer:
                def accept(payload):
                    sent.append(payload)
                    writer.execute("BEGIN IMMEDIATE")
                    return "accepted"

                with self.assertRaisesRegex(sqlite3.OperationalError, "locked"):
                    receive_and_reply(self.db, chat, event, resolve=self.fail, submit=accept,
                                      snapshot=self.snapshot, now=1)
                writer.rollback()
            args = dict(resolve=self.fail, submit=self.fail, now=2)
            self.assertEqual(reply_pending(self.db, chat, **args), {"accepted": 1})
            request, counts = receive_and_reply(self.db, chat, event, snapshot=self.snapshot, **args)
            with closing(sqlite3.connect(self.path)) as reader:
                row = reader.execute("SELECT state,attempt FROM replies WHERE request=?", (request,)).fetchone()
                self.assertEqual(row, ("accepted", 1))
            self.assertEqual(counts, {})
            self.assertEqual(len(sent), 1)

    def test_process_exit_during_private_submission_never_replays(self):
        child = """
import os, sys
import secretary_channel as sc
from secretary_adapters import WorkChat

db = sc.open_store(sys.argv[1])
chat = WorkChat(sc.Peer('qq', 'work', 'owner', 'owner', True), sys.argv[2])
def submit(payload):
    print(payload['target']['msgId'], flush=True)
    os._exit(23)
chat.deliver(db, sys.argv[3], submit, now=1)
"""
        drafts.initialize(self.db)
        chat = self.adapter("qq")
        event = dict(scope="c2c", senderId="owner", peerId="owner", messageId="q2", text="status p")
        request = chat.ingest(self.db, event, self.snapshot)
        proc = subprocess.run([sys.executable, "-B", "-c", child, str(self.path), chat.binding, request],
                              cwd=Path(__file__).resolve().parent, capture_output=True, text=True, timeout=10)
        self.assertEqual(proc.returncode, 23, proc.stderr)
        self.assertEqual(proc.stdout.strip(), "q2")
        with closing(sc.open_store(self.path)) as db:
            self.assertEqual(sc.recover_after_worker_exit(db, channel="qq", account="work"), 1)
            fresh = WorkChat(chat.peer, chat.binding)
            replay, counts = receive_and_reply(db, fresh, event, snapshot=self.snapshot,
                                               resolve=self.fail, submit=self.fail, now=100)
            self.assertEqual((replay, counts), (request, {}))
            self.assertEqual(db.execute("SELECT state,attempt FROM replies WHERE request=?",
                                        (request,)).fetchone(), ("unknown", 1))

    def test_worker_replies_without_dispatching(self):
        class Once:
            def is_set(self):
                return False

            def wait(self, delay):
                return True

        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        doc = self.path.parent / "result.md"
        doc.write_bytes(b"private")
        self.snapshot["windows"][0]["progress"]["recent_incoming"] = [dict(mode="awo", status="done", id="task")]
        for platform in ("qq", "weixin"):
            peer = replace(self.peer, channel=platform, chat="owner")
            binding = sc.bind(self.db, peer, {"p": ["w1"]}, queries={"p": ["status", "tasks"]},
                              catalogs={"p": (doc.parent, [doc.name])})
            chat = WorkChat(peer, binding)
            current = ("p", "w1", "draw", "original")
            target = drafts.allow_local(self.db, binding, *current)
            sent = []

            def event(n, text):
                if platform == "qq":
                    return dict(scope="c2c", senderId="owner", peerId="owner", messageId=n, text=text)
                return dict(message_type=1, from_user_id="owner", message_id=n, context_token=str(n),
                            item_list=[dict(type=1, text_item=dict(text=text))])

            def poll(identity=current):
                return serve(self.db, chat, queue=object(), resolve=lambda *a: identity,
                             submit=lambda p: sent.append(p) or "accepted", stop=Once(), clock=lambda: 10)

            for n, command in enumerate(("status p", "tasks p", "files p"), 1):
                chat.ingest(self.db, event(n, command), self.snapshot)
                self.assertEqual(poll(), {"accepted": 1})
            self.assertIn("replied=1", str(sent[1]))
            self.assertIn("result.md", str(sent[2]))
            self.assertNotIn("private", str(sent))
            args = dict(target=target, current=current, now=5)
            draft = chat.preview(self.db, event(4, "draft\nnew.svg\n10 ms"), **args)
            self.assertEqual(poll((*current[:3], "different")), {"identity_changed": 1})
            self.assertEqual(poll(), {"accepted": 1})
            chat.preview(self.db, event(5, "confirm " + draft["preview"]), **args)
            self.assertEqual(poll(), {"accepted": 1})
            self.assertIn("No task dispatched", str(sent[-1]))
            self.assertEqual(poll(), {})
            self.assertEqual(len(sent), 5)
            self.assertEqual(self.db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (0,))

    def test_target_retirement_is_scoped_to_exact_grant(self):
        drafts.initialize(self.db)
        chat = self.adapter("qq")
        current = ("p", "w1", "Writer", "instance")
        old = drafts.allow_local(self.db, chat.binding, *current)
        target = drafts.allow_local(self.db, chat.binding, *current)
        self.assertEqual(drafts.revoke_local(self.db, chat.binding, old), 0)
        self.assertEqual(drafts.revoke_local(self.db, self.binding, target), 0)
        preview = drafts.record(self.db, chat.peer, target, "1", current=current, now=1,
                                body="report", output="report.md")
        self.assertEqual(drafts.revoke_local(self.db, chat.binding, target), 1)
        self.assertEqual(drafts.revoke_local(self.db, chat.binding, target), 0)
        self.assertEqual(chat.pending_previews(self.db, current=current, now=2), [])
        with self.assertRaises(PermissionError):
            drafts.record(self.db, chat.peer, target, "2", current=current, now=2,
                          confirm=preview["preview"])
        sc.authorize(self.db, chat.peer, chat.binding, "p", "tasks")

    def test_private_task_previews_use_platform_event_identity(self):
        drafts.initialize(self.db)
        for channel in ("qq", "weixin"):
            with self.subTest(channel=channel):
                chat = self.adapter(channel)
                current = ("p", "w1", "draw", "launch-1")
                target = drafts.allow_local(self.db, chat.binding, *current)
                args = dict(target=target, current=current, now=10)

                def raw(event, text):
                    if channel == "qq":
                        return dict(scope="c2c", senderId="owner", peerId="owner", messageId=event, text=text)
                    return dict(message_type=1, from_user_id="owner", message_id=event,
                                context_token="local-only", item_list=[dict(type=1, text_item=dict(text=text))])

                task = "draft\nfigure.svg\n标注 10 ms\n保持颜色"
                query = chat.ingest(self.db, raw(1, "status p"), self.snapshot)
                with self.assertRaises(ValueError):
                    chat.preview(self.db, raw(1, task), **args)
                with self.assertRaises(PermissionError):
                    chat.preview(self.db, raw(2, task) | dict(group_id="g", groupId="g"), **args)
                quoted = raw(2, task)
                if channel == "qq":
                    quoted["quote"] = {}
                else:
                    quoted["item_list"][0]["ref_msg"] = {}
                with self.assertRaises((PermissionError, ValueError)):
                    chat.preview(self.db, quoted, **args)
                self.assertEqual(chat.pending_previews(self.db, current=current, now=10), [])
                preview = chat.preview(self.db, raw(2, task), **args)
                self.assertEqual(preview["body"], "标注 10 ms\n保持颜色")
                self.assertEqual(preview["role"], "draw")
                with self.assertRaises(ValueError):
                    chat.ingest(self.db, raw(2, "status p"), self.snapshot)
                confirm = raw(3, "confirm " + preview["preview"])
                with self.assertRaises(PermissionError):
                    replace(chat, binding="old").preview(self.db, confirm, **args)
                result = chat.preview(self.db, confirm, **args)
                self.assertTrue(result["confirmation"])
                self.assertEqual(chat.preview(self.db, confirm, **args), result)
                self.assertEqual(chat.pending(self.db, 11), [query])
                if channel == "weixin":
                    self.assertIsNone(chat.deliver(self.db, query, self.fail, now=11))
                sc.revoke(self.db, chat.binding)
                with self.assertRaises(PermissionError):
                    chat.preview(self.db, confirm, **args)

    def test_cross_platform_draft_ids_after_reopen(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        confirmations = []
        current = ("p", "w1", "draw", "instance")
        routes = []
        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            target = drafts.allow_local(self.db, chat.binding, *current)
            raw = event(platform, 1, "draft\nreport.md\nWrite report")
            draft = chat.preview(self.db, raw, target=target, current=current, now=10)
            routes.append((chat.peer, chat.binding, target, draft["preview"]))
        self.db.close()
        with closing(sc.open_store(self.path)) as db:
            for i, (peer, binding, target, own) in enumerate(routes):
                chat = WorkChat(peer, binding)
                other = routes[1-i][3]
                with self.assertRaisesRegex(ValueError, "Unknown or expired preview"):
                    chat.preview(db, event(peer.channel, 2, "confirm " + other),
                                 target=target, current=current, now=11)
                raw = event(peer.channel, 3, "confirm " + own)
                first = chat.preview(db, raw, target=target, current=current, now=12)
                self.assertTrue(first["confirmation"])
                replay = WorkChat(peer, binding).preview(db, raw, target=target, current=current, now=13)
                self.assertEqual(first["confirmation"], replay["confirmation"])
                confirmations.append(first["confirmation"])

        from threading import Barrier
        packets = []

        class Queue:
            def enqueue(self, **packet):
                packets.append(packet)

            def lookup(self, key):
                return None  # No acknowledgement; never infer that a retry is safe.

        for i, (peer, binding, _, _) in enumerate(routes):
            with closing(sc.open_store(self.path)) as db:
                with self.assertRaises(PermissionError):
                    dispatch.approve_local(db, peer, binding, current, confirmations[1-i],
                                           now=14, queue=Queue())
            args = peer, binding, current, confirmations[i]
            barrier = Barrier(2, timeout=10)

            def approve():
                with closing(sc.open_store(self.path)) as db:
                    barrier.wait()
                    return dispatch.approve_local(db, *args, now=15, queue=Queue())

            with ThreadPoolExecutor(max_workers=2) as pool:
                results = [pool.submit(approve) for _ in range(2)]
                first, second = (result.result() for result in results)
            self.assertEqual(first, second)
            self.assertEqual(first["status"], "unknown")
            with closing(sc.open_store(self.path)) as db:
                self.assertEqual(dispatch.approve_local(db, *args, now=16, queue=Queue()), first)
            self.assertEqual(len(packets), i + 1)
            self.assertEqual(packets[i]["key"], first["key"])
        self.assertNotEqual(packets[0]["key"], packets[1]["key"])

    def test_local_decisions_are_mutually_exclusive_across_connections(self):
        from threading import Barrier
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "Writer", "instance")
        packets = []

        class Queue:
            def enqueue(self, **packet):
                packets.append(packet)

            def lookup(self, key):
                return None

        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            target = drafts.allow_local(self.db, chat.binding, *current)
            draft = drafts.record(self.db, chat.peer, target, "1", current=current,
                                  now=1, body="report", output="out.md")
            cid = drafts.record(self.db, chat.peer, target, "2", current=current,
                                now=2, confirm=draft["preview"])["confirmation"]
            args = chat.peer, chat.binding, current, cid
            barrier = Barrier(2, timeout=10)
            packets.clear()

            def decide(approve):
                with closing(sc.open_store(self.path)) as db:
                    barrier.wait()
                    try:
                        if approve:
                            dispatch.approve_local(db, *args, now=3, queue=Queue())
                        else:
                            dispatch.reject_local(db, *args, now=3, reason="decline")
                    except ValueError as exc:
                        self.assertIn("rejected" if approve else "approved", str(exc))
                        return False
                    return True

            with ThreadPoolExecutor(max_workers=2) as pool:
                approved, rejected = pool.map(decide, [True, False])
            self.assertNotEqual(approved, rejected)
            self.assertEqual(len(packets), int(approved))
            with closing(sc.open_store(self.path)) as db:
                counts = db.execute("""SELECT
                    (SELECT count(*) FROM direct_attempts WHERE confirmation=?),
                    (SELECT count(*) FROM local_rejections WHERE confirmation=?)""",
                                    (cid, cid)).fetchone()
                self.assertEqual(counts, (approved, rejected))
                self.assertFalse(dispatch.pending_local(db, *args[:3], now=4))

    def test_local_rejection_survives_reopen_and_blocks_approval(self):
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "Writer", "instance")
        for chat in (self.adapter("qq"), self.adapter("weixin")):
            target = drafts.allow_local(self.db, chat.binding, *current)
            draft = drafts.record(self.db, chat.peer, target, "draft",
                                  current=current, now=1, body="do not send", output="bad.md")
            def confirm(db):
                return drafts.record(db, chat.peer, target, "confirm", current=current,
                                     now=2, confirm=draft["preview"])["confirmation"]
            cid = confirm(self.db)
            args = (chat.peer, chat.binding, current, cid)
            dispatch.reject_local(self.db, *args, now=3, reason="Needs review")
            with closing(sc.open_store(self.path)) as db:
                self.assertEqual(confirm(db), cid)
                self.assertFalse(dispatch.pending_local(db, *args[:3], now=4))
                self.assertFalse(chat.pending_previews(db, current=current, now=4))
                with self.assertRaisesRegex(ValueError, "rejected"):
                    dispatch.approve_local(db, *args, now=4, queue=object())
                with self.assertRaisesRegex(ValueError, "rejected"):
                    dispatch.reject_local(db, *args, now=4, reason="again")
        self.assertEqual(self.db.execute("SELECT reason FROM local_rejections").fetchall(),
                         [("Needs review",)] * 2)
        self.assertEqual(self.db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (0,))

    def test_pending_local_only_shows_current_unapproved_confirmations(self):
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "Writer", "instance")
        chats = [self.adapter(name) for name in ("qq", "weixin")]
        for chat in chats:
            target = drafts.allow_local(self.db, chat.binding, *current)
            for i in range(3):
                draft = drafts.record(self.db, chat.peer, target, f"d{i}", current=current,
                                      now=i, body=chat.peer.channel, output=f"{i}.md")
                if i < 2:
                    drafts.record(self.db, chat.peer, target, f"c{i}", current=current,
                                  now=3, confirm=draft["preview"])
        with closing(sc.open_store(self.path)) as db:
            for chat in chats:
                def read(now, identity=current):
                    return dispatch.pending_local(db, chat.peer, chat.binding, identity, now=now)
                self.assertEqual([r["output"] for r in read(4)], ["0.md", "1.md"])
                self.assertFalse(read(4, (*current[:3], "restarted")))
                self.assertEqual([r["body"] for r in read(600)], [chat.peer.channel])
                self.assertFalse(read(601))
            self.assertEqual(db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (0,))

    def test_expired_draft_replay_after_cursor_loss(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "draw", "instance")
        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            target = drafts.allow_local(self.db, chat.binding, *current)
            args = dict(target=target, current=current)
            raw = event(platform, 1, "draft\nfigure.svg\nDraw")
            original = chat.preview(self.db, raw, now=1, **args)
            with closing(sc.open_store(self.path)) as db:
                restored = WorkChat(chat.peer, chat.binding)
                self.assertEqual(restored.preview(db, raw, now=601, **args), original)
                self.assertFalse(restored.pending_previews(db, current=current, now=601))
                if platform == "weixin":
                    self.assertFalse(restored.has_reply_context(db, preview=True))
                with self.assertRaisesRegex(ValueError, "payload changed"):
                    restored.preview(db, event(platform, 1, "draft\nfigure.svg\nEdit"), now=601, **args)
                with self.assertRaisesRegex(ValueError, "expired"):
                    restored.preview(db, event(platform, 2, "confirm " + original["preview"]),
                                     now=601, **args)
                self.assertEqual(db.execute("SELECT count(*) FROM previews WHERE target=?",
                                            (target,)).fetchone(), (1,))

    def test_delayed_confirmation_reports_expiry_after_restart(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "draw", "instance")
        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            target = drafts.allow_local(self.db, chat.binding, *current)
            args = dict(target=target, current=current)
            item = chat.preview(self.db, event(platform, 1, "draft\nfigure.svg\nDraw"), now=1, **args)
            command = "confirm " + item["preview"]
            confirmed = chat.preview(self.db, event(platform, 2, command), now=2, **args)
            request, = chat.pending_previews(self.db, current=current, now=3)
            self.assertEqual(chat.deliver(self.db, request, lambda _: "not_submitted",
                                          now=599, current=current), "not_submitted")
            with closing(sc.open_store(self.path)) as db:
                restored = WorkChat(chat.peer, chat.binding)
                restored.preview(db, event(platform, 3, command), now=601, **args)
                self.assertFalse(dispatch.pending_local(db, chat.peer, chat.binding, current, now=601))
                sent = []
                restored.deliver(db, request, lambda payload: sent.append(payload) or "accepted",
                                 now=601, current=current)
                self.assertIn("expired", str(sent))
                self.assertNotIn(confirmed["confirmation"], str(sent))
                self.assertFalse(restored.pending_previews(db, current=current, now=602))
                with self.assertRaisesRegex(ValueError, "Expired"):
                    dispatch.approve_local(db, chat.peer, chat.binding, current, confirmed["confirmation"],
                                           now=601, queue=None)

    def test_local_approval_during_confirmation_send_blocks_stale_retry(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "draw", "instance")
        for platform in ("qq", "weixin"):
            with self.subTest(platform=platform):
                chat = self.adapter(platform)
                target = drafts.allow_local(self.db, chat.binding, *current)

                def receive(n, text):
                    return chat.preview(self.db, event(platform, n, text),
                                        target=target, current=current, now=n)

                draft = receive(1, "draft\nfigure.svg\nDraw")
                cid = receive(2, "confirm " + draft["preview"])["confirmation"]
                request, = chat.pending_previews(self.db, current=current, now=3)
                packets = []

                class Queue:
                    def enqueue(self, **packet):
                        packets.append(packet)

                    def lookup(self, key):
                        return None

                def submit(_):
                    with closing(sc.open_store(self.path)) as owner:
                        dispatch.approve_local(owner, chat.peer, chat.binding, current,
                                               cid, now=4, queue=Queue())
                    return "not_submitted"

                self.assertEqual(chat.deliver(self.db, request, submit, current=current, now=3),
                                 "not_submitted")
                self.assertEqual(len(packets), 1)
                with closing(sc.open_store(self.path)) as reopened:
                    with self.assertRaisesRegex(ValueError, "already approved"):
                        dispatch.reject_local(reopened, chat.peer, chat.binding, current, cid,
                                              now=9, reason="too late")
                    self.assertFalse(dispatch.pending_local(reopened, chat.peer, chat.binding,
                                                            current, now=9))
                    restored = WorkChat(chat.peer, chat.binding)
                    self.assertFalse(restored.pending_previews(reopened, current=current, now=9))
                    self.assertIsNone(restored.deliver(reopened, request, self.fail,
                                                       current=current, now=9))

    def test_unresolved_previews_survive_reopen_without_exposing_content(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        current = ("p", "w1", "draw", "instance")
        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            target = drafts.allow_local(self.db, chat.binding, *current)
            expected = []
            command = "draft\nprivate.svg\nprivate instructions"
            for n, kind in enumerate(("draft", "confirm"), 1):
                item = chat.preview(self.db, event(platform, n, command),
                                    target=target, current=current, now=10)
                request, = chat.pending_previews(self.db, current=current, now=11)
                chat.deliver(self.db, request, lambda payload: "uncertain", now=11, current=current)
                expected.append((request, kind, "unknown", 1))
                if kind == "draft":
                    command = "confirm " + item["preview"]
            with closing(sc.open_store(self.path)) as db:
                fresh = WorkChat(chat.peer, chat.binding)
                self.assertEqual(fresh.unresolved_replies(db), expected)
                self.assertEqual(fresh.pending_previews(db, current=current, now=30), [])

    def test_preview_reply_round_trip(self):
        drafts.initialize(self.db)
        for channel in ("qq", "weixin"):
            with self.subTest(channel=channel):
                chat = self.adapter(channel)
                current = ("p", "w1", "draw", "instance")
                target = drafts.allow_local(self.db, chat.binding, *current)
                sent = []

                def receive(event, text):
                    if channel == "qq":
                        raw = dict(scope="c2c", senderId="owner", peerId="owner", messageId=event, text=text)
                    else:
                        raw = dict(message_type=1, from_user_id="owner", message_id=event,
                                   context_token=f"context-{event}",
                                   item_list=[dict(type=1, text_item=dict(text=text))])
                    return chat.preview(self.db, raw, target=target, current=current, now=10)

                def submit(payload):
                    if channel == "qq":
                        self.assertEqual(payload["target"]["targetId"], "owner")
                        sent.append(payload["text"])
                    else:
                        msg = payload["msg"]
                        self.assertEqual(msg["context_token"], "context-1" if not sent else "context-3")
                        sent.append(msg["item_list"][0]["text_item"]["text"])
                    return "accepted"

                task = "draft\nfigure.svg\n单位 10 ms\n保持颜色"
                item = receive(1, task)
                pending = lambda: chat.pending_previews(self.db, current=current, now=11)
                request, = pending()
                self.assertIsNone(chat.deliver(self.db, request, self.fail, now=610, current=current))
                self.assertIsNone(chat.deliver(self.db, request, self.fail, now=11,
                                               current=(*current[:3], "other")))
                self.assertEqual(chat.deliver(self.db, request, submit, now=11, current=current), "accepted")
                self.assertIn("p / draw [w1]", sent[0])
                self.assertIn("figure.svg", sent[0])
                self.assertIn("单位 10 ms\n保持颜色", sent[0])
                command = "confirm " + item["preview"]
                self.assertTrue(sent[0].endswith(command))
                result = receive(2, command)
                stale = chat
                chat = WorkChat(chat.peer, chat.binding)
                self.assertEqual(receive(3, command), result)
                self.assertEqual(receive(1, task)["confirmation"], result["confirmation"])
                confirmation, = pending()
                if channel == "weixin":
                    self.assertIsNone(stale.deliver(self.db, confirmation, self.fail, now=11, current=current))
                self.assertEqual(chat.deliver(self.db, confirmation, submit, now=12, current=current), "accepted")
                self.assertIn(result["confirmation"], sent[1])
                self.assertIn("No task dispatched", sent[1])
                self.assertFalse(pending())
                receive(4, task)
                expired, = pending()
                sc.revoke(self.db, chat.binding)
                self.assertFalse(pending())
                self.assertIsNone(chat.deliver(self.db, expired, self.fail, now=13, current=current))

    def test_encoding_failure_before_submission_survives_restart(self):
        chat = self.adapter("qq")
        raw = dict(scope="c2c", senderId="owner", peerId="owner", messageId="42", text="tasks p")
        self.snapshot["windows"][0]["progress"]["recent_incoming"] = []
        request = chat.ingest(self.db, raw, self.snapshot)
        with patch.object(QQ, "encode", side_effect=ValueError("invalid payload")):
            with self.assertRaisesRegex(ValueError, "invalid payload"):
                chat.deliver(self.db, request, self.fail, now=0)
        with closing(sc.open_store(self.path)) as db:
            resumed = WorkChat(chat.peer, chat.binding)
            self.assertEqual(resumed.pending(db, 1), [])
            self.assertEqual(resumed.pending(db, 2), [request])
            sent = []
            resumed.deliver(db, request, lambda p: sent.append(p) or "accepted", now=2)
            self.assertEqual(sent[0]["target"]["msgId"], "42")
            self.assertIsNone(resumed.deliver(db, request, self.fail, now=3))

    def test_four_work_accounts_share_event_number_without_sharing_routes(self):
        from secretary_demo import event
        routes = []
        for platform in ("qq", "weixin"):
            for account, window in (("first", "w1"), ("second", "w2")):
                peer = sc.Peer(platform, account, "owner", "owner", True)
                binding = sc.bind(self.db, peer, {"p": [window]}, queries={"p": ["status"]})
                sent = []
                endpoint = WorkEndpoint(WorkChat(peer, binding),
                                        lambda payload, out=sent: out.append(payload) or "accepted")
                raw = event(platform, "001", "status p")
                if platform == "weixin":
                    raw["context_token"] = "context-" + account
                routes.append((endpoint, raw, sent))
        requests = set()
        for endpoint, raw, sent in routes:
            peer = endpoint.chat.peer
            for other, _, _ in routes:
                if other is not endpoint:
                    with self.assertRaises(PermissionError):
                        other.receive(self.db, peer, raw, resolve=self.fail, now=1, snapshot=self.snapshot)
            request, counts = endpoint.receive(self.db, peer, raw, resolve=self.fail,
                                               now=1, snapshot=self.snapshot)
            self.assertEqual(counts, {"accepted": 1})
            requests.add(request)
        self.assertEqual(len(requests), 4)
        with closing(sc.open_store(self.path)) as db:
            for endpoint, raw, sent in reversed(routes):
                peer = endpoint.chat.peer
                reopened = WorkEndpoint(WorkChat(peer, endpoint.chat.binding), endpoint.submit)
                self.assertEqual(reopened.poll(db, queue=None, resolve=self.fail, clock=lambda: 2), {})
                reopened.receive(db, peer, raw, resolve=self.fail, now=2, snapshot=self.snapshot)
                self.assertEqual(len(sent), 1)
                if peer.channel == "qq":
                    text = sent[0]["text"]
                    self.assertEqual(sent[0]["target"]["msgId"], "001")
                else:
                    msg = sent[0]["msg"]
                    self.assertEqual(msg["context_token"], "context-" + peer.account)
                    text = msg["item_list"][0]["text_item"]["text"]
                self.assertIn("queued=1 " if peer.account == "first" else "queued=55 ", text)

    def test_qq_original_private_route(self):
        chat = self.adapter("qq")
        raw = dict(scope="c2c", senderId="owner", peerId="owner", messageId="001", text="status p")
        for bad in [dict(scope="group"), dict(senderId="stranger"), dict(peerId="other"),
                    dict(quote="status p"), dict(quote={}), dict(forward=[]),
                    dict(groupId=0), dict(messageId=1.0)]:
            with self.assertRaises((PermissionError, ValueError)):
                chat.ingest(self.db, raw | bad, self.snapshot)
        request = chat.ingest(self.db, raw, self.snapshot)
        self.assertEqual(chat.ingest(self.db, raw, self.snapshot), request)
        self.assertEqual(chat.pending(self.db, 1), [request])
        with self.assertRaises(PermissionError):
            self.adapter("weixin").deliver(self.db, request, self.fail, now=1)
        sent = []
        chat.deliver(self.db, request, lambda p: sent.append(p) or "accepted", now=2)
        self.assertEqual(sent, [dict(target=dict(scope="c2c", targetId="owner", msgId="001"),
                                     text="p: live=1/1 queued=1 sent=2 approval=1")])
        self.assertEqual(chat.pending(self.db, 3), [])

    def test_weixin_context_expiry_and_unknown_delivery(self):
        chat = self.adapter("weixin")
        raw = dict(message_type=1, from_user_id="owner", message_id=9999999999999999999,
                   context_token="mock-context", item_list=[dict(type=1, text_item=dict(text="status p"))])
        for bad in [dict(group_id="group"), dict(to_user_id="fun"), dict(message_type=True),
                    dict(group_id=False), dict(item_list=[raw["item_list"][0] | {"ref_msg": {}}]),
                    dict(context_token=""), dict(item_list=raw["item_list"] * 2)]:
            with self.assertRaises((PermissionError, ValueError)):
                chat.ingest(self.db, raw | bad, self.snapshot)
        request = chat.ingest(self.db, raw, self.snapshot)
        self.assertEqual(self.db.execute("SELECT event FROM inbox").fetchone(), (str(raw["message_id"]),))
        self.assertNotIn("mock-context", repr(chat))
        self.assertNotIn("mock-context", "".join(self.db.iterdump()))
        chat.deliver(self.db, request, lambda _: "not_submitted", now=1)
        with closing(sc.open_store(self.path)) as db:
            chat = WorkChat(chat.peer, chat.binding)
            self.assertEqual(chat.pending(db, 3), [request])
            self.assertEqual(chat.ingest(db, raw, self.snapshot), request)
            self.assertIsNone(chat.deliver(db, request, self.fail, now=3))
            second = chat.ingest(db, raw | dict(message_id="next", context_token="fresh"), self.snapshot)
            self.assertEqual(chat.ingest(db, raw, self.snapshot), request)

            def timeout(payload):
                self.assertEqual(payload["msg"]["context_token"], "fresh")
                self.assertEqual(payload["msg"]["to_user_id"], "owner")
                raise TimeoutError()
            with self.assertRaises(TimeoutError):
                chat.deliver(db, request, timeout, now=4)
            self.assertEqual(chat.pending(db, 5), [second])
            chat.expire()
            self.assertIsNone(chat.deliver(db, second, self.fail, now=6))
            sc.revoke(db, chat.binding)
            self.assertEqual(chat.pending(db, 7), [])
            with self.assertRaises(PermissionError):
                chat.deliver(db, second, self.fail, now=8)

    def test_weixin_waiting_backlog_does_not_contend_with_other_writer(self):
        drafts.initialize(self.db)
        self.db.execute("PRAGMA busy_timeout=0")
        chat = self.adapter("weixin")
        current = ("p", "w1", "draw", "original")
        target = drafts.allow_local(self.db, chat.binding, *current)

        def event(n, text):
            return dict(message_type=1, from_user_id="owner", message_id=n,
                        context_token=f"local-{n}", item_list=[dict(type=1, text_item=dict(text=text))])

        chat.ingest(self.db, event(1, "status p"), self.snapshot)
        chat.preview(self.db, event(2, "draft\nnew.md\nreview"), target=target, current=current, now=1)
        restarted = WorkChat(chat.peer, chat.binding)
        restarted.ingest(self.db, event(3, "status p"), self.snapshot)
        with closing(sqlite3.connect(self.path)) as writer:
            writer.execute("BEGIN IMMEDIATE")
            for worker in (chat, WorkChat(chat.peer, chat.binding)):
                counts = reply_pending(self.db, worker, resolve=lambda *_: current,
                                       submit=lambda _: self.fail("Stale context"), now=2)
                self.assertEqual(counts, {"waiting_query_context": 2, "waiting_preview_context": 1})
        self.assertEqual(self.db.execute("SELECT sum(attempt) FROM replies").fetchone(), (0,))
        counts = reply_pending(self.db, restarted, resolve=lambda *_: current,
                               submit=lambda _: "accepted", now=3)
        self.assertEqual(counts, {"accepted": 2, "waiting_preview_context": 1})

    def test_weixin_mixed_backlog_after_restart(self):
        drafts.initialize(self.db)
        dispatch.initialize(self.db)
        current = ("p", "w1", "draw", "original")
        old = self.adapter("weixin")
        target = drafts.allow_local(self.db, old.binding, *current)

        def event(n, preview):
            text = "draft\nresult.md\nreview" if preview else "status p"
            return dict(message_type=1, from_user_id="owner", message_id=n,
                        context_token=f"mixed-{n}", item_list=[dict(type=1, text_item=dict(text=text))])

        sent = []

        def process(chat, n, preview):
            kwargs = dict(target=target) if preview else dict(snapshot=self.snapshot)
            return receive_and_reply(self.db, chat, event(n, preview), resolve=lambda *a: current,
                                     submit=lambda p: sent.append(p["msg"]) or "accepted",
                                     now=10, **kwargs)[1]

        for n, first in [(1, True), (4, False)]:
            if first:
                old.preview(self.db, event(n, first), target=target, current=current, now=n)
            else:
                old.ingest(self.db, event(n, first), self.snapshot)
            resumed = WorkChat(old.peer, old.binding)
            waiting = "waiting_preview_context" if first else "waiting_query_context"
            self.assertEqual(process(resumed, n + 1, not first), {"accepted": 1, waiting: 1})
            self.assertEqual(process(old, n, first), {waiting: 1})
            self.assertEqual(process(resumed, n + 2, first), {"accepted": 2})
            self.assertEqual([p["context_token"] for p in sent[-3:]],
                             [f"mixed-{n + 1}", f"mixed-{n + 2}", f"mixed-{n + 2}"])
            self.assertEqual(process(resumed, n, first), {})
            old = resumed
        for n in range(7, 11):
            self.assertEqual(process(old, n, n % 2 == 0), {"accepted": 1})
        self.assertEqual(len({p["client_id"] for p in sent}), 10)
        self.assertEqual(self.db.execute("SELECT count(*) FROM direct_attempts").fetchone(), (0,))
        self.assertNotIn("mixed-", "".join(self.db.iterdump()))

    def test_weixin_old_instance_cannot_claim_after_new_context(self):
        old = self.adapter("weixin")
        current = WorkChat(old.peer, old.binding)
        raw = dict(message_type=1, from_user_id="owner", message_id="a",
                   context_token="old-token", item_list=[dict(type=1, text_item=dict(text="status p"))])
        first = old.ingest(self.db, raw, self.snapshot)
        with closing(sc.open_store(self.path)) as db:
            second = current.ingest(db, raw | dict(message_id="b", context_token="new-token"),
                                    self.snapshot)
            self.assertEqual(old.ingest(self.db, raw, self.snapshot), first)
            for request in (first, second):
                self.assertIsNone(old.deliver(self.db, request, self.fail, now=1))
            self.assertEqual(db.execute("SELECT sum(attempt) FROM replies").fetchone(), (0,))
            sent = []
            for request in (first, second):
                current.deliver(db, request, lambda p: sent.append(p) or "accepted", now=2)
            self.assertEqual([p["msg"]["context_token"] for p in sent], ["new-token"] * 2)
            self.assertNotIn("-token", "".join(db.iterdump()))

    def test_concurrent_replay_and_single_claim(self):
        def run(request):
            with closing(sc.open_store(self.path)) as db:
                if request:
                    return sc.claim(db, self.peer, request, now=0, context_valid=True)
                return sc.receive(db, self.peer, self.event, self.snapshot)

        with ThreadPoolExecutor(4) as pool:
            ids = list(pool.map(run, [None] * 8))
            self.assertEqual(len(set(ids)), 1)
            replies = list(filter(None, pool.map(run, ids)))
        self.assertEqual(len(replies), 1)
        self.assertEqual(replies[0]["text"], "p: live=1/1 queued=1 sent=2 approval=1")
        self.assertEqual(self.receive(), ids[0])
        self.event["text"] = "status other"
        with self.assertRaises(ValueError):
            self.receive()

    def test_catalog_requires_separate_local_registration(self):
        self.event["text"] = "files p"
        with self.assertRaises(PermissionError):
            self.receive()
        root = self.path.parent / "output"
        root.mkdir()
        doc = root / "Fig 5.svg"
        doc.write_bytes(b"private")
        for bad in ("../outside.md", "D:/x.md", "runtime/foo.md", ".env",
                    "foo.md:stream.md", "x\\y.md", "result.sqlite", "bad\nfile.md",
                    "CON.md", "Credentials.md", "tokens.backup.md"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                sc.file_metadata(root, bad)
        linked = root / "linked.md"
        linked.hardlink_to(doc)
        with self.assertRaises(ValueError):
            sc.file_metadata(root, linked.name)
        linked.unlink()
        for platform in ("qq", "weixin"):
            peer = replace(self.peer, channel=platform, chat="owner")
            binding = sc.bind(self.db, peer, {"p": ["w1"]}, catalogs={"p": (root, [doc.name])})
            chat = WorkChat(peer, binding)
            raw = (dict(scope="c2c", senderId="owner", peerId="owner", messageId="1", text="files p")
                   if platform == "qq" else dict(message_type=1, from_user_id="owner", message_id="1",
                   context_token="mock", item_list=[dict(type=1, text_item=dict(text="files p"))]))
            request = chat.ingest(self.db, raw, self.snapshot)
            sent = []
            chat.deliver(self.db, request, lambda p: sent.append(p) or "not_submitted", now=0)
            payload = json.dumps(sent)
            self.assertIn("Fig 5.svg | 7 B", payload)
            self.assertNotIn("private", payload)
            self.assertNotIn(root.parent.name, payload)
            sc.revoke(self.db, binding)
            with self.assertRaises(PermissionError):
                chat.deliver(self.db, request, self.fail, now=4)

    def test_activity_is_filtered_and_independent_of_delivery(self):
        rows = [dict(secretary=False, alive=i != 4, activity=label, queued=0, sent=int(i == 1),
                     progress=dict(window=str(i))) for i, label in enumerate(
                         ["Working", "Idle", "Needs input", "private text", "Approval", "Error"])]
        peer = replace(self.peer, account="team")
        binding = sc.bind(self.db, peer, {"p": ["0", "1", "2", "3", "4"]})
        event = dict(self.event, bindingId=binding)
        request = sc.receive(self.db, peer, event, dict(windows=rows))
        rows[0]["activity"] = "Error"
        self.assertEqual(sc.receive(self.db, peer, event, dict(windows=rows)), request)
        reply = sc.claim(self.db, peer, request, now=0, context_valid=True)
        self.assertEqual(reply["text"], "p: live=4/5 queued=0 sent=1 working=1 needs_input=1 idle=1 unknown=1")

    def test_task_identity_dedup_and_conflicts(self):
        task = dict(id="private", mode="awo", status="done")
        row = dict(progress=dict(window="w1", recent_incoming=[task, task.copy()]))
        text = sc.recent_tasks("p", [row])
        self.assertIn("replied=1", text)
        self.assertNotIn("private", text)
        with self.assertRaises(ValueError):
            sc.recent_tasks("p", [row, row])
        for change in (dict(status="sent"), dict(mode="legacy"), dict(id=None)):
            row["progress"]["recent_incoming"][1] = dict(task, **change)
            with self.assertRaises(ValueError):
                sc.recent_tasks("p", [row])

    def test_workbench_task_counts_without_certifying_review(self):
        task = dict(mode="task", status="done", id="direct")
        row = dict(secretary=False, role="draw", progress=dict(window="w", recent_incoming=[
            task, task.copy(), dict(mode="task", status="sent", id="other"),
            dict(mode="notice", status="done"), dict(mode="message", status="queued")]))
        reviews = {("w", "direct"): {"review": "accepted"}}
        report = progress_report(dict(windows=[row], reviews=reviews))
        self.assertEqual([(r["status"], r["review"]) for r in report],
                         [("replied", "unknown"), ("sent", "unknown")])
        self.assertIn("queued=0 sent=1 replied=1", sc.recent_tasks("p", [row]))
        self.assertIn("pending_review=0 repair=0 accepted=0 unknown=0", sc.recent_reviews("p", [row], reviews))

    def test_task_counts_filter_messages_and_freeze_on_replay(self):
        self.event["text"] = "tasks p"
        with self.assertRaises(ValueError):
            self.receive()
        progress = self.snapshot["windows"][0]["progress"]
        progress["recent_incoming"] = [
            dict(mode="legacy", status="done", id="private"),
            dict(mode="awo", status="failed", reason="secret", id="second"),
            dict(mode="notice", status="done"),
            dict(mode="message", status="queued"),
            dict(mode="awo", status="private status", id="third")]
        request = self.receive()
        progress["recent_incoming"].clear()
        self.assertEqual(request, self.receive())
        reply = sc.claim(self.db, self.peer, request, now=0, context_valid=True)
        self.assertEqual(reply["text"], "p: tasks in last 5 incoming/window: "
                         "queued=0 sent=0 replied=1 failed=1 cancelled=0 other=1 review=unknown")

    def test_query_permissions_survive_reopen_and_filter_pending(self):
        self.snapshot["windows"][0]["progress"]["recent_incoming"] = []
        chat = WorkChat(self.peer, self.binding)
        status = self.receive()
        self.event.update(eventId="2", text="tasks p")
        task = self.receive()
        with self.assertRaises(PermissionError):
            sc.receive(self.db, self.peer, dict(self.event, text="tasks other"), self.snapshot)
        with closing(sc.open_store(self.path)) as db:
            self.assertEqual(chat.pending(db, 0), [status, task])
            self.assertEqual(sc.revoke_query(db, self.binding, "p", "tasks"), 1)
        self.assertEqual(chat.pending(self.db, 1), [status])
        with self.assertRaises(PermissionError):
            self.receive()
        with self.assertRaises(PermissionError):
            chat.deliver(self.db, task, self.fail, now=1)
        self.assertEqual(chat.deliver(self.db, status, lambda _: "accepted", now=1), "accepted")

    def test_review_permission_upgrade_and_revoke(self):
        with self.db:
            self.db.execute("ALTER TABLE query_permissions RENAME TO saved")
            self.db.execute("""CREATE TABLE query_permissions (
                binding TEXT REFERENCES bindings, project TEXT NOT NULL,
                action TEXT NOT NULL CHECK(action IN ('status','tasks','files','alerts')),
                PRIMARY KEY(binding,project,action))""")
            self.db.execute("INSERT INTO query_permissions SELECT * FROM saved")
            self.db.execute("DROP TABLE saved")
        event = dict(self.event, text="reviews p")
        with closing(sc.open_store(self.path)) as db:
            with self.assertRaises(PermissionError):
                sc.receive(db, self.peer, event, self.snapshot)
            sc.revoke(db, self.binding)
            binding = sc.bind(db, self.peer, {"p": ["w1"]}, queries={"p": ["reviews"]})
            event["bindingId"] = binding
            progress = self.snapshot["windows"][0]["progress"]
            progress["recent_incoming"] = [dict(id=i, mode="awo", status="done", review="accepted")
                                           for i in ("a", "b", "c", "a")]
            self.snapshot["reviews"] = {("w1", "a"): {"review": "repair"},
                                        ("w1", "b"): {"review": "accepted"},
                                        ("other", "c"): {"review": "accepted"}}
            request = sc.receive(db, self.peer, event, self.snapshot)
            body, = db.execute("SELECT body FROM replies WHERE request=?", (request,)).fetchone()
            self.assertEqual(body, "p: AWO rounds in last 5 incoming/window: "
                             "pending_review=0 repair=1 accepted=1 unknown=1")
            sc.revoke_query(db, binding, "p", "reviews")
            with self.assertRaises(PermissionError):
                WorkChat(self.peer, binding).deliver(db, request, self.fail, now=5)

    def test_alert_permission_upgrade_filters_windows_and_rechecks_grant(self):
        with self.db:
            self.db.execute("ALTER TABLE query_permissions RENAME TO saved")
            self.db.execute("""CREATE TABLE query_permissions (
                binding TEXT REFERENCES bindings, project TEXT NOT NULL,
                action TEXT NOT NULL CHECK(action IN ('status','tasks','files')),
                PRIMARY KEY(binding,project,action))""")
            self.db.execute("INSERT INTO query_permissions SELECT * FROM saved")
            self.db.execute("DROP TABLE saved")
        event = dict(self.event, text="alerts p")
        with closing(sc.open_store(self.path)) as db:
            self.assertEqual(sc.authorize(db, self.peer, self.binding, "p", "tasks"), {"w1"})
            with self.assertRaises(PermissionError):
                sc.receive(db, self.peer, event, self.snapshot)
            sc.revoke(db, self.binding)
            binding = sc.bind(db, self.peer, {"p": ["w1"]}, queries={"p": ["alerts"]})
            event["bindingId"] = binding
            progress = self.snapshot["windows"][0]["progress"]
            alert = dict(kind="approval", sequence=8, body="secret")
            for invalid in (None, [alert, alert], [alert] * 9, [dict(alert, kind="secret")]):
                progress["recent_alerts"] = invalid
                with self.assertRaises(ValueError):
                    sc.receive(db, self.peer, event, self.snapshot)
            progress["recent_alerts"] = [alert]
            request = sc.receive(db, self.peer, event, self.snapshot)
            progress["recent_alerts"] = []
            self.assertEqual(sc.receive(db, self.peer, event, self.snapshot), request)
            body, = db.execute("SELECT body FROM replies WHERE request=?", (request,)).fetchone()
            self.assertEqual(body, "p: last 8 alerts/window: idle_after_work=0 approval_prompts=1")
            sc.revoke_query(db, binding, "p", "alerts")
            with self.assertRaises(PermissionError):
                WorkChat(self.peer, binding).deliver(db, request, self.fail, now=5)

    def test_legacy_store_does_not_infer_query_permissions(self):
        request = self.receive()
        chat = WorkChat(self.peer, self.binding)
        self.db.execute("DROP TABLE query_permissions")
        with closing(sc.open_store(self.path)) as db:
            self.assertEqual(chat.pending(db, 0), [])
            with self.assertRaises(PermissionError):
                chat.deliver(db, request, self.fail, now=0)
            sc.revoke(db, self.binding)
            binding = sc.bind(db, self.peer, {"p": ["w1"]})
            with self.assertRaisesRegex(PermissionError, "previous work chat binding"):
                sc.receive(db, self.peer, dict(self.event, bindingId=binding), self.snapshot)
            fresh = sc.receive(db, self.peer, dict(self.event, bindingId=binding, eventId="002"),
                               self.snapshot)
            self.assertNotEqual(fresh, request)
            self.assertEqual(WorkChat(self.peer, binding).pending(db, 1), [fresh])

    def test_status_only_default_and_tasks_only_binding(self):
        self.snapshot["windows"][0]["progress"]["recent_incoming"] = []
        for account, queries, allowed, denied in [
                ("default", None, "status p", "tasks p"),
                ("review", {"p": ["tasks"]}, "tasks p", "status p")]:
            peer = replace(self.peer, account=account)
            binding = sc.bind(self.db, peer, {"p": ["w1"]}, queries=queries)
            event = dict(self.event, bindingId=binding, text=denied)
            with self.assertRaises(PermissionError):
                sc.receive(self.db, peer, event, self.snapshot)
            self.assertTrue(sc.receive(self.db, peer, dict(event, text=allowed), self.snapshot))

    def test_exact_multiword_project_queries(self):
        for platform in ("qq", "weixin"):
            peer = replace(self.peer, channel=platform, chat="owner")
            for bad in (" AI", "AI ", "AI\t组", "AI\n组", "AI\u200b组"):
                with self.assertRaises(ValueError):
                    sc.bind(self.db, peer, {bad: ["w1"]})
            binding = sc.bind(self.db, peer, {"AI": ["w2"], "AI 组": ["w1"]})
            chat = WorkChat(peer, binding)
            text = "status AI 组"
            raw = (dict(scope="c2c", senderId="owner", peerId="owner", messageId=1, text=text)
                   if platform == "qq" else
                   dict(message_type=1, from_user_id="owner", message_id=1, context_token="local",
                        item_list=[dict(type=1, text_item=dict(text=text))]))
            request = chat.ingest(self.db, raw, self.snapshot)
            self.assertEqual(chat.pending(self.db, 0), [request])
            sent = []
            chat.deliver(self.db, request, lambda msg: sent.append(msg) or "accepted", now=1)
            body = (sent[0]["text"] if platform == "qq" else
                    sent[0]["msg"]["item_list"][0]["text_item"]["text"])
            self.assertEqual(body, "AI 组: live=1/1 queued=1 sent=2 approval=1")
            with self.assertRaises(PermissionError):
                sc.receive(self.db, peer, dict(self.event, channel=platform, bindingId=binding,
                           chatId="owner", text="status AI  组"), self.snapshot)

    def test_account_and_project_boundaries(self):
        for change in [dict(private=False), dict(sender="guest"), dict(account="fun"),
                       dict(chat="other"), dict(channel="weixin")]:
            with self.assertRaises(PermissionError):
                sc.receive(self.db, replace(self.peer, **change), self.event, self.snapshot)
        for text in ["dispatch p", "status unauthorized", "status p\ncmd", "tasks unauthorized", "tasks p\n"]:
            self.event["text"] = text
            with self.assertRaises((PermissionError, ValueError)):
                self.receive()
        self.assertEqual(self.db.execute("SELECT count(*) FROM inbox").fetchone(), (0,))

    def test_weixin_restart_and_late_results(self):
        self.peer = replace(self.peer, channel="weixin")
        self.event.update(channel="weixin", bindingId=sc.bind(self.db, self.peer, {"p": ["w1"]}))
        request = self.receive()
        with closing(sc.open_store(self.path)) as db:
            def claim(now, valid=True):
                return sc.claim(db, self.peer, request, now=now, context_valid=valid,
                                context_request=request)

            self.assertIsNone(claim(0, False))
            reply = claim(0)["replyId"]
            self.assertEqual(sc.finish(db, reply, 1, "not_submitted", now=0), 1)
            self.assertIsNone(claim(1))
            self.assertEqual(claim(2)["replyId"], reply)
            self.assertEqual(sc.finish(db, reply, 1, "accepted", now=3), 0)
        self.assertEqual(sc.recover_after_worker_exit(self.db, channel="weixin", account="work"), 1)
        self.assertIsNone(sc.claim(self.db, self.peer, request, now=99, context_valid=True,
                                   context_request=request))
        self.assertEqual(self.db.execute("SELECT state FROM replies").fetchone(), ("unknown",))

    def test_worker_exit_is_scoped_to_platform_and_work_account(self):
        crashed = self.adapter("qq")
        original = sc.receive(self.db, crashed.peer, dict(
            self.event, bindingId=crashed.binding, chatId="owner"), self.snapshot)
        original_reply = self.db.execute(
            "SELECT reply FROM replies WHERE request=?", (original,)).fetchone()[0]
        pending = [(crashed.binding, original_reply)]
        for platform, account in [("weixin", "work"), ("qq", "second")]:
            peer = replace(self.peer, channel=platform, account=account, chat="owner")
            binding = sc.bind(self.db, peer, {"p": ["w1"]})
            event = dict(self.event, channel=platform, bindingId=binding, chatId=peer.chat)
            request = sc.receive(self.db, peer, event, self.snapshot)
            reply = sc.claim(self.db, peer, request, now=0, context_valid=True, context_request=request)
            pending.append((binding, reply["replyId"]))
        # Exit inside the transport callback, after the claim has committed but
        # before deliver() can persist any result. Never contact a platform.
        script = """
import os, sys
sys.path.insert(0, sys.argv[1])
from secretary_adapters import WorkChat
from secretary_channel import Peer, open_store
chat = WorkChat(Peer("qq", "work", "owner", "owner", True), sys.argv[3])
chat.deliver(open_store(sys.argv[2]), sys.argv[4], lambda payload: os._exit(42), now=0)
"""
        worker = subprocess.run([sys.executable, "-I", "-B", "-c", script,
                                 str(Path(__file__).resolve().parent), str(self.path),
                                 crashed.binding, original], timeout=10)
        self.assertEqual(worker.returncode, 42)
        self.assertEqual(crashed.unresolved_replies(self.db), [(original, "query", "sending", 1)])
        for mismatch in (dict(channel="weixin"), dict(account="second")):
            other = WorkChat(replace(crashed.peer, **mismatch), crashed.binding)
            self.assertEqual(other.unresolved_replies(self.db), [])
        sc.revoke(self.db, pending[0][0])
        with closing(sc.open_store(self.path)) as db:
            for expected in (1, 0):
                self.assertEqual(sc.recover_after_worker_exit(
                    db, channel="qq", account="work"), expected)
            self.assertEqual(crashed.pending(db, 100), [])
            self.assertEqual(crashed.unresolved_replies(db), [(original, "query", "unknown", 1)])
        for index, (_, reply) in enumerate(pending):
            self.assertEqual(sc.finish(self.db, reply, 1, "accepted", now=1), int(index != 0))
        self.assertEqual(dict(self.db.execute("SELECT reply,state FROM replies")),
                         {reply: "accepted" if i else "unknown"
                          for i, (_, reply) in enumerate(pending)})

    def test_revocation_and_rebind(self):
        request = self.receive()
        sc.revoke(self.db, self.binding)
        self.event["bindingId"] = sc.bind(self.db, self.peer, {"p": ["w1"]})
        with self.assertRaises(PermissionError):
            sc.claim(self.db, self.peer, request, now=1, context_valid=True)
        with self.assertRaisesRegex(PermissionError, "previous work chat binding"):
            self.receive()
        self.event["eventId"] = "002"
        self.assertNotEqual(request, self.receive())

    def test_prior_events_cannot_use_replacement_work_account_grants(self):
        from secretary_demo import event
        drafts.initialize(self.db)
        for platform in ("qq", "weixin"):
            chat = self.adapter(platform)
            peer = chat.peer
            current = ("p", "w1", "Draw", "first")
            target = drafts.allow_local(self.db, chat.binding, *current)
            query = event(platform, "001", "status p")
            draft = event(platform, "002", "draft\nfigure.svg\nCheck units")
            chat.ingest(self.db, query, self.snapshot)
            chat.preview(self.db, draft, target=target, current=current, now=1)
            sc.revoke(self.db, chat.binding)
            with closing(sc.open_store(self.path)) as db:
                binding = sc.bind(db, peer, {"p": ["w2"]})
                new = WorkChat(peer, binding)
                current = ("p", "w2", "Draw", "second")
                target = drafts.allow_local(db, binding, *current)
                with self.assertRaisesRegex(PermissionError, "previous work chat binding"):
                    new.ingest(db, query, self.snapshot)
                with self.assertRaisesRegex(PermissionError, "previous work chat binding"):
                    new.preview(db, draft, target=target, current=current, now=2)
                with self.assertRaisesRegex(PermissionError, "previous work chat binding"):
                    new.ingest(db, event(platform, "002", "status p"), self.snapshot)
                self.assertEqual(db.execute("SELECT count(*) FROM inbox WHERE binding=?",
                                            (binding,)).fetchone(), (0,))
                new.ingest(db, event(platform, "003", "status p"), self.snapshot)
                self.assertEqual(len(new.pending(db, 3)), 1)

    def test_retry_limit_and_final_states(self):
        for result, expected in [("not_submitted", "failed"), ("uncertain", "unknown"),
                                 ("accepted", "accepted"), ("rejected", "failed")]:
            self.event["eventId"] = result
            request = self.receive()
            for attempt in range(1, 4 if result == "not_submitted" else 2):
                row = sc.claim(self.db, self.peer, request, now=10*attempt, context_valid=True)
                self.assertEqual(row["attempt"], attempt)
                self.assertEqual(sc.finish(self.db, row["replyId"], attempt, result, now=10*attempt), 1)
            self.assertIsNone(sc.claim(self.db, self.peer, request, now=100, context_valid=True))
            self.assertEqual(self.db.execute("SELECT state FROM replies WHERE request=?",
                                             (request,)).fetchone(), (expected,))


if __name__ == "__main__":
    sample = json.load(sys.stdin)
    handoff, = handoff_report(sample["snapshot"])
    assert handoff["notes"] == {"task": "核对图注", "handoff": "仅本地交接"}
    assert handoff["input_held"] and handoff["window"] == sample["window"]
    local = progress_report(sample["snapshot"])
    assert [(r["delivery"], r["status"]) for r in local] == [(sample["task"], "queued"), ("awo", "replied")]
    assert local[0]["next_step"] == "check_blocker"
    with closing(sc.open_store(":memory:")) as db:
        for channel in ("qq", "weixin"):
            peer = sc.Peer(channel, "work", "owner", "owner", True)
            binding = sc.bind(db, peer, {"p": [sample["window"]]},
                              queries={"p": ["status", "tasks", "alerts", "reviews"]})
            chat = WorkChat(peer, binding)
            if channel == "qq":
                raw = dict(scope="c2c", senderId="owner", peerId="owner", messageId="1", text="status p")
            else:
                raw = dict(message_type=1, from_user_id="owner", message_id="1", context_token="mock",
                           item_list=[dict(type=1, text_item=dict(text="status p"))])
            request = chat.ingest(db, raw, sample["snapshot"])
            sent = []
            chat.deliver(db, request, lambda p: sent.append(p) or "accepted", now=0)
            text = sent[0]["text"] if channel == "qq" else sent[0]["msg"]["item_list"][0]["text_item"]["text"]
            assert text == "p: live=1/1 queued=1 sent=0 unknown=1", text
            if channel == "qq":
                raw.update(messageId="2", text="tasks p")
            else:
                raw["message_id"] = "2"
                raw["item_list"][0]["text_item"]["text"] = "tasks p"
            request = chat.ingest(db, raw, sample["snapshot"])
            sent.clear()
            chat.deliver(db, request, lambda p: sent.append(p) or "accepted", now=1)
            text = sent[0]["text"] if channel == "qq" else sent[0]["msg"]["item_list"][0]["text_item"]["text"]
            assert text == "p: tasks in last 5 incoming/window: queued=1 sent=0 replied=1 failed=0 cancelled=0 other=0 review=unknown"
            if channel == "qq":
                raw.update(messageId="3", text="alerts p")
            else:
                raw["message_id"] = "3"
                raw["item_list"][0]["text_item"]["text"] = "alerts p"
            request = chat.ingest(db, raw, sample["snapshot"])
            sent.clear()
            chat.deliver(db, request, lambda p: sent.append(p) or "accepted", now=2)
            text = sent[0]["text"] if channel == "qq" else sent[0]["msg"]["item_list"][0]["text_item"]["text"]
            assert text == "p: last 8 alerts/window: idle_after_work=1 approval_prompts=0", text
            # A bare MAID snapshot records a reply, never the AWO verdict.
            if channel == "qq":
                raw.update(messageId="4", text="reviews p")
            else:
                raw["message_id"] = "4"
                raw["item_list"][0]["text_item"]["text"] = "reviews p"
            request = chat.ingest(db, raw, sample["snapshot"])
            sent.clear()
            chat.deliver(db, request, lambda p: sent.append(p) or "accepted", now=3)
            payload, = sent
            text = payload["text"] if channel == "qq" else payload["msg"]["item_list"][0]["text_item"]["text"]
            assert text == "p: AWO rounds in last 5 incoming/window: pending_review=0 repair=0 accepted=0 unknown=1"
        assert db.execute("SELECT count(*) FROM replies WHERE state='accepted'").fetchone() == (8,)
