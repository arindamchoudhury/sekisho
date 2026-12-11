# What every trial starts from: the e2e tools image (Claude Code, Codex,
# uv, git, sekisho) plus Python with a pinned pytest. No
# SEKISHO_E2E_PLAIN_HTTP, no keys. Needs no build context:
#   docker build -t sekisho-spike-base:aa5dd01 - < stack/base.Dockerfile
# Then run check_pilot.py again.
FROM sekisho-spike-tools:aa5dd01
USER root
ENV UV_PYTHON_DOWNLOADS=never
RUN uv venv --python /usr/bin/python3 /opt/py \
 && uv pip install --python /opt/py/bin/python \
      --exclude-newer 2026-11-16T00:00:00Z --only-binary :all: pytest==8.4.2
ENV PATH=/opt/py/bin:$PATH
# Login shells, which Codex runs commands in, set PATH afresh.
RUN echo 'PATH=/opt/py/bin:$PATH' > /etc/profile.d/spike-python.sh
USER node
CMD ["sleep", "infinity"]
