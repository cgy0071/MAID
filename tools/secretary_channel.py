"""Offline work-account inbox. No platform login, model, shell or outbound transport."""
import sqlite3
from dataclasses import dataclass
from uuid import uuid4


@dataclass(frozen=True)
class Peer:
    # Supplied by a trusted channel adapter, never parsed from the message text.
    channel: str
    account: str
    sender: str
    chat: str
    private: bool


def open_store(path):
    db = sqlite3.connect(path, isolation_level="IMMEDIATE")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript("""
        CREATE TABLE IF NOT EXISTS bindings (
            binding TEXT PRIMARY KEY, channel TEXT NOT NULL, account TEXT NOT NULL,
            sender TEXT NOT NULL, chat TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1);
        CREATE UNIQUE INDEX IF NOT EXISTS active_chat
            ON bindings(channel,account,sender,chat) WHERE active=1;
        CREATE TABLE IF NOT EXISTS grants (
            binding TEXT REFERENCES bindings, project TEXT, window TEXT,
            PRIMARY KEY(binding,project,window));
        CREATE TABLE IF NOT EXISTS inbox (
            channel TEXT, binding TEXT REFERENCES bindings, chat TEXT, event TEXT,
            body TEXT NOT NULL, request TEXT UNIQUE NOT NULL, project TEXT NOT NULL,
            PRIMARY KEY(channel,binding,chat,event));
        CREATE TABLE IF NOT EXISTS replies (
            reply TEXT PRIMARY KEY, request TEXT UNIQUE REFERENCES inbox(request), body TEXT NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending', attempt INTEGER NOT NULL DEFAULT 0,
            retry_at INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS context_heads (
            binding TEXT PRIMARY KEY REFERENCES bindings,
            request TEXT NOT NULL REFERENCES inbox(request));
    """)
    return db


def check_peer(peer):
    if (peer.channel not in ("qq", "weixin") or peer.private is not True
            or not all(type(v) is str and v.strip() for v in (peer.account, peer.sender, peer.chat))):
        raise PermissionError("Expected verified private work chat")


def bind(db, peer, projects):
    """Local owner operation. Changing the project allowlist requires a new binding."""
    check_peer(peer)
    binding = uuid4().hex
    with db:
        db.execute("INSERT INTO bindings VALUES(?,?,?,?,?,1)",
                   (binding, peer.channel, peer.account, peer.sender, peer.chat))
        for project, windows in projects.items():
            if not isinstance(windows, (list, tuple)) or not windows or not project:
                raise ValueError("Expected explicit project and window IDs")
            db.executemany("INSERT INTO grants VALUES(?,?,?)",
                           [(binding, project, window) for window in windows])
    return binding


def revoke(db, binding):
    with db:
        db.execute("UPDATE bindings SET active=0 WHERE binding=?", (binding,))


def authorize(db, peer, binding, project):
    check_peer(peer)
    rows = db.execute("""SELECT window FROM grants JOIN bindings USING(binding)
        WHERE active=1 AND binding=? AND project=? AND channel=? AND account=? AND sender=? AND chat=?""",
                      (binding, project, peer.channel, peer.account, peer.sender, peer.chat))
    windows = {row[0] for row in rows}
    if not windows:
        raise PermissionError("No active work chat grant")
    return windows


def receive(db, peer, event, snapshot):
    return receive_event(db, peer, event, snapshot)[0]


def recent_tasks(project, rows):
    counts = dict.fromkeys(("queued", "sent", "done", "failed", "cancelled", "other"), 0)
    for row in rows:
        recent = row["progress"].get("recent_incoming")
        if not isinstance(recent, list) or len(recent) > 5:
            raise ValueError("Expected recent host records")
        for item in recent:
            if not isinstance(item, dict):
                raise ValueError("Invalid host record")
            if item.get("mode") in ("legacy", "awo"):
                status = item.get("status")
                counts[status if isinstance(status, str) and status in counts else "other"] += 1
    return f"{project}: tasks in last 5 incoming/window: " + " ".join(
        f"{key}={value}" for key, value in counts.items())


def status_summary(project, rows):
    counts = [w[k] for w in rows for k in ("queued", "sent")]
    if any(type(n) is not int or n < 0 for n in counts):
        raise ValueError("Invalid status counts")
    activity = dict.fromkeys(("Working", "Approval", "Needs input", "Error", "Occupied",
                              "Idle", "Unknown"), 0)
    for row in rows:
        if type(row.get("alive")) is not bool:
            raise ValueError("Invalid live flag")
        if row["alive"]:
            label = row.get("activity")
            activity[label if isinstance(label, str) and label in activity else "Unknown"] += 1
    summary = (f"{project}: live={sum(activity.values())}/{len(rows)} "
               f"queued={sum(counts[::2])} sent={sum(counts[1::2])}")
    return summary + "".join(f" {key.lower().replace(' ', '_')}={n}"
                             for key, n in activity.items() if n)


def receive_event(db, peer, event, snapshot):
    """Atomically save one status request and its immutable, filtered response."""
    keys = ("channel", "bindingId", "chatId", "eventId", "text")
    if set(event) != set(keys) or any(type(v) is not str or not v.strip() for v in event.values()):
        raise ValueError("Expected five nonempty strings")
    channel, binding, chat, event_id, text = (event[k] for k in keys)
    if (channel, chat) != (peer.channel, peer.chat):
        raise PermissionError("Channel mismatch")
    command, _, project = text.partition(" ")
    if command not in ("status", "tasks") or not project or any(c.isspace() for c in project):
        raise ValueError("Expected status PROJECT_ID or tasks PROJECT_ID")
    key = channel, binding, chat, event_id
    with db:
        db.execute("BEGIN IMMEDIATE")
        windows = authorize(db, peer, binding, project)
        saved = db.execute("""SELECT body,request FROM inbox
            WHERE (channel,binding,chat,event)=(?,?,?,?)""", key).fetchone()
        if saved:
            if saved[0] != text:
                raise ValueError("Event payload changed")
            return saved[1], False
        rows = [w for w in snapshot["windows"] if not w["secretary"]
                and w["progress"]["window"] in windows]
        if len(rows) != len(windows) or {w["progress"]["window"] for w in rows} != windows:
            raise ValueError("Window identity missing or ambiguous")
        # Never include prompts, handoffs, paths, model output or arbitrary status text.
        if command == "tasks":
            body = recent_tasks(project, rows)
        else:
            body = status_summary(project, rows)
        request = uuid4().hex
        db.execute("INSERT INTO inbox VALUES(?,?,?,?,?,?,?)", (*key, text, request, project))
        if channel == "weixin":
            db.execute("""INSERT INTO context_heads VALUES(?,?)
                ON CONFLICT(binding) DO UPDATE SET request=excluded.request""", (binding, request))
        db.execute("INSERT INTO replies(reply,request,body) VALUES(?,?,?)",
                   (uuid4().hex, request, body))
        return request, True


def claim(db, peer, request, *, now, context_valid, context_request=None):
    """Channel retains reply context. Recheck the verified peer before submission."""
    with db:
        db.execute("BEGIN IMMEDIATE")
        binding, project = db.execute("SELECT binding,project FROM inbox WHERE request=?",
                                      (request,)).fetchone() or (None, None)
        authorize(db, peer, binding, project)
        if context_valid is not True:
            return None
        if peer.channel == "weixin" and not db.execute(
                "SELECT 1 FROM context_heads WHERE binding=? AND request=?",
                (binding, context_request)).fetchone():
            return None
        row = db.execute("""UPDATE replies SET state='sending',attempt=attempt+1
            WHERE request=? AND state='pending' AND retry_at<=?
            RETURNING reply,attempt,body""", (request, now)).fetchone()
        if row:
            return dict(requestId=request, replyId=row[0], attempt=row[1], text=row[2])


def finish(db, reply, attempt, result, *, now):
    state = {"accepted": "accepted", "uncertain": "unknown", "rejected": "failed",
             "not_submitted": "pending" if attempt < 3 else "failed"}[result]
    with db:
        return db.execute("""UPDATE replies SET state=?,retry_at=?
            WHERE reply=? AND attempt=? AND state='sending'""",
                          (state, now + 2 ** min(attempt, 3), reply, attempt)).rowcount


def recover_after_worker_exit(db, *, channel, account):
    """Call only after this platform account's sole outbound worker has stopped."""
    if channel not in ("qq", "weixin") or type(account) is not str or not account.strip():
        raise ValueError("Expected a work channel and account")
    with db:
        # Include revoked bindings: an in-flight submission can still be uncertain.
        return db.execute("""UPDATE replies SET state='unknown'
            WHERE state='sending' AND request IN (
                SELECT i.request FROM inbox i JOIN bindings b USING(binding)
                WHERE b.channel=? AND b.account=?)""", (channel, account)).rowcount
