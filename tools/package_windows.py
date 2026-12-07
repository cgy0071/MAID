"""Package the Windows build from an explicit allowlist; never copy a user profile."""
import hashlib
import json
import subprocess
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
crate = root / "workbench"
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"],
    cwd=crate))
app = next(p for p in meta["packages"] if p["id"] == meta["resolve"]["root"])
exe = Path(meta["target_directory"]) / "release" / "maid.exe"
version = app["version"]
if subprocess.check_output([str(exe), "--version"], text=True).strip() != f"MAID {version}":
    raise SystemExit("Executable version does not match Cargo metadata")
dst = root / "dist"
dst.mkdir(exist_ok=True)
archive = dst / f"MAID-{version}-windows-x64.zip"
with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, strict_timestamps=False) as z:
    for source, name in [(exe, "maid.exe"), (root/"LICENSE","LICENSE"),
                         (root/"docs/windows-workbench.md","START-HERE.md"),
                         (root/"docs/windows-workbench.zh-CN.md","START-HERE.zh-CN.md")]:
        z.write(source, name)
    for p in meta["packages"]:
        if p["id"] == app["id"]:
            continue
        folder = Path(p["manifest_path"]).parent
        notices = sorted({f for pattern in ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*") for f in folder.glob(pattern) if f.is_file()})
        prefix = f"licenses/{p['name']}-{p['version']}/"
        z.writestr(prefix + "package.txt", f"{p['name']} {p['version']}\n{p['license']}\n{p.get('repository') or ''}\n")
        for f in notices:
            z.write(f, prefix + f.name)
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
archive.with_suffix(".sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
print(archive.name, digest)
