# `vis run` live view: pty capture harness

Reference captures of Node's alternate-screen `vis run` view, and a harness that replays the same scripted sessions
against any binary. The design that rests on them is `native/cli/docs/run-tui-rebuild.md`.

## Set up

```sh
cd packages/tooling/vis/native/cli/tests/run_tui
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
```

Node's side needs a built package (the `build` script of `packages/tooling/vis`, after `pnpm build:native:debug` in
`task-runner` and in `vis` once). The default command under test is `node packages/tooling/vis/dist/bin.js`.

On Linux the `env` wrapper needs `VIS_VERSION` only, and the first `npm` on `PATH` must be npm itself: the script a version manager puts
there is a wrapper the native binary cannot read, so it declines every run (`an npm script-shell setting the binary cannot rule out`).
Build the package with a Node inside its `engines` range (24 builds it; 26 does not), after `@visulima/tui`, `@visulima/secret-scanner` and
the addons of `task-runner` and `vis`. A scenario with a process id in its text (`service-dock*`) differs between machines and is not a
difference of the view. See "Linux (x86_64)" in the design doc for what was measured.

## Use

```sh
.venv/bin/python harness.py list                                  # scenarios and their sizes
.venv/bin/python harness.py capture --scenario navigation --out out/new           # run Node, write captures
.venv/bin/python harness.py replay  --scenario cached-view --out out/new \
    --vis env VIS_PARITY_DECLINE=1 /abs/path/to/vis \
    --pre-vis node /abs/path/to/packages/tooling/vis/dist/bin.js     # any binary; Node fills the cache
.venv/bin/python harness.py compare out/new --level screen       # against captures/
.venv/bin/python harness.py compare out/new --level style --step cached   # only the named steps
.venv/bin/python harness.py compare out/new --reference out/other               # against another directory of captures, not captures/
.venv/bin/python harness.py show captures/failing-task/120x40.json --step 2   # print a decoded screen
.venv/bin/python harness.py show captures/cached-view/80x24.json --styles      # and the style runs of every row
```

`capture` and `replay` are the same function; the name only says what you mean. A scenario that misses a wait is not
written, and the command exits 1 (so a good reference is never replaced by a broken run). `--size` and `--scenario` repeat.
`--vis` takes the whole command; the child starts in the scenario's workspace, so a relative path to the binary is made absolute
first, and a variable for the binary goes through `env` (the harness builds a fixed environment for the child). A native
binary hands a run it cannot answer to Node, and then a replay would compare Node with Node: pass `VIS_PARITY_DECLINE=1`
(the binary then exits 70 instead). Since slice 6 **every replay against the native binary needs the environment of a run that executes tasks** (`VIS_VERSION=<any version>` and, on macOS, `__CF_USER_TEXT_ENCODING=0x<uid in hex>:0x0:0x0`, through the `env` wrapper, see below):
a view of cache hits can run its tasks at its first `r`, so the plan checks that they can start before anything is written, and a harness environment without them is declined (`VIS_PARITY_DECLINE` exit 70). `--keep-missed` writes the capture of a run
that missed a wait (only with `--out`) so that its raw stream and screens can be looked at.
A native binary also declines the runs that fill the cache before a scenario (`pre`: they
run with `VIS_CLI_TEST` set, which sends a run off a terminal to Node), so `--pre-vis` names the command for those (Node's, which
writes the entries the native run then hits); it defaults to `--vis`. `--verbose` prints the screen of a step whose `wait` did not match (a MISS, so a scenario that drifted is loud).

## Notices after a run (`--notices`)

Every capture was made with `VIS_CLI_TEST` set, which silences the four notices Node prints after a command (an upgrade notice, a tip,
the sponsor line, an MCP promo). The native binary prints them itself (`docs/run-tui-rebuild.md`, slice 9) and hands the step to Node's
internal entry only for a state file or config it does not reproduce. A person does not have the variable, so `replay` and `capture` take `--notices`:

- `off` (default): as before.
- `quiet`: no `VIS_CLI_TEST`; `$HOME/.vis/state` is seeded so that nothing is due (tips in a cooldown that ends in the year 2096, the sponsor
  line, the promo and the upgrade check shown a moment ago). Neither binary prints anything after the summary, and the native one starts no process.
- `all`: no `VIS_CLI_TEST`; the upgrade notice (a cache that names 99.0.0, queried a moment ago, so the network is never asked), the sponsor line
  and the MCP promo (a `~/.claude` that has no vis-mcp entry) are all due, the tip is still in its cooldown (it is random). Node prints three
  notices after the summary and so must the binary, byte for byte. Give the native command the version Node reports
  (`VIS_VERSION=$(node -p "require('./package.json').version")` in the `env` wrapper, since the notice names it).

The route that answers a terminal run natively still asks for `VIS_CLI_TEST`, which would silence the step: the native command therefore takes
`VIS_CLI_TEST=1 VIS_PARITY_NOTICES=1` in its `env` wrapper (the second makes the step ignore the first), and a capture of Node with `--notices` set
is the reference: `capture --notices all --out out/node-all`, then `replay --notices all --out out/native-all --vis env VIS_CLI_TEST=1
VIS_PARITY_NOTICES=1 VIS_VERSION=... VIS_PARITY_DECLINE=1 /abs/path/vis`, then `compare out/native-all --reference out/node-all`.

The runs that fill the cache before a scenario keep `VIS_CLI_TEST` in every mode (they are not on a terminal and print no notice).

`Session.reap()` never blocks: a process that has closed its terminal does not leave the kernel until what it wrote has been read from the
master (macOS holds a closing tty until its output queue is drained, for any program, Node too), so a blocking `waitpid` with nobody reading
waits for ever. The master is read while the child is waited for, up to 20 s.

## How it works

- Python's stdlib `pty` forks the command in a fresh pseudo-terminal of the scenario's size (`TIOCSWINSZ` for a resize
  step). The output is read with `select`, fed to a terminal emulator, and kept raw.
- The emulator is [`pyte`](https://github.com/selectel/pyte). It is pure Python, one small dependency, has per-cell
  attributes and `resize`, and drives from a plain byte loop, which suits a harness with no async runtime. It does not
  know the alternate screen or synchronised output, so `Emulator` adds both: a second screen switched on
  `?1049/?1047/?47`, and frames between `?2026h` and `?2026l` held back until the block ends (Node paints every frame
  that way, and without this a snapshot can catch half a frame). It answers `CSI 6n` and `CSI c` only; the colour
  queries Node sends (OSC 10/11/12/4) go unanswered and Node carries on.
- A scenario is a list of steps (`scenarios/*.json`, generated by `scenarios/generate.py`, which is the source). A step
  can `send` keys (`<Down> <Tab> <Esc> <Enter> <PgUp> <PgDn> <Home> <End> <BS> <C-c> <C-d> <C-u> <C-k> <C-q> <C-j> <S-Tab> <F5> <Ins>
  <M-j> <M-q> <M-a> <AppUp> <AppDown> <Space> <lt>`; each key is written alone with a settle, because Node's input layer delivers
  bytes of one read as one input), `send_together` the same tokens in one write (one read: the way to reach what a paste does),
  `resize` (and `resize_burst`: a list of sizes applied one after the other with no wait between them, a window being dragged), `signal`,
  `release` gates, `sleep`, and `wait` (a regex on the screen) or `wait_not`, then waits for the output to go quiet and
  snapshots the screen.
- The scenarios named `<name>-cached` are twins of the ones that run tasks (`navigation`, `filter`, `help`,
  `terminal-too-small`) on the `cached-view` fixture, so that a native binary can be replayed against them; `*-sizes` ones probe the
  sizes where a layout rule changes. A native binary answers a size it draws exactly and hands the others to Node (the replay then exits 70:
  `compare` says `MISSING (actual)` for it). To hold the native view to slice 2: `replay` the `-cached` and `-cached-sizes` scenarios
  with `--vis env VIS_PARITY_DECLINE=1 <binary> --pre-vis node <dist/bin.js>` and `compare` at the three levels.
- `<name>-native` scenarios (slice 3: `success-stays-open-native`, `failing-task-native`, `ctrl-c-key-native`, `ctrl-c-signal-native`,
  `auto-exit-native`, `auto-exit-failed-stays-native`, `quiet-on-success-native`) are twins of the ones that run tasks, on the `cached-view`
  fixture (independent projects, a literal config, no `--no-preflight`) so that a native binary can execute the tasks; they leave out the steps
  that open the output panel. A replay of a run that **executes tasks** needs two variables the harness' fixed environment lacks, through the
  `env` wrapper: `VIS_VERSION` (any version: the task environment passes it on) and, on macOS, `__CF_USER_TEXT_ENCODING=0x<uid in hex>:0x0:0x0`:
  `--vis env VIS_PARITY_DECLINE=1 VIS_VERSION=0.0.0 __CF_USER_TEXT_ENCODING=0x1F5:0x0:0x0 /abs/path/to/vis --pre-vis node /abs/path/to/dist/bin.js`.
  `ctrl-c-signal-native` differs from its capture at `envelope` by `tail_before_leave` only (finding 17: Node erases rows the native view does not).
- Slice 4's twins hold the output panel: `navigation-native`, `streaming-resize-native` (without its resize steps), `failing-task-output-native`,
  `output-keys-native`, `dialogs-output-native`, `waiting-output-native`, `streaming-widths-native` (runs that execute tasks, so the replay needs
  the two variables above) and `output-cached`, `split-width-cached` (cached runs). The split view is side by side from 100 columns, so they are
  captured from 100x30 up; below that the stacked layout is slice 5's (its own twins, below).
  `corpus/*.mjs.in` are the generators of the fixtures the Rust unit tests hold the native layout to (`tests/fixtures/output_wrap_corpus.json`
  and the width table of `src/run/live/nodewidth.rs`): copy one into `packages/tooling/vis` as `x.mjs` (they import the
  renderer packages from there), run `node x.mjs <output file>`, and keep the result.
- Slice 5's twins hold the stacked layout (below 100 columns), a list that scrolls and the terminal resized with things open: `stacked-navigation-native`
  (80x24, 80x20, 99x30, 70x24), `stacked-streaming-native` (80x24, 99x30, 70x24), `stacked-cached` (80x24, 80x20, 99x24, 85x30; from 80 columns, where the
  header's two column titles do not depend on the digits of the duration), `resize-streaming-native` (`streaming-resize` with its resize steps, 120x40 and 80x24),
  `resize-dialogs-native` (the panel, the help popup, the quit dialog, the filter bar and the fullscreen panel resized, below the minimum and back, and a burst of
  resizes) and `terminal-too-small-native`. Their waits are looser than the 120x40 twins' (at 60x20 the panel may show a few rows only), and the ones that run
  tasks end with the tasks still going: a finished run's title carries its duration, whose width decides how a title below 82 columns wraps, and that differs between
  two runs (the known limit above). **Since slice 10 they compare exactly, without `--mask-bar`** (the flag, which leaves the scrollbar's glyphs and the styles of the rows that hold one out, is kept for other uses).
- Slice 6's twins hold the input mode, the rerun and the retry: `stdin-interactive-native`, `stdin-modes-native`, `stdin-ctrl-c-native`, `rerun-retry-native`, `retry-view-native`, `rerun-state-native`, `cached-rerun-native`, `rerun-twice-native`,
  `rerun-cache-native`, `rerun-files-native`. Their tasks use two more ops of `workspace/tasks/run.mjs.in`: `raw` (the terminal in raw mode with no echo, every chunk it is handed written back as JSON, until one holds `until`) and `pid` (the task's pid is written
  down, so the harness can say which processes survive the scenario). A scenario with `track_files` has the harness record after every step what the run left in `.vis/` (the summary: its stats and each task's cache status, `cacheable` and exit code; the failure logs;
  `rev`, how often each file was rewritten; the number of cache entries) and, at the end, the surviving task processes; `compare` holds them equal like the screens, so "a retry does not rewrite the summary" and "no process is left" are compared with Node, not claimed.
  A step can also `close` a gate again (a task that waits for it blocks, so the state right after a rerun can be looked at), `write` files into the workspace (`[{"path": ..., "text": ...}]`) and run `vis` outside the terminal while the view is open (`pre`: it fills the cache).
  Keys added for the mode: `<C-a>` `<C-h>` `<C-bslash>` `<C-rb>` `<C-sp>` `<M-Enter>` `<M-Esc>` `<C-Up>` `<F1>`.
- Slice 10's twins hold what the table of accepted differences listed (`docs/run-tui-rebuild.md`, "Slice 10"). `rerun-outputs-native`, `rerun-outputs-corrupt-native`, `rerun-outputs-refused-native` and `rerun-outputs-locked-native` start on hits whose entries hold no outputs,
  change one project while the view is open and fill its entry with `dist` (the `emit` op of `run.mjs.in` writes a file into the project only once the gate file `.gates/emit` exists, whatever `OPEN_ALL` says), and press `r`. New step fields: `symlinks` (`{path, target, move}`: the path becomes a link, with the old tree moved to the target
  when `move` is set), `corrupt_archives` (every stored archive is replaced by bytes that are none) and `block_locks` (the directory of the restore locks is a file). `track_paths` (with `track_files`) records the text of every file under the named paths (relative to the workspace, `..` allowed), so that a step that restores, refuses or leaves files is told from one that does not.
  `help-short-cached`, `help-scroll-resize-cached` and `help-short-start-cached` hold rows 5 and 7: the help popup resized into a terminal of 13 rows and fewer, scrolled to its end and then enlarged, and a view that starts in such a terminal.
  `task-env-native` and `task-env-shell-native` hold what the environment of a task on a pty is (the `dumpenv` op writes it to `.env-dump/`, `track_paths` compares it); `task-output-controls-native` holds what the panel and the exit summary make of tabs, control characters and C1 controls. `corpus/output-sanitize.mjs.in` is the generator of `tests/fixtures/output_sanitize_corpus.json`: the rows Node's `Text` draws for such text, which the unit test of `src/run/live/rich.rs` holds the native text layer to.
  **A notice that holds the workspace's path wraps by its length** (`rerun-outputs-refused-native`, `rerun-outputs-locked-native`: the panel and the terminal wrap the line, and `<WORKSPACE_PARENT>` is put in after): the committed captures were made with the workspace parent at `/mnt/fast/tmp/run-tui-XXXXXXXX` (29 characters), and `RUN_TUI_DIR` names the directory the harness makes it in, so a replay elsewhere can use one of the same length.
- Slice 12's twins hold runs whose tasks wait for each other (`edges-<shape>-native`, generated by the "Slice 12" section of `scenarios/generate.py`): `chain`, `diamond` and `caret` (`^build` over projects that depend on each other),
  `same` (`test` waits for `build` of its project), `other` (`build` waits for `codegen`), `selector` (every build waits for the lint of one project), `missing` (a `dependsOn` on a target no project has), `depth` (projects that depend on each
  other and no task that waits), `peer` (peer dependencies only) and `unreached` (a `dependsOn` on a target the run does not name). Each shape has `-native` (every task runs, wave by wave), `-failed-native` (a task fails: what waits for it is
  skipped), `-cached-native`, `-changed-<project>-native` (the cache was filled, then one project changed: hits and misses side by side) and `-keys-native`; the chain also has `-quit`, `-ctrl-c`, `-sigint`, `-retry` (`R` on the failed task, then `r`),
  `-rerun-failing` and `-failed-keys` (the keys on rows of tasks that never started). The plans of these scenarios start with `mark` (a file `.marks/<id>.start` that says the task started, and which task it waited for was not over: none should say so) and
  end with `done` (`.marks/<id>.done`); `track_paths: [".marks"]` compares which tasks were spawned, so "never spawned" and "not before its dependency" are compared with Node and not assumed. Scenario options: `deps` and `peer_deps` (the `dependencies`
  and `peerDependencies` of each project, replacing the fixture's `app -> core, utils`), `scripts` (another target in every project), `after_pre` (files written once the cache is filled, so that the tasks of one project miss) and `track_keys` (whether each
  hash of the first run's summary names an entry the next run, by Node, stored: the keys of the run under test are Node's, the hashes of the tasks it waits for folded in). A task that is not of the target the run names is counted and not listed
  (`same`: `vis run test` lists four rows and counts eight tasks), which the waits of these scenarios know (`release_steps` waits for the footer's count where a wave has no row).
- `corpus/follow-probe.tsx.in` runs Node's own app for real (a `render` into a fake terminal) and updates its store between frames, to see where the panel follows output to and, with the scroll view's source traced, why (instructions at its top).
- `corpus/app-probe.tsx.in` and `corpus/app-frames.mjs.in` build the frames of `tests/fixtures/app_frames_corpus.json` from Node's own app without a terminal (the
  instructions are at the top of the generator); `corpus/flex.mjs.in` makes `tests/fixtures/flex_corpus.json`, trees laid out by the layout engine itself.
- A scenario can set `independent` (the fixture's `app` project then depends on no other project, which the native `run` needs
  to answer a run of hits) and `static_config` (a literal `vis.config.mjs` the native reader takes as data).
- Tasks are fake: `workspace/tasks/run.mjs.in` (every template file ends in `.in`, which the copy strips) waits on `.gates/<name>` files that a step creates (`release`), so what is
  on screen never depends on how fast a machine is. `pre` runs happen outside a terminal and fill the cache.

## Determinism and normalising

The environment is fixed: `TZ=UTC`, `LANG=LC_ALL=en_US.UTF-8`, `TERM=xterm-256color`, `COLORTERM=truecolor`, a temp
`HOME` and `XDG_*`, and `VIS_CLI_TEST=1` with `VIS_NO_UPDATE_CHECK`, `VIS_NO_SPONSOR` and `VIS_NO_MCP_PROMOTE`, which
remove tips, the sponsor line, the upgrade notice and the MCP promo. `CI` and `NO_COLOR` are not set.

Stored rows are normalised:

- a duration (`66 ms`, `1 s 304 ms`) becomes `<D>`, padded to the original length so the columns stay put;
- a braille spinner glyph becomes one fixed glyph;
- the temp workspace's parent path becomes `<WORKSPACE_PARENT>` (none survives in the committed files; checked).

Node pads and fills around a duration by its real length, so one row can differ by a cell between two runs. `compare`
therefore drops only the run of space, `─` and `━` that touches a `<D>` (and the `)` of a parenthesised one with the
padding after it), still checks that a row ending in a border ends in the last column, and compares the style runs that
end before the first `<D>` exactly and the rest by order. A duration wrapped across two rows of a narrow panel
(`(281` / `ms)`) is normalised too. **Known limit:** how a title wraps depends on the width of the duration text, which differs from run to run, and the `<D>` rule
cannot hide a row that appears or disappears. Scenarios therefore look at narrow split views while the run is still going (no
duration in the title); a done-state split view or an 80-column done title can differ by a row in a rare run (an
11-character duration against a 10-character one). Rerun the scenario before suspecting the binary. Example: at 80 columns the title row wraps onto a second line when the run duration needs 11 characters
(`42 s 821 ms`) and not at 10 (`43 s 63 ms`), so a long scenario can differ in the rows below the title.

## What can be compared

| level      | compares                                                                                                                                                                                                                                              | use it for                                                                         |
| ---------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| `envelope` | exact bytes of the head (title, alternate-screen enter, cursor, the colour queries, up to the start of the first synchronised frame), the end before leaving the alternate screen, and a hash of what is written after leaving (durations normalised) | the escape-sequence contract: title, `?1049h/l`, cursor, `?2026`, the exit summary |
| `screen`   | the decoded text of every row after every step, the scrollback, which screen is active, the exit status, the title, the queries, the cursor's visibility, and that every step's wait matched                                                          | layout, text, truncation, navigation, dialogs                                      |
| `style`    | `screen` plus the colour and attributes (bold, inverse, dim) of every cell run                                                                                                                                                                        | colours, bold, inverse, borders                                                    |

Raw bytes in between are not comparable and not compared: each frame is a full rewrite, a spinner changes every 100 ms,
and two renderers reach the same screen by different writes. Do not diff `*.raw.gz` between renderers; it is kept so a
failing `screen` diff can be traced to the bytes (each line is `<seconds since spawn><TAB><escaped chunk>`).

## Files

- `captures/<scenario>/<size>.json`: decoded screens per step (rows delta-encoded against the previous step, styles as
  `col:len:index` runs into a per-file palette), exit status, the title, and the terminal queries seen.
- `captures/<scenario>/<size>.raw.gz`: the raw stream.
- `workspace/`: the template copied to a scratch directory for every run (a pnpm workspace of four fake projects).
