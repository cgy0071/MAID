"""Built-in private message formats and reply requirements. No I/O."""
from types import MappingProxyType


def event_id(value):
    if type(value) is int and value > 0:
        return str(value)
    if type(value) is str and value.strip():
        return value
    raise ValueError("Missing or lossy event ID")


class QQ:
    requires_context = False

    @staticmethod
    def parse(peer, raw):
        if (raw.get("scope") != "c2c" or raw.get("senderId") != peer.sender
                or raw.get("peerId") != peer.chat or peer.chat != peer.sender
                or raw.get("groupId") not in (None, "")
                or raw.get("forward") is not None and raw["forward"] is not False
                or raw.get("quote") is not None):
            raise PermissionError("Expected bound QQ peer")
        message, text = event_id(raw.get("messageId")), raw.get("text")
        return message, text, None

    @staticmethod
    def encode(peer, event, reply, context):
        return dict(target=dict(scope="c2c", targetId=peer.sender, msgId=event),
                    text=reply["text"])


class Weixin:
    requires_context = True

    @staticmethod
    def parse(peer, raw):
        if (type(raw.get("message_type")) is not int or raw["message_type"] != 1
                or raw.get("group_id") not in (None, "") or raw.get("from_user_id") != peer.sender
                or peer.chat != peer.sender
                or raw.get("to_user_id", peer.account) != peer.account):
            raise PermissionError("Expected bound Weixin peer")
        items = raw.get("item_list")
        if not isinstance(items, list) or len(items) != 1 or not isinstance(items[0], dict):
            raise ValueError("Expected one plain text item")
        item = items[0]
        if (type(item.get("type")) is not int or item["type"] != 1
                or item.get("ref_msg") is not None or not isinstance(item.get("text_item"), dict)):
            raise ValueError("Expected direct text")
        context = raw.get("context_token")
        if not isinstance(context, str) or not context.strip():
            raise ValueError("No reply context")
        message, text = event_id(raw.get("message_id")), item["text_item"].get("text")
        return message, text, context

    @staticmethod
    def encode(peer, event, reply, context):
        return dict(msg=dict(from_user_id="", to_user_id=peer.sender,
                             client_id=reply["replyId"], message_type=2, message_state=2,
                             context_token=context,
                             item_list=[dict(type=1, text_item=dict(text=reply["text"]))]))


# Only built-in codecs may interpret platform fields. No event-selected imports.
CODECS = MappingProxyType({"qq": QQ, "weixin": Weixin})
