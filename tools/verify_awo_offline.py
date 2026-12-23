"""Run MAID's offline AWO contracts against a temporary source snapshot."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parents[1]
PLANS = ("examples/maid-plan.json", "examples/maid-m03-1217.json",
         "docs/maid-isolated-svg.json")
CONTRACTS = ("two_round", "figure_caption", "scheduler", "continuous_scheduler",
             "service_restart", "lost_enqueue_ack", "lost_notice_ack", "restart_before_receipt",
             "restart_after_review", "pending_review_restart", "codex_continuous", "codex_scheduler_restart")
REQUIRED = (*PLANS, *("scripts/" + name + ".py" for name in (
    "awo_agent", "maid_bridge", "maid_controls", "maid_plan", "maid_rpc",
)))


def snapshot(source, target, expected=None):
    missing = [name for name in REQUIRED if not (source / name).is_file()]
    if missing:
        raise SystemExit("Incomplete AWO checkout: " + ", ".join(missing))
    names = sorted(p.relative_to(source).as_posix()
                   for p in (source / "scripts").glob("*.py"))
    digest = hashlib.sha256()
    for name in [*PLANS, *names]:
        path = source / name
        if not path.resolve().is_relative_to(source):
            raise SystemExit("External source: " + name)
        data = path.read_bytes()
        dest = target / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        digest.update(name.encode() + b"\0" + hashlib.sha256(data).digest())
    if expected is not None and digest.hexdigest() != expected.lower():
        raise SystemExit("AWO source snapshot changed; review before running contracts")
    print("AWO snapshot SHA256:", digest.hexdigest(), flush=True)


def contract_env(parent, target, runtime):
    # A verifier launched from a managed window must not inherit that window's
    # production identity, provider settings, or active plan/state overrides.
    excluded = ("MAID_", "AWO_", "CODEX_", "OPENAI_", "ANTHROPIC_", "GEMINI_", "AGY_")
    env = {k: v for k, v in parent.items() if not k.upper().startswith(excluded)
           and k.upper() not in {"PYTHONPATH", "PYTHONHOME"}}
    env.update(AWO_ROOT=str(target), AWO_PYTHON=sys.executable,
               AWO_TEST_PLAN=str(target / PLANS[1]), TMP=runtime, TEMP=runtime,
               TMPDIR=runtime, MAID_NO_UPDATE_CHECK="1", PYTHONNOUSERSITE="1")
    return env


def stage_scheduler_plan(source, target, expected):
    """Allow only the isolated figure/repair/caption scenario, never its live ledger."""
    data = source.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected.lower():
        raise ValueError("Scheduler plan changed; review before running contracts")
    plan = json.loads(data.decode("utf-8-sig"))
    nodes = plan["nodes"]
    if len(nodes) != 2:
        raise ValueError("Expected figure and caption only")
    for node, name, needs, paths in (
        (nodes[0], "figure", [], ("awo-test-output/Fig5.svg", "awo-test-output/figure.svg")),
        (nodes[1], "caption", ["figure"], ("awo-test-output/caption.md",)),
    ):
        if (node["id"] != name or node["to"] != "draw" or node.get("needs", []) != needs
                or node["brief"]["artifacts"] not in [[path] for path in paths]):
            raise ValueError("Unexpected offline scheduler target, dependency or artifact")
    (target / PLANS[0]).write_bytes(data)
    print("Scheduler plan SHA256:", digest, flush=True)


def main():
    # Redirected Windows consoles may use GBK. Keep the actual cargo failure
    # visible even when a terminal fixture contains unrepresentable glyphs.
    sys.stdout.reconfigure(errors="backslashreplace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("awo", type=Path)
    parser.add_argument("--scheduler-plan", type=Path,
                        help="Copy an isolated figure/caption JSON into the disposable scheduler fixture")
    parser.add_argument("--plan-sha256", help="Reviewed digest of the custom scheduler plan")
    parser.add_argument("--awo-sha256", help="Reviewed AWO snapshot digest before plan substitution")
    args = parser.parse_args()
    if bool(args.scheduler_plan) != bool(args.plan_sha256):
        parser.error("--scheduler-plan and --plan-sha256 must be supplied together")
    with tempfile.TemporaryDirectory(prefix="maid-awo-") as temp:
        target = Path(temp) / "awo"
        snapshot(args.awo.resolve(), target, args.awo_sha256)
        if args.scheduler_plan:
            stage_scheduler_plan(args.scheduler_plan, target, args.plan_sha256)
        # ConPTY children may still be releasing their profiles after cargo exits.
        runtime = tempfile.mkdtemp(prefix="maid-contracts-")
        print("Isolated test state:", runtime, flush=True)
        env = contract_env(os.environ, target, runtime)
        prefix = "host::bridge::tests::awo_"
        command = ["cargo", "test", "--locked", "--manifest-path", "workbench/Cargo.toml",
                   prefix, "--", "--ignored"]
        result = subprocess.run(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                                encoding="utf-8", errors="replace")
        print(result.stdout, end="")
        result.check_returncode()
        lines = set(result.stdout.splitlines())
        missing = [name for name in CONTRACTS
                   if f"test {prefix}{name}_contract ... ok" not in lines]
        if missing:
            raise SystemExit("Missing offline AWO contracts: " + ", ".join(missing))


if __name__ == "__main__":
    main()
