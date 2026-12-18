#!/usr/bin/env python3
"""Measures the human's send path while macOS runs the host at Darwin background. macOS only.

    python3 scripts/measure_demoted_send.py [--demote] [--seconds N] [--burners N]

Build first:

    cargo build --locked --release -p workspace-host --bin wiffletree-host --example many_agents

It seeds a fresh many-agents fixture (40 agents kept working by `busy_provider.py`) in a temporary
folder, starts one `yes` per core at agent priority (niceness 10 under the utility QoS clamp, as
the host starts agents) and runs `many_agents latency` against the fixture's host for N seconds.
With `--demote` the host is put in Darwin background with `taskpolicy -b -p` as soon as it
starts, which is what the installed host showed when it sat at priority 4: every thread at 4, and
every agent it started after that inheriting it.

It prints the latency harness's reply times (Send is what the composer waits on) and, from the
fixture's store, how long each human message waited for its agent's turn to start once that agent
was free: `started_at` of the run that delivered it, less the later of the message's
`created_at` and the end of the agent's previous run. Do not run it in CI.
"""
import argparse
import json
import os
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RELEASE = os.path.join(ROOT, "target", "release")
EXAMPLE = os.path.join(RELEASE, "examples", "many_agents")
PROVIDER = os.path.join(ROOT, "crates", "workspace-host", "examples", "busy_provider.py")


def host_pid(home, deadline):
    while time.time() < deadline:
        found = subprocess.run(
            ["pgrep", "-f", f"wiffletree-host serve --data-dir {home}"],
            capture_output=True,
            text=True,
        ).stdout.split()
        if found:
            return int(found[0])
        time.sleep(0.05)
    sys.exit("The fixture's host did not start")


def handoffs(store):
    """Milliseconds each human message waited, once its agent was free, for its turn to start."""
    db = sqlite3.connect(store)
    runs = db.execute(
        "SELECT session_id, messages, started_at, finished_at FROM provider_runs ORDER BY session_id, started_at"
    ).fetchall()
    sent = dict(db.execute("SELECT id, created_at FROM messages WHERE sender IS NULL"))
    waits, previous_end = [], {}
    for session, messages, started, finished in runs:
        human = [sent[m] for m in json.loads(messages) if m in sent]
        if human:
            free = max(min(human), previous_end.get(session, 0))
            waits.append(started - free)
        previous_end[session] = finished or started
    return sorted(waits)


def summary(values):
    if not values:
        return "none"
    p95 = values[min(len(values) - 1, int(len(values) * 0.95))]
    return f"p50 {statistics.median(values):.0f} / p95 {p95:.0f} / max {values[-1]:.0f} ms ({len(values)})"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--demote", action="store_true")
    parser.add_argument("--seconds", type=int, default=90)
    parser.add_argument("--burners", type=int, default=os.cpu_count())
    args = parser.parse_args()
    if not os.path.isfile(EXAMPLE):
        sys.exit("Build the release host and the many_agents example first")
    # Short, so the host's socket path fits macOS's limit.
    folder = tempfile.mkdtemp(prefix="wt-demoted-", dir="/tmp")
    fixture = os.path.join(folder, "fixture")
    subprocess.run([EXAMPLE, "seed", fixture], check=True, stdout=subprocess.DEVNULL)
    home = os.path.join(fixture, "home")
    burners = [
        subprocess.Popen(
            ["nice", "-n", "10", "taskpolicy", "-c", "utility", "yes"],
            stdout=subprocess.DEVNULL,
        )
        for _ in range(args.burners)
    ]
    try:
        environment = dict(os.environ, WORKSPACE_CLAUDE_BIN=PROVIDER)
        latency = subprocess.Popen(
            [EXAMPLE, "latency", fixture, str(args.seconds)],
            env=environment,
            stdout=subprocess.PIPE,
            text=True,
        )
        if args.demote:
            pid = host_pid(home, time.time() + 30)
            subprocess.run(["taskpolicy", "-b", "-p", str(pid)], check=True)
        report, _ = latency.communicate()
    finally:
        for burner in burners:
            burner.kill()
    print(f"host {'demoted (taskpolicy -b)' if args.demote else 'not demoted'}, {args.burners} agent-priority burners")
    for name, times in json.loads(report).items():
        print(f"{name:>20}: p50 {times['p50_ms']} / p95 {times['p95_ms']} / max {times['max_ms']} ms ({times['samples']}, {times['failed']} failed)")
    print(f"{'turn start':>20}: {summary(handoffs(os.path.join(home, 'workspace.sqlite3')))}")
    print(f"fixture kept in {folder}")


if __name__ == "__main__":
    main()
