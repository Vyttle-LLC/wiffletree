# Redraws with a person-sized workspace

Measured December 17, 2026 on an Apple Silicon Mac with ten logical CPUs, macOS 27, release
builds. Other agents' builds ran throughout. These are development-machine samples, not a
performance guarantee.

## Why it was measured

The human reported that the app locks up while other apps stay responsive. A sampler on their Mac
caught the main thread 30–67% busy in bursts. The samples showed whole-window layout and paint,
with the sidebar building a row for every one of 47 open projects, on every update the host
streamed. The store held 184 projects.

## Method

`desktop_under_load.py` (`desktop-under-load.md`), with every core busy at normal priority and
`quiet_projects` adding 42 idle open and 137 archived projects to the five busy ones. That makes
47 open projects, as on the human's Mac, while 40 agents stream. Before and after are the same
fixture and script, with `--binaries` pointing at each build. Runs only count when the window
was on screen. The first before run's window was covered: it drew 1.7 frames a second against
18 notifies, so most of its frames never happened.

## Before and after

These on-screen runs measured an earlier 250 ms refresh pace; the shipped 50 ms pace is measured
under "Without the screen". An on-screen pair at 50 ms was inconclusive: the window was covered
in both runs, so the app drew its own frames, at a load average of 15–16. Before and after
stalled alike, longest 697 ms and 477 ms, on 13–17 ms frames that drew about 7 times a second.

| Run | Load | Main thread | Sidebar renders/s | Workspace renders/s | Stalls over 16 ms | Over 50 ms | Longest |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Before | 20 | 177 ms/s (18%) | 23 | 35 | 2 | 1 | 1014 ms |
| Before | 44 | 170 ms/s (17%) | 20 | 36 | 2 | 1 | 70.6 ms |
| After | 20 | 93 ms/s (9%) | 6 | 23 | 1 | 0 | 21.8 ms |
| After | 9 | 99 ms/s (10%) | 7 | 24 | 0 | 0 | — |
| After | 20 | 99 ms/s (10%) | 6 | 24 | 1 | 0 | 18.4 ms |

Each run's clicks landed: the read-back found the three messages as typed and five of six
questions dismissed.

- The before runs' stalls over 50 ms used 2–11 ms of CPU each: the main thread was waiting for
  a core, not working. Every on-CPU stall over 16 ms before was a whole-window frame with the
  sidebar in it, at 19–23 ms of CPU. In the covered run, one wake drew two such frames:
  130 ms, 102 ms of it on the CPU.
- After, no path stalled for 50 ms. The main thread's CPU roughly halved, and the sidebar drew
  about 6 frames a second instead of 20–23.

## Without the screen

The runs above need the window on screen. The stall watch also counts:
- each frame interval in which a watched view was notified, as a frame requested;
- each wake that drew the window, as a frame, with the main thread's CPU during it.

With `WIFFLETREE_DRAW_HIDDEN` set, the app draws a covered window itself, once in each interval
that requested a frame, as the display link would for a visible one. It lays out and paints the
frame but does not present it. `desktop_under_load.py --hide` sets it, hides the app, and only
streams for 30 s, since a hidden window takes no clicks. The summary leaves out the first five
seconds, when the window opens. Before and after ran alternately with the same harness:

| Run | Load | Main thread | Frames requested/s | Frames drawn/s | Drawn by the app | Wakes that drew twice | CPU a frame: median, p95, max |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Before | 11 | 138 ms/s (14%) | 26.0 | 27.0 | 26.0 | 0 | 4.5, 5.8, 16.7 ms |
| After | 9 | 94 ms/s (9%) | 21.8 | 22.8 | 21.8 | 0 | 3.7, 5.4, 10.7 ms |
| Before | 9 | 168 ms/s (17%) | 31.6 | 34.6 | 31.6 | 0 | 4.3, 5.2, 11.4 ms |
| After | 11 | 97 ms/s (10%) | 21.8 | 22.9 | 21.8 | 0 | 3.7, 5.2, 9.2 ms |
| Before | 9 | 185 ms/s (18%) | 32.6 | 33.7 | 32.6 | 0 | 4.8, 7.8, 13.9 ms |
| After, 50 ms pace | 10 | 127 ms/s (13%) | 27.0 | 29.9 | 27.0 | 0 | 3.4, 4.6, 8.7 ms |

The first two after rows used a 250 ms refresh pace, the last one the shipped 50 ms. Two more
50 ms runs, and a before run between them, were left out: other agents' builds held the load
average at 13–27, and both builds drew only 2–5 frames a second.

Notifies a second, before and after at 250 ms and at 50 ms: Sidebar 25–33, 6 and 20; Workspace
27–33, 6–7 and 20; Inspector 25–32, 6 and 20; Transcript 30–40, 22 and 30, the step pace.

- No wake drew the window twice, so there was at most one whole-window draw per frame interval.
  Frames drawn run slightly above frames requested because views that are not watched, such as
  the conversation header, notify too.
- A frame costs 4–6 ms of CPU at p95 under this load, well under 16 ms, before and after. Each
  run's first frame costs about 22 ms. What halved the main thread's work is the number of
  frames that redraw the sidebar, not their cost.
- macOS throttles a hidden app's timers, so stall wall times in these runs are not comparable;
  the CPU figures are.

## What changed, and what mattered

1. **Paced refreshes.** Each host event asked for a new snapshot, and each progress event for a
   progress page, as soon as the last one was answered, about 15 of each a second with 40 agents
   working. Each one handed every view a new index, so the sidebar, conversation and inspector
   redrew. Snapshot and progress requests now start at least 50 ms apart
   (`activity::REFRESH_PACE`), like the step fetches' 33 ms pace. The first one after a quiet spell
   goes at once. 50 ms keeps the PRD's budgets: display updates batched at about 20 to 30 a
   second, and an agent's event visible within 100 ms at p95, of which the pace adds at most
   50 ms. A 250 ms pace cut the sidebar's renders to 6 a second and the main thread's CPU by
   about half, but held a change back up to 250 ms. At 50 ms, the sidebar is notified 20 times a
   second, and the main thread's CPU fell by about a third in the run above. `WorkspaceIndex` and
   the sidebar's derived lists are rebuilt 20 times a second at most.
2. **Rows out of sight drawn as blanks.** The sidebar laid out and painted every project's row on
   each of its frames. Now a row more than a view's height above or below the visible part of
   the Outcome tree is drawn as an empty block of the height it last took (`out_of_sight.rs`).
   In a headless test window, a frame after the sidebar was notified cost 10.1 ms with 47
   projects before and 5.0 ms after, and 5.1 ms with 150. That test was a debug build without text
   shaping, so read it for the trend, not the times. Rows are drawn whole when their count
   changes, and a blank that comes into sight redraws as soon as that draw ends.
3. **Not done: caching derived data across renders.** With the sidebar a cached view drawn only
   when notified, and refreshes paced, its derived lists are already computed once per
   snapshot. Caching them as well would save little.

## What remains

- About 20 frames a second still come from the selected conversation's streaming steps, at the
  work-stream spec's step pace. Each one redraws the workspace and conversation around the
  transcript, but no longer the sidebar.
- The App, Layer and Me lenses still lay out every row. Only the Outcome tree, the default,
  draws far rows as blanks.
- Stalls where the main thread waits for a core, as in the 1014 ms before stall, depend on the
  Mac's load and the app's priority, not on the app's work (`desktop-under-load.md`, "Started
  from an agent's shell").
