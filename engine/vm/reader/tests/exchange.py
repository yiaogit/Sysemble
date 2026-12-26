#!/usr/bin/env python3
"""Write a job for the disk reader, and read its answer.

    exchange.py job <exchange disk> [<job.json>]
    exchange.py answer <exchange disk> [<directory>]

Without a file the job is a look with the exam and nothing else. `answer`
prints a short account of the report and, with a directory, puts every file of
the answer there. The layout is that of crates/sysemble-audit/src/job.rs.
"""
import hashlib
import json
import os
import struct
import sys

JOB_MARK, ANSWER_MARK = b"sysemble-job-1\n\0", b"sysemble-ans-1\n\0"
EXCHANGE_BYTES, ANSWER_AT = 64 << 20, 16 << 20
HEAD = 16 + 8 + 32


def write_job(path, job):
    body = json.dumps(job).encode()
    with open(path, "wb") as disk:
        disk.truncate(EXCHANGE_BYTES)
        disk.write(JOB_MARK + struct.pack(">Q", len(body)) + hashlib.sha256(body).digest() + body)


def read_answer(path):
    with open(path, "rb") as disk:
        disk.seek(ANSWER_AT)
        head = disk.read(HEAD)
        if head[:16] != ANSWER_MARK:
            sys.exit("no answer was written")
        body = disk.read(struct.unpack(">Q", head[16:24])[0])
    if hashlib.sha256(body).digest() != head[24:]:
        sys.exit("the answer is not whole")
    length = struct.unpack(">I", body[:4])[0]
    files, at = {}, 4 + length
    for entry in json.loads(body[4:at]):
        files[entry["name"]] = body[at:at + entry["bytes"]]
        at += entry["bytes"]
    return files


def account(files):
    if "error.json" in files:
        print("no report: " + json.loads(files["error.json"])["error"])
        return
    report = json.loads(files["report.json"])
    disk, system = report["disk"], report["system"]
    print("disk: %s; root %s (%s); %d files, %d directories, %d bytes" % (
        disk["table"], disk["root"], disk["root_filesystem"], disk["files"], disk["directories"],
        disk["bytes"]))
    for one in disk["partitions"]:
        print("  %(number)d: %(bytes)d bytes, %(filesystem)s, label %(label)s, at %(mounted_at)s" % one)
    print("system: " + json.dumps({k: v for k, v in system.items() if v is not None}))
    print("rules:")
    for rule in report["rules"]:
        print("  %-14s %-12s %-35s %s" % (rule["outcome"], rule["exam"], rule["id"], rule.get("note") or ""))
        for finding in rule["findings"][:5]:
            print("      %s: %s" % (finding["what"], finding["why"]))
        if rule["count"] > 5:
            print("      ... %d in all" % rule["count"])
    scap = report["openscap"]
    if scap:
        counts = {}
        for rule in scap["rules"]:
            counts[rule["outcome"]] = counts.get(rule["outcome"], 0) + 1
        print("openscap: %s; %s %s, profile %s (%s), for: %s" % (
            scap["program"], scap["content"], scap["content_version"], scap["profile"],
            scap["profile_title"], scap["written_for"]))
        print("  %s" % counts)
        for rule in scap["rules"]:
            if rule["outcome"] == "fail" or rule["exam"] != "not_examined":
                print("  %-14s %-12s %s" % (rule["outcome"], rule["exam"], rule["id"]))
    for limit in report["limits"]:
        print("limit: " + limit)
    print("took: %s ms; files: %s" % (
        json.dumps(report["took_ms"]), {name: len(data) for name, data in files.items()}))


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("job", "answer"):
        sys.exit(__doc__)
    more = sys.argv[3] if len(sys.argv) > 3 else None
    if sys.argv[1] == "job":
        job = {"version": 1, "exam": True}
        if more:
            with open(more, encoding="utf-8") as file:
                job = json.load(file)
        write_job(sys.argv[2], job)
        return
    files = read_answer(sys.argv[2])
    if more:
        for name, data in files.items():
            path = os.path.join(more, *name.split("/"))
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as file:
                file.write(data)
    account(files)


main()
