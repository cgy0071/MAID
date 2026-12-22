"""Claude CLI against a loopback-only Messages fixture and the Rust test hub."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

root = Path(sys.argv[1])
task = sys.argv[2]
tool = "mcp__maid_receipts__reply"
observed = []


class Messages(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path.split("?")[0] != "/v1/messages":
            self.send_error(404)
            return
        content = data["messages"][-1]["content"]
        result = next((item for item in content if isinstance(item, dict)
                       and item.get("tool_use_id") == "toolu_local"), None)
        if result:
            assert not result.get("is_error") and "Reply recorded." in str(result)
            block = dict(type="text", text="received")
            observed.append("ack")
        elif tool in [entry["name"] for entry in data.get("tools", [])] and not observed:
            block = dict(type="tool_use", id="toolu_local", name=tool,
                         input=dict(task_id=task, summary="回执 ‘验证’"))
            observed.append("reply")
        else:
            block = dict(type="text", text="no tool")
        reason = "tool_use" if block["type"] == "tool_use" else "end_turn"
        msg = dict(id="msg_local", type="message", role="assistant", model=data["model"],
                   content=[block], stop_reason=reason, stop_sequence=None,
                   usage=dict(input_tokens=10, output_tokens=5))
        if data.get("stream"):
            start = dict(block)
            if reason == "tool_use":
                delta = dict(type="input_json_delta", partial_json=json.dumps(block["input"]))
                start["input"] = {}
            else:
                delta = dict(type="text_delta", text=block["text"])
                start["text"] = ""
            events = [
                dict(type="message_start", message=dict(msg, content=[], stop_reason=None)),
                dict(type="content_block_start", index=0, content_block=start),
                dict(type="content_block_delta", index=0, delta=delta),
                dict(type="content_block_stop", index=0),
                dict(type="message_delta", delta=dict(stop_reason=reason, stop_sequence=None),
                     usage=dict(output_tokens=5)),
                dict(type="message_stop")]
            body = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events)
        else:
            body = json.dumps(msg)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream" if data.get("stream") else "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body.encode())


with ThreadingHTTPServer(("127.0.0.1", 0), Messages) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "COMSPEC", "PATHEXT", "WINDIR")
           if k in os.environ}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "CLAUDE_CONFIG_DIR"):
        env[key] = str(root)
    env.update(ANTHROPIC_API_KEY="offline-fixture", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
               ANTHROPIC_BASE_URL=f"http://127.0.0.1:{server.server_port}",
               HTTP_PROXY="http://127.0.0.1:1", HTTPS_PROXY="http://127.0.0.1:1",
               NO_PROXY="127.0.0.1", ENABLE_TOOL_SEARCH="false")
    config = {"mcpServers": {"maid_receipts": {"command": sys.executable,
              "args": ["-I", "-B", str(Path(__file__).with_name("awo_stdio.py")), str(root)]}}}
    client = subprocess.run([shutil.which("claude.exe"), "-p", "Record the fixture reply.",
                             "--strict-mcp-config", "--mcp-config", json.dumps(config),
                             "--tools", "", "--allowedTools", tool, "--no-session-persistence"],
                            cwd=root, env=env, capture_output=True, timeout=35)
    server.shutdown()
    if client.returncode or observed != ["reply", "ack"]:
        raise RuntimeError(f"Claude exit={client.returncode}, observed={observed}")
