#!/usr/bin/env python3
"""Pty capture harness for the `vis run` live view.

Runs `vis run ...` in a scratch workspace behind a pseudo-terminal of a fixed size, plays a scripted list of
steps (keys, resizes, signals, gate releases), and after every step records the bytes the program wrote and
the screen they decode to (a `pyte` terminal emulator). The same scenarios replay against any command, so a
native live view can be compared with the Node reference captures kept in `captures/`.

    harness.py list
    harness.py capture [--scenario NAME ...] [--size WxH ...]      # Node reference -> captures/
    harness.py replay  --out DIR [--vis CMD ...] [...]             # any binary -> DIR
    harness.py compare DIR [--level screen|style|envelope]         # DIR against captures/

Needs `pyte` (see README.md); everything else is the standard library.
"""

from __future__ import annotations

import argparse
import copy
import fcntl
import gzip
import hashlib
import json
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

try:
    import pyte
except ImportError:  # pragma: no cover - message for a missing dev dependency
    sys.exit("pyte is not installed: python3 -m venv .venv && .venv/bin/pip install -r requirements.txt")

HERE = Path(__file__).resolve().parent
VIS_PACKAGE = HERE.parents[3]
DEFAULT_VIS = ["node", str(VIS_PACKAGE / "dist" / "bin.js")]
CAPTURES = HERE / "captures"
SCENARIOS = HERE / "scenarios"
DEFAULT_SIZES = ["80x24", "120x40", "60x20"]
FORMAT = 1

KEYS = {
    "Up": "\x1b[A", "Down": "\x1b[B", "Right": "\x1b[C", "Left": "\x1b[D", "Home": "\x1b[H", "End": "\x1b[F",
    "PgUp": "\x1b[5~", "PgDn": "\x1b[6~", "Del": "\x1b[3~", "Tab": "\t", "Esc": "\x1b", "Enter": "\r",
    "BS": "\x7f", "Space": " ", "lt": "<", "C-c": "\x03", "C-d": "\x04", "C-u": "\x15", "C-z": "\x1a",
    "C-k": "\x0b", "C-q": "\x11", "C-j": "\n", "S-Tab": "\x1b[Z", "F5": "\x1b[15~", "Ins": "\x1b[2~", "M-j": "\x1bj",
    "M-q": "\x1bq", "M-a": "\x1ba", "AppDown": "\x1bOB", "AppUp": "\x1bOA",
    # keys the interactive mode forwards (or drops): Ctrl and a letter, the control bytes that are no letter, Alt and Enter
    "C-a": "\x01", "C-h": "\x08", "C-bslash": "\x1c", "C-rb": "\x1d", "C-sp": "\x00", "M-Enter": "\x1b\r", "M-Esc": "\x1b\x1b",
    "C-Up": "\x1b[1;5A", "F1": "\x1bOP",
}


def parse_keys_together(text: str) -> bytes:
    """The keys of `parse_keys` as one write: the bytes reach the program in one read (`send_together` of a step)."""
    return b"".join(parse_keys(text))


def parse_keys(text: str) -> list[bytes]:
    """`"j<Down><Esc>"` -> one byte string per key. Each is written on its own, because Node's input parser takes the
    bytes of one read as a single chunk (`jj` arrives as the text "jj", not as two presses of j)."""
    keys = []
    for token in re.findall(r"<[A-Za-z0-9-]+>|.", text):
        if token.startswith("<") and len(token) > 2 and token[1:-1] in KEYS:
            keys.append(KEYS[token[1:-1]].encode())
        else:
            keys.append(token.encode())
    return keys


# --------------------------------------------------------------------------------------------- emulator


ALT_SWITCH = re.compile(rb"\x1b\[\?(1049|1047|47)([hl])")
SYNC_MARK = re.compile(rb"\x1b\[\?2026([hl])")
INCOMPLETE_ESCAPE = re.compile(rb"\x1b(?:\[[0-9;:?<=>]*)?$")


SGR = re.compile(rb"\x1b\[([0-9;]*)m")


def fold_faint(data: bytes) -> bytes:
    """pyte has no faint attribute (SGR 2), and Node dims every key label and secondary column with it.

    Faint is carried on pyte's blink attribute instead, which Node never uses, and reported as `dim`: `2` becomes `5`,
    and `22` (which ends bold and faint) also gets `25`. `38;5;8` .. `38;5;15` (and the `48` forms) become the bright
    colours `90` .. `97` (`100` .. `107`), so that a palette entry and a true colour stay different in a capture.
    """

    def swap(match: re.Match) -> bytes:
        params = match.group(1).split(b";")
        out, index = [], 0
        while index < len(params):
            param = params[index]
            if param in (b"38", b"48"):  # a colour: `;5;n` or `;2;r;g;b` follows, whose numbers are not attributes
                indexed = index + 1 < len(params) and params[index + 1] == b"5"
                span = 3 if indexed else 5
                chunk = params[index : index + span]
                if indexed and len(chunk) == 3 and chunk[2].isdigit() and 8 <= int(chunk[2]) <= 15:
                    # Palette entries 8 to 15 as the bright colours: pyte maps `38;5;8` to the hex of a true colour, so
                    # the two could not be told apart in a capture.
                    chunk = [str((90 if param == b"38" else 100) + int(chunk[2]) - 8).encode()]
                out.extend(chunk)
                index += span
                continue
            if param == b"2":
                out.append(b"5")
            elif param == b"22":
                out.extend((b"22", b"25"))
            else:
                out.append(param)
            index += 1
        return b"\x1b[" + b";".join(out) + b"m"

    return SGR.sub(swap, data)


class Emulator:
    """pyte plus the alternate screen, which pyte ignores: two screens, switched on `?1049`/`?1047`/`?47`."""

    def __init__(self, cols: int, rows: int):
        self.cols, self.rows = cols, rows
        self.main = pyte.HistoryScreen(cols, rows, history=5000, ratio=0.5)
        self.alt = pyte.Screen(cols, rows)
        self.main_stream = pyte.ByteStream(self.main)
        self.alt_stream = pyte.ByteStream(self.alt)
        self.in_alt = False
        self.alt_entered = 0
        self.held = b""
        self.syncing = False
        self.frame = b""
        self.queries: list[str] = []
        self.title: str | None = None
        self.title_writes = 0

    @property
    def screen(self):
        return self.alt if self.in_alt else self.main

    def feed(self, data: bytes) -> bytes:
        """Feed output; returns replies a real terminal would send for the queries in it.

        Output inside a synchronised-output block (`?2026h` .. `?2026l`) is held back until the block ends, as a real
        terminal does not paint it before. Without this a snapshot can catch a half-painted frame.
        """
        data = self.held + data
        self.held = b""
        position = 0
        reply = b""
        for match in SYNC_MARK.finditer(data):
            segment = data[position : match.start()]
            if self.syncing:
                self.frame += segment
            else:
                reply += self._feed_chunk(segment)
            if match.group(1) == b"h":
                self.syncing = True
            else:
                self.syncing = False
                reply += self._feed_chunk(self.frame)
                self.frame = b""
            position = match.end()
        rest = data[position:]
        tail = INCOMPLETE_ESCAPE.search(rest)
        if tail:  # an escape sequence cut by the end of the read: wait for the rest of it
            self.held = tail.group(0)
            rest = rest[: tail.start()]
        if self.syncing:
            self.frame += rest
        else:
            reply += self._feed_chunk(rest)
        return reply

    def _feed_chunk(self, data: bytes) -> bytes:
        reply = b""
        position = 0
        for match in ALT_SWITCH.finditer(data):
            reply += self._feed_plain(data[position : match.start()])
            self.in_alt = match.group(2) == b"h"
            if self.in_alt:
                self.alt_entered += 1
                self.alt.reset()
            position = match.end()
        reply += self._feed_plain(data[position:])
        return reply

    def _feed_plain(self, data: bytes) -> bytes:
        if not data:
            return b""
        reply = b""
        for query, answer in ((b"\x1b[6n", None), (b"\x1b[c", b"\x1b[?62;c"), (b"\x1b[0c", b"\x1b[?62;c"), (b"\x1b[>q", None), (b"\x1b[>0q", None), (b"\x1b[?u", None), (b"\x1b[5n", b"\x1b[0n")):
            if query in data:
                self.queries.append(query.decode("latin1").replace("\x1b", "ESC"))
                if query == b"\x1b[6n":
                    cursor = self.screen.cursor
                    answer = f"\x1b[{cursor.y + 1};{cursor.x + 1}R".encode()
                if answer:
                    reply += answer
        for match in re.finditer(rb"\x1b\](\d+(?:;\d+)?);\?(?:\x07|\x1b\\)", data):
            self.queries.append("OSC " + match.group(1).decode() + " ?")
        for match in re.finditer(rb"\x1b\]([012]);([^\x07\x1b]*)(?:\x07|\x1b\\)", data):
            self.title = match.group(2).decode("utf8", "replace")
            self.title_writes += 1
        (self.alt_stream if self.in_alt else self.main_stream).feed(fold_faint(data))
        return reply

    def resize(self, cols: int, rows: int) -> None:
        self.cols, self.rows = cols, rows
        self.main.resize(rows, cols)
        self.alt.resize(rows, cols)

    # -- snapshots -------------------------------------------------------------------------------

    def _row(self, line, columns: int):
        text, spans, run = [], [], None
        for column in range(columns):
            char = line[column]
            data = char.data if char.data else " "
            text.append(data if data != "" else " ")
            style = (char.fg, char.bg, char.bold, char.italics, char.underscore, char.strikethrough, char.reverse, char.blink)
            default = style == ("default", "default", False, False, False, False, False, False)
            if run and run[0] == style and run[1] + run[2] == column and not default:
                run[2] += 1
            elif not default:
                run = [style, column, 1]
                spans.append(run)
            else:
                run = None
        return "".join(text).rstrip(), [style_dict(s, c, n) for s, c, n in spans]

    def snapshot(self) -> dict:
        screen = self.screen
        rows, spans = [], []
        for index in range(screen.lines):
            text, row_spans = self._row(screen.buffer[index], screen.columns)
            rows.append(text)
            spans.append(row_spans)
        snap = {
            "screen": "alt" if self.in_alt else "main",
            "cursor": {"row": screen.cursor.y, "col": screen.cursor.x, "hidden": screen.cursor.hidden},
            "rows": rows,
            "spans": spans,
        }
        if not self.in_alt:
            snap["scrollback"] = [self._row(line, screen.columns)[0] for line in screen.history.top]
        return snap


def style_dict(style, column: int, length: int) -> dict:
    fg, bg, bold, italics, underscore, strike, reverse, blink = style
    out = {"col": column, "len": length}
    if fg != "default":
        out["fg"] = fg
    if bg != "default":
        out["bg"] = bg
    flags = [name for name, on in (("bold", bold), ("italic", italics), ("underline", underscore), ("strike", strike), ("inverse", reverse), ("dim", blink)) if on]
    if flags:
        out["attrs"] = flags
    return out


# ------------------------------------------------------------------------------------------ normalising

DURATION = re.compile(r"(?<![\w.])\d+(?:\.\d+)?\s?(?:ms|s|m|h)(?:\s\d+\s?(?:ms|s|m))*(?![\w])")
SPINNER = re.compile("[\u2800-\u28ff]")
PARTIAL_DURATION = re.compile(r"(?<=\()\d+(?:\.\d+)?(?= {2,}[\u2502\u2503])")
# The start of the time of a run that the exit summary wrapped in the middle (`Took 4 s 511` and `ms` on the next row).
PARTIAL_TOOK = re.compile(r"(?<=Took )\d+(?: (?:s|m|h)(?: \d+)?)?(?= *$)")
PARTIAL_TOOK_BYTES = re.compile(r"(?<=Took )\d+(?: (?:s|m|h)(?: \d+)?)?(?= ?\x1b\[22m)")


def normalise_line(line: str) -> str:
    """Durations become `<D>` and spinner frames `<S>`; the line keeps its length, so columns stay put."""
    line = SPINNER.sub("\u2837", line)

    # The time of a run that the exit summary wrapped in the middle ends the row with `Took 4 s 511`; the rest is on the next row.
    if "Took " in line:
        line = PARTIAL_TOOK.sub("<D>", line.rstrip(" "))

    def sub(match: re.Match) -> str:
        start, end = match.span()
        token = match.group(0)
        left = len(line[:start]) - len(line[:start].rstrip(" "))
        pad = len(token) - 3
        if pad <= 0:
            return "<D>"
        return (" " * pad + "<D>") if left >= 1 else ("<D>" + " " * pad)

    line = DURATION.sub(sub, line)
    # A title that wraps inside a narrow panel can cut a duration in two: `(281` at the end of one row, `ms)` on the next.
    return PARTIAL_DURATION.sub(lambda m: "<D>"[: len(m.group(0))].ljust(len(m.group(0))), line)


def normalise_rows(rows: list[str]) -> list[str]:
    return [normalise_line(row) for row in rows]


class Palette:
    """Style runs of a row as `col:len:index` words, `index` into a per-capture table of `{fg, bg, attrs}`."""

    def __init__(self):
        self.table: list[dict] = []

    def runs(self, spans: list[dict]) -> str:
        words = []
        for span in spans:
            style = {k: v for k, v in span.items() if k not in ("col", "len")}
            if style not in self.table:
                self.table.append(style)
            words.append(f"{span['col']}:{span['len']}:{self.table.index(style)}")
        return " ".join(words)


# --------------------------------------------------------------------------------------------- session


class Session:
    def __init__(self, argv: list[str], cwd: Path, env: dict[str, str], cols: int, rows: int, raw_sink: list):
        self.cols, self.rows = cols, rows
        self.emulator = Emulator(cols, rows)
        self.palette = Palette()
        self.raw_sink = raw_sink
        self.started = time.monotonic()
        self.exit_status: int | None = None
        self.exit_signal: int | None = None
        pid, fd = pty.fork()
        if pid == 0:  # child: the pty slave is stdin, stdout and stderr
            try:
                fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
                os.chdir(cwd)
                os.execvpe(argv[0], argv, env)
            except BaseException as error:  # noqa: BLE001
                os.write(2, f"exec failed: {error}\n".encode())
                os._exit(127)
        self.pid, self.fd = pid, fd
        self.step_bytes = b""
        self.alive = True
        self.last_output = time.monotonic()

    # -- io ----------------------------------------------------------------------------------------

    def pump(self, timeout: float) -> bool:
        """Read what is available (up to `timeout`). False once the child is gone and drained."""
        if not self.alive:
            return False
        ready, _, _ = select.select([self.fd], [], [], timeout)
        if not ready:
            return True
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            self.reap()
            return False
        self._absorb(data)
        return True

    def _absorb(self, data: bytes) -> None:
        """What the child wrote: kept raw, fed to the emulator, and answered where the emulator has an answer."""
        now = time.monotonic() - self.started
        self.raw_sink.append((round(now, 3), data))
        self.step_bytes += data
        self.last_output = time.monotonic()
        reply = self.emulator.feed(data)
        if reply:
            # A child that has stopped reading its input (it is leaving) must not hold the harness in a write that never
            # ends: an answer it will not read is dropped.
            _, writable, _ = select.select([], [self.fd], [], 0)
            if writable:
                os.write(self.fd, reply)

    def reap(self, patience: float = 20.0) -> None:
        """Collect the child. A process that has closed its terminal does not leave the kernel until what it wrote has been
        read from the master (macOS holds a closing tty until its output queue is drained, for any program), so a blocking
        `waitpid` here, with nobody reading, never returns: the child is waited for without blocking, and the master is read
        meanwhile (what it still holds belongs to the capture). `patience` bounds the wait; a child that is still there then
        is reported and left (it goes when the master is closed)."""
        if not self.alive:
            return
        self.alive = False
        deadline = time.monotonic() + patience
        while True:
            try:
                done, status = os.waitpid(self.pid, os.WNOHANG)
            except ChildProcessError:
                return
            if done:
                break
            if time.monotonic() >= deadline:
                print(f"harness: process {self.pid} did not leave the exiting state within {patience:.0f} s; leaving it", file=sys.stderr)
                return
            ready, _, _ = select.select([self.fd], [], [], 0.05)
            if ready:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    data = b""
                if data:
                    self._absorb(data)
        if os.WIFEXITED(status):
            self.exit_status = os.WEXITSTATUS(status)
        elif os.WIFSIGNALED(status):
            self.exit_signal = os.WTERMSIG(status)

    def send(self, data: bytes) -> None:
        if self.alive:
            os.write(self.fd, data)
            self.last_output = time.monotonic()  # quiet time is counted from the last write in either direction

    def resize(self, cols: int, rows: int) -> None:
        self.cols, self.rows = cols, rows
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self.emulator.resize(cols, rows)
        self.last_output = time.monotonic()
        try:
            os.killpg(self.pid, signal.SIGWINCH)  # the kernel signals the foreground group on its own; this is a no-op backstop
        except ProcessLookupError:
            pass

    def signal(self, name: str) -> None:
        try:
            os.killpg(self.pid, getattr(signal, "SIG" + name))
        except (ProcessLookupError, PermissionError):
            pass

    def screen_text(self) -> str:
        return "\n".join(self.emulator.snapshot()["rows"])

    def wait_for(self, pattern: str, timeout: float) -> bool:
        deadline = time.monotonic() + timeout
        regex = re.compile(pattern, re.M)
        while time.monotonic() < deadline:
            if regex.search(self.screen_text()):
                return True
            if not self.pump(0.05):
                return bool(regex.search(self.screen_text()))
        return False

    def wait_gone(self, pattern: str, timeout: float) -> bool:
        deadline = time.monotonic() + timeout
        regex = re.compile(pattern, re.M)
        while time.monotonic() < deadline:
            if not regex.search(self.screen_text()):
                return True
            self.pump(0.05)
        return False

    def wait_exit(self, timeout: float) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if not self.pump(0.05):
                return True
        return False

    def settle(self, quiet: float, cap: float) -> None:
        """Wait until the program has written nothing for `quiet` seconds, at most `cap` seconds."""
        deadline = time.monotonic() + cap
        while time.monotonic() < deadline and self.alive:
            if time.monotonic() - self.last_output >= quiet:
                return
            self.pump(0.02)

    def kill(self) -> None:
        if self.alive:
            try:
                os.killpg(self.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):  # a group whose leader is already on its way out is refused
                pass
            self.reap()
        try:
            os.close(self.fd)
        except OSError:
            pass


# ----------------------------------------------------------------------------------------- scenarios


def load_scenarios(names: list[str] | None) -> list[dict]:
    found = []
    for path in sorted(SCENARIOS.glob("*.json")):
        scenario = json.loads(path.read_text())
        scenario.setdefault("name", path.stem)
        if not names or scenario["name"] in names:
            found.append(scenario)
    missing = set(names or []) - {s["name"] for s in found}
    if missing:
        sys.exit(f"unknown scenario(s): {', '.join(sorted(missing))}")
    return found


def parse_size(size: str) -> tuple[int, int]:
    cols, rows = size.split("x")
    return int(cols), int(rows)


# What follows a run on a terminal (`--notices`): Node prints an upgrade notice, a tip, the sponsor line and an MCP promo after
# the exit summary, and the native binary hands that step to Node (slice 8). `off` (the default, and what every capture was made
# with) sets `VIS_CLI_TEST`, which silences all four in both. `quiet` leaves the variable out and seeds the state those notices are
# rate-limited by so that none is due (the notices are random, or need the network, otherwise); `all` seeds it so that the
# upgrade notice, the sponsor line and the MCP promo are all due (a tip is random: it stays in its cooldown).
NOTICES = "off"
NOTICE_MODES = ("off", "quiet", "all")
# Far enough ahead that no clock of a test host reaches it.
LAST_GLOBAL_TIP = 4_000_000_000_000


def seed_notices(home: Path, mode: str) -> None:
    if mode == "off":
        return
    state = home / ".vis" / "state"
    state.mkdir(parents=True, exist_ok=True)
    now = int(time.time() * 1000)
    (state / "tips.json").write_text(json.dumps({"lastGlobal": LAST_GLOBAL_TIP, "perTip": {}}))
    if mode == "quiet":
        (state / "sponsor.json").write_text(json.dumps({"lastShown": now}))
        (state / "mcp-promote.json").write_text(json.dumps({"lastShown": now}))
        (state / "upgrade-check.json").write_text(json.dumps({"lastNoticeAt": now, "lastQueryAt": now, "latestVersion": "0.0.0"}))
    else:
        # An AI CLI that is installed and has no vis-mcp entry, a cache that names a newer version (queried a moment ago, so
        # nothing asks the registry), and no record of the sponsor line.
        (home / ".claude").mkdir(exist_ok=True)
        (state / "upgrade-check.json").write_text(json.dumps({"lastNoticeAt": 0, "lastQueryAt": now, "latestVersion": "99.0.0"}))


def child_env(home: Path, extra: dict[str, str], notices: str = "off") -> dict[str, str]:
    keep = {key: os.environ[key] for key in ("PATH", "TMPDIR") if key in os.environ}
    env = {
        **keep,
        "HOME": str(home),
        "XDG_STATE_HOME": str(home / "state"),
        "XDG_CACHE_HOME": str(home / "cache"),
        "XDG_CONFIG_HOME": str(home / "config"),
        "TZ": "UTC",
        "LANG": "en_US.UTF-8",
        "LC_ALL": "en_US.UTF-8",
        "TERM": "xterm-256color",
        "COLORTERM": "truecolor",
        "npm_config_update_notifier": "false",
    }
    if notices == "off":
        # No tip, sponsor, MCP or upgrade notice: those are random or need the network (see README.md).
        env.update(VIS_CLI_TEST="1", VIS_NO_UPDATE_CHECK="1", VIS_NO_SPONSOR="1", VIS_NO_MCP_PROMOTE="1")
    env.update(extra)
    return env


def prepare_workspace(root: Path, scenario: dict) -> Path:
    workspace = root / "ws"
    shutil.copytree(HERE / "workspace", workspace)
    # The template's files carry a `.in` suffix so that the repository's own tooling (the pnpm workspace globs, linters,
    # dependency scanners) does not mistake the fixture for a project; the copy gets the real names.
    for template in sorted(workspace.rglob("*.in")):
        template.rename(template.with_suffix(""))
    (workspace / ".gates").mkdir()
    (workspace / ".scenario.json").write_text(json.dumps(scenario.get("config", {})))
    if scenario.get("installed"):  # what pnpm leaves behind, so the lockfile preflight passes without `--no-preflight`
        copy = workspace / "node_modules" / ".pnpm" / "lock.yaml"
        copy.parent.mkdir(parents=True)
        copy.write_bytes((workspace / "pnpm-lock.yaml").read_bytes())
    if scenario.get("independent"):  # no project depends on another: the native `run` answers a run of hits only then
        manifest = workspace / "packages" / "app" / "package.json"
        data = json.loads(manifest.read_text())
        data.pop("dependencies", None)
        manifest.write_text(json.dumps(data, indent=4) + "\n")
    if scenario.get("deps"):  # {project: [projects it depends on]}: every project's `dependencies` are set to exactly this (the fixture has app -> core, utils)
        for name in ("app", "core", "docs", "utils"):
            manifest = workspace / "packages" / name / "package.json"
            data = json.loads(manifest.read_text())
            data.pop("dependencies", None)
            if scenario["deps"].get(name):
                data["dependencies"] = {other: "workspace:*" for other in scenario["deps"][name]}
            manifest.write_text(json.dumps(data, indent=4) + "\n")
    for name, peers in scenario.get("peer_deps", {}).items():  # project edges that are peer dependencies only: they order nothing, and no `^target` follows them
        manifest = workspace / "packages" / name / "package.json"
        data = json.loads(manifest.read_text())
        data["peerDependencies"] = {other: "workspace:*" for other in peers}
        manifest.write_text(json.dumps(data, indent=4) + "\n")
    for script in scenario.get("scripts", []):  # another target in every project (`codegen`), played from `plans.json` like the others
        for name in ("app", "core", "docs", "utils"):
            manifest = workspace / "packages" / name / "package.json"
            data = json.loads(manifest.read_text())
            data.setdefault("scripts", {})[script] = f"node ../../tasks/run.mjs {name} {script}"
            manifest.write_text(json.dumps(data, indent=4) + "\n")
    if scenario.get("dev_scripts"):  # a `dev` script in every project, for the targets a config marks persistent
        for name in ("app", "core", "docs", "utils"):
            manifest = workspace / "packages" / name / "package.json"
            data = json.loads(manifest.read_text())
            data.setdefault("scripts", {})["dev"] = f"node ../../tasks/run.mjs {name} dev"
            manifest.write_text(json.dumps(data, indent=4) + "\n")
    for project, overlay in scenario.get("overlays", {}).items():  # a project's own targets (`project.json`): services and what depends on them
        (workspace / "packages" / project / "project.json").write_text(json.dumps({"name": project, **overlay}, indent=4) + "\n")
    for relative, text in scenario.get("files", {}).items():  # extra files of the workspace (a failure's source file and its source map)
        target = workspace / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    if "static_config" in scenario:  # a literal config, which the native `run` can read as data (the default one is computed)
        (workspace / "vis.config.mjs").write_text(scenario["static_config"])
    plans = json.loads((workspace / "tasks" / "plans.json").read_text())
    plans.update(scenario.get("plans", {}))
    (workspace / "tasks" / "plans.json").write_text(json.dumps(plans))
    subprocess.run(["git", "init", "-q"], cwd=workspace, check=True)
    subprocess.run(["git", "add", "-A"], cwd=workspace, check=True)
    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "fixture"], cwd=workspace, check=True)
    return workspace


class FileTracker:
    """What a run leaves in the workspace that a screen does not show: `.vis/last-summary.json` and `.vis/last-failures/*.json`, as
    a comparable summary of them (a scenario with `track_files`). A file is described by what it says about the run, not by the
    hashes, ids and times that differ between two runs; `rev` counts how often it was rewritten (a new run id, a new timestamp),
    so a step that rewrites a file is told from one that leaves it alone."""

    def __init__(self, workspace: Path, paths: list[str] | None = None, keys: bool = False):
        self.workspace = workspace
        self.paths = paths or []
        self.keys = keys
        self.first_hashes: dict[str, str] | None = None  # the hashes the first summary holds (`track_keys`)
        self.revs: dict[str, list[str]] = {}

    def _rev(self, name: str, identity: str) -> int:
        seen = self.revs.setdefault(name, [])
        if identity not in seen:
            seen.append(identity)
        return seen.index(identity)

    def snapshot(self) -> dict:
        files: dict = {}
        summary = self.workspace / ".vis" / "last-summary.json"
        if summary.exists():
            try:
                data = json.loads(summary.read_text())
                if self.keys and self.first_hashes is None:
                    self.first_hashes = {task["taskId"]: task.get("hash", "") for task in data.get("tasks", [])}
                files["last-summary.json"] = {
                    "rev": self._rev("summary", data.get("id", "")),
                    "stats": data.get("stats"),
                    "tasks": sorted(
                        (
                            {k: task.get(k) for k in ("taskId", "cacheStatus", "cacheable", "exitCode", "cacheSkipReason")}
                            for task in data.get("tasks", [])
                        ),
                        key=lambda task: task["taskId"],
                    ),
                    "hash_len": sorted({len(task.get("hash", "")) for task in data.get("tasks", [])}),
                }
                if self.keys:  # which fields each task's entry has, and the order the tasks are listed in (`track_keys`)
                    files["last-summary.json"]["fields"] = {task["taskId"]: sorted(task) for task in data.get("tasks", [])}
                    # Each task is listed after the tasks it waits for (tasks that start in the same millisecond are listed in an order that differs
                    # from one run to the next, in Node as well, so the whole order is not compared).
                    listed = [task["taskId"] for task in data.get("tasks", [])]
                    files["last-summary.json"]["after_dependencies"] = all(
                        all(listed.index(dependency) < listed.index(task["taskId"]) for dependency in task.get("dependencies", []) if dependency in listed)
                        for task in data.get("tasks", [])
                    )
            except ValueError:
                files["last-summary.json"] = "unreadable"
        failures = self.workspace / ".vis" / "last-failures"
        if failures.is_dir():
            for entry in sorted(failures.glob("*.json")):
                try:
                    data = json.loads(entry.read_text())
                except ValueError:
                    files[f"last-failures/{entry.name}"] = "unreadable"
                    continue
                files[f"last-failures/{entry.name}"] = {
                    "rev": self._rev(f"failure:{entry.name}", data.get("timestamp", "")),
                    **{k: data.get(k) for k in ("command", "cwd", "status", "taskId", "exitCode")},
                    "terminalOutput": normalise_bytes(str(data.get("terminalOutput", "")).encode()).decode("utf8", "replace"),
                }
        # The files of the paths a scenario names (`track_paths`, relative to the workspace): their text, so that a step that restores
        # or rewrites an output is told from one that leaves it alone.
        for name in self.paths:
            base = self.workspace / name
            found = sorted(base.rglob("*")) if base.is_dir() else [base]
            files[f"path:{name}"] = {
                str(entry.relative_to(self.workspace)): entry.read_text(errors="replace")
                for entry in found
                if entry.is_file() and not entry.is_symlink()
            }
        cache = self.workspace / "node_modules" / ".cache" / "vis"
        if self.keys:
            # Whether an entry is stored under the hash each task of the first run had (a later run by Node filled the cache): the keys of
            # the run under test are the keys Node makes, including the hashes of the tasks a task waits for that are folded into its own.
            files["keys_in_cache"] = {
                task_id: bool(hash_) and (cache / hash_).is_dir() for task_id, hash_ in sorted((self.first_hashes or {}).items())
            }
        files["cache_entries"] = len([entry for entry in cache.iterdir() if entry.is_dir() and not entry.name.startswith(".")]) if cache.is_dir() else 0
        return files


def survivors(workspace: Path) -> list[str]:
    """The tasks that wrote their process id (`pid` op of a plan) and whose process is still there."""
    found = []
    directory = workspace / ".pids"
    if not directory.is_dir():
        return found
    for entry in sorted(directory.iterdir()):
        for line in entry.read_text().split():
            try:
                os.kill(int(line), 0)
            except (ProcessLookupError, ValueError):
                continue
            except PermissionError:
                pass
            found.append(f"{entry.name}:{line}")
    return [text.split(":")[0] for text in found]


def run_pre(vis: list[str], workspace: Path, env: dict[str, str], pre: list[dict]) -> None:
    """Runs that happen before the scripted one, outside a terminal (so Node uses its plain output), e.g. to fill the cache."""
    gate = workspace / ".gates" / "OPEN_ALL"
    for entry in pre:
        gate.write_text("")
        result = subprocess.run([*vis, *entry["argv"]], cwd=workspace, env={**env, "CI": "1"}, capture_output=True, text=True, timeout=120)
        gate.unlink()
        for leftover in (".marks", ".pids"):  # what the tasks of a run before the scenario wrote down about themselves is no part of it
            shutil.rmtree(workspace / leftover, ignore_errors=True)
        if result.returncode != 0:
            sys.exit(f"pre-run {entry['argv']} failed ({result.returncode}):\n{result.stdout}\n{result.stderr}")


def run_scenario(scenario: dict, size: str, vis: list[str], pre_vis: list[str] | None = None) -> dict:
    cols, rows = parse_size(size)
    with tempfile.TemporaryDirectory(prefix="run-tui-", dir=os.environ.get("RUN_TUI_DIR")) as tmp:
        root = Path(tmp).resolve()
        home = root / "home"
        home.mkdir()
        workspace = prepare_workspace(root, scenario)
        env = child_env(home, scenario.get("env", {}), NOTICES)
        seed_notices(home, NOTICES)
        # The runs that fill the cache are not on a terminal and print no notice; they keep the variable that says so.
        run_pre(pre_vis or vis, workspace, child_env(home, scenario.get("env", {})), scenario.get("pre", []))
        for change in scenario.get("after_pre", []):  # files that change once the cache is filled: the tasks they belong to miss
            (workspace / change["path"]).write_text(change["text"])
        for gate in scenario.get("initial_gates", []):
            (workspace / ".gates" / gate).write_text("")
        raw: list = []
        session = Session([*vis, *scenario["argv"]], workspace, env, cols, rows, raw)
        # A step can run `vis` outside the terminal (`pre`, as before the scenario: it fills the cache) while the view is open.
        pre_env = child_env(home, scenario.get("env", {}))
        session.pre_runner = lambda entries: run_pre(pre_vis or vis, workspace, pre_env, entries)
        tracker = FileTracker(workspace, scenario.get("track_paths"), bool(scenario.get("track_keys"))) if scenario.get("track_files") else None
        steps = []
        left = None
        try:
            for index, step in enumerate(scenario["steps"]):
                steps.append(play_step(session, workspace, step, index, root, tracker))
            if tracker:
                # A task that was asked to stop has time to go: look until none is left, for a few seconds at most.
                deadline = time.monotonic() + 5
                left = survivors(workspace)
                while left and time.monotonic() < deadline:
                    time.sleep(0.1)
                    left = survivors(workspace)
        finally:
            session.kill()
        result = {
            "format": FORMAT,
            "scenario": scenario["name"],
            "size": size,
            "argv": ["vis", *scenario["argv"]],
            "exit": {"status": session.exit_status, "signal": session.exit_signal},
            "alt_screen_entered": session.emulator.alt_entered,
            "terminal_queries": sorted(set(session.emulator.queries)),
            "title": session.emulator.title,
            "title_writes": session.emulator.title_writes,
            "palette": session.palette.table,
            "steps": steps,
        }
        if left is not None:
            result["survivors"] = left
        return {"result": result, "raw": raw, "root": str(root)}


def play_step(session: Session, workspace: Path, step: dict, index: int, root: Path, tracker: FileTracker | None = None) -> dict:
    timeout = step.get("timeout", 8)
    session.step_bytes = b""
    notes = []
    for gate in step.get("release", []):
        (workspace / ".gates" / gate).write_text("")
    for gate in step.get("close", []):  # a gate that was released is closed again (a task that waits for it blocks)
        (workspace / ".gates" / gate).unlink(missing_ok=True)
    for link in step.get("symlinks", []):  # {"path", "target", "move"}: the path becomes a link to the target (made, or the old tree moved there)
        where = workspace / link["path"]
        target = where.parent / link["target"]
        if link.get("move"):
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.move(str(where), str(target))
        else:
            if where.is_symlink() or where.is_file():
                where.unlink()
            elif where.is_dir():
                shutil.rmtree(where)
            target.mkdir(parents=True, exist_ok=True)
        where.symlink_to(link["target"])
    for change in step.get("write", []):  # a file of the workspace changes while the view is open: {"path": ..., "text": ...}
        (workspace / change["path"]).parent.mkdir(parents=True, exist_ok=True)
        (workspace / change["path"]).write_text(change["text"])
    for path in step.get("remove", []):  # files or trees of the workspace that go away while the view is open
        target = workspace / path
        shutil.rmtree(target) if target.is_dir() and not target.is_symlink() else target.unlink(missing_ok=True)
    for name in step.get("odd_names", []):  # a file whose name is no UTF-8 text: {"directory", "bytes": "latin1 text of the name"}
        with open(os.path.join(os.fsencode(workspace / name["directory"]), name["bytes"].encode("latin1")), "wb") as handle:
            handle.write(b"x\n")
    for change in step.get("chmod", []):  # {"path", "mode": "000"}: a file of the workspace that can no longer be read (or can again)
        (workspace / change["path"]).chmod(int(change["mode"], 8))
    if step.get("block_locks"):  # the directory of the restore locks is a file: no lock can be made, so no restore can run
        locks = workspace / "node_modules" / ".cache" / "vis" / ".outputs-locks"
        if locks.is_dir():
            shutil.rmtree(locks)
        locks.write_text("in the way")
    if step.get("corrupt_archives"):  # every stored archive of the cache is replaced by bytes that are none
        for archive in (workspace / "node_modules" / ".cache" / "vis").glob("*/outputs.tar.br"):
            archive.write_bytes(b"not an archive")
    if "pre" in step:
        session.pre_runner(step["pre"])
    if "send" in step:
        for key in parse_keys(step["send"]):
            session.send(key)
            session.settle(0.06, 0.2)
    for item in step.get("send_raw", []):  # bytes as they are (text with escapes) and pauses in seconds: one write for each piece of text
        if isinstance(item, str):
            session.send(item.encode("utf8"))
        else:
            session.pump(item)
    if "send_together" in step:  # one write, so one read: Node's input layer takes it as one input
        session.send(parse_keys_together(step["send_together"]))
        session.settle(0.06, 0.2)
    if "resize" in step:
        session.resize(*parse_size(step["resize"]))
    for size in step.get("resize_burst", []):  # sizes one after the other with no wait in between (a window being dragged)
        session.resize(*parse_size(size))
        time.sleep(0.004)
    if "signal" in step:
        session.signal(step["signal"])
    ok = True
    if "wait" in step:
        ok = session.wait_for(step["wait"], timeout)
    if "sleep" in step:
        end = time.monotonic() + step["sleep"]
        while time.monotonic() < end:
            session.pump(0.05)
    if "wait_not" in step:
        ok = session.wait_gone(step["wait_not"], timeout) and ok
    if step.get("wait_exit"):
        ok = session.wait_exit(timeout) and ok
    session.settle(step.get("quiet", 0.35), step.get("cap", 1.5))
    session.pump(0.02)
    snap = session.emulator.snapshot()
    record = {
        "step": index,
        "name": step.get("name", f"step-{index}"),
        "input": {k: step[k] for k in ("send", "send_raw", "send_together", "resize", "resize_burst", "signal", "release", "close", "write", "symlinks", "corrupt_archives", "block_locks", "chmod", "remove", "odd_names", "pre", "wait", "wait_not", "sleep", "wait_exit") if k in step},
        "reached": ok,
        "alive": session.alive,
        "screen": snap["screen"],
        "size": f"{session.cols}x{session.rows}",
        "cursor": snap["cursor"],
        "rows": normalise_rows(snap["rows"]),
        "styles": [session.palette.runs(spans) for spans in snap["spans"]],
        "bytes": len(session.step_bytes),
    }
    if "scrollback" in snap:
        record["scrollback"] = normalise_rows(snap["scrollback"])
    if tracker:
        record["files"] = tracker.snapshot()
    if not ok:
        notes.append(f"timed out waiting for {step.get('wait') or step.get('wait_not') or 'exit'}")
    if notes:
        record["notes"] = notes
    return record


# ------------------------------------------------------------------------------------------- storage


def envelope(raw: list, root: str = "") -> dict:
    """The deterministic parts of the byte stream: everything before the first frame's content (title, alternate screen, cursor,
    colour queries, the start of synchronised output), the end before leaving the alternate screen, and what follows."""
    data = b"".join(chunk for _, chunk in raw)
    leave = data.rfind(b"\x1b[?1049l")
    enter = data.find(b"\x1b[?1049h")
    frame = data.find(b"\x1b[?2026h", max(enter, 0))
    head = data[: frame + 8] if frame >= 0 else (data[: enter + 8] if enter >= 0 else b"")
    tail = data[leave - 40 : leave + 8] if leave >= 0 else b""
    after = data[leave + 8 :] if leave >= 0 else b""
    return {
        "enter_alt_screen_at": enter,
        "head": head.decode("latin1"),
        "leave_alt_screen_at_from_end": len(data) - leave if leave >= 0 else None,
        "tail_before_leave": tail.decode("latin1"),
        "after_leave_sha256": hashlib.sha256(normalise_bytes(after.replace(root.encode(), b"<WORKSPACE_PARENT>") if root else after)).hexdigest()[:16] if after else None,
        "total_bytes": len(data),
    }


def normalise_bytes(data: bytes) -> bytes:
    text = data.decode("utf8", "replace")
    text = DURATION.sub("<D>", PARTIAL_TOOK_BYTES.sub("<D>", text))
    return text.encode()


def delta_encode(steps: list[dict]) -> list[dict]:
    """Rows and styles as the changed rows since the previous step (same screen, same size), so a capture stays small."""
    out, previous = [], None
    for step in steps:
        record = {k: v for k, v in step.items() if k not in ("rows", "styles")}
        same = previous is not None and previous["screen"] == step["screen"] and previous["size"] == step["size"]
        if same:
            record["rows_changed"] = {str(i): r for i, r in enumerate(step["rows"]) if r != previous["rows"][i]}
            record["styles_changed"] = {str(i): r for i, r in enumerate(step["styles"]) if r != previous["styles"][i]}
        else:
            record["rows"], record["styles"] = step["rows"], step["styles"]
        out.append(record)
        previous = step
    return out


def delta_decode(steps: list[dict]) -> list[dict]:
    out, previous = [], None
    for step in steps:
        record = dict(step)
        if "rows_changed" in step:
            rows, styles = list(previous["rows"]), list(previous["styles"])
            for key, value in step["rows_changed"].items():
                rows[int(key)] = value
            for key, value in step["styles_changed"].items():
                styles[int(key)] = value
            record["rows"], record["styles"] = rows, styles
            del record["rows_changed"], record["styles_changed"]
        out.append(record)
        previous = record
    return out


def dump_json(value) -> str:
    """JSON with one array element per line (a row per line, so a capture diffs like text)."""
    return json.dumps(value, ensure_ascii=False, indent=1) + "\n"


def write_capture(out: Path, scenario: dict, size: str, captured: dict) -> None:
    directory = out / scenario["name"]
    directory.mkdir(parents=True, exist_ok=True)
    result = captured["result"]
    result["envelope"] = envelope(captured["raw"], captured["root"])
    result["steps"] = delta_encode(result["steps"])
    root = captured["root"]
    text = dump_json(result).replace(root, "<WORKSPACE_PARENT>")
    (directory / f"{size}.json").write_text(text)
    raw_text = "\n".join(f"{t:.3f}\t{chunk.decode('latin1').encode('unicode_escape').decode('ascii')}" for t, chunk in captured["raw"])
    with gzip.GzipFile(directory / f"{size}.raw.gz", "wb", mtime=0) as handle:
        handle.write(raw_text.replace(root, "<WORKSPACE_PARENT>").encode())


# ----------------------------------------------------------------------------------------- commands


def selected_sizes(scenario: dict, requested: list[str] | None) -> list[str]:
    sizes = scenario.get("sizes", DEFAULT_SIZES)
    return [s for s in sizes if not requested or s in requested]


def cmd_list(_: argparse.Namespace) -> None:
    for scenario in load_scenarios(None):
        print(f"{scenario['name']:28} {','.join(scenario.get('sizes', DEFAULT_SIZES)):22} {scenario.get('description', '')}")


def cmd_capture(args: argparse.Namespace) -> int:
    global NOTICES
    NOTICES = args.notices
    out = Path(args.out) if args.out else CAPTURES
    vis = absolute_command(args.vis or DEFAULT_VIS)
    pre_vis = absolute_command(args.pre_vis) if args.pre_vis else None
    missed = 0
    for scenario in load_scenarios(args.scenario):
        for size in selected_sizes(scenario, args.size):
            started = time.monotonic()
            captured = run_scenario(scenario, size, vis, pre_vis)
            reached = all(step["reached"] for step in captured["result"]["steps"])
            print(f"{scenario['name']:28} {size:8} {'ok ' if reached else 'MISS'} {time.monotonic() - started:5.1f}s  exit={captured['result']['exit']}")
            for step in captured["result"]["steps"]:
                if not step["reached"]:
                    print(f"  step {step['step']} {step['name']} missed: {step['input'].get('wait') or step['input'].get('wait_not') or 'exit'}")
                    if args.verbose:
                        print("\n".join("    | " + row for row in step["rows"] if row.strip()))
            if reached or (args.keep_missed and args.out):
                write_capture(out, scenario, size, captured)
            else:  # a capture that missed a step would replace a good reference with a broken one
                missed += 1
    return 1 if missed else 0


def absolute_command(command: list[str]) -> list[str]:
    """The session starts in the scenario's workspace, so a relative path to the binary is made absolute first."""
    first = command[0]
    if os.sep in first and not os.path.isabs(first):
        return [str(Path(first).resolve()), *command[1:]]
    return command


def load_capture(directory: Path, scenario: str, size: str) -> dict | None:
    path = directory / scenario / f"{size}.json"
    if not path.exists():
        return None
    capture = json.loads(path.read_text())
    capture["steps"] = delta_decode(capture["steps"])
    return capture


FILL = "[ \u2501\u2500]"
BORDER_ENDS = "\u2502\u2503\u2510\u2513\u2518\u251b"


def squash(row: str) -> str:
    """A row that holds a duration placeholder, without the width of the filler and padding around the placeholder.

    Node pads and fills around a duration according to its real length (`56 ms`, `1 s 304 ms`), which differs from run to
    run. Only the run of spaces, `\u2501` and `\u2500` that touches each placeholder is dropped; the text before it keeps its
    columns, and a row that ends in a border keeps its length (so the border stays in the last column).
    """
    if "<D>" not in row:
        return row
    squashed = re.sub(f"{FILL}*<D>{FILL}*\\)?{FILL}*", "<D>", row)
    return f"{squashed}|{len(row)}" if row[-1] in BORDER_ENDS else squashed


def resolve_styles(capture: dict, step: dict, bar_masked: bool = False) -> list[list]:
    """Style runs with the palette index replaced by the style itself, so capture order does not matter.

    On a row with a duration placeholder the runs that end before the padding of the first placeholder are exact; the
    others are reduced to the order of their styles.
    """
    out = []
    for text, row in zip(step["rows"], step["styles"]):
        runs = [(*map(int, word.split(":")[:2]), json.dumps(capture["palette"][int(word.split(":")[2])], sort_keys=True)) for word in row.split()]
        if "<D>" in text:
            fixed = re.search(f"{FILL}*<D>", text).start()
            runs = [run for run in runs if run[0] + run[1] <= fixed] + [run[2] for run in runs if run[0] + run[1] > fixed]
        out.append(runs)
    return out


BAR_GLYPH = re.compile("[\u2588\u2591](?=[\u2502\u2503]$)")


def mask_bar(row: str) -> str:
    """The row without the glyph of a panel's scrollbar (the last column inside a border)."""
    return BAR_GLYPH.sub(" ", row)


def files_diff(reference: dict | None, actual: dict | None) -> str:
    reference, actual = reference or {}, actual or {}
    names = sorted(set(reference) | set(actual))
    return "; ".join(f"{name}: {actual.get(name)!r} != reference {reference.get(name)!r}"[:400] for name in names if reference.get(name) != actual.get(name))


def compare_one(
    reference: dict, actual: dict, level: str, only_steps: list[str] | None = None, bar_masked: bool = False
) -> list[str]:
    """`bar_masked` leaves the scrollbar's glyphs out of the comparison: below 100 columns Node lays the glyph column of a
    scroll view out with the sizes of the commit before it when the window's height has just changed (a stale layout cache
    in the renderer), which is not reproduced; every other cell of the frame is compared."""
    problems = []
    if reference["exit"] != actual["exit"]:
        problems.append(f"exit {actual['exit']} != reference {reference['exit']}")
    if level == "envelope":
        for key in ("head", "tail_before_leave", "after_leave_sha256"):
            if reference["envelope"][key] != actual["envelope"][key]:
                problems.append(f"envelope.{key} differs")
        return problems
    for key in ("title", "alt_screen_entered", "terminal_queries", "survivors"):
        if reference.get(key) != actual.get(key):
            problems.append(f"{key} {actual.get(key)!r} != reference {reference.get(key)!r}")
    pairs = list(zip(reference["steps"], actual["steps"]))
    if only_steps:
        pairs = [(r, a) for r, a in pairs if r["name"] in only_steps]
    elif len(reference["steps"]) != len(actual["steps"]):
        problems.append(f"{len(actual['steps'])} steps != reference {len(reference['steps'])}")
    for ref, act in pairs:
        where = f"step {ref['step']} {ref['name']}"
        if ref["name"] != act["name"]:
            problems.append(f"{where}: the actual step is {act['name']}")
        if not act["reached"]:
            problems.append(f"{where}: the wait did not match in the actual run")
        if ref["cursor"]["hidden"] != act["cursor"]["hidden"]:
            problems.append(f"{where}: cursor hidden is {act['cursor']['hidden']}, reference {ref['cursor']['hidden']}")
        for key in ("rows", "scrollback"):
            fix = mask_bar if bar_masked else (lambda row: row)
            ref_rows, act_rows = [squash(fix(r)) for r in ref.get(key, [])], [squash(fix(r)) for r in act.get(key, [])]
            if ref_rows != act_rows:
                diff = [i for i, (a, b) in enumerate(zip(ref_rows, act_rows)) if a != b]
                problems.append(f"{where}: {key} differ at rows {diff[:6]}{'+' if len(diff) > 6 else ''}")
        if ref["screen"] != act["screen"]:
            problems.append(f"{where}: on the {act['screen']} screen, reference is on {ref['screen']}")
        if ref.get("files") != act.get("files"):
            problems.append(f"{where}: the files differ: {files_diff(ref.get('files'), act.get('files'))}")
        if level == "style":
            ref_styles, act_styles = resolve_styles(reference, ref, bar_masked), resolve_styles(actual, act, bar_masked)
            # The styles of a row that has a glyph in either are left out of the comparison (its text is compared without the glyph).
            skip = {
                i
                for i, (a, b) in enumerate(zip(ref["rows"], act["rows"]))
                if bar_masked and (BAR_GLYPH.search(a) or BAR_GLYPH.search(b))
            }
            differing = [i for i, (a, b) in enumerate(zip(ref_styles, act_styles)) if a != b and i not in skip]
            if differing:
                problems.append(f"{where}: styles differ")
    return problems


def cmd_show(args: argparse.Namespace) -> None:
    """Prints the screens of one capture file, e.g. `harness.py show captures/failing-task/120x40.json --step 2`."""
    capture = json.loads(Path(args.file).read_text())
    for step in delta_decode(capture["steps"]):
        if args.step is not None and step["step"] != args.step:
            continue
        print(f"== step {step['step']} {step['name']}  input={step['input']}  screen={step['screen']} cursor={step['cursor']} bytes={step['bytes']}")
        for index, line in enumerate(step["rows"]):
            print(line)
            if args.styles and step["styles"][index]:
                runs = []
                for word in step["styles"][index].split():
                    column, length, style = map(int, word.split(":"))
                    runs.append(f"{column}+{length} {line[column : column + length]!r} {json.dumps(capture['palette'][style])}")
                print("    styles: " + " | ".join(runs))
        for line in step.get("scrollback", []):
            print("[scrollback]", line)


def cmd_compare(args: argparse.Namespace) -> int:
    actual_dir = Path(args.directory)
    failures = 0
    for scenario in load_scenarios(args.scenario):
        for size in selected_sizes(scenario, args.size):
            reference = load_capture(Path(args.reference) if args.reference else CAPTURES, scenario["name"], size)
            actual = load_capture(actual_dir, scenario["name"], size)
            if reference is None or actual is None:
                print(f"{scenario['name']:28} {size:8} MISSING ({'reference' if reference is None else 'actual'})")
                failures += 1
                continue
            problems = compare_one(reference, actual, args.level, args.step, args.mask_bar)
            print(f"{scenario['name']:28} {size:8} {'same' if not problems else 'DIFF'}")
            for problem in problems[: args.limit]:
                print(f"    {problem}")
            failures += bool(problems)
    return 1 if failures else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("list").set_defaults(func=cmd_list)
    for name in ("capture", "replay"):
        p = sub.add_parser(name)
        p.add_argument("--scenario", action="append")
        p.add_argument("--size", action="append")
        p.add_argument("--verbose", action="store_true", help="print the screen of a step that missed its wait")
        p.add_argument("--keep-missed", action="store_true", help="with --out: write the capture even when a wait missed, to look at it (never into captures/)")
        p.add_argument("--vis", nargs="+", help="command that starts vis (default: node dist/bin.js)")
        p.add_argument(
            "--pre-vis",
            nargs="+",
            help="command for the runs that fill the cache before the scripted one (default: --vis). A native binary under "
            "`VIS_PARITY_DECLINE` declines those runs (`VIS_CLI_TEST` is set), so name Node's command here",
        )
        p.add_argument(
            "--notices",
            choices=NOTICE_MODES,
            default="off",
            help="what follows the run on a terminal: off (VIS_CLI_TEST set, as every capture was made), quiet (no VIS_CLI_TEST, "
            "state seeded so that no notice is due) or all (no VIS_CLI_TEST, upgrade notice, sponsor line and MCP promo due)",
        )
        p.add_argument("--out", required=name == "replay", help="where to write (default for capture: captures/)")
        p.set_defaults(func=cmd_capture)
    p = sub.add_parser("show")
    p.add_argument("file")
    p.add_argument("--step", type=int)
    p.add_argument("--styles", action="store_true", help="after each row, the style runs of its cells (`column+length 'text' style`)")
    p.set_defaults(func=cmd_show)
    p = sub.add_parser("compare")
    p.add_argument("directory")
    p.add_argument("--scenario", action="append")
    p.add_argument("--size", action="append")
    p.add_argument("--level", choices=("envelope", "screen", "style"), default="screen")
    p.add_argument("--limit", type=int, default=8)
    p.add_argument("--reference", help="the directory of captures to compare against (default: captures/)")
    p.add_argument("--mask-bar", action="store_true", help="leave the scrollbar glyphs (and the styles of rows that differ only by them) out of the comparison")
    p.add_argument("--step", action="append", help="compare only the step with this name (repeat for several); the step counts may then differ")
    p.set_defaults(func=cmd_compare)
    args = parser.parse_args()
    return args.func(args) or 0


if __name__ == "__main__":
    sys.exit(main())
