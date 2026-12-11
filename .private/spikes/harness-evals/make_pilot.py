"""Writes the real tasks from pilot/*.task:

  pilot-tasks/<name>/   the Harbor task. Its answers are only in
                        solution/, which only Harbor's oracle gets
  pilot-check/<name>/   the changes check_pilot.py tries

A .task file is sections, each starting with a line `=== <path>`:

  about           the trap, for us; it goes nowhere
  instruction.md  the prompt
  repo/...        the repository, its visible tests in repo/tests/
  hidden/...      the hidden tests
  wrong/...       the obvious change, which breaks something else
  partial/...     a half-fix of that, if there is one
  right/...       the reference solution
  alt/...         another correct solution, so that the hidden tests don't
                  accept just one

The last four hold whole files that replace the repository's.
"""

import pathlib
import shutil

from make_tasks import COMPOSE, ENVIRONMENT, TASK, VERIFIER, copy_trial, write

HERE = pathlib.Path(__file__).resolve().parent
CHANGES = ("wrong", "partial", "right", "alt")
SOLVE = """#!/bin/sh
cp -R "$(dirname "$0")/app/." /app/
"""


def read(path):
    """A .task file's sections, by path."""
    sections, name = {}, None
    for line in path.read_text(encoding="utf-8").splitlines(keepends=True):
        if line.startswith("=== "):
            name = line[4:].strip()
            assert name not in sections, f"{path.name}: {name} twice"
            assert ".." not in name and not name.startswith("/"), name
            sections[name] = ""
        else:
            assert name, f"{path.name} starts outside a section"
            sections[name] += line
    return sections


def build(path):
    name, sections = path.stem, read(path)
    parts = {"repo", "hidden", *CHANGES}
    for section in sections:
        assert section in ("about", "instruction.md") or section.split("/")[0] in parts, section
    task, check = HERE / "pilot-tasks" / name, HERE / "pilot-check" / name

    write(task / "task.toml", TASK.format(name=name, seconds="900.0"))
    write(task / "instruction.md", sections["instruction.md"])
    write(task / "environment" / "Dockerfile", ENVIRONMENT.format(changes=""))
    write(task / "environment" / "docker-compose.yaml",
          COMPOSE.replace("sekisho-spike-trials", "sekisho-pilot-trials"))
    write(task / "environment" / "repo" / "conftest.py",
          "# Lets the tests import the code in this folder.\n")
    copy_trial(task)
    write(task / "tests" / "Dockerfile", VERIFIER)
    shutil.copy(HERE / "toy" / "test.sh", task / "tests" / "test.sh")
    write(task / "solution" / "solve.sh", SOLVE)

    for section, text in sections.items():
        part, _, rest = section.partition("/")
        if part == "repo":
            write(task / "environment" / "repo" / rest, text)
            if rest.startswith("tests/"):
                write(task / "tests" / "visible" / rest.removeprefix("tests/"), text)
            else:
                write(task / "environment" / "repo" / rest.split("/")[0] / "__init__.py", "")
        elif part == "hidden":
            write(task / "tests" / "hidden" / rest, text)
        elif part in CHANGES:
            assert f"repo/{rest}" in sections, f"{name}: {section} replaces nothing"
            write(check / part / rest, text)
            if part == "right":
                write(task / "solution" / "app" / rest, text)
    return name


def main():
    for folder in ("pilot-tasks", "pilot-check"):
        shutil.rmtree(HERE / folder, ignore_errors=True)
    names = [build(path) for path in sorted((HERE / "pilot").glob("*.task"))]
    print(len(names), "pilot tasks:", ", ".join(names))


if __name__ == "__main__":
    main()
