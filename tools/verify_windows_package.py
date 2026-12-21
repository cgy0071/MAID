"""Validate a locally built portable archive and exercise it outside the source tree."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile


def verify(archive):
    archive = archive.resolve()
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    if archive.with_suffix(".sha256").read_text("ascii").strip() != f"{digest}  {archive.name}":
        raise ValueError("Archive name or SHA-256 mismatch")
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("MAID_", "AWO_", "CODEX_", "OPENAI_", "ANTHROPIC_"))}
    env["MAID_NO_UPDATE_CHECK"] = "1"
    with tempfile.TemporaryDirectory(prefix="maid package ") as tmp:
        root = Path(tmp)
        with zipfile.ZipFile(archive) as package:
            package.extractall(root)
        exe = root / "maid.exe"
        options = dict(cwd=root, env=env, timeout=60, check=True)
        version = subprocess.run([exe, "--version"], stdout=subprocess.PIPE,
                                 text=True, **options).stdout.strip()
        if not version.startswith("MAID ") or archive.name != f"MAID-{version[5:]}-windows-x64.zip":
            raise ValueError("Portable version mismatch")
        for probe in ("pty", "m2", "m3", "m4-send", "m4-queue"):
            subprocess.run([exe, f"--{probe}-smoke"], **options)
    print(f"Verified {archive.name} {digest}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    verify(parser.parse_args().archive)
