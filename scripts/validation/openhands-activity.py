"""Run the desktop Activity smoke test with the pinned SDK and a loopback model."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[2]
PYTHON = ROOT / "tools/openhands-server/.venv/bin/python"


class Model(BaseHTTPRequestHandler):
    """Stream a fixed read command, then return the text observed by the SDK."""

    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        done = any(
            message.get("role") == "tool" and "orchid-73" in str(message.get("content"))
            for message in request["messages"]
        )
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        metadata = {
            "id": f"chatcmpl-activity-{time.time_ns()}",
            "created": int(time.time()),
            "model": "gpt-4o-mini",
            "object": "chat.completion.chunk",
        }

        def emit(delta, reason=None):
            choice = {"index": 0, "delta": delta, "finish_reason": reason}
            frame = json.dumps({**metadata, "choices": [choice]})
            self.wfile.write(f"data: {frame}\n\n".encode())
            self.wfile.flush()

        emit({"role": "assistant", "content": ""})
        if done:
            for fragment in ["or", "chid", "-", "73"]:
                emit({"content": fragment})
                time.sleep(0.4)
            emit({}, "stop")
        else:
            call = {
                "index": 0,
                "id": "call_read",
                "type": "function",
                "function": {
                    "name": "terminal",
                    "arguments": json.dumps(
                        {"command": "cat activity-sample.txt", "security_risk": "LOW"}
                    ),
                },
            }
            emit({"tool_calls": [call]})
            emit({}, "tool_calls")
        self.wfile.write(b"data: [DONE]\n\n")


def main():
    with (
        tempfile.TemporaryDirectory() as root,
        ThreadingHTTPServer(("127.0.0.1", 0), Model) as model,
    ):
        workspace = Path(root) / "TEST-OPENHANDS"
        workspace.mkdir()
        threading.Thread(target=model.serve_forever, daemon=True).start()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = {
            "PATH": os.environ["PATH"],
            "HOME": root,
            "RUNTIME": "process",
            "SESSION_API_KEY": "test-openhands-key",
            "LITELLM_LOCAL_MODEL_COST_MAP": "True",
        }
        with subprocess.Popen(
            [
                PYTHON,
                "-m",
                "openhands.agent_server",
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
            ],
            cwd=workspace,
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ) as server:
            try:
                deadline = time.monotonic() + 45
                while True:
                    if server.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError(
                            "Pinned OpenHands SDK server failed to start"
                        )
                    try:
                        with socket.create_connection(("127.0.0.1", port), timeout=1):
                            break
                    except OSError:
                        time.sleep(0.1)
                subprocess.run(
                    [
                        "cargo",
                        "test",
                        "--locked",
                        "--test",
                        "run",
                        "live_agent_activity_reaches_run_events",
                        "--",
                        "--ignored",
                        "--nocapture",
                    ],
                    cwd=ROOT,
                    check=True,
                    env={
                        **os.environ,
                        "OPENSYMPHONY_TEST_ACTIVITY": "openhands",
                        "OPENSYMPHONY_TEST_AGENT_PORT": str(port),
                        "OPENSYMPHONY_TEST_LLM_URL": f"http://127.0.0.1:{model.server_port}/v1",
                    },
                )
            finally:
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                model.shutdown()


if __name__ == "__main__":
    main()
