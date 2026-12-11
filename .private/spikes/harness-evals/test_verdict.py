"""verdict(): run with `python3 test_verdict.py`."""

from harbor_run import verdict


def trial(error=None, reward=None):
    return {
        "exception_info": {"exception_type": error} if error else None,
        "verifier_result": None if reward is None else {"rewards": {"reward": reward}},
    }


assert verdict([trial(reward=1.0)]) == 1
assert verdict([trial(reward=0.0)]) == 0
# Harbor still grades a run that failed; its error comes first.
assert verdict([trial("UnknownApiError", 0.0)]) == "invalid"
assert verdict([trial("NonZeroAgentExitCodeError", 1.0)]) == "invalid"
assert verdict([trial("AgentSetupTimeoutError")]) == "invalid"
# The agent's own time running out is a failed task, whatever was graded.
assert verdict([trial("AgentTimeoutError", 1.0)]) == 0
assert verdict([trial("AgentTimeoutError")]) == 0
# No grade, no trial, or more than one: never a failure.
assert verdict([trial()]) == "invalid"
assert verdict([]) == "invalid"
assert verdict([trial(reward=1.0), trial(reward=1.0)]) == "invalid"
print("verdict ok")
