#!/usr/bin/env python3
"""Judge power cuts from the evidence of verdicts (M2 contract L11, L13 item 7).

Each verdict was asked for with a definition made from
tools/e2e/fixtures/m2/checks/power-cut.yaml.in. Its evidence holds what is
needed and nothing here talks to a machine:

  r  the last number the writer reported as synced before the cut: the last
     complete line `SEQ-SYNCED <r>` in the serial log of the first boot
     (serial/boot-1.raw, or serial/run-<k>/boot-1.raw when repeated);
  n  the last number in the file after the restart: the last complete line
     of what the last step printed (steps/<step>/stdout, or
     steps/run-<k>/<step>/stdout). A file with no complete line counts as 0.

The cut was a faithful one when r <= n <= r + 10: nothing that was synced is
lost, and nothing is there that was never written.

Usage: m2_power_cut_check.py [--step N] [--json] EVIDENCE_DIR...
Exit:  0 every execution holds; 1 at least one does not, or cannot be
       judged; 2 bad usage.
"""

import json
import os
import re
import sys

SLACK = 10
REPORT = re.compile(rb"SEQ-SYNCED ([0-9]+)\r?\n")


def last_reported(serial):
    """The last complete `SEQ-SYNCED <r>` line, or None."""
    found = REPORT.findall(serial)
    return int(found[-1]) if found else None


def last_complete_line(output):
    """The last complete line of digits in the end of the file, or 0.

    `output` is the end of the file as `tail -c` gave it: its first line may
    have lost its beginning and is passed over, and what follows the last
    newline is a line the cut left unfinished.
    """
    pieces = output.split(b"\n")
    complete = pieces[1:-1]
    for line in reversed(complete):
        line = line.rstrip(b"\r")
        if line.isdigit():
            return int(line)
    return 0


def executions(evidence, step):
    """(label, serial path, output path) for each execution in `evidence`."""
    steps = os.path.join(evidence, "steps")
    repeated = sorted(
        (name for name in os.listdir(steps) if re.fullmatch(r"run-[0-9]+", name)),
        key=lambda name: int(name[4:]),
    ) if os.path.isdir(steps) else []
    name = os.path.basename(os.path.normpath(evidence))
    if repeated:
        return [
            (
                f"{name} {run}",
                os.path.join(evidence, "serial", run, "boot-1.raw"),
                os.path.join(steps, run, str(step), "stdout"),
            )
            for run in repeated
        ]
    return [
        (
            name,
            os.path.join(evidence, "serial", "boot-1.raw"),
            os.path.join(steps, str(step), "stdout"),
        )
    ]


def judge(label, serial_path, output_path):
    result = {"execution": label, "r": None, "n": None, "holds": False, "why": None}
    try:
        with open(serial_path, "rb") as file:
            serial = file.read()
    except OSError as error:
        result["why"] = f"no serial log of the first boot: {error.strerror}"
        return result
    try:
        with open(output_path, "rb") as file:
            output = file.read()
    except OSError as error:
        result["why"] = f"the file was not read after the restart: {error.strerror}"
        return result
    result["r"] = last_reported(serial)
    result["n"] = last_complete_line(output)
    if result["r"] is None:
        result["why"] = "the writer reported nothing before the cut"
    elif result["n"] < result["r"]:
        result["why"] = "synced data was lost"
    elif result["n"] > result["r"] + SLACK:
        result["why"] = "more is there than can have been written"
    else:
        result["holds"] = True
    return result


def main(argv):
    step, as_json, dirs = 9, False, []
    arguments = iter(argv)
    for argument in arguments:
        if argument == "--json":
            as_json = True
        elif argument == "--step":
            value = next(arguments, "")
            if not value.isdigit() or int(value) < 1:
                print("--step takes a step number", file=sys.stderr)
                return 2
            step = int(value)
        elif argument.startswith("-"):
            print(__doc__.strip().splitlines()[-3], file=sys.stderr)
            return 2
        else:
            dirs.append(argument)
    if not dirs:
        print("usage: m2_power_cut_check.py [--step N] [--json] EVIDENCE_DIR...", file=sys.stderr)
        return 2
    results = []
    for evidence in dirs:
        if not os.path.isdir(evidence):
            results.append({
                "execution": evidence, "r": None, "n": None, "holds": False,
                "why": "not a directory",
            })
            continue
        for found in executions(evidence, step):
            results.append(judge(*found))
    held = sum(1 for result in results if result["holds"])
    if as_json:
        print(json.dumps({"held": held, "of": len(results), "executions": results}))
    else:
        for result in results:
            verdict = "holds" if result["holds"] else f"DOES NOT HOLD: {result['why']}"
            r = "-" if result["r"] is None else result["r"]
            n = "-" if result["n"] is None else result["n"]
            print(f"{result['execution']}: r={r} n={n} {verdict}")
        print(f"{held} of {len(results)} hold")
    return 0 if results and held == len(results) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
