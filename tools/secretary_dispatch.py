"""Offline direct-task contract. No live transport, credentials or terminal input."""
import sqlite3
from uuid import uuid4

from secretary_channel import authorize, check_peer, context_ready


def initialize(db):
    db.execute("""CREATE TABLE IF NOT EXISTS direct_attempts (
        confirmation TEXT PRIMARY KEY REFERENCES previews(confirmation),
        dispatch_key TEXT UNIQUE NOT NULL,
        delivery TEXT UNIQUE)""")
    db.execute("""CREATE TABLE IF NOT EXISTS sent_attempts (
        delivery TEXT PRIMARY KEY REFERENCES direct_attempts(delivery))""")
    db.execute("""CREATE TABLE IF NOT EXISTS terminal_attempts (
        delivery TEXT PRIMARY KEY REFERENCES direct_attempts(delivery),
        outcome TEXT NOT NULL CHECK(outcome IN ('cancelled','failed','done')))""")
    db.execute("""CREATE TABLE IF NOT EXISTS receipt_events (
        delivery TEXT PRIMARY KEY REFERENCES direct_attempts(delivery),
        seq INTEGER NOT NULL, claimed INTEGER NOT NULL DEFAULT 0)""")
    db.execute("""CREATE TABLE IF NOT EXISTS local_rejections (
        confirmation TEXT PRIMARY KEY REFERENCES previews(confirmation),
        reason TEXT NOT NULL, rejected_at INTEGER NOT NULL)""")


def _verified(db, peer, binding, current, confirmation):
    check_peer(peer)
    row = db.execute("""
        SELECT t.project,t.window,t.role,t.generation,p.body,p.output,p.expires,
               a.dispatch_key,a.delivery
        FROM previews p JOIN draft_targets t ON p.target=t.id
        JOIN bindings b USING(binding)
        LEFT JOIN direct_attempts a USING(confirmation)
        WHERE p.confirmation=? AND b.binding=? AND b.active=1 AND t.active=1
          AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?""",
        (confirmation, binding, peer.channel, peer.account, peer.sender, peer.chat)).fetchone()
    if not row or row[:4] != current:
        raise PermissionError("Private chat or target instance changed")
    return row[4:]


def pending_local(db, peer, binding, current, *, now):
    """Local review only. Use a trusted live identity, never private message fields."""
    check_peer(peer)
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    rows = db.execute("""
        SELECT p.confirmation,p.body,p.output,p.expires
        FROM previews p JOIN draft_targets t ON p.target=t.id
        JOIN bindings b USING(binding)
        WHERE b.binding=? AND b.active=1 AND t.active=1
          AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?
          AND (t.project,t.window,t.role,t.generation)=(?,?,?,?)
          AND p.confirmation IS NOT NULL AND p.expires>?
          AND NOT EXISTS (SELECT 1 FROM direct_attempts a WHERE a.confirmation=p.confirmation)
          AND NOT EXISTS (SELECT 1 FROM local_rejections x WHERE x.confirmation=p.confirmation)
        ORDER BY p.expires,p.rowid""",
        (binding, peer.channel, peer.account, peer.sender, peer.chat, *current, now))
    return [dict(confirmation=cid, body=body, output=output, expires=expires)
            for cid, body, output, expires in rows]


def reject_local(db, peer, binding, current, confirmation, *, now, reason):
    """Owner-only local rejection. It permanently prevents dispatch for this confirmation."""
    check_peer(peer)
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    reason = reason.strip()
    if not reason or len(reason) > 500:
        raise ValueError("Provide a short rejection reason")
    with db:
        db.execute("BEGIN IMMEDIATE")
        _, _, expires, key, _ = _verified(db, peer, binding, current, confirmation)
        if key:
            raise ValueError("Task was already approved")
        if now >= expires:
            raise ValueError("Expired draft")
        if db.execute("SELECT 1 FROM local_rejections WHERE confirmation=?", (confirmation,)).fetchone():
            raise ValueError("Already rejected")
        db.execute("INSERT INTO local_rejections VALUES(?,?,?)",
                   (confirmation, reason, now))
        db.execute("""UPDATE replies SET state='superseded'
                      WHERE state='pending' AND request IN (
                        SELECT i.request FROM inbox i JOIN preview_events e USING(binding,event)
                        JOIN previews p ON p.id=e.preview
                        WHERE i.binding=? AND e.kind='confirm' AND p.confirmation=?)""",
                   (binding, confirmation))
    return {"confirmation": confirmation, "status": "rejected", "reason": reason}


def approve_local(db, peer, binding, current, confirmation, *, now, queue):
    """Owner-only, one confirmed draft. The test queue must verify target at enqueue."""
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    with db:
        db.execute("BEGIN IMMEDIATE")
        body, output, expires, key, _ = _verified(db, peer, binding, current, confirmation)
        fresh = key is None
        if fresh:
            if db.execute("SELECT 1 FROM local_rejections WHERE confirmation=?", (confirmation,)).fetchone():
                raise ValueError("Draft rejected locally")
            if now >= expires:
                raise ValueError("Expired draft")
            key = uuid4().hex
            # Commit before contacting the queue. A crash here requires reconciliation.
            db.execute("INSERT INTO direct_attempts VALUES(?,?,NULL)", (confirmation, key))
            # Do not send a delayed "No task dispatched" after local approval.
            db.execute("""UPDATE replies SET state='superseded'
                WHERE state='pending' AND request IN (
                  SELECT i.request FROM inbox i JOIN preview_events e USING(binding,event)
                  JOIN previews p ON p.id=e.preview
                  WHERE i.binding=? AND e.kind='confirm' AND p.confirmation=?)""",
                       (binding, confirmation))
    if fresh:
        queue.enqueue(key=key, target=current, body=body, output=output)
    return reconcile(db, peer, binding, current, confirmation, queue=queue)


def reconcile(db, peer, binding, current, confirmation, *, queue):
    """Read the original key only. Absence is not proof of non-delivery."""
    _, _, _, key, _ = _verified(db, peer, binding, current, confirmation)
    if not key:
        raise PermissionError("No local approval")
    status = queue.lookup(key)
    with db:
        db.execute("BEGIN IMMEDIATE")
        _, _, _, original, delivery = _verified(db, peer, binding, current, confirmation)
        if original != key:
            raise ValueError("Unexpected dispatch key")
        if status is None:
            return dict(key=key, delivery=delivery, status="unknown")
        identifier = _validate(status, key, current, delivery)
        _check_outcome(db, identifier, status["status"])
        db.execute("UPDATE direct_attempts SET delivery=? WHERE confirmation=?",
                   (identifier, confirmation))
        result = dict(key=key, delivery=identifier, status=status["status"])
        if "seq" in status or "report" in status:
            seq = status.get("seq")
            report = status.get("report")
            if (status["status"] != "done" or type(seq) is not int or not 0 < seq < 2**63
                    or not isinstance(report, dict) or not isinstance(report.get("summary"), str)
                    or not report["summary"].strip()):
                raise ValueError("Invalid host receipt")
            # Store only the immutable event identity, never paths or report text.
            db.execute("INSERT INTO receipt_events(delivery,seq) VALUES(?,?) "
                       "ON CONFLICT(delivery) DO NOTHING", (identifier, seq))
            if db.execute("SELECT seq FROM receipt_events WHERE delivery=?",
                          (identifier,)).fetchone() != (seq,):
                raise ValueError("Receipt sequence changed")
            result["receipt"] = seq
        # A terminal observation may precede its receipt. Pin the outcome now
        # so a late queued snapshot cannot trigger cancellation after revocation.
        _record_progress(db, identifier, status["status"])
        return result


def _check_outcome(db, delivery, observed):
    """Under the ledger write lock, reject stale snapshots after a terminal observation."""
    outcomes = db.execute("""
        SELECT outcome FROM terminal_attempts WHERE delivery=?
        UNION ALL SELECT 'done' FROM receipt_events WHERE delivery=?""", (delivery, delivery))
    if any(outcome != observed for (outcome,) in outcomes):
        raise ValueError("Conflicting terminal delivery state")


def _record_progress(db, delivery, outcome):
    # Called under the same write lock as the verified key-to-delivery binding.
    # A late lookup must not make an already submitted task cancellable again.
    if outcome == "sent":
        db.execute("INSERT INTO sent_attempts VALUES(?) ON CONFLICT(delivery) DO NOTHING", (delivery,))
    elif outcome == "queued":
        if db.execute("SELECT 1 FROM sent_attempts WHERE delivery=?", (delivery,)).fetchone():
            raise ValueError("Stale queued observation after submission")
    else:
        db.execute("INSERT INTO terminal_attempts VALUES(?,?) ON CONFLICT(delivery) DO NOTHING",
                   (delivery, outcome))


def pending_receipts(db, peer, binding, current, *, now=0):
    """Recover unclaimed confirmations for this verified window after restart."""
    if current[1] not in authorize(db, peer, binding, current[0], "tasks"):
        raise PermissionError("Task updates not authorized")
    return [row[0] for row in db.execute("""
        SELECT a.confirmation FROM receipt_events r JOIN direct_attempts a USING(delivery)
        JOIN previews p USING(confirmation) JOIN draft_targets t ON t.id=p.target
        JOIN bindings b USING(binding) JOIN query_permissions q USING(binding,project)
        LEFT JOIN receipt_routes x ON x.confirmation=a.confirmation AND x.binding=b.binding
        LEFT JOIN replies y ON y.reply=x.reply
        WHERE (r.claimed=0 OR (y.state='pending' AND y.retry_at<=?)) AND b.active=1 AND t.active=1 AND b.binding=?
          AND t.project=? AND t.window=? AND t.role=? AND t.generation=?
          AND q.action='tasks' ORDER BY r.rowid""", (now, binding, *current))]


def claim_receipt(db, peer, binding, current, confirmation):
    """Claim a redacted local notification once; no automatic retry after handoff."""
    with db:
        db.execute("BEGIN IMMEDIATE")
        _, _, _, _, delivery = _verified(db, peer, binding, current, confirmation)
        if current[1] not in authorize(db, peer, binding, current[0], "tasks"):
            raise PermissionError("Task updates not authorized")
        row = db.execute("SELECT seq FROM receipt_events WHERE delivery=? AND claimed=0",
                         (delivery,)).fetchone()
        if not row:
            return None
        db.execute("UPDATE receipt_events SET claimed=1 WHERE delivery=?", (delivery,))
        return dict(confirmation=confirmation, event=row[0], status="receipt_received")


def claim_outbound(db, peer, binding, current, confirmation, *, now, context_request):
    """Atomically route a receipt or claim a definitely unsubmitted retry."""
    with db:
        db.execute("BEGIN IMMEDIATE")
        _, _, _, _, delivery = _verified(db, peer, binding, current, confirmation)
        if current[1] not in authorize(db, peer, binding, current[0], "tasks"):
            raise PermissionError("Task updates not authorized")
        if not context_ready(db, peer, binding, context_request):
            return None
        event = db.execute("""SELECT e.event FROM preview_events e JOIN previews p ON e.preview=p.id
            WHERE e.binding=? AND p.confirmation=? AND e.kind='confirm' ORDER BY e.rowid LIMIT 1""",
            (binding, confirmation)).fetchone()
        if not event:
            return None
        if db.execute("UPDATE receipt_events SET claimed=1 WHERE delivery=? AND claimed=0",
                      (delivery,)).rowcount:
            reply = uuid4().hex
            db.execute("INSERT INTO replies(reply,body) VALUES(?,?)",
                       (reply, f"Task {confirmation}: receipt received. Review not verified."))
            db.execute("INSERT INTO receipt_routes VALUES(?,?,?)", (reply, binding, confirmation))
        row = db.execute("""UPDATE replies SET state='sending',attempt=attempt+1
            WHERE reply=(SELECT reply FROM receipt_routes WHERE binding=? AND confirmation=?)
              AND state='pending' AND retry_at<=? RETURNING reply,attempt,body""",
            (binding, confirmation, now)).fetchone()
        if row:
            return dict(event=event[0], replyId=row[0], attempt=row[1], text=row[2])


def revoked_keys(db, *, binding=None):
    """Local recovery scan. A lost enqueue response may leave delivery unset."""
    return [row[0] for row in db.execute("""
        SELECT a.dispatch_key FROM direct_attempts a
        JOIN previews p USING(confirmation)
        JOIN draft_targets t ON p.target=t.id
        JOIN bindings b USING(binding)
        WHERE (b.active=0 OR t.active=0)
          AND NOT EXISTS (SELECT 1 FROM terminal_attempts z WHERE z.delivery=a.delivery)
          AND NOT EXISTS (SELECT 1 FROM receipt_events r WHERE r.delivery=a.delivery)
          AND (? IS NULL OR b.binding=?)""", (binding, binding))]


def cancellation_intent(db, key, *, queue):
    """Local only. Host must atomically reject cancellation after delivery starts."""
    row = db.execute("""
        SELECT t.project,t.window,t.role,t.generation,a.delivery
        FROM direct_attempts a JOIN previews p USING(confirmation)
        JOIN draft_targets t ON p.target=t.id JOIN bindings b USING(binding)
        WHERE a.dispatch_key=? AND (b.active=0 OR t.active=0)""", (key,)).fetchone()
    if not row:
        raise PermissionError("No revoked attempt")
    status = queue.lookup(key)
    if status is None:
        return dict(status="unknown")
    identifier = _validate(status, key, row[:4], row[4])
    # A lost acknowledgement may make this the first verified host observation.
    # Pin it before cancellation, including when the cancellation reply is lost.
    with db:
        db.execute("BEGIN IMMEDIATE")
        _check_outcome(db, identifier, status["status"])
        changed = db.execute("""UPDATE direct_attempts SET delivery=?
            WHERE dispatch_key=? AND (delivery IS NULL OR delivery=?)""",
            (identifier, key, identifier)).rowcount
        if changed != 1:
            raise ValueError("Delivery changed during lookup")
        _record_progress(db, identifier, status["status"])
    if status["status"] != "queued":
        return dict(status=status["status"])
    return dict(status="cancel_requested", task=identifier, window=row[1])


def sweep_revoked(db, *, queue, binding=None):
    """One offline recovery pass. Only host lookup establishes the outcome."""
    results = {}
    for key in revoked_keys(db, binding=binding):
        try:
            intent = cancellation_intent(db, key, queue=queue)
            if intent["status"] == "cancel_requested":
                try:
                    queue.cancel_queued(task=intent["task"], window=intent["window"])
                except (TimeoutError, ConnectionError):
                    pass  # A lost response can still mean the host cancelled it.
                intent = cancellation_intent(db, key, queue=queue)
            state = intent["status"]
            results[key] = "pending" if state == "cancel_requested" else state
        except (ValueError, sqlite3.IntegrityError):
            results[key] = "unverified"
        except OSError:
            results[key] = "unknown"
    return results


def _validate(status, key, current, delivery):
    if not isinstance(status, dict):
        raise ValueError("Invalid queue response")
    identifier = status.get("delivery")
    if (status.get("key") != key or status.get("target") != current
            or not isinstance(identifier, str) or not identifier.strip()
            or (delivery is not None and delivery != identifier)
            or status.get("status") not in ("queued", "sent", "done", "failed", "cancelled")):
        raise ValueError("Unverified queue record")
    return identifier
