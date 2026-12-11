"""Sets up stage 0 in the spike's stack, standard library only:

  - the first admin (the e2e fixture's account, on 127.0.0.1 only);
  - two providers, both the scripted model, and a model on each;
  - the two treatments as catalog entries, from the mock's Git server;
  - an environment per setup, which differ only in those entries, and
    `spike-broke`, whose budget runs out after one call;
  - a key for each environment that expires tomorrow, and one budget for
    the keys' owner across all environments.

Writes the keys to keys.json (mode 0600), and prints none of them.
"""

import base64
import datetime
import hashlib
import html
import json
import os
import pathlib
import re
import secrets
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent.parent
ADMIN = "http://127.0.0.1:18080"
DEX = "http://127.0.0.1:5556"
MOCK = "http://127.0.0.1:18000"
REDIRECT = "http://127.0.0.1:1/callback"
# The e2e fixture's account and bootstrap token (crates/sekisho-e2e).
BOOTSTRAP = "e2e-bootstrap-token-0123456789"
EMAIL = "e2e-admin@example.com"
PASSWORD = "plumber galaxy orbit fern e2e admin 42"
GROUP = "spike"

SETUPS = {
    "spike-none": {},
    "spike-instruction": {"instructions": ["run-tests@spike-instructions"]},
    "spike-hook": {"plugins": ["test-gate@spike-plugins"]},
    "spike-broke": {},
}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


OPENER = urllib.request.build_opener(NoRedirect)
COOKIES = {}


def send(method, url, form=None, body=None, token=None, cookies=False):
    """(status, headers, text)"""
    headers, data = {}, None
    if form is not None:
        data = urllib.parse.urlencode(form).encode()
        headers["content-type"] = "application/x-www-form-urlencoded"
    if body is not None:
        data = json.dumps(body).encode()
        headers["content-type"] = "application/json"
    if token:
        headers["authorization"] = f"Bearer {token}"
    if cookies and COOKIES:
        headers["cookie"] = "; ".join(f"{k}={v}" for k, v in COOKIES.items())
    request = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        answer = OPENER.open(request, timeout=30)
    except urllib.error.HTTPError as e:
        answer = e
    text = answer.read().decode("utf-8", "replace")
    if cookies:
        for line in answer.headers.get_all("set-cookie") or []:
            name, _, value = line.split(";")[0].partition("=")
            if "Max-Age=0" in line:
                COOKIES.pop(name, None)
            else:
                COOKIES[name] = value
    return answer.status, answer.headers, text


def sign_in():
    status, _, _ = send("GET", f"{ADMIN}/setup")
    if status == 200:
        status, _, text = send("POST", f"{ADMIN}/setup", form={
            "bootstrap_token": BOOTSTRAP, "email": EMAIL, "name": "Spike Admin",
            "password": PASSWORD, "confirm": PASSWORD,
        })
        assert status == 200, text
    verifier = secrets.token_urlsafe(48)
    digest = hashlib.sha256(verifier.encode()).digest()
    here = f"{ADMIN}/oauth/authorize?" + urllib.parse.urlencode({
        "response_type": "code", "client_id": "sekisho-cli", "redirect_uri": REDIRECT,
        "state": "spike", "code_challenge_method": "S256",
        "code_challenge": base64.urlsafe_b64encode(digest).rstrip(b"=").decode(),
    })
    for _ in range(120):  # 503 while Sekisho registers with Dex
        answer = send("GET", here, cookies=True)
        if answer[0] != 503:
            break
        time.sleep(0.25)
    posted = False
    for _ in range(25):
        status, headers, text = answer
        if 300 <= status < 400:
            here = urllib.parse.urljoin(here, headers["location"])
            if here.startswith(REDIRECT):
                break
            answer = send("GET", here, cookies=True)
            continue
        assert here.startswith(DEX), f"{status} on Sekisho's page"
        form = re.search(r'<form method="post"[^>]*action="([^"]*)"', text)
        link = re.search(r'href="([^"]*/auth/local[^"]*)"', text)
        if form:
            assert not posted, "Dex refused the sign-in"
            posted = True
            here = urllib.parse.urljoin(here, html.unescape(form.group(1)))
            answer = send("POST", here, form={"login": EMAIL, "password": PASSWORD}, cookies=True)
        else:
            assert link, f"{status} at Dex"
            here = urllib.parse.urljoin(here, html.unescape(link.group(1)))
            answer = send("GET", here, cookies=True)
    query = dict(urllib.parse.parse_qsl(urllib.parse.urlparse(here).query))
    assert query.get("iss") == ADMIN and query.get("state") == "spike" and "code" in query
    status, _, text = send("POST", f"{ADMIN}/oauth/token", form={
        "grant_type": "authorization_code", "client_id": "sekisho-cli",
        "code": query["code"], "redirect_uri": REDIRECT, "code_verifier": verifier,
    })
    assert status == 200, text
    return json.loads(text)["access_token"]


def main():
    token = sign_in()

    def api(method, path, body=None, ok=(200, 201, 202, 204)):
        status, _, text = send(method, f"{ADMIN}{path}", body=body, token=token)
        assert status in ok, f"{method} {path}: {status} {text}"
        return status, json.loads(text) if text else None

    me = api("GET", "/api/v1/me")[1]["id"]
    api("POST", "/api/v1/groups", {"name": GROUP}, ok=(201, 409))
    api("PUT", f"/api/v1/groups/{GROUP}/members/{me}")

    for kind in ("anthropic", "openai"):
        api("POST", "/api/v1/providers", {
            "name": f"spike-{kind}", "kind": kind, "api_key": f"spike-{kind}-key",
            "base_url": "http://scripted:8000", "allow_private_network": True,
        }, ok=(201, 409))
    for model, provider in (("spike-claude", "spike-anthropic"), ("spike-gpt", "spike-openai")):
        api("POST", "/api/v1/models", {
            "name": model, "provider": provider, "input_price": "3", "output_price": "15",
        }, ok=(201, 409))

    commits = {}
    for kind in ("instructions", "plugins"):
        root = HERE / "catalog" / kind
        files = {
            p.relative_to(root).as_posix(): p.read_text(encoding="utf-8")
            for p in sorted(root.rglob("*")) if p.is_file()
        }
        status, _, text = send("POST", f"{MOCK}/_git/spike-{kind}/commit", body={"files": files})
        assert status == 200, text
        commits[kind] = json.loads(text)["commit"]
        status, answer = api("POST", "/api/v1/catalog-sources", {
            "name": f"spike-{kind}", "kind": kind, "allow_private_network": True,
            "url": f"http://mock-model:8000/git/spike-{kind}.git",
        })
        for _ in range(300):
            status, report = api(
                "GET", f"/api/v1/catalog-sources/spike-{kind}/syncs/latest", ok=(200, 404))
            if status == 200:
                break
            time.sleep(0.1)
        assert report["outcome"] == "ok" and not report.get("refused"), report
        print(f"{kind}: commit {commits[kind]}")

    tomorrow = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=1)
    expires = tomorrow.strftime("%Y-%m-%dT%H:%M:%SZ")
    keys = {}
    for env, entries in SETUPS.items():
        api("PUT", f"/api/v1/environments/{env}", {
            "models": ["spike-claude", "spike-gpt"],
            "default_models": {"anthropic": "spike-claude", "openai": "spike-gpt"},
            "access_groups": [GROUP], **entries,
        })
        key = api("POST", "/api/v1/me/keys", {
            "environment": env, "name": f"trial-{secrets.token_hex(4)}", "expires_at": expires,
        })[1]
        keys[env] = {"id": key["id"], "token": key["token"]}

    budgets = {}
    for name, body in {
        "spike-all": {"scope": "person", "person": me, "limit": "5"},
        **{env: {"scope": "environment", "environment": env,
                 "limit": "0.001" if env == "spike-broke" else "5"} for env in SETUPS},
    }.items():
        answer = api("POST", "/api/v1/budgets", {"name": name, "window": "month", **body})[1]
        budgets[name] = answer["id"]

    out = HERE / "keys.json"
    fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        json.dump(keys, f)
    (HERE / "setup.json").write_text(json.dumps({
        "commits": commits, "budgets": budgets,
        "environments": {e: api("GET", f"/api/v1/environments/{e}")[1] for e in SETUPS},
    }, indent=1))
    print("environments:", ", ".join(keys))


if __name__ == "__main__":
    sys.exit(main())
