"""Build and package the Windows release without embedding machine-local paths."""
import hashlib
import json
import os
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CRATE = ROOT / "workbench"


def path_spellings(path):
    # Cargo and rustc may use either separator in source locations.
    paths = {str(path.absolute()), str(path.resolve())}
    return sorted({value.replace("\\", "/") for value in paths}
                  | {value.replace("/", "\\") for value in paths})


def release_roots(metadata):
    return [
        ("user profile", Path.home(), "/maid/build-user"),
        ("rustup home", Path(os.environ.get("RUSTUP_HOME") or Path.home() / ".rustup"), "/maid/toolchain"),
        ("Cargo home", Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo"), "/maid/dependencies"),
        ("source checkout", ROOT, "/maid/source"),
        ("build directory", Path(metadata["target_directory"]), "/maid/build"),
    ]


def release_environment(roots):
    # CARGO_ENCODED_RUSTFLAGS takes precedence over .cargo/config.toml.
    flags = ["-C", "target-feature=+crt-static"]
    mappings = [(source, replacement) for _, path, replacement in roots
                for source in path_spellings(path)]
    for source, replacement in sorted(mappings, key=lambda pair: len(pair[0])):
        flags.extend(["--remap-path-prefix", f"{source}={replacement}"])
    return {**os.environ, "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}


def verify_content(data, name, roots):
    if name.startswith(("START-HERE", "secretary-guide")) and name.endswith(".md"):
        text = data.decode("utf-8")
        if "???" in text or "\ufffd" in text:
            raise SystemExit(f"Refusing to package {name}: damaged guide text")
    data = data.lower()
    for label, path, _ in roots:
        for value in path_spellings(path):
            if any(value.lower().encode(encoding) in data
                   for encoding in ("utf-8", "utf-16-le")):
                raise SystemExit(f"Refusing to package {name}: embedded local {label} path")


def package_contents(exe, app, dependencies):
    if "-" in app["version"]:
        preview = b'@echo off\r\nsetlocal DisableDelayedExpansion\r\nset MAID_CODEX_COPY_ON_SELECT=1\r\nset CLAUDE_CODE_NO_FLICKER=1\r\n'
        yield "MAID-Preview.cmd", preview + (
            b'if not defined MAID_PROJECT_INDEX if not defined MAID_WORKBENCH_CONFIG if not exist "%~dp0maid-install.json" '
            b'set "MAID_PROJECT_INDEX=%LOCALAPPDATA%\\MAID\\workbench\\maid-data\\projects.json"\r\n'
            b'"%~dp0maid.exe" %*\r\nexit /b %errorlevel%\r\n'
        )
        yield "MAID-Demo.cmd", preview + b'"%~dp0maid.exe" --demo\r\n'
    for name in ("docs/roadmap.zh-CN.md", "docs/project-skills.zh-CN.md",
                 "skills/maid-project-files/SKILL.md", "skills/maid-project-files/agents/openai.yaml"):
        yield name, (ROOT / name).read_bytes()
    for source, name in (
        (exe, "maid.exe"),
        (ROOT / "skills/maid-workbench/SKILL.md", "skills/maid-workbench/SKILL.md"),
        (ROOT / "skills/maid-workbench/agents/openai.yaml", "skills/maid-workbench/agents/openai.yaml"),
        (ROOT / "workbench/src/secretary-guide.en.md", "secretary-guide.en.md"),
        (ROOT / "workbench/src/secretary-guide.zh-CN.md", "secretary-guide.zh-CN.md"),
        (ROOT / "LICENSE", "LICENSE"),
        (ROOT / "docs/windows-workbench.md", "START-HERE.md"),
        (ROOT / "docs/windows-workbench.zh-CN.md", "START-HERE.zh-CN.md"),
    ):
        data = source.read_bytes()
        if name.startswith("START-HERE"):
            # These documents move from docs/ to the ZIP root, without the repository.
            base = b"https://github.com/cgy0071/MAID/blob/main/"
            data = data.replace(b"](../install.ps1)", b"](" + base + b"install.ps1)")
            for doc in (b"roadmap.zh-CN.md", b"project-skills.zh-CN.md"):
                data = data.replace(b"](" + doc + b")", b"](docs/" + doc + b")")
        yield name, data
    for package in dependencies:
        if package["id"] == app["id"]:
            continue
        folder = Path(package["manifest_path"]).parent
        notices = sorted({f for pattern in ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*")
                          for f in folder.glob(pattern) if f.is_file()})
        prefix = f"licenses/{package['name']}-{package['version']}/"
        notice = f"{package['name']} {package['version']}\n{package['license']}\n{package.get('repository') or ''}\n"
        yield prefix + "package.txt", notice.encode("utf-8")
        for source in notices:
            yield prefix + source.name, source.read_bytes()


def main():
    target = "x86_64-pc-windows-msvc"
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
        cwd=CRATE))
    roots = release_roots(meta)
    # Apply deterministic linking only to MAID, not to dependency build scripts.
    subprocess.run(["cargo", "rustc", "--bin", "maid", "--release", "--locked", "--target", target,
                    "--", "-C", "link-arg=/Brepro"],
                   cwd=CRATE, env=release_environment(roots), check=True)
    app = next(p for p in meta["packages"] if p["id"] == meta["resolve"]["root"])
    exe = Path(meta["target_directory"]) / target / "release" / "maid.exe"
    version = app["version"]
    if subprocess.check_output([str(exe), "--version"], text=True).strip() != f"MAID {version}":
        raise SystemExit("Executable version does not match Cargo metadata")

    entries = list(package_contents(exe, app, meta["packages"]))
    for name, data in entries:
        verify_content(data, name, roots)

    dst = ROOT / "dist"
    dst.mkdir(exist_ok=True)
    archive = dst / f"MAID-{version}-windows-x64.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as zip_file:
        for name, data in entries:
            # ZipInfo uses a fixed DOS epoch instead of the packaging machine's clock.
            zip_file.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_suffix(".sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
    print(archive.name, digest)


if __name__ == "__main__":
    main()
