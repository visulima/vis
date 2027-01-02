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
    sizes=["79x24", "81x25", "101x23"],
)


# The runs the native view can answer: every task a cache hit, in a workspace it reads (see `cached-view`). The list-view
# scenarios above (`navigation`, `filter`, `help`, `terminal-too-small`) run tasks, which the native view does not
# until slice 3, so each has a twin on this fixture (`<name>-cached`) that a native binary can be replayed against.
CACHED = {
    "argv": ["run", "build"],
    "static_config": 'export default { defaultBase: "main" };\n',
    "installed": True,
    "independent": True,
    "plans": GATED,
    "pre": [{"argv": ["run", "build"]}],
}

write(
    "navigation-cached",
    "The list part of `navigation` on a cached run: j/k and the arrows move the selection and stop at both ends, the list ignores PageUp/PageDown/Home/End/Tab/Esc and unbound keys, 1/2 pin the selected task (a label after its name, slot 1 wins when both hold one task), 0 clears the pins. Enter, which opens the split view, is not here (output panels are a later slice).",
    [
        {"name": "ready", "wait": "Completed"},
        {"name": "down-j", "send": "j"},
        {"name": "down-arrow", "send": "<Down>"},
        {"name": "up-k", "send": "k"},
        {"name": "up-arrow", "send": "<Up>"},
        {"name": "clamp-bottom", "send": "jjjjjj"},
        {"name": "clamp-top", "send": "kkkkkk"},
        {"name": "list-keys-ignored", "send": "<PgDn><End><Home><PgUp><Tab><Esc><Left><Right>"},
        {"name": "unbound-keys-ignored", "send": "xyzcl"},
        {"name": "pin-1", "send": "1"},
        {"name": "pin-2", "send": "j2"},
        {"name": "pin-same-task-twice", "send": "k2"},
        {"name": "pin-2-alone", "send": "j<Down>2"},
        {"name": "clear-pins", "send": "0"},
        {"name": "pin-then-quit-dialog", "send": "1q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        *QUIT,
    ],
    sizes=["120x40", "80x24", "60x20", "80x20"],
    **CACHED,
)

write(
    "filter-cached",
    "`filter` on a cached run: F cycles the status filter (all, failed, running, passed; none of the four tasks failed or runs, so two of them empty the list), a filter resets the selection, / opens the text filter bar and typing narrows the list (case does not matter), Backspace deletes, Enter or Esc closes the bar and drops the text; while the bar is open j, k, F, 1, 2 and 0 are text, the arrows do nothing, and q and ? still act as shortcuts.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "status-failed", "send": "F", "wait": r"\[failed\]"},
        {"name": "status-running", "send": "F", "wait": r"\[running\]"},
        {"name": "status-passed", "send": "F", "wait": r"\[passed\]"},
        {"name": "status-passed-moves", "send": "jj"},
        {"name": "status-all", "send": "F"},
        {"name": "selection-reset-by-filter", "send": "jjF", "wait": r"\[failed\]"},
        {"name": "back-to-all", "send": "FFF"},
        {"name": "text-open", "send": "/", "wait": "/ "},
        {"name": "text-typed", "send": "co", "wait": "/ co"},
        {"name": "text-backspace", "send": "<BS>"},
        {"name": "text-enter-drops-text", "send": "<Enter>"},
        {"name": "text-open-again", "send": "/ut"},
        {"name": "text-esc", "send": "<Esc>"},
        {"name": "text-uppercase", "send": "/CO"},
        {"name": "text-no-match", "send": "zz"},
        {"name": "text-backspace-all", "send": "<BS><BS><BS><BS>"},
        {"name": "text-navigation-keys-are-text", "send": "jk12F0"},
        {"name": "text-arrows-do-nothing", "send": "<Down><Up><Left><Tab><PgDn>"},
        {"name": "text-leave", "send": "<Esc>"},
        {"name": "text-status-together", "send": "F/a"},
        {"name": "text-esc-with-status", "send": "<Esc>"},
        {"name": "status-back-to-all", "send": "FF"},
        {"name": "text-open-for-quit", "send": "/", "wait": "/ "},
        {"name": "text-q-opens-quit", "send": "q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        {"name": "bar-still-open", "send": "a"},
        {"name": "leave-filter", "send": "<Esc>"},
        *QUIT,
    ],
    sizes=["120x40", "80x24", "60x20", "80x20"],
    **CACHED,
)

write(
    "help-cached",
    "`help` on a cached run: ? opens the keyboard-shortcut popup; j/k/arrows/PgUp/PgDn/Home/End scroll it, ? or Esc closes it, q inside it goes to the quit dialog; from the filter bar ? opens it too, and what the popup swallows does not reach the list.",
    [
        {"name": "done", "wait": "Completed"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "scroll-jjj", "send": "jjj"},
        {"name": "page-down", "send": "<PgDn>"},
        {"name": "end", "send": "<End>"},
        {"name": "page-up", "send": "<PgUp>"},
        {"name": "home", "send": "<Home>"},
        {"name": "scroll-down-up", "send": "<Down><Up>"},
        {"name": "scroll-up-at-top", "send": "kk"},
        {"name": "keys-swallowed", "send": "F/1j<Tab><Enter>"},
        {"name": "close-question-mark", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "selection-untouched", "send": "j"},
        {"name": "help-again", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "close-esc", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "help-then-q", "send": "?q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        {"name": "filter-bar-then-help", "send": "/ab?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "close-help-bar-stays", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "leave-filter", "send": "<Esc>"},
        *QUIT,
    ],
    sizes=["120x40", "80x24", "60x20", "80x20"],
    **CACHED,
)

write(
    "help-cached-sizes",
    "`help-cached` at sizes that decide how the popup is laid out: it is `floor(rows * 0.8)` tall at most and `min(52, columns - 4)` wide, and scrolls when the sections do not fit.",
    [
        {"name": "done", "wait": "Completed"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "page-down", "send": "<PgDn>"},
        {"name": "scroll-jjj", "send": "jjj"},
        {"name": "end", "send": "<End>"},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["100x30", "81x25", "80x14", "120x47", "200x60", "78x24", "79x50"],
    **CACHED,
)

write(
    "terminal-too-small-cached",
    "`terminal-too-small` on a cached run: below 40x10 the view shows only the centred notice; resizing up brings the list back.",
    [
        {"name": "too-small", "wait": "too small"},
        {"name": "resize-up", "resize": "80x24", "wait": "Completed"},
        *QUIT,
    ],
    sizes=["30x8"],
    **CACHED,
)

write(
    "terminal-too-small-cached-sizes",
    "`terminal-too-small-cached` at the sizes around the minimum: one column or one row short, and the edge cases of the centring.",
    [
        {"name": "too-small", "wait": "too small"},
        {"name": "resize-up", "resize": "80x24", "wait": "Completed"},
        *QUIT,
    ],
    sizes=["39x24", "100x9", "40x9", "39x9", "20x5", "28x24"],
    **CACHED,
)

write(
    "filter-cached-sizes",
    "`filter-cached` at the narrowest and the shortest sizes the native view draws: the status summary at its widest (`[running]`) still fits the footer's row at 78 columns, and the shortest terminal, 14 rows, has room for the filter bar and three rows of help.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "status-failed", "send": "F", "wait": r"\[failed\]"},
        {"name": "status-running", "send": "F", "wait": r"\[running\]"},
        {"name": "status-passed", "send": "F", "wait": r"\[passed\]"},
        {"name": "status-all", "send": "F"},
        {"name": "text-typed", "send": "/co", "wait": "/ co"},
        {"name": "text-leave", "send": "<Esc>"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-end", "send": "<End>"},
        {"name": "help-close", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["78x24", "80x14", "100x30", "120x14"],
    **CACHED,
)

write(
    "keys-cached",
    "The keys that are not the usual ones, on a cached run: what Node's input layer makes of keys in one read (`send_together`: one write, one input), of Ctrl and Alt letters (they act as the letter), of named keys the view has no use for (they cancel the quit dialog and are no text in the filter bar), and of a space typed into the bar.",
    [
        {"name": "ready", "wait": "Completed"},
        {"name": "together-jj", "send_together": "jj"},
        {"name": "together-j-down", "send_together": "j<Down>"},
        {"name": "together-up-up", "send_together": "<Up><Up>"},
        {"name": "together-qq", "send_together": "qq"},
        {"name": "ctrl-j-is-enter-and-does-nothing", "send": "<C-j>"},
        {"name": "alt-j-is-j-and-moves-down", "send": "<M-j>"},
        {"name": "ctrl-k-is-k-and-moves-up", "send": "<C-k>"},
        {"name": "shift-tab-and-f5-do-nothing", "send": "<S-Tab><F5><Ins>"},
        {"name": "ctrl-q-is-q", "send": "<C-q>", "wait": "Exiting in"},
        {"name": "f5-cancels-the-dialog", "send": "<F5>", "wait_not": "Exiting in"},
        {"name": "alt-q-is-q", "send": "<M-q>", "wait": "Exiting in"},
        {"name": "left-cancels-the-dialog", "send": "<Left>", "wait_not": "Exiting in"},
        {"name": "bar-open", "send": "/", "wait": "/ "},
        {"name": "bar-space-is-text", "send": "a<Space>b"},
        {"name": "bar-tab-and-alt-are-no-text", "send": "<Tab><M-a><S-Tab><F5><Ins><Del>"},
        {"name": "bar-together-is-one-text", "send_together": "cd"},
        {"name": "bar-together-with-arrow", "send_together": "e<Left>f"},
        {"name": "bar-leave", "send": "<Esc>"},
        *QUIT,
    ],
    sizes=["80x24"],
    **CACHED,
)

write(
    "terminal-too-small-cached-dialogs",
    "The dialogs below the minimum size: the app returns the notice before it builds them, so a quit dialog opened (or a popup scrolled) behind the notice has no countdown, takes no keys and no scrolling, and is mounted anew (from 3, at the top) when the terminal grows.",
    [
        {"name": "too-small", "wait": "too small"},
        {"name": "q-behind-the-notice", "send": "q", "sleep": 0.4},
        {"name": "keys-ignored-and-no-countdown", "send": "xq", "sleep": 3.6},
        {"name": "grown-the-dialog-starts-at-3", "resize": "80x24", "wait": "Exiting in 3"},
        {"name": "debounce-again", "send": "x", "sleep": 0.05},
        {"name": "cancel", "sleep": 0.4, "send": "x", "wait_not": "Exiting in"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-scrolled", "send": "jjjj"},
        {"name": "shrunk-with-help", "resize": "30x8", "wait": "too small"},
        {"name": "scroll-behind-the-notice", "send": "jj"},
        {"name": "grown-the-popup-is-at-the-top", "resize": "80x24", "wait": "KEYBOARD SHORTCUTS", "sleep": 0.3},
        {"name": "scroll-again", "send": "j"},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["30x8"],
    **CACHED,
)


# Slice 3: runs that execute tasks, on a fixture the native `run` can answer (a literal config, projects that depend on none
# of the others, no `--no-preflight`). The originals above (a computed config with `dependsOn`) stay the references for what
# only they reach; each twin keeps the original's name with `-native` and the steps a native view reaches before the output
# panel (slice 4): with four independent tasks and three slots Node starts `app`, `core` and `docs` and leaves `utils` pending.
NATIVE = {
    "argv": ["run", "build"],
    "installed": True,
    "independent": True,
}
STATIC = 'export default { defaultBase: "main" };\n'


def static_config(extra=""):
    return f'export default {{ defaultBase: "main"{extra} }};\n'


write(
    "success-stays-open-native",
    "`success-stays-open` on independent tasks: `app`, `core` and `docs` run and `utils` waits for a slot; the view stays open after the last task; q opens the quit dialog, any other key closes it, q q leaves and the exit summary prints.",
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
    static_config=STATIC,
    sizes=["80x24", "120x40", "80x20"],
    **NATIVE,
)

write(
    "failing-task-native",
    "`failing-task` on independent tasks, up to the steps before the output panel: `docs` fails while the others still run (the selection jumps to it, the footer keeps the running hints), the rest finish (red border, `R RETRY` while the failure is selected), the exit summary lists the failure last.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ["docs"], "wait": "✖.*docs:build"},
        {"name": "finish", "release": ["core", "utils", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=FAIL,
    static_config=STATIC,
    sizes=["80x24", "120x40", "80x20"],
    **NATIVE,
)

write(
    "ctrl-c-key-native",
    "`ctrl-c-key` on independent tasks: Ctrl-C as a key while tasks run leaves at once and prints the summary with the rows still in flight as skipped. `utils` is released from the start, so the task that Node still starts after the view is gone ends by itself.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "ctrl-c", "send": "<C-c>", "wait_exit": True},
    ],
    plans=GATED,
    static_config=STATIC,
    initial_gates=["utils"],
    sizes=["80x24", "120x40"],
    **NATIVE,
)

write(
    "ctrl-c-signal-native",
    "`ctrl-c-signal` on independent tasks: SIGINT sent to the process while tasks run restores the terminal and exits with status 1.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "sigint", "signal": "INT", "wait_exit": True},
    ],
    plans=GATED,
    static_config=STATIC,
    sizes=["120x40"],
    **NATIVE,
)

write(
    "auto-exit-native",
    "`auto-exit` on independent tasks: `tui.autoExit = 2` opens the quit dialog by itself after a clean run and the view closes after 2 seconds.",
    [
        {"name": "dialog", "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans={},
    static_config=static_config(", tui: { autoExit: 2 }"),
    sizes=["80x24", "120x40"],
    **NATIVE,
)

write(
    "auto-exit-failed-stays-native",
    "`auto-exit-failed-stays` on independent tasks: `tui.autoExit = 2` with a failed task does not arm the countdown and the view stays open.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ALL_GATES, "wait": "Completed"},
        {"name": "still-open-after-3s", "sleep": 3.5},
        *QUIT,
    ],
    plans=FAIL,
    static_config=static_config(", tui: { autoExit: 2 }"),
    sizes=["120x40"],
    **NATIVE,
)

write(
    "quiet-on-success-native",
    "`quiet-on-success` on independent tasks: `run.quietOnSuccess = true` closes a clean run after 3 seconds and the exit summary does not repeat the task output.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans={},
    static_config=static_config(", run: { quietOnSuccess: true }"),
    sizes=["120x40"],
    **NATIVE,
)


# Slice 4: the output panel (split and fullscreen) on the same fixture. The side-by-side layout starts at 100 columns, so the
# twins are captured from 100x30 up; the stacked layout of narrower terminals is the resize slice's.
write(
    "navigation-native",
    "`navigation` on independent tasks: the list keys, pins, Enter into the split view and fullscreen, scrolling in the output panel (j, PgDn, ^d, End, PgUp, ^u, Home), Tab between the panels and the Esc chain back to the list. Only the side-by-side layout (120x40).",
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
    static_config=STATIC,
    sizes=["120x40"],
    **NATIVE,
)

write(
    "streaming-resize-native",
    "`streaming-resize` without its resize steps, on independent tasks: a task streams output into the split view (follow mode: the view opens on the top of output that already overflows, later output does not move it), `f` pauses and resumes follow.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "chunk A 001", "release": ["utils", "docs"], "sleep": 0.5},
        {"name": "more-output", "release": ["core-1"], "sleep": 0.5},
        {"name": "pause-follow", "send": "f<Up><Up><Up>", "wait": "PAUSED"},
        {"name": "resume-follow", "send": "f", "wait": "FOLLOW"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=STREAM,
    static_config=STATIC,
    sizes=["120x40"],
    **NATIVE,
)

write(
    "failing-task-output-native",
    "`failing-task` on independent tasks, with the steps that open the output panel: `docs` fails while the others run, Enter opens its output (red border, the stack lines of its stderr), Enter again goes fullscreen, Esc walks back, Tab Esc returns to the list.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ["docs"], "wait": "✖.*docs:build"},
        {"name": "open-output", "send": "<Enter>", "wait": "full screen"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK"},
        {"name": "back-to-split", "send": "<Esc>", "wait": "full screen"},
        {"name": "back-to-list", "send": "<Tab><Esc>", "wait": "OUTPUT"},
        {"name": "finish", "release": ["core", "utils", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=FAIL,
    static_config=STATIC,
    sizes=["120x40", "80x20", "80x24"],
    **NATIVE,
)

write(
    "output-keys-native",
    "The keys of the output panel and what Node does with them: Ctrl-K and Ctrl-J scroll like k and j, a plain d or u does nothing, Alt-j scrolls, `jj` in one read is one input that nothing acts on while `j` and Down in one read scroll twice, `f` toggles follow and a second `f` jumps to the bottom, Tab moves the keys to the list where j changes the task whose output is shown (a task with no output yet shows a waiting message), a pin decides the task shown.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "open", "send": "j<Enter>", "wait": "line 00[1-3]"},
        {"name": "ctrl-j-scrolls-down", "send": "<C-j>"},
        {"name": "ctrl-k-scrolls-up", "send": "<C-k>"},
        {"name": "plain-d-and-u-do-nothing", "send": "du"},
        {"name": "alt-j-scrolls-down", "send": "<M-j>"},
        {"name": "jj-in-one-read-is-text", "send_together": "jj"},
        {"name": "j-and-down-in-one-read-scroll-twice", "send_together": "j<Down>"},
        {"name": "f-resumes-and-jumps-to-bottom", "send": "f", "wait_not": "PAUSED"},
        {"name": "f-pauses", "send": "f", "wait": "PAUSED"},
        {"name": "home", "send": "<Home>"},
        {"name": "end-resumes", "send": "<End>", "wait_not": "PAUSED"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "list-j-shows-docs", "send": "j"},
        {"name": "list-j-shows-utils", "send": "j"},
        {"name": "list-k-k-shows-app", "send": "kkk"},
        {"name": "pin-app", "send": "1"},
        {"name": "list-j-pin-wins", "send": "j"},
        {"name": "clear-pin", "send": "0"},
        {"name": "esc-to-list", "send": "<Esc>", "wait": "OUTPUT"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        {"name": "open-done-output", "send": "<Enter>", "wait": "full screen"},
        {"name": "done-keys", "send": "j"},
        {"name": "done-fullscreen", "send": "<Enter>", "wait": "BACK"},
        {"name": "done-fullscreen-f", "send": "f"},
        {"name": "done-fullscreen-end", "send": "<End>"},
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=["120x40", "80x20", "80x24"],
    **NATIVE,
)

write(
    "dialogs-output-native",
    "The help popup and the quit dialog over the output panel: `?` in the split view and in fullscreen, `q` from the popup, a key that cancels the dialog.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "open", "send": "j<Enter>", "wait": "line 00[1-3]"},
        {"name": "help-over-split", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-scroll", "send": "jj"},
        {"name": "help-close", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "quit-over-split", "send": "q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK"},
        {"name": "help-over-fullscreen", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-then-q", "send": "q", "wait": "Exiting in"},
        {"name": "cancel-again", "send": "x", "wait_not": "Exiting in"},
        {"name": "back", "send": "<Esc>", "wait": "PANEL"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=["120x40", "80x20", "80x24"],
    **NATIVE,
)

write(
    "output-cached",
    "The output panel on a cached run: Enter opens the output of the selected task (done: no follow hint, `<enter> full screen` on the border, the done footer without Esc or Tab), Tab moves the keys, Enter goes fullscreen (`Esc BACK`, `^u ^d PAGE`), Esc walks back to the list; `j` in the list changes the task shown.",
    [
        {"name": "ready", "wait": "Completed"},
        {"name": "open", "send": "<Enter>", "wait": "full screen"},
        {"name": "scroll", "send": "jk<PgDn><Home><End>"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "list-j", "send": "j"},
        {"name": "list-j-j", "send": "<Down>"},
        {"name": "pin-1", "send": "1"},
        {"name": "list-k-pin-wins", "send": "k"},
        {"name": "clear-pin", "send": "0"},
        {"name": "tab-to-output", "send": "<Tab>"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "PAGE"},
        {"name": "fullscreen-keys", "send": "j<C-d><C-u>f"},
        {"name": "esc-to-split", "send": "<Esc>", "wait": "full screen"},
        {"name": "esc-focus-list", "send": "<Esc>"},
        {"name": "esc-to-list", "send": "<Esc>", "wait": "OUTPUT"},
        {"name": "split-with-list-focus", "send": "<Enter><Tab>", "wait": "to focus"},
        {"name": "filter-bar-in-split", "send": "/co", "wait": "/ co"},
        {"name": "status-filter-empty", "send": "<Esc>FF", "wait": r"\[running\]"},
        {"name": "empty-output-panel", "send": "<Enter>"},
        {"name": "q-quit", "send": "q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        *QUIT,
    ],
    sizes=["120x40"],
    **CACHED,
)

write(
    "split-width-cached",
    "The side-by-side layout at the widths where the list panel's width, the header's wrap and the badge change, on a cached run: Enter opens the split view; the list's header wraps at the width the layout engine gives it.",
    [
        {"name": "ready", "wait": "Completed"},
        {"name": "split", "send": "<Enter>", "wait": "full screen"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK"},
        *QUIT,
    ],
    sizes=["100x30", "104x30", "107x30", "121x30", "128x30", "142x30", "200x30", "160x50"],
    **CACHED,
)

write(
    "streaming-widths-native",
    "A task that prints while its panel is open, at the other widths of the side-by-side layout (the running title wraps in the compact list and the panel is narrower or wider).",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "chunk A 001", "release": ["utils", "docs"], "sleep": 0.5},
        {"name": "pause", "send": "f<PgDn>", "wait": "PAUSED"},
        {"name": "finish", "release": ["core-1", "core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=STREAM,
    static_config=STATIC,
    sizes=["107x30", "140x45", "200x60"],
    **NATIVE,
)

write(
    "waiting-output-native",
    "A task that has printed nothing yet (`utils` waits for a slot) shows `Waiting for task output…` and no scroll view, and the list panel keeps the width it wants; moving the selection in the list shows another task, and the waiting task's output appears when it starts printing.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "select-utils", "send": "jjj"},
        {"name": "open-waiting", "send": "<Enter>", "wait": "Waiting for task output"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "list-k-docs", "send": "k"},
        {"name": "list-j-utils", "send": "j"},
        {"name": "fullscreen-waiting", "send": "<Tab><Enter>", "wait": "BACK"},
        {"name": "back", "send": "<Esc>", "wait": "full screen|FOLLOW"},
        {"name": "release", "release": ["docs", "app", "core", "utils"], "wait": "Completed"},
        *QUIT,
    ],
    plans=GATED,
    static_config=STATIC,
    sizes=["120x40", "107x30"],
    **NATIVE,
)


# Slice 5: the stacked layout (below 100 columns), a list that scrolls, and the terminal resized while the view is open. The
# waits are looser than the 120x40 twins': at 60x20 the output panel may show only a few rows, so what a step waits for is
# a hint of the footer or a title, never a line of output.
STACKED_SIZES = ["80x24", "80x20", "99x30", "70x24"]

write(
    "stacked-navigation-native",
    "`navigation-native` below 100 columns, where the list and the output panel are stacked (the list takes 45% of the rows, the slots' panel and the rows it holds scroll): Enter opens the panel under the list, scrolling, Tab, fullscreen, the Esc chain, and the list keys with a list that scrolls.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "down-j", "send": "j"},
        {"name": "up-k", "send": "k"},
        {"name": "pin-1", "send": "1"},
        {"name": "clear-pins", "send": "0"},
        {"name": "split", "send": "j<Enter>", "wait": "PANEL|FULLSCREEN|full screen", "sleep": 0.3},
        {"name": "scroll-down-j", "send": "jjj"},
        {"name": "page-down", "send": "<PgDn>"},
        {"name": "ctrl-d", "send": "<C-d>"},
        {"name": "end", "send": "<End>"},
        {"name": "page-up", "send": "<PgUp>"},
        {"name": "ctrl-u", "send": "<C-u>"},
        {"name": "home", "send": "<Home>"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "list-j", "send": "j"},
        {"name": "list-k", "send": "kk"},
        {"name": "tab-to-output", "send": "<Tab>"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "PAGE"},
        {"name": "fullscreen-scroll", "send": "<Down><Down><PgDn>"},
        {"name": "esc-to-split", "send": "<Esc>", "wait": "PANEL"},
        {"name": "esc-focus-list", "send": "<Esc>"},
        {"name": "esc-to-list", "send": "<Esc>", "wait": "OUTPUT"},
        # Leaves with the tasks still going: a finished run's title carries its duration, whose width decides how a title below 82 columns wraps.
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=STACKED_SIZES,
    **NATIVE,
)

write(
    "stacked-streaming-native",
    "`streaming-resize-native` below 100 columns: a task streams output into the stacked panel (the panel opens on the top of output that already overflows, later output does not move it), `f` pauses and resumes follow.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "PANEL|FULLSCREEN|full screen", "release": ["utils", "docs"], "sleep": 0.5},
        {"name": "more-output", "release": ["core-1"], "sleep": 0.5},
        {"name": "pause-follow", "send": "f<Up><Up><Up>", "wait": "PAUSED|FOLLOW"},
        {"name": "resume-follow", "send": "f", "wait": "FOLLOW|PAUSED"},
        *QUIT,
    ],
    plans=STREAM,
    static_config=STATIC,
    sizes=["80x24", "99x30", "70x24"],
    **NATIVE,
)

write(
    "resize-streaming-native",
    "`streaming-resize` on independent tasks, with its resize steps: a task streams output into the split view while the terminal is resized across the 100-column switch (70x30 and 60x20 stacked, 140x45 side by side); `f` pauses and resumes follow.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "PANEL|FULLSCREEN|full screen", "release": ["utils", "docs"], "sleep": 0.5},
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
    static_config=STATIC,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "resize-dialogs-native",
    "The terminal resized with things open: the output panel (side by side to stacked and back, across the 100-column switch), the help popup, the quit dialog, the filter bar and the fullscreen panel; below the minimum and back; and a burst of resizes with no wait between them.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "open", "send": "j<Enter>", "wait": "PANEL|FULLSCREEN|full screen", "sleep": 0.3},
        {"name": "shrink-80x24", "resize": "80x24", "sleep": 0.5},
        {"name": "shrink-60x20", "resize": "60x20", "sleep": 0.5},
        {"name": "grow-100x30", "resize": "100x30", "sleep": 0.5},
        {"name": "shrink-99x30", "resize": "99x30", "sleep": 0.5},
        {"name": "help-open", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-resized-80x24", "resize": "80x24", "sleep": 0.4},
        {"name": "help-resized-120x40", "resize": "120x40", "sleep": 0.4},
        {"name": "help-closed", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in", "quiet": 0.1, "cap": 0.3},
        {"name": "quit-resized-60x20", "resize": "60x20", "sleep": 0.4, "quiet": 0.1, "cap": 0.3},
        {"name": "quit-cancelled", "send": "x", "wait_not": "Exiting in", "quiet": 0.1, "cap": 0.3},
        {"name": "back-to-120x40", "resize": "120x40", "sleep": 0.3},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "filter-open", "send": "/co", "wait": "/ co"},
        {"name": "filter-resized-80x24", "resize": "80x24", "sleep": 0.4},
        {"name": "filter-closed", "send": "<Esc>"},
        {"name": "tab-to-output", "send": "<Tab>"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "PAGE"},
        {"name": "fullscreen-resized-60x20", "resize": "60x20", "sleep": 0.4},
        {"name": "fullscreen-resized-140x45", "resize": "140x45", "sleep": 0.4},
        {"name": "esc-to-split", "send": "<Esc>", "wait": "PANEL"},
        {"name": "too-small", "resize": "39x24", "wait": "too small"},
        {"name": "too-short", "resize": "80x9", "wait": "too small"},
        {"name": "back-from-small", "resize": "80x24", "wait": "PANEL|FULLSCREEN"},
        {"name": "burst", "resize_burst": ["90x30", "60x20", "110x35", "45x12", "100x30", "70x24", "120x40"], "sleep": 0.8},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=["120x40"],
    **NATIVE,
)

write(
    "terminal-too-small-native",
    "`terminal-too-small` on independent tasks that run: 30x8 shows the notice while the tasks start, and growing the terminal to 80x24 brings the list back with the rows as they are.",
    [
        {"name": "too-small", "wait": "too small"},
        {"name": "resize-up", "resize": "80x24", "wait": "Running target build", "quiet": 0.5},
        {"name": "finish", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=GATED,
    static_config=STATIC,
    sizes=["30x8"],
    **NATIVE,
)

write(
    "stacked-cached",
    "The stacked layout on a cached run (every task done; from 80 columns, where the header's two column titles do not depend on how many digits the duration has, and the exit summary fits): Enter opens the output of the selected task under the list, Tab moves the keys, the filter bar and the help popup over it, fullscreen and the Esc chain, `j` in the list changes the task shown.",
    [
        {"name": "ready", "wait": "Completed"},
        {"name": "open", "send": "<Enter>", "wait": "full screen|FULLSCREEN", "sleep": 0.3},
        {"name": "scroll", "send": "jk<PgDn><Home><End>"},
        {"name": "tab-to-list", "send": "<Tab>"},
        {"name": "list-j", "send": "j"},
        {"name": "list-j-j", "send": "<Down>"},
        {"name": "pin-1", "send": "1"},
        {"name": "clear-pin", "send": "0"},
        {"name": "filter-bar-in-split", "send": "/co", "wait": "/ co"},
        {"name": "filter-closed", "send": "<Esc>"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "help-closed", "send": "<Esc>", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "tab-to-output", "send": "<Tab>"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "PAGE"},
        {"name": "fullscreen-keys", "send": "j<C-d><C-u>f"},
        {"name": "esc-to-split", "send": "<Esc>", "wait": "full screen|FULLSCREEN"},
        {"name": "esc-focus-list", "send": "<Esc>"},
        {"name": "esc-to-list", "send": "<Esc>", "wait": "OUTPUT"},
        {"name": "status-filter", "send": "FF", "wait": "\\[running\\]"},
        {"name": "status-filter-open", "send": "<Enter>"},
        {"name": "q-quit", "send": "q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    argv=["run", "build"],
    sizes=["80x24", "80x20", "99x24", "85x30"],
    **{k: v for k, v in CACHED.items() if k != "argv"},
)


# Slice 6: interactive input (`i`), the rerun (`r`) and the retry (`R`), on the fixture the native view answers. Every task writes its
# process id first (`pid`), and the scenarios `track_files`: after each step the harness records what the run left in `.vis/`
# (the summary, the failure logs, the cache) and, at the end, which task processes are still there.
def with_pid(plans):
    return {name: [{"pid": True}, *plan] for name, plan in plans.items()}


KEYS_NAV = "<Up><Down><Right><Left><Home><End>"
KEYS_EDIT = "<PgUp><PgDn><Del><Tab><S-Tab><BS><C-h>"
KEYS_CTRL = "<C-a><C-k><C-j><C-d><C-c><C-bslash><C-sp><C-rb>"
KEYS_TEXT = "q?jirRF1<Space>/é日"
KEYS_ALT = "<M-j><M-Enter><C-Up><AppUp><F5><F1><Ins><Enter>"

STDIN_RAW = with_pid(
    {
        **GATED,
        "core:build": [
            {"out": "core: compiling 12 files"},
            {"stdin": "core: your name? "},
            {"raw": "core: keys> ", "until": "!"},
            {"wait": "core"},
            {"out": "core: done"},
        ],
    }
)

write(
    "stdin-interactive-native",
    "`stdin-interactive` on independent tasks, and every key the input mode forwards: `i` on the running `core:build` (yellow border, the banner), a line typed and sent with Enter (the pty echoes it), then the task goes to raw mode and prints each chunk it is handed as JSON: arrows, Home/End, paging, Delete, Tab, Backspace, Ctrl and a letter, Ctrl-C (a byte for the task, not an exit), the control bytes that are no letter (dropped), Alt (the ESC is lost), keys with no byte (dropped), text that would be a command outside the mode (`q`, `?`, `r`) and a paste. Esc leaves and is never forwarded.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "your name\\?", "release": ["utils", "docs"]},
        {"name": "interactive-on", "send": "i", "wait": "INTERACTIVE"},
        {"name": "typed", "send": "bob", "wait": "bob"},
        {"name": "sent", "send": "<Enter>", "wait": "keys> "},
        {"name": "keys-nav", "send": KEYS_NAV, "wait": "u001b\\[F"},
        {"name": "keys-edit", "send": KEYS_EDIT, "quiet": 0.5},
        {"name": "keys-ctrl", "send": KEYS_CTRL, "wait": "u0003"},
        {"name": "keys-text", "send": KEYS_TEXT, "wait": "日"},
        {"name": "keys-alt", "send": KEYS_ALT, "quiet": 0.5},
        {"name": "paste", "send_together": "paste me", "wait": "paste me"},
        {"name": "end-raw", "send": "!", "wait": "raw: done"},
        {"name": "interactive-off", "send": "<Esc>", "wait": "FOLLOW"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=STDIN_RAW,
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "stdin-ctrl-c-native",
    "Ctrl-C inside the input mode reaches the task's terminal as a byte: a task that reads a line in the terminal's own line mode is interrupted by it (the view stays open, the row fails, the mode ends by itself because the task is no longer running).",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-core", "send": "j<Enter>", "wait": "your name\\?"},
        {"name": "interactive-on", "send": "i", "wait": "INTERACTIVE"},
        {"name": "ctrl-c", "send": "<C-c>", "wait": "✖ core:build"},
        {"name": "finish", "release": ["utils", "docs", "core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=with_pid(STDIN),
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "stdin-modes-native",
    "Where `i` works and where it does not: not in the task list, not in the filter bar (typed as text), not while the help popup is open, not on a task that is not running; in fullscreen yes; Esc inside the mode leaves it and the task list keys work again; the output panel's keys are the task's while the mode is on (`j` types a `j`).",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "i-in-list", "send": "i"},
        {"name": "open-core", "send": "j<Enter>", "wait": "compiling 12 files"},
        {"name": "i-in-filter-bar", "send": "<Tab>/i", "wait": "/ i"},
        {"name": "filter-closed", "send": "<Esc><Tab>"},
        {"name": "help-then-i", "send": "?i", "wait": "KEYBOARD"},
        {"name": "help-closed", "send": "<Esc>", "wait_not": "KEYBOARD"},
        {"name": "fullscreen", "send": "<Enter>", "wait": "PAGE"},
        {"name": "interactive-on", "send": "i", "wait": "INTERACTIVE"},
        {"name": "j-is-typed", "send": "j", "wait": "┃  j"},
        {"name": "esc", "send": "<Esc>", "wait_not": "INTERACTIVE"},
        {"name": "j-scrolls-again", "send": "jk"},
        {"name": "back-to-split", "send": "<Esc>", "wait": "full screen|FULLSCREEN"},
        {"name": "interactive-on-in-split", "send": "i", "wait": "INTERACTIVE"},
        {"name": "interactive-off", "send": "<Esc>", "wait_not": "INTERACTIVE"},
        {"name": "task-done", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "i-on-done-task", "send": "i"},
        *QUIT,
    ],
    plans=with_pid(GATED),
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

RETRY_PID = with_pid(RETRY)

write(
    "rerun-retry-native",
    "`rerun-retry` on independent tasks: `docs` fails (the selection is on it), `R` retries it in place (a fresh terminal, nothing cached; it fails again), the gate it waits for is opened, `R` retries it and it passes, `R` on a task that passed does nothing, `r` reruns every task (held by closed gates, so the running state shows; `r` and `R` do nothing while it runs), then everything finishes. The harness also records what each step leaves in `.vis/` and which task processes survive.",
    [
        {"name": "failed", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "retry-fails-again", "send": "R", "sleep": 1.0, "wait": "Completed"},
        {"name": "fixed", "release": ["fix"]},
        {"name": "retry-passes", "send": "R", "sleep": 1.0, "wait": "Completed"},
        {"name": "retry-on-passed", "send": "R", "sleep": 0.4},
        {"name": "rerun-held", "close": ["core", "utils", "docs", "app"], "send": "r", "wait": "Running target", "quiet": 0.5},
        {"name": "keys-while-running", "send": "rR"},
        {"name": "rerun-done", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=RETRY_PID,
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "retry-view-native",
    "What a retry leaves on screen: the retried row runs (the spinner, no duration), the panel of the retried task shows its output replaced at the first chunk, the footer and the counts while it runs, and the row's duration after it (the retry's result has none). The retry is held by a gate so the running state can be looked at; `r` and `R` do nothing while it runs.",
    [
        {"name": "failed", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "open-output", "send": "<Enter>", "wait": "full screen"},
        {"name": "close-gate", "close": ["docs"], "send": "<Esc>R", "wait": "Running target", "quiet": 0.5},
        {"name": "keys-while-retry", "send": "rR"},
        {"name": "retry-done", "release": ["docs", "fix"], "wait": "Completed"},
        {"name": "list-after", "send": "<Esc><Tab>"},
        *QUIT,
    ],
    plans=RETRY_PID,
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "rerun-state-native",
    "What survives `r`: the store resets the rows, counts, outputs and the view (back to the list) and keeps the selection, the pins, the filters and which panel has the focus; `r` works from the split view and from a filter. Held by closed gates so the state right after `r` is on screen.",
    [
        {"name": "done", "release": ["core", "utils", "docs", "app"], "wait": "Completed"},
        {"name": "pin-and-filter", "send": "1F", "wait": "\\[failed\\]"},
        {"name": "open", "send": "<Enter>", "wait": "full screen"},
        {"name": "rerun-from-split", "close": ["core", "utils", "docs", "app"], "send": "r", "wait": "Running target", "quiet": 0.5},
        {"name": "status-filter-off", "send": "FFF", "wait": "total"},
        {"name": "done-again", "release": ["core", "utils", "docs", "app", "fix"], "wait": "Completed"},
        *QUIT,
    ],
    plans=RETRY_PID,
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "cached-rerun-native",
    "`cached-rerun` on the fixture the native view answers: every task hits the cache (a plain run filled it), the panel of one is opened and closed, `r` reruns and every task hits again; nothing is written to the cache by either run, and the summary is rewritten by the rerun.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open-output", "send": "j<Enter>", "wait": "full screen"},
        {"name": "back", "send": "<Tab><Esc>", "wait": "OUTPUT"},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40", "80x24"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-twice-native",
    "`r` twice: the exit summary is printed once for every start of the run (the first and each rerun), because every start of the run subscribes the exit summary to the same view again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "rerun-1", "send": "r", "sleep": 1.0, "wait": "Completed"},
        {"name": "rerun-2", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-cache-native",
    "Tasks that ran on a terminal are never looked up again: a plain run fills the cache while the view is open, and the rerun runs every task anyway (the executor turned the cache off for the task objects themselves), where a task that was a hit would hit.",
    [
        {"name": "done", "release": ALL_GATES, "wait": "Completed"},
        {"name": "fill-cache", "pre": [{"argv": ["run", "build"]}], "quiet": 0.5},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    plans=with_pid(GATED),
    static_config=STATIC,
    track_files=True,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "rerun-files-native",
    "A rerun keys every task from the files as they are then: a file that every key covers (`.env` of the root) and a file of one project change while the view of cache hits is open, and `r` runs the tasks whose key changed and replays the others.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "touch-core", "write": [{"path": "packages/core/notes.txt", "text": "changed\n"}], "quiet": 0.3},
        {"name": "rerun-core", "send": "r", "sleep": 1.0, "wait": "Completed", "release": ["core"]},
        {"name": "touch-env", "write": [{"path": ".env", "text": "A=1\n"}], "quiet": 0.3},
        {"name": "rerun-all", "send": "r", "sleep": 1.0, "wait": "Completed", "release": ALL_GATES},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40", "80x24"],
    **{**CACHED, "plans": with_pid(GATED)},
)


# Slice 10, row 8: a hit that holds outputs and is found only when a task starts (every task of a rerun is looked up as it starts).
# The view starts on hits whose entries hold no outputs (the tasks made none); while it is open a file of `core` changes and a plain
# run makes `core` again with the gate `emit` open, so its new entry holds `dist`; a step overwrites the file, and `r` must restore it
# (Node) instead of running `core` (which would wait for its gate).
EMIT = {name: [{"emit": "dist/out.txt", "text": f"{name}: built\n", "when": "emit"}, *plan] for name, plan in GATED.items()}
OUTPUTS_CONFIG = static_config(', tasks: { build: { outputs: ["{projectRoot}/dist"] } }')

write(
    "rerun-outputs-native",
    "A rerun looks every task up as it starts, and a hit that holds outputs restores them between its start and its end (nothing runs): `core`'s key changes while the view is open, a plain run stores its entry with `dist`, a step overwrites the file and changes `docs`, and `r` puts the file back and replays `core` at once, with no gate needed, while `docs` runs behind its gate.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "arm", "write": [{"path": ".gates/emit", "text": ""}], "quiet": 0.3},
        {"name": "touch-core", "write": [{"path": "packages/core/notes.txt", "text": "changed\n"}], "quiet": 0.3},
        {"name": "fill-cache", "pre": [{"argv": ["run", "build"]}], "quiet": 0.5},
        {"name": "overwrite", "write": [{"path": "packages/core/dist/out.txt", "text": "stale\n"}], "quiet": 0.3},
        {"name": "touch-docs", "write": [{"path": "packages/docs/notes.txt", "text": "changed\n"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "docs:build +…", "quiet": 0.3},
        {"name": "release-docs", "release": ["docs"], "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    track_paths=["packages/core/dist"],
    sizes=["120x40", "80x24"],
    **{**CACHED, "plans": EMIT, "static_config": OUTPUTS_CONFIG},
)


ROW8 = [
    {"name": "cached", "wait": "Completed"},
    {"name": "arm", "write": [{"path": ".gates/emit", "text": ""}], "quiet": 0.3},
    {"name": "touch-core", "write": [{"path": "packages/core/notes.txt", "text": "changed\n"}], "quiet": 0.3},
    {"name": "fill-cache", "pre": [{"argv": ["run", "build"]}], "quiet": 0.5},
]

write(
    "rerun-outputs-corrupt-native",
    "A restore that fails (the archive of the entry is not one) is no error: the tree stays as it was, `core` is a hit and is not run again, and nothing shows it but the files.",
    [
        *ROW8,
        {"name": "corrupt", "corrupt_archives": True, "write": [{"path": "packages/core/dist/out.txt", "text": "stale\n"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    track_paths=["packages/core/dist"],
    sizes=["120x40"],
    **{**CACHED, "plans": EMIT, "static_config": OUTPUTS_CONFIG},
)

EMIT_NESTED = {name: [{"emit": "out/dist/out.txt", "text": f"{name}: built\n", "when": "emit"}, *plan] for name, plan in GATED.items()}

write(
    "rerun-outputs-refused-native",
    "A restore that is refused (a directory above the outputs is a link that leaves the workspace) touches nothing: `core` is a hit, the files behind the link are as they were, and nothing is run.",
    [
        *ROW8,
        {
            "name": "link",
            "symlinks": [{"path": "packages/core/out", "target": "../../../outside/out", "move": True}],
            "write": [{"path": "../outside/out/dist/out.txt", "text": "stale\n"}],
            "quiet": 0.3,
        },
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "Completed"},
        {"name": "open-core", "send": "<Down><Enter>", "wait": "core: done"},
        {"name": "back", "send": "<Esc><Esc>", "quiet": 0.5},
        *QUIT,
    ],
    track_files=True,
    track_paths=["../outside"],
    sizes=["120x40"],
    **{**CACHED, "plans": EMIT_NESTED, "static_config": static_config(', tasks: { build: { outputs: ["{projectRoot}/out/dist"] } }')},
)


write(
    "rerun-outputs-locked-native",
    "A restore that cannot take its locks (the directory of the locks is a file) is no hit: Node runs the task instead of reporting one whose outputs are missing, so `core` waits for its gate, runs, and leaves its own files.",
    [
        *ROW8,
        {"name": "block", "block_locks": True, "write": [{"path": "packages/core/dist/out.txt", "text": "stale\n"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.0, "wait": "core:build +…", "quiet": 0.3},
        {"name": "open-core", "send": "<Down><Enter>", "wait": "core: compiling"},
        {"name": "back", "send": "<Esc><Esc>", "quiet": 0.5},
        {"name": "release-core", "release": ["core"], "wait": "Completed"},
        {"name": "open-core-done", "send": "<Enter>", "wait": "cache restore skipped"},
        {"name": "back-done", "send": "<Esc><Esc>", "quiet": 0.5},
        *QUIT,
    ],
    track_files=True,
    track_paths=["packages/core/dist"],
    sizes=["120x40"],
    **{**CACHED, "plans": EMIT, "static_config": OUTPUTS_CONFIG},
)


# Slice 10, rows 14 and 15: what the environment of a task on a pty holds, and how old the text in a panel is.
DUMPENV = {name: [{"dumpenv": True}, *plan] for name, plan in GATED.items()}

write(
    "task-env-native",
    "The environment every task gets on its pty, written to `.env-dump/` by the task itself (`dumpenv`): `SHELL` when the environment of the run has none, and every other variable Node's pty child adds or drops.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    track_paths=[".env-dump"],
    sizes=["120x40"],
    plans=DUMPENV,
    static_config=STATIC,
    **NATIVE,
)

write(
    "task-env-shell-native",
    "`task-env-native` with `SHELL` in the environment of the run: the task gets that value, not the one of the user database.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        *QUIT,
    ],
    track_files=True,
    track_paths=[".env-dump"],
    sizes=["120x40"],
    env={"SHELL": "/custom/sh"},
    plans=DUMPENV,
    static_config=STATIC,
    **NATIVE,
)


# Slice 10, row 10: what a task prints that the terminal buffer interprets or the text layer normalises.
CONTROLS = {
    "app:build": [
        {"out": "app: nfd e\u0301 a\u030a o\u0308 end"},
        {"out": "app: nfc \u00e9 \u00e5 \u00f6 \uac00 end"},
        {"out": "app: mixed caf\u0065\u0301 na\u0131\u0308ve \u212b \u00c5 end"},
        {"out": "app: zero-width a\u200bb\u2060c\ufeffd\u00ade\u200ef end"},
        {"out": "app: bidi a\u202eb\u2066c\u2069 end"},
        {"wait": "app"},
        {"out": "app: done"},
    ],
    "core:build": [
        {"out": "core: tabs a\tb\tc\td"},
        {"out": "core: tab-at-stop 1234567\tX"},
        {"out": "core: bell \u0007 soh \u0001 stx \u0002 etx \u0003 eot \u0004 so \u000e si \u000f end"},
        {"out": "core: backspace abc\b\bXY"},
        {"out": "core: carriage hello\rHE"},
        {"out": "core: form \u000c vertical \u000b feed end"},
        {"out": "core: del a\u007fb end"},
        {"wait": "core"},
        {"out": "core: done"},
    ],
    "docs:build": [
        {"out": "docs: before"},
        {"out": "docs: c1 ind a\u0084b nel c\u0085d ri e\u008df end"},
        {"out": "docs: c1 csi g\u009b1mh end"},
        {"wait": "docs"},
        {"out": "docs: done"},
    ],
    "utils:build": [
        {"out": "utils: before"},
        {"out": "utils: dcs \u0090abc\u009c after-dcs"},
        {"out": "utils: osc \u009dabc\u009c after-osc"},
        {"out": "utils: sos \u0098abc\u009c pm \u009eabc\u009c apc \u009fabc\u009c end"},
        {"wait": "utils"},
        {"out": "utils: done"},
    ],
}

write(
    "task-output-controls-native",
    "A task prints tabs, control characters, C1 controls and decomposed text: the panel and the exit summary show what Node's terminal buffer and text layer make of them (one task for each kind, so that a control string that swallows the rest ends only its own output).",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "open-app", "send": "<Enter>", "wait": "app: nfd"},
        {"name": "back-app", "send": "<Esc><Esc>", "quiet": 0.4},
        {"name": "open-core", "send": "<Down><Enter>", "wait": "core: tabs"},
        {"name": "fullscreen-core", "send": "<Enter>", "wait": "core: tabs", "quiet": 0.4},
        {"name": "back-core", "send": "<Esc><Esc><Esc>", "quiet": 0.4},
        {"name": "open-docs", "send": "<Down><Enter>", "wait": "docs: before"},
        {"name": "back-docs", "send": "<Esc><Esc>", "quiet": 0.4},
        {"name": "open-utils", "release": ["app"], "send": "<Down><Enter>", "wait": "utils: before"},
        {"name": "back-utils", "send": "<Esc><Esc>", "quiet": 0.4},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        *QUIT,
    ],
    sizes=["120x40", "80x24"],
    plans=CONTROLS,
    static_config=STATIC,
    **NATIVE,
)


# Slice 10, row 3: a filter text wider than the panel, and what Backspace removes of it.
write(
    "filter-long-cached",
    "The text filter with more text than the bar is wide (the bar wraps onto more rows), Backspace over it, a letter with a combining mark (Backspace takes the mark, as Node's UTF-16 unit is) and wide letters. An emoji is typed but not deleted again: Node's Backspace takes half of it and leaves a broken character, which the native bar does not reproduce.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open", "send": "/", "wait": "/ "},
        {"name": "fits", "send_together": "abcdefghij" * 3, "wait": "abcdefghijabcdefghijabcdefghij"},
        {"name": "one-row-more", "send_together": "klmnopqrst" * 6, "wait": "klmnopqrst"},
        {"name": "many-rows", "send_together": "0123456789" * 15, "wait": "0123456789"},
        {"name": "bs-three", "send": "<BS><BS><BS>"},
        {"name": "bs-many", "send": "<BS>" * 40},
        {"name": "emoji", "send_together": "\U0001F600", "wait": "\U0001F600"},
        {"name": "combining", "send_together": "e\u0301", "quiet": 0.5},
        {"name": "combining-bs", "send": "<BS>"},
        {"name": "wide", "send_together": "\u65e5\u672c\u8a9e\u30c6\u30ad\u30b9\u30c8" * 8},
        {"name": "wide-bs", "send": "<BS><BS><BS>"},
        {"name": "leave", "send": "<Esc>"},
        *QUIT,
    ],
    sizes=["120x40", "80x24", "100x30"],
    **CACHED,
)


# Slice 10, rows 5 and 7: resizes into short terminals with the help popup open, and a popup scrolled to its end and then enlarged
# (the popup is a scroll view in the layout tree, as in Node), and views that start in a terminal so short that the popup's window is
# two rows or fewer.
write(
    "help-short-cached",
    "The help popup open while the terminal is resized to 13 rows and fewer (its window is two rows or fewer there: which lines it shows) and back.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "rows-14", "resize": "80x14", "sleep": 0.4},
        {"name": "rows-13", "resize": "80x13", "sleep": 0.4},
        {"name": "rows-12", "resize": "80x12", "sleep": 0.4},
        {"name": "rows-11", "resize": "80x11", "sleep": 0.4},
        {"name": "rows-10", "resize": "80x10", "sleep": 0.4},
        {"name": "scroll-at-10", "send": "jjj", "sleep": 0.3},
        {"name": "rows-13-again", "resize": "80x13", "sleep": 0.4},
        {"name": "scroll-at-13", "send": "jjjj", "sleep": 0.3},
        {"name": "rows-16", "resize": "80x16", "sleep": 0.4},
        {"name": "rows-24", "resize": "80x24", "sleep": 0.4},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["80x24", "120x40", "100x30"],
    **CACHED,
)

write(
    "help-scroll-resize-cached",
    "The help popup scrolled to its end in a short terminal and then enlarged (its scroll offset against the bigger window), shrunk again, and scrolled past the end.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "resize-short", "resize": "80x16", "sleep": 0.4},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "to-end", "send": "<End>", "sleep": 0.3},
        {"name": "enlarge-80x24", "resize": "80x24", "sleep": 0.4},
        {"name": "enlarge-80x30", "resize": "80x30", "sleep": 0.4},
        {"name": "enlarge-120x50", "resize": "120x50", "sleep": 0.4},
        {"name": "shrink-80x16", "resize": "80x16", "sleep": 0.4},
        {"name": "page-down-at-end", "send": "<PgDn><PgDn>", "sleep": 0.3},
        {"name": "home", "send": "<Home>", "sleep": 0.3},
        {"name": "shrink-80x12", "resize": "80x12", "sleep": 0.4},
        {"name": "end-at-12", "send": "<End>", "sleep": 0.3},
        {"name": "enlarge-80x24-again", "resize": "80x24", "sleep": 0.4},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["120x40", "100x30"],
    **CACHED,
)

write(
    "help-short-start-cached",
    "A view that starts in a terminal of 13, 12 and 10 rows and opens the help popup there: its window of two rows, one and none, scrolled and closed.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "down", "send": "jjj", "sleep": 0.3},
        {"name": "end", "send": "<End>", "sleep": 0.3},
        {"name": "up", "send": "k", "sleep": 0.3},
        {"name": "home", "send": "<Home>", "sleep": 0.3},
        {"name": "enlarge", "resize": "80x24", "sleep": 0.4},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        *QUIT,
    ],
    sizes=["80x13", "80x12", "80x10", "100x13"],
    **CACHED,
)

write(
    "quit-sizes-cached",
    "The quit dialog where it is shorter than its nine rows (a terminal of 10, 11 and 12 rows: it is at most four fifths of the height), cancelled and opened again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "quit-open", "send": "q", "wait": "Exiting in"},
        {"name": "cancel", "send": "x", "sleep": 0.4},
        *QUIT,
    ],
    sizes=["80x10", "80x11", "80x12"],
    **CACHED,
)

write(
    "dialogs-remount-cached",
    "The help popup scrolled to its end and the quit dialog part way through its countdown, while a resize crosses the width at which the side by side layout becomes the stacked one (100 columns): whether the dialogs start again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "split", "send": "<Enter>", "sleep": 0.5},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "end", "send": "<End>", "sleep": 0.3},
        {"name": "cross-to-stacked", "resize": "90x40", "sleep": 0.5},
        {"name": "help-close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "quit-open", "send": "q", "wait": "Exiting in"},
        {"name": "countdown", "sleep": 1.3},
        {"name": "cross-to-side", "resize": "120x40", "wait": "Exiting in 3", "sleep": 0.1},
        {"name": "cancel", "send": "x", "sleep": 0.4},
        *QUIT,
    ],
    sizes=["120x40"],
    **CACHED,
)

write(
    "help-narrow-native",
    "The help popup open while the terminal is resized to widths below its own (56 columns and below), with the tasks still running (no duration in the title): its two-column rows wrap as they do at the widths it has, and the popup shrinks with the terminal.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "help", "send": "?", "wait": "KEYBOARD SHORTCUTS"},
        {"name": "cols-56", "resize": "56x30", "sleep": 0.5},
        {"name": "cols-50", "resize": "50x30", "sleep": 0.5},
        {"name": "cols-46", "resize": "46x30", "sleep": 0.5},
        {"name": "end-46", "send": "<End>", "sleep": 0.3},
        {"name": "cols-42", "resize": "42x24", "sleep": 0.5},
        {"name": "home-42", "send": "<Home>", "sleep": 0.3},
        {"name": "cols-40", "resize": "40x16", "sleep": 0.5},
        {"name": "cols-100", "resize": "100x30", "sleep": 0.5},
        {"name": "close", "send": "?", "wait_not": "KEYBOARD SHORTCUTS"},
        {"name": "finish", "release": ["core", "app"], "wait": "Completed"},
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "quit-narrow-native",
    "The quit dialog opened after the terminal was resized to 41 columns, with the tasks still running (no duration in the title): its footer wraps below 42 columns; cancelled each time.",
    [
        {"name": "ready", "release": ["utils", "docs"], "wait": "✓.*utils:build", "sleep": 0.3},
        {"name": "cols-41", "resize": "41x24", "sleep": 0.5},
        {"name": "quit-41", "send": "q", "wait": "Exiting in"},
        {"name": "cancel-41", "send": "x", "sleep": 0.5},
        {"name": "back", "resize": "80x24", "sleep": 0.5},
        *QUIT,
    ],
    plans=LONG,
    static_config=STATIC,
    sizes=["120x40", "80x24"],
    **NATIVE,
)

# Slice 10, row 2: the exit summary of a view that was left at another size than it started at.
write(
    "summary-narrow-cached",
    "A view of hits resized to a terminal narrower than the lines of its exit summary before it is left: the summary is wrapped to the width the terminal has then.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "narrow-and-quit", "resize": "42x24", "sleep": 0.4, "send_raw": ["q", 0.4, "q"], "wait_exit": True},
    ],
    sizes=["120x40", "80x24"],
    **CACHED,
)

write(
    "summary-narrow-native",
    "A run that executes tasks, resized to a terminal narrower than the lines of its exit summary (a long task output among them) while it goes and left there.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "narrow", "resize": "42x24", "sleep": 0.4},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        *QUIT,
    ],
    sizes=["120x40", "80x24"],
    plans={**GATED, "core:build": [{"out": "core: a very long line of output that is certainly wider than the forty-two columns of the terminal the run ends in"}, {"wait": "core"}, {"out": "core: done"}]},
    static_config=STATIC,
    **NATIVE,
)


# Slice 10, row 12: a task whose key cannot be made again at a rerun (an input that cannot be read any more).
write(
    "rerun-key-files-native",
    "A project that has no input file left (its directory is still there, empty, so its task could run) when `r` keys the tasks again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "remove-core", "remove": ["packages/core/package.json"], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.5, "quiet": 0.6},
        {"name": "release", "release": ALL_GATES, "sleep": 1.0, "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-key-name-native",
    "A file whose name is no UTF-8 text appears in a project while the view is open, and `r` keys the tasks again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "odd-name", "odd_names": [{"directory": "packages/core", "bytes": "bad\xff\xfename.txt"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.5, "quiet": 0.6},
        {"name": "release", "release": ALL_GATES, "sleep": 1.0, "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-key-global-native",
    "A file every key covers (`.env` of the root) cannot be read any more when `r` keys the tasks again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "env", "write": [{"path": ".env", "text": "A=1\n"}], "quiet": 0.3},
        {"name": "unreadable", "chmod": [{"path": ".env", "mode": "000"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.5, "quiet": 0.6},
        {"name": "readable", "chmod": [{"path": ".env", "mode": "644"}], "quiet": 0.3},
        {"name": "release", "release": ALL_GATES, "sleep": 1.0, "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-key-dir-native",
    "A directory of a project cannot be read any more when `r` keys the tasks again.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "dir", "write": [{"path": "packages/core/sub/a.txt", "text": "a\n"}], "quiet": 0.3},
        {"name": "unreadable", "chmod": [{"path": "packages/core/sub", "mode": "000"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.5, "quiet": 0.6},
        {"name": "readable", "chmod": [{"path": "packages/core/sub", "mode": "755"}], "quiet": 0.3},
        {"name": "release", "release": ALL_GATES, "sleep": 1.0, "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)

write(
    "rerun-key-native",
    "A file that a task's key covers cannot be read any more when `r` keys the tasks again: what the view shows and what the run leaves.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "touch-core", "write": [{"path": "packages/core/notes.txt", "text": "changed\n"}], "quiet": 0.3},
        {"name": "unreadable", "chmod": [{"path": "packages/core/notes.txt", "mode": "000"}], "quiet": 0.3},
        {"name": "rerun", "send": "r", "sleep": 1.5, "quiet": 0.6},
        {"name": "readable", "chmod": [{"path": "packages/core/notes.txt", "mode": "644"}], "quiet": 0.3},
        {"name": "release", "release": ALL_GATES, "sleep": 1.0, "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    **{**CACHED, "plans": with_pid(GATED)},
)


# Slice 10, row 10 (review): what an open colour does at a line break, and SGR parameters with colons and empty places.
COLOURS = {
    **GATED,
    "core:build": [
        {"out": "core: \u001b[31mred one"},
        {"out": "core: red two\u001b[0m plain"},
        {"out": "core: \u001b[1mbold\nstill bold\u001b[22m not"},
        {"out": "core: \u001b[1;31mA\u001b[4:0mB after colon-reset"},
        {"out": "core: \u001b[1mA\u001b[;31mB empty-first\u001b[0m"},
        {"out": "core: \u001b[32;mC empty-last\u001b[0m"},
        {"out": "core: \u001b[38:2::1:2:3mX truecolor-colons\u001b[0m"},
        {"out": "core: \u001b[38;2;10;20;30mY truecolor\u001b[0m"},
        {"out": "core: \u001b[mreset-empty \u001b[1;m"},
        {"wait": "core"},
        {"out": "core: done"},
    ],
}

write(
    "task-output-colours-native",
    "A task leaves a colour open at a line break and writes SGR sequences with colons and empty parameters: the panel's styles.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        {"name": "open-core", "send": "<Down><Enter>", "wait": "core: done"},
        {"name": "back", "send": "<Esc><Esc>", "quiet": 0.4},
        *QUIT,
    ],
    sizes=["120x40"],
    plans=COLOURS,
    static_config=STATIC,
    **NATIVE,
)


# Slice 10, rows 4 and 11: what the input layer makes of a paste, of kitty keyboard reports, of two requests in one read and of an Esc that
# is followed by a key a moment later.
ESC = "\u001b"
PASTE = lambda text: f"{ESC}[200~{text}{ESC}[201~"

write(
    "input-paste-cached",
    "Bracketed paste into the filter bar and into the list: the text arrives whole (as one input), with the keys it holds (`q`, `?`, `r`, a newline) typed and not acted on.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open", "send": "/", "wait": "/ "},
        {"name": "paste", "send_raw": [PASTE("hello world")], "wait": "hello world"},
        {"name": "paste-keys", "send_raw": [PASTE("aqb?rRc")], "quiet": 0.5},
        {"name": "paste-newline", "send_raw": [PASTE("x\ny")], "quiet": 0.5},
        {"name": "paste-escape", "send_raw": [PASTE(f"p{ESC}[Aq")], "quiet": 0.5},
        {"name": "paste-empty", "send_raw": [PASTE("")], "quiet": 0.4},
        {"name": "paste-in-two", "send_raw": [f"{ESC}[200~first ", 0.05, f"second{ESC}[201~"], "quiet": 0.5},
        {"name": "leave", "send": "<Esc>"},
        {"name": "list-paste-j", "send_raw": [PASTE("jjj")], "quiet": 0.5},
        {"name": "list-paste-q", "send_raw": [PASTE("q")], "quiet": 0.5},
        {"name": "list-paste-r", "send_raw": [PASTE("r")], "quiet": 0.5},
        {"name": "list-paste-help", "send_raw": [PASTE("?")], "quiet": 0.5},
        {"name": "list-keys-after", "send": "j", "quiet": 0.4},
        *QUIT,
    ],
    sizes=["120x40", "80x24"],
    **CACHED,
)

write(
    "input-kitty-cached",
    "Kitty keyboard reports (`CSI code ; modifiers u`) in the list and in the filter bar: which ones Node takes as keys and which it drops.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "kitty-j", "send_raw": [f"{ESC}[106u"], "quiet": 0.4},
        {"name": "kitty-down", "send_raw": [f"{ESC}[1;1B{ESC}[1;1A"], "quiet": 0.4},
        {"name": "kitty-shift-j", "send_raw": [f"{ESC}[106;2u"], "quiet": 0.4},
        {"name": "kitty-ctrl-a", "send_raw": [f"{ESC}[97;5u"], "quiet": 0.4},
        {"name": "kitty-slash", "send_raw": [f"{ESC}[47u"], "wait": "/ ", "quiet": 0.4},
        {"name": "kitty-text", "send_raw": [f"{ESC}[97u{ESC}[98u{ESC}[99;1u"], "quiet": 0.5},
        {"name": "kitty-text-shift", "send_raw": [f"{ESC}[100;2u{ESC}[101;2:3u"], "quiet": 0.5},
        {"name": "kitty-release", "send_raw": [f"{ESC}[102;1:3u"], "quiet": 0.5},
        {"name": "kitty-backspace", "send_raw": [f"{ESC}[127u"], "quiet": 0.5},
        {"name": "kitty-text-field", "send_raw": [f"{ESC}[97;1;98:99u"], "quiet": 0.5},
        {"name": "kitty-escape", "send_raw": [f"{ESC}[27u"], "quiet": 0.5},
        {"name": "kitty-q", "send_raw": [f"{ESC}[113u"], "wait": "Exiting in"},
        {"name": "kitty-cancel", "send_raw": [f"{ESC}[120u"], "wait_not": "Exiting in"},
        {"name": "kitty-enter", "send_raw": [f"{ESC}[13u"], "quiet": 0.5},
        {"name": "kitty-esc-back", "send_raw": [f"{ESC}[27u"], "quiet": 0.5},
        *QUIT,
    ],
    sizes=["120x40"],
    **CACHED,
)

write(
    "input-esc-cached",
    "An Escape that is followed by a key a moment later in another read (not the same write): two keys in Node, and what the bytes of one write are.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open", "send": "/", "wait": "/ "},
        {"name": "text", "send": "ab"},
        {"name": "esc-then-j-5ms", "send_raw": [ESC, 0.005, "j"], "quiet": 0.5},
        {"name": "filter-again", "send": "/", "wait": "/ "},
        {"name": "esc-then-j-60ms", "send_raw": [ESC, 0.06, "j"], "quiet": 0.5},
        {"name": "filter-again2", "send": "/", "wait": "/ "},
        {"name": "text2", "send": "cd"},
        {"name": "esc-j-one-write", "send_raw": [f"{ESC}j"], "quiet": 0.5},
        {"name": "esc-esc", "send_raw": [f"{ESC}{ESC}"], "quiet": 0.5},
        {"name": "esc-then-q-60ms", "send_raw": [ESC, 0.06, "q"], "quiet": 0.5},
        {"name": "cancel", "send": "x", "wait_not": "Exiting in"},
        *QUIT,
    ],
    sizes=["120x40"],
    **CACHED,
)

write(
    "input-requests-native",
    "Two rerun requests in one read (an `r`, an escape sequence, an `r`) once the run is over: whether Node runs the tasks once or twice.",
    [
        {"name": "done", "release": ALL_GATES, "wait": "Completed"},
        {"name": "two-requests", "send_raw": [f"r{ESC}[Ar"], "sleep": 1.2, "wait": "Completed", "quiet": 0.6},
        {"name": "one-request", "send_raw": ["r"], "sleep": 1.0, "wait": "Completed", "quiet": 0.6},
        {"name": "capital-then-small", "send_raw": [f"R{ESC}[Br"], "sleep": 1.2, "wait": "Completed", "quiet": 0.6},
        *QUIT,
    ],
    track_files=True,
    sizes=["120x40"],
    plans=with_pid(GATED),
    static_config=STATIC,
    **NATIVE,
)


write(
    "input-ime-cached",
    "Text above U+00FF (an input method's composition) is held by Node for 50 ms and flushed before any other input: in the filter bar the text is the same, and against the quit dialog's 200 ms the key arrives 50 ms later.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "open", "send": "/", "wait": "/ "},
        {"name": "two-chunks", "send_raw": ["\u65e5", 0.01, "\u672c"], "quiet": 0.5},
        {"name": "then-bs", "send_raw": ["\u8a9e", 0.01, "\u007f"], "quiet": 0.5},
        {"name": "then-key", "send_raw": ["\u30c6", 0.01, "x"], "quiet": 0.5},
        {"name": "ime-then-ascii-together", "send_raw": ["\u30ad\u30b9x"], "quiet": 0.5},
        {"name": "leave", "send": "<Esc>"},
        {"name": "quit-and-ime-inside-200ms", "send_raw": ["q", 0.175, "\u65e5"], "quiet": 0.5},
        {"name": "quit-dialog-after", "send": "x", "wait_not": "Exiting in", "quiet": 0.3},
        {"name": "quit-and-ime-inside-200ms-again", "send_raw": ["q", 0.175, "\u65e5"], "quiet": 0.5},
        {"name": "quit-dialog-after-2", "send": "x", "wait_not": "Exiting in", "quiet": 0.3},
        *QUIT,
    ],
    sizes=["120x40"],
    **CACHED,
)


# Slice 10, row 2: the exit summary at many widths (Node only: a view that starts this narrow is Node's). The corpus of
# `tests/fixtures/summary_width_corpus.json` is made from these captures.
SUMMARY_WIDTHS = [40, 41, 42, 44, 46, 48, 50, 51, 52, 53, 54, 56, 58, 60, 62, 64, 66, 70, 76, 80]

write(
    "summary-widths-cached",
    "The exit summary of a view of hits that was started at each of these widths.",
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
    sizes=[f"{width}x24" for width in SUMMARY_WIDTHS],
)

write(
    "summary-widths-failed",
    "The exit summary of a run with a failed task that was started at each of these widths.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ["docs"], "wait": "✖.*docs:build"},
        {"name": "finish", "release": ["core", "utils", "app"], "wait": "Completed"},
        *QUIT,
    ],
    sizes=[f"{width}x24" for width in [40, 44, 48, 52, 56, 60, 64, 70]],
    plans=FAIL,
    static_config=STATIC,
    **NATIVE,
)


# Slice 7, part 1: the config keys on runs the earlier slices left to Node (a view of cache hits with `tui.autoExit` or
# `run.quietOnSuccess`) and what they do beside `r`, `R` and a key; `--output-style` for a terminal run.
CACHED_Q3 = {**CACHED, "static_config": static_config(", run: { quietOnSuccess: true }")}
CACHED_A2 = {**CACHED, "static_config": static_config(", tui: { autoExit: 2 }")}
CACHED_A3 = {**CACHED, "static_config": static_config(", tui: { autoExit: 3 }")}

write(
    "auto-exit-cached-native",
    "`tui.autoExit = 2` on a run of cache hits: the quit dialog is open from the first frame the run is over, counts down from 2 and the view closes after 2 seconds.",
    [
        {"name": "dialog", "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    sizes=["80x24", "120x40"],
    **CACHED_A2,
)

write(
    "auto-exit-keys-native",
    "`tui.autoExit = 3` on a run of cache hits and what a key and `r` do to the countdown: a key cancels it and the dialog does not come back by itself, `r` runs the tasks again and the dialog opens again from 3 when they are done, `q` opens the dialog that counts from the same 3.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "settle", "sleep": 0.5},
        {"name": "stay", "send": "x", "wait_not": "Exiting in"},
        {"name": "idle-past-countdown", "sleep": 3.6},
        {"name": "rerun", "send": "r", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "settle-again", "sleep": 0.5},
        {"name": "stay-again", "send": "x", "wait_not": "Exiting in"},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in 3"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    sizes=["120x40", "80x24"],
    **CACHED_A3,
)

write(
    "auto-exit-retry-native",
    "`tui.autoExit = 2` on a run with a failed task: no countdown while the run holds a failure, `R` runs the failed task again and, when it passes, the dialog opens again from 2 and the view closes.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ALL_GATES, "wait": "Completed"},
        {"name": "still-open-after-3s", "sleep": 3.0},
        {"name": "retry", "release": ["fix"], "send": "R", "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans=RETRY,
    static_config=static_config(", tui: { autoExit: 2 }"),
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "auto-exit-forms-native",
    "`tui.autoExit = true` is 3 seconds.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    sizes=["80x24"],
    **{**CACHED, "static_config": static_config(", tui: { autoExit: true }")},
)

write(
    "auto-exit-false-quiet-native",
    "`tui.autoExit = false` beside `run.quietOnSuccess = true`: the explicit key wins, so no countdown is armed, and the exit summary is still quiet.",
    [
        {"name": "cached", "wait": "Completed"},
        {"name": "idle", "sleep": 3.5},
        *QUIT,
    ],
    sizes=["80x24"],
    **{**CACHED, "static_config": static_config(", tui: { autoExit: false }, run: { quietOnSuccess: true }")},
)

write(
    "quiet-on-success-cached-native",
    "`run.quietOnSuccess = true` on a run of cache hits: the dialog is open from the first frame with 3 seconds and the exit summary leaves out the tasks' output.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    sizes=["80x24", "120x40"],
    **CACHED_Q3,
)

write(
    "quiet-rerun-native",
    "`run.quietOnSuccess = true` on a run of cache hits, stayed in and run again: both exit summaries are quiet, and the countdown opens again from 3 after `r`.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "settle", "sleep": 0.5},
        {"name": "stay", "send": "x", "wait_not": "Exiting in"},
        {"name": "rerun", "send": "r", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    sizes=["120x40", "80x24"],
    **CACHED_Q3,
)

write(
    "quiet-on-success-failed-native",
    "`run.quietOnSuccess = true` with a failed task: no countdown, the view stays open, and the exit summary leaves out every output, the failed task's too.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ALL_GATES, "wait": "Completed"},
        {"name": "still-open-after-3s", "sleep": 3.5},
        *QUIT,
    ],
    plans=FAIL,
    static_config=static_config(", run: { quietOnSuccess: true }"),
    sizes=["120x40", "80x24"],
    **NATIVE,
)

write(
    "output-style-quiet-native",
    "`--output-style=quiet` on a terminal run: the view is as without it (no countdown), the exit summary leaves out the tasks' output.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "all-done", "release": ALL_GATES, "wait": "Completed"},
        *QUIT,
    ],
    plans=GATED,
    static_config=STATIC,
    sizes=["120x40", "80x24"],
    **{**NATIVE, "argv": ["run", "build", "--output-style=quiet"]},
)

write(
    "output-style-cached-native",
    "`--output-style=QUIET` (any case) on a run of cache hits: the exit summary is quiet, nothing else changes.",
    [
        {"name": "cached", "wait": "Completed"},
        *QUIT,
    ],
    sizes=["80x24", "120x40"],
    **{**CACHED, "argv": ["run", "build", "--output-style=QUIET"]},
)

write(
    "output-style-normal-native",
    "`--output-style=normal` beside `run.quietOnSuccess = true`: the flag wins the output side (the exit summary repeats the output) and the countdown still comes from the config.",
    [
        {"name": "dialog", "wait": "Exiting in 3", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    sizes=["80x24"],
    **{**CACHED_Q3, "argv": ["run", "build", "--output-style=normal"]},
)

write(
    "output-style-unknown-native",
    "`--output-style=loud`: any value but `quiet` is `normal` and nothing is said about it.",
    [
        {"name": "cached", "wait": "Completed"},
        *QUIT,
    ],
    sizes=["80x24"],
    **{**CACHED, "argv": ["run", "build", "--output-style=loud"]},
)

write(
    "output-style-config-native",
    "`run.outputStyle` is not a key Node reads: a run with it is the run without it (the output is repeated). Recorded to decide what the native reader does with the key.",
    [
        {"name": "cached", "wait": "Completed"},
        *QUIT,
    ],
    sizes=["80x24"],
    **{**CACHED, "static_config": static_config(', run: { outputStyle: "quiet" }')},
)


# Slice 7, part 2: persistent tasks. A target a literal config marks persistent (`tasks.dev.options.persistent`) runs after the
# graph, on ptys, and never ends by itself.
PERSIST = 'export default { defaultBase: "main", tasks: { dev: { options: { persistent: true } } } };\n'


def serving(name, port, extra=()):
    """A dev server: a line, its pid written down, a line when ready, then it runs until its stop gate opens."""
    return [{"pid": True}, {"out": f"{name}: dev server listening on :{port}"}, *extra, {"wait": f"stop-{name}"}, {"out": f"{name}: stopped"}]


DEV = {
    "app:dev": serving("app", 3000),
    "core:dev": serving("core", 3001),
    "docs:dev": serving("docs", 3002),
    "utils:dev": serving("utils", 3003),
}
STOPS = [f"stop-{name}" for name in ("app", "core", "docs", "utils")]
PERSISTENT = {**NATIVE, "argv": ["run", "dev"], "dev_scripts": True, "static_config": PERSIST}

write(
    "persistent-basic-native",
    "A target that is persistent in a literal config: every project's `dev` is a long-lived task; what the list, the footer, the summary and the title say while they run and the keys that act on them.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "open-output", "send": "<Enter>", "wait": "listening on :3000", "quiet": 0.3},
        {"name": "back", "send": "<Esc>", "quiet": 0.3},
        {"name": "help", "send": "?", "wait": "KEYBOARD"},
        {"name": "help-closed", "send": "?", "quiet": 0.3},
        {"name": "rerun-key", "send": "rR", "quiet": 0.3},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=with_pid(DEV),
    track_files=True,
    sizes=["120x40", "80x24"],
    **PERSISTENT,
)

CRASH = {
    **DEV,
    "docs:dev": [
        {"pid": True},
        {"out": "docs: dev server listening on :3002"},
        {"wait": "crash-docs"},
        {"err": "docs: fatal: the dev server crashed"},
        {"exit": 1},
    ],
}

write(
    "persistent-stop-native",
    "Persistent tasks that end by themselves: a task whose server stops (exit 0) is done with a tick and its time; when the last has ended the run is over (`r` works, the title says Completed), and `r` starts every server again.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "stop-app", "release": ["stop-app"], "wait": "✓.*app:dev", "quiet": 0.3},
        {"name": "stop-rest", "release": ["stop-core", "stop-docs", "stop-utils"], "wait": "Completed", "quiet": 0.3},
        {"name": "close-gates", "close": STOPS, "quiet": 0.2},
        {"name": "rerun", "send": "r", "wait": "Running target dev", "quiet": 0.5},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=with_pid(DEV),
    track_files=True,
    sizes=["120x40", "80x24"],
    **PERSISTENT,
)

write(
    "persistent-crash-native",
    "A persistent task fails: the others are stopped with it (the runner kills the rest on a failure), their rows show a tick, the failed row a cross, the run is over (`R` retries the failed server, `r` starts every server again).",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "crash", "release": ["crash-docs"], "wait": "Completed", "quiet": 0.5},
        {"name": "close-gates", "close": ["crash-docs"], "quiet": 0.2},
        {"name": "retry-docs", "send": "R", "wait": "docs:dev.*running", "quiet": 0.05},
        {"name": "retry-later", "sleep": 1.5},
        {"name": "keys-on-the-ghost", "send": "RR", "quiet": 0.3},
        {"name": "rerun", "send": "r", "wait": "Running target dev", "quiet": 0.5},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=with_pid(CRASH),
    track_files=True,
    sizes=["120x40", "80x24"],
    **PERSISTENT,
)

write(
    "persistent-quit-native",
    "`q q` while the servers run: every server is stopped, the exit summary lists them as stopped, the status, the files, the processes left.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=with_pid({**DEV, "utils:dev": [{"pid": True}, {"ignore_term": True}, {"out": "utils: dev server listening on :3003 (ignores SIGTERM)"}, {"wait": "stop-utils"}]}),
    track_files=True,
    sizes=["120x40"],
    **PERSISTENT,
)

write(
    "persistent-ctrl-c-native",
    "Ctrl-C as a key while the servers run: the view leaves at once, the servers are stopped.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "ctrl-c", "send": "<C-c>", "wait_exit": True},
    ],
    plans=with_pid(DEV),
    track_files=True,
    sizes=["120x40"],
    **PERSISTENT,
)

write(
    "persistent-signal-native",
    "SIGINT sent to the process while the servers run: the terminal is restored, the servers are stopped.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "sigint", "signal": "INT", "wait_exit": True},
    ],
    plans=with_pid(DEV),
    track_files=True,
    sizes=["120x40"],
    **PERSISTENT,
)

write(
    "persistent-auto-exit-native",
    "`tui.autoExit = 2` with servers: no countdown while they run; when the last has stopped the run is over and the dialog opens.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "idle", "sleep": 2.5},
        {"name": "stop-all", "release": STOPS, "wait": "Exiting in 2", "quiet": 0.1},
        {"name": "auto-exit", "wait_exit": True},
    ],
    plans=with_pid(DEV),
    track_files=True,
    sizes=["120x40", "80x24"],
    **{**PERSISTENT, "static_config": 'export default { defaultBase: "main", tui: { autoExit: 2 }, tasks: { dev: { options: { persistent: true } } } };\n'},
)

write(
    "persistent-retry-auto-exit-native",
    "`R` on a failed long-lived task with `tui.autoExit = 2`: nothing is started (Node's retry finds the task in neither list), the row says running, the run is marked done again at once; does the countdown come back?",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "crash", "release": ["crash-docs"], "wait": "Completed", "quiet": 0.5},
        {"name": "settle", "sleep": 0.3},
        {"name": "retry-docs", "send": "R", "wait": "docs:dev.*running", "quiet": 0.2},
        {"name": "idle", "sleep": 3.5},
        {"name": "after", "sleep": 0.2},
    ],
    plans=with_pid(CRASH),
    track_files=True,
    sizes=["120x40"],
    **{**PERSISTENT, "static_config": 'export default { defaultBase: "main", tui: { autoExit: 2 }, tasks: { dev: { options: { persistent: true } } } };\n'},
)

write(
    "persistent-input-native",
    "`i` on a server: the keys go to its terminal as for any running task (the dev server's own prompt), Esc leaves the mode.",
    [
        {"name": "running", "wait": "app:dev.*running", "quiet": 0.5},
        {"name": "open-output", "send": "<Enter>", "wait": "your name\\?", "quiet": 0.3},
        {"name": "interactive-on", "send": "i", "wait": "INTERACTIVE"},
        {"name": "typed", "send": "bob", "wait": "bob"},
        {"name": "sent", "send": "<Enter>", "wait": "got: bob"},
        {"name": "interactive-off", "send": "<Esc>", "wait": "FOLLOW"},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    plans=with_pid({**DEV, "app:dev": [{"out": "app: dev server listening on :3000"}, {"stdin": "app: your name? "}, {"wait": "stop-app"}]}),
    track_files=True,
    sizes=["120x40", "80x24"],
    **PERSISTENT,
)


# Slice 7, part 3: the service dock. A project declares a service (`db`, with a port the readiness probe looks for) that its `test`
# depends on; `--services=ephemeral` boots it for the run, which is what puts the dock on the screen. Node only: nothing the native
# `run` reads (a `project.json`, `dependsOn`, a service) reaches this view, so it is Node's before anything is written.
SERVICE_OVERLAY = {
    "app": {
        "targets": {
            "db": {"command": "node ../../tasks/run.mjs app db", "preset": "server", "options": {"service": {"port": 47311}}},
            "test": {"dependsOn": ["db"]},
        }
    }
}
SERVICE_PLANS = {
    "app:db": [{"pid": True}, {"out": "db: booting"}, {"wait": "boot-db"}, {"listen": 47311}, {"out": "db: ready on :47311"}, {"wait": "stop-db"}],
    "app:test": [{"out": "app: tests start"}, {"wait": "app"}, {"out": "app: tests done"}],
    "core:test": [{"out": "core: tests start"}, {"wait": "core"}, {"out": "core: tests done"}],
    "docs:test": [{"out": "docs: tests start"}, {"wait": "docs"}, {"out": "docs: tests done"}],
    "utils:test": [{"out": "utils: tests start"}, {"wait": "utils"}, {"out": "utils: tests done"}],
}
SERVICE = {
    "argv": ["run", "test", "--services=ephemeral"],
    "installed": True,
    "overlays": SERVICE_OVERLAY,
    "static_config": 'export default { defaultBase: "main" };\n',
    "plans": SERVICE_PLANS,
    "track_files": True,
}

write(
    "service-dock",
    "A service a task depends on is booted for the run (`--services=ephemeral`): the dock shows it starting with its log line, ready as a pill, focused with `Tab`, its log in the output panel with `Enter`, and `Esc` back. Node only.",
    [
        {"name": "booting", "wait": "Services \\(starting\\)", "quiet": 0.5},
        {"name": "ready", "release": ["boot-db"], "wait": "1 / 1 running", "quiet": 0.5},
        {"name": "tests-done", "release": ["app", "core", "docs", "utils"], "wait": "Completed", "quiet": 0.5},
        {"name": "focus-dock", "send": "<Tab>", "wait": "Enter logs", "quiet": 0.3},
        {"name": "service-log", "send": "<Enter>", "wait": "db: ready on", "quiet": 0.3},
        {"name": "back-to-dock", "send": "<Esc>", "quiet": 0.3},
        {"name": "back-to-list", "send": "<Esc>", "quiet": 0.3},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    sizes=["120x40", "80x24", "99x30"],
    **SERVICE,
)

FAILING_DB = {
    **SERVICE_PLANS,
    "app:db": [
        {"pid": True},
        {"out": "db: booting"},
        {"wait": "boot-db"},
        {"err": "db: FATAL: could not bind 127.0.0.1:47311"},
        {"fail_unless": "fix-db"},
        {"listen": 47311},
        {"out": "db: ready on :47311"},
        {"wait": "stop-db"},
    ],
}
CRASHING_DB = {
    **SERVICE_PLANS,
    "app:db": [
        {"pid": True},
        {"out": "db: booting"},
        {"wait": "boot-db"},
        {"listen": 47311},
        {"out": "db: ready on :47311"},
        {"wait": "crash-db"},
        {"err": "db: PANIC: out of memory"},
        {"exit": 1},
    ],
}

write(
    "service-dock-failure",
    "The service fails while it boots (it exits 1 before its port is up): the dock turns red with the service's last lines under `Service crashed:`, the dependent task never starts, `Tab` focuses the dock (`R retry` is offered), `R` boots it again and it comes up. Node only.",
    [
        {"name": "booting", "wait": "Services \\(starting\\)", "quiet": 0.5},
        {"name": "failed", "release": ["boot-db"], "wait": "Service crashed", "quiet": 0.8},
        {"name": "focus-dock", "send": "<Tab>", "wait": "R retry", "quiet": 0.3},
        {"name": "retry", "release": ["fix-db"], "send": "R", "wait": "running, port", "quiet": 0.8},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    sizes=["120x40", "80x24"],
    **{**SERVICE, "plans": FAILING_DB},
)

write(
    "service-dock-crash",
    "The service is up and then dies (its process exits 1 while the run goes on): what the dock says about it. Node only.",
    [
        {"name": "booting", "wait": "Services \\(starting\\)", "quiet": 0.5},
        {"name": "ready", "release": ["boot-db"], "wait": "1 / 1 running", "quiet": 0.5},
        {"name": "crash", "release": ["crash-db"], "sleep": 2.0, "quiet": 0.5},
        {"name": "tests-done", "release": ["app", "core", "docs", "utils"], "wait": "Completed", "quiet": 0.5},
        {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
        {"name": "confirm-quit", "send": "q", "wait_exit": True},
    ],
    sizes=["120x40"],
    **{**SERVICE, "plans": CRASHING_DB},
)


# ---------------------------------------------------------------------------------------------------------------- failure block

BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"


def vlq(value):
    value = (-value << 1) | 1 if value < 0 else value << 1
    out = ""
    while True:
        digit = value & 31
        value >>= 5
        out += BASE64[digit | (32 if value else 0)]
        if not value:
            return out


def source_map(generated, source, text, shift):
    """A map in which every line of `generated` points `shift` lines further down `source`, at its first column. The
    source is an absolute `file:` URL (the form the map library hands the renderer back whatever the map says), at a place
    that does not exist: the text is embedded, and the location line the block prints names no directory of this machine."""
    lines = text.count("\n")
    mappings = []
    previous = 0
    for line in range(lines):
        target = line + shift
        mappings.append(vlq(0) + vlq(0) + vlq(target - previous) + vlq(0))
        previous = target
    return json.dumps({"version": 3, "file": generated, "sources": [source], "sourcesContent": [text], "names": [], "mappings": ";".join(mappings)})


def numbered(prefix, count):
    return "".join(f"{prefix} line {number}\n" for number in range(1, count + 1))


RENDER_JS = numbered("// docs/render.js", 24)
COMPILE_TS = numbered("// core/compile.ts", 30).replace("line 9\n", "line 9: throw new Error(`unexpected token`);\n")
COMPILE_JS = numbered("// core/compile.js", 24) + "//# sourceMappingURL=compile.js.map\n"

FAILURES = {
    **GATED,
    # A JavaScript error whose first frame is a workspace file with no source map: a code frame of the emitted file.
    "docs:build": [
        {"out": "docs: rendering 3 pages"},
        {"lines": 30, "prefix": "docs: page"},
        {"err": "TypeError: Cannot read properties of undefined (reading 'title')"},
        {"err": "    at render (packages/docs/src/render.js:12:9)"},
        {"err": "    at build (packages/docs/src/render.js:20:3)"},
        {"err": "    at Object.<anonymous> (node:internal/main/run_main_module:36:49)"},
        {"wait": "docs"},
        {"exit": 1},
    ],
    # The same, but the emitted file has a source map: the frame is resolved to the TypeScript source.
    "core:build": [
        {"out": "core: compiling 12 files"},
        {"err": "Error: unexpected token"},
        {"err": "    at compile (packages/core/dist/compile.js:6:11)"},
        {"err": "    at main (packages/core/dist/compile.js:22:5)"},
        {"wait": "core"},
        {"exit": 1},
    ],
    # A header and frames that resolve to nothing on disk: the block has only the header and the stack.
    "app:build": [
        {"out": "app: bundling"},
        {"err": "RangeError: Maximum call stack size exceeded"},
        {"err": "    at recurse (/nowhere/app/src/recurse.js:3:3)"},
        {"err": "    at recurse (/nowhere/app/src/recurse.js:3:3)"},
        {"wait": "app"},
        {"exit": 1},
    ],
    # No JavaScript error: shown as it is.
    "utils:build": [{"out": "utils: compiling 4 files"}, {"err": "utils: error: nothing to see here"}, {"wait": "utils"}, {"exit": 1}],
}

write(
    "failure-block-native",
    "Failed tasks whose output holds a JavaScript error with `at` frames: Node puts a source-mapped block (`failure-render.ts`: `✖ Name: message`, the location, a code frame, the stack, a rule) in front of the output in the panel, for a frame that is a workspace file (the emitted file, or its source through a source map) and for one that is not, and shows an output with no such error as it is. The panel is opened, fullscreen, on each failure, a retry shows the raw output while it runs and the block again when it fails, a rerun does the same, and the exit summary prints the raw output.",
    [
        {"name": "running", "wait": "Running target build", "quiet": 0.5},
        {"name": "failed", "release": ["core", "utils", "docs", "app"], "wait": "Completed", "quiet": 0.8},
        {"name": "open-first", "send": "<Enter>", "wait": "full screen", "quiet": 0.8},
        {"name": "fullscreen", "send": "<Enter>", "wait": "BACK", "quiet": 0.8},
        {"name": "back-to-list", "send": "<Esc><Tab><Esc>", "wait": "OUTPUT"},
        {"name": "next-failure", "send": "j<Enter>", "wait": "full screen", "quiet": 0.8},
        {"name": "next-fullscreen", "send": "<Enter>", "wait": "BACK", "quiet": 0.8},
        {"name": "back-again", "send": "<Esc><Tab><Esc>", "wait": "OUTPUT"},
        {"name": "third-failure", "send": "j<Enter>", "wait": "full screen", "quiet": 0.8},
        {"name": "back-from-docs", "send": "<Tab><Esc>", "wait": "OUTPUT", "quiet": 0.6},
        {"name": "fourth-failure", "send": "j<Enter>", "wait": "full screen", "quiet": 0.8},
        {"name": "back-from-utils", "send": "<Tab><Esc>", "wait": "OUTPUT", "quiet": 0.6},
        {"name": "select-docs", "send": "k", "quiet": 0.4},
        {"name": "retry-held", "close": ["docs", "core", "utils", "app"], "send": "R", "wait": "Running target", "quiet": 0.6},
        {"name": "open-while-running", "send": "<Enter>", "wait": "docs: page 001", "quiet": 0.6},
        {"name": "retry-fails-again", "release": ["docs", "core", "utils", "app"], "wait": "Completed", "quiet": 1.0},
        {"name": "back-to-list", "send": "<Tab><Esc>", "wait": "OUTPUT", "quiet": 0.6},
        {"name": "docs-after-retry", "send": "jj<Enter>", "wait": "full screen", "quiet": 1.0},
        {"name": "back-from-docs-again", "send": "<Tab><Esc>", "wait": "OUTPUT", "quiet": 0.6},
        {"name": "rerun-held", "close": ["core", "utils", "docs", "app"], "send": "r", "wait": "Running target", "quiet": 0.6},
        {"name": "rerun-fails-again", "release": ["core", "utils", "docs", "app"], "wait": "Completed", "quiet": 0.8},
        {"name": "open-after-rerun", "send": "<Enter>", "wait": "full screen", "quiet": 1.0},
        *QUIT,
    ],
    plans=FAILURES,
    files={
        "packages/docs/src/render.js": RENDER_JS,
        "packages/core/dist/compile.js": COMPILE_JS,
        "packages/core/dist/compile.js.map": source_map("compile.js", "file:///src/core/compile.ts", COMPILE_TS, 3),
        "packages/core/src/compile.ts": COMPILE_TS,
    },
    static_config=STATIC,
    sizes=["120x40"],
    **NATIVE,
)


# ---------------------------------------------------------------------------------------------------------------
# Slice 12: runs whose tasks wait for each other (`dependsOn`, and the edges between projects), on the terminal.
#
# A shape is a literal config, the projects that depend on each other, and the tasks of the run with what each waits for. Every task
# of a plan starts with `mark` (a file in `.marks` that says it started, and whether the tasks it waits for had ended) and ends with
# `done`, so the replay compares which tasks were spawned, and that none was spawned too early, against Node's own run.
# ---------------------------------------------------------------------------------------------------------------

PROJECTS = ["app", "core", "docs", "utils"]


def each(target, requires=None):
    """The task `<project>:<target>` of every project, each with the tasks `requires` maps its project to."""
    return {f"{project}:{target}": (requires or {}).get(project, []) for project in PROJECTS}


SHAPES = {
    # app -> docs -> utils -> core: one task at a time, in order.
    "chain": {
        "deps": {"app": ["docs"], "docs": ["utils"], "utils": ["core"]},
        "tasks_config": 'build: { dependsOn: ["^build"] }',
        "argv": ["run", "build"],
        "needs": each("build", {"app": ["docs:build"], "docs": ["utils:build"], "utils": ["core:build"]}),
    },
    # app -> docs, utils -> core: the two middle tasks start together once `core` has ended, `app` after both.
    "diamond": {
        "deps": {"app": ["docs", "utils"], "docs": ["core"], "utils": ["core"]},
        "tasks_config": 'build: { dependsOn: ["^build"] }',
        "argv": ["run", "build"],
        "needs": each("build", {"app": ["docs:build", "utils:build"], "docs": ["core:build"], "utils": ["core:build"]}),
    },
    # app -> core, utils: the fixture's own edges, `^build`.
    "caret": {
        "deps": {"app": ["core", "utils"]},
        "tasks_config": 'build: { dependsOn: ["^build"] }',
        "argv": ["run", "build"],
        "needs": each("build", {"app": ["core:build", "utils:build"]}),
    },
    # test -> build of the same project: eight tasks, four projects that depend on none of the others.
    "same": {
        "deps": {},
        "tasks_config": 'test: { dependsOn: ["build"] }',
        "argv": ["run", "test"],
        "needs": {**each("build"), **each("test", {project: [f"{project}:build"] for project in PROJECTS})},
    },
    # build -> codegen, a target of the same project that the run does not name.
    "other": {
        "deps": {},
        "tasks_config": 'build: { dependsOn: ["codegen"] }',
        "argv": ["run", "build"],
        "scripts": ["codegen"],
        "needs": {**each("codegen"), **each("build", {project: [f"{project}:codegen"] for project in PROJECTS})},
    },
    # No task waits for another, but `app` is in a project that depends on two others: Node starts the deeper project first.
    "depth": {
        "deps": {"app": ["core", "utils"]},
        "tasks_config": "",
        "argv": ["run", "build"],
        "needs": each("build"),
    },
    # The project edges are peer dependencies only: they order nothing.
    "peer": {
        "deps": {},
        "peer_deps": {"app": ["core", "utils"]},
        "tasks_config": "",
        "argv": ["run", "build"],
        "needs": each("build"),
    },
    # `test` waits for `build`, and the run names `build`: the `dependsOn` is on a target the run does not reach.
    "unreached": {
        "deps": {},
        "tasks_config": 'test: { dependsOn: ["build"] }',
        "argv": ["run", "build"],
        "needs": each("build"),
    },
    # `test` waits for `build` of its project, and `build` for the builds of the projects its project depends on: two mechanisms in one
    # graph, the run names `test` and the builds are not in the table.
    "combined": {
        "deps": {"app": ["docs", "utils"], "docs": ["core"], "utils": ["core"]},
        "tasks_config": 'build: { dependsOn: ["^build"] }, test: { dependsOn: ["build"] }',
        "argv": ["run", "test"],
        "needs": {
            **each("build", {"app": ["docs:build", "utils:build"], "docs": ["core:build"], "utils": ["core:build"]}),
            **each("test", {project: [f"{project}:build"] for project in PROJECTS}),
        },
    },
    # `build` waits for a target that no project has: there is nothing to wait for.
    "missing": {
        "deps": {},
        "tasks_config": 'build: { dependsOn: ["codegen"] }',
        "argv": ["run", "build"],
        "needs": each("build"),
    },
    # every build waits for the lint of `core` alone: a selector.
    "selector": {
        "deps": {},
        "tasks_config": 'build: { dependsOn: [{ target: "lint", projects: ["core"] }] }',
        "argv": ["run", "build"],
        "needs": {"core:lint": [], **each("build", {project: ["core:lint"] for project in PROJECTS})},
    },
}


def gate(task_id):
    return task_id.replace(":", "-")


def edge_plan(task_id, needs, fails=False, fixable=False):
    plan = [{"mark": 1, "requires": needs}, {"pid": 1}, {"out": f"{task_id}: start"}, {"wait": gate(task_id)}]

    if fails:
        plan += [{"err": f"{task_id}: error: broken"}, {"exit": 1}]
    elif fixable:
        plan += [{"fail_unless": "fix"}, {"out": f"{task_id}: done"}, {"done": 1}]
    else:
        plan += [{"out": f"{task_id}: done"}, {"done": 1}]

    return plan


def edge_scenario(name, description, shape, steps, fails=None, fixable=None, needs=None, **fields):
    """A scenario of the shape named, its plans gated by task, the failing task (`fails`) and the fixable one (`fixable`: fails
    until the gate `fix` is open)."""
    spec = SHAPES[shape]
    needs = needs or spec["needs"]
    plans = {
        task_id: edge_plan(task_id, needs[task_id], fails=task_id == fails, fixable=task_id == fixable)
        for task_id in needs
    }
    tasks = f', tasks: {{ {spec["tasks_config"]} }}' if spec["tasks_config"] else ""
    config = f'export default {{ defaultBase: "main"{tasks} }};\n'
    options = {
        "argv": spec["argv"],
        "static_config": config,
        "installed": True,
        "deps": spec["deps"],
        "plans": plans,
        "track_files": True,
        "track_paths": [".marks"],
        "sizes": ["80x24", "120x40", "80x20"],
        **({"scripts": spec["scripts"]} if "scripts" in spec else {}),
        **({"peer_deps": spec["peer_deps"]} if "peer_deps" in spec else {}),
    }

    write(name, description, steps, **{**options, **fields})


def layers(needs, skipped=(), hits=()):
    """The tasks that run, in the waves they can run in: a task starts once everything it waits for has ended (a task that hits the
    cache has ended at once)."""
    left = [task_id for task_id in needs if task_id not in skipped and task_id not in hits]
    done, waves = set(hits), []

    while left:
        wave = [task_id for task_id in left if all(need in done for need in needs[task_id])]
        waves.append(wave)
        done.update(wave)
        left = [task_id for task_id in left if task_id not in wave]

    return waves


def blocked(needs, failed):
    """What a failure keeps from starting: every task that waits for the failed one, directly or not."""
    found = {failed}

    while True:
        more = {task_id for task_id, waits in needs.items() if task_id not in found and found & set(waits)}

        if not more:
            return found - {failed}

        found |= more


def release_steps(needs, fails=None, hits=(), target=None):
    """Steps that let the tasks of each wave finish, one wave after the other, and wait for the last of it to show its result: its row
    when the list shows it (the list has the tasks of the target the run names only), the count in the footer when it does not. In a
    wave that holds the failing task, that one is let go first and waited for, so that what the store counts afterwards does not
    depend on which of the tasks that end together is seen first."""
    skipped = blocked(needs, fails) if fails else set()
    steps = [{"name": "running", "wait": "Running target", "quiet": 0.5}]
    failed = 0

    def release(name, wave):
        nonlocal failed

        shown = [task_id for task_id in wave if target is None or task_id.split(":")[1] == target]
        failed += 1 if fails in wave else 0

        if shown:
            last = shown[-1]
            wait = {"wait": f"{'✖' if last == fails else '✓'}.*{last}"}
        elif fails in wave:
            wait = {"wait": f"✗ {failed}"}
        else:
            # Nothing of the wave is a row: the time it takes to end is waited out.
            wait = {"sleep": 0.8}

        steps.append({"name": name, "release": [gate(task_id) for task_id in wave], **wait})

    for index, wave in enumerate(layers(needs, skipped, hits)):
        if fails in wave and len(wave) > 1:
            release(f"wave-{index + 1}-fails", [fails])
            wave = [task_id for task_id in wave if task_id != fails]

            # What the store counts after a failure depends on the order things end in (a result takes one from its running count and
            # it stops at zero), so once something failed the tasks are let go one at a time.
            for task_id in wave:
                release(f"wave-{index + 1}-{task_id}", [task_id])
        elif failed and len(wave) > 1:
            for task_id in wave:
                release(f"wave-{index + 1}-{task_id}", [task_id])
        else:
            release(f"wave-{index + 1}", wave)

    return steps


for shape, spec in SHAPES.items():
    edge_scenario(
        f"edges-{shape}-native",
        f"`{shape}` (see SHAPES in generate.py): every task runs; a task starts only after the tasks it waits for ended, the rows of the tasks that wait are pending until then.",
        shape,
        [*release_steps(spec["needs"], target=spec["argv"][1]), {"name": "done", "wait": "Completed"}, *QUIT],
    )


# What fails in each shape: a task that something waits for, and (`caret`) one of two that a task waits for.
FAILS = {
    "combined": "docs:build",
    "missing": "docs:build",
    "depth": "app:build",
    "peer": "docs:build",
    "unreached": "docs:build",
    "chain": "utils:build",
    "diamond": "core:build",
    "caret": "core:build",
    "same": "app:build",
    "other": "docs:codegen",
    "selector": "core:lint",
}

for shape, spec in SHAPES.items():
    edge_scenario(
        f"edges-{shape}-failed-native",
        f"`{shape}` with `{FAILS[shape]}` failing: what waits for it never starts (its row, the counts, the exit summary and the exit status say so), what does not wait for it runs to its end.",
        shape,
        [
            *release_steps(spec["needs"], FAILS[shape], target=spec["argv"][1]),
            {"name": "done", "wait": "Completed"},
            *QUIT,
        ],
        fails=FAILS[shape],
    )

chain = SHAPES["chain"]

edge_scenario(
    "edges-chain-failed-keys-native",
    "The chain with `utils:build` failing, looked at with the keys: the rows of the tasks that never started are moved to and opened (the panel of a task with no output), the status filter and the text filter with them, `R` on a row that never started, and `R` on the failed one.",
    "chain",
    [
        *release_steps(chain["needs"], "utils:build"),
        {"name": "done", "wait": "Completed"},
        {"name": "up-to-docs", "send": "k", "quiet": 0.4},
        {"name": "open-docs", "send": "<Enter>", "wait": "full screen", "quiet": 0.6},
        {"name": "fullscreen-docs", "send": "<Enter>", "wait": "BACK", "quiet": 0.6},
        {"name": "back-to-list", "send": "<Esc><Tab><Esc>", "wait": "OUTPUT", "quiet": 0.4},
        {"name": "filter-failed", "send": "F", "quiet": 0.4},
        {"name": "filter-running", "send": "F", "quiet": 0.4},
        {"name": "filter-passed", "send": "F", "quiet": 0.4},
        {"name": "filter-all", "send": "F", "quiet": 0.4},
        {"name": "text-filter", "send": "/docs", "quiet": 0.4},
        {"name": "text-filter-closed", "send": "<Esc>", "quiet": 0.4},
        {"name": "pin-skipped", "send": "1", "quiet": 0.4},
        {"name": "clear-pin", "send": "0", "quiet": 0.4},
        {"name": "retry-skipped", "send": "R", "quiet": 0.8},
        *QUIT,
    ],
    fails="utils:build",
    sizes=["120x40"],
)

ALL_TASK_GATES = lambda needs: [gate(task_id) for task_id in needs]

# Retry and rerun after a failure: `utils:build` fails until the gate `fix` is open.
edge_scenario(
    "edges-chain-retry-native",
    "The chain with `utils:build` failing until it is fixed: `R` on it (held, then passing) and what becomes of the tasks that never started, then `r` (every task held at its start, then released wave by wave with the fix in).",
    "chain",
    [
        *release_steps(chain["needs"], "utils:build"),
        {"name": "done", "wait": "Completed"},
        {"name": "retry-held", "close": ["utils-build"], "send": "R", "wait": "Running target", "quiet": 0.6},
        {"name": "retry-passes", "release": ["fix", "utils-build"], "wait": "Completed", "quiet": 0.8},
        {"name": "rerun-held", "close": ALL_TASK_GATES(chain["needs"]), "send": "r", "wait": "Running target", "quiet": 0.6},
        {"name": "rerun-wave-1", "release": ["core-build"], "wait": "✓.*core:build", "quiet": 0.5},
        {"name": "rerun-wave-2", "release": ["utils-build"], "wait": "✓.*utils:build", "quiet": 0.5},
        {"name": "rerun-wave-3", "release": ["docs-build"], "wait": "✓.*docs:build", "quiet": 0.5},
        {"name": "rerun-done", "release": ["app-build"], "wait": "Completed", "quiet": 0.8},
        *QUIT,
    ],
    fixable="utils:build",
)

edge_scenario(
    "edges-chain-rerun-failing-native",
    "The chain with `utils:build` failing, rerun with `r` while it still fails: the tasks start again from the first, the one that fails keeps the ones after it from starting, the exit summary is printed once more.",
    "chain",
    [
        *release_steps(chain["needs"], "utils:build"),
        {"name": "done", "wait": "Completed"},
        {"name": "rerun-held", "close": ALL_TASK_GATES(chain["needs"]), "send": "r", "wait": "Running target", "quiet": 0.6},
        {"name": "rerun-wave-1", "release": ["core-build"], "wait": "✓.*core:build", "quiet": 0.5},
        {"name": "rerun-failed", "release": ["utils-build"], "wait": "✖.*utils:build", "quiet": 0.8},
        *QUIT,
    ],
    fails="utils:build",
)

# Leaving while tasks wait for others.
for shape in ("chain", "diamond"):
    edge_scenario(
        f"edges-{shape}-quit-native",
        f"`{shape}`: `q q` while the first task runs and the rest wait for it: what the view leaves behind, what still starts afterwards, the exit summary's rows for tasks that never started.",
        shape,
        [
            {"name": "running", "wait": "Running target", "quiet": 0.5},
            {"name": "quit-dialog", "send": "q", "wait": "Exiting in"},
            {"name": "confirm-quit", "send": "q", "wait_exit": True, "timeout": 20},
        ],
        )
    edge_scenario(
        f"edges-{shape}-ctrl-c-native",
        f"`{shape}`: Ctrl-C as a key while the first task runs and the rest wait for it.",
        shape,
        [
            {"name": "running", "wait": "Running target", "quiet": 0.5},
            {"name": "ctrl-c", "send": "<C-c>", "wait_exit": True, "timeout": 20},
        ],
        )
    edge_scenario(
        f"edges-{shape}-sigint-native",
        f"`{shape}`: SIGINT sent to the process while the first task runs and the rest wait for it.",
        shape,
        [
            {"name": "running", "wait": "Running target", "quiet": 0.5},
            {"name": "sigint", "signal": "INT", "wait_exit": True, "timeout": 20},
        ],
        )


# A run of hits, and runs in which one project changed after the cache was filled (its tasks and the tasks that wait for them miss,
# the others hit): the project each shape changes, and what runs because of it.
MIXED = {"combined": ["docs"], "missing": ["docs"], "depth": ["core"], "peer": ["docs"], "unreached": ["docs"], "chain": ["app", "utils"], "diamond": ["docs"], "caret": ["core"], "same": ["app"], "other": ["app"], "selector": ["utils"]}

for shape, spec in SHAPES.items():
    needs = spec["needs"]

    edge_scenario(
        f"edges-{shape}-cached-native",
        f"`{shape}` with every task in the cache (a plain run filled it first): the rows of the tasks that wait show `Local` once their turn came, the counts and the exit summary say `read from cache`.",
        shape,
        [{"name": "cached", "wait": "Completed"}, *QUIT],
        pre=[{"argv": spec["argv"]}],
        track_keys=True,
    )

    for project in MIXED[shape]:
        changed = {task_id for task_id in needs if task_id.startswith(f"{project}:")}
        runs = set(changed)

        for task_id in changed:
            runs |= {other for other in blocked(needs, task_id)}

        edge_scenario(
            f"edges-{shape}-changed-{project}-native",
            f"`{shape}` with `{project}` changed after the cache was filled: its tasks and the ones that wait for them run ({', '.join(sorted(runs))}), the others are replayed from the cache as their turn comes.",
            shape,
            [
                *release_steps(needs, None, hits=set(needs) - runs, target=spec["argv"][1]),
                {"name": "done", "wait": "Completed"},
                *QUIT,
            ],
            pre=[{"argv": spec["argv"]}],
            after_pre=[{"path": f"packages/{project}/changed.txt", "text": f"{project} changed\n"}],
        )

# A failure while another task still runs: what the running count says once what waited for the failed task was skipped.
edge_scenario(
    "edges-caret-failed-held-native",
    "`caret` with `core:build` failing while `utils:build` still runs: `app:build` is skipped at once, and the footer's running count, the selection and the row of the task that still runs are looked at before it ends.",
    "caret",
    [
        {"name": "running", "wait": "Running target", "quiet": 0.5},
        {"name": "core-fails", "release": ["core-build"], "wait": "✖.*core:build", "quiet": 0.6},
        {"name": "utils-ends", "release": ["utils-build", "docs-build"], "wait": "Completed", "quiet": 0.6},
        *QUIT,
    ],
    fails="core:build",
)

edge_scenario(
    "edges-chain-failed-two-native",
    "`diamond` with `docs:build` failing while `utils:build` still runs and `app:build` waits for both: the skipped task, the failed one and the one that runs on.",
    "diamond",
    [
        {"name": "running", "wait": "Running target", "quiet": 0.5},
        {"name": "core-done", "release": ["core-build"], "wait": "✓.*core:build", "quiet": 0.5},
        {"name": "docs-fails", "release": ["docs-build"], "wait": "✖.*docs:build", "quiet": 0.6},
        {"name": "utils-ends", "release": ["utils-build"], "wait": "Completed", "quiet": 0.6},
        *QUIT,
    ],
    fails="docs:build",
)


# The keys of a run that executes its tasks: each task's key folds in the keys of the tasks it waits for. A run by Node after the view's
# run stores an entry under each key it makes; the hashes the view's own run recorded must name those entries.
for shape in ("chain", "diamond", "caret", "same", "other", "selector", "depth", "combined"):
    spec = SHAPES[shape]

    edge_scenario(
        f"edges-{shape}-keys-native",
        f"`{shape}`: every task runs in the view, then a plain run by Node fills the cache: the hash of each task in the summary of the first run is the name of an entry the second one stored.",
        shape,
        [
            *release_steps(spec["needs"], target=spec["argv"][1]),
            {"name": "done", "wait": "Completed"},
            {"name": "fill", "pre": [{"argv": spec["argv"]}]},
            *QUIT,
        ],
        track_keys=True,
        sizes=["120x40"],
    )


# `r` on a view of hits (the tasks can only be run by the view then): every row pending again, what the cache still holds is found as
# each task starts (its key folds in the keys its dependencies had), what changed runs.
for shape, project in (("chain", "utils"), ("same", "app"), ("combined", "docs")):
    spec = SHAPES[shape]
    needs = spec["needs"]
    changed = {task_id for task_id in needs if task_id.startswith(f"{project}:")}
    runs = set(changed)

    for task_id in changed:
        runs |= blocked(needs, task_id)

    edge_scenario(
        f"edges-{shape}-rerun-cached-native",
        f"`{shape}` with every task in the cache: `{project}` changes while the view is open and `r` runs everything again: what the cache holds is found as each task starts, `{project}` and what waits for it run ({', '.join(sorted(runs))}), and `r` once more.",
        shape,
        [
            {"name": "cached", "wait": "Completed"},
            {
                "name": "changed",
                "write": [{"path": f"packages/{project}/changed.txt", "text": f"{project} changed\n"}],
                "close": [gate(task_id) for task_id in sorted(runs)],
                "send": "r",
                "wait": "Running target",
                "quiet": 0.6,
            },
            *[dict(step, name=f"again-{step['name']}") for step in release_steps(needs, None, hits=set(needs) - runs, target=spec["argv"][1])[1:]],
            {"name": "done", "wait": "Completed"},
            {"name": "rerun-all", "close": [gate(task_id) for task_id in needs], "send": "r", "wait": "Running target", "quiet": 0.6},
            *[dict(step, name=f"last-{step['name']}") for step in release_steps(needs, None, hits=set(needs) - runs, target=spec["argv"][1])[1:]],
            {"name": "last-done", "wait": "Completed"},
            *QUIT,
        ],
        pre=[{"argv": spec["argv"]}],
    )

# A retry that passes leaves what was skipped skipped; leaving then.
edge_scenario(
    "edges-chain-retry-quit-native",
    "The chain with `utils:build` failing until it is fixed: `R` passes it, `docs:build` and `app:build` stay skipped, and the view is left: the exit status, the exit summary and the summary file of a run that was retried.",
    "chain",
    [
        *release_steps(chain["needs"], "utils:build"),
        {"name": "done", "wait": "Completed"},
        {"name": "retry-held", "close": ["utils-build"], "send": "R", "wait": "Running target", "quiet": 0.6},
        {"name": "retry-passes", "release": ["fix", "utils-build"], "wait": "Completed", "quiet": 0.8},
        *QUIT,
    ],
    fixable="utils:build",
)


# Every task passes, then one breaks and `r` runs them again: what waited for it is skipped although it ran in the first pass (Node keeps the
# task objects, so the summary entry of a task that ran once keeps what it had).
edge_scenario(
    "edges-chain-rerun-broken-native",
    "The chain, every task passing, then `utils:build` fails at `r`: `docs:build` and `app:build` ran in the first pass and are skipped in the second, and the summary file says what Node's says of such a task.",
    "chain",
    [
        *release_steps(chain["needs"]),
        {"name": "done", "wait": "Completed"},
        {"name": "rerun-held", "close": ["fix", *ALL_TASK_GATES(chain["needs"])], "send": "r", "wait": "Running target", "quiet": 0.6},
        {"name": "rerun-wave-1", "release": ["core-build"], "wait": "✓.*core:build", "quiet": 0.5},
        {"name": "rerun-failed", "release": ["utils-build"], "wait": "✖.*utils:build", "quiet": 0.8},
        *QUIT,
    ],
    fixable="utils:build",
    initial_gates=["fix"],
    track_keys=True,
    sizes=["120x40"],
)
