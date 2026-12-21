"""Exercise private work chat locally with synthetic events and a disposable project."""
import argparse
from contextlib import closing
from pathlib import Path
import sys
import tempfile
import time

import secretary_channel as channel
import secretary_drafts as drafts
from secretary_adapters import WorkChat
from secretary_worker import receive_and_reply


def event(platform, number, text):
    if platform == "qq":
        return dict(scope="c2c", senderId="owner", peerId="owner", messageId=number, text=text)
    return dict(message_type=1, from_user_id="owner", message_id=number,
                context_token=f"demo-{number}", item_list=[dict(type=1, text_item=dict(text=text))])


def work_chat(db, root, platform, identity):
    peer = channel.Peer(platform, "demo-work", "owner", "owner", True)
    binding = channel.bind(db, peer, {"demo": ["w1"]}, queries={"demo": ["status", "tasks", "alerts", "reviews"]},
                           catalogs={"demo": (root, ["report.md"])})
    chat = WorkChat(peer, binding)
    return chat, drafts.allow_local(db, binding, *identity)


def session(db, root, platform, commands):
    drafts.initialize(db)
    (root / "report.md").write_bytes(b"# Demo\n")
    identity = ("demo", "w1", "Writer", "demo-instance")
    dual = platform == "both"
    names = ("qq", "weixin") if dual else (platform,)
    chats = {name: work_chat(db, root, name, identity) for name in names}
    numbers = dict.fromkeys(names, 0)
    snapshot = dict(windows=[dict(secretary=False, alive=True, activity="Idle", queued=0, sent=1,
                                  progress=dict(window="w1", recent_alerts=[
                                      dict(sequence=1, kind="approval"), dict(sequence=2, kind="finished")],
                                      recent_incoming=[
                                      dict(mode="awo", status="done", id="demo-task")]))])
    previews = dict.fromkeys(names)
    snapshot["reviews"] = {("w1", "demo-task"): {"review": "pending_review", "rounds": 1}}
    for command in commands:
        command = command.strip()
        if command == "quit":
            return
        if not command:
            continue
        if dual:
            platform, _, command = command.partition(" ")
            command = command.strip()
            if platform not in chats or not command:
                print("Use qq or weixin followed by a command.")
                continue
            print(f"[{platform}] ", end="")
        chat, target = chats[platform]
        numbers[platform] += 1
        number = numbers[platform]
        if command == "confirm":
            preview = previews[platform]
            if not preview:
                print("No current draft.")
                continue
            command = "confirm " + preview
        if command.split(maxsplit=1)[0] == "draft":
            previews[platform] = None
            command = "\n".join(command.split(maxsplit=2))
        route = {"target": target} if command.startswith(("draft\n", "confirm ")) else {"snapshot": snapshot}

        def display(payload):
            text = payload["text"] if platform == "qq" else payload["msg"]["item_list"][0]["text_item"]["text"]
            print(text)
            return "accepted"

        try:
            result, _ = receive_and_reply(db, chat, event(platform, number, command),
                                          resolve=lambda *_: identity, submit=display,
                                          now=int(time.time()), **route)
        except (ValueError, PermissionError) as exc:
            print(f"Rejected: {exc}")
            continue
        if "target" in route:
            previews[platform] = None if result["confirmation"] else result["preview"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=["qq", "weixin", "both"])
    args = parser.parse_args()
    if args.platform == "both":
        print("Prefix each command with qq or weixin, e.g. qq status demo. Use quit to exit.")
    print("Offline demo only | status demo | tasks demo | reviews demo | alerts demo | files demo | draft new.md Write report | confirm | quit")
    with tempfile.TemporaryDirectory(prefix="maid-demo-") as folder:
        root = Path(folder)
        with closing(channel.open_store(root / "demo.sqlite")) as db:
            session(db, root, args.platform, sys.stdin)


if __name__ == "__main__":
    main()
