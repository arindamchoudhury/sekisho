"""Sets up an empty pilot stack from a config file:

  python3 stack/set_up_pilot.py pilot-config.json

Unless the config says `"mock": true`, it asks for the Anthropic and the
OpenAI key at a hidden prompt and sends each to Sekisho on 127.0.0.1,
which encrypts it. They go into no file, argument or output here.

It makes the admin, the providers and models (with the config's prices),
the two treatments, one environment per setup, a three-day key for each,
and one budget across all of them: the config's cap, over a rolling 30
days, so a new month doesn't reset it. Agents see the environments' names,
so they don't say which setup they are.

Writes pilot-keys.json (the environments' keys, mode 0600) and
pilot-setup.json (no secrets).
"""

import datetime
import decimal
import getpass
import json
import os
import pathlib
import secrets
import sys
import time

import provision

HERE = pathlib.Path(__file__).resolve().parent.parent
ENVIRONMENTS = {"hook": "team-a", "none": "team-b", "instruction": "team-c"}
ENTRIES = {
    "hook": {"plugins": ["test-gate@addons"]},
    "none": {},
    "instruction": {"instructions": ["run-tests@guides"]},
}
SOURCES = {"instructions": "guides", "plugins": "addons"}
KINDS = {"claude": "anthropic", "codex": "openai"}


def secrets_from_env():
    lines = (HERE / "pilot.env").read_text().split()
    return dict(line.split("=", 1) for line in lines)


def sign_in():
    """An access token for the pilot's admin."""
    values = secrets_from_env()
    provision.BOOTSTRAP = values["PILOT_BOOTSTRAP_TOKEN"]
    provision.PASSWORD = values["PILOT_ADMIN_PASSWORD"]
    provision.COOKIES.clear()
    return provision.sign_in()


def read_config(path):
    config = json.loads(pathlib.Path(path).read_text())
    assert decimal.Decimal(config["cap_usd"]) > 0, "cap_usd must be more than 0"
    assert isinstance(config["seed"], int), "seed must be a whole number"
    assert config.get("mock") in (None, False, True), "mock must be true or false"
    for tool in KINDS:
        for field in ("model", "input_price", "output_price"):
            value = config[tool][field]
            assert isinstance(value, str) and value and "REPLACE" not in value, (
                f"set {tool}.{field} in the config")
    return config


def main(path):
    config = read_config(path)
    mock = bool(config.get("mock"))
    if (HERE / "pilot-setup.json").exists():
        sys.exit("pilot-setup.json exists: this stack is set up already")
    token = sign_in()

    def api(method, where, body=None, ok=(200, 201, 202, 204)):
        status, _, text = provision.send(
            method, f"{provision.ADMIN}{where}", body=body, token=token)
        # Never the request's body: it may hold a provider key.
        assert status in ok, f"{method} {where}: {status} {text[:300]}"
        return status, json.loads(text) if text else None

    assert not api("GET", "/api/v1/providers")[1], "this stack isn't empty"
    me = api("GET", "/api/v1/me")[1]["id"]
    api("POST", "/api/v1/groups", {"name": "pilot"})
    api("PUT", f"/api/v1/groups/pilot/members/{me}")

    for tool, kind in KINDS.items():
        provider = {"name": f"{tool}-provider", "kind": kind}
        if mock:
            provider |= {"api_key": f"spike-{kind}-key", "base_url": "http://scripted:8000",
                         "allow_private_network": True}
        else:
            provider["api_key"] = getpass.getpass(f"{kind} API key (hidden): ").strip()
            assert provider["api_key"], "no key given"
        api("POST", "/api/v1/providers", provider)
        prices = {k: v for k, v in config[tool].items() if k.endswith("_price")}
        api("POST", "/api/v1/models",
            {"name": config[tool]["model"], "provider": provider["name"], **prices})
        del provider

    commits = {}
    for kind, source in SOURCES.items():
        root = HERE / "catalog" / kind
        files = {
            p.relative_to(root).as_posix(): p.read_text(encoding="utf-8")
            for p in sorted(root.rglob("*")) if p.is_file() and "__pycache__" not in p.parts
        }
        status, _, text = provision.send(
            "POST", f"{provision.MOCK}/_git/{source}/commit", body={"files": files})
        assert status == 200, text
        commits[source] = json.loads(text)["commit"]
        api("POST", "/api/v1/catalog-sources", {
            "name": source, "kind": kind, "allow_private_network": True,
            "url": f"http://mock-model:8000/git/{source}.git",
        })
        for _ in range(300):
            status, report = api(
                "GET", f"/api/v1/catalog-sources/{source}/syncs/latest", ok=(200, 404))
            if status == 200:
                break
            time.sleep(0.1)
        assert status == 200 and report["outcome"] == "ok" and not report.get("refused"), report

    # The budget comes before any key exists, so nothing can be spent
    # without it.
    budget = api("POST", "/api/v1/budgets", {
        "name": "pilot", "scope": "person", "person": me, "limit": config["cap_usd"],
        "window": "month", "calendar": False,
    })[1]["id"]

    models = [config[tool]["model"] for tool in KINDS]
    expires = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=3)
    keys = {}
    for setup, env in ENVIRONMENTS.items():
        api("PUT", f"/api/v1/environments/{env}", {
            "models": models, "access_groups": ["pilot"], **ENTRIES[setup],
            "default_models": {"anthropic": models[0], "openai": models[1]},
        })
        key = api("POST", "/api/v1/me/keys", {
            "environment": env, "name": f"trial-{secrets.token_hex(4)}",
            "expires_at": expires.strftime("%Y-%m-%dT%H:%M:%SZ"),
        })[1]
        keys[env] = {"id": key["id"], "token": key["token"]}

    fd = os.open(HERE / "pilot-keys.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f:
        json.dump(keys, f)
    (HERE / "pilot-setup.json").write_text(json.dumps({
        "config": config, "environments": ENVIRONMENTS, "budget": budget,
        "commits": commits, "keys_expire": expires.isoformat(),
    }, indent=1))
    print("ready:", ", ".join(f"{setup} is {env}" for setup, env in ENVIRONMENTS.items()),
          f"| cap ${config['cap_usd']}", "| mock" if mock else "| REAL PROVIDERS")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
