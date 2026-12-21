"""Single-pass offline worker. Queue, clock, live identities and transport are local fixtures."""
import sqlite3
from collections import Counter

import secretary_channel as channel
import secretary_dispatch as dispatch


def tick(db, chat, *, queue, resolve, submit, now):
    """Recover approved attempts only. Never enqueue, grant, or assume a worker exited."""
    peer = chat.peer
    channel.check_peer(peer)
    binding = chat.binding
    if not db.execute("""SELECT 1 FROM bindings WHERE binding=? AND channel=?
                       AND account=? AND sender=? AND chat=?""",
                      (binding, peer.channel, peer.account, peer.sender, peer.chat)).fetchone():
        raise PermissionError("Mismatched worker binding")
    counts = Counter()
    for outcome in dispatch.sweep_revoked(db, queue=queue, binding=binding).values():
        counts["revoked_" + outcome] += 1
    rows = db.execute("""
        SELECT t.project,t.window,t.role,t.generation,a.confirmation,r.seq
        FROM direct_attempts a JOIN previews p USING(confirmation)
        JOIN draft_targets t ON t.id=p.target JOIN bindings b USING(binding)
        JOIN query_permissions q USING(binding,project)
        LEFT JOIN receipt_events r ON r.delivery=a.delivery
        LEFT JOIN receipt_routes x ON x.confirmation=a.confirmation
        LEFT JOIN replies y ON y.reply=x.reply
        WHERE b.active=1 AND t.active=1 AND b.binding=? AND q.action='tasks'
          AND (r.seq IS NULL OR r.claimed=0 OR (y.state='pending' AND y.retry_at<=?))
        ORDER BY a.rowid""", (binding, now)).fetchall()
    for *identity, confirmation, seq in rows:
        try:
            current = resolve(*identity[:2])
            if current != tuple(identity):
                counts["identity_changed"] += 1
                continue
            if seq is None:
                result = dispatch.reconcile(db, peer, binding, current, confirmation, queue=queue)
                if "receipt" not in result:
                    counts[result["status"]] += 1
                    continue
            # Lookup may have blocked while the client relaunched.
            if resolve(*identity[:2]) != current:
                counts["identity_changed"] += 1
                continue
            outcome = chat.deliver_receipt(db, confirmation, submit, current=current, now=now)
            counts[outcome or "waiting"] += 1
        except PermissionError:
            counts["denied"] += 1
        except (ValueError, sqlite3.IntegrityError):
            counts["unverified"] += 1
        except OSError:
            counts["unknown"] += 1
    return dict(counts)
