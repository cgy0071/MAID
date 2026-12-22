"""Local-only progress report. Never forward identifiers to private channels."""
import argparse
import json
import sys

from secretary_channel import _task_records


def _windows(snapshot):
    windows = {}
    for row in snapshot["windows"]:
        if row["secretary"]:
            continue
        progress = row["progress"]
        window = progress["window"]
        if not isinstance(window, str) or not window.strip() or window in windows:
            raise ValueError("Missing or duplicate window identity")
        windows[window] = row
    return windows


def progress_report(snapshot):
    """Read workspace_status(progress=true), optionally enriched by review_snapshot."""
    return _deliveries(snapshot, _windows(snapshot))


def _deliveries(snapshot, windows):
    result = []
    for window, delivery, mode, status in _task_records(list(windows.values())):
        row = windows[window]
        progress = row["progress"]
        if status not in ("queued", "sent", "done", "failed", "cancelled"):
            status = "unknown"
        reasons = {item.get("reason", "") for item in progress["recent_incoming"]
                   if item.get("id") == delivery and item.get("mode") == mode}
        if len(reasons) != 1:
            raise ValueError("Conflicting delivery reasons")
        phase = "unknown"
        evidence = None
        successor = None
        if mode == "awo" and status == "done":
            # Only in-memory controller projections have tuple keys. Neither
            # the client's text nor a JSON field can certify a verdict.
            review = snapshot.get("reviews", {}).get((window, delivery), {})
            if review.get("review") in ("pending_review", "repair", "accepted"):
                phase = review["review"]
                evidence = review.get("evidence")
                if phase == "repair":
                    successor = review.get("successor")
        action = {"queued": "check_blocker", "sent": "wait_for_receipt",
                  "failed": "inspect_failure", "cancelled": "none"}.get(status, "verify")
        if status == "done":
            action = {"pending_review": "await_reviewer", "repair": "check_linked_repair",
                      "accepted": "none"}.get(phase, "verify_review")
        result.append(dict(project=row.get("folder"), owner=row.get("role") or row.get("name"),
                           window=window, delivery=delivery, mode=mode,
                           status="replied" if status == "done" else status,
                           reason=reasons.pop(), review=phase, next_step=action))
        if evidence:
            result[-1]["review_evidence"] = evidence.copy()
        if successor:
            result[-1].update(next_step="none", successor_window=successor[0],
                              successor_delivery=successor[1])
    return result


def handoff_report(snapshot):
    """Keep current window notes separate from evidence about individual deliveries."""
    windows = _windows(snapshot)
    grouped = {window: [] for window in windows}
    for delivery in _deliveries(snapshot, windows):
        grouped[delivery["window"]].append(delivery)
    result = []
    for window, row in windows.items():
        progress = row["progress"]
        deliveries = grouped[window]
        result.append(dict(
            project=row.get("folder"), window=window, owner=row.get("role") or row.get("name"),
            alive=row.get("alive"), activity=row.get("activity"), input_held=row.get("input_held"),
            message_blocker=progress.get("message_blocker"),
            notes=dict(task=progress.get("task", ""), handoff=progress.get("handoff", "")),
            recent_tasks=deliveries,
            evidence="recent_incoming" if deliveries else "no_recent_task_evidence",
        ))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--handoff", action="store_true",
                        help="Include local task and handoff notes for every non-secretary window")
    args = parser.parse_args()
    # Raw JSON has no trusted reviewer projection. Keep reviews unknown.
    snapshot = json.load(sys.stdin.buffer)
    snapshot.pop("reviews", None)
    report = handoff_report if args.handoff else progress_report
    print(json.dumps(report(snapshot), indent=2, ensure_ascii=not args.handoff))
