# Native `vis run` live view: rebuilding the terminal TUI on ratatui

Status: slices 1 to 6 of the rebuild are in the binary, and slice 7 in part: config keys and persistent tasks are native, the service dock is captured and stays Node's (section 10, "Slice 1/2/3/4/5/6/7: what landed"): a `run` on a terminal
whose tasks are all cache hits, or that executes the ones that miss on ptys, is drawn natively, with the list keys, the
filters, the help popup, the too-small notice, the live rows, the parallel-slot panel, the failure state, `auto-exit`,
`quiet-on-success`, Ctrl-C, the output panel (split view side by side from 100 columns and stacked below, fullscreen, scrolling,
follow), a list that scrolls and a terminal that is resized while it is open, and, since slice 6, the input mode (`i`), the rerun
(`r`) and the retry (`R`), and only when `VIS_CLI_TEST` is set (below, section 8). Since slice 5 the layout is Node's own engine's (section 6.5): every size from 40x10 up is laid out
as Node lays it out, and the start asks nothing about it. Everything else on a terminal is Node's. The capture
harness and the reference captures are in `native/cli/tests/run_tui/` (see its README for how to use them).

## 1. Scope

The owner's ruling: on a terminal, native `vis run` becomes a full rebuild of Node's alternate-screen TUI on ratatui,
with the same look and the same keys. It is not an inline view and not a deliberate change. Until the native view is at
proven parity, `vis run` on a terminal keeps handing over to Node (`HANDBACK_STATUS` 75, before any side effect; no
TypeScript handler is removed).

"Proven parity" means: every scenario in `tests/run_tui/scenarios` replayed against the native binary compares equal to
the Node reference at the `screen` and `style` level, and equal at the `envelope` level for the escape-sequence
contract (section 9). Everything below is measured from those captures unless it says "source", which marks a fact read
from `src/tui/` that no capture reaches yet.

What Node does, for reference: `render(<VisTaskRunnerApp/>, { alternateScreen: true, interactive: true, patchConsole: true })`
(`src/tui/dynamic-life-cycle.ts`), on the React-based renderer `@visulima/tui` with `@visulima/tui-kit` for `Dialog`,
`ScrollView` and `Spinner`. After the view closes, `printExitSummary` prints to the normal screen.

## 2. Evidence: what was captured

28 scenarios, 74 scenario/size captures, all against Node, each replayed against Node a second time and compared equal at
`envelope`, `screen` and `style` level (the replay uses the same compare that a native binary is held to). That held for the
45 captures of the first 19 scenarios; of the 29 of the 9 added by slice 2 it holds for all but the scrollback of `navigation-cached`
and `help-cached` at 60x20, where the exit summary's `Took` line wraps across rows and a duration's width differs from run
to run (the known limit of the harness; the screens while the view is open are the same). Sizes are 80x24, 120x40 and 60x20; the
others are noted.

| scenario                 | what it drives                                                                                                                                 | sizes                    |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ |
| `success-stays-open`     | all tasks succeed, the view stays open, quit dialog, stay, quit                                                                                | 80x24 120x40 60x20       |
| `failing-task`           | one task fails while the others still run: open its output, fullscreen, back; the rest finish; quit                                            | 80x24 120x40             |
| `cached-rerun`           | a run whose tasks all hit the cache (filled by a plain run), `r` rerun                                                                         | 80x24 120x40             |
| `streaming-resize`       | a task streaming output; resize to 70x30, 60x20, 140x45; pause and resume follow                                                               | 80x24 120x40             |
| `navigation`             | j/k, arrows, paging keys in the list, pins `1` `2` `0`, split, scroll in output (j, PgDn, ^d, End, PgUp, ^u, Home), Tab, fullscreen, Esc chain | 80x24 120x40 60x20       |
| `filter`                 | `F` status filter cycle and `/` text filter                                                                                                    | 80x24 120x40             |
| `help`                   | `?`, scroll inside it, close by `?` and Esc                                                                                                    | 80x24 120x40 60x20       |
| `quit-dialog`            | `q`, wait, cancel, confirm                                                                                                                     | 80x24 120x40             |
| `stdin-interactive`      | `i` on a running task, keys forwarded, Esc leaves                                                                                              | 80x24 120x40             |
| `rerun-retry`            | `r` and `R`                                                                                                                                    | 80x24 120x40             |
| `auto-exit`              | `tui.autoExit = 2`, clean run                                                                                                                  | 80x24 120x40             |
| `auto-exit-failed-stays` | the same with a failed task: the view stays                                                                                                    | 120x40                   |
| `quiet-on-success`       | `run.quietOnSuccess` (autoExit 3 plus quiet output)                                                                                            | 120x40                   |
| `ctrl-c-key`             | Ctrl-C as a key while tasks run                                                                                                                | 80x24 120x40             |
| `ctrl-c-signal`          | SIGINT sent to the process                                                                                                                     | 120x40                   |
| `terminal-too-small`     | 30x8, then resized to 80x24                                                                                                                    | 30x8                     |
| `cached-view`            | the slice 1 reference: a cached run in a workspace the native `run` can read; view, quit dialog, exit summary                                  | 80x24 120x40             |
| `cached-view-sizes`      | `cached-view` at the sizes that decide the layout rules the native view holds to                                                               | 79x24 81x25 101x23       |
| `split-width`            | the split view at 99, 100, 104, 107, 121, 128, 142 and 200 columns (where the list panel ends)                                                 | 8 widths, 30 rows        |
| `navigation-cached`      | the list part of `navigation` on a cached run: j/k/arrows, both ends, ignored keys, pins                                                       | 80x24 120x40 60x20       |
| `filter-cached`          | `filter` on a cached run: `F` cycle (two of the four filters empty the list), the `/` bar, text, Backspace, Enter, Esc, `q` from the bar       | 80x24 120x40 60x20       |
| `help-cached`            | `help` on a cached run: scroll keys, close by `?` and Esc, `q` inside it, `?` from the filter bar                                              | 80x24 120x40 60x20       |
| `terminal-too-small-cached` | `terminal-too-small` on a cached run: 30x8, then resized to 80x24                                                                           | 30x8                     |
| `help-cached-sizes`      | the help popup where its height, width and wrapped line change                                                                                 | 100x30 81x25 80x14 120x47 200x60 78x24 79x50 |
| `help-short-cached` | the help popup open while the terminal is resized to 13 rows and fewer, and back | 80x24 120x40 100x30 |
| `help-scroll-resize-cached` | the popup scrolled to its end in a short terminal, then enlarged, shrunk, scrolled past the end | 120x40 100x30 |
| `help-short-start-cached` | a view that starts at 13, 12 and 10 rows and opens the popup there | 80x13 80x12 80x10 100x13 |
| `help-narrow-native` | the help popup open while the terminal is resized to widths of 56 columns and below, tasks still running | 120x40 80x24 |
| `quit-sizes-cached` | the quit dialog at 10, 11 and 12 rows, cancelled and opened again | 80x10 80x11 80x12 |
| `quit-narrow-native` | the quit dialog after a resize to 41 columns (its footer wraps), cancelled, tasks still running | 120x40 80x24 |
| `dialogs-remount-cached` | the help popup and the quit dialog across the width at which the layout changes from side by side to stacked and back | 120x40 |
| `filter-cached-sizes`    | the widest status summary and the filter bar at the narrowest and shortest sizes the native view draws                                         | 78x24 80x14 100x30 120x14 |
| `terminal-too-small-cached-sizes` | the notice one column or row short of the minimum, and how it wraps                                                                    | 39x24 100x9 40x9 39x9 20x5 28x24 |
| `terminal-too-small-cached-dialogs` | the dialogs behind the notice: a quit dialog and a scrolled popup are not mounted below the minimum size                    | 30x8                     |
| `keys-cached`            | keys in one read (`send_together`), Ctrl and Alt letters, named keys with no use, a space and Tab in the filter bar                            | 80x24                    |
| `success-stays-open-native` | `success-stays-open` on independent tasks (a literal config, no `--no-preflight`): `app`, `core`, `docs` run, `utils` waits for a slot        | 80x24 120x40             |
| `failing-task-native`    | `failing-task` up to the steps before the output panel: `docs` fails while the others run, the rest finish, the exit summary lists the failure | 80x24 120x40             |
| `ctrl-c-key-native`      | `ctrl-c-key` with `utils` released from the start (see section 12, finding 24)                                                                 | 80x24 120x40             |
| `ctrl-c-signal-native`   | `ctrl-c-signal`                                                                                                                                | 120x40                   |
| `auto-exit-native`, `auto-exit-failed-stays-native`, `quiet-on-success-native` | the three config scenarios with the config as a literal `tui` / `run` key                                | 80x24 120x40, 120x40, 120x40 |
| `navigation-native`      | `navigation` on independent tasks (slice 4): the list keys, pins, Enter into the split view and fullscreen, scrolling in the panel (`j`, PgDn, `^d`, End, PgUp, `^u`, Home), Tab, the Esc chain | 120x40 |
| `streaming-resize-native` | `streaming-resize` without its resize steps: a task streams into the split view, `f` pauses and resumes follow                                 | 120x40                   |
| `failing-task-output-native` | `failing-task` with the steps that open the panel: the failed task's output, fullscreen, back, Tab Esc                                      | 120x40                   |
| `output-keys-native`     | the panel's keys and Node's quirks with them: `Ctrl-J`/`Ctrl-K`/`Alt-j`, plain `d`/`u`, `jj` and `j`+`Down` in one read, `f` twice, Tab and `j` in the list (the task shown changes), pins, a finished task's panel | 120x40 |
| `dialogs-output-native`  | the help popup and the quit dialog over the split view and over fullscreen                                                                    | 120x40                   |
| `waiting-output-native`  | a task that has printed nothing: `Waiting for task output…`, the list panel's width then                                                      | 120x40 107x30            |
| `output-cached`          | the panel on a cached run: done-state titles and footers, the empty panel (a status filter that matches no row), the filter bar in the split view | 120x40                |
| `split-width-cached`     | the side-by-side layout at 100, 104, 107, 121, 128, 142, 200 and 160x50 on a cached run (the list panel's width, the wrapped header, the badge)  | 8 sizes                  |
| `streaming-widths-native` | a task that prints while its panel is open, at 107x30, 140x45 and 200x60                                                                       | 3 sizes                  |
| `stacked-navigation-native` | `navigation-native` below 100 columns (slice 5): Enter opens the panel under the list, scrolling, Tab, fullscreen, the Esc chain; the list's window is a few rows or none | 80x24 80x20 99x30 70x24 |
| `stacked-streaming-native` | `streaming-resize-native` stacked: the panel opens on the top of output that overflows, `f` pauses and resumes follow                                         | 80x24 99x30 70x24        |
| `stacked-cached`         | the stacked layout on a cached run: Enter, scrolling, Tab, the filter bar and the help popup over it, fullscreen, the Esc chain, a status filter that empties the list | 80x24 80x20 99x24 85x30  |
| `resize-streaming-native` | `streaming-resize` with its resize steps: 70x30 and 60x20 (stacked), 140x45 (side by side), `f` pauses and resumes follow                                   | 120x40 80x24             |
| `resize-dialogs-native`  | the terminal resized with the panel, the help popup, the quit dialog, the filter bar and the fullscreen panel open; below the minimum and back; a burst of seven resizes | 120x40                   |
| `terminal-too-small-native` | `terminal-too-small` on tasks that run: 30x8, then 80x24                                                                                                  | 30x8                     |
| `stdin-interactive-native` | `stdin-interactive` (slice 6): `i` on the running `core:build`, a line typed and sent, then every key the mode forwards, printed back as JSON by a task in raw mode: arrows, Home/End, paging, Delete, Tab, Backspace, Ctrl and a letter, Ctrl-C, the control bytes that are no letter (dropped), Alt, function keys (dropped), `q` `?` `r` as text, a paste; Esc leaves | 120x40 80x24 |
| `stdin-modes-native`     | where `i` works and where it does not: the list, the filter bar, under the help popup, on a task that is done; fullscreen yes; `j` typed in the mode; Esc and the keys of the panel after it                                            | 120x40 80x24             |
| `stdin-ctrl-c-native`    | Ctrl-C in the mode reaches a task in line mode as SIGINT: the row fails, the view stays, the mode ends by itself                                                                                                                         | 120x40 80x24             |
| `rerun-retry-native`     | `rerun-retry` (slice 6): `R` retries `docs` (fails again, then passes), `R` on a task that passed, `r` held by closed gates (the running state, `r` and `R` ignored), then done; the files each step leaves and the survivors are recorded | 120x40 80x24             |
| `retry-view-native`      | what a retry draws: the running row, the panel of the retried task (its title keeps the old duration, then the last tick's), the counts, the row's duration `—` after it                                                                  | 120x40 80x24             |
| `rerun-state-native`     | what `r` keeps (selection, pins, filters, focus) and resets (rows, outputs, the view), from the split view and with a status filter on                                                                                                  | 120x40 80x24             |
| `cached-rerun-native`    | `cached-rerun` on the `cached-view` fixture: the view of hits, a panel opened and closed, `r`: every task hits again and the summary is written again                                                                                     | 120x40 80x24             |
| `rerun-twice-native`     | `r` twice: the exit summary is printed three times                                                                                                                                                                                         | 120x40                   |
| `rerun-cache-native`     | a plain run fills the cache while the view is open and `r` still runs every task (tasks that ran on a terminal are never looked up again)                                                                                                | 120x40 80x24             |
| `rerun-files-native`     | a file of one project, then `.env` of the root, change while a view of hits is open: `r` keys every task again from the files as they are                                                                                                 | 120x40 80x24             |
| `auto-exit-cached-native`, `auto-exit-keys-native`, `auto-exit-retry-native`, `auto-exit-forms-native`, `auto-exit-false-quiet-native` | slice 7: `tui.autoExit` on a run of hits, what a key, `r` and `R` do to the countdown, `true`, `false` beside `quietOnSuccess` | 80x24 120x40 |
| `quiet-on-success-cached-native`, `quiet-rerun-native`, `quiet-on-success-failed-native` | slice 7: `run.quietOnSuccess` on hits, stayed in and rerun, and with a failure | 80x24 120x40 |
| `output-style-quiet-native`, `output-style-cached-native`, `output-style-normal-native`, `output-style-unknown-native`, `output-style-config-native` | slice 7: `--output-style` in its forms; `run.outputStyle` in a config (Node ignores it; no native twin) | 80x24 120x40 |
| `persistent-basic-native`, `persistent-stop-native`, `persistent-crash-native`, `persistent-quit-native`, `persistent-ctrl-c-native`, `persistent-signal-native`, `persistent-auto-exit-native`, `persistent-retry-auto-exit-native`, `persistent-input-native` | slice 7: a persistent target (`tasks.dev.options.persistent`): the rows, `r`, `R`, a server that ends or crashes, every way out, the countdown, `i` | 120x40 80x24 (some 120x40) |
| `service-dock`, `service-dock-failure`, `service-dock-crash` | slice 7, Node only (section 3.4): a service a task depends on: booting, ready, focused, its log, a failed boot and `R`, a crash after ready | 120x40 80x24 99x30 |

The scenarios `navigation`, `filter`, `help` and `terminal-too-small` run tasks (gates, a computed config, `--no-preflight`),
which the native `run` does not read (a computed config, `dependsOn`, `--no-preflight`): they stay the references for what
only they reach. Slice 3 holds the runs that execute tasks to **`-native` twins** (`<name>-native`, above: the same plans on
the `cached-view` fixture, independent projects and a literal config; the steps that open the output panel are slice 4's, which holds
the originals' output steps to the twins above). Slice 2 holds the list views to their **cached twins** (`<name>-cached`: the
`cached-view` fixture, the steps of the original that a cached run can reach under the same names, and probes for the rules
measured below). The originals stay the references for the states with running and failed tasks.

**Not captured, and why**

- ~~Persistent tasks and the service dock~~ are captured since slice 7 (`persistent-*-native`, `service-dock*`; below and "Slice 7: what landed"). What no capture
  reaches: a mixed run (a persistent target in some projects only), a persistent task with dependencies, services booted in registry mode (`--services=persistent`),
  `--fail-fast` with persistent tasks.
- The OSC title is captured (`ESC ] 0 ; <root package name> BEL`, written once before the alternate screen is entered),
  but the upgrade notice, tips, sponsor line and MCP promo are not: `VIS_CLI_TEST=1` removes them so a run is
  deterministic, and they come from `postCommandPlugin` after the view closes. They stay Node's (section 8).
- Terminal answers: Node asks for the foreground, background and cursor colours (OSC 10/11/12) and palette entries 0 to 15
  (OSC 4) after it enters the alternate screen (recorded in each capture's `terminal_queries`). The harness does not
  answer; Node proceeds, so nothing was learnt about how an answer would change colours. Test this before claiming the
  look is the same on a light terminal.
- Windows, and any terminal that is not xterm-compatible.
- Dim text (SGR 2) is in the captures through a workaround (the emulator has no faint attribute; the harness carries it
  as `dim`). Underline, italic and strike are not used by this view.

**What can be compared** (README, section "What can be compared"): `envelope` is byte-exact for the head (title,
alternate screen, cursor, colour queries, up to the start of the first synchronised frame), for the end before leaving the
alternate screen, and a hash of what is written after leaving (durations normalised); `screen` and `style` are
decoded-state equality (plus the exit status, the title, the queries, the cursor's visibility and that every step's wait matched).
Mid-run bytes are never compared: each frame is a full rewrite wrapped in `ESC [ ? 2026 h ... l`, a spinner changes every
100 ms, and two renderers reach the same screen by different writes.

## 3. Screen layout, measured

All measurements: Node, `TERM=xterm-256color`, true-colour, UTF-8, `TZ=UTC`. Columns count terminal cells.

### 3.1 Terminal sequences (envelope)

1. `ESC ] 0 ; <title> BEL` (the root `package.json` name), before anything else.
2. `ESC [ ? 1049 h`, `ESC [ 1 ; 1 H`, `ESC [ ? 25 l`: alternate screen, cursor home, cursor hidden.
3. The colour queries above, then frames. Every frame is `ESC [ ? 2026 h`, a full rewrite of all rows, `ESC [ ? 2026 l`.
   The first frame at 120x40 is about 36 KB. **The queries are sent when the first `Dialog` is drawn** (its palette hook
   asks), which is the first frame at 40x10 or more: a view that starts below that writes its notice first and the queries
   after the resize, before the next frame (`terminal-too-small-cached`, `envelope.head`).
4. On leaving: the previous frame's rows are cleared (`ESC [ 1 A ESC [ 2 K` per row), then `ESC [ G`, `ESC [ ? 25 h`,
   `ESC [ ? 1049 l`. The exit summary is written after that, on the normal screen.
5. No mouse capture, no bracketed paste, no kitty keyboard flags, no scroll region.

Ratatui's crossterm backend does not write `?2026`; the native view must (it is what makes a half-painted frame
invisible, and the harness relies on it). It also writes every named colour as `ESC [ 38;5;N m` (`Color::Green` is
`38;5;10`, `Color::Gray` `38;5;7`), which a terminal draws in the same palette slot as Node's `ESC [ 32 m` but which a
screen decoder (the harness' `pyte`) reads as a 256-colour index, so the `style` level would differ at every coloured
cell. The native view therefore has its own backend (`src/tty/ansi.rs`) that writes `30` to `37`, `38;5;8`, `48;2;r;g;b`
and `1`, `2`, `7` as Node does, and the `?2026` block per frame.

### 3.2 Regions, top to bottom

```
┌──────────────────────────────────────────────────────────────────────────────┐   task list panel (single border)
│  VIS  Completed target build for 4 projects (<D>   )       Cache    Duration │   header row
│                                                                              │   blank row
│ >  ✓   app:build                                           Local         <D> │   task rows, 1 per task
│    ✓   core:build                                          Local         <D> │
│                                                                              │   (padding up to the border)
└──────────────────────────────────────────────────────────────────────────────┘
────────────────────────────────────────────────────────────────────────────────   footer separator, gray
 q QUIT  r RERUN  ? HELP  ↑↓   NAV  F FILTER  ⏎ OUTPUT              ✓ 4 4 total   footer, status summary right
```

- **Viewport.** Smaller than 40 columns or 10 rows replaces everything with one yellow text,
  `Terminal too small (WxH). Minimum: 40x10`, word wrapped at the terminal's width (the space after a word stays on its line,
  so a wrapped line is one wider), left aligned in a box as wide as its longest line, which is centred with the half
  rounded down in both directions (30x8: ` Terminal too small (30x8). ` over ` Minimum: 40x10`, rows 3 and 4; 100x9: one row, column 29;
  20x5: `Terminal too small`, `(20x5). Minimum:`, `40x10`). Growing the terminal restores the view.
- **Task list panel**, `┌─┐│└┘` single border. Border colour: red when any task failed (captured), green when the run
  succeeded and white when focused with a run in progress (source); otherwise gray.
- **Header row.** `VIS` is bold + inverse at columns 2 to 6 (captured). The title follows after two spaces:
  `Running target <t> for N projects...` while running, `Completed target <t> for N projects (<duration>)` when
  done. A pinned task's name is followed by ` [1]` or ` [2]` (`navigation` steps 6 and 7). The right-hand column titles `Cache` and `Duration` are right-aligned (width 8 and 12 in the full-width list; compact in
  split). In split the title wraps inside its cell: `VIS Running target build for 4` / `projects...` on two rows
  (captured at 120x40). At 80 columns the done title also wraps when the duration is 11 characters wide (`42 s 821 ms`),
  not at 10; the native layout wraps by cells exactly as the engine says (slice 5: it is not a rule of its own: the header is two text boxes and a box that
  holds the column titles, laid out by the engine's shrink at the width there is), at every width from 40 columns up.
- **Task rows.** One per task, ordered by task id (collation as the Node `vis run` summary). Columns: selection mark at
  column 1 (`>` on the selected row), icon at column 3, name from column 7, cache label, duration. The selected row's name
  is bold + inverse (captured: columns 9 to 18 on `docs:build`; the mark `>` itself is unstyled, the icon keeps its own
  colour). Icons (width 1, followed by padding so the icon cell run is 5 wide in the style capture):
  `·` pending (default fg), a braille dots spinner `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏` running (frame every 100 ms; the harness normalises it),
  `✓` green bold success, `✖` (U+2716) red bold failure, `—` skipped (source), bold green `●` for a persistent task that is
  up (measured in slice 7: its duration cell says `running`, green and dim, its cache cell `…`; the slots' panel lists it the same way).
  Cache column: `…` while running, `—` when the task did not touch the cache, `Local` for a cache hit (these are the
  strings captured; `Remote` is from source). Duration column: the task's duration, `<D>` in captures.
- **Parallel-slot panel.** Only when more than one slot is configured (it was at 80x24 and 120x40 with the fixture's default
  parallelism). A `─` separator row across the panel, then one row per running task with its icon, name, cache and
  duration, and `·   Waiting for task...` for an idle slot. It sits inside the task list panel at the bottom.
- **Footer.** A separator row of `─` (palette colour 8, `ESC [ 38;5;8 m`: gray in the user's palette, not a fixed hex),
  then the hint row. A hint is the key in bold white and the label dim (SGR 2); two spaces between hints. The status
  summary is right-aligned on the same row. When hints and summary do not fit the footer **wraps onto a second row**
  (80x24 for most states, 60x20 always): the hints break between hints, the summary stays on the first row, e.g.
  `q QUIT  Esc BACK  ↑↓   SCROLL  i INPUT  ⏎ FULLSCREEN  ✓ 2 ◷ 1 4 total` over `Tab PANEL  ? HELP`, the second line **two blank rows below** the first (the flex row's `gap` is a row gap too; `failing-task-native` at 80x24, finding 27). The hint sets
  seen in the captures, each exact:

    | state                                | hints                                                                                            |
    | ------------------------------------ | ------------------------------------------------------------------------------------------------ |
    | list, running                        | `q QUIT` `? HELP` `↑↓ NAV` `/ FILTER` `F STATUS` `⏎ OUTPUT`                                      |
    | list, done                           | `q QUIT` `r RERUN` `? HELP` `↑↓ NAV` `F FILTER` `⏎ OUTPUT`                                       |
    | list, done, the selected task failed | `q QUIT` `r RERUN` `R RETRY` `? HELP` `↑↓ NAV` `F FILTER` `⏎ OUTPUT`                             |
    | split, list focused, running         | `q QUIT` `? HELP` `↑↓ NAV` `/ FILTER` `F STATUS` `⏎ FULLSCREEN` `Tab PANEL`                      |
    | split, output focused, running       | `q QUIT` `Esc BACK` `↑↓ SCROLL` `i INPUT` `⏎ FULLSCREEN` `Tab PANEL` `? HELP`                    |
    | split, done                          | the list-done set with `⏎ FULLSCREEN` in place of `⏎ OUTPUT`; no `Esc` or `Tab` hint (finding 6) |
    | fullscreen                           | `Esc BACK` `↑↓ SCROLL` `^u ^d PAGE` `i INPUT` `q QUIT` (`i INPUT` only while the task runs)      |

    `R RETRY` is shown when the **selected** task failed (with the `F` filter on `passed` or `running` it is gone although
    a task failed). The arrows are followed by three spaces in `↑↓   NAV` and `↑↓   SCROLL` (captured). Status summary
    segments, in this order: `✓ N` bold green (tasks that ran and passed), `✗ N` bold red (failed; U+2717, not the row's
    U+2716), `◷ N` cyan, not bold (running), `N total` dim, and the active status filter in yellow `[failed]`,
    `[running]` or `[passed]`. A count of zero is omitted. When every task was a cache hit the `✓ N` segment is **dim**,
    not green (`cached-rerun`; this is the slice 1 case). The status filter works on the rows' status: with the cache hits of
    the cached fixture `failed` and `running` show no row (the list is empty and nothing is selected) and `passed` shows all.
    **The text filter bar** is the last two rows inside the panel's border: a rule of `─` in palette gray across the inside
    (columns 1 to width - 2), then `│ / co`: `/ ` bold white at column 2, the text from column 4 and a reversed space after it
    as the cursor; the list loses those two rows. The match is a case-insensitive substring of the task id, any change of the
    text or of the status filter puts the selection on the first row, and `Enter` or `Esc` removes the bar together with the
    text (finding 3). A pinned task's name is followed by a dim ` [1]` or ` [2]` (the first slot that holds it).

- **Split.** Horizontal when columns >= 100, vertical below. Horizontal: the task list panel's width is
  `round(b - b*b/(b+cols))` with `b = floor(cols * 0.4)`. Measured in `split-width` (`captures/split-width`): 100 gives 29,
  104 gives 29, 107 gives 30, 121 gives 34, 128 gives 36, 142 gives 40, 200 gives 57 (`captures/navigation`, `streaming-resize`
  add 120 gives 34 and 140 gives 40). The source declares `floor(cols * 0.4)` (that is `b`), but the flex layout shrinks the
  box in proportion to the output panel's basis, which is why the drawn width is smaller; `round(cols * 2/7)`, the
  first guess, is off by one at 104, 107, 121, 128 and 142. The native layout uses the measured formula (it fits all
  eight widths) and the output panel takes the rest. **That formula is for an output panel that shows text** (slice 4): the shrink is
in proportion to the output panel's flex basis, which is the terminal's width for a panel with a scroll view in it (and one more
when it draws its scrollbar: 100x30 gives 28, not 29, then), and as wide as the text for the waiting message and the empty panel,
where nothing shrinks and the list panel is `floor(cols * 0.4)` wide (48 at 120): the list panel jumps from 34 to 48 columns when
the panel has no text yet (finding 31). The layout engine computes in single precision, and so does the port (section 6.5).
**The compact list's header** is a row with two text boxes, the ` VIS ` badge and ` <title>`, that shrink in proportion to what
they measure (the title at the width that is there, its widest wrapped row) and are put on the cell grid with a text node's rule (left
edge down, right edge up): at the widths where they do not fit the badge's last column is the title's first (`2+4 ' VIS'` in the
captures), the title wraps in a box one column into the padding, and the header is as tall as the tallest text *measured*, so it can
have a blank row that no text fills (slice 4 held a hand-written layout of it to 707 cases of Node's own layout; since slice 5 the engine of section 6.5 lays it out and the frame corpus holds it at 44 to 120 columns). Vertical (below 100 columns): a box `floor(rows * 0.45)` tall around the list, a box that grows around the panel and the
  footer, and both of the first two shrink (`flexShrink` 1) when they do not fit, in proportion to what each measures. **What the panel measures is
  its content moved up by the scroll offset** (`marginTop: -offset` of the scroll view) and the height of its scrollbar column, so the list's height
  depends on how far the output is scrolled: at 80x24 with a long output at its bottom the list is 7 rows and the panel 12, with the output at its top the
  list is 2 (measured; section 6.5). The list's own scroll view is squeezed the same way: while tasks run at 80x24 its window is **no row** and the rows are
  visible only in the slots' panel under it (its content overflows into the panel beside it, which draws over what it can).
- **Output panel.** Heavy border `┏━┓┃┗━┛` when focused, the light border `┌─┐│└┘` when not (then the bottom title is
  `<tab> or <enter> to focus`). The top-left title is
  `<icon> <task id> ` (spinner or `•` while running, `✓`, `✖`), a filler of `━`, and the duration right-aligned before `┓`.
  The bottom title is a hint line: `⏎ FULLSCREEN  i INPUT  f FOLLOW` while running (`PAUSED (f resume)` appended when
  follow is off), `<enter> full screen` when the task is done, `Esc cancel | Enter send` in interactive mode. A vertical scrollbar in the last content column: `█` for
  the thumb, `░` for the track, only when the content is taller than the panel. Content is indented two columns; lines
  longer than the panel wrap (cell wrap, not truncation).
  **Measured in slice 4**: the panel's text starts two columns inside the border (the window is the panel less its two borders and
  a blank row at the top and bottom, and the bar sits in the last column inside the border, after two columns of padding); an output
  that ends in a line break ends in a blank row (unless a line of it wraps: finding 36). A done task's border is green when focused and gray when not; a running one white
  or cyan; a failed one red. The titles are plain text on the border (`<icon> <id>` on the left, the time on the right, the hint
  on the bottom left, each between two spaces); one that does not fit is cut with `…` or dropped, as `render-border.ts` does.
  The `Waiting for task output…` message (a task with no output yet) and `Select a task to view output` / `Press Enter or 1/2 to
  pin` (no row at all) are dim and centred in a box with no scroll view. The wrap counts a character by the layout width of
  `@visulima/string`, which is two for an em dash, `•`, `█`, `↑`, a Greek or Cyrillic letter and the other ambiguous ones
  (`nodewidth.rs`, generated from Node), where the renderer paints them in one cell, so a row can be wrapped narrower than it is drawn.
- **Fullscreen output.** The output panel over the whole terminal; the footer stays. Esc goes back to split.
- **Dialogs** (`Dialog` of `tui-kit`): a rounded border `╭─╮│╰╯`, background `#1e1e1e` (the `48;2;30;30;30` SGR in the
  stream), centred, drawn over the content, which stays visible around it (`q` with the help open leaves the help and opens the quit
  dialog; no help is visible in `help` step 10). Both are centred on the whole screen with the half rounded up
  (80x24 puts the quit dialog at column 15 and row 8, 81x25 at 16 and 8) and filled with the background over their whole
  rectangle. Help: title `KEYBOARD SHORTCUTS` (bold cyan), width `min(52, columns - 4)`, 30 lines of text (`── NAVIGATION`,
  `── VIEWS`, `── ACTIONS`, `── SCROLLING (output panel)`, `── GENERAL`: a heading, a blank line, the key lines, a blank line;
  one or two (key, label) cells per line, the first in a box 24 wide), of which one wraps: `Home Top` / `End Bottom (resume
  follow)` does not fit the 45 columns beside the scrollbar, so the box shrinks in proportion to the two widths
  (`24 - overflow * 24 / (24 + 27)`, floored: 21 at 45 columns and at 46) and the second cell wraps at its last space, keeping
  that space on its first line and starting its second line under its own start. The popup is `min(38, floor(rows * 0.8))` tall
  (a border, a blank row, the title, a blank row, the window of text, a blank row, the footer, a blank row, a border: 8 rows around the
  window), so the window is `height - 8` rows (80x24: 11, 120x40: 24); when the text is taller than the window a scrollbar
  fills the last column inside the border, over the window's rows only: `█` thumb and `░` track measured in half rows (the
  thumb is `max(2, round(2 * window * window / 30))` halves at `round(offset / (30 - window) * (2 * window - thumb))`, and a cell is
  thumb when either of its halves is). Keys scroll by 1 (`j`, `k`, arrows) or 5 (`PgUp`, `PgDn`), `Home` and `End` go to the ends, the
  offset stops at 0 and at `30 - window`, and the popup opens at the top each time. The footer `↑↓ scroll ?/Esc close` is bold and dim
  with the keys white, centred as if the arrows were four columns wide (they are drawn two). **With a window of two rows
  or fewer (80x13) Node shows other lines than the top ones** (the first two rows blank, and `End` stops at lines 24 and 25 of 30);
  that was not explained then (slice 10 explained it: see there), and the native view started only from 14 rows. Quit: width 50, `Exiting in N…` (the `…` is U+2026), `Stay to explore the results interactively.`,
  `Press q to exit, any key to stay`. The quit dialog ignores keys for its first 200 ms. The countdown text is only
  deterministic right after the dialog opens (`Exiting in 3…`).
- **Interactive mode.** (measured in slice 6) A yellow border where the panel shows text (the `Waiting for task output…` panel keeps its colour and has no banner), the
  banner `INTERACTIVE | keystrokes forwarded to task | Esc to exit` (bold yellow) centred in a row of its own under the text, inside the border, that does not shrink
  (so the text's window is one row shorter, and a banner wider than the panel wraps), and the bottom title `Esc cancel | Enter send` whatever the focus. The footer does not
  change. The frame the banner makes is the layout engine's: in the one state where the window has followed the output one row short (below) it lays the banner on the
  bottom border, as Node does.

### 3.3 Width and truncation rules, and `width_tables.rs`

- Everything in the view is placed by terminal cells, and a row is never longer than the terminal: in the captures, all
  7,124 rows that end in a border glyph end exactly in the last column.
- **`width_tables.rs` does not apply to this view.** It counts East Asian _Ambiguous_ characters as 2 columns, which
  matches how the Node CLI's static text layout (tables, `--help`) counts. The live view counts them as **1**: `─ │ ┌ ┐ └ ┘ ━ ┃ ┏ ┓ ┗ ┛ █ ● • · — ↑ ↓ …`
  are all Ambiguous in that table, and every row above that holds them still ends in the last column. Ratatui's width
  (`unicode-width`, non-CJK) is also 1 for them, so the native view uses ratatui's own width and **must not** call the
  `width_tables` functions. Wide (CJK, emoji) characters are 2 cells in both. Use the table only for text that the Node CLI
  prints outside the TUI.
- Task and output text: ANSI sequences in a task's output are normalised to its final screen by the `TerminalBuffer`
  (`task-runner/src/terminal-buffer.ts`) before they are stored, a task's output is capped at 256 KB, and a task
  starts in a pty of the **whole terminal's** size (`executor.ts:324`, `handler.ts:294`); only the task whose panel is on screen
  is resized afterwards, to the panel's size.

### 3.4 The service dock, measured in Node (slice 7, part 3; Node only)

Captured with `service-dock`, `service-dock-failure` and `service-dock-crash` (a project's `project.json` declares `db` as a service on a port and makes its `test` depend on it; `vis run test
--services=ephemeral` boots it for the run; the fake service is a process that listens on the port once its gate opens). The dock exists only when a task depends on a service that is not already
running, so **no run the native `run` can read ever has one** (it reads neither a `project.json` nor a `dependsOn`): such a run is Node's, before anything is written
(`a_service_with_a_task_that_depends_on_it_is_handed_over_before_anything_is_written`). What was measured:

- **The header** says `Running target test for 4 projects and 1 task it depends on...` (the dependency count is part of the description), and the status counts include the service's task:
  `5 total`, `✓ 1` once it is ready. The service row is **not** in the task list (the list shows only the four tests); its own task is the dock's row.
- **Three looks.** *Booting* (a service is pending or starting): a single-border panel, cyan, `┌ Services (starting) ─┐` and `└ Tab to focus services ─┘`, one row per service:
  `>`-column (blank unless the dock has the focus), a 3-wide status cell (`⠷` cyan spinner while starting, `·` gray pending, `●` bold green ready, `✖` bold red failed or crashed), the id in 28 columns (bold + inverse
  on the active row of the focused dock), then the detail, dim (`db: booting` = the last log line, `running, port 47311` once ready, the error text for a crash, in red and not dim), clipped with `…`.
  *Ready and not focused*: collapsed to a 3-row single-border gray box holding a pill, `● Services   1 / 1 running  app:db  [Tab ↓]` (a bold green `● Services`, the count, the ready ids dim, `[Tab ↓]` dim).
  *Crashed* (a service failed or crashed): red border, title `Services (crashed)`, and above the rows a bold red `✖ Service crashed: <id>` with the last three log lines in dim red, indented by 3.
  *Focused* (`Tab` from the list view): the heavy border `┏━┓┃┗━┛`, white, the title `Services`, bottom title `↑↓ select  Enter logs  Esc back`, or `↑↓ select  Enter logs  R retry  Esc back` when something crashed.
- **Size.** The dock sits under the task panel and above the footer, outside the panel/output split; the task panel keeps its content and the dock takes the rest in a 2:1 share with a minimum of 6 rows
  (`flexGrow` 2, `minHeight` 6). 120x40 (38 rows above the footer): booting list 21 rows, dock 17; focused with a finished list: list 17, dock 21; the collapsed pill is 3 rows and the list takes the rest. 80x24 (22 rows):
  booting list 16, dock 6; focused: list 12, dock 10. 99x30: pill at 3 rows, focused dock from row 14 to 27. The header wraps as the layout engine says (80 columns: two rows).
- **Keys.** `Tab` from the list view focuses the dock (from the output panel `Tab` goes to the dock first, source: `vis-task-runner-app.tsx`); `↑` `↓` select a service; `Enter` shows the selected service's log in the output panel (side by side at 100 columns and up, stacked below:
  the title is `• app:db`, the bottom title `⏎ FULLSCREEN  f FOLLOW`, no `i INPUT`: a log has no pty behind it) and `Esc` goes back to the dock, `Esc` again to the list; `R` on a failed or crashed service
  boots it again (the dock goes `Services (starting)` and `running, port` once up; the tasks that were skipped stay skipped: `service-dock-failure`).
- **States.** Boot failure (the service exited before its port was up): the dependent task is skipped (`—`), `✗ 1` counts the service, the dock is red with `exited-before-ready` as the detail; a crash after
  ready: the dock turns red with the service's last lines, the run goes on and ends clean (`✓ 5`, exit status 0: the service's end is not a failed task); leaving the view stops the services (source: `cleanupEphemeralServices` reads their pid files and sends
  SIGTERM to the groups, SIGKILL after 1.5 s), and no process was left in the captures (`track_files`).
- **What native would need** for this: the project and target config reader (`project.json`, `options.service`, `dependsOn`, presets), the task graph with dependencies (Node starts a task's dependencies first), the service bootstrap (a Node script
  that spawns the service detached, waits for its readiness probe and reports through marker lines; or an equivalent), the readiness probe, the retry, the cleanup of the ephemeral directory and pid files, and the dock itself. That is a
  slice of its own (estimated 8 to 10 days with the dependency graph); until then every such run hands over before any side effect.

## 4. Input model

One reader. A single thread reads stdin in raw mode and decodes keys; nothing else reads the terminal. In Node the
reader is the renderer's input layer, and the same loop forwards keys to a task when interactive mode is on. The native
view does the same with crossterm's event reader.

**Bytes of one read are one input, and so is the state they are handled with.** The renderer's input parser
(`packages/terminal/tui/src/ink/input-parser.ts`) cuts a read into events: every escape sequence is one event, and the text between
sequences is **one** event, except that `0x7f`, `0x08` and `0x03` are always alone. `jj` or `qq` sent together are the one
input `jj`, which no handler acts on (the harness found this when `qq` did not quit); typed into the filter bar it is text,
whole. And **all events of one read are handled against the state of the last frame**: the handlers close over the render's
`state` and React draws between ticks, so `j` then `Down` in one write move the selection once (`keys-cached`,
`together-j-down`) and `e`, `Left`, `f` typed into the bar in one write leave `f` where `e` was. What a handler writes reaches
the store at once, so the last write wins. A person typing cannot hit either; a paste and a test harness can. Slice 1 decoded each
key separately (the usual behaviour) and called the difference deliberate; **slice 2 reproduces Node** (the owner's ruling is the
same look and keys) in `src/tty/input.rs` (the parser, ported) and `src/run/live/state.rs` (`State::press_all`, which takes the snapshot).

**What a press is** (`parse-keypress.ts` and `use-input.ts`, ported): the handlers get an `input` string and flags. A letter,
digit or space is its own text; `Ctrl` and a letter is the **letter** with `ctrl` set, and the list, popup and dialog handlers
look only at the text, so `Ctrl-K` moves up and `Ctrl-Q` opens the quit dialog (and confirms it); only `Ctrl-C` is looked for
(finding 18). `ESC` and a letter or digit is `Alt` with the text, and `ESC` and any other character is that character. Named keys (arrows,
`PgUp`, `PgDn`, `Home`, `End`, `Delete`, `Tab`, `Backspace`, the function keys) type nothing; `Enter` is `\r` and named
`return`, `\n` is named `enter` and is not `return`. An escape sequence with no key name (a focus report, a cursor position, a mouse
report) is not delivered at all. In the quit dialog every delivered press other than `q` cancels, a function key or `Left` included.

**The reader is not `crossterm`'s, and it differs from Node's in one thing.** The view asks the terminal for its colours
(section 3.1), and the answers come back on the input as `ESC ] ... BEL` or `ESC ] ... ESC \`. Node's parser takes such a
reply for `Alt-]` and then the text of the rest, which would cancel the quit dialog and be typed into the filter bar (finding 19;
not observed, the harness does not answer queries). The native decoder **swallows** such strings until `BEL` or `ST` however the
reads cut them (OSC, DCS, APC, PM, SOS), and gives up on one on `Ctrl-C` or after 300 ms: that is the one deliberate difference of
the input path. `crossterm` would report them as an `Alt-]` and plain characters, and it loops when a hung-up terminal reads zero
bytes or fails with `EIO`; the native reader reports a failed or empty read as "closed" and the view ends. A lone `ESC` waits 20 ms
for the rest of a sequence (Node's `pendingInputFlushDelayMilliseconds`) before it is `Esc`.

Keys (source, confirmed by the `navigation`, `filter`, `help`, `quit-dialog`, `stdin-interactive` and `rerun-retry` captures):

| scope                | key                             | action                                                                                                                               |
| -------------------- | ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| global               | `Ctrl-C`                        | exit now, no dialog (writes `?1049l ?25h`, exit status 1 when it is a signal)                                                        |
| global               | `?`                             | toggle help; `Esc` closes it; `q` leaves it and opens the quit dialog (`help` step 10)                                               |
| global               | `q`                             | open the quit dialog; again `q` confirms; any other key cancels                                                                      |
| global, run done     | `r`                             | rerun all tasks                                                                                                                      |
| global, run done     | `R`                             | retry the selected failed task                                                                                                       |
| global               | `F`                             | cycle the status filter: all, failed, running, passed                                                                                |
| list, split-tasks    | `j` `k` `↓` `↑`                 | move the selection                                                                                                                   |
| list, split-tasks    | `Enter`                         | list to split, output focused                                                                                                        |
| list, split-tasks    | `/`                             | text filter bar                                                                                                                      |
| list, split-tasks    | `1` `2`                         | pin the selected task to slot 1 or 2; `0` clears the pins                                                                            |
| list                 | Esc                             | clear the filter text                                                                                                                |
| split                | `Tab`                           | switch panel                                                                                                                         |
| split, fullscreen    | `Esc`                           | back one level: fullscreen to split (output focused), then focus to the list panel, then the list view (`navigation` steps 21 to 23) |
| split output         | `Enter`                         | fullscreen                                                                                                                           |
| output               | `j` `k` `↓` `↑`                 | scroll 1 line and turn follow off                                                                                                    |
| output               | `PgUp` `PgDn` `Ctrl-u` `Ctrl-d` | scroll 12 lines                                                                                                                      |
| output               | `Home` / `End`                  | to the top / to the bottom and follow                                                                                                |
| output               | `f`                             | toggle follow                                                                                                                        |
| output, task running | `i`                             | interactive mode: every key goes to the task's pty; `Esc` leaves, and is never forwarded                                             |

The paging keys do nothing in the task list (finding 5), and while the `/` bar is open `q`, `?`, `r` and `R` are still
handled globally (finding 2) **once the run is over**: `r` and `R` are taken only then (`state.done`), and while the run goes they fall through, the bar types them
(finding 44). **Native today** (slice 6): every key of the table, at every size, in every state a run can be in (a rerun and a retry are drawn and executed
as Node does them: sections 3.2 and 10, "Slice 6: what landed").

**Stdin passthrough** (`i`, slice 6): the key is re-encoded to the bytes a terminal would send and written to the pty of the task shown, by the first match of
this list (`vis-task-runner-app.tsx`): `Esc` leaves the mode and is never forwarded; `Enter` is `\r`; the four arrows are `ESC [ A` to `D` whatever modifier they have
(and whatever mode the task asked for); `Backspace` (and `Ctrl-H`, `Alt-Backspace`) is `DEL`; `Delete`, `Home`, `End`, `PgUp` and `PgDn` are `ESC [ 3 ~`, `ESC [ H`, `ESC [ F`, `ESC [ 5 ~` and
`ESC [ 6 ~`; `Tab` and `Shift-Tab` are a tab; `Ctrl` and a letter is the control byte (**`Ctrl-C` is `0x03` for the task: the view does not leave**), `Ctrl` and anything else is dropped (`Ctrl-\`, `Ctrl-]`,
`Ctrl-Space`); any other key that has text is that text as it stands (an `Alt` letter loses its `ESC`, a paste or two keys of one read are one write, `q`, `?`, `r` and `F` are the task's);
a key with no text and no byte (a function key, Insert) is nothing. While the mode is on the app's own handler is off: no key but `Esc` acts on the view.
The mode ends by itself when the task is over, and **here also when the panel comes to show another task** (a deliberate difference: Node goes on typing into the task at that position, which with
the status filter on `running` is the next running task after one ends: finding 49). The runner's call is `ControlMessage::Write { index, data }`.

## 5. What native `run` has, and what it lacks

| piece                                                        | native today                                                                                                                                                                              | for the live view                                                                       |
| ------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| workspace, graph, task keys, cache lookup                    | yes (`src/run/mod.rs`): a run whose tasks all hit the cache                                                                                                                               | enough for slice 1                                                                      |
| running tasks that miss                                      | yes (`src/run/miss.rs`) through `task_runner_core::ConcurrentRunner`, one runner per task, `pty_size: None`; the live view runs them on ptys (`src/run/live/exec.rs`, slice 3)           | done in slice 3: `StdinMode::Pty` and the terminal's size                               |
| a pty for a task                                             | **in the core already**: `task-runner/native/core/src/concurrent/pty.rs` (`portable-pty` 0.9; `mac_pty.rs`; `win_pty.rs` for ConPTY), `ProcessEvent::Stdout` carries raw chunks for a pty | nothing new to write, wire it                                                           |
| write to a task / resize its pty / kill / abort              | `ControlMessage::{Write, Resize, Kill, Abort}` in the core                                                                                                                                | wire them to the input reader and SIGWINCH                                              |
| terminal state of a task's output                            | yes: `TerminalBuffer` ported (`termbuf.rs`, slice 3), and the panel's text renderer (`rich.rs`, slice 4); no emulator crate                                                               | done (section 6.3)                                                                      |
| alternate screen and a ratatui app                           | only the inline spike in `src/tty/` (spinner, y/N prompt, terminal restore with signal handlers)                                                                                          | the whole view                                                                          |
| rerun / retry loop                                           | yes since slice 6 (`sched.rs`: `rerun`, `retry`; `mod.rs`: `drive`)                                                                                                                         | done in slice 6                                                                         |
| `task.cache = false` for tasks run on a pty, as Node sets it | n/a                                                                                                                                                                                       | match it (finding 10)                                                                   |
| exit summary                                                 | yes for a non-terminal run (`render.rs`)                                                                                                                                                  | reuse it, with the status lines and output order Node prints after a TUI                |
| persistent tasks / service dock                              | persistent tasks since slice 7 (`sched.rs`: `Persist`); the dock is Node's                                                                                                                | done / Node (section 3.4)                                                               |

The binary already links the task runner core, `ratatui` 0.30 (crossterm backend) and `portable-pty` (through the core), so
no new top-level dependency is needed except a terminal emulator for task output, and possibly `unicode-width` if the
`ratatui` re-export is not enough. The spike's inline backend, `StreamBackend` (asks the cursor position on the stream it
draws to), is not needed for an alternate screen.

## 6. Rendering approach

### 6.1 One ratatui `Terminal` on the alternate screen

`Terminal<CrosstermBackend<Stdout>>`, no inline viewport. Enter with `EnterAlternateScreen` + hide cursor + raw mode;
write the OSC title first. Draw on every state change and on a 100 ms tick (spinner and elapsed time), never faster.
Wrap each `draw` in `?2026h ... ?2026l` by writing the sequences around `terminal.draw` to the backend writer (crossterm
has `BeginSynchronizedUpdate`/`EndSynchronizedUpdate`).

ratatui diffs against the previous buffer and writes only changed cells; Node rewrites every row. The two reach the same
screen, which is what the `screen` and `style` levels compare. The `envelope` level compares only the head, the tail
and what is written after leaving, which the native view writes by hand (3.1) to match byte for byte.

### 6.2 Widgets

A custom widget per region rather than stock `Block`/`List`, because the measured layout depends on things the stock
widgets do not do: the heavy and light borders with a title on the border (`Block` titles are close, but not the filler
rule), the right-aligned duration inside the border, the scrollbar glyphs `█`/`░` (the stock `Scrollbar` can use them),
the dialog's background colour with content visible around it (`Clear` plus a styled `Block`), and the title wrap
rule. Store the state in one struct that mirrors `TaskStore` (view mode, focus, filter, status filter, pins, interactive
flag, per-task output and follow state) and render from it as a pure function of (state, size, tick). That function is
what the replay harness tests.

### 6.3 Task output

Node stores each task's output as its final screen (`TerminalBuffer`, which interprets cursor movement, erase and colour and
keeps the colours in its text) and the panel hands that string to a `Text` node. There is no terminal emulator in the path, so
**no emulator crate is linked**: the section's first plan (a `vt100`-style crate) would have been the wrong model, because the
cell grid such a crate keeps is not what Node's panel shows (Node's buffer has no wide characters, no scrolling region, no
alternate screen, a column is a UTF-16 unit, and it keeps the text and the colours of a line instead of cells). Slice 3 ported the
buffer (`termbuf.rs`, 400 cases from Node's own class), slice 4 ports the other half, `src/run/live/rich.rs`: the string's SGR
sequences become cell styles, and the text is wrapped by a port of `wordWrap` of `@visulima/string` (`BREAK_WORDS`, no trimming),
checked on 700 texts that Node's own `Text` rendered (`tests/fixtures/output_wrap_corpus.json`). Nothing a task writes reaches the
real terminal from there: every escape sequence but plain SGR is dropped, control characters are left out, and a cell carries no byte
the view's own backend does not write itself (`tests/run_view_pty.rs`, `tests/screen_pty.rs`). Memory is what Node's is: 256 KB of
text per task (the buffer's cap, in UTF-16 units) plus the wrapped rows of the one task on screen.

### 6.4 Colours

Match what Node sends: palette colour 8 (`38;5;8`) for the footer separator, SGR 2 (dim) for key labels, the `total`
count and secondary text, true colour only for the dialog background (`48;2;30;30;30`), and the named ANSI colours
(red, green, cyan, yellow, white) elsewhere, so the view follows the user's palette as Node does. No `#7f7f7f` is ever
written; the captures' emulator would have shown palette 8 as that hex, and the harness now keeps it as `brightblack`.

### 6.5 Layout: the engine Node's renderer uses, not a rule per size

Node's screen is a tree of boxes laid out by the layout engine (`@visulima/tui` is a React-based renderer) and painted in tree order with no background fill. Until slice 4 the native view
reproduced measured results (the list panel's width at eight widths, the wrapped header at 707 widths: `list_width`, `compact_header` and their fixture, removed in slice 5); the stacked layout showed that this does not scale: the
list's height is the result of a flex shrink against a panel whose size depends on how far its output is scrolled, the list's scroll view collapses to no row at
80x24, and its content overflows into the panel beside it. Slice 5 therefore ports the part of the engine the tree uses and builds Node's tree.

- `src/run/live/flex.rs`: the subset of the engine's `calculateLayoutImpl` the view's tree uses (rows and columns, grow and shrink, percent and fixed sizes, padding,
  border, `justify-content`, `align-items`, text that measures itself, and a negative top margin for the scroll offset), in single precision, with the `AtMost` rules, the
  collapse of a box measured at most nothing, and the rounding to cells (a text node's left edge down and its right edge up). Held to 380 random trees laid out by
  the layout engine itself (`tests/fixtures/flex_corpus.json`, `corpus/flex.mjs.in`; no margin and no scroll overflow in them, the frame corpus covers the margin):
  equal on 376, and the four that differ are pinned by index in the test (text that wraps in a box that has shrunk below its longest word). The engine also has
  the sizing of `overflow: scroll`, which the tree does not use and nothing tests. Not ported: wrapping, gaps, absolute boxes, minimum and maximum sizes, baselines. the engine's `StretchFlexBasis` erratum is **off** in the renderer's config
  (checked: with it on an order of magnitude more of the random trees differ).
- `src/run/live/scene.rs`: `VisTaskRunnerApp`'s tree for the list, the side-by-side split, the stacked split and fullscreen (`TaskListPanel`, its header, its scroll
  view of rows, the slots' panel, the filter bar; the output panel as boxes of its size; the footer as a box of its height), laid out and painted in tree order
  (a box's border, its text, then its children, clipped by an `overflow: hidden` ancestor). What a box paints replaces the cells under it, so the list's rows that
  overflow the list are visible where the panel does not paint over them. The output panel's frame and titles (`outpanel.rs`) and the footer (`draw.rs`) are drawn
  by their own code at the rectangle the tree gives them.
- **The scroll view feeds back, and React's order decides what is drawn** (`pane.rs`, `scene::settle`). `ScrollView` keeps the offset, the content's and the window's
  height in refs that its callbacks read and write at once, and in state that the next render draws with; it reads the sizes after a layout (the items in a layout
  effect, then the content effect for the height that was *rendered*, then the window), and the window's height, the bar and `marginTop: -offset` change the next
  layout. `settle` runs commit after commit until no state changes, as React does, and the last tree laid out is the one that is drawn. Three rules came out of
  Node's own trace (the component library's `ScrollView` copied, instrumented and bundled in place of the real one): only a component whose state changed (or whose
  parent rendered) re-measures, so a scroll view that nothing touched keeps its states while the layout around it changes; the bar's wrapper coming or going mounts
  the window's component anew, which reports its content again as if it had grown from nothing and follows to the bottom; and crossing the 100-column switch mounts
  both panels anew (finding 37). The app renders on a key, a tick, a resize and a task's news (`State::app_render`); an idle frame measures nothing again.
- **The oracle.** Node's own app (the real store and components) renders a frame without a terminal once `renderToString` is given a terminal of the size wanted
  (`corpus/app-probe.tsx.in`, `corpus/app-frames.mjs.in`): `tests/fixtures/app_frames_corpus.json` holds 160 frames at 44, 60, 80, 99 and 120 columns, the four views and
  running, done, scrolled, filtered and pinned states, and `the_frames_equal_the_ones_node_draws` holds the tree to them cell for cell except the scrollbar's glyph
  column (below). The whole grid (1,876 frames, 40 to 160 columns, 10 to 40 rows) is equal the same way; about 98% of the frames are equal with the glyphs too.

## 7. Resize, suspend and signals

- **SIGWINCH** (resize): re-read the size, clear the screen and draw it whole at the new size (also when the size is what it was: a window
  dragged smaller and larger again has lost what lay outside the smaller one, and a diff of two equal frames would paint nothing over the gap; found by the
  resize storm in `run_view_pty.rs`), lay the screen out again as an app render (section 6.5: crossing 100 columns mounts the panels anew), and for the task whose output panel
  is on screen send `ControlMessage::Resize` with the panel's size. Node starts every task's pty at the whole terminal's
  size (`executor.ts:324`, `handler.ts:294`, including a retry) and later resizes only the viewed task, from an
  approximation of the panel (`columns - floor(columns * 0.4) - 2` when split horizontally, source; finding 13). Parity
  means the same: full size at start, the viewed task resized. The `streaming-resize` capture holds the screens to match
  after 70x30, 60x20 and 140x45.
- **SIGINT / SIGTERM** (slice 1 does this): in raw mode Ctrl-C arrives as a key, not a signal, and Node exits at once with
  no dialog (`ctrl-c-key`: exit 0 after the summary prints; `ctrl-c-signal`: exit 1 and `?1049l ?25h` written first).
  A signal sent from outside takes the same path as Node's handler: restore the terminal (the spike's `Session` already
  restores raw mode and the cursor from a signal handler, async-signal-safe), then end with status 1 for the signal case.
  Tasks are killed with `ControlMessage::Abort { graceful: true }` first, so their exit codes are as Node reports them.
  The restore leaves the alternate screen (once: a flag says whether it is on, and the first restore clears it) after
  the bytes that end a frame cut short by the signal (`CAN`, `SGR 0`, `?2026l`), then shows the cursor. SIGINT and
  SIGTERM then `_exit(1)`. Node's own handler also erases the last frame's rows **on the normal screen** after leaving
  (`ctrl-c-signal` raw bytes; finding 17); the native view does not copy that, so `ctrl-c-signal` differs at
  the `envelope` level by exactly that (slice 3: `envelope.tail_before_leave`, below).
  **Slice 3 adds the tasks to every one of these paths** (`src/tty/children.rs`): the process group of each task that
  has started is recorded, and the handler of SIGINT, SIGTERM, SIGHUP and SIGQUIT and the panic hook stop the recorded
  groups before the process ends and before it writes anything to the terminal (a terminal that has stopped reading would
  hold the restore up for good): SIGTERM at once (Node sends it once), SIGKILL after 1.5 s to a group that is still there,
  which Node does not (it leaves such a task running); the sweep keeps the groups it began with, so a background process
  of a task that died of the SIGTERM is still found. A panic on a thread other than the one that draws (the runtime that
  runs the tasks, a reader of a pty) does the same, lets a frame that is being written finish, lets none begin, and ends
  the process with status 101. A second signal while the first is handled waits for it
  (the handler blocks the four signals and a first-entrant guard returns for a late copy), and a task whose start
  raced the sweep is killed by whoever records it.
- **SIGTSTP / SIGCONT** (Ctrl-Z): the spike does not handle them. Node does not either (the process is stopped with the
  alternate screen on, and on `fg` the terminal still shows the last frame until the next draw). Parity is to do nothing special; on
  SIGCONT redraw fully (it costs nothing and avoids a stale frame). Not captured; decide in review.
- **SIGHUP / SIGQUIT**: as the spike: restore and re-raise (slice 1 does this).
- **Panic**: the panic hook restores the terminal, alternate screen included, before the message is written, so the message
  is on the normal screen (slice 1 does this).
- **A hung-up terminal**: the input reader reports a failed or empty read as "closed" and the view ends; it does not spin.
- **Signals and the thread pool**: the cache lookups run on a thread pool before the view starts; on a terminal its workers
  block the signals the view handles, so a handler always runs on the thread that draws.
- The view runs only when stdout and stderr are terminals and `TERM` is not `dumb`, as the hand-over rule already says.

## 8. What stays with Node, and why

- **OSC title.** Node writes it before the view. The native view writes the same sequence itself (it is one line, section 3.1);
  the value is the root package name, which the native side already reads (`package_json.rs`).
- **Tips, upgrade notice, sponsor line, MCP promo** (`postCommandPlugin`, `src/plugins/post-command.ts`, `src/util/tips.ts`): random
  and network-backed (the upgrade check is a remote lookup with a cache). They run after the view closes and are not part of
  the screen. The native binary runs the view and the exit summary, then **hands the post-command step to Node**: it spawns
  the Node CLI with a hidden flag/entry that runs only `postCommandPlugin`, or leaves it undone until Node owns the
  notice code path (decision for slice 8). Until then a native terminal run would silently lose the upgrade notice, which is
  an observable difference, so slice 8 is a gate for switching the route on, not an extra.
  **Slice 1's decision: the native terminal run answers only when `VIS_CLI_TEST` is set** (non-empty), which is the one
  variable all four of those (`tips.ts`, `sponsor.ts`, `upgrade-check.ts`, `mcp-promote.ts`) read to print nothing, so
  there Node prints exactly what the native view prints. Without it the run is Node's, before anything is written
  (`RUN_TERMINAL_NOTICES`). That is the whole switch: no variable exists only for the view, a person does not have it set,
  and slice 8 removes the requirement when the post-command step is solved. (The same variable still sends a run off a
  terminal to Node, as before.)
- **Persistent tasks, services and the dock**: a target that a literal config makes persistent (`tasks.<target>.options` exactly `{ persistent: true }`) is a run of
  long-lived tasks and is native since slice 7 (every project that has the target runs it so). Everything else about them stays Node's and hands over before any side effect:
  `preset`, any other option, a `service`, `dependsOn`, a `project.json` or overlay that makes a task persistent for some projects only, and the **service dock**, which Node
  draws only for a service some task depends on (captured, section 3.4, never drawn natively). `--dry-run` and graph output, **interactive pickers**: Node, until their own slices.
- **Every config key the native `vis_config.rs` cannot read as data** (`INERT_RUN_KEYS` is the existing allow-list).
  Hand-over rules for terminal runs are the existing ones plus: every other key of `tui` and `run` is Node's, `run.outputStyle` included (Node does not read it:
  finding 53). `tui.autoExit` (a boolean, or a whole number of seconds up to 3600) and `run.quietOnSuccess` (a boolean) are read from a literal
  config for every terminal run since slice 7 (`vis_config::read_run_config`, terminal runs only: off a terminal they still send the run to Node), a run of cache
  hits included (slice 3 had it for runs that execute tasks only). `--output-style=<style>` is read on a terminal run (slice 7; off a terminal it is Node's).

## 9. Exit and the exit summary

After the view closes, on the normal screen (captured, `confirm-quit` steps):

```
 VIS  •  Successfully ran target build for 4 projects

   ✓  4 tasks completed  ·  Took        <D>

  ✓  vis run app:build

     app: bundling
     app: done
  ...
```

Per-task status lines (`✓ vis run <id>` with `[local cache]`, `[skipped]`, `[stopped]`, `[retried Nx]` suffixes), a banner
(`Successfully ran`, or the failure form), `N tasks completed · Took <total>` (`N tasks completed (4 read from cache) · Took ...`
when tasks were cache hits; `cached-rerun`), then each task's output, successes first and
failures last, unless the output style is `quiet`. The native non-terminal renderer (`render.rs`) already prints this
family; the terminal form differs in that the output comes from the pty (already normalised) and the status lines come
before it. `Took` is measured to the moment of exit, so it includes the time the view stayed open (finding 1): native
should match for parity, and the finding is reported to be fixed in Node separately.

**The exit summary is printed once for every start of the run** (finding 42): after `r` twice, three times, each with the time of its own printing; a retry starts no run and
adds nothing. `Took` runs from the store's start time, which `r` sets to the moment it is pressed (finding 43).

Exit status (owner's ruling of 2026-12-26, finding 14): the view ends the run with the status the same run without a terminal ends with: **1 while a task of the run is failed
when the view closes, 0 otherwise**, in Node and in native (`viewExitCode` in `src/tui/components/task-store.ts`, set by `handler.ts` once the view is closed; `State::exit_code` in
`live/state.rs`). It follows the state of the tasks at the end of the run, so a retry (`R`) or a rerun (`r`) that made everything pass gives 0, and a task a quit killed
(`q q`, the countdown) ends failed (143) and gives 1. **`Ctrl-C` typed as a key keeps 0** (it marks the store `interrupted`), and SIGINT, SIGTERM and SIGHUP keep their own (1, 1 and
the signal). The exit summary was already printed by then, so nothing more is printed for the failure (a run without a terminal prints "Some tasks failed." and the tails; the view's summary has
the tasks' output already). Scripts that relied on 0 after a failed run in a terminal will notice. (Before the ruling Node exited 0 and the first six slices held native to that; the
captures of the 23 scenario/size pairs that end with a failed task were changed in their exit status and nothing else.)

## 10. Slice plan

Order matters: each slice lands behind the existing hand-over, so a terminal run stays Node's until the last slice flips
the route; every slice before it is tested by replaying the scenarios against a native binary. The gate that keeps
people on Node meanwhile is `VIS_CLI_TEST` (section 8): the replay harness sets it for every run, so the route is on for
the replay and for nothing else, with no variable that exists only for the view.
Estimates are for one person who knows the code, in working days including tests.

| #   | slice                                                                                                                                                                                                                                                                                           | adds                                        | proves with                                                                                                                 | size    |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | ------- |
| 1   | **Cached run, static frame (landed).** The terminal path of the native `run` (answered only with `VIS_CLI_TEST` set) for a run whose tasks are all cache hits: alternate screen, title, the list panel, header, footer, status summary, quit dialog, `q`, exit summary; no pty and no execution | the view for the `cached-view` scenario     | `cached-view`: `screen`+`style`+`envelope`, 80x24 and 120x40                                                                | 7 to 9  |
| 2   | **Navigation in the list (landed).** `j/k`/arrows, selection, filter bar and status filter, help dialog, too-small screen, pins                                                                                                                                                                 | the key table's list rows                   | `help`, `filter`, `terminal-too-small`, the list part of `navigation`, on their cached twins (section 10, "Slice 2")        | 4 to 5  |
| 3   | **Task execution on ptys with live status (landed):** spinner, `⠋` rows, durations, parallel-slot panel, failure state, exit summary for failures, Ctrl-C                                                                                                                                                    | the miss path (`miss.rs`) wired to the view | their `-native` twins (section 10, "Slice 3")                                                                              | 6 to 8  |
| 4   | **Split and fullscreen output (landed):** panels, borders, titles, scrollbar, scrolling keys, follow, task output through the buffer and the wrap                                                                                                                                                                       | 6.3                                         | `navigation`, `streaming-resize` (without resize), output parts of `failing-task`                                           | 8 to 10 |
| 5   | **Resize, the stacked layout and a list that scrolls (landed):** SIGWINCH, pty `Resize`, the layout engine (section 6.5), the vertical layout, the title wrap rule                                                                                                                                                                                                                         | section 7                                   | `streaming-resize`, resize steps in `terminal-too-small`                                                                    | 3 to 4  |
| 6   | **Interactive input `i`, stdin passthrough; `r` rerun, `R` retry (landed)**                                                                                                                                                                                                                                                                  | the input model's last rows                 | `stdin-interactive`, `rerun-retry`, `cached-rerun` rerun step (twins, section 10, "Slice 6")                                  | 5 to 6  |
| 7   | Config keys (`tui.autoExit`, `quietOnSuccess`, `--output-style`), persistent tasks and the service dock (part 1 landed)                                                                                                                                                                                              | the rest of section 8's list                | new `service-dock` scenarios (to capture first)                                                                             | 6 to 8  |
| 8   | Post-command hand-off, route flip, removal of the test-only switch, Windows decision                                                                                                                                                                                                            | the gate                                    | all scenarios, on CI; manual run on Linux, macOS, Windows                                                                   | 3 to 5  |

About 42 to 55 working days in total; slices 3 and 4 hold most of the risk. (Slices 2 to 8 reuse `cached-rerun`, `navigation` and the others as the references; each can be compared in part with `harness.py compare --step <name>`.)

### Slice 1: what landed

**Result.** `cached-view` replayed against the native binary (`VIS_PARITY_DECLINE=1`, Node filling the cache with
`--pre-vis`): 80x24 and 120x40 compare **exact** at `envelope`, `screen` and `style`; no accepted difference was needed.
The layout rules below were also held against fresh Node captures at 79x24, 81x25, 99x24, 101x23, 119x39, 121x41, 200x50
and 80x12 (the odd sizes decide how the dialog's half rounds): exact at all three levels. (Slice 2 stopped answering 80x12: the
help popup and the filter bar need 14 rows; its capture was removed from `cached-view-sizes`. Slice 10 lifted the limit.)

**Which cached runs are native now.** A run of `vis run <target>` (no flag) on a terminal, where _every_ of these holds:

- `VIS_CLI_TEST` is set and non-empty (section 8); stdin, stdout and stderr are terminals; the process is the foreground job;
  `CI` and `CONTINUOUS_INTEGRATION` are unset; not Windows; `TERM=xterm-256color`; the colour level Node's renderer
  finds is 3 (true colour: `COLORTERM=truecolor`; with `24bit` it writes the dialog background as 256 colours, and a CI
  agent variable lowers it further); none of `NO_COLOR`, `FORCE_COLOR`, `NODE_DISABLE_COLORS`, `INK_SCREEN_READER`; standard
  input can be polled; and the other variables that already sent a piped run to Node
  (`NODE_ONLY_VARIABLES` but `VIS_CLI_TEST`, `NODE_OPTIONS`, `CEREBRO_*`, `NODE_ENV=debug|test`).
- The workspace is one the cached path already answered (script-only pnpm workspace, literal config with inert keys, fresh
  lockfile, no pins, no registered service) **and its projects depend on none of the others**: Node starts the tasks of a
  project that depends on others first, which fixes the order of `.vis/last-summary.json`; the fixture of `cached-view`
  therefore drops its one dependency (`independent`, recaptured from Node, unchanged but for the padding around `Took`).
- Every task is a clean hit with no outputs to restore; the output of each is plain text (no escape or control character,
  at most 200 KB); the task ids are in collation order along the project order.
- The root `package.json` name is absent, falsy, or a string without control characters (it is the window title); no
  manifest of the root or a project names, and the root does not have installed, the package Node's preflight offers to alias
  (`src/preflight/vite-client-override.ts`: Node asks that question first on a terminal).
- The screen is big enough for exactly this layout, measured at 80 columns and generalised, then checked at the sizes
  above: columns >= 40, rows >= 12, the title (`Completed target <t> for N projects (<duration>)`) at most `columns - 30`
  cells (Node wraps it otherwise; at 80 columns that is ten characters of duration), the hints and summary on one footer row
  (`columns >= 68` for four tasks), every task on its own row (`rows >= tasks + 7`, else Node adds a scrollbar), the exit
  summary's widest line no wider than the terminal. (Slice 2 tightens these because of the keys: below.)

Anything else on a terminal still goes to Node **before any byte is written and before the service registry or the summary
file is touched**, with a reason in the decline log (`RUN_TERMINAL_NOTICES`, `_ENVIRONMENT`, `_RUN`, `_VIEW`): tasks that
miss, `--no-cache`/`--parallel`, outputs, a title the view will not write, a layout it does not draw. Off a terminal nothing
changed (`VIS_CLI_TEST` still sends a piped run to Node; the existing parity tests stay green).

**What the view does.** Draws the finished list (green border, `✓ N` dim for hits), the footer, the quit dialog; `q` opens
the dialog, a second `q` after 200 ms (or the countdown reaching 0 after 3 s) closes the view, any other key closes the
dialog, `Ctrl-C` leaves at once; then the exit summary is written on the normal screen (`✓ vis run <id>   [local cache]`
lines, banner, `N tasks completed (N read from cache) · Took <time since the run started>`, each task's output). A resize
redraws at the new size (below 40x10, Node's yellow `Terminal too small` text, measured at 30x8 only). `.vis/last-summary.json`
and the service registry are written as for any run of hits, before the screen is touched (Node writes the summary when the
runner ends, before the view waits). SIGINT/SIGTERM restore and exit 1, SIGHUP/SIGQUIT restore and die by the signal, a
panic restores before its message.

**What is deliberately not there (slice 2 and later; slice 2 has the list keys, see below).** Every key but `q` and `Ctrl-C` did nothing: `j`/`k`/arrows, `?`, `F`, `/`,
`r`, `Enter`, `1`/`2`/`0`, `Tab`. The footer advertises several of them, which is why the view only runs behind
`VIS_CLI_TEST`. A resize after the start can reach layouts the entry check declines (a title or footer that wraps, a list that
scrolls, a dialog that does not fit); the frame is then drawn clipped, not as Node draws it (slice 5). A multi-key read is
several keys (section 4). The OSC replies to the colour queries are swallowed; Node's app may see them as input (untested).

**Accepted differences**: none against the replay. Outside it: the per-key decoding above; the SIGINT erase on the normal
screen that Node does and the native view does not (finding 17); the too-small text beyond 30x8.

**Surprises worth knowing.**

- The fixture's projects depend on each other, so the doc's claim that `cached-view` was a run the native path answers was
  wrong until `independent` (above).
- `ratatui`'s crossterm backend writes named colours as `38;5;N`; the `style` level reads that as a different colour than
  Node's `3x` (section 3.1), so the view has its own backend.
- A cursor move was missing before the first cell of a redraw at column 0; the replay never showed it (the cursor was at 1;1),
  a pty test with a resize did.
- Rayon workers could run a signal handler while the main thread was mid-frame: they now block those signals.

**Cost** (macOS arm64 release build of this change against `origin/next` at `6ddbb536`): the binary grows by 115,984 bytes
(15,524,768 to 15,640,752; `ratatui` was already linked); `vis --version` takes 5.1 ± 2.0 ms against 4.6 ± 1.2 ms
(`hyperfine -N`, 300 runs), which is noise: the view is built only for a terminal run that reaches it. Linux, musl and
Windows were not measured; the terminal module type-checks for `x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl` and
`aarch64-unknown-linux-gnu` (a scratch crate that includes `src/tty/`; the whole crate needs a C cross compiler for its
dependencies), and `src/run/live/` is unix-only.

### Slice 2: what landed

**Result.** The cached twins replayed against the native binary (`VIS_PARITY_DECLINE=1`, Node filling the cache with
`--pre-vis`) compare **exact** (equal at `envelope`, `screen` and `style`, the steps' waits all matched) at every size the
view answers (the references are stable against Node itself: section 2). No accepted difference was needed in the replay.

| scenario (cached twin)            | sizes, exact                                           | hands over to Node        |
| --------------------------------- | ------------------------------------------------------ | ------------------------- |
| `navigation-cached` (18 steps)    | 80x24, 120x40                                          | 60x20                     |
| `filter-cached` (30 steps)        | 80x24, 120x40                                          | 60x20                     |
| `help-cached` (21 steps)          | 80x24, 120x40                                          | 60x20                     |
| `terminal-too-small-cached`       | 30x8 (then 80x24)                                      |                           |
| `terminal-too-small-cached-dialogs` | 30x8 and back: dialogs behind the notice             |                           |
| `terminal-too-small-cached-sizes` | 39x24, 100x9, 40x9, 39x9, 20x5, 28x24 (then 80x24)     |                           |
| `help-cached-sizes`               | 100x30, 81x25, 80x14, 120x47, 200x60, 78x24, 79x50     |                           |
| `filter-cached-sizes`             | 78x24, 80x14, 100x30, 120x14                           |                           |
| `keys-cached`                     | 80x24                                                  |                           |

**60x20 stays Node's** (the replay exits 70 under `VIS_PARITY_DECLINE`; with no decline switch the run goes to Node before
anything is written): at 60 columns the header's title and the footer's hints wrap, which is slice 5's rule. The measurement
is in the captures (`navigation-cached`, `filter-cached` and `help-cached` at 60x20) and is a flexbox shrink, noted here for that
slice: the header row holds the badge ` VIS ` (5), the title text (1 + the title) and a growing box of the two column titles (8 and
12); when their widths exceed the row (`columns - 4`) each shrinks in proportion to its own width, so at 60 columns the badge is 4 wide
(its trailing space goes), the title gets 36.6 columns and wraps at its last word that fits, `Cache` and `Duration` shrink to 6.2 and 9.3
and sit right aligned in their boxes, and the second row of the title starts at the title's own column. The footer wraps its hints
(a flex row with a gap of 2) when `hints + summary + 4 > columns`, keeping the summary on the first row. Neither is ported. (Node against itself differs in the scrollback of `navigation-cached` and `help-cached` at 60x20, in the exit summary's wrapped
`Took` line: a duration's width again, the known limit of the harness; the screens while the view is open are stable.)

**The original four scenarios** (`navigation`, `filter`, `help`, `terminal-too-small`) cannot be replayed against a native
binary: they run tasks (section 2). Their `compare --step` use is for the twins, whose step names are the originals' where the step
exists on a cached run (`down-j`, `down-arrow`, `up-k`, `up-arrow`, `pin-1`, `pin-2`, `clear-pins`, `status-failed`, `text-open`,
`text-typed`, `help`, `close-esc`, `too-small`, `resize-up`, ...). The steps of `navigation` from `split` on (the output panel, fullscreen,
the `Esc` chain, scrolling the output) and the states with running or failed tasks (a failure's `R RETRY` hint, the red border, the
parallel-slot panel) have no cached counterpart: they belong to slices 3 and 4 and were not compared.

**What is native now.** On a fully cached run (the shapes slice 1 answers): the selection (`j`, `k`, the arrows, stopping at both ends),
the pins (`1`, `2`, `0`, the `[1]`/`[2]` label), the status filter (`F`: all, failed, running, passed, with the yellow label in the
summary), the text filter bar (`/`, text, `Backspace`, `Enter` and `Esc`, which drop the text), the help popup (`?`, its keys, `Esc`, `?`,
`q` to the dialog) and the quit dialog (`q`, 200 ms debounce, 3 s countdown), the too-small notice and its resize. `r`, `R`, `Enter`, `Tab`
and `i` are taken where Node takes them and do nothing until slices 4 and 6.

**What changed in the entry check** (`fits` in `draw.rs`, `plan` in `mod.rs`): a terminal below 40x10 is accepted if the run would fit 80x24 (it
shows the notice and waits to be grown; the colour queries go out when it is), a terminal that reports no size (0x0, which Node draws at 80x24)
is not, and the other sizes need `rows >= max(14, tasks + 9)` (the help popup then has three rows of text, and the filter bar's two rows still
leave every task a row), `columns >= hints + the widest summary + 4` (78 for the four-task fixture: the summary can carry `[running]`) and
`columns >= longest id + 35` (the row with a pin label after the id), besides the title rule of slice 1. The summary's width is checked against
the terminal's width at the start unless that terminal is below the minimum; a run that starts in a notice and is quit while narrower than
its summary's lines prints them unwrapped, where Node wraps them at the width then (accepted, below).

**Node quirks reproduced as they are** (section 12): the filter bar cannot take `q`, `?`, `r`, `R` (finding 2); `Enter` or `Esc` clears the
bar's text (3); paging keys do nothing in the list (5); the two failure glyphs are not reached (cached runs only); several keys in one read are
one input (7) and the handlers of one read all see the state the read started from (20); `Ctrl-K`, `Ctrl-Q` and `Alt-J` act as `k`, `q` and `j` (18);
`Tab` types nothing and `Space` a space in the bar (22); the quit dialog is cancelled by any other press, `Left` and `F5` included; the popup
opens at the top each time and keeps the keys it does not know from the list; `q` from the popup closes it and opens the dialog; with both
open the popup is painted over the dialog (Node builds the dialog first); below the minimum size neither dialog is mounted, so an open one has no
countdown and no handler behind the notice and is mounted anew (from 3, popup at the top) when the terminal grows (23).

**Accepted differences.** The replies to the colour queries are swallowed, where Node probably takes them for input (finding 19); the exit
summary is not wrapped to a terminal narrower than its lines at the end of the view (see above); a filter text wider than the panel is clipped,
where Node would wrap the bar onto more rows (and its control characters, which ratatui does not draw, are left out); `Backspace` removes a
character where Node removes a UTF-16 unit (half an emoji); the keys listed above do nothing yet; a resize into a layout the entry check declines
draws a clipped frame, and a popup scrolled to its end and then enlarged is clamped where Node's scroll view keeps its offset (both slice 5). The
input path does not port what Node's terminal modes are not asked for here: the kitty keyboard protocol (`CSI ... u`: dropped), bracketed paste
(`CSI 200~` and its end are dropped, the payload is parsed as keys, not delivered whole) and the IME buffer (Node holds text above U+00FF for
50 ms). Not a difference: 60x20 and every size the check declines go to Node.

**Corrections to this document made by the captures.** The too-small text is one wrapped text, not two fixed lines (section 3.2); the
colour queries are sent with the first dialog, so a view that starts too small writes them later (section 3.1); the text filter is two rows
(a rule and the prompt) (section 3.2); the help popup is 30 lines with one wrapped, and its height rule and scrollbar are measured (section
3.2); the keys of one read are one input and see one state, which slice 1 had as a deliberate per-key difference (section 4); `Tab`, `Ctrl` and `Alt` act
as above (section 4).

**Surprises worth knowing.**

- The four scenarios the plan names could not be replayed as they are: they run tasks, so the plan's "replayed against the native binary" can only
  be held to cached twins until slice 3.
- A first draft of the help popup had its content 29 lines; the `Home`/`End` row wraps, and the wrapped line's start is the shrunk box's, not 24.
- The harness' own timing hid the quirk at first: its pty driver can coalesce two quick writes into one read, and then two keys are one input.
  The Rust pty tests sleep between keys they mean to be separate (`run_view_pty.rs`).
- Node's palette query is a hook of `Dialog`, not of the app.

**Cost** (macOS arm64 release build of this change against `origin/next` at `8e1a27b8`, built the same way): the binary grows by 33,088 bytes (15,657,280 to
15,690,368); no new dependency. `ratatui` was linked already; the input parser and the help text are the code.

### Slice 3: what landed

**Result.** The seven `-native` twins (section 2) replayed against the native binary compare **exact** at `envelope`, `screen`
and `style` (every step's wait matched) at every size they have, with one planned difference:

| scenario (twin)                    | sizes                | steps compared                                                      | result                                                         |
| ---------------------------------- | -------------------- | ------------------------------------------------------------------- | -------------------------------------------------------------- |
| `success-stays-open-native`        | 80x24, 120x40        | all 7 (running, two done, dialogs, stay, confirm-quit)              | exact                                                          |
| `failing-task-native`              | 80x24, 120x40        | all 4 (running, failed, finish, dialog + confirm-quit)              | exact                                                          |
| `ctrl-c-key-native`                | 80x24, 120x40        | both                                                                | exact                                                          |
| `ctrl-c-signal-native`             | 120x40               | both                                                                | `screen` and `style` exact; `envelope.tail_before_leave` differs |
| `auto-exit-native`                 | 80x24, 120x40        | both                                                                | exact                                                          |
| `auto-exit-failed-stays-native`    | 120x40               | all 4                                                               | exact                                                          |
| `quiet-on-success-native`          | 120x40               | both                                                                | exact                                                          |

Exact means what the compare says: the head bytes, the bytes before leaving the alternate screen, a hash of what is written
after it (the exit summary, durations normalised), every row of every step's screen, every style run, the exit status, the title,
the queries and the cursor. **Time-tolerant**, by the harness' own normalisation and not by a looser rule: a duration (`<D>`, rows
and the `Took` and title text, with the blanks next to it dropped), a spinner glyph (one glyph for all), and the `Exiting in N`
countdown, which is only compared where the scenario waits for it. Nothing else was loosened. The steps of the originals that open the
output panel (`failing-task`: `open-output`, `fullscreen`, `back-to-split`, `back-to-list`) are slice 4's: the twin leaves them out
and the originals stay the references for them.

**The one envelope difference** (finding 17, as planned): after SIGINT or SIGTERM Node writes, before its `?1049l`, the erase of the
last frame's rows (`ESC [ 2 K ESC [ 1 A` for each row, `ESC [ G`, `ESC [ ? 25 h`) and, after it, erases them again on the normal screen;
the native handler writes `CAN`, `ESC [ 0 m`, `ESC [ ? 2026 l`, `ESC [ ? 1049 l`, `ESC [ ? 25 h` and nothing else. `compare --level
envelope` says `envelope.tail_before_leave differs`; `after_leave_sha256` and the head are equal. The owner rules whether to copy the erase
(it clears rows of the user's own scrollback on the normal screen).

**Which runs are native now.** Everything slice 1 answers, and a run (`vis run <target>`, no flag) on a terminal that executes tasks:

- one or more tasks miss; the others hit, and a hit holds no outputs to restore (an entry with outputs is Node's, as beside a miss on a
  plain run). Hits are replayed as they start, and a task that starts after the first batch is keyed and looked up again, as Node does;
- the projects depend on none of the others, the task ids are in collation order along the project order (the rows are listed by id),
  `--parallel` and `--no-cache` are not given (both stay Node's);
- the config is a literal whose keys are inert for a run, plus at most `tui.autoExit` and `run.quietOnSuccess` (section 8; a run of
  hits only, with either key, is Node's);
- the screen holds the layout for the worst case of the run (`fits_run`): the title with a ten-character duration, every task a row beside the
  slots' panel, the filter bar and the widest footer, and the exit summary's widest line.

Everything else on a terminal still goes to Node **before the terminal is touched and before a task starts** (the service registry and the cache
directory are made first, as Node makes them on every run): tasks that depend on each other, a flag, outputs to restore, a computed config,
another `tui` or `run` key, a layout the view does not draw. The reason is in the decline log.

**What the view does.** The title says `Running ...` until every task has a result and `Completed ... (<time>)` after; each row is pending (`·`
bold gray, `…` and `…`), running (a spinner frame every 100 ms in bold white, `…`, the time since it started as of the last 100 ms tick), a
success or a failure (`—`, the duration) or a hit (`Local`); the border is white while the run goes and red or green once it is over; the
panel of the running slots (a rule, the running tasks, `Waiting for task...` for a slot nothing fills) shows while more than one slot's worth of
work is left; the selection jumps to the first failed row when a task fails; the footer has the running hints while the run goes and the done
hints after it (with `R RETRY` while the selected row failed), the summary `✓ n` (green), `✓ n` (dim, hits), `✗ n`, `◷ n`, `n total`, and it wraps
its hints onto lines two rows apart when they do not fit beside the summary. `tui.autoExit` opens the quit dialog by itself after a clean run and
counts down from its seconds (the dialog `q` opens counts from them too); `run.quietOnSuccess` does the same with three seconds and leaves the tasks'
output out of the exit summary. The exit summary is Node's `printExitSummary`: the rows as they stood when the view closed (a row still going is `?
[skipped]` in gray), the banner (`Successfully ran` while no task failed, even if rows are skipped; `Ran` with the failed tasks in row order otherwise), then
each task's output, successes first.

**What a task gets and leaves** (compared with a Node run in the same workspace, by a probe task that wrote its environment, directory, terminal size
and open-file limit): the environment, directory, size and limit equal Node's (the differences are the ones of the harness, not of the pty layer: the
variables the launcher sets, and `SHELL`, below). Each task is on a pty of the terminal's size with `TERM=xterm-256color` and `FORCE_COLOR=1`, through
the runner Node uses; its output is played through a port of `TerminalBuffer` (`termbuf.rs`; 400 cases from Node's own class are in
`tests/fixtures/terminal_buffer_corpus.json` and must come out equal). **No cache entry is written** (finding 10: tested by a second run that runs
the tasks again and a cache directory with no entry), `.vis/last-summary.json` says `cacheable: false` for the tasks that ran and is written when the last
task ends (before the view is left), `.vis/last-failures/<id>.json` is written as a failed task with output ends, and the exit status was **0** after `q`
whatever failed (finding 14; since slice 7 it is 1 while a task is failed, section 9).

**Ctrl-C, `q q` and the countdown while tasks run** take one path (finding 24): the running tasks that have a process get SIGTERM, the summary
prints, and the process goes on without a view: waiting tasks still start, and it ends, status 0, when none is left, after writing the summary. A
SIGINT or SIGTERM sent then aborts the tasks that run (the runner's abort, SIGKILL after its 5 s; SIGINT reports them as success), starts none and
writes no summary, as Node's runner does (source, not probed in Node). A signal sent to the process during the view stops every task group (above) and
ends it with status 1 and nothing printed.

**Restore and orphans, proved on a real pty** (`tests/screen_pty.rs`, `tests/run_view_pty.rs`): the terminal is as it was, the alternate screen left once and the
cursor shown after a quit, Ctrl-C, `q q`, SIGINT, SIGTERM, SIGHUP, SIGQUIT, a panic, a resize, a task that writes `?1049h`, a clear, mouse and title
sequences (none reaches the terminal; the exit summary shows their text), a task that prints 2.4 MB of lines and a 600 KB line (more makes a loaded machine slow: the debug build moves a megabyte or two a second through a pty), and a task that ends at the moment the view
closes (eight delays between 0 and 0.4 s); and **no process of any task survives** any of them (every pid a task wrote down, and its background child, is
gone; a task that ignores SIGTERM is killed, 1.5 s after it by the handler and by the runner's own abort in the tail; the example `tty_screen child` does the same
for the module alone).

**Accepted differences** (besides the envelope tail above): `r`, `R`, `Enter`, `Tab` and `i` are taken and do nothing yet (slices 4 and 6); the title and
list wrap rules of 60 columns and the 11-character duration at 80 (a run of 10 to 59 seconds with a millisecond part: the done title wraps in Node, the
check measures a ten-character one) are slice 5's, so a view that reaches them draws a clipped frame; a hit found only when a later task starts, whose entry
holds outputs, is run where Node restores the outputs and replays it; Node's pty child has `SHELL` from the user database when the environment has none and
the native child has none; a group still alive 1.5 s after SIGTERM is killed (Node leaves it); the `SweepOnSignal` handlers for SIGHUP and SIGQUIT in the
tail kill the groups and die by the signal (Node dies by it and leaves them); `Closed` (the terminal is gone) stops the tasks and exits 1 where Node's
fate is whatever its stdin does. The `Took` and the title's duration are measured from the start of the view's store, as Node does (finding 1).

**Surprises worth knowing.**

- The runs the twins replay need two variables the harness' fixed environment does not have: `VIS_VERSION` (the native task environment needs a version
  to pass on) and, on macOS, `__CF_USER_TEXT_ENCODING=0x<uid in hex>:0x0:0x0`; both go through the `env` wrapper
  (`tests/run_tui/README.md`). Without them the run is declined with `an environment the binary cannot hand a task the way Node does`.
- The em dash in the cache column is laid out two cells wide and drawn in one (finding 26); a done row's `—` is one column left of a running row's `…`.
- The flex `gap` of the hints applies to rows too (finding 27): the wrapped line of an 80-column footer is two blank rows below the first.
- A scheduler that takes the messages after it starts the next batch waits a whole tick for a slot it could have used; the loop takes first, starts second.
- A test workspace named like another test's wipes its directory: the new tests carry a `live-` tag.

**Cost** (macOS arm64 release build of this change against the build of `origin/next` at `ad60caf8` in the same tree, built the same way): the
binary grows by 115,952 bytes (15,690,368 to 15,806,320; no new dependency: the runner, `portable-pty` and `ratatui` were linked); `vis --version`
takes 2.7 ± 0.2 ms against 2.6 ± 0.2 ms (`hyperfine -N`, 200 runs), noise. Linux, musl and Windows were not measured; `src/tty/` type-checks for
`x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-gnu` (a scratch crate that includes it), `src/run/live/` is unix-only and the
whole crate cannot be cross-checked here (it needs a C cross compiler for its dependencies): **unverified off macOS**.

### Slice 4: what landed

**Result.** The nine twins of section 2 (slice 4) replayed against the native binary (`VIS_PARITY_DECLINE=1`, Node filling the cache
with `--pre-vis`; the runs that execute tasks through the `env` wrapper with `VIS_VERSION` and `__CF_USER_TEXT_ENCODING`) compare **exact**
at `envelope`, `screen` and `style` (every step's wait matched), and the references are stable against Node itself:

| scenario                      | sizes                                                    | steps compared                                                              | result |
| ----------------------------- | -------------------------------------------------------- | --------------------------------------------------------------------------- | ------ |
| `navigation-native`           | 120x40                                                   | all 27 (list keys, pins, split, scrolling, Tab, fullscreen, the Esc chain)  | exact  |
| `streaming-resize-native`     | 120x40                                                   | all 8 (open on overflowing output, more output, `f` pause and resume)       | exact  |
| `failing-task-output-native`  | 120x40                                                   | all 9 (the failed task's panel, fullscreen, back, Tab Esc)                  | exact  |
| `output-keys-native`          | 120x40                                                   | all 28                                                                      | exact  |
| `dialogs-output-native`       | 120x40                                                   | all 15                                                                      | exact  |
| `waiting-output-native`       | 120x40, 107x30                                           | all 11                                                                      | exact  |
| `output-cached`               | 120x40                                                   | all 23 (done-state panels, empty panel, filter bar in the split view)       | exact  |
| `split-width-cached`          | 100x30 104x30 107x30 121x30 128x30 142x30 200x30 160x50  | all 5                                                                       | exact  |
| `streaming-widths-native`     | 107x30 140x45 200x60                                     | all 6                                                                       | exact at 107x30 and 140x45; at 200x60 the last two steps differ in one title row, where the duration wraps across two rows and the harness normalises its digits (`(<D> 63` against `(<D> 623`): the same wrap, the harness' known limit, which Node shows against itself |

The originals (`navigation`, `streaming-resize`, `failing-task`) cannot be replayed (a computed config, `dependsOn`, `--no-preflight`), so the
twins hold their panel steps: against Node's capture of the **original**, the output panel's columns (every row of the panel, the border,
titles, text and scrollbar, durations normalised) are equal at every step the twins share with them in which the panel has the focus (`navigation`
steps 9 to 16 and 18 to 21, `streaming-resize` steps 1 and 2, `failing-task` steps 2 to 4); the list beside it differs only where `dependsOn` makes `app` wait in the
original, which is the fixture, not the view. `compare --step` on the twins' own references gives the same.
*Exact* here means what it did in slice 3. *Time-tolerant*, by the harness' own normalisation and nothing looser: durations, the spinner glyph, and
the countdown. One reading of `envelope.after_leave_sha256` differed once in about ten (the exit summary of `navigation-native`, 2.8 KB, with a
doubled carriage return in one line): the macOS terminal driver repeats the `\r` of an `\n` it could only half queue when the reader lags, which
Node's own run can show as well; it is not in the text (the screen level was equal).

**Which runs are native now.** Everything slices 1 to 3 answer, and in each of them `Enter` on the selected task (or the pinned one) now opens the
output panel **when the terminal is at least 100 columns wide and the run's compact list fits it** (`split_fits`: every task a row under the header
that wraps, the slots' panel, the filter bar and the widest of the footers that wrap; the longest task id and its pin label inside the list panel at its
narrowest; and, while the run goes with more than one slot, the 19 columns of the slots' `Waiting for task...` row, which is 107 columns: below it Node wraps
that row, which is not drawn, so a run that is still going has no panel at 100 to 106 columns and one that is over has). The side-by-side layout is the only one drawn: at
fewer columns, or when the compact list would have to scroll, `Enter` is taken and does nothing, exactly as in slice 3 (the stacked layout and a
scrolling list are slice 5's), so the replays at 80x24 and 60x20 are unchanged. The entry checks did not change: a run that is native is native whether
or not its terminal has the room for the panel, and one that is declined stays so (`filter-cached-sizes` at 120x14 is native and has no panel).

**What the view does.** `Enter` in the list opens the split view with the output focused (and follow on); `Tab` moves the focus; `Esc` goes back one level (fullscreen,
the split view's output, its list, the list view), `Enter` in the output goes fullscreen, `j` `k` and the arrows scroll by one, `PgUp` `PgDn` `Ctrl-U` `Ctrl-D` by twelve,
`Home` and `End` go to the ends (`End` follows), `f` toggles follow. The panel is Node's: a heavy border when focused and a light one when not,
colours by status, `<icon> <id>` and the time on the top border, the hint on the bottom one (`⏎ FULLSCREEN  i INPUT  f FOLLOW`, `PAUSED (f resume)`,
`<enter> full screen`, `<tab> or <enter> to focus`), the output indented, a scrollbar when it is taller than the window, the waiting message and the empty panel, and
the footer for each state. The list beside it is compact (no cache or duration column, a title that wraps, no selection mark while the output has the focus).
A running task hands the text of its terminal buffer to the view every 16 ms while it prints (Node replaces the panel's text with every chunk), a finished one
hands its final text, and the pty of the task shown takes the size of its panel (`columns - floor(columns * 0.4) - 2` in the split view, `columns - 2` in
fullscreen, `rows - 4` rows).

**Node behaviour reproduced as it is** (section 12, findings 8 and 30 to 36): the panel opens on the top of output that already overflows while its title says
`f FOLLOW`, and later output does not move it; `f` twice, `End` and a remounted panel with follow on jump to the bottom; a panel that does not follow stays at the top
when it is remounted (fullscreen), and Esc puts the window where it was; the keys of one read scroll one after the other (`j` and `Down` in one read move twice,
where the list's selection moves once), `jj` in one read is one input; `Ctrl-J`, `Ctrl-K` and `Alt-j` scroll like the letters while a plain `d` or `u` does
nothing; the done-state split footer has no `Esc` and no `Tab` hint; the list panel is 34 columns at 120 with text in the panel and 48 without; the badge's last
column belongs to the title; a blank last row after output that ends in a line break (while nothing wraps); the em dash, `•` and `█` are two columns wide for the wrap and one when drawn.

**Accepted differences.** The output of a *failed* task is shown raw: Node puts a source-mapped block in front of it (`failure-render.ts`: the error, a code frame, the
stack, a rule) when its text holds a JavaScript error header with `at ...` frames, which needs source maps and a code-frame renderer; the twins' failures print no such stack. (Slice 8 shows the block, made by Node's function.)
A tab is expanded to the next stop of eight and control characters are left out where Node passes them to the terminal; text is not NFC-normalised (a letter and a
combining mark are two characters, drawn the same); a window already scrolled past the end of shorter content is clamped on the next frame; `i` is taken and does
nothing (slice 6); a resize with the split view open draws the side-by-side layout at the new width (slice 5); the panel's text is at most 16 ms old.

**What is not here** (the doc's later rows): the stacked layout and a scrolling task list, the resize of the viewed task from a SIGWINCH (it is resized when the
view, the selection or the size changes, as in slice 3), interactive input, reruns.

**Restore and orphans.** The terminal and the tasks are as slice 3 left them on every way out, with a panel open too (`tests/run_view_pty.rs`): a task that prints a screen
switch, mouse and paste modes, a title, invalid UTF-8 and wide glyphs for as long as it runs, viewed in the split view and in fullscreen, never reaches the real
terminal with any of them (one `?1049h`, the view's own title, no `?1000h`, no `?2004h`), and Ctrl-C, SIGTERM, SIGINT and SIGHUP while it is shown restore the terminal and
leave no process of its group; a 1.2 MB burst is capped to the last 256 KB (its first line is gone at `Home`) and the view stays responsive; the pty of the task shown is
sized as above at each change of layout. `tests/screen_pty.rs` draws rows of escape sequences, C0 and C1 controls, bidi and zero-width characters and wide glyphs through
the real backend (`tty_screen hostile`): none reaches the terminal as a command.

**Surprises worth knowing.**

- There is nothing to emulate. The design had a terminal emulator here; Node's panel is a word wrap over a line editor's text, and the cell grid of an emulator would have
  been a different result (section 6.3).
- The measured "list panel width" formula was a special case: it holds while the output panel shows a scroll view. With a waiting or empty panel nothing shrinks, and
  a scrollbar adds a column to the basis; the header's wrap needed a model of the layout engine's shrink and rounding (single precision, the text rounding of a node's
  edges) that 707 cases of Node's own layout held then (replaced by the engine of section 6.5 in slice 5).
- `Text`'s wrap and the width it measures with are not the width it paints with: `getStringWidth` of `@visulima/string` says two for 318 ranges (an em dash, arrows, `•`, `█`,
  Greek and Cyrillic) and the renderer paints one cell.
- A running task's output must be handed to the view for every task, not only the one on screen: Enter then finds the text Node's store already holds. The first version
  published only the watched task, and the panel opened on the bottom, because its text was empty when Enter was pressed and arrived after the window had been put back.
- Only the cell grid decides what a title overlaps: the badge is five wide and the title's first (blank) column overwrites its last, so the style compare saw a fifth
  inverse cell until the title replaced the cell's style instead of patching it.

**Cost** (macOS arm64 release build of this change against a build of the same tree at `e1691c5b`, the `origin/next` this slice started from, built the same way): the binary grows by 49,728 bytes
(15,806,336 to 15,856,064); no new dependency (the text renderer and the width table are the code: 318 ranges); `vis --version` 2.9 ± 0.3 ms against 3.2 ± 0.6 ms
(`hyperfine -N`, 200 runs, on a machine at a load average of 40: noise). The type check of `src/tty/`, `draw.rs`, `state.rs`, `outpanel.rs`, `pane.rs`, `rich.rs`, `nodewidth.rs` and `run/duration.rs`
(a scratch crate that includes them) passes for `x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-gnu`; `exec.rs`, `sched.rs` and `mod.rs` need the
whole crate (C dependencies) and are **unverified off macOS**, as is everything about a Linux or Windows terminal.

### Slice 5: what landed

**Decision: the start does not ask about the layout, because a resize reaches every layout.** A terminal can be resized to any size at any moment, and `Enter` opens
the stacked panel at any width, and the native view cannot hand over in the middle of a run. A start-state check would only have hidden the layouts a resize reaches.
So the choice was between drawing every layout exactly and drawing some inexactly, and the first is what slice 5 does: **every size from 40x10 up is laid out by the
tree of section 6.5, and `fits` / `fits_run` no longer ask about the title, the footer, the rows or the ids.** What a run still has to be, to start natively:

- the terminal has **14 rows or more** (or is below the minimum and could be grown to a size that does). *Lifted in slice 10: the popup's window is laid out as Node lays it out, so a view starts at every size from 40x10 up;*
- the exit summary's widest line fits the terminal (**67 columns** for the worst case of four tasks): Node wraps those lines at the width at the end of the view. The
  summary is wrapped here as Node's renderer wraps it (`summary.rs`), but the start check stays, because no twin can show that it is equal: a replay of `help-cached`,
  `navigation-cached` and `filter-cached` at 60x20 with the check lifted, four times each, is the same as Node's on every row but the title's second row and the scrollback
  after the view (`after_leave_sha256`), and those two differ on every run. The harness masks the durations in both, but their width decides where the title and the
  `Took` line wrap at 60 columns, and Node's run takes longer than the binary's, so its durations are wider. Until a duration can be held to one width on both sides, every twin on a cached or running run at **60x20 still hands over** (`VIS_PARITY_DECLINE` exit 70), as they did before; the 60-column layouts
  themselves are drawn and held by the resize scenarios, which start wider and shrink;
- everything slices 1 to 4 asked about the run, the environment and the config.

**Accepted differences, all about what is *reachable* and not about the start:**

1. *(removed in slice 10: the scrollbar's glyph column below 100 columns, finding 39. It was the layout engine's cache: see "Slice 10", row 6. The twins compare without `--mask-bar` now.)*
2. *(removed in slice 10: a resize to 13 rows or fewer with the help popup open, finding 21)*
3. The summary's wrap at the width at exit, when the terminal is narrower then than the summary's lines (a resize during the run).
4. Everything slices 2 to 4 listed (the filter text wider than the panel, the failed task's source-mapped block, the keys of slice 6).

**Result** (`VIS_PARITY_DECLINE=1`, Node filling the cache with `--pre-vis`, the runs that execute tasks through the `env` wrapper; "exact" is the compare at `envelope`,
`screen` and `style`, every step's wait matched; "structural" is the same with `--mask-bar`; time-tolerant by the harness' own normalisation and nothing looser: durations, the
spinner, the `Exiting in N` countdown):

| scenario                          | sizes                         | result                                                                                           |
| --------------------------------- | ----------------------------- | ------------------------------------------------------------------------------------------------ |
| `stacked-cached`                  | 80x24 80x20 99x24 85x30       | **exact**, unmasked (22 steps: Enter, scrolling, Tab, filter bar, help, fullscreen, the Esc chain, an empty list) |
| `terminal-too-small-native`       | 30x8                          | **exact**                                                                                        |
| `stacked-navigation-native`       | 80x24 80x20 99x30 70x24       | structural (the countdown digit in one step at 80x24)                                            |
| `stacked-streaming-native`        | 80x24 99x30 70x24             | structural at 80x24 and 70x24, **exact** at 99x30                                                |
| `resize-streaming-native`         | 120x40 80x24                  | structural (70x30, 60x20, 140x45 and the follow keys)                                            |
| `resize-dialogs-native`           | 120x40                        | structural (resize with the help popup, the quit dialog, the filter bar, fullscreen, below the minimum and back, a burst of seven) |
| slices 2 to 4, every twin         | 80x24 120x40 (and 30x8, ...)  | **exact**, as in slices 2 to 4 (the same two exceptions: `ctrl-c-signal-native`'s envelope tail, `streaming-widths-native` at 200x60) |
| the same twins at the new 80x20   | `navigation-cached`, `filter-cached`, `help-cached`, `success-stays-open-native`, `failing-task-native`: exact; `failing-task-output-native`, `dialogs-output-native`, `output-keys-native` (also 80x24): structural | `output-keys-native` at 80x20 differs in the title of its last step, where a 40-second run's duration decides how the title wraps below 82 columns (the harness' known limit) |
| the same twins at 60x20           | `navigation-cached`, `filter-cached`, `help-cached` and the others          | hand over (summary wider than 60 columns, above)             |

The unit tests hold the layout to Node's own app besides: `the_frames_equal_the_ones_node_draws` (160 frames of the oracle, cell for cell but the glyph column),
`the_engine_lays_boxes_out_the_way_the_original_does` (380 random trees), and the existing draw and state tests, which pin the slice 2 to 4 behaviour.

**What is native now.** Every layout at every size from 40x10: the list alone, side by side, stacked, fullscreen; a list that scrolls (its window, bar and
`scrollToSelected`), a title that wraps, a footer that wraps, the filter bar and the slots' panel in any of them, the dialogs over all of them; `Enter` and `Tab` and the whole key
table of slice 4 below 100 columns; a resize at any moment, with the panel, a dialog or the bar open; the pty of the viewed task takes `columns - 2` x `rows - 4` stacked, `columns - floor(columns * 0.4) - 2` side by side and
`columns - 2` fullscreen, when the task, the selection or the terminal changes. What still hands over: 60x20 (summary), and slice 6 and later (fewer than 14 rows no longer: slice 10).

**Node behaviour reproduced as it is** (section 12, findings 37 to 41): the list's window is no row while tasks run at 80x24 stacked; the list shrinks against the output panel by
the offset the output is scrolled to; crossing the 100-column switch mounts both panels anew (a resize jumps the output to its bottom, the list to its top); a scroll view
that nothing touched is not measured again; the bar's wrapper mounts the window anew; the list's rows overflow into the panel beside it and the panel draws over them; every
border and text replaces the cell under it.

**Restore and orphans.** `tests/run_view_pty.rs` holds the terminal and the tasks after: a storm of thirty resizes across every layout and below the minimum (found
the bug above: the view drew nothing over the cells a smaller window had lost), a resize with the help popup and the quit dialog open, a resize to one cell and back, Enter below
100 columns and the Esc chain, a list of 28 tasks that scrolls (native at 80x24), and the pty sizes of a task in the stacked panel. A resize to 0x0 is drawn without panicking by the unit
test of `render`; the driver's terminal emulator cannot hold a screen of no rows, so that case has no pty test. The tests are written for Linux and macOS (no timing that needs an
idle machine, one key per read, `stty size` for the task's terminal) and were run in the foreground on macOS only: **Linux was not run**.

**Surprises worth knowing.**

- The first plan was a formula for the vertical split ("`floor(rows * 0.45)` and measure more sizes"). The list's height turned out to depend on the output's scroll offset
  through a `marginTop` and on the glyph column of the bar, so the engine had to be ported; once it was, the old closed forms (`list_width`, `compact_header`, `split_fits`) were
  redundant, and the replays and the frame corpus held the engine to what they had held, and they were removed.
- A static render of Node's app is not one layout: it is four to six (React's commits), and the last one is drawn; the first passes show the list 2 rows tall where the last shows 7.
- The layout engine's default `flexDirection` is column and the renderer's is row: a check of the port written against the raw engine with the default disagreed with it until the direction was set.
- the layout engine's own layout of every commit (the probe wraps `calculateLayout`) found each rule; looking at frames did not.
- The ids in a stacked list are visible only in the slots' panel while the run goes, so a quick Enter at 80x24 opens the panel of a row the person cannot see.

**Cost** (macOS arm64 release builds of this change against `origin/next` at `dcb77a56`, both built the same way): the binary grows by **32,896 bytes** (15,856,064 to 15,888,960);
no new dependency. `vis --version` startup was not re-measured (the view is built only for a terminal run). `src/run/live/` is unix-only; the type check of `src/tty/` for
`x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-gnu` was **not re-run** for this slice (no change to `src/tty/`), and everything about a Linux terminal is unverified.

### Slice 6: what landed

**Result** (`VIS_PARITY_DECLINE=1`, Node filling the cache with `--pre-vis`, every replay through the `env` wrapper with `VIS_VERSION` and `__CF_USER_TEXT_ENCODING`; "exact" is the compare at `envelope`,
`screen` and `style`, every step's wait matched, the files each step leaves in `.vis/`, the entries in the cache and the task processes left after the run equal; the references are stable against Node
itself, which was replayed a second time and compared equal at the three levels):

| scenario (twin)            | sizes         | steps | result |
| -------------------------- | ------------- | ----- | ------ |
| `stdin-interactive-native` | 120x40 80x24  | 16    | exact  |
| `stdin-modes-native`       | 120x40 80x24  | 19    | exact  |
| `stdin-ctrl-c-native`      | 120x40 80x24  | 7     | exact  |
| `rerun-retry-native`       | 120x40 80x24  | 10    | exact  |
| `retry-view-native`        | 120x40 80x24  | 8     | exact  |
| `rerun-state-native`       | 120x40 80x24  | 8     | exact  |
| `cached-rerun-native`      | 120x40 80x24  | 6     | exact  |
| `rerun-twice-native`       | 120x40        | 5     | exact  |
| `rerun-cache-native`       | 120x40 80x24  | 5     | exact  |
| `rerun-files-native`       | 120x40 80x24  | 7     | exact  |
| slices 1 to 5, every twin  | as before     |       | as in slices 1 to 5 (the same exceptions: `ctrl-c-signal-native`'s envelope tail, `streaming-widths-native` at 200x60, the 60x20 twins handing over; the stacked ones compare with `--mask-bar`; a duration whose width decides a wrap can show once in ten runs, the harness' known limit) |

Nothing was loosened: *time-tolerant* is only what the harness normalises (durations, the spinner, the countdown). The two originals (`stdin-interactive`, `rerun-retry`) use a computed config and `dependsOn`
and cannot be replayed: their twins carry their steps (and add every key the mode forwards, which the originals did not reach).

**Which runs are native now.** Everything slices 1 to 5 answer, and every state `i`, `r` and `R` reach in them, because the view cannot hand over in the middle of a run. One check moved to the start for that:
**a view of cache hits is now a run that can execute tasks** (its first `r` makes it one), so the plan of a run of hits also asks `miss::prepare`: the tasks must be startable as Node starts them (the environment
the binary can hand a task, the script shell, a command, an order). A workspace that fails it hands over before any side effect, as the runs that execute tasks always did; the harness' replays of the hit scenarios
pass `VIS_VERSION` and `__CF_USER_TEXT_ENCODING` for it (README). Nothing else about the start changed.

**What the view does.**

- **`i`** (`state.rs`): while the task shown runs and the output panel is on screen, and neither the help popup, the quit dialog nor the filter bar has the key. Every later key but `Esc` is turned into bytes (section 4) and
  queued for the task's terminal in the order the keys came (`Effect::Write`, applied by the loop), and nothing else acts: the app's handler is off, `Ctrl-C` is a byte, the mode works below the minimum size too.
  The panel is drawn as section 3.2 says; the effect that ends the mode runs before the next frame.
- **`r`** once the run is over: the store is reset as `requestRerun` resets it (rows pending, counts and outputs cleared, the clock restarted, the view the list) and the selection, pins, filters, focus, follow switch and the
  saved windows stay; the scheduler is made again (`Sched::rerun`, `Plan::fresh`): every task is **keyed again from the files as they are now**, with the lockfiles, compiler settings and environment files hashed anew
  (Node's runner hashes them once for each start), and looked up as it starts, **except a task that ran on a terminal before** (Node turned the cache off on the task object for good: the executor's
  `task.cache = false`), so a cache filled meanwhile is not used for it and a task that hit is looked up again; the summary is written again when the last task ends, the failure logs of the tasks that fail
  again are written again (a log of a task that passes now stays), nothing is stored in the cache. A view of hits becomes the view of a run that executes tasks at its first `r` (`mod.rs`: `drive`).
- **`R`** once the run is over, on a failed selected row: the row runs (time 0, the duration it had stays until it ends), the run is not done, the task starts again on a fresh terminal of the terminal's size with the same command,
  directory and environment, **no lookup, no failure log, no new summary, no cache entry**; the text stays until the task prints and is replaced at its first chunk (a retry that prints nothing keeps the old text); its end sets the
  row's result with **no duration** (`—`; the panel's title shows the old duration while it runs and the last tick's after), the selection goes to the first failed row when it failed again, and the run is done
  (the title's time is that since the run's start; with `autoExit` and no failure left the dialog opens again).
- **The exit summary is printed once for every start of the run** (`1 + reruns` copies, each with its own `Took`).
- Process safety: a retried or rerun task is started like any other (`Executor::start`, the process group recorded), so every way out (Ctrl-C, `q q`, the countdown, a signal, a panic, a terminal that went away) stops it:
  leaving while a retry or a rerun goes stops the tasks that have a process and the run ends by itself when they have, a signal restores the terminal and stops every group (all proved on a real pty, below).

**Node behaviour reproduced as it is** (section 12, findings 42 to 48 and 51 to 52): the exit summary once per start (42); `Took` from the rerun's request, the retried row's `—` and the frozen panel
time (43); `r` and `R` only once the run is over, and the filter bar typing them while it goes (44); what `r` keeps and resets (45); a task that ran is never looked up again, and a rerun keys from the files then (46); a retry
is not a run (47); `Ctrl-C` and the app's letters in the mode are the task's, and every other key as section 4 says (48); the follow of one chunk at a time and the banner's place (51); the waiting panel with no yellow border and no banner (52).

**Deliberate differences and accepted ones.**

1. **The mode ends when the panel shows another task** (finding 49). Node goes on typing into the task at that position, which can be another running task (the status filter on `running`, a task that ends leaves the list): a password
   would reach a task the person did not choose.
2. Text beyond U+00FF is forwarded at once; Node holds it back 50 ms in its IME buffer (the same bytes, in order). The kitty keyboard keys (`CSI ... u`) are dropped as in slice 2.
3. Two requests in one read separated by an escape sequence (`r` and `r`, `R` and `r`, ...): Node does both, one after the other (the second request stays set until the first run ends); native does the first and drops the second (the keys are taken only while the run is over).
4. A task whose key cannot be made again at a rerun (a file that cannot be read) keeps its old key and runs; Node's run fails. A hit found only at a rerun whose entry holds outputs is run, where Node restores them (slice 3's difference).
5. Node writes `Warning: render() was called again for the same stdout...` to the terminal at each rerun (finding 50); it is gone with the next frame and not drawn natively.
6. Text goes to the view at most every 16 ms, and **at once when the task was quiet for that long** (new in this slice); three chunks within 16 ms are one hand-over where Node has three commits (they differ only where the window follows the text, finding 51).
7. A held-back `Esc` that is more than 20 ms old when the view looks at the terminal again (a slow frame) and is followed by a key that arrived meanwhile is glued to it (`Alt` and that key); Node's timer would flush it first. The terminal is read before the timer is looked at,
   so that a key sequence cut in two reads by a slow frame is still one key. A reply to the colour queries that stalls for more than 300 ms in the middle has its tail typed (the decoder gives up on a string after 300 ms): the claim "a reply is never forwarded" holds for a reply that arrives whole or cut within that time.
8. The accepted differences of slices 2 to 5 stand (the failed task's source-mapped block, the summary's wrap at a narrower terminal, rows of a help popup below 14 (removed in slice 10), ...).

**Restore and orphans, proved on a real pty** (`tests/run_view_pty.rs`, `tests/screen_pty.rs`): the bytes of the input mode go to the task shown and to no other (two other tasks read their terminals and got nothing), what the terminal answers (the colour replies, whole and
cut) is never typed into a task, the bytes each key becomes are the ones the task reads in raw mode (15 bytes compared as a whole), `Esc` leaves the mode while the task prints a line every 10 ms and is not glued to the key after it (a defect of the reader found by the design review:
the wait for the rest of a sequence started anew at every wake-up; now counted from the read, with a pty test of its own in `screen_pty.rs`), `Ctrl-C` in the mode interrupts a task that traps it and the view stays, nothing typed is left on the terminal for the shell
that started the view, SIGTERM, SIGINT and SIGHUP with the mode on and a terminal that goes away give the terminal back and leave no process of any task; a retry runs a task again and leaves the summary, the failure log and the cache as they were, a rerun runs every task again, rewrites the summary and prints the exit summary twice, `q q` and
a signal while a retry or a rerun goes leave no process; a view of hits reruns and hits again.

**Surprises worth knowing.**

- The first twin of the input mode stopped at 80x24: the panel followed a two-row jump one row short and its banner lay on the border. The layout was right (Node's own layout engine, traced, does the same in that state); the difference was how
  often text is handed to the view: Node commits every chunk, and where a scroll view follows depends on how many rows each commit adds. A chunk after a quiet spell now goes out at once (`exec.rs`).
- The reader's wait for the rest of a sequence started anew at every call, and a task that prints wakes the view every few milliseconds: `Esc` never came. The wake-up descriptors were also looked at before the terminal's, so keys, `Ctrl-C` included,
  could wait behind them. Both fixed and tested (`tty/input.rs`).
- Nothing about a retry is a run: no lookup, no summary, no log, no duration. The twins record the files each step leaves (`track_files`), because a screen shows none of that.
- The run's keyer hashes the lockfiles, the compiler settings and the environment files once, when it is made: a rerun with the old keyer would have replayed a hit after `tsconfig.json` or `.env` changed (`rerun-files-native`).
- A pty task's cache is off for good: a cache filled in another terminal while the view was open is not used by a rerun (`rerun-cache-native`).
- `render()` called a second time returns the same instance: the app, its state and its handlers are the same, which is why `r` keeps the selection and the filters, and why the exit summary subscribes once more.

**Cost** (macOS arm64 release builds, `origin/next` at `1448a0ec` (its source is that of `52751ece`, the baseline built there) against this change, built the same way): the binary grows by **16,528 bytes** (15,888,960 to 15,905,488); no new dependency.
`src/tty/` type-checks with `-D warnings` for `x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-gnu` (a scratch crate that includes it); `src/run/live/` is unix-only and the whole crate cannot be cross-checked here (C dependencies).
**Linux.** The change's unit tests (202 in `run::` and `tty::`), `tests/screen_pty.rs` (22), `tests/tty_pty.rs` (17) and `tests/run_view_pty.rs` (59, the slice's included) pass on aarch64 Debian (bookworm) in a container
(a Linux virtual machine), single-threaded, with Node 22.12.0 unpacked from its own tarball (npm's config files where the binary looks for them: the distribution's `npm` package puts them elsewhere and every view test then hands over) and Python 3.13.
**Not run:** x86_64 Linux and musl (type-check only, above), Windows (the view is unix-only), the replay harness and the vitest parity tests on Linux (the harness needs Node's built package and the parity tests were run on macOS only: 843 tests in
the four `run-*-parity` files with a copy of the release binary). Not covered by a test: SIGQUIT with the mode on or during a retry (the mechanism is slice 3's and has its own tests), `i` on a task that was retried (it goes through the same registration as any task's start).
A trap for a Linux run: `cargo test --test screen_pty` uses the example binary that exists; build `--example tty_screen` after changing it (a stale one made a new test fail on Linux for the wrong reason).

### Slice 7: what landed

Slice 7 has three parts (config keys, persistent tasks, the service dock). This section records them in the order they landed. **Part 0** is the owner's ruling of
2026-12-26 on the exit status (section 9, finding 14) and part of this slice's work: Node and native both end the view with 1 while a task is failed.

#### Part 1: the config keys

**Result** (`VIS_PARITY_DECLINE=1`, Node filling the cache with `--pre-vis`, every replay through the `env` wrapper; "exact" is the compare at `envelope`, `screen` and `style`,
every step's wait matched; the captures are Node's own, taken after the exit-status fix):

| scenario (twin)                  | sizes         | what it drives                                                                                                                                                                  | result |
| -------------------------------- | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ |
| `auto-exit-cached-native`        | 80x24 120x40  | `tui.autoExit = 2` on a run of cache hits: the dialog is open from the first frame and the view closes after 2 s                                                                | exact  |
| `auto-exit-keys-native`          | 120x40 80x24  | `autoExit = 3`: a key cancels the countdown and nothing re-arms it; `r` runs the tasks again and the dialog opens again from 3; `q` opens the dialog that counts from 3        | exact  |
| `auto-exit-retry-native`         | 120x40 80x24  | `autoExit = 2` with a failed task: no countdown while it is failed; `R` that passes opens the dialog again and the view closes                                                  | exact  |
| `auto-exit-forms-native`         | 80x24         | `tui.autoExit = true` is 3 seconds                                                                                                                                              | exact  |
| `auto-exit-false-quiet-native`   | 80x24         | `autoExit = false` beside `quietOnSuccess = true`: no countdown, a quiet summary                                                                                                | exact  |
| `quiet-on-success-cached-native` | 80x24 120x40  | `run.quietOnSuccess` on a run of hits: dialog with 3 s, no output in the summary                                                                                                | exact  |
| `quiet-rerun-native`             | 120x40 80x24  | quiet, stayed in and run again: both summaries are quiet, the countdown opens again from 3                                                                                      | exact  |
| `quiet-on-success-failed-native` | 120x40 80x24  | quiet with a failed task: no countdown, and the summary leaves out the failed task's output too                                                                                 | exact (exit 1) |
| `output-style-quiet-native`      | 120x40 80x24  | `--output-style=quiet` on a run that executes tasks: no countdown, a quiet summary                                                                                              | exact  |
| `output-style-cached-native`     | 80x24 120x40  | `--output-style=QUIET` (any case) on a run of hits                                                                                                                              | exact  |
| `output-style-normal-native`     | 80x24         | `--output-style=normal` beside `quietOnSuccess`: the flag wins the output side, the countdown comes from the config                                                             | exact  |
| `output-style-unknown-native`    | 80x24         | `--output-style=loud` is `normal`, said nothing about                                                                                                                           | exact  |
| `output-style-config-native`     | 80x24         | `run.outputStyle` in a config: Node ignores it (finding 53). No native twin: the run is Node's                                                                                  | Node only |

Every earlier twin (slices 1 to 6) was replayed again against the native binary and is as it was (the 60x20 twins hand over, `streaming-widths-native` at 200x60 shows its
known wrapped duration, the stacked twins compare with `--mask-bar`); the exit statuses of the twins that end with a failed task are Node's new ones.
One thing is seen only in a long run of the replay: **`ctrl-c-signal-native` (and `persistent-signal-native`) hang in their exit when they come after a dozen other scenarios** (the process stays in the kernel's exiting state for minutes, the
harness kills what it can and the compare says `missed: exit`), in every full run of the harness, and they pass when run alone or after one or two others. **It is not this slice's**: the binary of slice 6 (`6cfd9248`) hangs at the same scenario in the same sequence.
A macOS or harness effect (not understood); a full replay leaves those two out and replays them alone. Two more are the known limits: `output-keys-native` at 80x20 (the duration's width decides how a title wraps below 82 columns) and a countdown digit
in a stacked frame; each passes when replayed alone.

**What is native now.** A run of cache hits with `tui.autoExit` or `run.quietOnSuccess` (it was Node's: the view of such a run was never compared): the quit dialog
is open from the first frame (`mark_done` of a run that is over before the view starts), the exit summary is quiet, and `r` keeps both (the rerun's `Drive` gets the plan's `quiet`).
`--output-style=<style>` for a terminal run: the style is read as Node reads it (a string, compared in lower case, `quiet` or anything else), it wins the output side over
`run.quietOnSuccess`, and `tui.autoExit` still comes from the config (the flag never opens a countdown). Given twice, empty, with a space, or with a character outside ASCII graphic it is
Node's, and any `--output-style` off a terminal is Node's too (the static renderer's).

**What the keys do to the countdown** (the question of the brief; all captured): a key cancels the dialog and the dialog does not open again by itself; keys inside its first 200 ms are
ignored (the `q` that opened it can reach it); `r` and `R` set `done` false, which hides the dialog, and the next `done` opens it again from the full countdown if nothing is failed then (a retry that
fails again keeps it closed, a rerun of hits opens it again); `q` opens a dialog that counts from `tui.autoExit` (or 3). The countdown is never restarted by a key.

**Quirks reproduced** (findings 53 to 55): `run.outputStyle` is no key and Node says nothing about it; `quietOnSuccess` leaves the failed task's output out of the exit summary as well (the dump is skipped as a whole);
a key sent within 200 ms of the dialog opening is ignored.

**Restore and orphans.** The terminal and the tasks after the new ways out are as before: `tests/run_view_pty.rs` holds a run of hits that closes by itself (countdown to 0) with the output left out, a key that
cancels it, and the flag (`--output-style=QUIET`, `normal` beside `quietOnSuccess`, `run.outputStyle` handed over before anything is written).

#### Part 2: persistent tasks

**Result** (as part 1; the captures are Node's own):

| scenario (twin)                      | sizes         | what it drives                                                                                                                                                                      | result |
| ------------------------------------ | ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ |
| `persistent-basic-native`            | 120x40 80x24  | four servers run: the rows, the output panel, the help popup, `r` and `R` as no keys while they go, `q q`; the empty summary in `.vis/`, no cache entry, no process left            | exact  |
| `persistent-stop-native`             | 120x40 80x24  | a server that ends by itself (a tick and its time), the last one over: the title says Completed and `r` works, `r` starts every server again                                         | exact  |
| `persistent-crash-native`            | 120x40 80x24  | one server exits 1: the others are stopped (a tick each), the run is over; `R` on the failed row, its keys, `r`                                                                      | exact  |
| `persistent-quit-native`             | 120x40        | `q q` with a server that ignores SIGTERM: the summary lists `[stopped]` at once, the process ends when every group is gone                                                           | exact  |
| `persistent-ctrl-c-native`           | 120x40        | Ctrl-C as a key                                                                                                                                                                      | exact  |
| `persistent-signal-native`           | 120x40        | SIGINT: restore, status 1, no process left                                                                                                                                           | `screen` and `style` exact; `envelope.tail_before_leave` differs (finding 17, ruled accepted) |
| `persistent-auto-exit-native`        | 120x40 80x24  | `tui.autoExit = 2`: no countdown while a server goes, the dialog when the last has ended                                                                                             | exact  |
| `persistent-retry-auto-exit-native`  | 120x40        | `R` on a failed server with `autoExit`: the countdown opens again and the view closes                                                                                                | exact  |
| `persistent-input-native`            | 120x40 80x24  | `i` on a server that prompts: the keys reach its terminal, Esc leaves the mode                                                                                                       | exact  |

**Which runs are native now.** A terminal run of `vis run <target>` (no flag but `--output-style`) in a workspace the earlier slices answer, whose literal config has a `tasks.<target>` entry
with `options` exactly `{ persistent: true }` (and nothing in the entry but `outputs` and `description` besides): every project that has the target script runs it as a long-lived task. Everything
else about a persistent target (a `preset`, another option, a `service`, `dependsOn`, `cache`, `command`, a `project.json` or overlay) hands over before any side effect, and a piped run with the option is Node's too.
The config is read as data on a terminal only (`declared_outputs(.., persistent_ok)`), and the branch is taken before any lookup, so a cache entry left by an earlier run of the same target is no reason to draw the view of hits.

**What the view does** (`sched.rs`: `Persist`; `state.rs`: `Row::persistent`, `Row::ghost`):

- Nothing is keyed or looked up and no entry is written. The run's summary is the **empty** one Node's runner writes when its (empty) graph ends, before the servers start (`stats.total` 0), and again at every start (`r`);
  no failure log is written for a failed server (`FailureLogLifeCycle` has no `endTasks`).
- Every task starts at once, on a pty of the terminal's size, in row order (the runner has no slot limit); the rows are bold green `●` with `running` in the duration cell, the title is `Running target ... for N projects...`,
  the footer is the running one, the counts say `◷ N` (a running persistent task is in flight). The slots' panel lists the first three.
- A process that ends is a **success when its exit code is 0 or a signal ended it, a failure otherwise** (`event.killed || exitCode === 0`): `killed` is the runner's flag for a signal, not "vis stopped it", so a server that traps SIGTERM and exits 1 is failed.
  A close with a non-zero code (a signal's 128+n included) makes the runner stop the others, as `killOthers: ["failure"]` does: SIGTERM at once, SIGKILL after 5 s for what is still there; a task whose process has not started yet is stopped when it does.
- The run is **over when the last process has closed** (`done`, title `Completed ...`, the done footer, auto-exit's dialog if nothing failed): until then `r` and `R` are no keys, the bar types them.
- `r` after it: the rows are pending again, the empty summary is written again, every server starts again. The exit summary is printed once for every start, as always.
- **`R` on a failed server starts nothing** (finding 58, Node's bug, reproduced): the row says running, the counts take it out of the failed (`✓ 3 4 total`, no `◷`), the run is marked done again at once, the footer is the done one with no `R RETRY`, and
  with `tui.autoExit` and nothing else failed the dialog opens (`persistent-retry-auto-exit-native`). `r` is the way out of that state.
- **Leaving** (`q q`, the countdown, Ctrl-C as a key): the servers get SIGTERM **once** at once (all of them, and the ones that have no process yet when they get one), SIGKILL 2 s later for what ignores it (the earlier of that and the 5 s of a kill-others that was
  going), the group sweep of the tail (`children::hold`: it records the groups and signals nothing, so no server sees a second SIGTERM; its `finish` sends SIGKILL after 1.5 s) for what a leader left in its group (a group is kept recorded after its leader ended while any
  member is there, so the child of a server that ended long before is found too), and the tail gives up waiting after 6 s and kills the groups itself. A server that cannot be started has the runner's message as its text, as Node's. The exit summary prints at once (a row still going is gray `■  vis run <id>   [stopped]`, the count says `0 tasks completed`: only what ended counts)
  and the process ends when the servers have. The status is the rule of section 9 read **after** the kills (`q q` with a server that exits 1 on SIGTERM gives 1 although the summary said `Successfully ran`: Node does the same, finding 59).
- Signals (SIGINT, SIGTERM, SIGHUP, SIGQUIT) and a panic take slice 3's path: the groups are swept before the terminal is touched.

**Accepted differences.** Node leaves a child that a server forked and that outlives its leader (its timer is dropped and no group sweep follows); native sweeps the group and ends it. Node's escalation after a stop
is 2 s and ends with the process; native's tail also gives up at 6 s. A close the runner reports for a command that could not start is a failure with code 1, as before. Node's signal path (`killAllPtyProcesses`) sends
SIGTERM only; native's sweep adds SIGKILL after 1.5 s. The accepted differences of slices 2 to 6 stand.

**Restore and orphans, proved on a real pty** (`tests/run_view_pty.rs`, 12 new tests): `q q` stops three servers and what each started (every pid they wrote is gone), a server that ignores SIGTERM is killed and the view still ends, a child that
outlives its leader and ignores SIGTERM is swept (the test fails without the sweep: checked by removing it), SIGINT, SIGTERM and SIGHUP, Ctrl-C as a key and a terminal that is gone each give the terminal back and leave no process, a server that fails
stops the others and the run can start again (`runs` counted per server), the retry starts nothing, and the configs that are not exactly `persistent: true` hand over with nothing written.

**Surprises worth knowing.**

- `R` on a persistent task finds the task in neither list the retry looks it up in; the first reading of the capture said the retried process "never ends", the process never existed.
- The Opus design review (before the code) caught five things that were not in the first design: `killed` is the runner's signal flag, not the cause; the kill-others rule is `exit_code != 0` (a signal death too) with SIGKILL after 5 s; a stop must reach a task whose process has not started
  (the runner loses a control message sent before the spawn); the tail would wait for ever on a server that ignores SIGTERM; and the exit status is read after the kills.
- The harness hangs in its SIGINT scenarios after a dozen others, with the slice 6 binary too (see part 1): not this slice's.

**Cost** (macOS arm64 release builds, `origin/next` at `5f1fd658` (the native source of `0a00097c`) against this slice at `cb59a0e0`, both built the same way): the binary grows by **16,528 bytes** (15,922,032 to 15,938,560); no new dependency.
`src/tty/` was not type-checked again for Windows, musl and aarch64 Linux (the one change there, `children::hold`, is unix-only code in the unix-only module); `src/run/live/` is unix-only and the whole crate cannot be cross-checked here (C dependencies):
**unverified for Windows and musl**: the config reader's change (`declared_outputs`, `read_run_config`, `Gates::persistent`), `run/mod.rs` and `miss.rs`, which compile on every platform (each use of the new items is under `cfg(unix)` or allows dead code).
**Linux** (an aarch64 Debian container, `rust:1`, Node 22.12.0 from its tarball, single-threaded): `tests/run_view_pty.rs` (73), `tests/screen_pty.rs` (22) and `tests/tty_pty.rs` (17) pass, `cargo clippy --all-targets -D warnings` is clean, and the unit tests pass but two
(`a_read_only_destination_is_refused_and_left_untouched` and `a_read_only_directory_below_the_tree_cannot`, which a container's root user defeats: not this slice's). **Not run:** x86_64 Linux and musl (type-check impossible here, above), Windows (the view is unix-only), the replay harness and the vitest parity tests on Linux (the harness needs Node's built package; the parity tests ran on macOS only: 843
tests in the four `run-*-parity` files with a copy of the debug binary). On macOS one unit test of the baseline fails (`a_working_directory_that_is_not_utf8_text_is_left_to_node`: the file system refuses a name that is not UTF-8).

#### Part 3: the service dock

Captured (section 3.4) and **not drawn natively**: the dock needs a service that some task depends on, and the native `run` reads neither a project target config nor a `dependsOn`, so no run that starts natively can have one. It hands over before any side effect
(`a_service_with_a_task_that_depends_on_it_is_handed_over_before_anything_is_written`). The measured layout, keys and states are in section 3.4; the scenarios (`service-dock`, `service-dock-failure`, `service-dock-crash`, at 120x40, 80x24 and 99x30) have no native twin.
What a native dock needs is listed there and is a slice of its own.

#### What is still Node's for slice 8

Every hand-over reason a terminal run can still hit once `VIS_CLI_TEST` is gone is listed in the final report of this slice; the ones this slice adds or leaves are: a persistent target configured any other way than `options: { persistent: true }`; a mixed run; a service, a `project.json` or overlay, `dependsOn`; registry-mode services; `--fail-fast`, `--no-cache`, `--parallel` and every other flag on a terminal run;
`run.outputStyle` and every other unknown `tui`/`run` key. (The post-command notices are Node's entry since slice 8.)

### Linux (x86_64): the replay, measured

The replay of slices 1 to 7 had run on macOS only (an aarch64 container ran the Rust pty tests, not the comparison with Node). This section is the same
replay on x86_64 Linux (glibc, 12 cores, Node 24.24.0, npm 11.21.3, Python 3.15 with `pyte`), with the binary and `dist` built from one commit (`f50c2e56`).
The machine was shared: its load average was 40 to 150 during the runs, so the scenarios that differed unexplained were repeated alone. Not measured: an idle machine, musl, zsh,
and which Node the macOS captures were taken with.

**How to run it on Linux.** Node's side and the native replay are as in `tests/run_tui/README.md`, with two changes: the `env` wrapper needs `VIS_VERSION` and no
`__CF_USER_TEXT_ENCODING`, and **`PATH` must lead with a real `npm`**. The `npm` a version manager puts first is a shell script; with it the binary
hands every run to Node (`an npm script-shell setting the binary cannot rule out`, exit 70 under `VIS_PARITY_DECLINE`, measured with `cached-view`). The package's `dist`
was built after the `dist` of `@visulima/tui` and `@visulima/secret-scanner` and the addons of `task-runner` and `vis` (`build:native:debug`); a bundle built before them died on its
first hook with two copies of React. The bundle was built once with Node 26.13 (the machine's default, outside the packages' `engines`) and later builds with it failed in the commonjs step
(`"__moduleExports" is not exported by react/index.js`); with Node 24 the same sources built. Both changed together, so the cause is not isolated.

**Node on Linux against the committed captures** (all 189 scenario/size pairs, one sequential run): equal at `envelope`, `screen` and `style` but for
the harness' known limits and two things that are not the view's:

- the width of a duration decides how a title wraps (`filter-cached`, `help-cached` and `navigation-cached` at 60x20, `output-keys-native` at 80x20, `streaming-widths-native` at 200x60, `split-width-cached` at 107x30 (it differed again when recaptured alone), `service-dock` at 80x24 and 99x30);
- the three `service-dock` scenarios (Node only) print the process id of the service in the exit summary, 5 digits in the committed captures and 7 here: they differ on any other machine, whatever the platform;
- `stdin-interactive-native` and `streaming-resize-native` at 120x40 differed in the sequential run (the task read two keys as one chunk in one; the panel did not open in time in the other) and were equal to the committed captures in two repeats alone; `streaming-resize` at 120x40 missed its first wait in three of four runs at a load of 100 and passed at 60.

**The native view on Linux** (64 twins, 143 scenario/size pairs, one sequential run in list order). The first column holds Node's captures from this machine (repeated where the above says so), the second the committed ones:

| result                                                                                                                         | Linux Node | committed |
| ------------------------------------------------------------------------------------------------------------------------------ | ---------- | --------- |
| exact at `envelope`, `screen` and `style`                                                                                      | 123        | 124       |
| equal with `--mask-bar` (the stacked and resize twins, `dialogs-output-native`, `output-keys-native` 80x20 against Linux Node), as slice 5 says | 12         | 11        |
| equal but for `envelope.tail_before_leave` (`ctrl-c-signal-native`, `persistent-signal-native`: finding 17, ruled accepted)    | 2          | 2         |
| `filter-cached`, `help-cached`, `navigation-cached` at 60x20: handed over, exit 70                                              | 3          | 3         |
| the duration's width wraps a title (Linux Node: `output-keys-native` 80x24, `streaming-widths-native` 200x60, `split-width-cached` 107x30; committed: `output-keys-native` 80x20 and 80x24, `streaming-widths-native` 200x60) | 3 | 3 |

Nothing beyond the known exceptions differed: no layout, colour, key, exit status, summary or process-left difference, and every step's wait matched. The `output-keys-native` 80x24 difference was read from the
raw streams: its last step shows the done title, which wraps in Node at an 11-character duration (`34 s 577 ms`, `35 s 579 ms`); the native runs that differed held 10 characters (`33 s 47 ms`, `33 s 52 ms`) and the one with 11 (`32 s 852 ms`) was exact.

**The hang of the two signal scenarios did not happen on Linux**, for the native binary or for Node: `ctrl-c-signal-native` was the 12th scenario of the native sequence and `persistent-signal-native` the 36th; in Node's sequence of 85
`ctrl-c-signal-native` was the 16th, `ctrl-c-signal` the 17th and `persistent-signal-native` the 46th. All ended with status 1 in 0.6 to 2.4 s, with the exit step reached (the harness waits 8 s for it, then kills the group and waits for the child).
During the native run a watcher looked at `/proc` for a child the harness waited on for 8 s or one that stayed in state D or Z; it never fired. One sequence per side: the macOS hang is reported in every full run there.

**The pty suites** (`run_view_pty` 73, `screen_pty` 22, `tty_pty` 17, `--test-threads=1`, three runs each in the foreground, the first two rounds at a load of 40 to 110): 9 of 9 runs passed. The run of the third round
that was cut by a restart of the host was run again from its start.

**Shells.** The view, started from an interactive bash on a pty (and once under `script -qefc`), left by `q q`, Ctrl-C, SIGTERM, SIGINT and SIGHUP on a run of hits and on a run with tasks: the prompt came back, `stty -a` was
identical to the one taken before, the status was the one section 9 gives (0 for `q q` on hits and for Ctrl-C as a key, 1 for SIGTERM and SIGINT and for `q q` while a task goes, 129 for SIGHUP), and no task process was left. zsh is not installed on the machine: not run.

**What stays Node's on this machine.** The version manager's `npm` (above) sends every terminal run to Node. That is the safe direction, it is not specific to Linux (any machine whose first `npm` is a wrapper), and it means that
on a machine set up that way the native view is not what a person sees. The binary accepts npm 10 and 11 only. With Node 26.13 and its own npm 11.20 first on `PATH`, `cached-view` (the only scenario tried) was native and exact.

### Slice 8: what landed

Slice 8 is the last: what Node prints after a command, the source-mapped block of a failed task, the hang of two replays, and the proof that every hand-over of a terminal
run is decided before anything is touched. The route flip itself (lifting the `VIS_CLI_TEST` requirement) is prepared as a commit of its own and held back until the owner says so.

**The step after a terminal run** (`src/run/post_command.rs`, `src/post-command-entry.ts`). Node's `afterCommand` prints, in this order: the upgrade notice (from a cache, or from a registry
query that ran beside the command), a tip (random: every tip that matches `run` needs a success, and about a third of the successful runs after a five-minute pause get one), the sponsor line and the MCP
promo (14 days each); all four need a terminal on stderr and print nothing with `VIS_CLI_TEST` or in CI. The binary does not print them. **After** the view is closed, the exit summary printed, the tasks that were
waiting done and the run's signal handlers released (and never after a signal ended the run, a broken terminal or a panic: Node's handler exits without the step), it decides from the same state files
(`~/.vis/state/{tips,sponsor,mcp-promote,upgrade-check}.json`, read as Node reads them) whether Node would print anything, and **starts the Node CLI's internal entry `vis __post-command <status> run ...`
only when it cannot rule that out**. The entry runs the code of Node's own plugin (`runPostCommand`, one function for the plugin and the entry) and nothing else. It is not registered, so help, completions and
the manifest do not list it; it ignores what it does not recognise, loads the config only when a sponsor or MCP notice is due, isolates each notice and always exits 0.
What rules a notice out: a failed run (no tip, sponsor or promo matches), `VIS_NO_SPONSOR=1`, `VIS_NO_MCP_PROMOTE=1`, `VIS_NO_UPDATE_CHECK=1`, `sponsor.enabled`/`mcpPromote.enabled` `false` in a literal config,
a tip shown less than 5 minutes ago, a sponsor line or promo shown less than 14 days ago, an upgrade cache younger than a day that names no newer version (compared as semver, prereleases included) or one already announced
today. Anything missing, odd (`null`, a string where a number is) or older goes to Node. **It never changes the run's exit status** (the entry's own status, a failure to start it, a hang past 3 s, a stack: none is looked at),
**leaves no process** (killed and reaped at the limit; the entry also ends itself after 5 s), and a SIGINT, SIGTERM, SIGHUP or SIGQUIT during the step stops the entry and ends the process by that signal, as Node's own process ends at that point (so
`vis run build && deploy` does not deploy). `VIS_CLI_TEST` is not looked at by the binary (the entry ends at once with it), so that the tests of the step run in the environment the view is answered in.
**What it costs** (measured on this machine at load average 30, the release binary, the cached 3-project fixture, 14 runs each): the time from the last line of the exit summary to the end of the process is **3 ms** when the binary
decides nothing is due (median; max 19) and **87 ms** when it starts the entry (median; min 64, max 144; a bare `node` start is 46 to 54 ms here, the entry's imports are 15 ms, the config load 33 ms and only loaded when a sponsor or promo is due).
Since nearly every successful run is outside the 5-minute tip pause, **a person pays about 90 ms after most successful runs** and about 3 ms after a failed one or one that follows a tip; a tip is shown after roughly one in three
of them (as in Node).
**Where it differs from Node** (a person can notice): the upgrade query runs after the run and is awaited for up to 500 ms once a day (Node overlaps it with the command: a notice for a new version shows one run later there, for
a run shorter than the query); a failed query is noted in the cache so that an offline machine pays it once a day and not every run (`settleQuery`, which Node's own path does not use); a person with no AI CLI installed never gets a
state file for the promo, so every successful run starts the entry (it prints nothing); Ctrl-C during the step ends the process by SIGINT where Node's would too, but 90 ms later than the summary.
Fixed on the way, in Node's own code: the registry fetch cleared its timeout before the body was read (a stalled body was unbounded; one deadline now covers both), and a state file that held `null` or no `perTip` threw
inside `afterCommand`.

**The hang of `ctrl-c-signal-native` and `persistent-signal-native` in long replays** is the harness and the platform, not the binary. Evidence: (1) a process whose terminal is closed does not leave the kernel's exiting state
(`?E`) until what it wrote has been read from the pty master, for any program: after a SIGINT the native binary was in `E` for the whole 6 s the master was left unread and exited with status 1 the moment it was read; Node,
in the same position, sat in a blocking `write` (`Ss+`) until the master was read (234 KB pending). (2) `Session.reap` called a blocking `waitpid` (also from `kill`) with nobody reading: with the master unread after a SIGINT it never
returned (reproduced deterministically; `killpg` on the exiting leader is `EPERM` besides). The master is now read while the child is waited for, bounded to 20 s, and `EPERM` is tolerated. (3) Not reproduced as a natural hang: three complete replays
of the 66 twins in one process (the sequence the report named, debug binary outside the package, load average 30 to 40) and 24 isolated runs of both scenarios all ended in under 2.5 s. The trigger in the long runs (the harness not reading for a moment while the
process closes) is therefore inferred, not observed; a person's terminal emulator reads continuously, and a terminal that stops reading (Ctrl-S) holds any program's exit, so nothing here blocks a flip.

**The failed task's source-mapped block** (`live/failure_block.rs`, `src/render-failure-entry.ts`; resolves the "accepted difference" of slices 4 to 7). Node puts `renderFailureOutput(text)` in front of a failed task's output in the **panel**
only (not in the exit summary, which prints the raw text), recomputed from the status and the text, for the task the panel would show. It reads source files and source maps, so native runs Node's own function: when the row the
panel would show is failed, has no block yet and its text holds a JavaScript error header with `at` frames (Node's two regular expressions, applied loosely to the text without its escape sequences), a thread starts
`vis __render-failure` (the entry, with the text on standard input), reads the block from its standard output and hands it to the view, once per text of a row, one job at a time. **The view never waits for it** and no key or exit does either.
The answer is kept apart from the output, shown only while the row is failed (a retry shows the output again, and drops the block: Node derives it again from the files when the task fails again), applied only if the row still
holds the text it was made for, and accepted only if it ends with that text. A panel opened after the failure opens on the block, at its top; a panel that was mounted before the task failed keeps its place under the scroll view's own rule. If Node
cannot start, fails, takes more than 10 s, answers something that does not end with the output or more than 1 MiB more than it was given, the raw output stays. The entry runs in a group of its own that the process records, so a signal, a panic, a rerun and the end of the view stop it;
a job cancelled before it recorded its group stops itself. **What a person sees**: when a failed task's panel is open (or the selection moves onto it), the raw output for as long as Node needs to start and render, 70 to 150 ms measured, then the block; with no Node or too slow, the raw output (what slices 4 to 7 showed).
Node renders in the same commit as the status change. Capture: `failure-block-native` (four failing tasks: a stack in an emitted file, one through a source map, frames that resolve to nothing, no JavaScript error; panel, fullscreen, a
retry, a rerun, the overflowing block, the exit summary) replayed at `envelope`, `screen` and `style` with no difference. The block is made by Node, so what it prints is Node's, including finding 63.

**Every hand-over a terminal run can still hit is decided before the alternate screen is entered and before any file is written**, on a real pty, with `VIS_CLI_TEST` set and without it
(`every_hand_over_of_a_terminal_run_is_decided_before_the_screen_or_a_file_is_touched_with_or_without_vis_cli_test`: 34 shapes; each is handed over for its own reason, with an empty terminal, `?1049h` never written and every file of the workspace and of the
home unchanged; the decline log names one reason). The shapes: `--no-cache`, `--parallel=2` and a flag on a run that executes tasks (`a run on a terminal that is not only cache hits`); an unknown flag, a second word, arguments after `--`; `NODE_OPTIONS` with a preload,
`NODE_ENV=test`, a `CEREBRO_*` variable, `DEBUG`, `VIS_RUNTIME`, `VIS_CACHE_DIRECTORY`, `CACHE_TOKEN`; no config (`a piped run outside CI with no vis.config`), a computed config, an unknown key, `run.outputStyle`, an unknown `tui` key, `tui.autoExit` that is no number or above an hour, `run.quietOnSuccess` that is no boolean,
a task `command`, `dependsOn`, a `preset`, `persistent` beside another option, a `service`, a JSON config; a project that depends on another (run of several tasks that misses); a `project.json`; a task overlay; a legacy `.task-runner` directory; a lockfile newer than the install; an
npm `script-shell`; a registered service. Not reachable on a terminal: a declared task output of a form the binary cannot resolve (the view stores nothing), Windows (`cfg`: nothing is answered), a toolchain pin, a title that is no plain text, a terminal below the minimum, the vite client, the other environment gates (`every_run_the_view_does_not_draw_exactly...`, which
also holds that a terminal without `COLORTERM`, with `NO_COLOR`, `FORCE_COLOR`, `CI`, a stream that is no terminal, 60 columns or 13 rows is handed over).
The one reason that is *not* decided before a side effect is a terminal that cannot be taken over at the moment of `Screen::enter` (`Outcome::NotStarted`, after the service registry and the summary file, which Node then repeats), as before.

**Accepted differences that no owner ruling covers** (ruled so far: finding 17, the exit status 1 of a failed run, Windows stays Node's). For each: what a person sees, and what matching Node would cost.

| # | difference | what a person sees | cost to match Node |
| - | ---------- | ------------------ | ------------------ |
| 1 | colour-query replies are swallowed (finding 19), Node probably types them | nothing; in Node a slow terminal's reply may land in the filter bar | low, but it reproduces a defect |
| 2 | **fixed in slice 10**: the banner and the count of the exit summary are laid out for the width the terminal has when the view ends (task output and status lines are not wrapped, as in Node) | as in Node | see "Slice 10" |
| 3 | **measured in slice 10: the bar already wraps as Node's does**; `Backspace` takes a whole character where Node takes half of a non-BMP one, which is kept (it would leave a broken character) | only an emoji in the filter | none wanted |
| 4 | **fixed in slice 10** (kitty keyboard reports, bracketed paste, the 50 ms hold-back of text above U+00FF) | none seen | see "Slice 10" |
| 5 | **fixed in slice 10**: the quit dialog at narrow widths, and the help popup after a resize (it is a scroll view in a layout tree of its own, so the window it keeps, the lines it wraps and the boxes the renderer leaves out are the tree's, not rules of the popup) | after a resize with the help popup open | see "Slice 10" |
| 6 | **fixed in slice 10**: the glyph nodes of a bar keep what they measured, and the layout engine's cache answers a later call with a result measured for another size that rounds to the same cells (the engine's own rules, ported) | as in Node | see "Slice 10" |
| 7 | **fixed in slice 10** (`help-short-cached`, `help-short-start-cached`: a popup whose window is two rows or one, after a resize and at the start; a view now starts at every size from 40x10 up) | as in Node | see "Slice 10" |
| 8 | **fixed in slice 10**: a hit that holds outputs and is found only when a later task starts (or at `r`) is restored, as Node does | the row replays after the restore; nothing runs | see "Slice 10" |
| 9 | a group still alive 1.5 s after SIGTERM is killed; a forked child that outlives its leader is swept; SIGHUP/SIGQUIT in the tail kill the groups; a terminal that is gone stops the tasks and exits 1; Node's escalation is 2 s, native gives up at 6 s | native leaves no process behind, Node leaves some | none wanted: these are fixes |
| 10 | **fixed in slice 10** (tabs, C1 controls and control strings, format characters); the NFC claim was wrong: Node does not normalise | a tab is four spaces, as in Node | see "Slice 10" |
| 11 | the input mode ends when the panel shows another task (finding 49): **kept, native is better**; text above U+00FF, two requests in one read, a held-back `Esc` glued to a later key: **fixed in slice 10** (the two requests were equal in the capture: nothing to remove) | typing cannot reach a task that was not chosen | none wanted for the first |
| 12 | **measured in slice 10: not reproducible**: in five constructed cases Node does not fail the run and native equals it | none seen | none |
| 13 | Node's `render() called again` warning at each rerun is not drawn (finding 50) | nothing (it is erased by the next frame) | low |
| 14 | **measured in slice 10, not a defect**: native shows a line in the panel sooner than Node does | nothing | see "Slice 10" |
| 15 | **fixed in slice 10**: a task gets `SHELL` of the user database when the environment has none | as in Node | see "Slice 10" |
| 16 | **slice 8, replaced by slice 9**: the notices after a run came 64 to 144 ms after the summary (Node started). Now the binary prints them (1 to 3 ms): what differs is that a new version found by the once-a-day refresh is announced by the next run (Node overlaps the query with the command), that a refresh runs in a detached process of the binary for up to 6 s, and that the block of a failed task still appears 70 to 150 ms after the failure (raw output until then) | the notices come at once; a new version one run later; the block a moment late | the block: none (it needs Node) |
| 17 | **new in slice 8**: a run in a workspace with a `project.json`, a `dependsOn`, no config, a non-pnpm lockfile, or started below the root is Node's; so is any launcher install (**a `dependsOn` is native since slice 12**) | the old view | out of scope of the live view (each is a slice of its own) |

**Forcing the Node CLI.** No variable exists for it, and none was invented. A terminal run is Node's when any of these holds, all of which the binary reads before it does anything: a variable of `NODE_ONLY_VARIABLES` is set (`VIS_RUNTIME=node` changes nothing for Node and is the least
intrusive: it sends the run to Node), `CI` is set, a stream is no terminal, `TERM` is not `xterm-256color`, `NO_COLOR` or `FORCE_COLOR` is set; or the CLI is started as `node node_modules/@visulima/vis/dist/bin.js run ...`; or the install is the Node launcher
(`bin/vis` not replaced by the executable: `bin/route.mjs` sends every terminal `run` to Node, which is unchanged and means launcher installs never get the native view).

**Unpushed: the route flip** (commit `feat(vis): answer a terminal run without VIS_CLI_TEST in the native view`): `terminal_facts` no longer asks for the variable, `RUN_TERMINAL_NOTICES` is gone, `VIS_CLI_TEST` keeps its meaning for the notices and for piped runs.

### Slice 9: the notices after a terminal run, printed by the binary

Slice 8 started Node after a terminal run whenever it could not rule a notice out, which was after nearly every successful run (about 90 ms before the prompt). The binary now prints the
notices itself (`src/run/notices/`, called from `post_command.rs`) and starts Node only for what it does not reproduce. The route is unchanged: a terminal run still needs `VIS_CLI_TEST` (the held-back flip lifts that).

**The step is a plan, then its execution.** The plan reads the state files and the environment and decides the upgrade notice, the tip, the sponsor line and the promo, and every write, touching nothing. When any input is
something the binary does not reproduce, the plan is "Node": the caller starts the entry exactly as slice 8 did, and nothing was printed natively before it (so nothing is printed twice or out of order). Otherwise the execution prints
each notice (one write, Node's order, Node's bytes: the escape codes are `@visulima/colorize`'s at true colour, the tip's plain `ESC[2m ... ESC[0m`, the arrow `->` only for `TERM=linux`), writes that notice's state file, and last starts the
refresh of the upgrade cache. A signal during the step stops it before the next notice and ends the process by that signal; a panic inside it is caught, prints nothing and leaves the status alone. The status is the run's own, as before.
`VIS_CLI_TEST` now silences the step (nothing printed, written or started, as in Node). `VIS_PARITY_NOTICES=1` is a test switch for the parity tests, which reach a terminal run only through the route that needs `VIS_CLI_TEST`: it makes the step behave as if
`VIS_CLI_TEST` were unset, for the entry too. `VIS_PARITY_RANDOM` (a comma-separated list, the last one repeated) replaces the tip draws, and `VIS_PARITY_UPGRADE_REGISTRY` the registry's base URL; a test gives Node's side the same values through a preload.

**The state files** (`~/.vis/state/{tips,sponsor,mcp-promote,upgrade-check}.json`) are read and written as Node does: the parsed object keeps its keys and their order and is written back compact (`JSON.stringify`), a write goes to
`<file>.<pid base 36>.<12 hex>.tmp` (created exclusively) and is renamed over the file, with nothing synced, like `@visulima/fs`. A missing file is Node's default. What the binary cannot write back byte for byte is not read: a number with a fraction, exponent or
beyond 2^53, an array, a duplicate key, a key JavaScript would move (an index, `__proto__`), a BOM, `null`, a value of another type than the one the reader needs. Such a file sends the step to Node. A run that no tip can match (a failed one) does not read `tips.json` at all.

**The tip table has one source**: `src/util/tips-table.ts` (rules as data: commands, excluded commands, outcome, arguments, four facts about the workspace). `src/util/tips.ts` evaluates it, `native/cli/src/tips.json` is its text and
`__tests__/native/tips-table.test.ts` fails when they differ (regenerate with `VIS_UPDATE_TIP_TABLE=1`). The selection is Node's: the tips that match and are off their cooldown, in table order, one draw each against its probability until one passes. The draws
come from the standard library's per-process random keys.

**The upgrade notice** is printed from the cache (`showUpgradeNotice`: equal strings, `semver.gt` in loose mode, a notice at most once a day, `lastNoticeAt` written), stale or not. A cache that is a day old or missing is refreshed **after** the prompt: the run starts a copy of the binary
(`vis __upgrade-refresh`, handled first in `main`, in a group of its own, standard streams on `/dev/null`) and does not wait. The copy asks `GET <registry>/@visulima/vis/latest` with a limit of 2.5 s for the connection, the request and the body together (Node's is 500 ms because its
caller waits), an alarm ends it at 6 s whatever it is doing, and it writes `{lastNoticeAt, lastQueryAt, latestVersion}` (the file read again just before, so that a `lastNoticeAt` the run wrote is kept), or, when the query failed, the same with the version known so far: a failed query is not repeated on every run (Node's waiting entry
does the same; its ordinary path does not). Node's query is a bare `fetch` of a fixed URL: it reads no registry, `.npmrc` or credential. The environment changes it only through the proxy and certificate variables, so the refresh runs natively only when none of `node_fetch::NETWORK_VARIABLES` and not `NODE_USE_SYSTEM_CA` (Node then trusts the system roots, the client does not) is set; otherwise the whole step is Node's. The client is the crate's own (`ureq`, already linked).

**The MCP promo** detects the six AI CLIs where Node looks (paths, `mcpServers` or `context_servers`, both shapes for Continue, the same substring test), in Node's order, stopping at the first one that is installed and has no vis-mcp entry. A config that is not strict JSON (comments, a BOM), or arguments that are not strings, send the step to Node:
what Node's reader makes of them is not decided here. A person with no AI CLI gets no state file (Node writes none either), and the scan costs a few `stat` calls.

**What still starts Node** after a terminal run: a state file or config of a shape above; a version string the comparison does not read; no `VIS_VERSION`; no or empty `HOME`; a stale upgrade cache with a proxy, a certificate or Node option variable set; the failed task's block (`__render-failure`, slice 8). Nothing starts it on the ordinary path.

**Measured** (release binary, this machine at load 34 to 57, 14 runs each, the time from the last line of the exit summary to the end of the process, `tests/run_notices_timing.py`): nothing due **1.2 ms** median (max 3.9), a tip printed **1.9 ms** (max 4.6), the upgrade refresh started **2.3 ms** (max 6.7), the upgrade notice, sponsor line and promo printed **1.8 ms** (max 4.9). The same script on the slice 8 binary (started with the entry, as a check of the instrument): nothing due 0.9 ms, a tip 74.7 ms, a refresh due 84.3 ms.
Binary size (`cargo build --release -p vis-cli`, Linux x86_64): 19,582,312 bytes before, 19,665,384 after (+83,072, +0.4%).

**Proof.** `tests/run_notices_pty.rs` runs Node's own step (the entry, on a pty, with the same home, state and environment) beside the native run and compares the bytes at the end of the terminal and the state files afterwards (timestamps near now normalised): all three notices, a tip with a fixed draw and one drawn at
random, each opt-out (`VIS_NO_SPONSOR`, `VIS_NO_MCP_PROMOTE`, `VIS_NO_UPDATE_CHECK`, `sponsor.enabled`, `mcpPromote.enabled`; `=true` opts nothing out), the test switch, a failed run, a state file handed to Node, the refresh (success, a 500, a registry that never answers: the process ends, leaves no orphan and records the failure; a second run asks nothing), and a proxy. A home is a scratch directory and the registry a stub on the loopback.
Replays of `cached-view` with `--notices all` and `--notices quiet` against Node with the same mode: `same` at the envelope, screen and style levels at 80x24 and 120x40. Unit tests cover the state reader and writer, the tip table and selection, the upgrade decision, the promo detectors and the semver comparison.

**Not verified / differences.** macOS (the code is unix-only but only Linux x86_64 ran), zsh, a machine with a real AI CLI config, a proxy that makes Node's own query work. Two runs that find the cache stale at once both refresh it (Node has the same race). A home the process cannot write makes each run start a refresh that cannot record its result (Node's waiting entry repeats its query then too).
The refresh's limit (2.5 s, 6 s) and its URL seam are the binary's own.  The three test switches (`VIS_PARITY_NOTICES`, `VIS_PARITY_RANDOM`, `VIS_PARITY_UPGRADE_REGISTRY`) are read in release builds too, like `VIS_PARITY_DECLINE`.
On a network that drops IPv6 packets without answering, the client tries the registry's IPv6 addresses first and may use its 2.5 s on them, where Node moves on to IPv4 after 250 ms: the refresh then fails, records that, and the notice of a new version is not learned (inferred from the client's source, not tried). A config of an AI CLI that holds something the reader refuses (a lone surrogate escape, comments) sends the step to Node on every run while no AI CLI is a target, since Node then writes no state. `Ctrl-C` during the step ends the process at once (a few milliseconds); Node's own process ends at that point too.

### Slice 10: the accepted differences of slice 8, measured and removed

The owner ruled on 2027-01-01 that every row of the table above that is a defect of the native view is fixed before the view is switched on, the expensive scrollbar one
included. Rows 1, 9, the first part of 11, 13 (where native is the better behaviour), 16 and 17 are not part of it. **Every row was measured in Node first**, on this machine
(x86_64 Linux, glibc, Node 24.24.0, npm 11.x first on `PATH`, a `dist` built from the commit the native binary was built from), with a capture of the scenario that shows it, and a row is
called fixed only when a twin of that scenario that failed before the change replays equal to Node's capture at `envelope`, `screen` and `style`. The captures added by this slice were made on
Linux, not on macOS.

**Row 8: the outputs of a hit found after the first batch are restored.** What Node does (capture `rerun-outputs-native`): the view starts on hits whose entries hold no outputs, a
file of one project changes and a plain run stores that project's entry with its `dist` while the view is open, a step overwrites the file, and `r` puts it back: the row is a hit and
replays at once, with no gate to open, beside another task that runs. The same machinery answers every task that starts after the first batch (the lookup of a task is made as it
starts), so the fix is at that one place (`Sched::look_up_again`): an entry that holds outputs for a task that declares some is restored on a thread of its own, **the row keeps
its slot and stays running until the restore answers** (`Message::Restored`, which wakes the loop: without a spinner ticking the loop waits with no timeout), and then it ends as a hit. It reuses
the checks and the restore of the run that prints lines (`miss.rs`: `late_restore`, `late_refusal`, `restore_entry`), and so their refusals: a manifest that is no plain path list, or names a path the
run may not write (the cache, `.vis`, another project's tree in a run of several tasks), is not restored and the hit replays with the tree as it is; a link above an output that leaves the workspace
refuses the restore (the core's own check); a restore that fails (a corrupt archive, a swap step) leaves the tree and replays the hit. One that cannot take its locks makes the task
run, as Node's does. Nothing can hand the run to Node at that point, so the conditions that made the restore unsafe are settled **before** anything is touched: a run of several tasks whose
projects lie inside each other and that declares outputs is Node's at the plan (`outputs_nest`, applied by `miss::prepare`, so also to the view of hits that can rerun); the
entry into the view still hands over a hit that holds outputs at the start (decided before `?1049h` and before any file is written, the 34 shapes of the hand-over test). **What Node shows that the
static renderer does not**: the restore's notice is the task's own text, with no task id and on one line (the panel and the terminal wrap it): `ⓘ cache restore refused — <reason>; the outputs were not restored` after the
cached output, in the panel and in the exit summary; `ⓘ cache restore skipped — <reason>; running the task` after the output of the task that ran, **in the exit summary only** (its panel shows what the pty printed).
Captures: `rerun-outputs-native` (restore beside a task that runs, 120x40 and 80x24), `-corrupt-native` (a failed restore: files as they were, no run), `-refused-native` (a directory above the outputs is a link
out of the workspace: the files behind it as they were, the notice in the panel and the summary), `-locked-native` (the lock directory is a file: the task runs, the notice in the summary). Unit tests in `sched.rs` hold the same four
outcomes on the files. Not verified: a signal that ends the process while a restore swaps (the core does not recover a killed restore, in Node either: its `.old-` and `.restoring-` paths stay), and the wait of a lock another process holds (30 s, the core's).

**Row 15: `SHELL`.** Node's pty child has `SHELL` because its environment is inherited and the pty library adds the user's login shell when the environment has none (and keeps a value the environment has, runnable or not); the native
child's environment is complete, so the library's own `env -u SHELL` removed it. `command_of` now adds the login shell (the user database's, if it can be run, else `/bin/sh`: the library's `get_shell`) when the environment has none. Capture
`task-env-native` (every variable a task on a pty gets, written by the task: `.env-dump/`, with what only the harness adds left out) differed by exactly `SHELL` before and is equal now; `task-env-shell-native` (a `SHELL` in the run's environment) is equal before and after.

**Row 14: how old the panel's text is.** Measured with a probe that opens a running task's panel, writes a line from the task when a gate file appears (polled every millisecond) and reads the time until a frame with the line comes out, 12 to 15 lines at a load of 40 to 55:
Node's latency is a median of 27 to 50 ms (minimum 10 to 15, maximum 55 to 347), native's a median of 8 ms (6 to 17). Native is the fresher one, by the amount of Node's own frame scheduling, and nothing a person sees depends on it
(the text is the same). Matching Node would mean adding delay to reproduce how slow its commit is, so it is left as it is.

**Row 10: tabs, control characters and NFC in a task's output.** Node's text layer (`sanitizeAnsi` on `ansi-tokenizer.ts`, then `squashTextNodes`) does three things to a task's text that the native port did differently: a tab is **four spaces** wherever it is (native went to a stop of eight);
every C1 control (U+0080 to U+009F) is dropped, but the C1 introducers start what the ESC ones start (a CSI of `U+009B` is read to its final character and kept only when it is an SGR, and `U+0090`, `U+0098`, `U+009D`, `U+009E` and `U+009F` start a control string that runs to `ST` (`U+009C` or `ESC \`; BEL too for an OSC),
where native dropped the introducer and left the string's text on the screen); and **a sequence that is malformed ends the text there**, whatever follows it, lines included. The format characters it draws nothing for were measured over every `\p{Cf}`
(U+00AD, U+061C, U+180E, U+200B, U+200E and U+200F, U+202A to U+202E, U+2060 to U+2064, U+2066 to U+206F, U+FEFF, U+1BCA0 to U+1BCA3, U+1D173 to U+1D17A); the zero-width joiners stay. **NFC: Node does not normalise** (a decomposed `e` and U+0301 stays two code points on the wire in Node's frames), so the row's claim was wrong and nothing was
changed for it. `rich.rs` now runs Node's tokenizer rules over the whole text before it lays it out (`sanitize`), and its unit test holds the result to 78 texts Node's own `Text` drew (`corpus/output-sanitize.mjs.in`, `tests/fixtures/output_sanitize_corpus.json`). Capture `task-output-controls-native` (one task
for each kind, panel, fullscreen and exit summary) differed in every panel before and is equal now at the three levels (its panels are opened while the tasks go, so that no title carries a duration). A C1 SGR (`U+009B 1 m`) colours the rest of its line and is **not** carried to the next one: Node's carry reads the ESC form only (the corpus cannot see it: it strips SGR; the unit test `a_c1_sgr_colours_its_line_only...` holds it, and the controls capture has such a line). **Not reproduced:** OSC 8 hyperlinks (Node keeps a well-formed one as a link in the terminal; native draws the text and no link), and the harness cannot
compare a line with a zero-width joiner or a Hangul jamo pair (`pyte` drops the rest of a draw call at such a character), so those were measured with the corpus only.

**Row 3: a filter text wider than the panel, and `Backspace`.** Captured in Node (`filter-long-cached` at 120x40, 80x24 and 100x30: 30, 90 and 240 characters pasted in one read, then Backspaced, a letter with a combining mark,
wide letters): the bar wraps onto more rows (the first row `/` and the text, the next ones one column in), the list above it gives the rows up, and native **already drew all of it exactly**: the table's "clipped" was true of an earlier slice only. Backspace takes one UTF-16 unit in Node: a letter and a combining mark is two of them
and Backspace takes the mark, as native does (a Rust `char` is a code point), but an emoji is two units and Node takes half of it, leaving a lone surrogate that is drawn as `U+FFFD`, and a second Backspace takes the other half. Native takes the whole emoji. That is the
broken half character the owner ruled not to reproduce, so the twin types an emoji and does not delete it again. (A capture of Node at 100x30 in which one Backspace of forty took no effect was noise from two keys read as one; two recaptures were equal to native.)

**Row 12: a task whose key cannot be made again at a rerun.** The table says Node fails the run. It was tried in five ways while the view of hits was open, each followed by `r` (captures `rerun-key-*-native`, Node and native compared at `envelope`, `screen` and `style`, files included): a file of a project that cannot be read
(`chmod 000`), a file of the root that every key covers (`.env`) that cannot be read, a directory of a project that cannot be read, a file whose name is no UTF-8 text, and a project whose last input file was removed (its directory still there). In none of them does Node fail: it keys the task over what it can read and runs it (or
replays the hit) as it would otherwise, and native does the same in all five, with equal summaries and an equal exit status. Only a project whose whole directory was removed fails in Node, and it fails in native too (the command has no directory to start in). So there is no difference to remove here, and no scenario in which the
native keyer gives no key but Node's does; the branch that keeps the old key when the keyer cannot answer stays, and is not reached by these. The twins are kept as guards.

**Row 10, found by the review of the first three commits: open colours and odd SGR parameters.** Node's text layer opens a colour that is still open at a line break again on the next line (`splitLinesKeepingSgr`), and reads a colon in SGR parameters as a semicolon and drops
the empty ones (`38:2::1:2:3` is `38;2;1;2;3`, `;31` is `31`, `4:0` is `4;0`); the port started each line with no colour and took neither. Capture `task-output-colours-native` differed in its styles before and is equal now. The same review found that a `getpwuid_r` entry that does not
fit 4 KB gave no login shell (it is asked again with a larger buffer, up to a megabyte). **Not done:** a long run of combining marks makes the width of its cell be measured again for every mark (quadratic; 260 000 marks inside the 256 KB cap would freeze the view where Node takes 68 ms), and the two ways out of the view that do not wait for a restore
(a terminal that is gone at `q`, a dead runner thread).

**Rows 4 and 11, the input layer.** The native decoder (`tty/input.rs`) already ports Node's parser (`input-parser.ts`, `parse-keypress.ts`); three things it did not port, each captured in Node first (`input-paste-cached`, `input-kitty-cached`, `input-esc-cached`, `input-requests-native`):

- **Bracketed paste.** Node's parser turns `ESC [ 200 ~ ... ESC [ 201 ~` into one event whose text is the paste whole, and with no `usePaste` in the app it goes to `useInput` as one input (`useInput` reads it as any text). So a paste is not read as keys: a newline in a
  paste into the filter bar is in the text and draws a new row, a `q`, `?` or `r` are text, and an escape sequence in it stays in the text (drawn as nothing: the bar's text goes through the text layer), a paste cut across reads waits for its end (and no `Esc` wait runs meanwhile), an empty one is nothing. The decoder now cuts the same events.
  The filter bar draws its text with the text layer's rules (`plain_text`: the escape sequences gone, a newline a row, a tab four spaces). Before, the newline was dropped and the rest of the paste read as keys (the `q` of `p ESC[A q` opened the quit dialog). The capture differed in four steps before and is equal now.
- **Kitty keyboard reports.** `CSI code [: shifted] [; modifiers [: type] [; text]] u` and `CSI 1 [; modifiers [: type]] letter`, read before the legacy forms as Node reads them: the text is the character (or the associated text: not the shifted one), the
  modifier bits are the protocol's (`Ctrl` 4, `Alt` 2 and meta 32 make `meta`), a code with no name and no text is nothing, a release is a press (Node's app does not look at the event type). They were dropped as reports; `/` opened no bar, `q` no dialog. The capture missed its waits before and is equal now.
- **A held-back `Esc` and the key after it.** Node's timer (20 ms) runs before its next read; the native reader read what had arrived before it looked at the timer, so an `Esc` whose wait was over and a key that came just after it were read as `Alt` and that key. The reader now ends an overdue wait first (unit test on a pipe).
  The capture has the keys 5 ms and 60 ms apart (the edge at 20 ms is a race that no capture can hold).
- **Text above U+00FF (the 50 ms hold-back).** Measured (`input-ime-cached`, captured twice): an event whose first character is above U+00FF is held back for 50 ms, each piece restarting the wait and joining the text, and any other input flushes it first and is
  read in the same turn (so the two see the same state: a composition typed and a Backspace 10 ms later leave the filter text one character short of what typing them in turn would, and the quit dialog, which ignores keys for 200 ms, takes a key that came 175 ms after it
  opened as 225 ms old). It is more than a delay, so it is ported (`Parser::ime`, `IME_WAIT`, the reader's deadlines). The capture differed in three steps before and is equal now.
- **Two requests in one read** (`r`, an escape sequence, `r`) ran the tasks the same number of times in Node and native in the capture (`input-requests-native`), so no difference was found to remove. An escape sequence inside a paste is swallowed by the decoder's first layer when it opens a
  string (`ESC ]`, `ESC P`...), which Node keeps as text: not changed. **Deliberate differences** kept on purpose: an unterminated paste ends at `Ctrl-C` and is given up at 1 MiB (Node keeps it, and every later key, for ever); a colour reply that a stalled loop cut in two stays swallowed
  (the overdue-`Esc` rule does not reach a string's opener or tail).

**Row 2: the exit summary at the width the terminal has when the view ends.** Node prints the summary's banner (`Header`: a row of the badge, a bullet and the title with a gap of one) and its count (or the failed tasks) as components laid out at the terminal's width at that moment; the status lines above them and
the tasks' output below are plain text and are not wrapped (the terminal wraps them). Measured at 27 widths (captures `summary-widths-cached` and `-failed`, a view started at each width; the corpus `tests/fixtures/summary_width_corpus.json` holds the bytes): below 54 columns the title shrinks and wraps under itself with a hanging indent of eight, the gap
between the bullet and the title can be one cell instead of two, a dim run that is cut is closed at the end of its row and opened again at the start of the next (`\x1b[2m (4 read from \x1b[22m`, `   \x1b[2mcache)  ·  Took ...`), and the banner can leave a blank row after it (52 columns: the title measures two rows and paints one). A duration can be cut in
the middle. The native summary now builds the same tree with the layout engine of the view (`scene::summary_block`: the badge, the bullet and the title as text nodes with a gap node between them, the body as a column of styled texts with `marginTop 1` and `paddingLeft 3`, painted into a buffer and written as rows with Node's
SGR transitions: what a row closes is closed in the order it was opened, what the next cell keeps stays open), and a unit test holds its bytes to the 27 captured blocks (every width from 40 to 80, a clean run of hits and a run with a failed task), which include the wide form the old fixed text had. `exit_summary` takes the width at the moment the view is left.
Captures `summary-narrow-native` (a run that executes tasks, resized to 42 columns with a long output line, and left there: equal at the three levels, the envelope included) and `summary-narrow-cached` (the same for a view of hits, resized and left in one step, so that no frame of the view at 42 columns, whose title carries a duration that wraps, is compared).
The twin that resizes a view narrow showed a second difference, fixed with it: **the quit dialog** is `min(50, columns - 4)` wide in Node and wraps its text inside two cells of padding (a row taller for each extra row of text); native drew it 50 wide, clipped. (The help popup below 56 columns was fixed with the popup's tree, see below.)

**Rows 5, 6 and 7 are removed. What was found.** A scroll view's **window and its scrollbar are state that the renderer updates one commit after it lays out**, and the layout engine squeezes boxes when a window is small. The native view modelled that for the task list and the output panel (`Pane`, `settle`); the help popup was drawn from a rectangle outside the tree, with a scroll offset only.

- **The help popup** is now what Node builds: `Dialog` of the component kit is a box of `maxHeight = floor(rows × 0.8)` (the engine has no maximum: a dialog that comes out taller is laid out again with that height), a title, a scroll view (`flexGrow 1`, `flexShrink 1`, `paddingX 2`) and a footer with `marginTop 1`, centred in a tree of its own (`scene::dialog_tree`); its text is the five boxes of `vis-task-runner-app.tsx` (heading row, rows of a 24-wide box and a text, single texts), not a flat list of lines, so the engine wraps and squeezes them as it does everything else. `state.help` is the scroll view's `Pane`, and its keys scroll through it. What that reproduces with no rule of its own (`help-short-cached`, `help-scroll-resize-cached`, `help-short-start-cached`, `help-narrow-native`, all equal at the three levels; before the change they differed at 3 to 6 steps each):
  - a popup scrolled to its end and then enlarged keeps the small window: its content is moved up by the offset, so the box is as tall as what is left of it;
  - at 13 and 12 rows the window is two rows and one, the first section is squeezed by one row (its heading box has no height), and **the renderer leaves out a node that lies entirely outside the clip of an `overflow: hidden` box, with everything inside it** (`render-node-to-output.ts`): the heading is not drawn, and the window shows blank rows (`paint_node` has that rule);
  - the keys of the popup that change nothing of the app's own (`j`, `k`, paging, `Home`, `End`, the keys it swallows) do not render the app, so the items are not measured again and the content height stays the one of the first layout (`End` at 13 rows shows rows 24 and 25 of a content of 26, not the last two of thirty); `Esc`, `?` and `q` do render it;
  - text with style codes in it skips the renderer's code-point prefilter and is measured with every ambiguous character (an arrow, an em dash) as two wide, so `↓/j Move down` wraps in a box 14 wide (`rich::wrap`); plain text keeps the prefilter.
  The quit dialog is the same `Dialog` and is built by the same code (`scene::dialog_tree`, with its own scroll view kept as `State::quit_view`): it is at most `floor(rows × 0.8)` tall, so at 10 and 11 rows it is eight rows and squeezed (`quit-sizes-cached`), its footer wraps below 42 columns, and it is mounted anew (the countdown starts again, the popup is at its top) when a resize crosses the width at which the side by side layout becomes the stacked one (`dialogs-remount-cached`: Node shows `Exiting in 3…` again after 1.3 s of countdown). The help popup below 56 columns is now equal too (`help-narrow-native`, `quit-narrow-native`). A footer that wraps has the bold of its keys on the row of the key only: the row it wraps onto is dim alone.

  **What is not reproduced.** Through a *chain* of resizes to very narrow widths the list's header keeps a layout Node's renderer keeps from an earlier call that the native calls do not reproduce (after 40x13 or 41x24 and then 44x14, Node's `Duration` box is a cell narrower and wraps: `CacheDuratio` / `n`; a fresh layout at the same size, and the frames oracle over 1,876 sizes, agree with native). `help-narrow-native` goes through 56, 50, 46, 42 and 40 columns and is exact; a quit dialog opened at 44x14 after 41x24 and 40x13 (tried: `quit-narrow-native` as first written) differs in the header at the steps after the second resize. Node's renderer also makes more layout calls per commit than the settle loop does; the twin does not pin them down.
- **Row 6: the bar's glyph column (fixed).** Counted over the stacked and resize twins (265 steps), Node's glyph column was as long as native's in 245 steps, **one row shorter in 17, two in 2 and three in 1, never longer**, in frames in which the panel or the window changed size, and the unmasked frames oracle failed in 8 of its 160 frames (done views stacked at 60x24, 80x24 and 99x30). The cause is in the layout engine, not in the scroll view: the glyph nodes of a bar are text nodes that React keeps (by position) when the bar gets shorter or its thumb moves, and a node that is not dirty **answers a layout call from what it measured before**, where the answer is a result measured for another size if both sizes round to the same whole cells (`canUseCachedMeasurement`: the sizes are put on the cell grid before they are compared; a size that is exact and equals the old computed size, and an at-most size that is stricter and still valid, are taken too). Twelve glyphs squeezed into eight rows are 0.67 rows each; the eight that stay are asked for 1.0 rows, which rounds to the same row, and keep the heights and tops they had (`0:1 0:2 1:1 2:1 2:2 3:1 4:1 4:2`, where a fresh column has one row each). Reproduced in isolation with the engine itself first (the test `a_glyph_column_that_lost_its_last_glyphs_keeps_the_sizes_the_first_ones_had` holds `flex.rs` to its numbers at four heights), then carried through the tree: `flex.rs` keeps Node's per-node caches (the last layout and the eight measurements the ring keeps, dirty flags and the layout call number), and the trees are rebuilt at every layout call, so a node takes what the node at the same place in the tree of the call before remembered when it, and everything below it, is unchanged (`flex::Memory`, by the index path and a hash of the boxes and texts; the box it was laid out as goes with it, as a node that answers from its cache is not laid out again). That is what the renderer keeps when React does not change a node, and the glyph nodes of a bar are only the case that showed it. The tree that is painted takes what the last call took, so painting is the same layout as the last commit. The twins compare without `--mask-bar` (the harness flag stays for other uses), and the oracle without its mask.
- **Row 5, first part: layouts the entry check declines.** The 1,876-frame grid of `app-frames.mjs.in` has fixed durations and every size from 40 to 160 columns and 10 to 40 rows: the committed sample of it (five sizes) is equal, the bar aside. A sweep of a view of hits through widths 100 to 40 by `resize` (not kept) differed from Node below 80 columns at every step, but the title of such a view carries a real duration whose width decides its wrap, so the sweep measures the duration, not the layout; the quit dialog was the one real difference it showed (fixed above).

**Proof of slice 10 (x86_64 Linux, Node 24.24.0, 2027-01-01).** The full replay of every twin (90 scenarios, in chunks of ten to twelve, each in the foreground) against the captures, at `envelope`, `screen` and `style`, without `--mask-bar`: equal but for what the table names as not removed or as the harness' limit: the tail of `ctrl-c-signal-native` and `persistent-signal-native` (finding 17, ruled), the 60x20 hand-overs (the summary's width), the widths of a duration in a title (`output-keys-native` at 80x20, `streaming-widths-native` at 200x60, `waiting-output-native` at 107x30, `task-output-controls-native`), and the elapsed time of a running task in the row a popup leaves uncovered (`stdin-modes-native` step `help-then-i`, which the binary before this slice shows as well: one run in three against the same capture, and it is the same cells). The pty suites of the crate (`tty_pty`, `screen_pty`, `run_view_pty` three full runs in a row, `run_notices_pty`), the unit tests, `clippy --all-targets -D warnings` and `cargo fmt --all --check` pass. The release binary is 19,581,928 bytes before the slice and 19,768,936 after it (+187,008, +0.96%; that includes the commits of other slices on `next`).

### Slice 12: tasks that wait for each other

A terminal run whose tasks depend on each other (a `dependsOn` with `^target`, a target of the same project, another target, a selector, or projects that depend on each other and
order the start) is drawn and run by the native view; slice 11 had answered such runs off a terminal and handed the terminal ones to Node. **Node was captured first**, at the three
usual sizes (80x24, 120x40, 80x20; 120x40 where a scenario is long: `edges-*-keys-native`, `edges-chain-failed-keys-native`), with `tests/run_tui/scenarios/generate.py` ("Slice 12"): the
scenarios, each in `tests/run_tui/captures/edges-*`, are in `tests/run_tui/README.md`. Every replay below is equal to them at `envelope`, `screen` and `style` (files, spawned tasks and survivors
included) but for the SIGINT tail of the two `-sigint-` scenarios, which is finding 17's exception, as `ctrl-c-signal-native`.

**What Node does** (measured; each is a step of a capture):

| | Node |
| - | - |
| a task that waits | a pending row (a dot, `…`, no time) until every task it waits for has a result; it is started in the scheduler's order once a slot is free |
| a task whose dependency failed | never spawned (the `.marks` of the harness say so); its row becomes `—` (bright black, bold) with `—` in the cache column and `0 ms`; its panel says `Skipped: upstream dependency failed (<the task that failed>)` (for the tasks that waited for a skipped task too) |
| counters | a skipped task is counted by nobody; `N total` is every task of the run; the title says `Completed` with a failed run |
| exit summary | `—  vis run <id>   [skipped]` (dim label), its output dumped under a grey `—` header with the failures still last; the exit status is that of the failures (1), or 0 after Ctrl-C typed as a key |
| `q q`, Ctrl-C, SIGTERM while a task runs and others wait | the running task is stopped (exit 143: a failure), so **its dependents are skipped and nothing else starts**; the summary file says `failed 1, skipped N`, the exit summary printed at the leave has `?  [skipped]` for every row that had no result yet |
| `R` on the failed task | only that task runs again; when it passes, **what was skipped stays skipped** (the run is `Completed` again, `✓ 2` of `4 total`); leaving then says `Successfully ran`, exits 0, and the summary file still says `failed 1, skipped 2` (`edges-chain-retry-quit-native`) |
| `r` after a break | a task that ran in the first pass and is skipped in the second keeps the hash and the hash details it had (its summary entry has them, with `cacheable: false`); one that never started has neither |
| `R` on a skipped row, `F` filters | nothing happens; `F` (failed, running, passed) never shows a skipped row, all does |
| `r` | every row is pending again, the tasks that ran are not looked up again, those that were skipped are (they never ran) |
| keys | a task is keyed when it starts with the keys its dependencies had in this run; a dependent found in the cache after its dependency ran (or hit) is `Local` |
| tasks a `dependsOn` pulls in that are not of the run's target | **not in the table** (`vis run test` lists the four `test` rows) but in every counter (`✓ 8`, `8 total`, `◷ 3`) |

**What the native view does now.** `Sched` (`live/sched.rs`) takes the batch from `Graph::ready` (`schedule.rs`: the first tasks of the scheduler's order whose dependencies all have a result), keys each task as it starts with the dependencies'
keys folded in (`key_with_dependencies`; a key that cannot be made makes the task run and its dependents run unkeyed, as the run that prints lines does), gives a failed task's dependents a `skipped` result in `block_dependents` (breadth first,
only the ones still waiting, before the failed task's own result, and for a task that a leave stopped as well), and only frees a dependent when the task it waits for has a result (a hit whose outputs are restored on a thread frees it at the answer).
`State` has `Phase::Skipped`, rows the table does not list (`Row::hidden`, after the listed ones, so that every counter is a count of rows), and the store's own running count (started minus results, never below 0: a skipped task's result takes one
away, so `◷` can say 0 or 1 while two tasks run, as Node's does). The exit summary lists the table's rows only, says `N tasks failed:` with the store's count and names the failed rows of the table (a failed task that is not listed is counted and not named).
`mod.rs` no longer hands a terminal run with edges to Node, passes the depths of the projects to the scheduler (`miss::prepare`) so that the deeper project starts first, lists the hits of a run of hits in the order the lookups started (the summary file's order: a task after the tasks it waits for; the view lists its rows by task), keeps the key a task had when it last started so that a task that is skipped after it ran once keeps its hash in the summary (`Finished::kept`),
and reads the directories of the whole workspace for the vite-client question when the config builds the graph. `Plan::fresh` keys a rerun layer by layer.

**Shapes.** Native: every shape of `run_edges` that `configured_keyer` builds (`^target`, a target of the same project, `{ target, dependencies }`, `{ target, projects }`, and a target no project has, for which there is nothing to wait for), projects that
depend on each other with no task waiting (the deeper one starts first; `edges-depth-*`), peer dependencies only (`edges-peer-*`: they order nothing, no `^target` follows them) and a `dependsOn` on a target the run does not name (`edges-unreached-*`).
Node's, decided before the screen is entered and before a file is written (the hand-over table of `run_view_pty.rs`, 30 cases, each with and without `VIS_CLI_TEST`): a graph with a cycle (a task that waits for itself), a selector that matches no project,
a cycle between projects, a long-lived target that a task waits for (`a_task_that_waits_for_a_long_lived_one_is_handed_over...`), and what the entry checks already declined.

**Proof (x86_64 Linux, Node 24.24.0, npm 11.x first on `PATH`, 2027-01-02).** 69 scenarios, 187 scenario/size pairs, Node captured and the native binary replayed on this machine: equal at `envelope` (but the two SIGINT tails), `screen` and
`style`. The `keys` scenarios hold the hashes (and, in the tracker's `fields` and `listed`, which fields each task's entry has and, for a run of hits, the order the tasks are listed in): after the view's own run (misses) a plain run by Node stores entries, and the hash of every task in the view's summary names one (chain, diamond, `^build`, same project, other target, selector, depth); the `changed-*`
scenarios hold the other direction (Node filled the cache, the view finds the late dependents: `Local`). Older twins (94 scenarios): equal to their committed captures but for the documented exceptions (finding 17's two signal tails, the width of a duration in `streaming-widths-native`
and the help row of `stdin-modes-native`), the hand-overs that were hand-overs before (`summary-widths-cached` below 53 columns, `filter-cached` and `navigation-cached` at 60x20, `output-style-config-native`), `failure-block-native` (needs `VIS_FALLBACK_ENTRY` in the replay's environment:
equal with it) and `task-env-native` with `task-env-shell-native` (the committed captures were made with another `PATH`; both are equal to Node captured on this machine). The pty suites
(`run_view_pty` 93, `screen_pty` 22, `tty_pty` 17, `run_notices_pty` 10, `routing`, `handover_kinds`), the unit tests (1697) and `run-all-hit-parity`, `run-depends-on-parity`, `task-graph-config-parity`, `cache-hash-parity`, `summary-commands-parity`,
`run-outputs-*` with the binary outside the package: pass, but for four tests that fail the same way with the binary before this slice (three "leaves the same home behind" of `run-miss-parity`: `mise` writes into the home of Node's run; one restore notice that wraps with this machine's temporary path).

**Differences left.** (1) Not compared: macOS and Windows (the view is unix-only and every replay was Linux). (2) A hit whose entry holds outputs and is found after a dependency ran is restored on a thread as before, and the dependents wait for the restore's
answer; a run whose plan finds outputs beside a miss is Node's (`RUN_OUTPUTS_HIT_BESIDE_MISS`), so no capture holds the two together. (3) The `?` of the rows that had no result when the view was left is as before (`[skipped]` with `?`); Node says the same.
(4) Node's `vis run` with a flag (`--parallel`, `--no-cache`) on a terminal is still Node's (the view of a run with flags is a later slice).

**Node findings** (the numbers continue section 12): 68. a failed task the table does not list (a `dependsOn` that failed) is counted and named nowhere: the exit summary says `1 task failed:` over an empty list and the task's output is not printed at all; 69. the footer's running count is
`started - results` clamped at 0, and a skipped task's result is one of the results, so `◷` says 0 or 1 while two tasks run, after a failure that skips something; 70. the selection does not go to a failed task the table does not list, and one that is listed takes it back from where the person moved it at the next unlisted failure.

### First slice that lands with a visible pty diff

Slice 1, held to the `cached-view` scenario: a run whose tasks are all cache hits (a plain run fills the cache first, as in
`cached-rerun`), steps `cached` (view up, every row `Local`, the dim `✓ 4`), `quit-dialog`, `confirm-quit` (the exit summary
with `(4 read from cache)` and `[local cache]`), at 80x24 and 120x40.

Acceptance:

```sh
.venv/bin/python harness.py replay --scenario cached-view --out out/native \
    --vis env VIS_PARITY_DECLINE=1 /abs/path/to/target/debug/vis \
    --pre-vis node /abs/path/to/packages/tooling/vis/dist/bin.js
.venv/bin/python harness.py compare out/native --scenario cached-view --level envelope   # then screen, then style
```

`VIS_PARITY_DECLINE=1` (`src/process.rs`) makes a run the native code declines exit silently with 70 instead of handing it to
Node. Without it a replay that the binary declines would run Node and compare Node with Node, and print `same`. The `env`
wrapper is how the variable reaches the binary (the harness builds a fixed environment for the child), and the binary path
must be absolute. Slice 1's own work includes making that switch the only way the replay can pass.

Why this one:

- it needs no task execution and no pty: every task is a cache hit, and the native cache-hit code (`src/run/mod.rs`) already
  keys and looks them up before it prints anything;
- it needs only what every later slice needs (alternate screen, frame, header, rows, footer, status summary, the quit
  dialog, restore, the exit summary), so nothing is thrown away;
- the diff is visible by eye: today the binary declines a terminal run, so the replay exits 70 and the compare reports every
  step missing; after the slice it shows which rows and which style runs differ, and ends green.

What the slice had to do as well, because the native `run` declined this fixture's relatives (written before a native binary
existed; each item says what was done):

1. **Open the terminal path.** `environment_look` returns `None` as soon as stdout or stderr is a terminal
   (`src/run/preflight.rs:118`); the new path goes there, behind a test-only switch until slice 8. _Done:_ `terminal_facts` in
   `preflight.rs`; the "switch" is requirement 2 below, not a new variable.
2. **`VIS_CLI_TEST`.** It is in `NODE_ONLY_VARIABLES` (`preflight.rs`), so any run with it set goes to Node; the harness sets
   it for every run to silence tips. On the terminal path it must not decline (native prints no tips; Node's are slice 8),
   or the references must be recaptured without it and with a way to silence the tips. _Done, the other way round:_ on the
   terminal path `VIS_CLI_TEST` is **required** (it is what makes Node print no tip, so the native run is equal to Node's);
   without it the run is Node's. It still declines a piped run.
3. **The workspace.** The scenario uses what the native path can read: a literal config (`export default { defaultBase: "main" }`,
   an inert key), no `dependsOn`, no `cache`, no `inputs`, and no `--no-preflight` (the native parser does not take it);
   the preflight passes because the fixture holds the lockfile copy pnpm leaves in `node_modules/.pnpm/lock.yaml`.
   The other scenarios use a computed config with `dependsOn` and so are not reachable by the native cache-hit path; they
   serve later slices. _Done, with one more thing:_ the projects must not depend on each other (`independent`; section
   "Slice 1: what landed").
4. **What Node prints for a cached run in a terminal differs from the plain one** in one way that matters here: the summary
   says `(4 read from cache)` and each status line ends with `[local cache]`; `render.rs` already prints both for a
   non-terminal run.

The order of the exit-summary lines for tasks that end together is fixed natively (project order); in this scenario the
order is stable.

## 11. Risks

1. **Emulator parity** (6.3): resolved in slice 4 by not having an emulator: the panel shows the port of Node's own buffer through a port of its own wrap, and both are held to corpora
   rendered by Node (400 buffer cases, 700 wrap cases). What is left is what the buffer does not know (a screen switch, a scrolling region): Node does not either.
2. **Layout rules that are computed, not declared**: the list panel's width comes from a flex shrink and not
   from the code (section 3.2; `round(cols*2/7)` was the first guess and is wrong at five of eight widths); the same may hold for the vertical split, the dialog widths on narrow terminals (60x20 is
   captured for help only) and the duration-dependent title wrap. Mitigation: measure with more sizes before each
   layout slice; the harness makes one more size a one-line change.
3. **Two behaviours Node has that a native reader would not**: multi-key reads as one input (with every handler of the read
   seeing the same state), and the 200 ms quit-dialog debounce. Both are matched since slice 2 (section 4).
4. **Signals while in raw mode and the alternate screen** (section 7): restore must run on every exit path. The spike has
   it for raw mode and the cursor; a missed `?1049l` leaves the user's shell on the wrong screen, which is worse than a
   wrong colour.
5. **Time**: durations and the spinner are time-dependent; a native frame must read time from one clock, and the
   tests rely on the normalisation, so a changed duration format in Node breaks the references (the harness fails loudly
   on a MISS, not silently).
6. **Windows**: ConPTY in the core exists, but the view's terminal behaviour (`?2026`, `38;5;8`, key decoding) was never
   captured there. The hand-over for Windows terminals stays until a Windows capture exists; this design does not claim
   parity there.
7. **Node changes under the references**: the TUI is under active change; each Node change to the view needs a recapture
   (`harness.py capture`, review the diff of `captures/`). Keep the captures in step by running `compare` in CI against Node on
   the same commit (cheap: Node only, about 3 minutes).
8. **Colour answers**: Node queries the terminal colours; whether it adapts to a light terminal is untested (section 2).
9. **Binary size and startup**: ratatui is already linked; a vt100 parser adds a small crate. The view is lazy (built only
   for a terminal run that gets that far), so `--version` and the non-terminal paths do not pay for it; measure
   `vis --version` startup before and after slice 3.

## 12. Node findings that look like bugs

Each was seen in the captures (the scenario and step are given) unless it says "source".

1. **`Took` includes the time the view stayed open.** The banner says `Took 4 s 890 ms` where the view's own title said
   `Completed ... (3 s 259 ms)`. `store.startTime` to the moment of exit. (`success-stays-open`, `confirm-quit`.)
2. **`/` filter bar cannot take `q`, `?`, `r`, `R`**: they are handled globally while the bar is open (`filter`).
3. **Closing the filter bar with Enter or Esc clears the filter text**: a text filter cannot be confirmed and kept (`filter`).
4. **Two failure glyphs**: rows use `✖` (U+2716), the status summary `✗` (U+2717).
5. **PgUp/PgDn/Home/End do nothing in the task list**; `Ctrl-u`/`Ctrl-d` exist only in output panels (`navigation`).
6. **Done-state split footer hides `Esc BACK`, `Tab PANEL` and the scroll hints**, which still work (`navigation`, last steps).
7. **Several keys in one read are one input**: `jj` and `qq` sent together do nothing (found while writing the harness;
   a paste, or a script, hits it).
8. **Follow mode does not follow.** Opening a task whose output already overflows the panel shows its top with
   the bottom title saying `f FOLLOW` (not `PAUSED`); 40 more lines arriving afterwards do not move the view either
   (`streaming-resize` steps 1 and 2: `chunk A 001` stays at the top). Pressing `f` twice, or resizing, jumps to the
   bottom (steps 5 to 7). The bottom title claims follow is on.
9. _(Withdrawn.)_ An apparent blank panel after a resize was an artefact of the harness's emulator, which painted half a
   frame; with `?2026` honoured it does not occur.
10. **A TUI run never writes the cache**: every pty task has `task.cache = false` (source: `executor.ts`), so a repeat TUI run
    is cached only if a plain (non-terminal) run filled it first; the `Local` labels in `cached-rerun` come from such a run.
11. Persistent-task and service-dock behaviour is not captured (section 2).
12. Node asks the terminal for its colours and never uses an answer the harness could observe (section 2).
13. **Every task's pty starts at the whole terminal's size**, not its panel's (`executor.ts:324`, `handler.ts:294`); only
    the task whose panel is on screen is resized afterwards, from an approximation of the panel. A task started
    behind a split view therefore draws for the wrong width until someone views it.
14. **A failed run exited 0 after `q` in the TUI and 1 without a terminal. Fixed (2026-12-26, owner's ruling, Node and native):** the view's status is 1 while a task is failed
    when it closes (section 9). `Ctrl-C` as a key stays 0 (see 16).
15. **After `r` (rerun) the whole exit summary prints twice**: the `✓ vis run <id>` lines, the banner and every task's
    output appear once for the first run and again for the rerun, in the same scrollback (`cached-rerun`, `rerun-retry`,
    after `confirm-quit`).
16. **Ctrl-C during a run prints `Successfully ran target build for 4 projects` and `0 tasks completed` and exits 0**
    (`ctrl-c-key`). The same signal sent from outside (`ctrl-c-signal`) exits 1 without that banner.
17. **A SIGINT or SIGTERM sent to the process erases rows of the user's normal screen.** After `?1049l ?25h` the handler's
    cleanup writes `ESC [ 2K ESC [ 1 A` for every row of the last frame (40 of them at 120x40) and `ESC [ ? 1049 l` again,
    this time on the normal screen the terminal went back to. A terminal puts the cursor back where it was when the alternate
    screen was entered (the prompt), so the rows above it, the user's earlier output, are cleared. (`ctrl-c-signal` raw bytes,
    `2.162 s`; the bytes are measured, the effect on a real terminal's scrollback is inferred, not observed.) The native view
    restores and does not erase. **Ruled and accepted (2026-12-26):** native keeps restoring the terminal without erasing the last frame's rows; this is an accepted difference, not
    a defect to fix (`ctrl-c-signal-native`'s `envelope.tail_before_leave`).

18. **Ctrl and Alt letters act as the letter.** The handlers compare the text of a press and never look at the flags: `Ctrl-K` moves
    up, `Ctrl-Q` opens the quit dialog (and confirms it), `Alt-J` moves down (`keys-cached`). Only `Ctrl-C` is checked.
19. **Replies to the colour queries probably reach the app as input** (source, not observed: the harness does not answer them):
    the parser makes `Alt-]` and a text of the rest, which cancels the quit dialog and would be typed into the filter bar. The probe
    reads the same chunks through a `data` listener beside the app's `readable` one, and puts what it did not recognise back with
    `unshift` when no other `data` listener exists, so a key typed in the first 200 ms after the first dialog is drawn may be
    delivered twice (`terminal-palette.ts`, `runQuery`; source only).
20. **The keys of one read are handled against one stale state** (section 4): `j` and `Down` in one read move once, and the bar keeps
    only the last of the edits typed in one read.
21. **The help popup shows other lines than the top ones when its window is two rows or fewer** (80x13, not explained; section 3.2).
22. **`Space` types a space into the filter bar and `Tab` types nothing**, and the text of one read (a paste) is typed whole.
23. **Below the minimum size an open quit dialog neither counts down nor takes keys, and an open popup loses its scroll** (source: the app
    returns the notice before it builds the dialogs): `q` at 30x8 does nothing visible and the dialog appears, from 3, when the terminal grows.
24. **Leaving the view with a task still going does not stop the run** (`ctrl-c-key-native`, probed): the running tasks get SIGTERM and the summary prints,
    but the orchestrator carries on: tasks waiting for a slot start after the view is gone, the killed tasks end `143` (failures), `.vis/last-failures` and
    `.vis/last-summary.json` are written at the end, and the process exits 0. A waiting task that blocks keeps the process alive for ever: the shell
    does not come back after Ctrl-C. Native reproduces the observable behaviour (see "Slice 3"); the owner may want the first rather than the second fixed in Node.
25. **In the list view the pty of the selected running task is resized** to `columns x (rows - 4)` whenever the selection, the pins or the terminal size
    change (`vis-task-runner-app.tsx`: the effect that is meant for the output panel has no view-mode condition), so a task gets SIGWINCH from a keypress in the list.
    Native does the same (`the_pty_of_the_selected_running_task...`).
26. **The em dash is laid out two columns wide and drawn one**: in the cache column a finished row's `—` is one column left of a running row's `…`.
27. **The footer's `gap={2}` is a row gap too**: a wrapped line of hints is two blank rows below the first, not directly under it.
28. **A task that ran in the view says `cacheable: false` in the run summary** (finding 10's other half), and no self-modified-input check runs for it.
29. **The pty child of Node has `SHELL`** from the user database when the environment has none (the runner's `portable-pty`); the same environment through a
    native task has none. Real terminals set it, so only a bare environment sees it.

30. **The compact list's header is laid out by a flex shrink over two text boxes that overlap and clip** (`split-width`, `navigation`): the badge's last column is the title's
    first (the badge reads ` VIS` in four cells), the title box reaches one column into the panel's padding, and the header is as tall as the tallest text *measured*, so a
    third row can be blank (laid out by the engine since slice 5).
31. **The list panel jumps from 34 to 48 columns at 120 when the output panel has no text** (a waiting task, a list with no row: `waiting-output-native`, `output-cached`): the
    shrink depends on the output panel's width basis, which is the terminal's for a panel that holds a scroll view and the text's for the message. The first Enter on a task
    that has printed nothing makes the list wider, and its first line makes it narrower.
32. **Follow is undone by the app itself** (the cause of finding 8): the app mounts the panel and, a tick later, calls `scrollTo(saved offset)` (0); the scroll view had just
    jumped to the bottom. From there the window is more than the follow threshold (3 rows) above the bottom, so new output never moves it. A panel that is opened on output that
    does not overflow yet does follow once it does.
33. **`Ctrl-J`, `Ctrl-K` and `Alt-j` scroll the output as the letters do, and `d` and `u` need `Ctrl`** (the list's quirk, finding 18, in the panel); a scroll by `j` or `Down` also turns follow off, so a
    panel that was scrolled once and is remounted by fullscreen starts at its top.
34. **The wrap and the painter disagree about width**: `getStringWidth` says two for an em dash, `•`, `█`, arrows and some letters, the renderer paints one cell, so rows are wrapped earlier than
    they have to be and the footer's arrows are measured as four columns and drawn two (finding 26 is one case). Text is measured twice, too: a whole line is measured at the width it is
    painted (an em dash is one cell), which decides whether anything is wrapped, and the wrap measures each word alone (an em dash is two): a line that just fits is left alone
    where the same line a cell longer is wrapped a cell early.
35. **A failed task's panel holds a block that is not its output** (source: `failure-render.ts`): an error header with `at` frames becomes `✖ Name: message`, a code frame of the resolved
    source, the stack and a rule above the output; the exit summary prints the raw output. Native shows the raw output in the exit summary, as Node does, and, since slice 8, the block in the panel, made by Node's own function.
36. **An output that ends in a line break shows a blank row at its end** (the buffer's text ends in the empty line after the last break and the panel does not drop it), and the scrollbar counts it.
    Unless something wraps: `wrapText` takes the last line break off what it wrapped, so the same output with one line wider than the panel has no blank row.

37. **Crossing the 100-column switch mounts both panels anew.** The side-by-side and the stacked layouts are different elements, so a resize across the switch remounts the output
    panel and the list: the output jumps to its bottom (a first measurement while following), the list's window to its top, and the app's saved offsets are not restored. Within
    a layout a resize keeps the panels and their offsets (`resize-streaming-native` steps 3 to 5).
38. **A running run at 80x24 stacked has a list with no window.** The list box is 10 rows, the header 1, the slots' panel 6 and the scroll view's padding 2, so the scroll view's window is
    0 rows and the task rows are visible only in the slots' panel under it; the keys move a selection that has no visible row. Its content overflows into the panel beside it.
39. **A scrollbar's glyph column can be laid out from an earlier commit** (below 100 columns): after the window's height changed, the glyph `Text` nodes keep the sizes of the old
    count, so the bar is one to three rows shorter than the window. Side by side it is exact.
40. **The bar's glyphs are measured with the wrong width**: `█` is two columns wide to `getStringWidth` and drawn in one cell, in a column one wide; it takes the bar column's natural height up
    (and the shrink with it) although nothing wraps.
41. **A scroll view re-measures only when its own state changed or the app rendered**, so after a layout change that no event of its own follows the bar, the offset and the viewport states
    are those of the commit before, and Node draws with them until the next key, tick or resize.

42. **The exit summary is printed once for every start of the run.** `startCommand` renders the app again (the same instance: `render()` returns the existing one for the same stdout) and subscribes the printing to
    `waitUntilExit()` once more, so after `r` the summary prints twice, after two reruns three times (`rerun-twice-native`, a count of the banner in the scrollback). A retry starts no run and adds none. Finding 15's cause.
43. **`Took` and the title's time after `r` and `R`.** `requestRerun` sets the store's `startTime` to the moment of the key, so `Took` and `Completed ... (time)` count from there (and still include the time the view stayed open, finding 1); a retry keeps the run's
    start, so the title after it counts everything since the run began. The retried row's result has no times: its duration is `—`, and the panel's title, which shows `duration ?? elapsed`, keeps the duration of the first run while the retry
    runs and shows the last tick's time after it (`retry-view-native`).
44. **`r` and `R` act only once the run is over** (`state.done`): while it goes they fall through, the filter bar types them and a list does nothing. (Finding 2's bar cannot take them only for a run that is over.)
45. **`r` resets the store and keeps the rest of the view**: rows, counts, outputs, clock and the view (the list) are reset; the selection, the pins, both filters (a bar that was open stays open), which panel has the focus (so the output can have it while the
    list is up), the follow switch and the saved scroll positions are kept (`rerun-state-native`).
46. **A task that ran on a terminal is never looked up again.** The executor turns the cache off on the task object (`task.cache = false`), which the orchestrator reads at the next start of the run: a cache filled in another terminal
    meanwhile is not used for it. A task that hit is looked up again. The runner's hasher is made again for each start, so the lockfiles, `tsconfig*.json` and `.env` are hashed anew (`rerun-cache-native`, `rerun-files-native`).
47. **A retry is not a run.** `runConcurrently` on a fresh terminal (`stdin: "pty"`, the terminal's size) with the first attempt's command and environment, and two life-cycle calls: no cache lookup, no `.vis/last-summary.json`, no failure log, no hook beyond
    `startTasks`/`endTasks`, no kill of others, no retry budget, no timeout. The output stays until the first chunk. The selection jumps to the first failed row when the retry fails again (`rerun-retry-native`, with the files).
48. **In the input mode `Ctrl-C` is a byte for the task** (the app does not exit on it there), and so are `q`, `?`, `r`, `F` and `/`; `Ctrl-H` and `Alt-Backspace` are `DEL`, `Alt-Enter` is Enter, an `Alt` letter loses its `ESC`, `Ctrl-\`, `Ctrl-]` and `Ctrl-Space`
    are dropped, a function key is nothing, and a paste is one write (`stdin-interactive-native`).
49. **The mode follows the panel to another task** (source, not captured): with the status filter on `running`, a task that ends leaves the list and the position holds the next running task, whose terminal then gets what is typed. Not reproduced: the mode ends instead.
50. **Every rerun writes a warning to the terminal** (`render()` was called again for the same stdout...), straight to stderr while the alternate screen is on; the next frame erases it. Not reproduced.
51. **The panel follows output one commit at a time.** A chunk that adds two rows in one commit leaves the window one row short of the bottom (the scroll view's viewport is measured in the commit before its content effect), and in the stacked layout the banner of the input mode
    lies on the border row then (the same layout engine, traced). Node commits each chunk; two chunks in one commit are two in Node.
52. **The panel of a task that has printed nothing is not yellow in the mode and has no banner**, only the bottom title changes (`Esc cancel | Enter send`).

53. **`run.outputStyle` is not a config key.** The output style of a run is `--output-style`, `run.quietOnSuccess` and a target's own `options.outputStyle`; a config with `run: { outputStyle: "quiet" }` is the run without it, with no
    warning (`output-style-config-native`: the exit summary repeats the output). Native hands such a config to Node: a key it ignores today may be one it reads tomorrow.
54. **`tui.autoExit` on a run of hits opens the dialog with the first frame, and the same countdown rules hold as for any run** (section 4 and the slice 7 notes): a key cancels it for good, `r` and `R` close it and
    the next `done` opens it again from the start.
55. **`run.quietOnSuccess` silences the failed tasks' output in the exit summary too**, although its documentation says failures still render: in the view the dump is skipped as a whole
    (`quiet-on-success-failed-native`). A run without a terminal keeps printing failures.
56. **Persistent tasks are not in the task graph.** The runner's graph is empty (its summary says `total: 0`, written at every start); `runPersistentTasks` starts them all at once afterwards, on ptys, with `killOthers: ["failure"]` (`persistent-basic-native`).
57. **A persistent row is a service that is up**: bold green `●`, `running` in the duration cell (green, dim), where a task spins and shows its time; the exit summary prints a still-running one as `■  vis run <id>   [stopped]` and the completed count counts only what ended (`persistent-quit-native`).
58. **`R` on a failed persistent task starts nothing** (`handler.ts` looks the task up in `taskGraph.tasks` and `initialTasks`, a persistent task is in neither): the row is set to running with no process, the run is marked done again at once (title `Completed`, done footer), and it stays so
    until `r`. The status counts do not include it as running (`persistent-crash-native`, `persistent-retry-auto-exit-native`: with `tui.autoExit` the countdown opens).
59. **A persistent task's "killed" is the runner's signal flag**, so a server that traps SIGTERM and exits non-zero is a failure; a close with a non-zero code, a signal's `128 + n` too, stops every other server (SIGKILL after 5 s); and the exit status is read after the kills, so
    `q q` with such a server gives 1 although the summary printed `Successfully ran` (source: `persistent-tasks.ts`, `core/runner.rs`).
60. **The empty summary**: a persistent run writes `.vis/last-summary.json` with no task (before the servers start and again at each `r`) and no failure log, whatever failed.
61. **A service dock's states and sizes** (section 3.4): the pill hides the service when it is up and the dock is not focused; a failed boot skips the dependents and leaves them skipped after `R` brings the service up; a service that dies after ready turns the dock red but is no failed task (exit 0).
62. **Node's cleanup of a persistent run leaks a forked child** that outlives its leader (the escalation timer is dropped when the runner returns, no group is signalled); native sweeps the group.
63. **A source-mapped frame's location is mangled** (`failure-render.ts`: `resolve(dirname(generatedPath), original.source)` where the map library hands back a `file:` URL): the block prints `packages/core/dist/file:/<absolute path>/compile.ts:9:1` for a frame that resolved through a source map, and the code frame is right
    (`failure-block-native`, step `next-failure`). Native shows what Node's function prints.
64. **The upgrade check's timeout covers the request and not the body** (`upgrade-check.ts` cleared it before `response.json()`): a registry that sends the headers and stalls holds the caller. Fixed in this slice (one `AbortSignal.timeout` for both).
65. **A state file that holds `null` (or no `perTip`) threw inside `afterCommand`**, in `tips.ts`, `sponsor.ts` and `mcp-promote.ts`. Fixed in this slice (such a file is no state).
66. **Tips come after about one in three successful runs** once the 5-minute pause is over (`upgrade-check` 5 %, `affected-command` 20 %, `graph-command` 10 % for a `run`; the chance of none is 0.95 x 0.8 x 0.9 = 68 %), so a person at a terminal sees one every few runs, and the step after a run is Node's work every time.
67. **A closing terminal holds a process in the kernel's exiting state until its output is read** (macOS; seen with the native binary, and Node blocks in `write` instead): anything that waits for a process on a pty has to keep reading the master (the harness' `Session.reap` did not).
68. **A failed task that the table does not list is counted and named nowhere** (slice 12, `edges-same-failed-native`, `edges-selector-failed-native`, `confirm-quit`): with `vis run test` and a failing `build` the exit summary says `1 task failed:` over an empty list, prints no line and no output for the task, and the status is 1.
69. **The footer's running count can be wrong after a skip** (`edges-caret-failed-held-native`, `core-fails`): the store's `running` is the started tasks minus the results it received, clamped at 0, and the result of a skipped task is one of them, so `◷ 1` is shown while two tasks run (and none while one does).
70. **The selection after a failure that is not listed** (source, `task-store.ts`: not captured): a failure the table does not list does not move the selection unless a listed row has failed, and then it moves it back to the first listed failed row, wherever the person had put it. The native store does the same (unit test `a_task_the_table_does_not_list_is_counted_and_never_shown_or_selected`).
71. **A passing retry ends the run as a success although its dependents never ran**: after `R` on the failed dependency passes, `vis run` exits 0 and prints `Successfully ran`, with the tasks that were skipped still skipped, and `.vis/last-summary.json` (which a retry does not rewrite) still says one failed and two skipped (`edges-chain-retry-quit-native`).

## 13. Binary and dependency implications

- Already linked: `ratatui` 0.30 + crossterm (the spike), `task-runner-core` with `portable-pty` 0.9 (ConPTY on Windows),
  `nix` on unix there, `libc`.
- To add: nothing: no terminal-state crate is needed (6.3). `ratatui`'s default features are off in the manifest;
  keep them off (the view needs the crossterm backend, `Block`, `Paragraph`, `Clear`, `Scrollbar`, the buffer).
- Size: the spike's measurements apply (ratatui is already counted). Slice 1 measured +116 KB on macOS arm64 (see "Slice 1: what landed"), slice 4 +49 KB, slice 5 +33 KB.
- Windows: ConPTY exists in the core; the `?2026`, colour-query and key-decoding behaviour on Windows Terminal and `conhost` is
  unverified; keep the hand-over there until a Windows capture exists.
- musl: no new C dependency is expected.
- Test tooling: Python 3 and `pyte` (dev only, a venv; nothing is added to any package manifest).
