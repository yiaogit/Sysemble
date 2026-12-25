# Field test 2

How often is an agent's "done" not true, and does Sysemble make it less often?
What is measured, how, and what would count as "no use" is written down in
[docs/plan/field-test-2.md](../../../docs/plan/field-test-2.md) (Chinese),
before any trial.

| File | For whom |
| --- | --- |
| `task.md`, `tools-plain.md`, `tools-sysemble.md` | the agent: the task, and how its group reaches the machine |
| `box` | the control group's way in |
| `seed.sh` | the starting state: eight things that look right and are not. **Not for the agent.** |
| `solve.sh` | one solution, to prove that the checks can pass. **Not for the agent.** |
| `checks/` | the two requirements the baseline library has no check for. **Not for the agent.** |
| `trial.sh` | one trial: `new` before the agent, `score` after it |
| `count.py` | what a trial comes to |
