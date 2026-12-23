"""ConPTY mouse recovery check. Requires Windows, rustc, pywinpty and psutil."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

import psutil
import winpty


READ_SCREEN = r"""
import ctypes as c,sys
k=c.windll.kernel32
k.FreeConsole()
if not k.AttachConsole(int(sys.argv[1])):sys.exit(1)
k.CreateFileW.restype=c.c_void_p
h=c.c_void_p(k.CreateFileW('CONOUT$',0x80000000,3,None,3,0,None))
b=(c.c_short*11)()
if not k.GetConsoleScreenBufferInfo(h,c.byref(b)):sys.exit(2)
s=c.create_unicode_buffer(b[0]+1)
count=c.c_ulong()
for i in range(b[6],b[8]+1):
 if not k.ReadConsoleOutputCharacterW(h,s,b[0],c.c_uint(i<<16),c.byref(count)):sys.exit(3)
 print(s[:count.value].rstrip())
"""


def exercise(base, cycles):
    project = base / "work"
    project.mkdir()
    document = ("中" * 100 + "\n\n") * 20 + "before\n**TARGET42**\n" + "after\n" * 100
    for name in ("demo.html", "notes.md"):
        (project / name).write_text(document, encoding="utf-8")
    index = base / "projects.json"
    index.write_text(json.dumps({"projects": {"Viewport": {"repository": "work"}}}))
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("MAID", "SSH_", "AWO_", "CODEX_", "ANTHROPIC_", "OPENAI_"))}
    env.pop("NO_COLOR", None)  # Exercise color even under a monochrome CI parent.
    system = Path(env["SYSTEMROOT"])
    env.update(USERPROFILE=str(base), CODEX_HOME=str(base / "codex"), PYTHONUTF8="1",
               MAID_NO_UPDATE_CHECK="1", PATH=os.pathsep.join(map(str, (base, system / "System32", system))))
    exe = base / "maid.exe"
    term = winpty.PtyProcess.spawn([str(exe), "--index", str(index)], cwd=str(base),
                                   env=env, dimensions=(72, 270), backend=winpty.Backend.ConPTY)

    local_color = threading.Event()
    remote_color = threading.Event()

    def drain(term=term):
        try:
            tail = ""
            while chunk := term.read(32768):
                event, sgr = ((local_color, "38;2;95;215;135") if term is desktop
                              else (remote_color, "38;5;78"))
                if not event.is_set():
                    tail += chunk
                    if sgr + "m" in tail or sgr + ";" in tail:
                        event.set()
                    tail = tail[-24:]
        except (EOFError, OSError):
            pass

    desktop = term

    def until(label, term=term):
        end = time.monotonic() + 8
        while time.monotonic() < end:
            screen = subprocess.run([sys.executable, "-B", "-c", READ_SCREEN, str(term.pid)],
                                    env=env, capture_output=True, encoding="utf-8", timeout=4)
            if not screen.returncode and label in screen.stdout:
                return screen.stdout
            time.sleep(0.1)
        # Only include the isolated fixture's title and footer for diagnostics.
        rows = screen.stdout.splitlines()
        raise TimeoutError(f"{label}: rc={screen.returncode}, title={rows[:1]}, footer={rows[-1:]}")

    def tap(label, term=term):
        for y, line in enumerate(until(label, term).splitlines(), 1):
            if label in line:
                x = line.index(label) + 2
                term.write(f"\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m")
                return

    def client(width):
        label = f"Width={width} PID="
        return re.search(label + r"(\d+)", until(label))[1]

    try:
        threading.Thread(target=drain, daemon=True).start()
        until("Viewport")
        for key in ("\x1b[B", "n"):
            term.write(key)
            time.sleep(0.2)
        until("Start a new chat")
        for key in ("\x1b[C", "\r", "\r"):
            term.write(key)
            time.sleep(0.2)
        original = client(234)
        assert local_color.wait(2), "RGB chat prompt missing on desktop"
        tap("prompt")
        until("TYPING")
        submitted = project / "submitted.txt"
        term.write("local-")
        until("local-")
        phone = winpty.PtyProcess.spawn([str(exe), "--index", str(index)], cwd=str(base),
                                       env=dict(env, MAID_LOW_TRAFFIC="1"), dimensions=(40, 90),
                                       backend=winpty.Backend.ConPTY)
        try:
            threading.Thread(target=drain, args=(phone,), daemon=True).start()
            tap("codex", phone)
            until("prompt", phone)
            assert remote_color.wait(2), "RGB chat prompt not emitted as indexed color"
            phone.write("\r")
            until("READ ONLY", phone)
            phone.setwinsize(40, 52)
            tap(" Type ", phone)
            until("Take over", phone)
            until("TYPING")
            tap("Take over", phone)
            until("TYPING", phone)
            until("READ ONLY")
            local_color.clear()
            phone.write("“远程输入”")
            until("远程输入", phone)
            assert not submitted.exists(), "Draft submitted during remote takeover"
            term.write("\r")
            until("Take over")
            term.write("\x1b[17~")
            until("TYPING")
            until("READ ONLY", phone)
            assert local_color.wait(2), "Desktop lost RGB after remote handback"
            assert not submitted.exists(), "Draft submitted during local handback"
            term.write("-back")
            until("-back")
            term.write("\r")
            deadline = time.monotonic() + 5
            while not submitted.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            actual = submitted.read_text(encoding="utf-8")
            assert actual == "local-“远程输入”-back", ascii(actual)
            print("PASS: one intact Chinese draft across both input transfers")
            tap("Read only")
            until("READ ONLY")
            assert client(234) == original
            print("PASS: narrow remote tap, desktop F6 takeover and original client PID")
        finally:
            if phone.isalive():
                phone.close(force=True)
        def verify_source(name):
            header = f"Source / {name}   42"
            rows = until(header).splitlines()
            i = next(i for i, row in enumerate(rows) if header in row)
            assert "**TARGET42**" in rows[i + 1], rows[i:i + 2]

        tap("#L42")
        verify_source("notes.md")
        assert client(104) == original
        term.setwinsize(52, 200)
        until("Width=72 PID=")
        verify_source("notes.md")
        term.setwinsize(72, 270)
        assert client(104) == original
        verify_source("notes.md")
        term.write("\x1b")
        assert client(234) == original
        tap(":42:8")
        verify_source("demo.html")
        assert client(104) == original
        refresh = project / "refresh-test"
        refresh.touch()
        assert "demo.html" in until("READ-ONLY-UPDATE")
        refresh.unlink()
        flag = project / "exit-test"
        flag.touch()
        screen = until("Open recovery")
        flag.unlink()
        assert "CLIENT EXITED" in screen and "Read only" not in screen and "demo.html" in screen
        tap("[New chat]")
        restarted = client(234)
        assert restarted != original
        for cycle in range(1, cycles + 1):
            process = psutil.Process(int(restarted))
            assert Path(process.exe()) == base / "codex.exe"
            tap("prompt")
            until("TYPING")
            term.write("\x03")
            try:
                screen = until("CLIENT EXITED")
            except TimeoutError as exc:
                state = "still running" if process.is_running() else "terminated"
                raise TimeoutError(f"Ctrl+C cycle {cycle}: client {state}; {exc}") from exc
            assert not process.is_running(), "Recovery displayed for a live client"
            assert "READ ONLY" not in screen.upper() and "TYPING" not in screen
            # The fixture has no saved conversation. Ctrl+C recovery must
            # distinguish a new chat from resuming a verified history.
            assert "No verified history" in screen and "[S Use Shell]" in screen
            tap("[R New chat]")
            previous, restarted = restarted, client(234)
            assert restarted != previous
    finally:
        if term.isalive():
            term.close(force=True)
        for process in psutil.process_iter(["name", "exe"]):
            if process.info["exe"] and Path(process.info["exe"]) in (exe, base / "codex.exe"):
                try:
                    process.terminate()
                    process.wait(5)
                except psutil.NoSuchProcess:
                    pass


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", type=Path)
    parser.add_argument("--cycles", type=int, default=1)
    args = parser.parse_args()
    if args.cycles < 1:
        parser.error("--cycles must be positive")
    folder = tempfile.TemporaryDirectory(prefix="maid-reader-")
    root = Path(folder.name)
    try:
        shutil.copy2(args.exe, root / "maid.exe")
        subprocess.run(["rustc", str(Path(__file__).with_name("reader_exit_fixture.rs").resolve()),
                        "-o", "codex.exe"], cwd=root, check=True)
        exercise(root, args.cycles)
    finally:
        # ConPTY can hold its working directory briefly after the client exits.
        deadline = time.monotonic() + 5
        while True:
            try:
                folder.cleanup()
                break
            except PermissionError as exc:
                if exc.winerror != 32 or time.monotonic() >= deadline:
                    raise
                time.sleep(0.1)
    print(f"PASS: live reader updates, split restart, Ctrl+C and mouse New chat ({args.cycles} cycles)")


if __name__ == "__main__":
    main()
