"""Prepare an isolated desktop/UU test from a locally built Windows ZIP."""
import argparse
import hashlib
import io
from pathlib import Path
import subprocess
import zipfile


def prepare(archive, root):
    data = archive.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if archive.with_suffix(".sha256").read_text("ascii").strip() != f"{digest}  {archive.name}":
        raise ValueError("Archive checksum mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as package:
        if package.namelist().count("maid.exe") != 1:
            raise ValueError("Expected one root maid.exe")
        exe = package.read("maid.exe")
    root.mkdir()
    (root / "profile/codex").mkdir(parents=True)
    project = root / "work"
    project.mkdir()
    (project / "notes.md").write_text("Offline preview\n\n" * 20 + "\n**TARGET42**\n", encoding="utf-8")
    (root / "projects.json").write_text('{"projects":{"UU offline test":{"repository":"work"}}}', encoding="ascii")
    (root / "maid-install.json").write_text('{"index":"projects.json"}', encoding="ascii")
    (root / "maid.exe").write_bytes(exe)
    fixture = Path(__file__).with_name("reader_exit_fixture.rs").resolve()
    subprocess.run(["rustc", "--cfg", "manual_remote", str(fixture), "-o", "codex.exe"], cwd=root, check=True)
    for filename, mode in (("Try-MAID.cmd", "0"), ("Try-UU.cmd", "1")):
        script = f"""@echo off
setlocal DisableDelayedExpansion
cd /d "%~dp0" || exit /b 1
if not exist codex.exe exit /b 1
if not exist projects.json exit /b 1
for %%P in (MAID_ CODEX_ AWO_ OPENAI_ ANTHROPIC_ GEMINI_ AGY_) do for /f "tokens=1 delims==" %%K in ('set %%P 2^>nul') do set "%%K="
set "PATH=%~dp0;%SystemRoot%\\System32;%SystemRoot%"
set "USERPROFILE=%~dp0profile"
set "CODEX_HOME=%~dp0profile\\codex"
set "MAID_NO_UPDATE_CHECK=1"
set "MAID_LOW_TRAFFIC={mode}"
set "NO_COLOR="
"%~dp0maid.exe" --index "%~dp0projects.json"
"""
        (root / filename).write_bytes(script.replace("\n", "\r\n").encode("ascii"))
    print(root, digest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("new_directory", type=Path)
    args = parser.parse_args()
    prepare(args.archive, args.new_directory)
