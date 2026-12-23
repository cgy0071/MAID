import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import verify_awo_offline as verifier


class OfflineEnvironmentTest(unittest.TestCase):
    def test_scheduler_override_rejects_changed_scope_before_replacing_fixture(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "snapshot"
            fixture = target / verifier.PLANS[0]
            fixture.parent.mkdir(parents=True)
            fixture.write_bytes(b"original")
            source = Path(tmp) / "plan.json"
            for field, value in (("to", "other"), ("needs", []),
                                 ("brief", {"artifacts": ["../caption.md"]})):
                nodes = [
                    dict(id="figure", to="draw", brief=dict(artifacts=["awo-test-output/Fig5.svg"])),
                    dict(id="caption", to="draw", needs=["figure"],
                         brief=dict(artifacts=["awo-test-output/caption.md"])),
                ]
                nodes[1][field] = value
                source.write_text(json.dumps(dict(id="local", nodes=nodes)), encoding="utf-8")
                with self.subTest(field=field), self.assertRaises(ValueError):
                    verifier.stage_scheduler_plan(source, target, hashlib.sha256(source.read_bytes()).hexdigest())
                self.assertEqual(fixture.read_bytes(), b"original")
            nodes[1]["brief"]["artifacts"] = ["awo-test-output/caption.md"]
            data = json.dumps(dict(id="local", nodes=nodes)).encode()
            expected = hashlib.sha256(data).hexdigest()
            source.write_bytes(data.replace(b"local", b"other"))
            with self.assertRaisesRegex(ValueError, "plan changed"):
                verifier.stage_scheduler_plan(source, target, expected)
            self.assertEqual(fixture.read_bytes(), b"original")
            source.write_bytes(data)
            verifier.stage_scheduler_plan(source, target, expected.upper())
            self.assertEqual(fixture.read_bytes(), data)

    def test_managed_parent_is_not_visible_to_contract_child(self):
        parent = dict(os.environ)
        for name in ("MaId_HOST_INDEX", "maid_reply_state", "AWO_STATE", "AWO_ROOT",
                     "CODEX_HOME", "OPENAI_BASE_URL", "PYTHONPATH", "AGY_HOME"):
            parent[name] = "production-marker"
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "snapshot"
            plan = target / verifier.PLANS[1]
            plan.parent.mkdir(parents=True)
            plan.write_text("isolated", encoding="utf-8")
            env = verifier.contract_env(parent, target, tmp)
            subprocess.run([sys.executable, "-B", "-c", """
import os, pathlib, tempfile
assert 'production-marker' not in os.environ.values()
plan = pathlib.Path(os.environ['AWO_TEST_PLAN'])
assert plan.is_relative_to(os.environ['AWO_ROOT'])
assert plan.read_text() == 'isolated'
assert pathlib.Path(tempfile.gettempdir()) == plan.parents[2]
"""], env=env, check=True)
        self.assertEqual(parent["AWO_ROOT"], "production-marker")
