"""pilot_lib's rules: run with `python3 test_pilot.py`."""

from collections import Counter
from decimal import Decimal as D

import pilot_lib as lib

TASKS = [f"task-{n}" for n in range(10)]
PLAN = lib.make_plan(TASKS, 7)


def started(order, attempt=1):
    return {"event": "started", "order": order, "attempt": attempt}


def done(order, result="pass", attempt=1, cost="0.10", visible=1, isolated=True):
    return {"event": "finished", "order": order, "attempt": attempt, "result": result,
            "cost_usd": cost, "visible": visible, "isolated": isolated, "reason": "why",
            "spent_after": "0", "agent_test_commands": 0,
            "tests_after_last_edit": {"ran": False, "by_hook": False, "by_agent": False}}


def late(order, attempt, cost, spent_after="0"):
    return {"event": "late", "order": order, "attempt": attempt, "cost_usd": cost,
            "spent_after": spent_after}


def test_the_plan():
    assert [run["order"] for run in PLAN] == list(range(1, 27))
    cells = Counter((run["tool"], run["setup"]) for run in PLAN)
    assert cells == {cell: 10 if cell[1] == "none" else 2 for cell in lib.CELLS}
    for tool in ("claude", "codex"):
        none = {r["task"] for r in PLAN if (r["tool"], r["setup"]) == (tool, "none")}
        assert none == set(TASKS)
    treated = [{r["task"] for r in PLAN if (r["tool"], r["setup"]) == cell}
               for cell in lib.CELLS if cell[1] != "none"]
    assert treated[0] == treated[1] == treated[2] and len(treated[0]) == 2
    # The seed decides the order, however the tasks are listed.
    assert lib.make_plan(reversed(TASKS), 7) == PLAN
    assert lib.make_plan(TASKS, 8) != PLAN
    assert [(r["tool"], r["setup"]) for r in PLAN] != sorted(
        (r["tool"], r["setup"]) for r in PLAN)


def test_what_runs_next():
    assert lib.next_run(PLAN, []) == (PLAN[0], 1)
    assert lib.next_run(PLAN, [done(1, "fail")]) == (PLAN[1], 1)
    # An invalid run is rerun once, and then is left.
    assert lib.next_run(PLAN, [done(1, "invalid")]) == (PLAN[0], 2)
    twice = [done(1, "invalid"), done(1, "invalid", 2)]
    assert lib.next_run(PLAN, twice) == (PLAN[1], 1)
    assert lib.final(twice, 1)["attempt"] == 2
    # The first valid result counts, even after an invalid one.
    assert lib.final([done(1, "invalid"), done(1, "fail", 2)], 1)["result"] == "fail"
    assert lib.final([done(1, "invalid")], 1) is None
    assert lib.next_run(PLAN, [done(run["order"]) for run in PLAN]) is None


def test_interrupted_attempts_are_found():
    records = [started(1), done(1, "invalid"), started(1, 2)]
    assert lib.interrupted(records) == [started(1, 2)]
    assert lib.interrupted(records[:2]) == []


def test_when_to_stop():
    cap = D("5")
    assert lib.stop_reason([], D("0"), cap) is None
    assert lib.stop_reason([done(1, cost="1")], D("4"), cap) is None
    assert "used up" in lib.stop_reason([], D("5"), cap)
    assert "used up" in lib.stop_reason([], D("5.01"), cap)
    # Less is left than the dearest run so far, an invalid one included.
    assert "left" in lib.stop_reason([done(1, "invalid", cost="1")], D("4.01"), cap)
    # A leak stops the pilot, whatever comes after it. A run with no probe
    # doesn't: the runner makes it invalid.
    leak = [done(1, isolated=False), {"event": "reviewed"}, done(2)]
    assert "shouldn't" in lib.stop_reason(leak, D("0"), cap)
    assert lib.stop_reason([done(1, "invalid", isolated=None)], D("0"), cap) is None


def test_invalid_runs_in_a_row_stop_the_pilot():
    cap, bad = D("5"), [done(1, "invalid"), done(1, "invalid", 2)]
    assert lib.stop_reason(bad, D("0"), cap) is None
    assert "in a row" in lib.stop_reason([*bad, done(2, "invalid")], D("0"), cap)
    # A failed task is a result, so it ends the row.
    assert lib.stop_reason([*bad, done(2, "fail"), done(3, "invalid")], D("0"), cap) is None
    reviewed = [*bad, done(2, "invalid"), {"event": "reviewed"}]
    assert lib.stop_reason(reviewed, D("0"), cap) is None
    assert lib.stop_reason([*reviewed, done(2, "invalid", 2)], D("0"), cap) is None


def test_late_charges_belong_to_their_attempt():
    first, rerun, other = done(1, "invalid"), done(1, attempt=2), done(2)
    records = [first, late(1, 1, "0.05"), rerun, late(1, 2, "0.01"), late(1, 2, "0.02"), other]
    assert lib.cost(records, first) == D("0.15")
    assert lib.cost(records, rerun) == D("0.13")
    assert lib.cost(records, other) == D("0.10")
    assert lib.recorded(records) == D("0.38")
    # They count for the dearest run, and in the summary.
    assert "left" in lib.stop_reason([done(1), late(1, 1, "0.90")], D("4.01"), D("5"))
    summary = lib.summarize(PLAN, results(5, 5) + [late(1, 1, "1.00")])
    assert summary["cost_usd"] == "3.60" and summary["late_charges"] == 1
    assert D(summary["stage_2_estimate_usd"]) > D("22.50")


def test_the_last_known_total():
    assert lib.last_spent([]) == lib.last_spent([started(1)]) == D("0")
    records = [{**done(1), "spent_after": "0.10"}, late(1, 1, "0.05", "0.15"), started(2)]
    assert lib.last_spent(records) == D("0.15")
    assert lib.last_spent([*records, {**done(2), "spent_after": "0.25"}]) == D("0.25")


def test_errors_are_explained():
    claude = '"is_error":true,"result":"API Error: 402 Budget \'pilot\' is used up.","usage":{}}'
    assert lib.explain(claude) == "API Error: 402 Budget 'pilot' is used up."
    codex = '{"message":"unexpected status 402 Payment Required: {\\"error\\":1}"}\nstderr: None'
    assert lib.explain(codex).startswith("unexpected status 402 Payment Required: {")
    assert "stderr" not in lib.explain(codex)
    models = "ERROR failed to refresh available models: unexpected status 404 Not Found"
    assert lib.explain(f"{models}\nit crashed") == "it crashed"
    assert lib.explain(f"unexpected status 500\n{models}") == "unexpected status 500"
    assert lib.explain("x" * 500 + "the end").endswith("the end")
    assert lib.explain("") == ""


def call(time, **arguments):
    return {"timestamp": time, "tool_calls": [{"arguments": arguments}]}


def test_test_commands_are_found_in_both_tools():
    found = lib.test_commands({"steps": [
        call("1970-01-01T00:00:10Z", command="cd /app && python -m pytest -q"),
        call("1970-01-01T00:00:20.500Z", cmd="python -m unittest"),
        call("1970-01-01T00:00:30Z", command=["bash", "-lc", "pytest tests"]),
        # Not commands that run tests.
        call("1970-01-01T00:00:40Z", command="ls", description="Look for pytest"),
        call("1970-01-01T00:00:50Z", file_path="pytest.ini"),
        {"timestamp": "1970-01-01T00:00:60Z", "message": "I'll run pytest"},
        {"tool_calls": [{"arguments": "pytest"}]},
    ]})
    assert found == [10.0, 20.5, 30.0]
    assert lib.test_commands({}) == []


def test_tests_after_the_last_edit():
    def evidence(edit, tests, hook=(), commands=()):
        return lib.tests_after_last_edit(
            {"last_edit": edit, "last_tests": tests},
            [{"at": at, "decision": decision} for at, decision in hook], list(commands))

    none = {"ran": False, "by_hook": False, "by_agent": False}
    assert evidence(100, None) == none
    assert evidence(100, 90, commands=[89]) == none
    assert evidence(100, 110, commands=[105]) == {**none, "ran": True, "by_agent": True}
    # One command that edits and then tests starts before its edit.
    assert evidence(100, 110, commands=[99]) == {**none, "ran": True, "by_agent": True}
    assert evidence(100, 110, hook=[(109, "pass")]) == {**none, "ran": True, "by_hook": True}
    both = evidence(100, 110, hook=[(110, "pass")], commands=[105])
    assert both == {"ran": True, "by_hook": True, "by_agent": True}
    # The hook blocked, the agent edited again, and the hook gave up.
    assert evidence(100, 90, hook=[(90, "block"), (120, "limit")]) == none


def results(claude_passes, codex_passes, red=True):
    """Every run done: `none` passes that many times, the rest always."""
    left = {"claude": claude_passes, "codex": codex_passes}
    records = []
    for run in PLAN:
        passes = run["setup"] != "none" or left[run["tool"]] > 0
        if run["setup"] == "none":
            left[run["tool"]] -= 1
        records.append(done(run["order"], "pass" if passes else "fail",
                            visible=1 if passes or not red else 0))
    return records


def test_the_pilot_checks():
    good = lib.summarize(PLAN, results(3, 7))
    assert good["complete"] and good["pilot_ok"]
    assert good["checks"]["claude"] == {
        "valid": 10, "planned": 10, "passed": 3, "failed_visible": 7, "ok": True}
    for passes in (2, 8, 10):
        assert not lib.summarize(PLAN, results(passes, 5))["pilot_ok"]
        assert not lib.summarize(PLAN, results(5, passes))["pilot_ok"]
    # Failures that the visible tests don't show can't be prevented.
    unseen = lib.summarize(PLAN, results(5, 5, red=False))
    assert not unseen["pilot_ok"]
    assert len(unseen["read_these"]["hidden_failed_visible_passed"]) == 10


def test_the_estimate():
    # 5 cells x 30 runs x $0.10, plus half.
    assert lib.summarize(PLAN, results(5, 5))["stage_2_estimate_usd"] == "22.50"
    assert lib.summarize(PLAN, results(5, 5))["cost_usd"] == "2.60"


def test_test_commands_that_ran_nothing_are_shown():
    def tried(record, ran):
        return {**record, "agent_test_commands": 1,
                "tests_after_last_edit": {"ran": ran, "by_hook": False, "by_agent": True}}

    records = results(5, 5)
    records[3], records[7] = tried(records[3], False), tried(records[7], True)
    read = lib.summarize(PLAN, records)["read_these"]
    assert read["tests_tried_without_a_trace"] == [4]


def test_unfinished_and_invalid_runs_prove_nothing():
    part = lib.summarize(PLAN, results(5, 5)[:-1])
    assert not part["complete"] and not part["pilot_ok"]
    assert part["stage_2_estimate_usd"] is None

    order = next(r["order"] for r in PLAN if (r["tool"], r["setup"]) == ("claude", "none"))
    records = [r for r in results(5, 5) if r["order"] != order]
    records += [done(order, "invalid"), done(order, "invalid", 2)]
    summary = lib.summarize(PLAN, records)
    assert summary["complete"] and not summary["pilot_ok"]
    assert summary["checks"]["claude"]["valid"] == 9
    assert summary["read_these"]["invalid"] == [f"{order}.1: why", f"{order}.2: why"]
    # Invalid attempts still cost money, but aren't part of the estimate.
    assert summary["cost_usd"] == "2.70"
    assert summary["stage_2_estimate_usd"] == "22.50"

    assert lib.summarize(PLAN, [])["cost_usd"] == "0"


if __name__ == "__main__":
    tests = [value for name, value in list(globals().items()) if name.startswith("test_")]
    for test in tests:
        test()
    print(len(tests), "tests ok")
