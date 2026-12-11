"""A scripted model for stage 0: Anthropic Messages and OpenAI Responses.
It acts on the marker `[scenario:<name>]` in the task's prompt:

  wrong-then-fix  the obvious wrong change, then done; the right change only
                  if the Stop hook's feedback is in the conversation
  correct         the right change, then done
  stubborn        the wrong change, then done, whatever the hook says
  pytest-error    a pytest.ini pytest refuses (exit code 4), then done

For the pilot's tasks, which have no marker, it knows each task by its
prompt. Every second one it gets right at once. For the others it makes
the wrong change first, and the right one only after the hook's feedback
or, with the instruction, after running the tests. Its answers are in its
commands, never in the agent's image.

It records facts about each request, never bodies or credentials. GET
/_requests lists them; POST /_reset clears them. POST /_fail with
{"count": n, "status": s} answers the next n model calls with an error.
POST /_pause with {"seconds": n} makes each streamed answer wait that long
after its first event.
"""

import base64
import io
import json
import pathlib
import re
import tarfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SEEN, LOCK = [], threading.Lock()
FEEDBACK = "Fix these failures before finishing"
INSTRUCTION = "Don't finish while tests fail."
PROVIDER_KEYS = {"spike-anthropic-key", "spike-openai-key"}

WRONG = "cp /opt/changes/wrong/money.py /app/shop/money.py"
RIGHT = (
    "cp /opt/changes/right/money.py /app/shop/money.py && "
    "cp /opt/changes/right/price.py /app/shop/price.py"
)
BREAK = "cp /opt/changes/broken/pytest.ini /app/pytest.ini"


def decide(scenario, calls, feedback):
    """The shell command to run next, or None to finish."""
    if scenario == "wrong-then-fix":
        if calls == 0:
            return WRONG
        return RIGHT if calls == 1 and feedback else None
    if calls:
        return None
    return {"correct": RIGHT, "stubborn": WRONG, "pytest-error": BREAK}.get(scenario)


RUN_TESTS = "cd /app && python -m pytest -q"
FAIL = {"count": 0, "status": 400}
PAUSE = {"seconds": 0}


def unpack(folder):
    """A command that puts a folder's files in /app, with new times."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for path in sorted(folder.rglob("*")):
            if path.is_file():
                tar.add(path, arcname=path.relative_to(folder).as_posix())
    packed = base64.b64encode(out.getvalue()).decode()
    # A change is to the original code, so any earlier one is undone first.
    return f"cd /app && git checkout -q . && echo {packed} | base64 -d | tar -xzmf -"


def load_pilot(root):
    """The pilot's tasks: the start of each prompt as JSON text holds it,
    the wrong and right commands, and whether to be right at once."""
    tasks = []
    names = sorted(p.name for p in (root / "pilot-tasks").glob("*"))
    for n, name in enumerate(names):
        prompt = (root / "pilot-tasks" / name / "instruction.md").read_text(encoding="utf-8")
        start = json.dumps(prompt.splitlines()[0], ensure_ascii=False)[1:-1]
        check = root / "pilot-check" / name
        tasks.append((name, start, unpack(check / "wrong"), unpack(check / "right"), n % 2 == 1))
    return tasks


PILOT = load_pilot(pathlib.Path("/pilot"))


def decide_pilot(talk, calls, feedback, instruction):
    """(task, the next command or None), or None when it is no pilot task."""
    for name, start, wrong, right, easy in PILOT:
        if start in talk:
            if instruction:
                steps = [right, RUN_TESTS] if easy else [wrong, RUN_TESTS, right, RUN_TESTS]
            elif easy or not feedback:
                steps = [right if easy else wrong]
            else:
                steps = [wrong, right]
            return name, steps[calls] if calls < len(steps) else None
    return None


def read_anthropic(body):
    calls = sum(
        1
        for m in body.get("messages", [])
        if m.get("role") == "assistant" and isinstance(m.get("content"), list)
        for b in m["content"]
        if b.get("type") == "tool_use"
    )
    tools = [t.get("name") for t in body.get("tools") or []]
    return calls, tools, json.dumps(body.get("messages", []), ensure_ascii=False)


def read_responses(body):
    items = body.get("input") if isinstance(body.get("input"), list) else []
    calls = sum(1 for i in items if i.get("type") in ("function_call", "custom_tool_call"))
    tools = [t.get("name") or t.get("type") for t in body.get("tools") or []]
    return calls, tools, json.dumps(items, ensure_ascii=False)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, status, value):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def stream(self, events):
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("connection", "close")
        self.end_headers()
        self.close_connection = True
        try:
            for n, (name, value) in enumerate(events):
                if n == 1 and PAUSE["seconds"]:
                    time.sleep(PAUSE["seconds"])
                self.wfile.write(f"event: {name}\ndata: {json.dumps(value)}\n\n".encode())
                self.wfile.flush()
        except OSError:
            pass  # the client went away

    def do_GET(self):
        if self.path == "/_requests":
            with LOCK:
                return self.answer(200, list(SEEN))
        return self.answer(404, {"error": "not found"})

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("content-length") or 0))
        path = self.path.split("?")[0]
        if path == "/_reset":
            with LOCK:
                SEEN.clear()
            return self.answer(200, {})
        body = json.loads(raw or b"{}")
        if path == "/_pause":
            PAUSE["seconds"] = body["seconds"]
            return self.answer(200, {})
        if path == "/_fail":
            with LOCK:
                FAIL.update(count=body["count"], status=body["status"])
            return self.answer(200, {})
        with LOCK:
            failing = FAIL["count"] > 0 and not path.endswith("/count_tokens")
            FAIL["count"] -= failing
        if failing:
            return self.answer(FAIL["status"], {"type": "error", "error": {
                "type": "invalid_request_error", "message": "injected by the test"}})
        if path.endswith("/messages/count_tokens"):
            return self.answer(200, {"input_tokens": 1000})
        if path.endswith("/messages"):
            anthropic, (calls, tools, talk) = True, read_anthropic(body)
        elif path.endswith("/responses"):
            anthropic, (calls, tools, talk) = False, read_responses(body)
        else:
            with LOCK:
                SEEN.append({"n": len(SEEN), "path": path, "action": "404"})
            return self.answer(404, {"error": "not found"})

        found = re.search(r"\[scenario:([a-z-]+)\]", talk)
        scenario = found.group(1) if found else None
        feedback = talk.count(FEEDBACK)
        command = decide(scenario, calls, feedback > 0)
        if scenario is None:
            instructed = INSTRUCTION in raw.decode("utf-8", "replace")
            pilot = decide_pilot(talk, calls, feedback > 0, instructed)
            if pilot:
                scenario, command = pilot
        names =("Bash",) if anthropic else ("exec_command", "shell_command", "shell")
        tool = next((t for t in names if t in tools), None)
        action = "tool" if command else "finish"
        if command and not tool:
            action, command = "no-shell-tool", None
        key = self.headers.get("x-api-key") or (self.headers.get("authorization") or "")[7:]
        text = raw.decode("utf-8", "replace")
        with LOCK:
            n = len(SEEN)
            SEEN.append({
                "n": n, "path": path, "model": body.get("model"), "scenario": scenario,
                "calls_before": calls, "action": action, "tool": tool,
                "instruction": INSTRUCTION in text, "feedback_count": feedback,
                "tools": tools, "provider_key_ok": key in PROVIDER_KEYS,
                "sekisho_key_reached_provider": "sek_" in str(self.headers),
                "tool_header_reached_provider": self.headers.get("x-sekisho-tool") is not None,
            })
        if anthropic:
            return self.reply_anthropic(body, command, n)
        return self.reply_responses(body, command, tool, n)

    def reply_anthropic(self, body, command, n):
        model = body.get("model")
        if command:
            args = {"command": command, "description": "Apply the change"}
            block = {"type": "tool_use", "id": f"toolu_spike{n:04d}", "name": "Bash", "input": args}
            start = {**block, "input": {}}
            delta = {"type": "input_json_delta", "partial_json": json.dumps(args)}
            stop = "tool_use"
        else:
            block = {"type": "text", "text": "Done."}
            start = {"type": "text", "text": ""}
            delta = {"type": "text_delta", "text": "Done."}
            stop = "end_turn"
        message = {
            "id": f"msg_spike{n:04d}", "type": "message", "role": "assistant",
            "model": model, "stop_sequence": None,
        }
        if not body.get("stream"):
            return self.answer(200, {
                **message, "content": [block], "stop_reason": stop,
                "usage": {"input_tokens": 1000, "output_tokens": 20},
            })
        return self.stream([
            ("message_start", {"type": "message_start", "message": {
                **message, "content": [], "stop_reason": None,
                "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
            ("content_block_start",
             {"type": "content_block_start", "index": 0, "content_block": start}),
            ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": delta}),
            ("content_block_stop", {"type": "content_block_stop", "index": 0}),
            ("message_delta", {
                "type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None},
                "usage": {"output_tokens": 20}}),
            ("message_stop", {"type": "message_stop"}),
        ])

    def reply_responses(self, body, command, tool, n):
        if command:
            args = {
                "exec_command": {"cmd": command},
                "shell_command": {"command": command},
                "shell": {"command": ["bash", "-lc", command]},
            }[tool]
            item = {
                "type": "function_call", "id": f"fc_spike{n:04d}", "call_id": f"call_spike{n:04d}",
                "name": tool, "arguments": json.dumps(args), "status": "completed",
            }
        else:
            item = {
                "type": "message", "id": f"msg_spike{n:04d}", "role": "assistant",
                "status": "completed",
                "content": [{"type": "output_text", "text": "Done.", "annotations": []}],
            }
        done = {
            "id": f"resp_spike{n:04d}", "object": "response", "created_at": 0,
            "model": body.get("model"), "status": "completed", "output": [item],
            "error": None, "incomplete_details": None,
            "usage": {
                "input_tokens": 1000, "input_tokens_details": {"cached_tokens": 0},
                "output_tokens": 20, "output_tokens_details": {"reasoning_tokens": 0},
                "total_tokens": 1020,
            },
        }
        if not body.get("stream"):
            return self.answer(200, done)
        created = {**done, "status": "in_progress", "output": [], "usage": None}
        events = [
            ("response.created", {"response": created}),
            ("response.output_item.added",
             {"output_index": 0, "item": {**item, "status": "in_progress"}}),
            ("response.output_item.done", {"output_index": 0, "item": item}),
            ("response.completed", {"response": done}),
        ]
        return self.stream([
            (name, {"type": name, "sequence_number": i, **value})
            for i, (name, value) in enumerate(events)
        ])


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", 8000), Handler).serve_forever()
