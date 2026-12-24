"""Offline work-chat task previews. Confirmation never queues or executes work."""
from uuid import uuid4

from secretary_channel import check_peer, context_ready, record_context, reject_rebound_event


def initialize(db):
    db.executescript("""
        CREATE TABLE IF NOT EXISTS draft_targets (
            id TEXT PRIMARY KEY, binding TEXT NOT NULL, project TEXT NOT NULL,
            window TEXT NOT NULL, role TEXT NOT NULL, generation TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 1,
            FOREIGN KEY(binding,project,window) REFERENCES grants(binding,project,window));
        CREATE TABLE IF NOT EXISTS previews (
            id TEXT PRIMARY KEY, target TEXT NOT NULL REFERENCES draft_targets,
            body TEXT NOT NULL, output TEXT NOT NULL, expires INTEGER NOT NULL,
            confirmation TEXT UNIQUE);
        CREATE TABLE IF NOT EXISTS preview_events (
            binding TEXT NOT NULL REFERENCES bindings, event TEXT NOT NULL,
            kind TEXT NOT NULL, preview TEXT NOT NULL REFERENCES previews,
            PRIMARY KEY(binding,event));
    """)


def validate(*fields):
    if any(type(s) is not str or not s.strip() or len(s) > 4096
           or any(not c.isprintable() and c != "\n" for c in s) for s in fields):
        raise ValueError("Invalid preview field")


def allow_local(db, binding, project, window, role, generation):
    """Owner-only opt-in for a verified client instance. No dispatch permission."""
    validate(binding, project, window, role, generation)
    target = uuid4().hex
    with db:
        db.execute("UPDATE draft_targets SET active=0 WHERE binding=? AND project=? AND window=?",
                   (binding, project, window))
        db.execute("INSERT INTO draft_targets VALUES(?,?,?,?,?,?,1)",
                   (target, binding, project, window, role, generation))
    return target


def revoke_local(db, binding, target):
    """Retire one exact target. The worker reconciles queued attempts separately."""
    validate(binding, target)
    with db:
        return db.execute("""UPDATE draft_targets SET active=0
            WHERE binding=? AND id=? AND active=1""", (binding, target)).rowcount


def record(db, peer, target, event, **fields):
    return record_event(db, peer, target, event, **fields)[0]


def record_event(db, peer, target, event, *, current, now, body=None, output=None, confirm=None,
                 expected_binding=None):
    """current is the trusted (project, window, role, generation), never chat input."""
    check_peer(peer)
    validate(target, event)
    kind = "draft" if confirm is None else "confirm"
    if confirm is None:
        validate(body, output)
    else:
        validate(confirm)
        if body is not None or output is not None:
            raise ValueError("Changed content requires a new preview")
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    with db:
        db.execute("BEGIN IMMEDIATE")
        row = db.execute("""SELECT binding,project,window,role,generation
            FROM draft_targets t JOIN bindings b USING(binding)
            WHERE t.id=? AND t.active=1 AND b.active=1
            AND channel=? AND account=? AND sender=? AND chat=?""",
            (target, peer.channel, peer.account, peer.sender, peer.chat)).fetchone()
        if not row or row[1:] != current:
            raise PermissionError("Unverified target or private chat")
        binding = row[0]
        if expected_binding is not None and binding != expected_binding:
            raise PermissionError("Work chat binding changed")
        reject_rebound_event(db, peer, binding, event)
        prior = db.execute("""SELECT kind,id,target,body,output FROM preview_events
            JOIN previews ON preview=id WHERE binding=? AND event=?""", (binding, event)).fetchone()
        if prior:
            if (prior[0] != kind or prior[2] != target or
                    (prior[1] != confirm if confirm else prior[3:] != (body, output))):
                raise ValueError("Event payload changed")
            preview = prior[1]
        elif confirm is None:
            preview = uuid4().hex
            db.execute("INSERT INTO previews VALUES(?,?,?,?,?,NULL)",
                       (preview, target, body, output, now + 600))
        else:
            preview = confirm
        saved = db.execute("SELECT body,output,expires,confirmation FROM previews WHERE id=? AND target=?",
                           (preview, target)).fetchone()
        # A committed draft can be redelivered after the inbound cursor was lost.
        # Acknowledge the exact replay without extending its confirmation window.
        if not saved or (not prior and not saved[3] and now >= saved[2]):
            raise ValueError("Unknown or expired preview")
        receipt = saved[3]
        new_reply = not prior and not receipt
        if confirm and not receipt:
            receipt = uuid4().hex
            db.execute("UPDATE previews SET confirmation=? WHERE id=?", (receipt, preview))
        if not prior:
            # Reserve the platform event in the same namespace as queries.
            request = uuid4().hex
            if db.execute("SELECT 1 FROM inbox WHERE binding=? AND event=?", (binding, event)).fetchone():
                raise ValueError("Event already used for a query")
            db.execute("INSERT INTO inbox VALUES(?,?,?,?,?,?,?)",
                       (peer.channel, binding, peer.chat, event, kind, request, row[1]))
            record_context(db, peer.channel, binding, request)
            db.execute("INSERT INTO preview_events VALUES(?,?,?,?)", (binding, event, kind, preview))
            if new_reply:
                # Render from the immutable preview only after the final grant check.
                db.execute("INSERT INTO replies(reply,request,body) VALUES(?,?,'')",
                           (uuid4().hex, request))
        else:
            request = db.execute("SELECT request FROM inbox WHERE binding=? AND event=?",
                                 (binding, event)).fetchone()[0]
        result = dict(preview=preview, project=row[1], window=row[2], role=row[3],
                      body=saved[0], output=saved[1], expires=saved[2], confirmation=receipt)
        return result, request, not prior


def pending(db, peer, binding, current, now, *, request=None):
    """Filter by trusted window identity, including after a worker restart."""
    return _pending(db, peer, binding, now, current=tuple(current), request=request)


def candidates(db, peer, binding, now):
    """The worker must resolve each candidate before claim checks it again."""
    return _pending(db, peer, binding, now).fetchall()


def _pending(db, peer, binding, now, *, current=None, request=None):
    check_peer(peer)
    if type(now) is not int or now < 0:
        raise ValueError("Invalid local clock")
    # Preview-only stores have no dispatch schema. When enabled, check the
    # committed approval again at claim time: an in-flight confirmation may
    # have returned to pending after approve_local superseded queued replies.
    decisions = ["SELECT confirmation FROM " + table
                 for table in ("direct_attempts", "local_rejections")
                 if db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?",
                               (table,)).fetchone()]
    approvals = " UNION ALL ".join(decisions) or "SELECT NULL AS confirmation WHERE 0"
    return db.execute(f"""
        WITH approvals AS ({approvals})
        SELECT i.request,t.project,t.window,t.role,t.generation
        FROM inbox i JOIN replies r USING(request)
        JOIN preview_events e USING(binding,event)
        JOIN previews p ON p.id=e.preview
        JOIN draft_targets t ON t.id=p.target AND t.binding=i.binding
        JOIN bindings b ON b.binding=i.binding
        WHERE t.active=1 AND b.active=1 AND b.binding=? AND b.channel=?
          AND b.account=? AND b.sender=? AND b.chat=?
          AND (? OR (t.project,t.window,t.role,t.generation)=(?,?,?,?))
          AND r.state='pending' AND r.retry_at<=? AND (? IS NULL OR i.request=?)
          AND ((e.kind='draft' AND p.confirmation IS NULL AND p.expires>?)
               OR (e.kind='confirm' AND p.confirmation IS NOT NULL
                   AND NOT EXISTS (SELECT 1 FROM approvals a WHERE a.confirmation=p.confirmation)))
        ORDER BY i.rowid""", (binding, peer.channel, peer.account, peer.sender, peer.chat,
                              current is None, *(current if current is not None else (None,) * 4),
                              now, request, request, now))


def claim(db, peer, binding, request, current, now, context_request):
    with db:
        db.execute("BEGIN IMMEDIATE")
        validate(request)
        if not pending(db, peer, binding, current, now, request=request).fetchone():
            return None
        if not context_ready(db, peer, binding, context_request):
            return None
        kind, preview, body, output, confirmation, expires = db.execute("""
            SELECT e.kind,p.id,p.body,p.output,p.confirmation,p.expires FROM inbox i
            JOIN preview_events e USING(binding,event) JOIN previews p ON p.id=e.preview
            WHERE i.request=?""", (request,)).fetchone()
        project, window, role, _ = current
        header = f"{project} / {role} [{window}]"
        if kind == "draft":
            text = (f"Draft only: {header}\nOutput: {output}\nTask:\n{body}\n"
                    f"To confirm this draft only: confirm {preview}")
        elif now >= expires:
            text = f"{header}\nDraft {preview} expired. No task dispatched. Submit a new draft."
        else:
            text = f"{header}\nDraft {preview} confirmed: {confirmation}\nNo task dispatched."
        reply, attempt = db.execute("""UPDATE replies SET state='sending',attempt=attempt+1
            WHERE request=? AND state='pending' RETURNING reply,attempt""", (request,)).fetchone()
        return dict(requestId=request, replyId=reply, attempt=attempt, text=text)
