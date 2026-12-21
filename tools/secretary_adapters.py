"""Offline adapters for verified work-account events. No platform connections."""
from dataclasses import dataclass, field

import secretary_channel as channel


def event_id(value):
    if type(value) is int and value > 0:
        return str(value)
    if type(value) is str and value.strip():
        return value
    raise ValueError("Missing or lossy event ID")


@dataclass(frozen=True)
class WorkChat:
    peer: channel.Peer
    binding: str
    _context: str | None = field(default=None, init=False, repr=False, compare=False)

    def ingest(self, db, raw, snapshot):
        """Caller advances the inbound cursor only after this returns."""
        channel.check_peer(self.peer)
        context = None
        if self.peer.channel == "qq":
            if (raw.get("scope") != "c2c" or raw.get("senderId") != self.peer.sender
                    or raw.get("peerId") != self.peer.chat or self.peer.chat != self.peer.sender
                    or raw.get("groupId") or raw.get("forward") or raw.get("quote")):
                raise PermissionError("Expected bound QQ peer")
            message, text = event_id(raw.get("messageId")), raw.get("text")
        else:
            if (type(raw.get("message_type")) is not int or raw["message_type"] != 1
                    or raw.get("group_id") or raw.get("from_user_id") != self.peer.sender
                    or self.peer.chat != self.peer.sender
                    or raw.get("to_user_id", self.peer.account) != self.peer.account):
                raise PermissionError("Expected bound Weixin peer")
            items = raw.get("item_list")
            if not isinstance(items, list) or len(items) != 1 or not isinstance(items[0], dict):
                raise ValueError("Expected one plain text item")
            item = items[0]
            if (type(item.get("type")) is not int or item["type"] != 1
                    or item.get("ref_msg") or not isinstance(item.get("text_item"), dict)):
                raise ValueError("Expected direct text")
            context = raw.get("context_token")
            if not isinstance(context, str) or not context.strip():
                raise ValueError("No reply context")
            message, text = event_id(raw.get("message_id")), item["text_item"].get("text")
        event = dict(channel=self.peer.channel, bindingId=self.binding, chatId=self.peer.chat,
                     eventId=message, text=text)
        request, fresh = channel.receive_event(db, self.peer, event, snapshot)
        if fresh:
            object.__setattr__(self, "_context", context)
        return request

    def expire(self):
        object.__setattr__(self, "_context", None)

    def pending(self, db, now):
        """Recover pending work even if the inbound cursor already advanced."""
        p = self.peer
        channel.check_peer(p)
        return [row[0] for row in db.execute("""
            SELECT i.request FROM inbox i JOIN replies r USING(request)
            JOIN bindings b USING(binding,channel,chat)
            WHERE b.active=1 AND b.binding=? AND b.channel=? AND b.account=?
              AND b.sender=? AND b.chat=? AND r.state='pending' AND r.retry_at<=?
            ORDER BY i.rowid""", (self.binding, p.channel, p.account, p.sender, p.chat, now))]

    def deliver(self, db, request, submit, *, now):
        """submit is a local test double. Exceptions never imply non-submission."""
        target = db.execute("SELECT event FROM inbox WHERE request=? AND binding=?",
                            (request, self.binding)).fetchone()
        if not target:
            raise PermissionError("Request belongs to another binding")
        qq = self.peer.channel == "qq"
        reply = channel.claim(db, self.peer, request, now=now,
                              context_valid=qq or self._context is not None)
        if not reply:
            return None
        if qq:
            payload = dict(target=dict(scope="c2c", targetId=self.peer.sender, msgId=target[0]),
                           text=reply["text"])
        else:
            payload = dict(msg=dict(from_user_id="", to_user_id=self.peer.sender,
                                    client_id=reply["replyId"], message_type=2, message_state=2,
                                    context_token=self._context,
                                    item_list=[dict(type=1, text_item=dict(text=reply["text"]))]))
        result = "uncertain"
        try:
            outcome = submit(payload)
            if outcome in ("accepted", "rejected", "not_submitted"):
                result = outcome
        finally:
            channel.finish(db, reply["replyId"], reply["attempt"], result, now=now)
        return result
