# syntax=docker/dockerfile:1
# The eight release 1 coding tools, uv and pipx, git, and the sekisho
# binary from the end-to-end image, for crates/sekisho-e2e/tests/delivery.rs.
# Compose builds it with the end-to-end image as the `sekisho` context; by
# hand:
#   docker buildx build --build-context sekisho=docker-image://sekisho-e2e:dev \
#     -f e2e/tools.Dockerfile -t sekisho-e2e-tools:dev e2e
#
# Each tool is the newest release at least 14 days old when this file was
# last changed (2026-11-28), and npm's --before holds their dependencies to
# the same day.

FROM node:22-trixie
RUN apt-get update  && apt-get install -y --no-install-recommends socat  && rm -rf /var/lib/apt/lists/*
COPY --from=ghcr.io/astral-sh/uv:0.13.8 /uv /uvx /usr/local/bin/
RUN npm install -g --no-fund --no-audit --before=2026-11-14T18:00:00Z \
        @anthropic-ai/claude-code@2.1.325 \
        @openai/codex@0.169.0 \
        @google/gemini-cli@0.68.0 \
        opencode-ai@1.19.5 \
        @github/copilot@1.0.112 \
        @earendil-works/pi-coding-agent@1.5.2 \
        @qwen-code/qwen-code@0.27.3 \
        @kilocode/cli@7.8.28 \
 && UV_TOOL_DIR=/opt/uv-tools UV_TOOL_BIN_DIR=/usr/local/bin \
    UV_EXCLUDE_NEWER=2026-11-14T18:00:00Z uv tool install pipx==1.18.16
COPY --from=sekisho /usr/local/bin/sekisho /usr/local/bin/sekisho
# No update checks, telemetry or downloads the tests didn't ask for; uv
# uses Debian's Python rather than fetching one.
ENV DISABLE_AUTOUPDATER=1 \
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
    GEMINI_TELEMETRY_ENABLED=false \
    OPENCODE_DISABLE_AUTOUPDATE=1 \
    UV_PYTHON_DOWNLOADS=never \
    SEKISHO_URL=http://127.0.0.1:18080
USER node
WORKDIR /home/node
# sekisho sends tokens over plain HTTP only to this computer, so the stack
# is reached on loopback ports, as from the host: Sekisho on 18080 (its
# public URL), the short-token replica on 18081, the gateway on 3000, and the
# mock server on 18000, where a tool that signs in to a server of its own
# (plan 5, task 17) finds it: some refuse a plain HTTP sign-in elsewhere.
CMD ["sh", "-c", "  socat TCP-LISTEN:18080,bind=127.0.0.1,fork,reuseaddr TCP:sekisho:8080 &   socat TCP-LISTEN:18081,bind=127.0.0.1,fork,reuseaddr TCP:sekisho-short:8080 &   socat TCP-LISTEN:3000,bind=127.0.0.1,fork,reuseaddr TCP:agentgateway:3000 &   socat TCP-LISTEN:18000,bind=127.0.0.1,fork,reuseaddr TCP:mock-model:8000 &   exec sleep infinity"]
