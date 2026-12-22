import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import verify_awo_offline as verifier


class OfflineEnvironmentTest(unittest.TestCase):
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
