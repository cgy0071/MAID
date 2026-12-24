"""Offline worker. Queue, clock, live identities and transport are local fixtures."""
import sqlite3
import time
from collections import Counter
from dataclasses import dataclass, field
from typing import Callable

import secretary_channel as channel
from secretary_adapters import WorkChat
from secretary_codecs import CODECS
import secretary_dispatch as dispatch
import secretary_drafts as drafts

# A revoked but still queued task needs timely cancellation checks. Sent
# tasks are only observed, never cancelled. Neither counts as fresh progress.
ACTIVE_WAIT = frozenset({"queued", "sent", "revoked_pending", "revoked_sent"})
IDLE_WAIT = frozenset({"unknown", "revoked_unknown", "identity_changed", "waiting", "store_busy",
                       "waiting_query_context", "waiting_preview_context", "waiting_receipt",
                       "denied", "unverified", "revoked_unverified"})


@dataclass(frozen=True)
class WorkEndpoint:
    """Local transport for one verified private binding. No platform login."""
    chat: WorkChat
    submit: Callable = field(repr=False)

    def receive(self, db, source, event, *, resolve, now, snapshot=None, target=None):
        # Source is supplied by the local connector, never inferred from text.
        if source != self.chat.peer:
            raise PermissionError("Wrong work account or private peer")
        return receive_and_reply(db, self.chat, event, resolve=resolve, submit=self.submit,
                                 now=now, snapshot=snapshot, target=target)

    def poll(self, db, *, queue, resolve, clock=time.time):
        counts = Counter()
        if queue is not None:
            counts.update(tick(db, self.chat, queue=queue, resolve=resolve,
                               submit=self.submit, now=int(clock())))
        counts.update(reply_pending(db, self.chat, resolve=resolve, submit=self.submit, now=int(clock())))
        return dict(counts)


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
    recorded = chat.flush_result(db)
    if recorded:
        counts[recorded] += 1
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
          AND NOT EXISTS (SELECT 1 FROM terminal_attempts z
                          WHERE z.delivery=a.delivery AND z.outcome!='done')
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
                    status = result["status"]
                    counts["waiting_receipt" if status == "done" else status] += 1
                    continue
            # Lookup may have blocked while the client relaunched.
            if resolve(*identity[:2]) != current:
                counts["identity_changed"] += 1
                continue
            # Keep reconciling host receipts even when the private route is offline.
            # Only defer outbound claims; either kind of fresh event can restore the route.
            if not (chat.has_reply_context(db, preview=True) or chat.has_reply_context(db, preview=False)):
                counts["waiting"] += 1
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


def reply_pending(db, chat, *, resolve, submit, now):
    """Drain authorized private queries and draft replies without a dispatch handle."""
    counts = Counter()
    # A submitted reply awaiting bookkeeping is still 'sending', not pending.
    recorded = chat.flush_result(db)
    if recorded:
        counts[recorded] += 1
    queries = chat.pending(db, now)
    # A query-only account can run against the basic channel schema.
    has_drafts = db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='preview_events'").fetchone()
    previews = drafts.candidates(db, chat.peer, chat.binding, now) if has_drafts else []
    # A restarted or superseded Weixin worker cannot submit until a fresh event.
    # Avoid taking the shared ledger's writer lock for each waiting reply.
    if queries and not chat.has_reply_context(db, preview=False):
        counts["waiting_query_context"] += len(queries)
        queries = []
    if previews and not chat.has_reply_context(db, preview=True):
        counts["waiting_preview_context"] += len(previews)
        previews = []
    for request, *identity in [(q,) for q in queries] + previews:
        try:
            current = None
            if identity:
                current = resolve(*identity[:2])
                if current != tuple(identity):
                    counts["identity_changed"] += 1
                    continue
            outcome = chat.deliver(db, request, submit, now=now, current=current)
            if outcome is None and CODECS[chat.peer.channel].requires_context:
                pending = db.execute("SELECT 1 FROM replies WHERE request=? AND state='pending' "
                                     "AND retry_at<=?", (request, now)).fetchone()
                if pending:
                    outcome = "waiting_preview_context" if identity else "waiting_query_context"
            counts[outcome or "waiting"] += 1
        except PermissionError:
            counts["denied"] += 1
        except (ValueError, sqlite3.IntegrityError):
            counts["unverified"] += 1
        except OSError:
            counts["unknown"] += 1
    return counts


def receive_and_reply(db, chat, event, *, resolve, submit, now, snapshot=None, target=None):
    """Process one verified event before consuming the next one for this binding.

    The local caller supplies either a host snapshot or an approved target ID.
    The event cannot select a window or dispatch a task.
    """
    channel.check_peer(chat.peer)
    if (snapshot is None) == (target is None):
        raise ValueError("Expected one local snapshot or target")
    if target is None:
        result = chat.ingest(db, event, snapshot)
    else:
        row = db.execute("""SELECT t.project,t.window,t.role,t.generation
            FROM draft_targets t JOIN bindings b USING(binding)
            WHERE t.id=? AND t.active=1 AND b.active=1 AND t.binding=?
              AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?""",
                         (target, chat.binding, chat.peer.channel, chat.peer.account,
                          chat.peer.sender, chat.peer.chat)).fetchone()
        if not row or resolve(*row[:2]) != row:
            raise PermissionError("Target unavailable or changed")
        result = chat.preview(db, event, target=target, current=row, now=now)
    return result, dict(reply_pending(db, chat, resolve=resolve, submit=submit, now=now))


def serve(db, chat, *, queue, resolve, submit, stop, clock=time.time):
    """One local binding per loop. The caller owns the connection and stop event."""
    totals = Counter()
    endpoint = WorkEndpoint(chat, submit)
    delay = 1
    while not stop.is_set():
        try:
            counts = endpoint.poll(db, queue=queue, resolve=resolve, clock=clock)
        except sqlite3.OperationalError as exc:
            # Retry the scan only after transaction cleanup. Never reset a claimed
            # reply: submission may have succeeded before the ledger was locked.
            code = getattr(exc, "sqlite_errorcode", None)
            busy = (code & 255 == sqlite3.SQLITE_BUSY if code is not None
                    else str(exc) == "database is locked")  # Python 3.10
            if not busy or db.in_transaction:
                raise
            counts = {"store_busy": 1}
        totals.update(counts)
        # Repeated queued/sent observations are not new work. Limit the wait
        # for live tasks even if this worker was previously idle for 15s.
        if counts.keys() - IDLE_WAIT - ACTIVE_WAIT:
            delay = 1
        elif counts.keys() & ACTIVE_WAIT:
            delay = min(delay, 5)
        if stop.wait(delay):
            break
        delay = min(15, delay * 2)
    return dict(totals)
