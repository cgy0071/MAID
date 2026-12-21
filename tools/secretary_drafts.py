"""Offline work-chat task previews. Confirmation never queues or executes work."""
from uuid import uuid4

from secretary_channel import check_peer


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


def record(db, peer, target, event, *, current, now, body=None, output=None, confirm=None,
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
        if not saved or (not saved[3] and now >= saved[2]):
            raise ValueError("Unknown or expired preview")
        receipt = saved[3]
        if confirm and not receipt:
            receipt = uuid4().hex
            db.execute("UPDATE previews SET confirmation=? WHERE id=?", (receipt, preview))
        if not prior:
            # Reserve the platform event in the same namespace as queries.
            # No body or reply is placed in the outbound queue.
            if db.execute("SELECT 1 FROM inbox WHERE binding=? AND event=?", (binding, event)).fetchone():
                raise ValueError("Event already used for a query")
            db.execute("INSERT INTO inbox VALUES(?,?,?,?,?,?,?)",
                       (peer.channel, binding, peer.chat, event, kind, uuid4().hex, row[1]))
            if peer.channel == "weixin":
                db.execute("DELETE FROM context_heads WHERE binding=?", (binding,))
            db.execute("INSERT INTO preview_events VALUES(?,?,?,?)", (binding, event, kind, preview))
        return dict(preview=preview, project=row[1], window=row[2], role=row[3],
                    body=saved[0], output=saved[1], expires=saved[2], confirmation=receipt)
