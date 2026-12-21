"""Local reviewer-side projection. Never accept evidence from chat text."""


def review_summary(task, *, evidence, events, lookup):
    """Use the authorized controller's verified evidence and same-owner host callbacks.

    Return only the latest disposition and round count. A partial event page,
    stale receipt or interrupted review must not imply approval.
    """
    unknown = {"review": "unknown"}
    try:
        chain = evidence(task)
        if not isinstance(chain, list) or not chain or chain[-1]["task"] != task:
            return unknown
        parent = None
        seen = set()
        for generation, row in enumerate(chain, 1):
            seq = row["seq"]
            if (type(seq) is not int or seq <= 0 or row["parent"] != parent
                    or type(row["generation"]) is not int or row["generation"] != generation):
                return unknown
            for field in ("task", "delivery", "event"):
                value = row[field]
                if not isinstance(value, str) or not value.strip() or (field, value) in seen:
                    return unknown
                seen.add((field, value))
            page = events(seq - 1)
            if (not page or type(page[0]["seq"]) is not int or page[0]["seq"] != seq
                    or page[0]["id"] != row["delivery"]):
                return unknown
            key = page[0]["key"]
            if not isinstance(key, str) or not key.strip():
                return unknown
            record = lookup(key)
            if (not record or record["key"] != key or record["id"] != row["delivery"]
                    or record["status"] != "done" or type(record["seq"]) is not int
                    or record["seq"] != seq or not isinstance(row["report"], dict)
                    or not row["report"] or record["report"] != row["report"]):
                return unknown
            phase = row["phase"]
            if generation < len(chain) and phase != "repair":
                return unknown
            if phase == "pending_review":
                if row["review"] is not None:
                    return unknown
            elif phase not in ("repair", "accepted") or row["review"]["verdict"] != (
                    "accept" if phase == "accepted" else "repair"):
                return unknown
            parent = row["task"]
        return {"review": phase, "rounds": len(chain)}
    except (KeyError, IndexError, TypeError, ValueError, OSError, RuntimeError):
        return unknown
