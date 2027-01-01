"""A pseudo-terminal driver for the pty tests of the full-screen view (`tests/screen_pty.rs`, `tests/run_view_pty.rs`).

It starts a command with a pty as stdin, stdout and stderr (the child leads its own foreground process group, the script
owns the terminal), plays the terminal's part (a small screen with a normal and an alternate buffer, answers to the
colour queries on request), runs a list of steps (wait for text, send keys, send signals, resize, close the master end)
and prints one JSON object: the exit status, the raw bytes written, the screens and whether the terminal settings (termios)
are what they were before the child ran.

Options (JSON, argv[1]): command, cwd, env, clean_env (the child gets `env` and nothing else), size [rows, columns], steps,
answer_queries, ignore_hup, tty (which of stdin, stdout, stderr are the terminal; the others are closed, or files).
Steps: {wait: text on the current screen, wait_raw: text in the raw output after the last step, send: keys (escapes as
\\xNN), send_split: keys written one part at a time, each once the child has read the one before, osc_reply: the colour replies a terminal sends, cut at `osc_cut` bytes, signal: name, resize: [rows, columns],
sleep: seconds, touch: a path that is created (a gate a task waits for), close_master: true, snapshot: name, then_wait: text on the screen once the step's actions are done,
timeout: seconds}.
"""

import codecs, fcntl, json, os, pty, re, select, signal, struct, subprocess, sys, tempfile, termios, time


def read_by_child(limit):
    """Returns, once the bytes just written to the pty have been read by the child (or after `limit` seconds), the moment the
    input queue of the slave was seen to be empty again. Spins: a sleep is what this exists to avoid."""
    start = time.monotonic()
    seen = False
    while time.monotonic() - start < limit:
        pending = struct.unpack("i", fcntl.ioctl(slave, termios.FIONREAD, b"\0\0\0\0"))[0]
        if pending:
            seen = True
        elif seen or time.monotonic() - start > 0.005:
            break
        time.sleep(0)
    return time.monotonic()


class Term:
    def __init__(self, rows, columns):
        self.rows, self.columns = rows, columns
        self.grids = {"main": self.blank(), "alt": self.blank()}
        self.name = "main"
        self.cursors = {"main": [0, 0], "alt": [0, 0]}
        self.log = []  # lines that scrolled off the main screen
        self.state = ""
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.alt_entered = 0
        self.alt_left = 0
        self.cursor_visible = True
        self.title = None

    def blank(self):
        return [[" "] * self.columns for _ in range(self.rows)]

    @property
    def grid(self):
        return self.grids[self.name]

    @property
    def cursor(self):
        return self.cursors[self.name]

    def resize(self, rows, columns):
        for name in self.grids:
            old = self.grids[name]
            new = [[" "] * columns for _ in range(rows)]
            for r in range(min(rows, len(old))):
                for c in range(min(columns, len(old[r]))):
                    new[r][c] = old[r][c]
            self.grids[name] = new
            self.cursors[name] = [min(self.cursors[name][0], rows - 1), min(self.cursors[name][1], columns - 1)]
        self.rows, self.columns = rows, columns

    def line_feed(self):
        cursor = self.cursor
        if cursor[0] == self.rows - 1:
            top = self.grid.pop(0)
            if self.name == "main":
                self.log.append("".join(top).rstrip())
            self.grid.append([" "] * self.columns)
        else:
            cursor[0] += 1

    def feed(self, data):
        for char in self.decoder.decode(data):
            self.step(char)

    def step(self, char):
        state = self.state
        if state == "":
            if char == "\x1b":
                self.state = "esc"
            elif char == "\r":
                self.cursor[1] = 0
            elif char == "\n":
                self.line_feed()
            elif char == "\b":
                self.cursor[1] = max(0, self.cursor[1] - 1)
            elif char >= " ":
                row, column = self.cursor
                if column >= self.columns:  # a write at the right edge wraps
                    self.cursor[1] = 0
                    self.line_feed()
                    row, column = self.cursor
                self.grid[row][column] = char
                self.cursor[1] = column + 1
        elif state == "esc":
            if char == "[":
                self.state = "csi:"
            elif char == "]":
                self.state = "osc:"
            else:
                self.state = ""
        elif state.startswith("osc:"):
            if char in "\x18\x1a":
                self.state = ""
            elif char == "\x07":
                self.finish_osc(state[4:])
                self.state = ""
            elif char == "\x1b":
                self.state = "oscesc:" + state[4:]
            else:
                self.state += char
        elif state.startswith("oscesc:"):
            self.finish_osc(state[7:])
            self.state = ""
        else:  # csi
            if char in "\x18\x1a":  # CAN and SUB end any sequence
                self.state = ""
                return
            if char == "\x1b":  # an escape begins a new one
                self.state = "esc"
                return
            if char.isdigit() or char in ";?":
                self.state += char
                return
            params = state[4:]
            private = params.startswith("?")
            numbers = [int(part) if part else 0 for part in params.lstrip("?").split(";")] if params.lstrip("?") else []
            first = numbers[0] if numbers and numbers[0] else 1
            self.state = ""
            cursor = self.cursor
            if char in "Hf":
                cursor[0] = min(self.rows - 1, max(0, (numbers[0] if numbers and numbers[0] else 1) - 1))
                cursor[1] = min(self.columns - 1, max(0, (numbers[1] if len(numbers) > 1 and numbers[1] else 1) - 1))
            elif char == "A":
                cursor[0] = max(0, cursor[0] - first)
            elif char == "B":
                cursor[0] = min(self.rows - 1, cursor[0] + first)
            elif char == "C":
                cursor[1] = min(self.columns - 1, cursor[1] + first)
            elif char == "D":
                cursor[1] = max(0, cursor[1] - first)
            elif char == "G":
                cursor[1] = min(self.columns - 1, first - 1)
            elif char == "K":
                mode = numbers[0] if numbers else 0
                low, high = (cursor[1], self.columns) if mode == 0 else (0, self.columns) if mode == 2 else (0, cursor[1] + 1)
                self.grid[cursor[0]][low:high] = [" "] * (high - low)
            elif char == "J":
                mode = numbers[0] if numbers else 0
                if mode == 0:
                    self.grid[cursor[0]][cursor[1]:] = [" "] * (self.columns - cursor[1])
                    for index in range(cursor[0] + 1, self.rows):
                        self.grid[index] = [" "] * self.columns
                elif mode == 2:
                    self.grids[self.name] = self.blank()
            elif private and char in "hl":
                on = char == "h"
                for number in numbers:
                    if number == 1049:
                        if on:
                            self.alt_entered += 1
                            self.name = "alt"
                            self.grids["alt"] = self.blank()
                            self.cursors["alt"] = [0, 0]
                        else:
                            self.alt_left += 1
                            self.name = "main"
                    elif number == 25:
                        self.cursor_visible = on

    def finish_osc(self, body):
        if body.startswith("0;"):
            self.title = body[2:]

    def rows_text(self, name=None):
        grid = self.grids[name or self.name]
        return ["".join(row).rstrip() for row in grid]

    def screen_text(self):
        return "\n".join(self.rows_text())


QUERY = re.compile(rb"\x1b\](10|11|12|4;\d+);\?(?:\x07|\x1b\\)")


def replies(output):
    """What a terminal answers to the colour queries in `output`."""
    out = b""
    for match in QUERY.finditer(output):
        kind = match.group(1)
        out += b"\x1b]" + kind + b";rgb:cccc/cccc/cccc\x07"
    return out


options = json.loads(sys.argv[1])
master, slave = pty.openpty()
rows, columns = options["size"]
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


def settings():
    value = termios.tcgetattr(slave)
    value[3] &= ~getattr(termios, "PENDIN", 0)
    return value


before = settings()
scratch = tempfile.mkdtemp()
streams = {}
for name in ("stdin", "stdout", "stderr"):
    if name in options.get("tty", ["stdin", "stdout", "stderr"]):
        streams[name] = slave
    elif name == "stdin":
        streams[name] = subprocess.DEVNULL
    else:
        streams[name] = open(os.path.join(scratch, name), "wb")

os.setsid()
fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
signal.signal(signal.SIGINT, signal.SIG_IGN)
signal.signal(signal.SIGHUP, signal.SIG_IGN)


def control():
    os.setpgid(0, 0)
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    signal.signal(signal.SIGHUP, signal.SIG_IGN if options.get("ignore_hup") else signal.SIG_DFL)
    signal.signal(signal.SIGTTOU, signal.SIG_IGN)
    os.tcsetpgrp(slave, os.getpgrp())
    signal.signal(signal.SIGTTOU, signal.SIG_DFL)


env = dict(options.get("env", {})) if options.get("clean_env") else dict(os.environ, **options.get("env", {}))
child = subprocess.Popen(options["command"], env=env, cwd=options.get("cwd"), preexec_fn=control, pass_fds=(slave,), **streams)
term = Term(rows, columns)
output = b""
cursor_at = 0
answered = 0
master_open = True
split_gaps = []
deadline = time.time() + options.get("timeout", 40)
timed_out = False
snapshots = {}
during = None


def pump(seconds):
    global output, answered
    if not master_open:
        time.sleep(min(seconds, 0.02))
        return True
    ready, _, _ = select.select([master], [], [], seconds)
    if ready:
        try:
            chunk = os.read(master, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        output += chunk
        term.feed(chunk)
        if options.get("answer_queries"):
            reply = replies(output[answered:])
            answered = len(output)
            if reply:
                os.write(master, reply)
    return True


def wait_until(test, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return True
        if child.poll() is not None and not pump(0.01):
            return test()
        pump(0.02)
    return test()


def unescape(text):
    return text.encode().decode("unicode_escape").encode("latin1")


for step in options["steps"]:
    if time.time() > deadline:
        timed_out = True
        break
    limit = step.get("timeout", 10)
    ok = True
    if "wait" in step:
        ok = wait_until(lambda: step["wait"] in term.screen_text(), limit)
    if "wait_raw" in step:
        ok = wait_until(lambda: step["wait_raw"].encode() in output[cursor_at:], limit) and ok
    if not ok:
        snapshots["failed:" + json.dumps(step)] = {"screen": term.screen_text(), "raw": output[-400:].decode("utf-8", "replace")}
        timed_out = True
        break
    cursor_at = len(output)
    if during is None:
        during = settings()
        snapshots["__during_changed"] = during != before
    if "send" in step:
        os.write(master, unescape(step["send"]))
    if "touch" in step:
        open(step["touch"], "a").close()
    if "send_split" in step:
        # Separate writes with a gap that is well inside the wait a lone ESC gets before it is the Esc key.
        # The next part goes out as soon as the child has read the one before, not after a sleep: a sleep can last tens of
        # milliseconds on a loaded or coalescing-timer host. What the driver then still left between "the child has read
        # it" and the next write is reported, as the child's wait for the rest of a sequence runs over exactly that.
        drained = None
        for part in step["send_split"]:
            if drained is not None:
                split_gaps.append(round((time.monotonic() - drained) * 1000, 1))
            os.write(master, unescape(part))
            drained = read_by_child(0.05)
    if "osc_reply" in step:
        data = replies(b"\x1b]10;?\x07\x1b]11;?\x07\x1b]4;5;?\x07")
        cut = step.get("osc_cut", 0)
        if cut:
            os.write(master, data[:cut])
            drained = read_by_child(0.05)  # the rest follows inside the wait a lone ESC gets before it is the Esc key
            split_gaps.append(round((time.monotonic() - drained) * 1000, 1))
            os.write(master, data[cut:])
        else:
            os.write(master, data)
    if "signal" in step:
        time.sleep(step.get("delay", 0.05))
        os.kill(child.pid, getattr(signal, "SIG" + step["signal"]))
    if "resize" in step:
        new_rows, new_columns = step["resize"]
        # The script's group is a background one (the child holds the foreground), and a background process may not set the
        # size on every system: take the foreground for the call, give it back, and signal the child's group by hand
        # (the kernel signals only the foreground group at the time of the call).
        term.resize(new_rows, new_columns)
        signal.signal(signal.SIGTTOU, signal.SIG_IGN)
        os.tcsetpgrp(slave, os.getpgrp())
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", new_rows, new_columns, 0, 0))
        os.tcsetpgrp(slave, os.getpgid(child.pid))
        os.killpg(os.getpgid(child.pid), signal.SIGWINCH)
    if "sleep" in step:
        end = time.time() + step["sleep"]
        while time.time() < end:
            pump(0.02)
    if step.get("close_master"):
        master_open = False
        os.close(master)
    if "then_wait" in step:
        if not wait_until(lambda: step["then_wait"] in term.screen_text(), limit):
            snapshots["failed:" + json.dumps(step)] = {"screen": term.screen_text(), "raw": output[-400:].decode("utf-8", "replace")}
            timed_out = True
            break
    if "snapshot" in step:
        pump(0.1)
        snapshots[step["snapshot"]] = {
            "screen": term.screen_text(),
            "alt_active": term.name == "alt",
            "raw_mode": settings() != before,
            "child_alive": child.poll() is None,
        }

while child.poll() is None and time.time() < deadline:
    pump(0.02)

if child.poll() is None:
    timed_out = True
    child.kill()

status = child.wait()
for _ in range(30):
    if not pump(0.02):
        break
try:
    after = settings()
except termios.error:
    # Once the master is closed Linux refuses to read the settings of the slave (EIO): nothing to compare.
    after = None
stdout_file = os.path.join(scratch, "stdout")
print(
    json.dumps(
        {
            "status": status,
            "timed_out": timed_out,
            "terminal": output.decode("utf-8", "replace"),
            "alt_screen": term.rows_text("alt"),
            "main": term.log + [line for line in term.rows_text("main") if line],
            "in_alt_at_end": term.name == "alt",
            "alt_entered": term.alt_entered,
            "alt_left": term.alt_left,
            "cursor_visible": term.cursor_visible,
            "title": term.title,
            "snapshots": snapshots,
            "split_gaps_ms": split_gaps,
            "termios_restored": None if after is None else before == after,
            "termios_diff": [] if after is None else [[i, str(a), str(b)] for i, (a, b) in enumerate(zip(before, after)) if a != b],
            "stdout": open(stdout_file, "rb").read().decode("utf-8", "replace") if os.path.exists(stdout_file) else "",
        }
    )
)
