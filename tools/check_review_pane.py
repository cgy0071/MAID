"""ConPTY frontend for the isolated packaged_codex_partial_launch_review test."""
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import time

import winpty
from check_reader_exit import READ_SCREEN


def run(root, role):
    exe = root / "new" / "maid.exe"
    index = root / "projects.json"
    if (not root.name.startswith("maid-gate-") or role not in ("Reviewer", "Planner")
            or Path(json.loads(exe.with_name("maid-install.json").read_text())["index"]) != index
            or Path(json.loads(index.read_text())["projects"]["Gate"]["repository"]) != root / "project"):
        raise ValueError("Expected an isolated upgrade fixture")
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("MAID_", "CODEX_", "OPENAI_", "AWO_", "SSH_"))}
    env.update(MAID_NO_UPDATE_CHECK="1", MAID_RESTORE="lazy", CODEX_HOME=str(root / "codex"),
               PYTHONUTF8="1")
    term = winpty.PtyProcess.spawn([str(exe)], cwd=str(root), env=env, dimensions=(30, 60),
                                   backend=winpty.Backend.ConPTY)

    def drain():
        try:
            while term.read(32768):
                pass
        except (EOFError, OSError):
            pass

    def wait(label):
        deadline = time.monotonic() + 7
        while time.monotonic() < deadline:
            view = subprocess.run([sys.executable, "-B", "-c", READ_SCREEN, str(term.pid)],
                                  env=env, capture_output=True, encoding="utf-8", timeout=4)
            if not view.returncode and label in view.stdout:
                return view.stdout.splitlines()
            time.sleep(.1)
        raise TimeoutError(f"Missing {label!r} in isolated 60-column view (rc={view.returncode})")

    def tap(label):
        for y, line in enumerate(wait(label), 1):
            if label in line:
                x = line.index(label) + 2
                term.write(f"\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m")
                return

    try:
        threading.Thread(target=drain, daemon=True).start()
        rows = wait(role)
        target = next(i for i, line in enumerate(rows) if role in line)
        selected = next(i for i, line in enumerate(rows) if ">" in line)
        for line in rows[min(selected, target)+1:max(selected, target)+1]:
            if "Projects (" not in line:
                term.write("\x1b[B" if selected < target else "\x1b[A")
                time.sleep(.08)
        tap("[  Conversation  ]")
        wait("[R Restart]")
        wait("Press R")
        term.write("\r")
        time.sleep(.4)
        wait("[R Restart]")
        tap("[R Restart]")
        wait("Ask Codex")
    finally:
        if term.isalive():
            term.close(force=True)


if __name__ == "__main__":
    run(Path(sys.argv[1]), sys.argv[2])
