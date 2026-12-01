import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class InboxTests(unittest.TestCase):
    def test_uses_public_backend_protocol(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts = root / "scripts"
            scripts.mkdir()
            (scripts / "awo_app.py").write_text(
                "import sys,json\nif sys.argv[1]=='capabilities': "
                "print(json.dumps(dict(protocol=1,capabilities=['profile','maid','inbox'])))\n"
                "else: print(json.dumps(sys.argv[1:])); sys.exit(1)\n", encoding="ascii")
            args = ["inbox", "wait", "--dir", tmp, "--archive", str(root / "read"), "--timeout", "0"]
            result = subprocess.run([sys.executable, "-B", str(Path(__file__).with_name("maid.py")), *args],
                                    env=dict(os.environ, MAID_AWO_ROOT=tmp), capture_output=True)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads(result.stdout), args)
