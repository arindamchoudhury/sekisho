"""Writes stage 0's Harbor tasks into tasks/, one per scenario, all from
toy/. They differ only in the `[scenario:...]` marker the scripted model
reads. make_pilot.py uses the same templates for the real tasks."""

import pathlib
import shutil

HERE = pathlib.Path(__file__).resolve().parent
SCENARIOS = ["wrong-then-fix", "correct", "stubborn", "pytest-error"]

TASK = """schema_version = "1.3"

artifacts = [{{ source = "/app", exclude = [".git", "__pycache__", ".pytest_cache"] }}]

[task]
name = "spike/{name}"
description = "{name}"
authors = []
keywords = []

[agent]
timeout_sec = {seconds}

[environment]
build_timeout_sec = 600.0
cpus = 2
memory_mb = 2048

[verifier]
timeout_sec = 120.0
environment_mode = "separate"

[verifier.environment]
network_mode = "no-network"
build_timeout_sec = 600.0
cpus = 1
memory_mb = 1024
"""

# {changes} is the toy's answers for the scripted model; the real tasks
# have none.
ENVIRONMENT = """FROM sekisho-spike-base:aa5dd01
USER root
COPY --chown=node:node repo/ /app/
{changes}COPY trial/ /opt/spike/
RUN mkdir -p /logs/agent && chown -R node:node /app /logs
USER node
WORKDIR /app
RUN git init -q && git add -A \\
 && git -c user.email=spike@example.com -c user.name=spike commit -q -m start
"""

# Joins only the internal network, where the relay finds Sekisho and the
# gateway and nothing else is in reach.
COMPOSE = """services:
  main:
    pull_policy: never
    networks: [spike]
networks:
  spike:
    name: sekisho-spike-trials
    external: true
"""

VERIFIER = """FROM sekisho-spike-base:aa5dd01
USER root
COPY . /tests/
RUN chmod 755 /tests/test.sh
"""

SOLVE = """#!/bin/sh
cp /opt/changes/right/money.py /app/shop/money.py
cp /opt/changes/right/price.py /app/shop/price.py
"""


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def copy_trial(task):
    """What runs in a trial, but not probe.py: it mentions the hidden
    tests, so harbor_agents.py uploads it after the agent has finished."""
    shutil.copytree(
        HERE / "trial", task / "environment" / "trial",
        ignore=shutil.ignore_patterns("probe.py", "__pycache__"),
    )


def main():
    tasks = HERE / "tasks"
    shutil.rmtree(tasks, ignore_errors=True)
    toy = HERE / "toy"
    for name in SCENARIOS:
        task = tasks / name
        write(task / "task.toml", TASK.format(name=name, seconds="300.0"))
        prompt = (toy / "instruction.md").read_text(encoding="utf-8")
        write(task / "instruction.md", f"{prompt}\n[scenario:{name}]\n")
        write(task / "environment" / "Dockerfile",
              ENVIRONMENT.format(changes="COPY changes/ /opt/changes/\n"))
        write(task / "environment" / "docker-compose.yaml", COMPOSE)
        shutil.copytree(toy / "repo", task / "environment" / "repo")
        shutil.copytree(toy / "changes", task / "environment" / "changes")
        copy_trial(task)
        write(task / "tests" / "Dockerfile", VERIFIER)
        shutil.copy(toy / "test.sh", task / "tests" / "test.sh")
        shutil.copytree(toy / "hidden", task / "tests" / "hidden")
        shutil.copytree(toy / "repo" / "tests", task / "tests" / "visible")
        write(task / "solution" / "solve.sh", SOLVE)
    print("tasks:", ", ".join(SCENARIOS))


if __name__ == "__main__":
    main()
