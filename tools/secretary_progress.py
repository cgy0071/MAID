"""Local-only progress report. Never forward identifiers to private channels."""
import json
import sys

from secretary_channel import _task_records


def progress_report(snapshot):
    """Read workspace_status(progress=true), optionally enriched by review_snapshot."""
    windows = {}
    for row in snapshot["windows"]:
        if row["secretary"]:
            continue
        progress = row["progress"]
        window = progress["window"]
        if not isinstance(window, str) or not window.strip() or window in windows:
            raise ValueError("Missing or duplicate window identity")
        windows[window] = row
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
        successor = None
        if mode == "awo" and status == "done":
            # Only in-memory controller projections have tuple keys. Neither
            # the client's text nor a JSON field can certify a verdict.
            review = snapshot.get("reviews", {}).get((window, delivery), {})
            if review.get("review") in ("pending_review", "repair", "accepted"):
                phase = review["review"]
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
        if successor:
            result[-1].update(next_step="none", successor_window=successor[0],
                              successor_delivery=successor[1])
    return result


if __name__ == "__main__":
    # Raw JSON has no trusted reviewer projection. Keep reviews unknown.
    snapshot = json.load(sys.stdin.buffer)
    snapshot.pop("reviews", None)
    print(json.dumps(progress_report(snapshot), indent=2))
