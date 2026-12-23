"""ConPTY test of installed launcher fallback and manual migration between releases."""
from contextlib import closing
import argparse
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

import psutil
import winpty
from check_reader_exit import READ_SCREEN


def exercise(root, old, new, *, compatible=False):
    index = root / "projects.json"
    project = root / "work"
    project.mkdir()
    index.write_text(json.dumps({"projects": {"Viewport": {"repository": "work"}}}))
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("MAID", "AWO_", "CODEX_", "OPENAI_"))}
    system = Path(env["SYSTEMROOT"])
    env.update(USERPROFILE=str(root), CODEX_HOME=str(root / "codex"), PYTHONUTF8="1",
               MAID_NO_UPDATE_CHECK="1", PATH=os.pathsep.join(map(str, (root, system / "System32", system))))
    subprocess.run(["rustc", str(Path(__file__).with_name("reader_exit_fixture.rs").resolve()),
                    "-o", "codex.exe"], cwd=root, check=True)
    def install(source):
        version = subprocess.check_output([source, "--version"], text=True).split()[1]
        folder = root / "releases" / version
        folder.mkdir(parents=True)
        (folder / "maid-install.json").write_text(json.dumps({"index": str(index)}))
        return Path(shutil.copy2(source, folder / "maid.exe"))

    before, after = install(old), install(new)
    terminals = []

    def launch(exe, *args):
        t = winpty.PtyProcess.spawn([str(exe), *args], cwd=str(root), env=env,
                                    dimensions=(44, 200), backend=winpty.Backend.ConPTY)
        terminals.append(t)
        def drain():
            try:
                while t.read(32768):
                    pass
            except (EOFError, OSError):
                pass
        threading.Thread(target=drain, daemon=True).start()
        return t

    def wait(t, label):
        for _ in range(50):
            screen = subprocess.run([sys.executable, "-B", "-c", READ_SCREEN, str(t.pid)],
                                    env=env, capture_output=True, encoding="utf-8", timeout=4)
            if label in screen.stdout:
                return screen.stdout
            time.sleep(.1)
        raise TimeoutError((label, screen.stdout[:900]))

    try:
        first = launch(before)
        wait(first, "Viewport")
        for key in ("\x1b[B", "n", "\x1b[C", "\r", "\r"):
            first.write(key)
            time.sleep(.25)
        wait(first, "PID=")
        first.write("\x1d")
        time.sleep(.5)
        db = next(root.glob("native-workbench-state/host-*/window-tasks.sqlite3"))
        with closing(sqlite3.connect(db)) as conn:
            [(original_id, original_info)] = conn.execute("SELECT id,info FROM conversations")
            original_row = json.loads(original_info)
        roles = root / "native-workbench-state" / "roles.sqlite3"
        with closing(sqlite3.connect(roles)) as conn, conn:
            conn.execute("CREATE TABLE IF NOT EXISTS notes(identity TEXT,field TEXT,value TEXT,"
                         "PRIMARY KEY(identity,field))")
            conn.execute("INSERT OR REPLACE INTO notes VALUES (?, 'role', 'UpgradeQA')", (original_id,))
        if compatible:
            client, = [p for p in psutil.process_iter(["exe"])
                       if p.info["exe"] and Path(p.info["exe"]) == root / "codex.exe"]
            original_host = client.parent()
            assert Path(original_host.exe()) == before
            other = launch(after)
            wait(other, "UpgradeQA")
            other.write("\x1b[B")
            wait(other, "[Restore project]")
            other.write("\x1b[B")
            wait(other, f"PID={client.pid}")
            diagnosis = subprocess.check_output([after, "--diagnose"], cwd=root, env=env,
                                                encoding="utf-8", errors="replace", timeout=10)
            assert "Host: compatible | 1 live" in diagnosis.splitlines(), diagnosis
            assert f"Running host version: {before.parent.name}" in diagnosis.splitlines(), diagnosis
            assert original_host.is_running() and client.is_running()
            assert not any(Path(p.exe()) == before for p in psutil.Process(other.pid).children())
            print("PASS compatible frontends share host, client PID and visible role without fallback")
            return
        other = launch(after)
        wait(other, "Viewport")
        fallback = next(c for c in psutil.Process(other.pid).children() if Path(c.exe()) == before)
        if os.environ.get("TEST_FALLBACK_CRASH") == "1":
            original = next(p for p in psutil.process_iter(["exe"])
                            if p.info["exe"] and Path(p.info["exe"]) == root / "codex.exe")
            wrapper = psutil.Process(other.pid)
            assert Path(wrapper.exe()) == after
            wrapper.kill()
            wrapper.wait(timeout=5)
            fallback.wait(timeout=5)
            assert original.is_running()
            assert "PID=" in wait(first, "PID=")
            other = launch(after)
            wait(other, "Viewport")
            fallback = next(c for c in psutil.Process(other.pid).children() if Path(c.exe()) == before)
            print("PASS wrapper crash retires fallback and permits reconnect")
        manager = launch(after, "--upgrade-host", "--manage")
        screen = wait(manager, "need attention")
        assert "No verified saved conversation" in screen, screen[:800]
        manager.write("s 1\r")
        wait(manager, "Type KEEP")
        manager.write("KEEP\r")
        wait(manager, "Saved for migration")
        manager.write("c\r")
        assert "PID=" in wait(first, "PID=")
        clients = [p for p in psutil.process_iter(["exe"])
                   if p.info["exe"] and Path(p.info["exe"]) == root / "codex.exe"]
        assert len(clients) == 1, "Expected one isolated fixture client before exit"
        (project / "exit-test").touch()
        clients[0].wait(timeout=8)
        # Quit the fallback itself before closing the wrapper PTY.
        other.write("q")
        fallback.wait(timeout=5)
        for t in terminals:
            if t.isalive():
                t.close(force=True)

        def upgrade(*args):
            with tempfile.TemporaryFile() as output:
                result = subprocess.run([after, "--upgrade-host", *args], env=env, cwd=root,
                                        stdout=output, stderr=subprocess.STDOUT, timeout=20)
                if result.returncode:
                    output.seek(0)
                    raise RuntimeError(f"upgrade {args} exited {result.returncode}: "
                                       + output.read().decode("utf-8", "replace")[-2400:])
        upgrade("--check")
        upgrade()
        t = launch(after)
        wait(t, "Viewport")
        wait(t, "UpgradeQA")
        diagnosis = subprocess.check_output([after, "--diagnose"], cwd=root, env=env,
                                            encoding="utf-8", errors="replace", timeout=10)
        if "Running host version:" in diagnosis:
            assert f"Running host version: {after.parent.name}" in diagnosis.splitlines(), diagnosis
        assert "Host: compatible" in diagnosis, diagnosis
        with closing(sqlite3.connect(db)) as conn:
            rows = conn.execute("SELECT info,saved,was_running FROM conversations").fetchall()
            assert len(rows) == 1 and rows[0][1:] == (None, 0), rows
            stopped = json.loads(rows[0][0])
            assert stopped["starts_new"] and stopped["id"] == original_id
            for field in ("id", "cwd", "kind", "name", "secretary"):
                assert stopped[field] == original_row[field], field
        print("PASS fallback, blocked client kept alive, manual exit, one stopped entry")
        # Seed only this disposable host with two failed entries, one repairable.
        with closing(sqlite3.connect(db)) as conn, conn:
            for n in (1, 2):
                item = json.loads(rows[0][0])
                item.update(id=f"native-test{n}", starts_new=False)
                sid = f"019b1234-5678-7000-8000-00000000000{n}"
                log = f"2026/12/10/rollout-2026-12-10T00-00-00-{sid}.jsonl"
                if n == 1:
                    path = root / "codex" / "sessions" / log
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(json.dumps({"type": "session_meta", "payload": {
                        "id": sid, "cwd": str(project), "source": "cli"}}) + "\n")
                key = dict(client="codex", id=sid, log=log)
                conn.execute("INSERT INTO conversations(id,info,saved,was_running,problem) VALUES(?,?,?,?,?)",
                             (item["id"], json.dumps(item), json.dumps(key), 1, "Recovery failed: fixture"))
        (project / "exit-test").unlink()
        recovery = launch(after, "--recovery")
        wait(recovery, "2 retryable")
        recovery.write("3\r")
        wait(recovery, "Saved conversation changed")
        recovery.write("f\r")
        wait(recovery, "1 live | 1 retryable")
        with closing(sqlite3.connect(db)) as conn:
            issues = dict(conn.execute("SELECT id,problem FROM conversations"))
            assert not issues["native-test1"] and issues["native-test2"] not in ("", "Recovery failed: fixture")
            bindings = {k: json.loads(v)["id"] for k, v in conn.execute(
                "SELECT id,saved FROM conversations WHERE saved IS NOT NULL")}
            assert bindings == {f"native-test{n}": f"019b1234-5678-7000-8000-00000000000{n}"
                                for n in (1, 2)}, bindings
        print("PASS individual retry and mixed batch recovery; registry identities preserved")
    finally:
        for t in terminals:
            if t.isalive():
                t.close(force=True)
        time.sleep(.6)
        for proc in psutil.process_iter(["exe"]):
            if proc.info["exe"] and Path(proc.info["exe"]) in (before, after, root / "codex.exe"):
                try:
                    proc.terminate()
                    proc.wait(5)
                except psutil.NoSuchProcess:
                    pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old")
    parser.add_argument("new")
    parser.add_argument("--compatible", action="store_true", help="Expect reuse without fallback")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="maid-upgrade-") as folder:
        exercise(Path(folder), args.old, args.new, compatible=args.compatible)
