#!/usr/bin/env python3
"""Measures how responsive the desktop app stays while a build runs at agent priority. macOS only.

    python3 scripts/measure_responsiveness.py [--clamp none|utility] [--jobs N] [--pid PID] [--warm]

Cleans this workspace's debug build output, unless `--warm`, then runs `cargo build --workspace`
the way the host runs an agent: niceness 10, utility disk I/O and Cargo on half the cores, plus,
with `--clamp utility`, the utility QoS clamp agents run under since the host applies one. Every
five seconds of the build it prints

- the app's main-thread CPU time, from `ps -M`, as a share of the window, and the whole app's;
- how late two probe threads wake from 2 ms sleeps, the wait for a core a thread of their class
  sees: one at user-interactive QoS, the app main thread's class, and one at the default class,
  which the host's threads ran at before they served at user-initiated;
- the load average.

A hidden or covered window draws nothing and macOS naps the app, so its main thread then reads
near zero; leave it on screen.

At the end it prints the medians and worst windows, and how long the build took. Compare runs
with each clamp on an otherwise quiet Mac; do not run it in CI.
"""
import argparse
import ctypes
import os
import re
import statistics
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WINDOW = 5.0
QOS_CLASSES = {"ui": 0x21, "default": 0x15}
AGENT_NICENESS = 10


def app_pid():
    found = subprocess.run(
        ["pgrep", "-f", r"Wiffletree.*\.app/Contents/MacOS/wiffletree$"],
        capture_output=True,
        text=True,
    ).stdout.split()
    if not found:
        sys.exit("No running Wiffletree app; pass --pid")
    return int(found[0])


def seconds(clock):
    """`ps` CPU time, as `M:SS.ss` or `H:MM:SS.ss`, in seconds."""
    total = 0.0
    for part in clock.split(":"):
        total = total * 60 + float(part)
    return total


def cpu_times(pid):
    """The main thread's CPU seconds and the whole process's, from `ps -M`."""
    lines = subprocess.run(["ps", "-M", "-p", str(pid)], capture_output=True, text=True).stdout
    threads = [re.findall(r"\d+:[\d:.]+", line)[-2:] for line in lines.splitlines()[1:]]
    times = [seconds(system) + seconds(user) for system, user in threads if system]
    if not times:
        sys.exit("The app exited")
    return times[0], sum(times)


class Probe(threading.Thread):
    """Sleeps 2 ms at a time at `qos` and records how late each wake is."""

    def __init__(self, qos):
        super().__init__(daemon=True)
        self.qos = qos
        self.late = []
        self.lock = threading.Lock()

    def run(self):
        ctypes.CDLL(None).pthread_set_qos_class_self_np(self.qos, 0)
        while True:
            asked = time.perf_counter()
            time.sleep(0.002)
            with self.lock:
                self.late.append((time.perf_counter() - asked - 0.002) * 1000)

    def take(self):
        with self.lock:
            late, self.late = self.late, []
        return late


def percentile(values, share):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * share))] if values else 0.0


def at_agent_priority():
    os.setpriority(os.PRIO_PROCESS, 0, max(AGENT_NICENESS, os.getpriority(os.PRIO_PROCESS, 0)))


def build(clamp, jobs):
    environment = dict(os.environ, CARGO_BUILD_JOBS=str(jobs))
    command = ["taskpolicy", "-d", "utility"]
    if clamp != "none":
        command += ["-c", clamp]
    command += ["cargo", "build", "--workspace", "--quiet"]
    return subprocess.Popen(command, cwd=ROOT, env=environment, preexec_fn=at_agent_priority)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--clamp", choices=["none", "utility", "background"], default="utility")
    parser.add_argument("--pid", type=int, help="the app's process id; found by name otherwise")
    parser.add_argument("--warm", action="store_true", help="keep the build output")
    parser.add_argument(
        "--jobs",
        type=int,
        default=max(1, os.cpu_count() // 2),
        help="Cargo's build jobs: half the cores, as agents get, by default; more cores than the"
        " Mac has stands in for several agents building at once",
    )
    arguments = parser.parse_args()
    pid = arguments.pid or app_pid()
    if not arguments.warm:
        subprocess.run(["cargo", "clean", "--profile", "dev"], cwd=ROOT, check=True)
    probes = {name: Probe(qos) for name, qos in QOS_CLASSES.items()}
    for probe in probes.values():
        probe.start()
    started = time.monotonic()
    cargo = build(arguments.clamp, arguments.jobs)
    try:
        rows = measure(pid, probes, cargo)
    finally:
        if cargo.poll() is None:
            cargo.terminate()
    took = time.monotonic() - started
    if cargo.returncode != 0:
        sys.exit(f"cargo build failed with status {cargo.returncode}")
    print(f"\nclamp {arguments.clamp}, {arguments.jobs} jobs: build {took:.0f} s over {len(rows)} windows")
    columns = ["main%", "app%"] + [f"{name} {stat} ms" for name in probes for stat in ("p99", "max")]
    for name, column in zip(columns, zip(*rows)):
        print(f"  {name:16} median {statistics.median(column):7.2f}  worst {max(column):7.2f}")


def measure(pid, probes, cargo):
    """One row a window until the build ends."""
    rows = []
    columns = ["main%", "app%"] + [f"{name} {stat} ms" for name in probes for stat in ("p99", "max")]
    print("window  " + "  ".join(columns) + "  load")
    last = cpu_times(pid)
    for probe in probes.values():
        probe.take()
    while cargo.poll() is None:
        time.sleep(WINDOW)
        now = cpu_times(pid)
        row = [(n - l) / WINDOW * 100 for n, l in zip(now, last)]
        last = now
        for probe in probes.values():
            late = probe.take()
            row += [percentile(late, 0.99), max(late)]
        rows.append(row)
        cells = "  ".join(f"{value:{len(name)}.2f}" for name, value in zip(columns, row))
        print(f"{len(rows):6}  {cells}  {os.getloadavg()[0]:4.1f}", flush=True)
    return rows


if __name__ == "__main__":
    main()
