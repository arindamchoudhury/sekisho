"""The only thing trials can reach: forwards Sekisho's API (8080) and the
gateway (3000), and no other port. The targets' names exist only on the
stack's own network, so this can't forward to itself."""

import socket
import threading

TARGETS = {8080: ("real-sekisho", 8080), 3000: ("real-gateway", 3000)}


def pump(src, dst):
    try:
        while data := src.recv(65536):
            dst.sendall(data)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def serve(port, target):
    server = socket.create_server(("0.0.0.0", port))
    while True:
        client, _ = server.accept()
        try:
            up = socket.create_connection(target, timeout=10)
        except OSError:
            client.close()
            continue
        up.settimeout(None)
        threading.Thread(target=pump, args=(client, up), daemon=True).start()
        threading.Thread(target=pump, args=(up, client), daemon=True).start()


if __name__ == "__main__":
    first, *rest = TARGETS.items()
    for port, target in rest:
        threading.Thread(target=serve, args=(port, target), daemon=True).start()
    serve(*first)
