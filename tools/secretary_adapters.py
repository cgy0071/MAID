"""Offline adapters for verified work-account events. No platform connections."""
from dataclasses import dataclass, field
import sqlite3

import secretary_channel as channel
import secretary_drafts as drafts
import secretary_dispatch as dispatch
from secretary_codecs import CODECS, QQ, Weixin, event_id


@dataclass(frozen=True)
class WorkChat:
    peer: channel.Peer
    binding: str
    _context: tuple[str, str] | None = field(default=None, init=False, repr=False, compare=False)
    _preview_context: tuple[str, str] | None = field(default=None, init=False, repr=False, compare=False)
    _unrecorded: dict = field(default_factory=dict, init=False, repr=False, compare=False)

    def flush_result(self, db):
        """Retry only bookkeeping on the originating connection, never transport."""
        if db not in self._unrecorded:
            return None
        reply_id, attempt, result, when = self._unrecorded[db]
        changed = channel.finish(db, reply_id, attempt, result, now=when)
        del self._unrecorded[db]
        return result if changed else "superseded"

    def _parse(self, raw):
        channel.check_peer(self.peer)
        if not isinstance(raw, dict):
            raise ValueError("Expected a platform event")
        return CODECS[self.peer.channel].parse(self.peer, raw)

    def preview(self, db, raw, *, target, current, now):
        """Local preview only. Target and current instance come from the owner adapter."""
        message, text, context = self._parse(raw)
        if not isinstance(text, str):
            raise ValueError("Expected a plain text request")
        parts = text.split("\n", 2)
        if len(parts) == 3 and parts[0] == "draft":
            fields = dict(output=parts[1], body=parts[2])
        elif text.startswith("confirm ") and len(text.split()) == 2:
            fields = dict(confirm=text[8:])
        else:
            raise ValueError("Expected draft, output and task on separate lines or confirm ID")
        result, request, fresh = drafts.record_event(db, self.peer, target, message, current=current,
                                                     now=now, expected_binding=self.binding, **fields)
        if fresh and context is not None:
            self.expire()
            object.__setattr__(self, "_preview_context", (request, context))
        return result

    def pending_previews(self, db, *, current, now):
        return [r[0] for r in drafts.pending(db, self.peer, self.binding, current, now)]

    def unresolved_replies(self, db):
        """Local audit of queries and previews, including retired bindings."""
        p = self.peer
        channel.check_peer(p)
        return db.execute("""
            SELECT i.request, CASE WHEN i.body IN ('draft','confirm') THEN i.body
                                   ELSE 'query' END, r.state, r.attempt
            FROM inbox i JOIN replies r USING(request)
            JOIN bindings b USING(binding,channel,chat)
            WHERE b.binding=? AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?
              AND r.state IN ('sending','unknown')
            ORDER BY i.rowid""", (self.binding, p.channel, p.account, p.sender, p.chat)).fetchall()

    def unresolved_receipts(self, db):
        """Local operator view only; include revoked routes without exposing chat text."""
        p = self.peer
        channel.check_peer(p)
        return db.execute("""
            SELECT x.confirmation, r.state, r.attempt
            FROM receipt_routes x JOIN replies r USING(reply) JOIN bindings b USING(binding)
            WHERE b.binding=? AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?
              AND r.state IN ('sending','unknown')
            ORDER BY x.rowid""", (self.binding, p.channel, p.account, p.sender, p.chat)).fetchall()

    def ingest(self, db, raw, snapshot):
        """Caller advances the inbound cursor only after this returns."""
        message, text, context = self._parse(raw)
        event = dict(channel=self.peer.channel, bindingId=self.binding, chatId=self.peer.chat,
                     eventId=message, text=text)
        request, fresh = channel.receive_event(db, self.peer, event, snapshot)
        if fresh and context is not None:
            self.expire()
            object.__setattr__(self, "_context", (request, context))
        return request

    def expire(self):
        object.__setattr__(self, "_context", None)
        object.__setattr__(self, "_preview_context", None)

    def has_reply_context(self, db, *, preview):
        """Read-only polling hint. Claim still checks the live head in its transaction."""
        if not CODECS[self.peer.channel].requires_context:
            return True
        context = self._preview_context if preview else self._context
        return context is not None and channel.context_ready(db, self.peer, self.binding, context[0])

    def pending(self, db, now):
        """Recover pending work even if the inbound cursor already advanced."""
        p = self.peer
        channel.check_peer(p)
        return [row[0] for row in db.execute("""
            SELECT i.request FROM inbox i JOIN replies r USING(request)
            JOIN bindings b USING(binding,channel,chat)
            LEFT JOIN query_permissions q ON q.binding=i.binding AND q.project=i.project
              AND q.action=substr(i.body,1,instr(i.body,' ')-1)
            WHERE b.active=1 AND b.binding=? AND b.channel=? AND b.account=?
              AND (q.action IS NOT NULL OR i.body='projects')
              AND b.sender=? AND b.chat=? AND r.state='pending' AND r.retry_at<=?
            ORDER BY i.rowid""", (self.binding, p.channel, p.account, p.sender, p.chat, now))]

    def deliver(self, db, request, submit, *, now, current=None):
        """submit is a local test double. Exceptions never imply non-submission."""
        self.flush_result(db)
        target = db.execute("SELECT event FROM inbox WHERE request=? AND binding=?",
                            (request, self.binding)).fetchone()
        if not target:
            raise PermissionError("Request belongs to another binding")
        channel.check_peer(self.peer)
        codec = CODECS[self.peer.channel]
        if current is not None:
            context_request, context = self._preview_context or (None, None)
            reply = drafts.claim(db, self.peer, self.binding, request, current, now, context_request)
        else:
            context_request, context = self._context or (None, None)
            reply = channel.claim(db, self.peer, request, now=now,
                                  context_request=context_request,
                                  context_valid=not codec.requires_context or context is not None)
        if not reply:
            return None
        return self._submit(db, submit, target[0], reply, context, now)

    def deliver_receipt(self, db, confirmation, submit, *, current, now):
        self.flush_result(db)
        context_request, context = self._preview_context or self._context or (None, None)
        reply = dispatch.claim_outbound(db, self.peer, self.binding, current, confirmation,
                                        now=now, context_request=context_request)
        if reply:
            return self._submit(db, submit, reply["event"], reply, context, now)

    def _submit(self, db, submit, event, reply, context, now):
        codec = CODECS[self.peer.channel]
        result = "not_submitted"
        try:
            payload = codec.encode(self.peer, event, reply, context)
            result = "uncertain"
            outcome = submit(payload)
            if outcome in ("accepted", "rejected", "not_submitted"):
                result = outcome
        finally:
            try:
                channel.finish(db, reply["replyId"], reply["attempt"], result, now=now)
            except sqlite3.OperationalError:
                self._unrecorded[db] = (reply["replyId"], reply["attempt"], result, now)
                raise
        return result
