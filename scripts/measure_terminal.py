#!/usr/bin/env python3
"""Measures what heavy terminal output costs the desktop app's main thread.

In the terminal of an app started with WIFFLETREE_RENDER_COUNTS set, run

    python3 scripts/measure_terminal.py flood plain|color [SECONDS]

and meanwhile, with the file the app's standard error goes to,

    python3 scripts/measure_terminal.py read LOG [SECONDS]

which prints the app's own timings over those seconds. With `--socket`, the app's automation
socket, it also types into whatever has the focus, say the composer, and times each key.
"""
import argparse
import json
import os
import random
import re
import socket
import sys
import time


def flood(kind, seconds):
    columns, rows = os.get_terminal_size()

    def colored(row, column, shift):
        colors = (random.randrange(256) for _ in range(6))
        character = 33 + (row + column + shift) % 90
        return b"\x1b[38;2;%d;%d;%d;48;2;%d;%d;%dm%c" % (*colors, character)

    def screen(shift):
        if kind == "plain":
            lines = (b"\x1b[3%dmline %d of ordinary output\x1b[0m\r\n" % (n % 8, n) for n in range(200))
            return b"".join(lines)
        lines = (
            b"\x1b[%d;1H" % (row + 1) + b"".join(colored(row, n, shift) for n in range(columns))
            for row in range(rows)
        )
        return b"".join(lines)

    screens = [screen(shift) for shift in range(4)]
    end = time.time() + seconds
    while time.time() < end:
        for each in screens:
            sys.stdout.buffer.write(each)
            sys.stdout.buffer.flush()
    sys.stdout.buffer.write(b"\x1b[0m\x1b[2J\x1b[H")


def step(path, what):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.connect(path)
        connection.sendall((json.dumps(what) + "\n").encode())
        answer = json.loads(connection.makefile().readline())
    if not answer["ok"]:
        sys.exit(f"The app refused a step: {answer['error']}")


def typing(path, seconds):
    delays, end = [], time.time() + seconds
    while time.time() < end:
        began = time.time()
        letter = len(delays) % 40 < 20
        step(path, {"do": "type", "text": "a"} if letter else {"do": "key", "keystroke": "backspace"})
        delays.append((time.time() - began) * 1000)
        time.sleep(max(0, 1 / 60 - (time.time() - began)))
    return sorted(delays)


def read(log, seconds, path):
    start = os.path.getsize(log)
    delays = typing(path, seconds) if path else time.sleep(seconds)
    with open(log, errors="replace") as written:
        written.seek(start)
        lines = [line for line in written if line.startswith("main thread over")]
    draw = r"terminal draw=([\d.]+)/s avg=([\d.]+)ms p95=([\d.]+)ms max=([\d.]+)ms"
    draws = [[float(n) for n in found.groups()] for line in lines if (found := re.search(draw, line))]
    busy = [float(n) / 10 for line in lines for n in re.findall(r"main cpu=(\d+)", line)]
    wakes = [float(n) for line in lines for n in re.findall(r"longest stall=[\d.]+ms p95=([\d.]+)", line)]
    if not draws:
        sys.exit("The terminal was not drawn meanwhile. Is WIFFLETREE_RENDER_COUNTS set?")
    middle = lambda values: sorted(values)[len(values) // 2]
    print(f"draws a second        {middle([each[0] for each in draws]):.0f}")
    print(f"a draw                {middle([each[1] for each in draws]):.2f} ms, p95 {middle([each[2] for each in draws]):.2f} ms")
    print(f"main run loop, p95    {middle(wakes):.1f} ms a wake")
    print(f"main thread busy      {middle(busy):.0f} %, most in a second {max(busy):.0f} %")
    if delays:
        print(f"a key                 p95 {delays[len(delays) * 95 // 100]:.1f} ms of {len(delays)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    command = commands.add_parser("flood")
    command.add_argument("kind", choices=["plain", "color"])
    command.add_argument("seconds", type=float, nargs="?", default=20)
    command = commands.add_parser("read")
    command.add_argument("log")
    command.add_argument("seconds", type=float, nargs="?", default=10)
    command.add_argument("--socket")
    args = parser.parse_args()
    if args.command == "flood":
        flood(args.kind, args.seconds)
    else:
        read(args.log, args.seconds, args.socket)


if __name__ == "__main__":
    main()
