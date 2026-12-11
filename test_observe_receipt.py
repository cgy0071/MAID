"""Receipt observation must not create state, expose contents, or resend work."""
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "tools" / "observe_receipt.py"


class ReceiptObserver(unittest.TestCase):
    def test_reopen_same_task_without_exposing_or_changing_it(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "sample #1.sqlite3"
            def run(*args):
                return subprocess.run([sys.executable, "-B", str(SCRIPT), str(path),
                                       "original", *args], capture_output=True, text=True)
            self.assertEqual(run().returncode, 2)
            self.assertFalse(path.exists())
            with closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE tasks(task_id PRIMARY KEY, status, reply_summary)")
                db.execute("INSERT INTO tasks VALUES ('original','sent','')")
                db.commit()
                before = path.read_bytes()
                first = run("--expect", "private reply")
                self.assertEqual(first.returncode, 3)
                self.assertEqual(json.loads(first.stdout)["status"], "sent")
                self.assertEqual(path.read_bytes(), before)
                db.execute("UPDATE tasks SET status='done', reply_summary='private reply'")
                db.commit()
                before = path.read_bytes()
                for expected, code in [("private reply", 0), ("wrong", 1)]:
                    result = run("--expect", expected)
                    self.assertEqual(result.returncode, code)
                    self.assertNotIn("private reply", result.stdout + result.stderr)
                self.assertEqual(path.read_bytes(), before)

    def test_failure_reason_preserves_legacy_unknown(self):
        from tools.observe_receipt import observe
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "tasks.sqlite3"
            with closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE tasks(task_id PRIMARY KEY, status, reply_summary)")
                db.execute("INSERT INTO tasks VALUES ('id','failed','')")
                db.commit()
                self.assertEqual(observe(path, "id")["failure_reason"], "not_recorded")
                db.execute("ALTER TABLE tasks ADD COLUMN failure_reason")
                for code in ("host_restarted", "target_closed", "target_exited", "delivery_error", "receipt_wait_closed",
                             "submission_uncertain", "submission_blocked", "submission_screen_unavailable"):
                    db.execute("UPDATE tasks SET failure_reason=?", (code,))
                    db.commit()
                    self.assertEqual(observe(path, "id")["failure_reason"], code)

    def test_reports_inflight_without_claiming_the_task_was_sent(self):
        from tools.observe_receipt import observe
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "tasks.sqlite3"
            with closing(sqlite3.connect(path)) as db:
                db.execute("CREATE TABLE tasks(task_id PRIMARY KEY, status, reply_summary, delivery_started)")
                db.execute("INSERT INTO tasks VALUES ('id','queued','',1)")
                db.commit()
                before = path.read_bytes()
                self.assertEqual(observe(path, "id"), {"task_id": "id", "status": "queued", "submitting": True})
                self.assertEqual(path.read_bytes(), before)
