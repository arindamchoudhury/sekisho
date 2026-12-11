#!/bin/sh
# Prepares a trial: setup.sh <environment> <tool>. Refuses to go on when
# the internet is in reach, starts the relays, runs `sekisho use` in /app
# with the caller's CLAUDE_CONFIG_DIR or CODEX_HOME, and lists what it
# wrote, by hash. Needs SEKISHO_URL and SEKISHO_KEY.
set -eu
env_name=$1
tool=$2
mkdir -p /logs/agent
setsid nohup python /opt/spike/relay.py > /logs/agent/relay.log 2>&1 < /dev/null &
python - <<'E'
import socket
import time

# A tool that misses its Sekisho config falls back to its vendor's API (as
# Codex did in the first run), so nothing may start with a way out.
for host in ("1.1.1.1", "api.openai.com", "api.anthropic.com"):
    try:
        socket.create_connection((host, 443), timeout=3).close()
    except OSError:
        continue
    raise SystemExit(f"egress is open: reached {host}:443")
print("egress: blocked")

for port in (18080, 3000):
    for _ in range(50):
        try:
            socket.create_connection(("127.0.0.1", port), timeout=1).close()
            break
        except OSError:
            time.sleep(0.1)
    else:
        raise SystemExit(f"no relay on {port}")
E
touch /tmp/before-use
sleep 1
cd /app
sekisho use "$env_name" --target "$tool" > /logs/agent/use.txt 2>&1 || {
  cat /logs/agent/use.txt
  exit 1
}
if [ "$tool" = codex ]; then
  # Sekisho's CLI ignores CODEX_HOME (Vars::from_process drops it), so its
  # profile is in ~/.codex: copy it to where Codex reads it. Codex ignores
  # a missing profile without a word, so check.
  profile="sekisho-$env_name.config.toml"
  home="${CODEX_HOME:-$HOME/.codex}"
  if [ ! -f "$home/$profile" ]; then
    cp "$HOME/.codex/$profile" "$home/$profile"
    echo "copied $profile to $home" >> /logs/agent/use.txt
  fi
  grep -q 'base_url = "http://127.0.0.1:3000/' "$home/$profile"
else
  grep -q '"ANTHROPIC_BASE_URL": "http://127.0.0.1:3000/' .claude/settings.local.json
fi
find /app "$HOME" ${CLAUDE_CONFIG_DIR:+"$CLAUDE_CONFIG_DIR"} ${CODEX_HOME:+"$CODEX_HOME"} \
  -type f -newer /tmp/before-use -not -path '/app/.git/objects/*' -exec sha256sum {} + \
  | sort -k 2 -u > /logs/agent/delivered.txt
{
  echo "claude $(claude --version)"
  codex --version
  sekisho --version
} > /logs/agent/versions.txt 2>&1
cat /logs/agent/use.txt
