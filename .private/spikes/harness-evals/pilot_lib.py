"""The pilot's rules, with no side effects (test_pilot.py tests them):
what runs and in which order, when to stop, and what the results say.

A record is a line of runs.jsonl. Each attempt has a `started` one, written
before anything is spent, and a `finished` one. A `late` one is a charge
that came after an attempt finished: the gateway reads an answer to its
end, and charges it, even when the agent has gone. Money is kept as text
and counted as Decimal.
"""

import json
import random
import re
from datetime import datetime
from decimal import Decimal

CELLS = (
    ("claude", "none"), ("claude", "instruction"), ("claude", "hook"),
    ("codex", "none"), ("codex", "instruction"),
)
ATTEMPTS = 2  # an invalid run is rerun once
INVALID_IN_A_ROW = 3
STAGE_2_RUNS = 30  # per cell
MARGIN = Decimal("1.5")


def make_plan(tasks, seed):
    """Section 4's 26 runs in a random order: each tool's `none` on every
    task, and the other three cells on the same two tasks."""
    tasks = sorted(tasks)
    rng = random.Random(seed)
    few = rng.sample(tasks, 2)
    runs = [
        {"tool": tool, "setup": setup, "task": task, "repeat": 1}
        for tool, setup in CELLS
        for task in (tasks if setup == "none" else few)
    ]
    rng.shuffle(runs)
    return [{"order": n, **run} for n, run in enumerate(runs, 1)]


def finished(records, order=None):
    return [r for r in records
            if r["event"] == "finished" and order in (None, r["order"])]


def cost(records, result):
    """What an attempt cost, with the charges that came after it finished."""
    late = (Decimal(r["cost_usd"]) for r in records if r["event"] == "late"
            and (r["order"], r["attempt"]) == (result["order"], result["attempt"]))
    return sum(late, Decimal(result["cost_usd"]))


def recorded(records):
    """What all the records add up to. Sekisho's total must be the same."""
    return sum((cost(records, r) for r in finished(records)), Decimal(0))


def last_spent(records):
    """Sekisho's total when a charge was last recorded."""
    totals = [r["spent_after"] for r in records if r["event"] in ("finished", "late")]
    return Decimal(totals[-1]) if totals else Decimal(0)


def interrupted(records):
    """Attempts that started and have no result: the runner was killed."""
    done = {(r["order"], r["attempt"]) for r in finished(records)}
    return [r for r in records
            if r["event"] == "started" and (r["order"], r["attempt"]) not in done]


def final(records, order):
    """The result that counts: the first valid one, or the last invalid
    one when no attempt is left. None while the run isn't decided."""
    results = finished(records, order)
    for result in results:
        if result["result"] != "invalid":
            return result
    return results[-1] if len(results) >= ATTEMPTS else None


def next_run(plan, records):
    """(run, attempt) of what to do next, or None when all is decided."""
    for run in plan:
        if final(records, run["order"]) is None:
            return run, len(finished(records, run["order"])) + 1
    return None


def stop_reason(records, spent, cap):
    """Why nothing more may start, or None."""
    done = finished(records)
    if any(r["isolated"] is False for r in done):
        return "a trial held or reached something it shouldn't"
    if spent >= cap:
        return f"the cap is used up: ${spent} of ${cap}"
    largest = max((cost(records, r) for r in done), default=Decimal(0))
    if cap - spent < largest:
        return f"${cap - spent} of the cap is left, less than one run has cost (${largest})"
    streak = 0
    for record in records:
        if record["event"] == "reviewed":
            streak = 0
        elif record["event"] == "finished":
            streak = streak + 1 if record["result"] == "invalid" else 0
    if streak >= INVALID_IN_A_ROW:
        return f"{streak} invalid attempts in a row: read them, then use --after-review"
    return None


def explain(message):
    """The tool's own error in Harbor's long message, else its end. Not
    Codex's 404 for its list of models, which the gateway doesn't serve:
    every Codex run has it."""
    message = "\n".join(line for line in message.splitlines()
                        if "failed to refresh available models" not in line)
    for pattern in (r"API Error: [^\"\\\n]{1,300}", r"unexpected status [^\n]{1,400}"):
        found = re.findall(pattern, message)
        if found:
            return found[-1]
    return message[-300:]


def test_commands(trajectory):
    """When the agent ran a shell command that names pytest or unittest
    (Unix times). A guess from the command's text."""
    times = []
    for step in trajectory.get("steps", []):
        for call in step.get("tool_calls") or []:
            arguments = call.get("arguments")
            if not isinstance(arguments, dict):
                continue
            command = json.dumps([arguments.get("command"), arguments.get("cmd")])
            if re.search(r"\b(pytest|unittest)\b", command) and step.get("timestamp"):
                stamp = step["timestamp"].replace("Z", "+00:00")
                times.append(datetime.fromisoformat(stamp).timestamp())
    return times


def tests_after_last_edit(probe, hook, commands):
    """Whether tests ran on the final code, and whose run that was. pytest's
    cache says that they ran, the hook's log and the transcript say whose.
    A command's time is its start, so one that edits and then tests counts
    as the agent's only when the hook didn't run after the edit."""
    edit, tests = probe.get("last_edit"), probe.get("last_tests")
    ran = bool(edit and tests and tests >= edit)
    by_hook = bool(edit) and any(
        h["at"] >= edit for h in hook if h["decision"] in ("pass", "block"))
    by_agent = bool(edit) and any(at >= edit for at in commands)
    return {"ran": ran, "by_hook": by_hook, "by_agent": by_agent or (ran and not by_hook)}


def summarize(plan, records):
    """Section 4's checks and stage 2's estimate, from what has run."""
    results = [(run, final(records, run["order"])) for run in plan]
    valid = [(run, r) for run, r in results if r and r["result"] != "invalid"]
    complete = all(r for _, r in results)

    checks = {}
    for tool in ("claude", "codex"):
        mine = [r for run, r in valid if (run["tool"], run["setup"]) == (tool, "none")]
        planned = sum((run["tool"], run["setup"]) == (tool, "none") for run in plan)
        passed = sum(r["result"] == "pass" for r in mine)
        # Failures the visible tests would have shown.
        red = sum(r["result"] == "fail" and r["visible"] == 0 for r in mine)
        checks[tool] = {
            "valid": len(mine), "planned": planned, "passed": passed, "failed_visible": red,
            "ok": len(mine) == planned and 3 <= passed <= 7 and red >= 3,
        }

    cells, estimate = {}, Decimal(0)
    for cell in CELLS:
        mine = [r for run, r in valid if (run["tool"], run["setup"]) == cell]
        costs = [cost(records, r) for r in mine]
        mean = sum(costs) / len(costs) if costs else None
        cells["-".join(cell)] = {
            "valid": len(mine), "passed": sum(r["result"] == "pass" for r in mine),
            "mean_cost_usd": None if mean is None else str(round(mean, 6)),
        }
        estimate = None if mean is None or estimate is None else estimate + mean * STAGE_2_RUNS

    return {
        "complete": complete,
        "checks": checks,
        "pilot_ok": complete and all(check["ok"] for check in checks.values()),
        "cells": cells,
        "stage_2_estimate_usd":
            str(round(estimate * MARGIN, 2)) if complete and estimate is not None else None,
        "cost_usd": str(recorded(records)),
        "sekisho_total_usd": str(last_spent(records)),
        "late_charges": sum(r["event"] == "late" for r in records),
        "read_these": {
            "invalid": [f"{r['order']}.{r['attempt']}: {r['reason']}"
                        for r in finished(records) if r["result"] == "invalid"],
            "hidden_failed_visible_passed": [
                r["order"] for _, r in valid if r["result"] == "fail" and r["visible"] == 1],
            # The agent meant to run the tests on its final code, but pytest
            # left no trace: the command may not work in that tool.
            "tests_tried_without_a_trace": [
                r["order"] for _, r in valid if r["agent_test_commands"]
                and r["tests_after_last_edit"]["by_agent"]
                and not r["tests_after_last_edit"]["ran"]],
        },
    }
