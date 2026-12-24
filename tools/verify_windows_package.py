"""Validate a locally built portable archive and exercise it outside the source tree."""
import argparse
import hashlib
import os
import posixpath
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile
from urllib.parse import unquote, urlsplit


def verify_documents(package):
    """Check the portable layout, where the two start guides move to the root."""
    names = set()
    windows_names = set()
    for name in package.namelist():
        key = name.replace("\\", "/").casefold()
        if key in windows_names:
            raise ValueError(f"Duplicate Windows package entry: {name}")
        windows_names.add(key)
        names.add(name)
    required = {"LICENSE", "START-HERE.md", "START-HERE.zh-CN.md", "secretary-guide.en.md",
                "secretary-guide.zh-CN.md", "docs/roadmap.zh-CN.md", "docs/project-skills.zh-CN.md"}
    for skill in ("maid-workbench", "maid-project-files"):
        required.update({f"skills/{skill}/SKILL.md", f"skills/{skill}/agents/openai.yaml"})
    for name in sorted(required):
        if name not in names or not package.read(name).strip():
            raise ValueError(f"Missing or empty portable document: {name}")
        text = package.read(name).decode("utf-8")
        if text.startswith("\ufeff") or "\ufffd" in text or "\x00" in text:
            raise ValueError(f"Invalid portable document encoding: {name}")
        if not name.endswith(".md"):
            continue
        for link in re.findall(r"\]\(([^)\s]+)\)", text):
            url = urlsplit(link)
            if url.scheme in ("https", "http", "mailto") or not url.path:
                continue
            target = posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(url.path)))
            if url.scheme or url.netloc or target not in names:
                raise ValueError(f"Broken portable link in {name}: {link}")


def verify_launchers(package, version):
    """Check channel-specific entry points without starting a workbench."""
    expected = {"MAID-Preview.cmd", "MAID-Demo.cmd"} if "-" in version else set()
    scripts = [name for name in package.namelist() if name.lower().endswith((".cmd", ".bat"))]
    if sorted(scripts) != sorted(expected):
        raise ValueError(f"Wrong launchers for MAID {version}: {scripts}")
    for name in expected:
        lines = package.read(name).decode("ascii").splitlines()
        args = "--demo" if name == "MAID-Demo.cmd" else "%*"
        commands = [line.strip() for line in lines if "maid.exe" in line.lower()]
        if commands != [f'"%~dp0maid.exe" {args}']:
            raise ValueError(f"Incorrect launch mode: {name}")


def verify(archive, *, reader_exit=False, release_tag=None):
    archive = archive.resolve()
    if release_tag is not None:
        if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-rc\.[0-9]+)?", release_tag):
            raise ValueError(f"Unsupported MAID release tag: {release_tag!r}")
        if archive.name != f"MAID-{release_tag[1:]}-windows-x64.zip":
            raise ValueError(f"Release tag {release_tag} does not match {archive.name}")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    if archive.with_suffix(".sha256").read_text("ascii").strip() != f"{digest}  {archive.name}":
        raise ValueError("Archive name or SHA-256 mismatch")
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("MAID_", "AWO_", "CODEX_", "OPENAI_", "ANTHROPIC_"))}
    env["MAID_NO_UPDATE_CHECK"] = "1"
    with tempfile.TemporaryDirectory(prefix="maid package ") as tmp:
        root = Path(tmp)
        with zipfile.ZipFile(archive) as package:
            verify_documents(package)
            verify_launchers(package, archive.name.removeprefix("MAID-").removesuffix("-windows-x64.zip"))
            package.extractall(root)
        exe = root / "maid.exe"
        options = dict(cwd=root, env=env, timeout=60, check=True)
        version = subprocess.run([exe, "--version"], stdout=subprocess.PIPE,
                                 text=True, **options).stdout.strip()
        if not version.startswith("MAID ") or archive.name != f"MAID-{version[5:]}-windows-x64.zip":
            raise ValueError("Portable version mismatch")
        for language in ("zh-CN", "en"):
            guide = (root / f"secretary-guide.{language}.md").read_bytes()
            embedded = subprocess.run([exe, "--secretary-guide", language],
                                      stdout=subprocess.PIPE, **options).stdout
            if not guide.strip() or embedded != guide:
                raise ValueError(f"Portable and embedded secretary guides differ: {language}")
        for probe in ("pty", "m2", "m3", "m4-send", "m4-queue"):
            try:
                subprocess.run([exe, f"--{probe}-smoke"], stderr=subprocess.PIPE, **options)
            except subprocess.CalledProcessError as error:
                detail = error.stderr.decode("utf-8", "replace").strip()
                raise SystemExit(f"{probe} smoke failed ({error.returncode}): {detail}") from None
        if reader_exit:
            probe = Path(__file__).resolve().with_name("check_reader_exit.py")
            subprocess.run([sys.executable, "-B", "-X", "utf8", probe, exe, "--cycles", "3"],
                           cwd=root, env=env, check=True, timeout=180)
    print(f"Verified {archive.name} {digest}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    parser.add_argument("--release-tag", help="Require the exact stable or preview tag, including v")
    parser.add_argument("--reader-exit", action="store_true",
                        help="Exercise ConPTY reader and exit recovery (rustc, pywinpty, psutil)")
    args = parser.parse_args()
    verify(args.archive, reader_exit=args.reader_exit, release_tag=args.release_tag)
