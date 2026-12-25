#!/usr/bin/env python3
"""Writes the scenario JSON files next to this script (`python3 generate.py`). The JSON files are what the harness
reads; this file only keeps the shared task plans in one place so the scenarios stay short."""

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
BUILD = ["run", "build", "--no-preflight"]


def gated(name, first):
    """A task that prints a line, waits for its gate file, then prints `<name>: done`."""
    return [{"out": first}, {"wait": name}, {"out": f"{name}: done"}]


GATED = {
    "core:build": gated("core", "core: compiling 12 files"),
    "utils:build": gated("utils", "utils: compiling 4 files"),
    "docs:build": gated("docs", "docs: rendering 3 pages"),
    "app:build": gated("app", "app: bundling"),
}
ALL_GATES = ["core", "utils", "docs", "app"]
# The dialog ignores keys for 200 ms after it opens, so the confirming q is a step of its own.
QUIT = [
    {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
    {"name": "confirm-quit", "send": "q", "wait_exit": True},
]

FAIL = {
    **GATED,
    "docs:build": [
        {"out": "docs: rendering 3 pages"},
        {"err": "docs: error: page `guide.md` has a broken link to `/missing`"},
        {"err": "  at render (docs/render.js:41:9)"},
        {"wait": "docs"},
        {"exit": 1},
    ],
}
STREAM = {
    **GATED,
    "core:build": [
        {"out": "core: compiling 12 files"},
        {"lines": 40, "prefix": "core: chunk A"},
        {"wait": "core-1"},
        {"lines": 40, "prefix": "core: chunk B"},
        {"wait": "core"},
        {"out": "core: done"},
    ],
}
LONG = {
    **GATED,
    "core:build": [{"out": "core: compiling 12 files"}, {"lines": 80, "prefix": "core: line"}, {"wait": "core"}, {"out": "core: done"}],
}
STDIN = {
    **GATED,
    "core:build": [{"out": "core: compiling 12 files"}, {"stdin": "core: your name? "}, {"wait": "core"}, {"out": "core: done"}],
}
RETRY = {
    **GATED,
    "docs:build": [{"out": "docs: rendering 3 pages"}, {"wait": "docs"}, {"fail_unless": "fix"}, {"out": "docs: done"}],
}


def write(name, description, steps, **fields):
    scenario = {"name": name, "description": description, "argv": BUILD, **fields, "steps": steps}
    (HERE / f"{name}.json").write_text(json.dumps(scenario, indent=4, ensure_ascii=False) + "\n")


write(
    "success-stays-open",
    "All tasks succeed. Running and pending rows, then the view stays open after the last task; q opens the quit dialog, any other key closes it, q q leaves and the exit summary prints.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "core-utils-done", "release": ["core", "utils"], "wait": "✓.*utils:build"},
        {"name": "all-done", "release": ["docs", "app"], "wait": "Completed"},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "stay", "send": "x", "wait_not": "Exiting in"},
        {"name": "quit-dialog-again", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=GATED,
)

write(
    "failing-task",
    "One task fails. The selection jumps to the first failure, header and border turn red, Enter opens the output (source-mapped failure block), Enter again goes fullscreen, Esc walks back (all while the other tasks still run); the rest finish and the exit summary lists the failure last.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        # The split view is looked at while the other tasks still run: its title has no duration then, and a duration's
        # width decides how the title wraps in a narrow panel.
        {"name": "failed", "release": ["docs"], "wait": "✖.*docs:build"},
        {"name": "open-output", "send": "<Enter>", "wait": "full screen"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK"},
        {"name": "back-to-split", "send": "<Esc>", "wait": "full screen"},
        {"name": "back-to-list", "send": "<Tab><Esc>", "wait": "OUTPUT"},
        {"name": "finish", "release": ["core", "utils", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=FAIL,
    sizes=["80x24", "120x40"],
)

write(
    "cached-rerun",
    "Every task is in the cache (a plain run filled it first): the Cache column, the cached count, then r reruns inside the view.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open-output", "send": "j<Enter>", "wait": "full screen"},
        {"name": "back", "send": "<Tab><Esc>", "wait": "OUTPUT"},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    plans=GATED,
    pre=[{"argv": BUILD}],
    sizes=["120x40", "80x24"],
)

write(
    "streaming-resize",
    "A long-running task streams output into the split view (follow mode) and the terminal is resized while it runs, across the 100-column switch between the side-by-side and the stacked layout; f pauses and resumes follow.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "chunk A 001", "release": ["utils", "docs"], "sleep": 0.5},
        {"name": "more-output", "release": ["core-1"], "sleep": 0.5},
        {"name": "resize-70x30", "resize": "70x30", "sleep": 0.5},
        {"name": "resize-60x20", "resize": "60x20", "sleep": 0.5},
        {"name": "resize-140x45", "resize": "140x45", "sleep": 0.5},
        {"name": "pause-follow", "send": "f<Up><Up><Up>", "wait": "PAUSED"},
        {"name": "resume-follow", "send": "f", "wait": "FOLLOW"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=STREAM,
    sizes=["120x40", "80x24"],
)

write(
    "navigation",
    "j/k and the arrows move the selection (the list ignores PageUp/PageDown/Home/End); Enter walks list, split, fullscreen and Esc walks back; Tab switches the split focus; in the output panel j/k/arrows scroll one line, PgUp/PgDn/^u/^d twelve, Home/End jump; 1/2 pin a task, 0 clears.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "down-j", "send": "j"},
        {"name": "down-arrow", "send": "<Down>"},
        {"name": "up-k", "send": "k"},
        {"name": "up-arrow", "send": "<Up>"},
        {"name": "list-paging-ignored", "send": "<PgDn><End><Home>"},
        {"name": "pin-1", "send": "1"},
        {"name": "pin-2", "send": "j2"},
        {"name": "clear-pins", "send": "0"},
        {"name": "split", "send": "<Enter>", "wait": "line 00[1-3]"},
        {"name": "scroll-down-j", "send": "jjj"},
        {"name": "page-down", "send": "<PgDn>"},
        {"name": "ctrl-d", "send": "<C-d>"},
        {"name": "end", "send": "<End>"},
        {"name": "page-up", "send": "<PgUp>"},
        {"name": "ctrl-u", "send": "<C-u>"},
        {"name": "home", "send": "<Home>"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "tab-to-output", "send": "<Tab>"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK"},
        {"name": "fullscreen-scroll", "send": "<Down><Down><PgDn>"},
        {"name": "esc-to-split", "send": "<Esc>", "wait": "PANEL"},
        {"name": "esc-focus-list", "send": "<Esc>"},
        {"name": "esc-to-list", "send": "<Esc>", "wait": "OUTPUT"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=LONG,
    sizes=["120x40", "80x24", "60x20"],
)

write(
    "filter",
    "F cycles the status filter (all, failed, running, passed); / opens the text filter bar and typing narrows the list; Enter or Esc closes the bar and drops the text; q typed into the bar opens the quit dialog instead.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ALL_GATES, "wait": "Completed"},
        {"name": "status-failed", "send": "F", "wait": r"\[failed\]"},
        {"name": "status-running", "send": "F", "wait": r"\[running\]"},
        {"name": "status-passed", "send": "F", "wait": r"\[passed\]"},
        {"name": "status-all", "send": "F"},
        {"name": "text-open", "send": "/", "wait": "/ "},
        {"name": "text-typed", "send": "co", "wait": "/ co"},
        {"name": "text-backspace", "send": "<BS>"},
        {"name": "text-enter-drops-text", "send": "<Enter>"},
        {"name": "text-open-again", "send": "/ut"},
        {"name": "text-esc", "send": "<Esc>"},
        {"name": "text-q-opens-quit", "send": "/q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        {"name": "leave-filter", "send": "<Esc>"},
        *QUIT,
    ],
    plans=FAIL,
    sizes=["120x40", "80x24"],
)

write(
    "help",
    "? opens the keyboard-shortcut popup; j/k/arrows/PgUp/PgDn/Home/End scroll it, ? or Esc closes it, q inside it goes to the quit dialog.",
    [
        {"name": "done", "wait": "Completed"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "scroll-jjj", "send": "jjj"},
        {"name": "page-down", "send": "<PgDn>"},
        {"name": "end", "send": "<End>"},
        {"name": "home", "send": "<Home>"},
        {"name": "scroll-down-up", "send": "<Down><Up>"},
        {"name": "close-question-mark", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "help-again", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "close-esc", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "help-then-q", "send": "?q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        *QUIT,
    ],
    plans={},
    sizes=["120x40", "80x24", "60x20"],
)

write(
    "quit-dialog",
    "q opens the dialog with a 3 second countdown; it exits by itself when the countdown ends (q confirms at once, any other key keeps the view: see success-stays-open).",
    [
        {"name": "done", "wait": "Completed"},
        {"name": "dialog", "send": "q", "wait": "Exiting in 3"},
        {"name": "countdown-2", "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "countdown-1", "wait": "Exiting in 1", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans={},
    sizes=["120x40", "80x24"],
)

write(
    "stdin-interactive",
    "i on a running task forwards keystrokes to its pty (yellow border and banner); Enter sends the line, Esc leaves the mode and is never forwarded.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": r"your name\?", "release": ["utils", "docs"]},
        {"name": "interactive-on", "send": "i", "wait": "INTERACTIVE"},
        {"name": "typed", "send": "bob", "wait": "bob"},
        {"name": "sent", "send": "<Enter>", "wait": "got: bob"},
        {"name": "interactive-off", "send": "<Esc>", "wait": "FOLLOW"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=STDIN,
    sizes=["120x40", "80x24"],
)

write(
    "rerun-retry",
    "R retries the selected failed task in place (a fresh pty, uncached); r reruns every task. The done flag, counters and summary are reset as the store does.",
    [
        {"name": "failed", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "retry-fails-again", "send": "R", "sleep": 1.0, "wait": "Completed"},
        {"name": "fixed", "release": ["fix"]},
        {"name": "retry-passes", "send": "R", "sleep": 1.0, "wait": "Completed"},
        {"name": "rerun-all", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    plans=RETRY,
    sizes=["120x40", "80x24"],
)

write(
    "auto-exit",
    "tui.autoExit = 2: after a clean run the quit dialog opens by itself and the view closes after 2 seconds.",
    [
        {"name": "dialog", "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans={},
    config={"tui": {"autoExit": 2}},
    sizes=["120x40", "80x24"],
)

write(
    "auto-exit-failed-stays",
    "tui.autoExit = 2 with a failed task: the countdown is not armed and the view stays open.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ALL_GATES, "wait": "Completed"},
        {"name": "still-open-after-3s", "sleep": 3.5},
        *QUIT,
    ],
    plans=FAIL,
    config={"tui": {"autoExit": 2}},
    sizes=["120x40"],
)

write(
    "quiet-on-success",
    "run.quietOnSuccess = true: a clean run closes itself after 3 seconds and the exit summary does not repeat the task output.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans={},
    config={"run": {"quietOnSuccess": True}},
    sizes=["120x40"],
)

write(
    "ctrl-c-key",
    "Ctrl-C typed as a key while tasks run (raw mode, so it is input and not a signal): the view exits at once, running tasks are killed, the summary lists them as skipped.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "ctrl-c", "send": "<C-c>", "wait_exit": True},
    ],
    plans=GATED,
    sizes=["120x40", "80x24"],
)

write(
    "ctrl-c-signal",
    "SIGINT sent to the process group while tasks run (`kill -INT`, or a terminal that is not in raw mode): the screen is restored and the process exits with status 1.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "sigint", "signal": "INT", "wait_exit": True},
    ],
    plans=GATED,
    sizes=["120x40"],
)

write(
    "terminal-too-small",
    "Below 40x10 the view shows only a centred notice; resizing up brings the list back.",
    [
        {"name": "too-small", "wait": "too small"},
        {"name": "resize-up", "resize": "80x24", "wait": "Completed"},
        *QUIT,
    ],
    plans={},
    sizes=["30x8"],
)

write(
    "split-width",
    "The split view at widths either side of the 100-column switch to a horizontal split: where the task list panel ends. Measured at many widths because the panel is not the declared 40 percent.",
    [
        {"name": "done", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "split", "send": "<Enter>", "wait": "full screen"},
        *QUIT,
    ],
    plans=GATED,
    sizes=["99x30", "100x30", "104x30", "107x30", "121x30", "128x30", "142x30", "200x30"],
)

write(
    "cached-view",
    "The slice-1 reference: a run whose tasks all hit the cache, in a workspace the native `run` can answer (a literal config, no dependsOn, projects that depend on none of the others, no --no-preflight): the view, the quit dialog, the exit summary.",
    [
        {"name": "cached", "wait": "Completed"},
        *QUIT,
    ],
    argv=["run", "build"],
    static_config='export default { defaultBase: "main" };\n',
    installed=True,
    independent=True,
    plans=GATED,
    pre=[{"argv": ["run", "build"]}],
    sizes=["80x24", "120x40"],
)

write(
    "cached-view-sizes",
    "`cached-view` at sizes that decide the layout rules the native view holds to: odd sizes (the dialog's half rounds up), the narrowest width at which the title stays on one row, the shortest height that holds the dialog, and a wide terminal with 100 or more columns.",
    [
        {"name": "cached", "wait": "Completed"},
        *QUIT,
    ],
    argv=["run", "build"],
    static_config='export default { defaultBase: "main" };\n',
    installed=True,
    independent=True,
    plans=GATED,
    pre=[{"argv": ["run", "build"]}],
    sizes=["79x24", "81x25", "101x23", "80x12"],
)
