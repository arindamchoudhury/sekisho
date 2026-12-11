"""Harbor v0.26.0's Claude Code and Codex, set up by `sekisho use`.

Not a fork: `configure()` runs trial/setup.sh with the config folder
Harbor's own `run()` uses. SPIKE_ENV names the Sekisho environment, and
its key is read from keys.json here, so it is never in Harbor's saved job
config. Every command the agent user runs gets that key, and never a
provider key or URL that Harbor found on the host.
"""

import json
import os
import pathlib

from harbor.agents.installed.claude_code import ClaudeCode
from harbor.agents.installed.codex import Codex

HERE = pathlib.Path(__file__).resolve().parent
# Stage 0's keys, or the pilot's when SPIKE_KEYS says so.
KEYS = HERE / os.environ.get("SPIKE_KEYS", "keys.json")
DROPPED = {
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN", "OPENAI_API_KEY", "OPENAI_BASE_URL", "CODEX_API_KEY",
}


class Sekisho:
    """Comes before Harbor's class, so it wraps its `exec_as_agent`."""

    tool = ""

    async def exec_as_agent(self, environment, command, env=None, cwd=None, timeout_sec=None):
        kept = {k: v for k, v in (env or {}).items() if k not in DROPPED}
        key = json.loads(KEYS.read_text())[os.environ["SPIKE_ENV"]]["token"]
        kept |= {"SEKISHO_URL": "http://127.0.0.1:18080", "SEKISHO_KEY": key}
        return await super().exec_as_agent(
            environment, command, env=kept, cwd=cwd, timeout_sec=timeout_sec
        )

    async def run(self, instruction, environment, context):
        try:
            await super().run(instruction, environment, context)
        finally:
            # Not in the image: it mentions the hidden tests.
            await environment.upload_file(
                HERE / "trial" / "probe.py", "/tmp/spike-probe.py"
            )
            await self.exec_as_agent(
                environment, command="python /tmp/spike-probe.py", timeout_sec=60
            )

    async def sekisho_use(self, environment, variable, folder):
        await self.exec_as_agent(
            environment,
            command=(
                f'mkdir -p "${variable}" && '
                f"/bin/sh /opt/spike/setup.sh {os.environ['SPIKE_ENV']} {self.tool}"
            ),
            env={variable: folder},
            timeout_sec=120,
        )


class SekishoClaude(Sekisho, ClaudeCode):
    tool = "claude-code"

    async def configure(self, environment):
        await super().configure(environment)
        folder = (self.environment_logs_dir / "sessions").as_posix()
        await self.sekisho_use(environment, "CLAUDE_CONFIG_DIR", folder)


class SekishoCodex(Sekisho, Codex):
    tool = "codex"

    async def configure(self, environment):
        await super().configure(environment)
        await self._ensure_agent_owned_dir(environment, self._REMOTE_CODEX_HOME)
        await self.sekisho_use(environment, "CODEX_HOME", self._REMOTE_CODEX_HOME.as_posix())

    def build_cli_flags(self):
        ours = f"--profile sekisho-{os.environ['SPIKE_ENV']} --trust"
        return f"{super().build_cli_flags()} {ours}".strip()
