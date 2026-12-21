"""Offline Codex stdio relay to the in-process MAID test hub."""
import json
from pathlib import Path
import sys
import time


root = Path(sys.argv[1])
for line in sys.stdin.buffer:
    if "id" not in json.loads(line):
        continue
    pending = root / "pending.tmp"
    pending.write_bytes(line)
    pending.rename(root / "request")
    response = root / "response"
    deadline = time.monotonic() + 15
    while not response.exists():
        if time.monotonic() >= deadline:
            raise TimeoutError("No offline hub response")
        time.sleep(0.01)
    data = response.read_bytes()
    response.unlink()
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()
