"""Offline direct-task contract. No live transport, credentials or terminal input."""
from uuid import uuid4

from secretary_channel import check_peer


def initialize(db):
    db.execute("""CREATE TABLE IF NOT EXISTS direct_attempts (
        confirmation TEXT PRIMARY KEY REFERENCES previews(confirmation),
        dispatch_key TEXT UNIQUE NOT NULL,
        delivery TEXT UNIQUE)""")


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


def approve_local(db, peer, binding, current, confirmation, *, now, queue):
    """Owner-only, one confirmed draft. The test queue must verify target at enqueue."""
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    with db:
        db.execute("BEGIN IMMEDIATE")
        body, output, expires, key, _ = _verified(db, peer, binding, current, confirmation)
        fresh = key is None
        if fresh:
            if now >= expires:
                raise ValueError("Expired draft")
            key = uuid4().hex
            # Commit before contacting the queue. A crash here requires reconciliation.
            db.execute("INSERT INTO direct_attempts VALUES(?,?,NULL)", (confirmation, key))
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
        db.execute("UPDATE direct_attempts SET delivery=? WHERE confirmation=?",
                   (identifier, confirmation))
        return dict(key=key, delivery=identifier, status=status["status"])


def revoked_keys(db):
    """Local recovery scan. A lost enqueue response may leave delivery unset."""
    return [row[0] for row in db.execute("""
        SELECT a.dispatch_key FROM direct_attempts a
        JOIN previews p USING(confirmation)
        JOIN draft_targets t ON p.target=t.id
        JOIN bindings b USING(binding)
        WHERE b.active=0 OR t.active=0""")]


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
    if status["status"] != "queued":
        return dict(status=status["status"])
    return dict(status="cancel_requested", task=identifier, window=row[1])


def _validate(status, key, current, delivery):
    identifier = status.get("delivery")
    if (status.get("key") != key or status.get("target") != current
            or not isinstance(identifier, str) or not identifier.strip()
            or (delivery is not None and delivery != identifier)
            or status.get("status") not in ("queued", "sent", "done", "failed", "cancelled")):
        raise ValueError("Unverified queue record")
    return identifier
