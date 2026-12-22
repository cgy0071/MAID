"""Local reviewer-side projection. Never accept evidence from chat text."""


def review_snapshot(snapshot, assignments, *, evidence, events, lookup):
    """Enrich a host snapshot with controller-local (window, delivery) -> task links."""
    reviews = {}
    chains = {}
    successors = {}
    for row in snapshot["windows"]:
        if row["secretary"]:
            continue
        progress = row["progress"]
        for item in progress.get("recent_incoming", []):
            if item.get("mode") != "awo" or item.get("status") != "done":
                continue
            pair = progress["window"], item["id"]
            if pair in assignments and pair not in reviews:
                links = []
                reviews[pair] = _review_summary(assignments[pair], evidence=evidence,
                                                events=events, lookup=lookup, expected=pair, links=links)
                if links:
                    chains[pair] = links
                    _, task, seq, event = links[-1]
                    reviews[pair]["evidence"] = dict(task=task, receipt_seq=seq, event=event,
                                                     generation=len(links))
    # A repair has one successor. Include intermediate links even when a
    # previous round has already fallen out of the recent-window snapshot.
    for links in chains.values():
        for previous, following in zip(links, links[1:]):
            successors.setdefault(previous[0], set()).add(following[0])
    # Incoming records may be newest first. Check shorter chains first so a
    # disputed intermediate round cannot validate a later repair.
    for pair, links in sorted(chains.items(), key=lambda item: len(item[1])):
        if len(links) < 2:
            continue
        for index, (ancestor, task, _, _) in enumerate(links[:-1], 1):
            if len(successors[ancestor]) != 1 or (ancestor in assignments and assignments[ancestor] != task):
                reviews[pair] = {"review": "unknown"}
                break
            # Older rounds may be outside the host's recent history. When
            # visible, their independent evidence must agree with this chain.
            if ancestor in reviews and (
                    reviews[ancestor]["review"] != "repair"
                    or reviews[ancestor]["rounds"] != index
                    or chains.get(ancestor) != links[:index]):
                reviews[pair] = {"review": "unknown"}
                break
    # Keep the historical verdict. Only retire its reminder when the next
    # round is independently visible, verified and unambiguous.
    for parent, children in successors.items():
        if reviews.get(parent, {}).get("review") == "repair" and len(children) == 1:
            child = next(iter(children))
            if reviews.get(child, {}).get("review", "unknown") != "unknown":
                reviews[parent]["successor"] = child
    return dict(snapshot, reviews=reviews)


def review_summary(task, *, evidence, events, lookup, expected=None):
    return _review_summary(task, evidence=evidence, events=events, lookup=lookup,
                           expected=expected, links=[])


def _review_summary(task, *, evidence, events, lookup, expected, links):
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
        previous_seq = 0
        verified = []
        for generation, row in enumerate(chain, 1):
            seq = row["seq"]
            # The host assigns a global increasing receipt sequence. Unrelated
            # tasks may fill gaps, but a repair cannot precede its parent.
            if (type(seq) is not int or not previous_seq < seq < 2**63 or row["parent"] != parent
                    or type(row["generation"]) is not int or row["generation"] != generation):
                return unknown
            previous_seq = seq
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
            if not isinstance(key, str) or not key.strip() or ("key", key) in seen:
                return unknown
            seen.add(("key", key))
            record = lookup(key)
            if expected is not None and generation == len(chain):
                if (record["to"]["session_id"], row["delivery"]) != expected:
                    return unknown
            if expected is not None:
                window = record["to"]["session_id"]
                if not isinstance(window, str) or not window.strip():
                    return unknown
                verified.append(((window, row["delivery"]), row["task"], seq, row["event"]))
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
        links.extend(verified)
        return {"review": phase, "rounds": len(chain)}
    except (KeyError, IndexError, TypeError, ValueError, OSError, RuntimeError):
        return unknown
