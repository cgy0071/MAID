"""Run fresh Windows client fixtures with a caller-selected temporary volume."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CASES = (
    "host::tests::agy_clean_startup_gate",
    "host::bridge::tests::mixed_agy_codex_startup_offline",
    "host::bridge::tests::resumed_codex_project_pair_offline",
    "host::bridge::tests::parallel_project_notices_offline",
    "host::bridge::tests::secretary_codex_soak_offline",
)
# Six fresh client homes can each install an app-server bundle. Allow
# 768 MiB per home plus 1 GiB headroom; other parallel jobs need their own space.
MIN_FREE = (6 * 768 + 1024) * 1024**2


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("temp_root", type=Path, help="Existing writable scratch directory")
    parser.add_argument("--check", action="store_true", help="Check free space only")
    parser.add_argument("--claude", action="store_true", help="Include local Claude CLI MCP reply")
    args = parser.parse_args()
    root = args.temp_root.resolve(strict=True)
    if not root.is_dir():
        parser.error("Expected a directory")
    free = shutil.disk_usage(root).free
    print(f"Scratch: {free // 1024**2} MiB free; {MIN_FREE // 1024**2} MiB required", flush=True)
    if free < MIN_FREE:
        raise SystemExit("Not enough scratch space. Select another test directory.")
    if args.check:
        return
    state = tempfile.mkdtemp(prefix="maid-clients-", dir=root)
    print("Isolated test state:", state, flush=True)
    env = dict(os.environ, TMP=state, TEMP=state, TMPDIR=state)
    cases = CASES
    if args.claude:
        if not shutil.which("claude.exe"):
            parser.error("--claude requires claude.exe on PATH")
        env["MAID_TEST_PYTHON"] = sys.executable
        cases += ("host::bridge::tests::claude_reply_offline",)
    result = subprocess.run(
        ["cargo", "test", "--locked", "--manifest-path", "workbench/Cargo.toml",
         "--", "--ignored", "--exact", *cases],
        cwd=ROOT, env=env, stdout=subprocess.PIPE, encoding="utf-8", errors="replace",
    )
    print(result.stdout.encode("ascii", "backslashreplace").decode("ascii"), end="")
    result.check_returncode()
    lines = set(result.stdout.splitlines())
    missing = [case for case in cases if f"test {case} ... ok" not in lines]
    if missing:
        raise SystemExit("Missing client results: " + ", ".join(missing))


if __name__ == "__main__":
    main()
