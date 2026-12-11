"""Loopback relays inside a trial: Sekisho on 18080 and the gateway on
3000. About calls to the gateway it logs:

  relay.jsonl      each request's path, x-sekisho-tool header and kind of
                   credential, never the credential
  responses.jsonl  each answer's status and encoding, and the model the
                   provider says answered, never the rest
"""

import json
import re
import socket
import threading
import time

REQUESTS = "/logs/agent/relay.jsonl"
RESPONSES = "/logs/agent/responses.jsonl"
HEAD = re.compile(rb"(?:POST|GET) (\S+) HTTP/1\.1\r\n(.*?)\r\n\r\n", re.S)
STATUS = re.compile(rb"HTTP/1\.1 (\d{3})[^\r]*\r\n(.*?)\r\n\r\n", re.S)
MODEL = re.compile(rb'"model"\s*:\s*"([^"\\]{1,120})"')
LOCK = threading.Lock()


def write(path, fact):
    with LOCK, open(path, "a") as f:
        f.write(json.dumps({"at": time.time(), **fact}) + "\n")


def fields(head):
    headers = {}
    for line in head.decode("latin-1").split("\r\n"):
        name, _, value = line.partition(":")
        headers[name.strip().lower()] = value.strip()
    return headers


def note_request(data, state):
    for path, head in HEAD.findall(data):
        headers = fields(head)
        write(REQUESTS, {
            "path": path.decode("latin-1"),
            "x-sekisho-tool": headers.get("x-sekisho-tool"),
            "bearer_sek": headers.get("authorization", "").startswith("Bearer sek_"),
            "x_api_key_sent": "x-api-key" in headers,
        })


def note_response(data, state):
    found = STATUS.search(data)
    if found:
        state["model"] = None
        write(RESPONSES, {
            "status": int(found.group(1)),
            "encoding": fields(found.group(2)).get("content-encoding"),
        })
    if state.get("model") is None:
        model = MODEL.search(data)
        if model:
            state["model"] = model.group(1).decode("latin-1")
            write(RESPONSES, {"model": state["model"]})


def pump(src, dst, note):
    # Heads fit one read here; a split one would be missed, never changed.
    state = {}
    try:
        while data := src.recv(65536):
            if note:
                try:
                    note(data, state)
                except Exception as e:  # logging never breaks a call
                    print("relay:", type(e).__name__, flush=True)
            dst.sendall(data)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def serve(port, target, requests, responses):
    server = socket.create_server(("127.0.0.1", port))
    while True:
        client, _ = server.accept()
        try:
            up = socket.create_connection(target, timeout=10)
        except OSError:
            client.close()
            continue
        up.settimeout(None)
        threading.Thread(target=pump, args=(client, up, requests), daemon=True).start()
        threading.Thread(target=pump, args=(up, client, responses), daemon=True).start()


if __name__ == "__main__":
    threading.Thread(
        target=serve, args=(18080, ("sekisho", 8080), None, None), daemon=True
    ).start()
    serve(3000, ("agentgateway", 3000), note_request, note_response)
