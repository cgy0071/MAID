"""Drive the Rust test host through the local AWO checkout."""
import atexit
from collections import Counter
from time import monotonic
from contextlib import closing
import json
import subprocess
import threading
from pathlib import Path
import sys

if sys.argv[1:2] == ["--guarded"]:
    # The parent binds this controller to its own kill-on-close job first.
    # Remove the flag so scheduler workers do not repeat the handshake.
    del sys.argv[1]
    if sys.stdin.readline().strip() != "start":
        raise SystemExit("Missing offline test supervisor")

awo, root = map(Path, sys.argv[1:3])
plan = Path(sys.argv[3]) if len(sys.argv) >= 4 else None
restart_codex = sys.argv[4:] == ["--codex-restart"]
real_draw = restart_codex or sys.argv[4:] in (["--codex"], ["--worker-codex"])
worker_model = "gpt-5.4" if real_draw else "gpt-test"
# Combine all interruption boundaries on one resumed Codex conversation.
lost_notice = restart_codex or sys.argv[4:] == ["--lost-notice"]
restart_review = restart_codex or sys.argv[4:] == ["--restart-review"]
interrupted = set()
continuous = restart_review or lost_notice or sys.argv[4:] in (["--continuous"], ["--codex"])
pending_review_restart = sys.argv[4:] == ["--pending-review-restart"]
scheduler = continuous or pending_review_restart or sys.argv[4:] == ["--scheduler"]
lost_ack = sys.argv[4:] == ["--lost-ack"]
before_receipt = sys.argv[4:] == ["--before-receipt"]
recovery = lost_ack or before_receipt or sys.argv[4:] == ["--recovery"]
sys.path.insert(0, str(awo / "scripts"))
from awo_agent import run
from maid_rpc import MaidRPC
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from secretary_review import review_summary, review_snapshot
from secretary_progress import progress_report
import secretary_channel as channel
from secretary_adapters import WorkChat
from secretary_demo import event

reviewer_rule = dict(models=["Gemini 4 Neon"], reasoning="medium")


class TestPipe(MaidRPC):
    def __init__(self):
        self.packets = {}
        self.enqueues = 0
        self.lookups = []
        self.keys_by_delivery = {}
        self.hidden_keys = set()
        self.corrupt_lookup = None
        self.notices = {}
        self.dismissed = set()
        self.scheduler_calls = Counter()
        self.reported_at = {}
        self.notice_ms = {}

    def call(self, op, **fields):
        if op == "lookup" and fields["key"] in self.hidden_keys:
            return None
        print(json.dumps(dict(op=op, **fields)), flush=True)
        result = json.loads(input())
        if op == "lookup" and result:
            self.lookups.append((fields["key"], result["id"]))
            if self.corrupt_lookup and fields["key"] == self.corrupt_lookup[0]:
                field = self.corrupt_lookup[1]
                result[field] = (dict(result[field], session_id="retired-window")
                                 if field in ("from", "to") else "other-delivery")
        if op == "notify":
            assert fields["constraint"] == reviewer_rule
            task = fields["task"]
            if continuous and task in self.reported_at and task not in self.notice_ms:
                self.notice_ms[task] = round((monotonic() - self.reported_at[task]) * 1000)
            assert task not in self.dismissed, "Retired notice was requested again"
            assert self.notices.setdefault(task, fields["event"]) == fields["event"]
        if op == "dismiss_notice" and result["status"] == "cancelled":
            assert self.notices[fields["task"]] == fields["event"]
            self.dismissed.add(fields["task"])
        if op == "queue_checked":
            self.enqueues += 1
            self.keys_by_delivery[result["id"]] = fields["key"]
            assert fields["constraint"] == {"models": [worker_model], "reasoning": "high"}
            self.packets[result["id"]] = fields["packet"]
            self.last_key = fields["key"]
        return result


host = TestPipe()
state = root / "controller"


def received_packet(delivery):
    expected = host.packets[delivery]
    if not real_draw:
        return expected
    # Only generate simulated artifacts after the resumed CLI persisted the entire task.
    actual = host.call("fixture_wait_turn", delivery=delivery)
    if actual != expected:
        raise AssertionError("Recorded task differs from the scheduler packet")
    return actual


def cli(*args):
    return run(state, host, list(args))


def summary(task):
    return review_summary(task, evidence=lambda key: cli("evidence", key),
                          events=host.events, lookup=host.lookup)


class NoticeAckLost(Exception):
    pass


def live_snapshots():
    # Closing this generator terminates and waits for this scheduler only.
    mode = "--worker-codex" if real_draw else "--worker"
    with subprocess.Popen([sys.executable, "-I", "-B", "-X", "utf8", *sys.argv[:4], mode],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          encoding="utf-8") as child:
        timeout = threading.Timer(90, child.kill)
        timeout.daemon = True
        timeout.start()
        try:
            for line in child.stdout:
                request = json.loads(line)
                if "op" not in request:
                    yield request
                    continue
                op = request.pop("op")
                host.scheduler_calls[op] += 1
                result = host.call(op, **request)
                if lost_notice and op == "notify" and request["event"] not in interrupted:
                    # The host committed this reminder, but serve-plans has not
                    # seen the response. The finally block kills only this worker.
                    assert result["status"] == "queued" and len(interrupted) < 3
                    interrupted.add(request["event"])
                    raise NoticeAckLost
                print(json.dumps(result), file=child.stdin, flush=True)
            raise AssertionError("scheduler stopped before the plan drained")
        finally:
            timeout.cancel()
            child.kill()


if continuous:
    snapshots = live_snapshots()
    atexit.register(snapshots.close)


def advance():
    global snapshots
    if continuous:
        try:
            return next(snapshots)[name]
        except NoticeAckLost:
            before = host.notices.copy()
            snapshots = live_snapshots()
            atexit.register(snapshots.close)
            recovered = next(snapshots)[name]
            assert host.notices == before
            assert host.enqueues == len(interrupted)
            return recovered
    if scheduler:
        return cli("serve-plans", "--once")[name]
    return cli("plan-step", name)


def replace_scheduler():
    global snapshots
    snapshots.close()
    snapshots = live_snapshots()
    atexit.register(snapshots.close)


def restart_scheduler():
    replace_scheduler()
    return advance()["nodes"]


def restart_before_report(node, task, delivery, count):
    # The resumed CLI has persisted this packet, but has not reported it.
    original_key = host.last_key
    host.lookups.clear()
    recovered = restart_scheduler()
    assert recovered[node]["task"] == task
    assert (original_key, delivery) in host.lookups
    assert host.enqueues == len(host.packets) == count
    return recovered


def verify_read_only_reconciliation(name, expected):
    before = cli("plan-status", name)
    deliveries = [row["delivery"] for row in before["rounds"]]
    assert len(set(deliveries)) == len(deliveries) == expected
    assert set(deliveries) == set(host.packets)
    keys = [host.keys_by_delivery[d] for d in deliveries]
    assert len(set(keys)) == expected
    sent, notices = host.enqueues, host.notices.copy()
    # An unavailable parent must not hide its replacement or authorize a replay.
    for missing in [set(keys), *({k} for k in keys), set()]:
        host.hidden_keys = missing
        start = len(host.lookups)
        try:
            rows = cli("plan-check", name)["rounds"]
        finally:
            host.hidden_keys = set()
        assert host.lookups[start:] == [(k, d) for k, d in zip(keys, deliveries) if k not in missing]
        assert [r["delivery"] for r in rows] == deliveries
        for row, key in zip(rows, keys):
            if key in missing:
                assert row["host"] == {"status": "unconfirmed"}
            else:
                assert row["host"]["id"] == row["delivery"]
                assert row["host"]["status"] == "done"
        assert cli("plan-status", name) == before
        assert host.enqueues == sent and host.notices == notices

    # Corrupt only the returned copy, never the isolated host or scheduler ledger.
    for field in ("key", "id", "from", "to"):
        host.corrupt_lookup = (keys[1], field)
        try:
            cli("plan-check", name)
        except ValueError as exc:
            assert "delivery mismatch" in str(exc), exc
        else:
            raise AssertionError(f"accepted mismatched repair delivery: {field}")
        finally:
            host.corrupt_lookup = None
        assert cli("plan-status", name) == before
        assert host.enqueues == sent and host.notices == notices
    recovered = cli("plan-check", name)["rounds"]
    assert [row["host"]["id"] for row in recovered] == deliveries
    assert host.enqueues == sent and host.notices == notices


def verify_interrupted_plan(task):
    """An unavailable lookup is not permission to dispatch or advance caption."""
    before = cli("plan-status", name)
    original, = before["rounds"]
    assert original["node"] == "figure" and original["task"] == task
    assert not before["complete"]
    delivery, = host.packets
    key = host.keys_by_delivery[delivery]
    for missing in (True, False):
        start = len(host.lookups)
        host.hidden_keys = {key} if missing else set()
        try:
            row, = cli("plan-check", name)["rounds"]
        finally:
            host.hidden_keys.clear()
        assert row["delivery"] == delivery
        if missing:
            assert row["host"] == {"status": "unconfirmed"}
        else:
            assert host.lookups[start:] == [(key, delivery)]
            assert row["host"]["id"] == delivery
            assert row["host"]["status"] == ("sent" if before_receipt else "queued")
        assert cli("plan-status", name) == before
        assert host.enqueues == 1 and not host.notices


def verify_controller_retired():
    try:
        cli("serve-plans", "--once")
    except PermissionError as exc:
        assert "not the bound controller" in str(exc)
    else:
        raise AssertionError("changed controller accepted")


def service_cycle(first):
    # Interrupt either at the committed enqueue boundary or on a later read.
    with subprocess.Popen([sys.executable, "-I", "-B", "-X", "utf8", *sys.argv[:4], "--worker"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          encoding="utf-8") as child:
        timeout = threading.Timer(25, child.kill)
        timeout.start()
        snapshot = None
        try:
            for line in child.stdout:
                request = json.loads(line)
                if "op" not in request:
                    snapshot = request[name]["nodes"]
                    assert snapshot["caption"]["phase"] == "waiting"
                    continue
                op = request.pop("op")
                if op == "queue_checked":
                    assert first and not host.packets
                result = host.call(op, **request)
                if lost_ack and first and op == "queue_checked":
                    assert result["status"] == "queued"
                    # Kill the worker before it can persist the host's reply.
                    return request["packet"]["task_id"]
                if snapshot and op == "lookup" and result:
                    assert request["key"] == result["key"] == host.last_key
                    assert result["id"] == next(iter(host.packets))
                    assert result["status"] == ("sent" if before_receipt else "queued")
                    return snapshot["figure"]["task"]
                print(json.dumps(result), file=child.stdin, flush=True)
            raise AssertionError("service exited before a repeated lookup")
        finally:
            timeout.cancel()
            child.kill()


if sys.argv[4:] in (["--worker"], ["--worker-codex"]):
    cli("serve-plans")
    raise AssertionError("unexpected service return")


cli("init-isolated", "--project", str(root))
grant_path = state / "maid-grant.json"
grant = json.loads(grant_path.read_text(encoding="utf-8"))
grant["reviewer_constraint"] = reviewer_rule
grant["routing"] = dict(harness="codex", policy="preferred", model="gpt-primary",
                        fallback=["gpt-test"], reasoning="high")
if plan:
    grant["routing"] = dict(harness="codex", policy="strict", model=worker_model, reasoning="high")
grant_path.write_text(json.dumps(grant), encoding="utf-8")
args = ("dispatch", "--to", "draw", "--task-file", str(awo / "docs/maid-isolated-svg.json"))
if plan:
    check = cli("check-models", "--to", "draw")
    assert check["dispatched"] is False and not host.packets
    assert check["worker"]["model"] == worker_model
    assert check["reviewer"]["model"] == reviewer_rule["models"][0]
    frozen_plan = json.loads(plan.read_text(encoding="utf-8-sig"))
    name = frozen_plan["id"]
    assert not cli("plan-add", str(plan))["dispatched"]
    if scheduler or recovery:
        cli("plan-enable", name)
    if recovery:
        original_task = service_cycle(True)
        if not lost_ack:
            verify_interrupted_plan(original_task)
        assert service_cycle(False) == original_task
        verify_interrupted_plan(original_task)
        assert len(host.packets) == 1
        assert host.call("fixture_restart") is True
        verify_controller_retired()
        sys.exit(0)
    nodes = advance()["nodes"]
    assert nodes["caption"]["phase"] == "waiting"
    row = nodes["figure"]
else:
    row = cli(*args)
for seq, verdict in enumerate(("repair", "accept"), 1):
    delivery = next(reversed(host.packets))
    packet = received_packet(delivery)
    task = packet["task_id"]
    assert task == row["task"]
    if restart_codex:
        recovered = restart_before_report("figure", task, delivery, seq)
        assert recovered["caption"]["phase"] == "waiting"
    spec = packet["completion"]
    tag = task + " " + packet["nonce"]
    output = root / spec["artifacts"][0]
    if plan:
        assert output.parent == root / "awo-test-output"
        if seq == 1:
            expected_file = next(n for n in frozen_plan["nodes"] if n["id"] == "figure")["brief"]["artifacts"]
            assert expected_file in (["awo-test-output/figure.svg"], ["awo-test-output/Fig5.svg"])
            assert spec["artifacts"] == expected_file
        else:
            assert output.name.startswith("repair-") and output.name.endswith("-" + original.name)
    label = "10" if seq == 1 else "10 ms"
    svg = f'<svg xmlns="http://www.w3.org/2000/svg"><text x="5" y="20">{label}</text></svg>'
    output.write_text(svg, encoding="utf-8")
    Path(spec["binding_artifact"]).write_text(tag, encoding="utf-8")
    report = dict(summary=label, checks="value preserved" if real_draw else ["value preserved"], issues=[], paths=spec["artifacts"])
    for _ in range(2):
        assert host.report(delivery, report)["seq"] == seq
        host.reported_at.setdefault(task, monotonic())
    # The continuous service emits only changed snapshots.
    for _ in range(1 if continuous else 2):
        if scheduler:
            assert advance()["nodes"]["caption"]["phase"] == "waiting"
        else:
            cli("resume")
    status = cli("status", task)
    assert status["phase"] == "pending_review"
    assert summary(task) == {"review": "pending_review", "rounds": seq}
    if seq == 1:
        first_pending = cli("evidence", task)
    if continuous and seq == 1 and status["notification"] == "queued":
        # Terminal acknowledgement is reconciled on the next service tick.
        assert advance()["nodes"]["caption"]["phase"] == "waiting"
        status = cli("status", task)
    assert status["notification"] == ("sent" if seq == 1 else "queued"), status["notification"]
    if pending_review_restart and seq == 2:
        verify_read_only_reconciliation(name, 2)
        chain = cli("evidence", task)
        assert len(chain) == 2 and chain[1]["parent"] == chain[0]["task"]
        assert [r["delivery"] for r in chain] == list(host.packets)
        assert chain[0]["review"]["verdict"] == "repair" and not chain[1]["review"]
        old = host.caller()
        old_keys = [item["key"] for item in host.events()]
        assert len(old_keys) == 2
        assert host.call("fixture_restart") is True
        verify_controller_retired()
        fresh = host.caller()
        for field in ("host_id", "session_id", "conversation_id", "launch_cwd"):
            assert fresh[field] != old[field], field
        assert not host.events() and all(host.lookup(key) is None for key in old_keys)
        project = Path(fresh["launch_cwd"])
        fresh_state = project / "new-controller"
        assert not run(fresh_state, host, ["init-isolated", "--project", str(project)])["dispatched"]
        path = fresh_state / "maid-grant.json"
        fresh_grant = json.loads(path.read_text(encoding="utf-8"))
        for role in ("controller", "worker"):
            assert fresh_grant[role] != grant[role]
        fresh_grant.update(reviewer_constraint=reviewer_rule,
                           routing=dict(harness="codex", policy="strict", model=worker_model, reasoning="high"))
        path.write_text(json.dumps(fresh_grant), encoding="utf-8")
        preflight = run(fresh_state, host, ["check-models", "--to", "draw"])
        assert not preflight["dispatched"] and preflight["worker"]["model"] == worker_model
        assert preflight["reviewer"]["model"] == reviewer_rule["models"][0]
        verify_controller_retired()
        assert json.loads(grant_path.read_text(encoding="utf-8")) == grant
        assert host.enqueues == 2 and len(host.notices) == 2
        assert original.read_bytes() == saved and output.read_text(encoding="utf-8") == svg
        sys.exit(0)
    if restart_codex:
        # Resume with the first reminder already sent and the second still queued.
        notices = host.notices.copy()
        assert task in notices
        recovered = restart_scheduler()
        assert recovered["figure"]["task"] == task
        assert recovered["caption"]["phase"] == "waiting"
        assert host.notices == notices and host.enqueues == seq
        assert cli("status", task)["notification"] == status["notification"]
        assert summary(task) == {"review": "pending_review", "rounds": seq}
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
            assert summary(task) == {"review": "unknown"}
            cli(*decision)
        except ValueError:
            pass
        else:
            raise AssertionError("accepted modified first-round evidence")
        finally:
            original.write_bytes(saved)
    row = cli(*decision)
    if restart_review:
        # The reviewer has committed; do not replay review or let the old
        # scheduler consume another host response before replacing it.
        replace_scheduler()
        assert host.enqueues == 2
        assert len(host.notices) == seq
    assert summary(task) == {"review": "repair" if seq == 1 else "accepted", "rounds": seq}
    if plan and seq == 1:
        nodes = advance()["nodes"]
        assert nodes["caption"]["phase"] == "waiting"
        row = nodes["figure"]
    if seq == 2:
        assert cli("status", task)["notification"] == "cancelled"

chain = cli("evidence", task)
assert [r["review"]["verdict"] for r in chain] == ["repair", "accept"]
assert chain[1]["parent"] == chain[0]["task"]
assert [r["delivery"] for r in chain] == list(host.packets)
assert [e["id"] for e in host.events()] == list(host.packets)
assert not host.events(2)

# Project only verified outcomes for this host window. No review file or
# report text passes through the private query formatter.
window = host.lookup(host.events()[0]["key"])["to"]["session_id"]
links = {(window, r["delivery"]): r["task"] for r in chain}
snapshot = review_snapshot(host.call("fixture_secretary_snapshot"), links, evidence=lambda t: cli("evidence", t),
                           events=host.events, lookup=host.lookup)
assert set(snapshot["reviews"]) == set(links)
# A controller read straddling two rounds may still have the first pending
# snapshot. Do not announce acceptance until both projections agree.
mixed = review_snapshot(snapshot, links, evidence=lambda t: first_pending if t == chain[0]["task"] else chain,
                        events=host.events, lookup=host.lookup)
assert mixed["reviews"][window, chain[0]["delivery"]]["review"] == "pending_review"
assert mixed["reviews"][window, chain[1]["delivery"]] == {"review": "unknown"}
assert channel.recent_reviews("demo", mixed["windows"], mixed["reviews"]).endswith(
    "pending_review=1 repair=0 accepted=0 unknown=1")
local = {item["delivery"]: item for item in progress_report(snapshot)}
for entry in chain:
    projected = local[entry["delivery"]]
    assert projected["window"] == window and projected["status"] == "replied"
    assert projected["review"] == entry["phase"]
    assert projected["review_evidence"] == dict(task=entry["task"], receipt_seq=entry["seq"],
                                               event=entry["event"], generation=entry["generation"])
    assert projected["next_step"] == "none"
    if entry["phase"] == "repair":
        assert projected["successor_window"] == window
        assert projected["successor_delivery"] == chain[1]["delivery"]
with closing(channel.open_store(":memory:")) as db:
    for platform in ("qq", "weixin"):
        peer = channel.Peer(platform, "work", "owner", "owner", True)
        binding = channel.bind(db, peer, {"demo": [window]}, queries={"demo": ["reviews"]})
        chat = WorkChat(peer, binding)
        raw = event(platform, 1, "reviews demo")
        request = chat.ingest(db, raw, snapshot)
        sent = []
        submit = lambda payload: sent.append(payload) or "accepted"
        assert chat.deliver(db, request, submit, now=0) == "accepted"
        assert chat.ingest(db, raw, snapshot) == request
        assert chat.deliver(db, request, submit, now=1) is None
        payload, = sent
        text = payload["text"] if platform == "qq" else payload["msg"]["item_list"][0]["text_item"]["text"]
        assert text == "demo: AWO rounds in last 5 incoming/window: pending_review=0 repair=1 accepted=1 unknown=0"
assert review_summary(task, evidence=lambda t: cli("evidence", t), events=host.events,
                      lookup=host.lookup, expected=(window, chain[0]["delivery"])) == {"review": "unknown"}

if plan:
    caption = advance()["nodes"]["caption"]
    delivery = next(reversed(host.packets))
    packet = received_packet(delivery)
    assert packet["task_id"] == caption["task"]
    assert packet["dependencies"]["figure"]["task"] == task
    if restart_codex:
        recovered = restart_before_report("caption", caption["task"], delivery, 3)
        assert recovered["figure"]["task"] == task
    assert original.read_bytes() == saved and "10 ms" in output.read_text(encoding="utf-8")
    spec = packet["completion"]
    assert spec["artifacts"] == ["awo-test-output/caption.md"]
    text = "The accepted figure shows a time of 10 ms."
    (root / spec["artifacts"][0]).write_text(text, encoding="utf-8")
    tag = caption["task"] + " " + packet["nonce"]
    Path(spec["binding_artifact"]).write_text(tag, encoding="utf-8")
    report = dict(summary=text, checks="unit matches" if real_draw else ["unit matches"], issues=[], paths=spec["artifacts"])
    assert host.report(delivery, report)["seq"] == 3
    host.reported_at[caption["task"]] = monotonic()
    for _ in range(1 if continuous else 2):
        advance() if scheduler else cli("resume")
    review = root / "caption-review.md"
    review.write_text(tag + "\nVerdict: accept\nEvidence: " + text, encoding="utf-8")
    cli("review", caption["task"], "--file", str(review), "--verdict", "accept")
    if restart_review:
        replace_scheduler()
    assert summary(caption["task"]) == {"review": "accepted", "rounds": 1}
    final = advance()
    assert final["phase"] == "complete"
    if restart_codex:
        verify_read_only_reconciliation(name, 3)
    if continuous:
        assert next(snapshots) == {}
        snapshots.close()
        assert len(host.reported_at) == 3 and host.notice_ms.keys() == host.reported_at.keys()
        print("AWO polling " + json.dumps(dict(scenario=sys.argv[4],
              report_to_notice_ms=list(host.notice_ms.values()), calls=host.scheduler_calls)),
              file=sys.stderr, flush=True)
    elif scheduler:
        assert cli("serve-plans", "--once") == {}
    else:
        assert advance() == final
    assert final["manifest"]["nodes"]["figure"]["task"] == task
    assert final["manifest"]["nodes"]["caption"]["task"] == caption["task"]
    assert len(host.packets) == 3
    if lost_notice:
        assert interrupted == set(host.notices.values())
    if lost_notice or restart_review:
        assert host.enqueues == 3
        assert host.dismissed == {task}
        assert len(host.notices) == len(set(host.notices.values())) == 3
        assert cli("status", task)["notification"] == "cancelled"
