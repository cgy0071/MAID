"""Run fresh Windows client fixtures with a caller-selected temporary volume."""
import argparse
import hashlib
import io
import json
import zipfile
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


UPGRADE_CASES = (
    "packaged_codex_upgrade_offline", "packaged_plain_upgrade_offline",
    "packaged_codex_context_offline", "packaged_codex_partial_exit_retry",
    "packaged_codex_partial_crash", "packaged_codex_partial_launch_review",
    "packaged_codex_ten_crashes", "packaged_codex_ten_crashes_plain",
    "live_pi_shell_restart",
)


def require_source_version(archive, env):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
         "--manifest-path", "workbench/Cargo.toml"], cwd=ROOT, env=env))
    version, = [p["version"] for p in metadata["packages"] if p["name"] == "maid"]
    if archive.name != f"MAID-{version}-windows-x64.zip":
        raise SystemExit(f"Test source is MAID {version}; select its matching archive")


def checked_exe(archive, folder, env):
    data = archive.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if archive.with_suffix(".sha256").read_text("ascii").strip() != f"{digest}  {archive.name}":
        raise SystemExit(f"Invalid package digest or name: {archive.name}")
    folder.mkdir()
    exe = folder / "maid.exe"
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        if z.namelist().count("maid.exe") != 1:
            raise SystemExit("Expected one root maid.exe")
        exe.write_bytes(z.read("maid.exe"))
    version = subprocess.check_output([exe, "--version"], cwd=folder, env=env,
                                      text=True, timeout=15).strip()
    if not version.startswith("MAID ") or archive.name != f"MAID-{version[5:]}-windows-x64.zip":
        raise SystemExit("Unexpected package version")
    print(version, digest, flush=True)
    return str(exe)


def upgrade_gates(packages, state, env, *, stable_0112=False):
    old, new = packages
    if old.samefile(new):
        raise SystemExit("Select distinct source and target releases")
    env["MAID_TEST_OLD_EXE"] = checked_exe(old, state / "old", env)
    env["MAID_TEST_NEW_EXE"] = checked_exe(new, state / "new", env)
    if stable_0112:
        return run_exact(["host::tests::packaged_stable_0112_upgrade"], env)
    run_exact(("host::tests::" + name for name in UPGRADE_CASES), env)


def run_exact(cases, env):
    for case in cases:
        # Child hosts print into libtest output. Check each exact filter separately:
        # cargo exits successfully even if a renamed test matched nothing.
        result = subprocess.run(
            ["cargo", "test", "--locked", "--manifest-path", "workbench/Cargo.toml",
             "--", "--ignored", "--exact", case],
            cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            encoding="utf-8", errors="replace",
        )
        summaries = [line for line in result.stdout.splitlines() if line.startswith("test result:")]
        if result.returncode or len(summaries) != 1 or not summaries[0].startswith(
                "test result: ok. 1 passed; 0 failed;"):
            print(result.stdout)
            raise SystemExit(f"Failed or missing: {case}")
        print("PASS", case, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("temp_root", type=Path, help="Existing writable scratch directory")
    parser.add_argument("--check", action="store_true", help="Check free space only")
    parser.add_argument("--claude", action="store_true", help="Include local Claude CLI MCP reply")
    parser.add_argument("--from-0112", action="store_true",
                        help="Run only the legacy 0.11.2 Codex handoff gate with --upgrade")
    parser.add_argument("--review-pane", action="store_true",
                        help="Exercise the ConPTY recovery UI during --upgrade (requires pywinpty and psutil)")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--upgrade", type=Path, nargs=2, metavar=("OLD_ZIP", "NEW_ZIP"),
                        help="Run only the packaged Codex migration and Pi restart gates")
    modes.add_argument("--compatible", type=Path, nargs=2, metavar=("OLD_ZIP", "NEW_ZIP"),
                       help="Check compatible releases retain input ownership and draft")
    modes.add_argument("--interaction", type=Path, metavar="ZIP",
                       help="Check Codex notifications, secretary, paste and restart")
    args = parser.parse_args()
    if (args.upgrade or args.compatible) and args.claude:
        parser.error("--claude cannot be combined with two-package checks")
    if args.review_pane and not args.upgrade:
        parser.error("--review-pane requires --upgrade")
    if args.from_0112 and (not args.upgrade or args.review_pane):
        parser.error("--from-0112 requires --upgrade without --review-pane")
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
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(
        ("MAID_", "AWO_", "CODEX_", "OPENAI_", "ANTHROPIC_", "AGY_", "GEMINI_", "PI_"))}
    env.update(TMP=state, TEMP=state, TMPDIR=state, MAID_NO_UPDATE_CHECK="1",
               MAID_TEST_PYTHON=sys.executable)
    if args.upgrade or args.interaction or args.compatible:
        # Unpacked archives can share a package version and older mtimes.
        # Never reuse another checkout's test binary or compiled host identity.
        env["CARGO_TARGET_DIR"] = str(Path(state) / "target")
    if args.upgrade:
        if args.review_pane:
            env["MAID_TEST_REVIEW_PYTHON"] = sys.executable
        require_source_version(args.upgrade[1], env)
        return upgrade_gates(args.upgrade, Path(state), env, stable_0112=args.from_0112)
    if args.compatible:
        old, new = args.compatible
        if old.samefile(new) or old.name == new.name:
            parser.error("Select two different compatible versions")
        env["MAID_TEST_OLD_EXE"] = checked_exe(old, Path(state) / "old", env)
        env["MAID_TEST_NEW_EXE"] = checked_exe(new, Path(state) / "new", env)
        return run_exact(["switch_host::tests::compatible_packages_keep_writer_and_draft"], env)
    if args.interaction:
        require_source_version(args.interaction, env)
        env["MAID_TEST_NEW_EXE"] = checked_exe(args.interaction, Path(state) / "new", env)
        checks = [
            "host::bridge::tests::codex_approval_notification_offline",
            "host::bridge::tests::resumed_codex_notifications_offline",
            "host::bridge::tests::secretary_resumed_codex_offline",
            "host::tests::installed_codex_interrupt_restarts_same_chat",
            "host::tests::installed_pinned_paste_offline",
        ]
        if args.claude:
            checks.append("host::bridge::tests::claude_trust_offline")
        return run_exact(checks, env)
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
