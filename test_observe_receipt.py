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
