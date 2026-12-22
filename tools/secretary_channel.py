"""Offline work-account inbox. No platform login, model, shell or outbound transport."""
import sqlite3
import stat
from datetime import datetime, timezone
from pathlib import Path, PureWindowsPath
from dataclasses import dataclass
from uuid import uuid4

from secretary_codecs import CODECS


@dataclass(frozen=True)
class Peer:
    # Supplied by a trusted channel adapter, never parsed from the message text.
    channel: str
    account: str
    sender: str
    chat: str
    private: bool


def ensure_submission_history(db):
    db.execute("""CREATE TABLE IF NOT EXISTS sent_attempts (
        delivery TEXT PRIMARY KEY REFERENCES direct_attempts(delivery))""")


def open_store(path):
    db = sqlite3.connect(path, isolation_level="IMMEDIATE")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript("""
        CREATE TABLE IF NOT EXISTS bindings (
            binding TEXT PRIMARY KEY, channel TEXT NOT NULL, account TEXT NOT NULL,
            sender TEXT NOT NULL, chat TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1);
        CREATE UNIQUE INDEX IF NOT EXISTS active_chat
            ON bindings(channel,account,sender,chat) WHERE active=1;
        CREATE TABLE IF NOT EXISTS listed_projects (
            binding TEXT REFERENCES bindings, project TEXT NOT NULL,
            PRIMARY KEY(binding,project));
        CREATE TABLE IF NOT EXISTS grants (
            binding TEXT REFERENCES bindings, project TEXT, window TEXT,
            PRIMARY KEY(binding,project,window));
        CREATE TABLE IF NOT EXISTS query_permissions (
            binding TEXT REFERENCES bindings, project TEXT NOT NULL,
            action TEXT NOT NULL CHECK(action IN ('status','tasks','files','alerts','reviews')),
            PRIMARY KEY(binding,project,action));
        CREATE TABLE IF NOT EXISTS inbox (
            channel TEXT, binding TEXT REFERENCES bindings, chat TEXT, event TEXT,
            body TEXT NOT NULL, request TEXT UNIQUE NOT NULL, project TEXT NOT NULL,
            PRIMARY KEY(channel,binding,chat,event));
        CREATE TABLE IF NOT EXISTS replies (
            reply TEXT PRIMARY KEY, request TEXT UNIQUE REFERENCES inbox(request), body TEXT NOT NULL,
            state TEXT NOT NULL DEFAULT 'pending', attempt INTEGER NOT NULL DEFAULT 0,
            retry_at INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS receipt_routes (
            reply TEXT PRIMARY KEY REFERENCES replies,
            binding TEXT NOT NULL REFERENCES bindings, confirmation TEXT UNIQUE NOT NULL);
        CREATE TABLE IF NOT EXISTS context_heads (
            binding TEXT PRIMARY KEY REFERENCES bindings,
            request TEXT NOT NULL REFERENCES inbox(request));
        CREATE TABLE IF NOT EXISTS file_catalog (
            binding TEXT REFERENCES bindings, project TEXT, name TEXT, size INTEGER, modified TEXT,
            PRIMARY KEY(binding,project,name));
    """)
    # Older stores constrain the action names. Preserve exactly their grants.
    def legacy_permissions():
        schema, = db.execute("SELECT sql FROM sqlite_master WHERE name='query_permissions'").fetchone()
        return any(pattern in schema for pattern in (
            "CHECK(action IN ('status','tasks','files'))",
            "CHECK(action IN ('status','tasks','files','alerts'))"))

    if legacy_permissions():
        with db:
            db.execute("BEGIN IMMEDIATE")
            if legacy_permissions():
                db.execute("""CREATE TABLE query_permissions_next (
                    binding TEXT REFERENCES bindings, project TEXT NOT NULL,
                    action TEXT NOT NULL CHECK(action IN ('status','tasks','files','alerts','reviews')),
                    PRIMARY KEY(binding,project,action))""")
                db.execute("INSERT INTO query_permissions_next SELECT binding,project,action FROM query_permissions")
                db.execute("DROP TABLE query_permissions")
                db.execute("ALTER TABLE query_permissions_next RENAME TO query_permissions")
    # Existing dispatch workers can reopen a ledger without running setup again.
    # Do not enable dispatch on a query-only store or infer past submissions.
    if db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='direct_attempts'").fetchone():
        ensure_submission_history(db)
    return db


def check_peer(peer):
    if (type(peer.channel) is not str or peer.channel not in CODECS or peer.private is not True
            or not all(type(v) is str and v.strip() for v in (peer.account, peer.sender, peer.chat))):
        raise PermissionError("Expected verified private work chat")


def file_metadata(root, name):
    """Snapshot only explicitly designated deliverables during local setup."""
    base = Path(root)
    if (not base.is_absolute() or base.as_posix().startswith("//")
            or type(name) is not str or not name.isprintable()):
        raise ValueError("Expected a local root and printable relative name")
    parts = name.split("/")
    if (len(name) > 180 or "\\" in name or ":" in name or PureWindowsPath(name).drive
            or any(not p or p.startswith(".") or p != p.strip(" .") or PureWindowsPath(p).is_reserved()
                   or p.casefold().split(".")[0] in {"runtime", "maid-data", "native-workbench-state",
                                                     "credentials", "secrets", "private", "passwords",
                                                     "id_rsa", "id_ed25519", "tokens"} for p in parts)
            or Path(name).suffix.lower() not in {".pdf", ".md", ".png", ".svg", ".docx"}):
        raise ValueError("Expected a public deliverable name")
    path = base
    for part in ["", *parts]:
        path = path / part
        info = path.lstat()
        if (stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0)
                & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            raise ValueError("Linked deliverables are not allowed")
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
            or not path.resolve(strict=True).is_relative_to(base.resolve(strict=True))):
        raise ValueError("Expected a regular file under the approved root")
    return name, info.st_size, datetime.fromtimestamp(info.st_mtime, timezone.utc).isoformat(timespec="seconds")


def valid_project_id(value):
    """Preserve internal spaces exactly; reject invisible or multiline labels."""
    return type(value) is str and value.isprintable() and bool(value) and value == value.strip()


def bind(db, peer, projects, *, catalogs=None, queries=None, listed=()):
    """Local owner operation. Changing the project allowlist requires a new binding."""
    check_peer(peer)
    if not isinstance(listed, (list, tuple)) or not set(listed) <= projects.keys():
        raise ValueError("Only explicitly granted projects can be listed")
    if queries is None:
        queries = {p: ["status"] for p in projects}
    if not isinstance(queries, dict) or not queries.keys() <= projects.keys():
        raise ValueError("Unknown query project")
    binding = uuid4().hex
    entries = []
    for project, (root, names) in (catalogs or {}).items():
        if project not in projects or not isinstance(names, (tuple, list)) or not 1 <= len(names) <= 5:
            raise ValueError("Expected up to five explicit project files")
        entries.extend((binding, project, *file_metadata(root, name)) for name in names)
    with db:
        db.execute("INSERT INTO bindings VALUES(?,?,?,?,?,1)",
                   (binding, peer.channel, peer.account, peer.sender, peer.chat))
        db.executemany("INSERT INTO listed_projects VALUES(?,?)", [(binding, p) for p in listed])
        db.executemany("INSERT INTO file_catalog VALUES(?,?,?,?,?)", entries)
        for project, windows in projects.items():
            if not isinstance(windows, (list, tuple)) or not windows or not valid_project_id(project):
                raise ValueError("Expected explicit project and window IDs")
            db.executemany("INSERT INTO grants VALUES(?,?,?)",
                           [(binding, project, window) for window in windows])
            actions = queries.get(project, ())
            if not isinstance(actions, (list, tuple)) or not set(actions) <= {"status", "tasks", "alerts", "reviews"}:
                raise ValueError("Expected explicit status, tasks, alerts or reviews permissions")
            allowed = set(actions)
            if project in (catalogs or {}):
                allowed.add("files")
            if not allowed:
                raise ValueError("Project has no permitted queries")
            db.executemany("INSERT INTO query_permissions VALUES(?,?,?)",
                           [(binding, project, action) for action in allowed])
    return binding


def revoke(db, binding):
    with db:
        db.execute("UPDATE bindings SET active=0 WHERE binding=?", (binding,))


def revoke_query(db, binding, project, action):
    """Local, one-way removal. Restoring permissions requires a new binding."""
    with db:
        removed = db.execute("""DELETE FROM query_permissions
            WHERE binding=? AND project=? AND action=?""", (binding, project, action)).rowcount
        if removed and db.execute("""SELECT 1 FROM listed_projects l WHERE binding=? AND project=?
                AND NOT EXISTS (SELECT 1 FROM query_permissions q
                                WHERE q.binding=l.binding AND q.project=l.project)""",
                                  (binding, project)).fetchone():
            db.execute("""UPDATE replies SET state='superseded' WHERE state='pending'
                          AND request IN (SELECT request FROM inbox WHERE binding=? AND body='projects')""",
                       (binding,))
        return removed


def authorize(db, peer, binding, project, action):
    check_peer(peer)
    rows = db.execute("""SELECT window FROM grants JOIN bindings USING(binding)
        JOIN query_permissions USING(binding,project)
        WHERE active=1 AND binding=? AND project=? AND channel=? AND account=? AND sender=? AND chat=?
        AND action=?""", (binding, project, peer.channel, peer.account, peer.sender, peer.chat, action))
    windows = {row[0] for row in rows}
    if not windows:
        raise PermissionError("No active work chat grant")
    return windows


def receive(db, peer, event, snapshot):
    return receive_event(db, peer, event, snapshot)[0]


def _task_records(rows):
    seen = {}
    for index, row in enumerate(rows):
        recent = row["progress"].get("recent_incoming")
        if not isinstance(recent, list) or len(recent) > 5:
            raise ValueError("Expected recent host records")
        for item in recent:
            if not isinstance(item, dict):
                raise ValueError("Invalid host record")
            if item.get("mode") in ("legacy", "task", "awo"):
                status = item.get("status")
                task_id = item.get("id")
                if not isinstance(task_id, str) or not task_id.strip():
                    raise ValueError("Missing host task identity")
                record = (index, item["mode"], status)
                if task_id in seen:
                    if seen[task_id] != record:
                        raise ValueError("Conflicting host task records")
                    continue
                seen[task_id] = record
                yield row["progress"]["window"], task_id, item["mode"], status


def recent_reviews(project, rows, reviews):
    """Join only local reviewer projections to authorized AWO receipt IDs."""
    counts = dict.fromkeys(("pending_review", "repair", "accepted", "unknown"), 0)
    for window, delivery, mode, status in _task_records(rows):
        if mode != "awo" or status != "done":
            continue
        phase = reviews.get((window, delivery), {}).get("review")
        counts[phase if isinstance(phase, str) and phase in counts else "unknown"] += 1
    return f"{project}: AWO rounds in last 5 incoming/window: " + " ".join(
        f"{key}={value}" for key, value in counts.items())


def recent_tasks(project, rows):
    counts = dict.fromkeys(("queued", "sent", "done", "failed", "cancelled", "other"), 0)
    for _, _, _, status in _task_records(rows):
        counts[status if isinstance(status, str) and status in counts else "other"] += 1
    # The host records a reply, not the reviewer's decision.
    summary = " ".join(f"{'replied' if key == 'done' else key}={value}"
                       for key, value in counts.items())
    return f"{project}: tasks in last 5 incoming/window: {summary} review=unknown"


def recent_alerts(project, rows):
    counts = {"finished": 0, "approval": 0}
    for row in rows:
        alerts = row["progress"].get("recent_alerts")
        if not isinstance(alerts, list) or len(alerts) > 8:
            raise ValueError("Expected recent host alerts")
        previous = None
        for alert in alerts:
            if not isinstance(alert, dict) or alert.get("kind") not in ("finished", "approval"):
                raise ValueError("Invalid alert kind")
            seq = alert.get("sequence")
            if type(seq) is not int or seq < 1 or (previous is not None and seq != previous + 1):
                raise ValueError("Invalid alert sequence")
            previous = seq
            counts[alert["kind"]] += 1
    return (f"{project}: last 8 alerts/window: idle_after_work={counts['finished']} "
            f"approval_prompts={counts['approval']}")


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


def reject_rebound_event(db, peer, binding, event):
    """Called under BEGIN IMMEDIATE, after verifying the current binding."""
    if db.execute("""SELECT 1 FROM bindings b JOIN inbox i
                     ON (i.channel,i.binding,i.chat)=(b.channel,b.binding,b.chat)
                     WHERE b.channel=? AND b.account=? AND b.sender=? AND b.chat=?
                       AND b.binding<>? AND i.event=? LIMIT 1""",
                  (peer.channel, peer.account, peer.sender, peer.chat, binding, event)).fetchone():
        raise PermissionError("Event belongs to a previous work chat binding")


def project_list(db, peer, binding):
    check_peer(peer)
    names = db.execute("""SELECT DISTINCT l.project FROM listed_projects l
        JOIN bindings b USING(binding) JOIN query_permissions q USING(binding,project)
        WHERE b.active=1 AND b.binding=? AND b.channel=? AND b.account=? AND b.sender=? AND b.chat=?
        ORDER BY l.project""", (binding, peer.channel, peer.account, peer.sender, peer.chat)).fetchall()
    if not names:
        raise PermissionError("No listed projects")
    return "Projects:\n" + "\n".join(name for name, in names)


def receive_event(db, peer, event, snapshot):
    """Atomically save one status request and its immutable, filtered response."""
    keys = ("channel", "bindingId", "chatId", "eventId", "text")
    if set(event) != set(keys) or any(type(v) is not str or not v.strip() for v in event.values()):
        raise ValueError("Expected five nonempty strings")
    channel, binding, chat, event_id, text = (event[k] for k in keys)
    if (channel, chat) != (peer.channel, peer.chat):
        raise PermissionError("Channel mismatch")
    command, _, project = text.partition(" ")
    if text != "projects" and (command not in ("status", "tasks", "files", "alerts", "reviews")
                               or not valid_project_id(project)):
        raise ValueError("Expected status, tasks, alerts, reviews or files followed by PROJECT_ID")
    key = channel, binding, chat, event_id
    with db:
        db.execute("BEGIN IMMEDIATE")
        if text == "projects":
            body = project_list(db, peer, binding)
        else:
            windows = authorize(db, peer, binding, project, command)
        reject_rebound_event(db, peer, binding, event_id)
        saved = db.execute("""SELECT body,request FROM inbox
            WHERE (channel,binding,chat,event)=(?,?,?,?)""", key).fetchone()
        if saved:
            if saved[0] != text:
                raise ValueError("Event payload changed")
            return saved[1], False
        if text != "projects":
            rows = [w for w in snapshot["windows"] if not w["secretary"]
                    and w["progress"]["window"] in windows]
            if len(rows) != len(windows) or {w["progress"]["window"] for w in rows} != windows:
                raise ValueError("Window identity missing or ambiguous")
        # Never include prompts, handoffs, paths, model output or arbitrary status text.
        if command == "files":
            files = db.execute("""SELECT name,size,modified FROM file_catalog
                WHERE binding=? AND project=? ORDER BY modified DESC,name""", (binding, project)).fetchall()
            if not files:
                raise PermissionError("No approved file catalog")
            body = f"{project}: registered snapshot (mtime UTC, review unknown)\n" + "\n".join(
                f"{name} | {size} B | {modified}" for name, size, modified in files)
        elif command == "tasks":
            body = recent_tasks(project, rows)
        elif command == "reviews":
            body = recent_reviews(project, rows, snapshot.get("reviews", {}))
        elif command == "alerts":
            body = recent_alerts(project, rows)
        elif command == "status":
            body = status_summary(project, rows)
        request = uuid4().hex
        db.execute("INSERT INTO inbox VALUES(?,?,?,?,?,?,?)", (*key, text, request, project))
        record_context(db, channel, binding, request)
        db.execute("INSERT INTO replies(reply,request,body) VALUES(?,?,?)",
                   (uuid4().hex, request, body))
        return request, True


def record_context(db, channel, binding, request):
    """Keep only the newest request ID; platform context stays in memory."""
    if CODECS[channel].requires_context:
        db.execute("""INSERT INTO context_heads VALUES(?,?)
            ON CONFLICT(binding) DO UPDATE SET request=excluded.request""", (binding, request))


def context_ready(db, peer, binding, context_request):
    return not CODECS[peer.channel].requires_context or db.execute(
        "SELECT 1 FROM context_heads WHERE binding=? AND request=?",
        (binding, context_request)).fetchone() is not None


def claim(db, peer, request, *, now, context_valid, context_request=None):
    """Channel retains reply context. Recheck the verified peer before submission."""
    with db:
        db.execute("BEGIN IMMEDIATE")
        binding, project, body = db.execute("SELECT binding,project,body FROM inbox WHERE request=?",
                                            (request,)).fetchone() or (None, None, "")
        if body == "projects":
            expected = project_list(db, peer, binding)
            if db.execute("SELECT body FROM replies WHERE request=?", (request,)).fetchone() != (expected,):
                raise PermissionError("Project list changed")
        else:
            authorize(db, peer, binding, project, body.partition(" ")[0])
        if context_valid is not True:
            return None
        if not context_ready(db, peer, binding, context_request):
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
    if type(channel) is not str or channel not in CODECS or type(account) is not str or not account.strip():
        raise ValueError("Expected a work channel and account")
    with db:
        # Include revoked bindings: an in-flight submission can still be uncertain.
        return db.execute("""UPDATE replies SET state='unknown'
            WHERE state='sending' AND (request IN (
                SELECT i.request FROM inbox i JOIN bindings b USING(binding)
                WHERE b.channel=? AND b.account=?) OR reply IN (
                SELECT r.reply FROM receipt_routes r JOIN bindings b USING(binding)
                WHERE b.channel=? AND b.account=?))""", (channel, account, channel, account)).rowcount
