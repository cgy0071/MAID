"""Read one existing native-workbench task receipt without starting a host."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys


def observe(database, task_id, expected=None):
    uri = database.resolve(strict=True).as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True, timeout=1)) as db:
        row = db.execute(
            "SELECT status, reply_summary FROM tasks WHERE task_id = ?", (task_id,)
        ).fetchone()
    if row is None:
        raise ValueError("Task not found in the selected ledger.")
    status, summary = row
    result = {"task_id": task_id, "status": status}
    if expected is not None:
        result["matched"] = status == "done" and summary == expected
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("database", type=Path, help="Existing window-tasks.sqlite3")
    parser.add_argument("task_id", help="Original task ID")
    parser.add_argument("--expect", help="Compare the exact reply without printing its text")
    args = parser.parse_args(argv)
    try:
        result = observe(args.database, args.task_id, args.expect)
    except (OSError, ValueError, sqlite3.Error) as exc:
        print(f"Cannot read receipt: {exc}", file=sys.stderr)
        return 2
    print(json.dumps(result))
    if result["status"] in ("queued", "sent"):
        return 3
    return 0 if result["status"] == "done" and result.get("matched", True) else 1


if __name__ == "__main__":
    raise SystemExit(main())
