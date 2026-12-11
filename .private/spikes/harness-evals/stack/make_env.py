"""Writes ../pilot.env with random secrets for the pilot's stack (mode
0600), unless it exists: an existing stack needs the secrets it was made
with. Prints none of them."""

import base64
import os
import pathlib
import secrets

OUT = pathlib.Path(__file__).resolve().parent.parent / "pilot.env"

if OUT.exists():
    print(f"{OUT.name} exists; kept")
else:
    values = {
        "PILOT_ENCRYPTION_KEY": base64.b64encode(secrets.token_bytes(32)).decode(),
        "PILOT_BOOTSTRAP_TOKEN": secrets.token_urlsafe(32),
        "PILOT_GATEWAY_TOKEN": secrets.token_urlsafe(32),
        "PILOT_SESSION_KEY": secrets.token_hex(32),
        "PILOT_ADMIN_PASSWORD": secrets.token_urlsafe(36),
    }
    fd = os.open(OUT, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f:
        f.writelines(f"{name}={value}\n" for name, value in values.items())
    print(f"wrote {OUT.name}")
