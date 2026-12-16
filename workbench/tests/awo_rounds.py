"""Drive the Rust test host through the local AWO checkout."""
import json
from pathlib import Path
import sys

awo, root = map(Path, sys.argv[1:])
sys.path.insert(0, str(awo / "scripts"))
from awo_agent import run
from maid_rpc import MaidRPC

reviewer_rule = dict(models=["Gemini 4 Neon"], reasoning="medium")


class TestPipe(MaidRPC):
    def __init__(self):
        self.packets = {}

    def call(self, op, **fields):
        print(json.dumps(dict(op=op, **fields)), flush=True)
        result = json.loads(input())
        if op == "notify":
            assert fields["constraint"] == reviewer_rule
        if op == "queue_checked":
            assert fields["constraint"] == {"models": ["gpt-test"], "reasoning": "high"}
            self.packets[result["id"]] = fields["packet"]
        return result


host = TestPipe()
state = root / "controller"


def cli(*args):
    return run(state, host, list(args))


cli("init-isolated", "--project", str(root))
grant_path = state / "maid-grant.json"
grant = json.loads(grant_path.read_text(encoding="utf-8"))
grant["reviewer_constraint"] = reviewer_rule
grant["routing"] = dict(harness="codex", policy="preferred", model="gpt-primary",
                        fallback=["gpt-test"], reasoning="high")
grant_path.write_text(json.dumps(grant), encoding="utf-8")
args = ("dispatch", "--to", "draw", "--task-file", str(awo / "docs/maid-isolated-svg.json"))
row = cli(*args)
for seq, verdict in enumerate(("repair", "accept"), 1):
    delivery = next(reversed(host.packets))
    packet = host.packets[delivery]
    task = packet["task_id"]
    assert task == row["task"]
    spec = packet["completion"]
    tag = task + " " + packet["nonce"]
    output = root / spec["artifacts"][0]
    label = "10" if seq == 1 else "10 ms"
    svg = f'<svg xmlns="http://www.w3.org/2000/svg"><text x="5" y="20">{label}</text></svg>'
    output.write_text(svg, encoding="utf-8")
    Path(spec["binding_artifact"]).write_text(tag, encoding="utf-8")
    report = dict(summary=label, checks=["value preserved"], issues=[], paths=spec["artifacts"])
    for _ in range(2):
        assert host.report(delivery, report)["seq"] == seq
    cli("resume")
    cli("resume")
    status = cli("status", task)
    assert status["phase"] == "pending_review"
    assert status["notification"] == ("sent" if seq == 1 else "queued")
    review = root / (task + ".md")
    review.write_text(f"{tag}\nVerdict: {verdict}\nEvidence: {svg}" +
                      ("\nFeedback: add ms" if seq == 1 else ""), encoding="utf-8")
    decision = ("review", task, "--file", str(review), "--verdict", verdict)
    if seq == 1:
        original, saved = output, output.read_bytes()
    else:
        assert original != output and original.read_bytes() == saved
        original.write_bytes(b"overwritten")
        try:
            cli(*decision)
        except ValueError:
            pass
        else:
            raise AssertionError("accepted modified first-round evidence")
        finally:
            original.write_bytes(saved)
    row = cli(*decision)
    if seq == 2:
        assert cli("status", task)["notification"] == "cancelled"

chain = cli("evidence", task)
assert [r["review"]["verdict"] for r in chain] == ["repair", "accept"]
assert chain[1]["parent"] == chain[0]["task"]
assert [r["delivery"] for r in chain] == list(host.packets)
assert [e["id"] for e in host.events()] == list(host.packets)
assert not host.events(2)
