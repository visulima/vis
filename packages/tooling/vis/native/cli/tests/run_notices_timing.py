#!/usr/bin/env python3
"""Times what follows a native terminal `vis run`: from the last line of the exit summary to the end of the process.

A view of cache hits is driven on a pty (`q`, `q` to leave it), the way `tests/run_notices_pty.rs` drives one. The clock
starts when the pty delivers the last line of the summary ("Successfully ran target build ...") and stops when the process
has been reaped, so it holds the notice step and nothing of the view. Cases:

  quiet    nothing is due (state written a moment ago): the binary decides and exits
  tip      a tip is due and is printed and remembered (VIS_PARITY_RANDOM=0)
  refresh  the upgrade cache is a day old: the binary starts the refresh and does not wait for it
  all      the upgrade notice, the sponsor line and the MCP promo are printed and remembered

    python3 run_notices_timing.py --vis target/release/vis --version 8.0.0-next.17 [--runs 14] [--case quiet ...]

Needs `npm` on PATH (it fills the cache with a plain run first). The HOME is a scratch directory and the registry a closed port.
"""
import argparse, json, os, pty, select, shutil, statistics, subprocess, sys, tempfile, time

PACKAGES = ("app", "core", "docs")


def make_workspace(base, vis, version):
    root = os.path.join(base, "ws")
    os.makedirs(root)
    files = {
        "package.json": '{ "name": "timing-fixture", "private": true }\n',
        "pnpm-workspace.yaml": "packages:\n  - packages/*\n",
        "pnpm-lock.yaml": "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n",
        "node_modules/.pnpm/lock.yaml": "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n",
        "vis.config.mjs": 'export default { defaultBase: "main" };\n',
        "Dockerfile": "FROM scratch\n",
        ".dockerignore": "node_modules\n",
    }
    for name in PACKAGES:
        files[f"packages/{name}/package.json"] = json.dumps(
            {"name": name, "version": "1.0.0", "scripts": {"build": f"echo {name}: bundling"}}) + "\n"
    for path, text in files.items():
        full = os.path.join(root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as handle:
            handle.write(text)
    home = os.path.join(base, "fill-home")
    os.makedirs(home)
    env = {"PATH": os.environ["PATH"], "HOME": home, "CI": "1", "VIS_PARITY_DECLINE": "1", "VIS_VERSION": version,
           "VIS_NODE_VERSION": "v22.1.0", "LANG": "en_US.UTF-8"}
    done = subprocess.run([vis, "run", "build"], cwd=root, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"the plain run that fills the cache failed: {done.stdout} {done.stderr}")
    return root


def seed(home, case, now):
    state = os.path.join(home, ".vis", "state")
    shutil.rmtree(os.path.join(home, ".vis"), ignore_errors=True)
    os.makedirs(state, exist_ok=True)
    recent = {"tips.json": {"lastGlobal": now, "perTip": {}}, "sponsor.json": {"lastShown": now},
              "mcp-promote.json": {"lastShown": now}}
    cache = {"lastNoticeAt": now, "lastQueryAt": now, "latestVersion": "0.0.0"}
    if case == "tip":
        # Only `docker-lint` is left to come up (a Dockerfile, with its `.dockerignore`), and the draw passes it.
        recent["tips.json"] = {"lastGlobal": now - 600000, "perTip": {"graph-command": now - 60000, "affected-command": now - 60000, "upgrade-check": now - 60000}}
    elif case == "refresh":
        cache = {"lastNoticeAt": now, "lastQueryAt": now - 25 * 3600 * 1000, "latestVersion": "0.0.0"}
    elif case == "all":
        recent["sponsor.json"] = {"lastShown": 0}
        recent["mcp-promote.json"] = {"lastShown": 0}
        cache = {"lastNoticeAt": 0, "lastQueryAt": now, "latestVersion": "99.0.0"}
        os.makedirs(os.path.join(home, ".claude"), exist_ok=True)
    for name, value in {**recent, "upgrade-check.json": cache}.items():
        with open(os.path.join(state, name), "w") as handle:
            json.dump(value, handle, separators=(",", ":"))


def sample(vis, root, home, version, case, fallback_entry=None):
    seed(home, case, int(time.time() * 1000))
    env = {"PATH": os.environ["PATH"], "HOME": home, "TERM": "xterm-256color", "COLORTERM": "truecolor", "LANG": "en_US.UTF-8",
           "VIS_VERSION": version, "VIS_NODE_VERSION": "v22.1.0", "VIS_CLI_TEST": "1", "VIS_PARITY_NOTICES": "1",
           "VIS_PARITY_DECLINE": "1", "VIS_PARITY_UPGRADE_REGISTRY": "http://127.0.0.1:9", "VIS_PARITY_RANDOM": "0"}
    if fallback_entry:
        env["VIS_FALLBACK_ENTRY"] = fallback_entry
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(root)
        os.execve(vis, [vis, "run", "build"], env)
    import fcntl, struct, termios
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    seen = b""
    stage = 0
    last_line_at = None
    deadline = time.time() + 30
    quit_at = None
    while time.time() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.05)
        if quit_at and time.time() >= quit_at:
            os.write(fd, b"q")
            quit_at = None
        if not ready:
            try:
                done, status = os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                break
            if done:
                ended = time.perf_counter()
                break
            continue
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            chunk = b""
        if not chunk:
            done, status = os.waitpid(pid, 0)
            ended = time.perf_counter()
            break
        seen += chunk
        if stage == 0 and b"Completed" in seen:
            os.write(fd, b"q")
            stage = 1
        elif stage == 1 and b"Exiting in" in seen:
            quit_at = time.time() + 0.4
            stage = 2
        if last_line_at is None and b"Successfully ran" in seen:
            # The last line of the summary is the one that holds this text; the clock starts when it has arrived whole.
            tail = seen.split(b"Successfully ran", 1)[1]
            if b"\n" in tail:
                last_line_at = time.perf_counter()
    else:
        os.kill(pid, 9)
        raise RuntimeError("a run did not end: " + repr(seen[-300:]))
    if last_line_at is None:
        raise RuntimeError("no summary line: " + repr(seen[-400:]))
    if ended is None:
        ended = time.perf_counter()
    return (ended - last_line_at) * 1000, seen


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--vis", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--runs", type=int, default=14)
    parser.add_argument("--no-marker-check", action="store_true", help="do not require the notice of `tip` and `all` in the output (the entry of the instrument check prints none under VIS_CLI_TEST)")
    parser.add_argument("--fallback-entry", help="the Node CLI's dist/bin.js, for a binary that still starts Node (the instrument check)")
    parser.add_argument("--case", action="append", choices=["quiet", "tip", "refresh", "all"])
    arguments = parser.parse_args()
    vis = os.path.abspath(arguments.vis)
    base = tempfile.mkdtemp(prefix="vis-notices-timing-", dir=os.environ.get("TMPDIR"))
    try:
        root = make_workspace(base, vis, arguments.version)
        home = os.path.join(base, "home")
        os.makedirs(home)
        for case in arguments.case or ["quiet", "tip", "refresh", "all"]:
            times = []
            for _ in range(arguments.runs):
                # A run whose keys the loaded host delayed past the dialog's own timing is made again, as the tests do.
                for attempt in range(3):
                    try:
                        milliseconds, seen = sample(vis, root, home, arguments.version, case, arguments.fallback_entry)
                        break
                    except RuntimeError as error:
                        if attempt == 2:
                            sys.exit(str(error))
                times.append(milliseconds)
                # The refresh process the run started writes into the home after the run is over: let it finish before the
                # next sample seeds the state again.
                time.sleep(0.4 if case == "refresh" else 0.05)
            marker = {"tip": b"tip: ", "all": b"Enjoying visulima"}.get(case)
            if marker and not arguments.no_marker_check and marker not in seen:
                sys.exit(f"{case}: the notice was not printed: {seen[-400:]!r}")
            print(f"{case:8} median {statistics.median(times):6.1f} ms   min {min(times):6.1f}   max {max(times):6.1f}   ({len(times)} runs)")
            time.sleep(1.0)
    finally:
        shutil.rmtree(base, ignore_errors=True)


main()
