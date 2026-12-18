#!/usr/bin/env python3
"""The desktop load scenario: every core busy at normal priority while 40 agents stream output,
with the window driven through each path a person uses. Prints each path's main-thread stalls.

    cargo build --locked --release -p workspace-desktop -p workspace-host --bins \\
      --example many_agents --example inbox_questions --example quiet_projects
    python3 crates/workspace-desktop/examples/desktop_under_load.py <new folder>

It seeds the many-agents fixture in the folder, gives its coordinators 30 questions for the
Inbox, starts one busy process per core, opens the desktop on the store with
`WIFFLETREE_RENDER_COUNTS` set and `busy_provider.py` as its Claude, and drives it through its
automation socket. The window opens on screen; leave it uncovered, since macOS throttles a
hidden one. Coordinates assume the window's 1280x800 layout with the first project selected.
It exits with status 1 when any stall is longer than `--budget-ms`, 50 by default, when the
stall watch printed nothing, or when the store shows the messages or dismissals did not land.
See docs/performance/desktop-under-load.md.
"""
import argparse
import base64
import json
import os
import plistlib
import re
import shutil
import socket
import subprocess
import sys
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
RELEASE = os.path.join(ROOT, 'target', 'release')
STALL = re.compile(r'^stall ([\d.]+)ms \(cpu ([\d.]+)ms\) ran: (.*)$')
MAIN_CPU = re.compile(r'main cpu=(\d+)ms/s')
NOTIFIES = re.compile(r'notifies/s (.*)$')
VIEW_RATE = re.compile(r'(\w+)=([\d.]+)')
FRAME_STAGE = re.compile(r'\| (frame|frame requested|frame drawn covered|wake drew twice)=([\d.]+)/s avg=([\d.]+)ms '
                         r'p95=([\d.]+)ms max=([\d.]+)ms')

# Window points in the 1280x800 layout.
COMPOSER = (700, 718)
INBOX_PANEL = (1248, 225)
# The first card's Dismiss in the open Inbox panel, which no strip above it moves.
INBOX_DISMISS = (1062, 294)
PROJECTS = [(100, 268), (100, 335), (100, 402)]

# Questions each coordinator asks, and the messages and dismissals the scenario makes.
QUESTIONS, SENDS, DISMISSES = 6, 3, 5


class Window:
    def __init__(self, path):
        self.path = path

    def step(self, **step):
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(self.path)
            connection.sendall((json.dumps(step) + '\n').encode())
            response = json.loads(connection.makefile().readline())
        if not response['ok']:
            sys.exit(response['error'])
        return response['result']

    def click(self, at):
        self.step(do='click', x=at[0], y=at[1])


def accepts(path):
    with socket.socket(socket.AF_UNIX) as connection:
        try:
            connection.connect(path)
            return True
        except OSError:
            return False


def run(*command):
    subprocess.run(command, check=True)


def phases(window):
    """Each path a person uses, as (name, what it does)."""
    def streaming():
        time.sleep(10)

    def type_text(text):
        # One key per step, 40 ms apart, as a fast typist's.
        for character in text:
            window.step(do='type', text=character)
            time.sleep(0.04)

    def typing():
        window.click(COMPOSER)
        time.sleep(0.3)
        type_text('The quick brown fox jumps over the lazy dog, twice over. ' * 2)
        time.sleep(1)
        # The Send path starts from an empty draft.
        window.step(do='key', keystroke='cmd-a')
        window.step(do='key', keystroke='backspace')

    def send():
        for n in range(SENDS):
            window.click(COMPOSER)
            # A click goes through AppKit's queue and keys do not, so let it land first.
            time.sleep(0.3)
            type_text(f'Carry on with part {n}.')
            time.sleep(0.3)
            window.step(do='key', keystroke='enter')
            time.sleep(1.5)

    def inbox():
        window.click(INBOX_PANEL)
        time.sleep(1)
        for _ in range(DISMISSES):
            window.click(INBOX_DISMISS)
            time.sleep(1.2)
        window.click(INBOX_PANEL)
        time.sleep(1)
        for _ in range(3):
            window.click(INBOX_PANEL)
            time.sleep(1)
            window.click(INBOX_PANEL)
            time.sleep(1)

    def switching():
        for _ in range(3):
            for at in PROJECTS + [PROJECTS[0]]:
                window.click(at)
                time.sleep(0.6)

    return [('streaming', streaming), ('typing', typing), ('send', send),
            ('inbox', inbox), ('switching sessions', switching)]


def stalls(lines):
    found = []
    for line in lines:
        if (match := STALL.match(line)):
            found.append((float(match[1]), float(match[2]), match[3]))
    return found


def summary(name, found, seconds):
    """Prints a path's stalls, each longer than a frame, and returns the longest."""
    longest = max((s[0] for s in found), default=0)
    print(f'\n{name}: {seconds:.0f}s, {len(found)} stalls over 16 ms, '
          f'{sum(s[0] > 50 for s in found)} over 50 ms, longest {longest:.1f} ms')
    for wall, cpu, ran in sorted(found, reverse=True)[:8]:
        print(f'  {wall:6.1f} ms (cpu {cpu:5.1f} ms): {ran}')
    return longest


def rates(lines):
    """Prints the main thread's CPU a second, as a share of the thread, and each watched view's
    renders and notifies a second, each the median over the run's seconds; then the frames
    requested and drawn a second, the wakes that drew more than one frame, and the main
    thread's CPU in each wake that drew a frame. The app draws a covered window itself, once
    an interval as the display link would, so none of these depends on the screen."""
    def median(values):
        values = sorted(values)
        return values[len(values) // 2] if values else 0

    cpu, renders, notifies, frames = [], {}, {}, {}
    # The first seconds open the window and draw it whole for the first time.
    seconds = [at for at, line in enumerate(lines) if line.startswith('main thread over')]
    lines = lines[seconds[5] + 1:] if len(seconds) > 5 else lines
    for line in lines:
        for stage, rate, avg, p95, longest in FRAME_STAGE.findall(line):
            frames.setdefault(stage, []).append((float(rate), float(avg), float(p95), float(longest)))
        if (match := MAIN_CPU.search(line)):
            cpu.append(float(match[1]))
        if line.startswith('renders/s'):
            for view, rate in VIEW_RATE.findall(line.split(':', 1)[1]):
                renders.setdefault(view, []).append(float(rate))
        if (match := NOTIFIES.search(line)):
            for view, rate in VIEW_RATE.findall(match[1]):
                notifies.setdefault(view, []).append(float(rate))
    print(f'\nmain thread: {median(cpu):.0f} ms of CPU a second, {median(cpu) / 10:.0f}% busy')
    for view in sorted(set(renders) | set(notifies)):
        print(f'  {view}: {median(renders.get(view, [])):.1f} renders/s, '
              f'{median(notifies.get(view, [])):.1f} notifies/s')
    rate = lambda stage: median([second[0] for second in frames.get(stage, [])])
    drawn = frames.get('frame', [])
    print(f'frames: {rate("frame requested"):.1f} requested/s, {rate("frame"):.1f} drawn/s, '
          f'{rate("frame drawn covered"):.1f} of them by the app while covered, '
          f'{sum(second[0] for second in frames.get("wake drew twice", []))} wakes drew twice; '
          f'CPU a frame: median {median([second[1] for second in drawn]):.1f} ms, '
          f'p95 {median([second[2] for second in drawn]):.1f} ms, '
          f'max {max((second[3] for second in drawn), default=0):.1f} ms')


def app_bundle(folder, binaries):
    """A bundle around the release binaries, so LaunchServices starts the app as a person's
    click would: at normal priority, with an app's scheduling, whatever niceness this script has."""
    macos = os.path.join(folder, 'LoadTest.app', 'Contents', 'MacOS')
    os.makedirs(macos)
    for binary in ('workspace-desktop', 'wiffletree-host'):
        shutil.copy2(os.path.join(binaries, binary), macos)
    with open(os.path.join(macos, '..', 'Info.plist'), 'wb') as info:
        plistlib.dump({'CFBundleIdentifier': 'com.vyttle.wiffletree.loadtest', 'CFBundleName': 'LoadTest',
                       'CFBundleExecutable': 'workspace-desktop', 'CFBundlePackageType': 'APPL'}, info)
    return os.path.join(folder, 'LoadTest.app')


class BusyCores:
    """One busy process per core, run by launchd as a normal-priority job, since a child of this
    script would inherit its niceness: an agent's shell runs at 10."""
    def __init__(self, folder):
        self.label = 'com.vyttle.wiffletree.loadtest.busy'
        self.domain = f'gui/{os.getuid()}'
        plist = os.path.join(folder, 'busy.plist')
        burn = f'for i in $(seq {os.cpu_count()}); do yes >/dev/null & done; wait'
        with open(plist, 'wb') as written:
            plistlib.dump({'Label': self.label, 'ProgramArguments': ['/bin/sh', '-c', burn],
                           'ProcessType': 'Standard', 'Nice': 0, 'RunAtLoad': True}, written)
        # A job an interrupted run left behind would refuse the bootstrap.
        self.stop()
        run('launchctl', 'bootstrap', self.domain, plist)

    def stop(self):
        subprocess.run(['launchctl', 'bootout', f'{self.domain}/{self.label}'], stderr=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('folder', help='a new folder for the fixture')
    parser.add_argument('--idle-host', action='store_true', help='no busy processes, for comparison')
    parser.add_argument('--from-shell', action='store_true',
                        help="start the app as this script's child, with its niceness, as a terminal or agent would")
    parser.add_argument('--binaries', default=RELEASE, help='where workspace-desktop and wiffletree-host are')
    parser.add_argument('--warm-up', type=float, default=20)
    parser.add_argument('--open-projects', type=int, default=42,
                        help='quiet open projects beside the five busy ones; with the archived ones, a person-sized workspace')
    parser.add_argument('--archived-projects', type=int, default=137)
    parser.add_argument('--hide', action='store_true',
                        help='hide the app before the warm-up and only stream, so its frames are the ones it draws '
                        'while covered and no screen is needed')
    parser.add_argument('--budget-ms', type=float, default=50, help='the longest stall allowed')
    args = parser.parse_args()
    folder = os.path.abspath(args.folder)
    run(os.path.join(RELEASE, 'examples', 'many_agents'), 'seed', folder)
    run(os.path.join(RELEASE, 'examples', 'inbox_questions'), 'ask', folder, str(QUESTIONS))
    run(os.path.join(RELEASE, 'examples', 'quiet_projects'), 'add', folder, str(args.open_projects),
        str(args.archived_projects))
    app = app_bundle(folder, args.binaries)

    automation = os.path.join(folder, 'ui.sock')
    log_path = os.path.join(folder, 'desktop.log')
    provider = os.path.join(ROOT, 'crates', 'workspace-host', 'examples', 'busy_provider.py')
    env = {'WIFFLETREE_RENDER_COUNTS': '1', 'WIFFLETREE_DRAW_HIDDEN': '1', 'WORKSPACE_CLAUDE_BIN': provider}
    app_args = ['--data-dir', os.path.join(folder, 'home'), '--automation-socket', automation]
    busy = None
    try:
        busy = None if args.idle_host else BusyCores(folder)
        if args.from_shell:
            with open(log_path, 'w') as log:
                subprocess.Popen([os.path.join(app, 'Contents', 'MacOS', 'workspace-desktop'), *app_args],
                                 stderr=log, env=dict(os.environ, **env))
        else:
            envs = [part for name, value in env.items() for part in ('--env', f'{name}={value}')]
            run('open', '-n', *envs, '--stderr', log_path, app, '--args', *app_args)
        opened = time.monotonic()
        # A loaded Mac can take a while between the socket's file appearing and its first accept.
        while not accepts(automation):
            if time.monotonic() - opened > 120:
                sys.exit('The app opened no automation socket within 120 s')
            time.sleep(0.2)
        window = Window(automation)
        window.step(do='resize', width=1280, height=800)
        if args.hide:
            hide(app)
        time.sleep(args.warm_up)
        print(f'busy cores: {0 if busy is None else os.cpu_count()}; load average {os.getloadavg()[0]:.0f}')
        longest = 0
        # A hidden window takes no clicks, so it only streams, for longer.
        driven = [('streaming', lambda: time.sleep(30))] if args.hide else phases(window)
        for name, drive in driven:
            with open(log_path) as log:
                log.seek(0, os.SEEK_END)
                started = time.monotonic()
                drive()
                time.sleep(0.5)
                found = stalls(log.readlines())
                longest = max(longest, summary(name, found, time.monotonic() - started))
            # A hidden window has no image to capture.
            if not args.hide:
                shot = window.step(do='capture')
                with open(os.path.join(folder, f'{name}.png'), 'wb') as image:
                    image.write(base64.b64decode(shot['png']))
    finally:
        stop_app(app)
        if busy is not None:
            busy.stop()
    with open(log_path) as log:
        lines = log.readlines()
    if not any(line.startswith('main thread over') for line in lines):
        sys.exit('The stall watch printed nothing: was WIFFLETREE_RENDER_COUNTS passed to the app?')
    rates(lines)
    print(f'\nlongest stall {longest:.1f} ms; budget {args.budget_ms:g} ms')
    took_effect = args.hide or clicks_took_effect(folder)
    if longest > args.budget_ms or not took_effect:
        sys.exit(1)


def hide(app):
    """Hides the app as Command-H would, through System Events."""
    found = subprocess.run(['pgrep', '-f', os.path.join(app, 'Contents', 'MacOS', 'workspace-desktop')],
                           capture_output=True, text=True, check=True)
    pid = found.stdout.split()[0]
    run('osascript', '-e', f'tell application "System Events" to set visible of (first process whose unix id is {pid}) to false')


def stop_app(app):
    """Quits the app, whose child host stops with it, and waits until both are gone, since the
    read-back opens the store the host holds. A host busy with many projects can take a while."""
    binaries = os.path.join(app, 'Contents', 'MacOS')
    subprocess.run(['pkill', '-f', os.path.join(binaries, 'workspace-desktop')])
    while subprocess.run(['pgrep', '-f', binaries], stdout=subprocess.DEVNULL).returncode == 0:
        time.sleep(0.2)


def clicks_took_effect(folder):
    """Reads the store back: the first project's coordinator got each message as typed, every
    key of it, and five of its six questions were dismissed."""
    checked = subprocess.run([os.path.join(RELEASE, 'examples', 'inbox_questions'), 'check', folder],
                             check=True, capture_output=True, text=True)
    first = json.loads(checked.stdout)['Busy project 0']
    sent = [f'Carry on with part {n}.' for n in range(SENDS)]
    problems = []
    if first['human_sent'] != sent:
        problems.append(f"the coordinator got {first['human_sent']}, not {sent}")
    if first['open_questions'] != QUESTIONS - DISMISSES:
        problems.append(f"{first['open_questions']} questions open, not {QUESTIONS - DISMISSES}")
    for problem in problems:
        print(f'Clicks: {problem}')
    return not problems


if __name__ == '__main__':
    main()
