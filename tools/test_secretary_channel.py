import json
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from dataclasses import replace
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import secretary_channel as sc


class Contract(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name) / "work.sqlite"
        self.db = sc.open_store(self.path)
        self.addCleanup(self.db.close)
        self.peer = sc.Peer("qq", "work", "owner", "chat", True)
        self.binding = sc.bind(self.db, self.peer, {"p": ["w1"], "other": ["w2"]})
        self.event = dict(channel="qq", bindingId=self.binding, chatId="chat",
                          eventId="001", text="status p")
        self.snapshot = dict(windows=[
            dict(folder="same", secretary=False, alive=True, queued=1, sent=2,
                 progress=dict(window="w1", task="private")),
            dict(folder="same", secretary=False, alive=True, queued=55, sent=33,
                 progress=dict(window="w2", handoff="secret"))])

    def receive(self):
        return sc.receive(self.db, self.peer, self.event, self.snapshot)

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
        self.assertEqual(replies[0]["text"], "p: live=1/1 queued=1 sent=2")
        self.assertEqual(self.receive(), ids[0])
        self.event["text"] = "status other"
        with self.assertRaises(ValueError):
            self.receive()

    def test_account_and_project_boundaries(self):
        for change in [dict(private=False), dict(sender="guest"), dict(account="fun"),
                       dict(chat="other"), dict(channel="weixin")]:
            with self.assertRaises(PermissionError):
                sc.receive(self.db, replace(self.peer, **change), self.event, self.snapshot)
        for text in ["dispatch p", "status unauthorized", "status p\ncmd"]:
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
                return sc.claim(db, self.peer, request, now=now, context_valid=valid)

            self.assertIsNone(claim(0, False))
            reply = claim(0)["replyId"]
            self.assertEqual(sc.finish(db, reply, 1, "not_submitted", now=0), 1)
            self.assertIsNone(claim(1))
            self.assertEqual(claim(2)["replyId"], reply)
            self.assertEqual(sc.finish(db, reply, 1, "accepted", now=3), 0)
        self.assertEqual(sc.recover_after_worker_exit(self.db), 1)
        self.assertIsNone(sc.claim(self.db, self.peer, request, now=99, context_valid=True))
        self.assertEqual(self.db.execute("SELECT state FROM replies").fetchone(), ("unknown",))

    def test_revocation_and_rebind(self):
        request = self.receive()
        sc.revoke(self.db, self.binding)
        self.event["bindingId"] = sc.bind(self.db, self.peer, {"p": ["w1"]})
        with self.assertRaises(PermissionError):
            sc.claim(self.db, self.peer, request, now=1, context_valid=True)
        self.assertNotEqual(request, self.receive())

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
    with closing(sc.open_store(":memory:")) as db:
        for channel in ("qq", "weixin"):
            peer = sc.Peer(channel, "work", "owner", "private", True)
            binding = sc.bind(db, peer, {"p": [sample["window"]]})
            event = dict(channel=channel, bindingId=binding, chatId=peer.chat,
                         eventId="1", text="status p")
            request = sc.receive(db, peer, event, sample["snapshot"])
            reply = sc.claim(db, peer, request, now=0, context_valid=True)
            assert reply["text"] == "p: live=1/1 queued=0 sent=0"
            assert sc.finish(db, reply["replyId"], reply["attempt"], "accepted", now=0)
        assert db.execute("SELECT count(*) FROM replies WHERE state='accepted'").fetchone() == (2,)
