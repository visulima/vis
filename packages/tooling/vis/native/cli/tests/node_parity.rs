//! Native commands that must end exactly where the Node CLI ends: a shape the native path cannot
//! reproduce is handed to Node before anything is printed, and the shapes it keeps print what Node prints.
//!
//! Every case runs the real binary in a scratch project with a from-scratch environment: a stub `node`
//! that prints `NODE:<argv>` (the delegation target), stub package managers that print `PNPM:<argv>`, and
//! nothing else on `PATH`.

#![cfg(unix)]

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A scratch directory with a `project` to run in and a `bin` of stubs; removed on drop.
struct Scratch {
    base: PathBuf,
    project: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!("vis-parity-{}-{tag}", std::process::id()));
        let project = base.join("project");

        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(base.join("bin")).unwrap();

        let scratch = Self { base, project };

        scratch.stub("node", "echo \"NODE:$*\"");

        scratch
    }

    fn bin(&self) -> PathBuf {
        self.base.join("bin")
    }

    fn stub(&self, name: &str, body: &str) {
        let path = self.bin().join(name);

        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.project.join(relative);

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_in(&self.project, args, &[])
    }

    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        self.run_in(&self.project, args, env)
    }

    /// Runs `vis <args>` in `directory` with only `PATH` (the stubs), the launcher's two variables and `env`.
    fn run_in(&self, directory: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();

        self.run_raw(directory, &args, env)
    }

    /// Runs `vis <args>` with no Node CLI entry (`VIS_FALLBACK_ENTRY` unset): a run handed to Node ends with the
    /// binary's "this run needs Node" line instead of the stub's, so a native answer cannot be told from a hand-over
    /// by anything but its own bytes.
    fn run_without_node(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_vis"))
            .args(args)
            .current_dir(&self.project)
            .env_clear()
            .env("PATH", self.bin())
            .env("VIS_NODE", self.bin().join("node"))
            .envs(env.iter().copied())
            .output()
            .expect("run binary")
    }

    fn run_raw(&self, directory: &Path, args: &[OsString], env: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_vis"))
            .args(args)
            .current_dir(directory)
            .env_clear()
            .env("PATH", self.bin())
            .env("VIS_NODE", self.bin().join("node"))
            .env("VIS_FALLBACK_ENTRY", self.base.join("dist").join("bin.js"))
            .envs(env.iter().copied())
            .output()
            .expect("run binary")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The run was handed to Node: the stub printed the entry and the full invocation.
fn assert_delegated(output: &Output, invocation: &str) {
    let text = stdout(output);

    assert!(text.contains("NODE:"), "not delegated: {text} {}", stderr(output));
    assert!(text.trim_end().ends_with(invocation), "stdout: {text}");
}

/// A project that is a pnpm workspace root, with stub `pnpm` printing its argv.
fn pnpm_root(tag: &str) -> Scratch {
    let scratch = Scratch::new(tag);

    scratch.write("package.json", "{\"name\":\"root\"}");
    scratch.write("pnpm-lock.yaml", "lockfileVersion: 9\n");
    scratch.write("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n");
    scratch.write("packages/app/package.json", "{\"name\":\"app\"}");
    scratch.stub("pnpm", "echo \"PNPM:$*\"");

    scratch
}

// ---- `vis list` ---------------------------------------------------------------------------

const CI: [(&str, &str); 1] = [("CI", "1")];

/// A pnpm workspace root with one project, off a terminal and in CI: the context the native `list` answers in.
fn list_root(tag: &str) -> Scratch {
    let scratch = pnpm_root(tag);

    scratch.write("packages/app/package.json", "{\"name\":\"app\",\"scripts\":{\"build\":\"tsc\"}}");

    scratch
}

/// What the Node CLI prints for these arguments (stderr, no stdout, exit 1), captured from `vis list <args>` with
/// `@visulima/vis` as built from this tree. `__tests__/native/list-parity.test.ts` runs both and compares.
fn assert_node_rejection(args: &[&str], expected: &str) {
    // Each case has its own scratch directory: the tests of this file run side by side.
    static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    let scratch = list_root(&format!("list-reject-{}", CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let output = scratch.run_without_node(args, &CI);

    assert_eq!(stderr(&output), expected, "{args:?}");
    assert_eq!(stdout(&output), "", "{args:?}");
    assert_eq!(output.status.code(), Some(1), "{args:?}");
}

#[test]
fn list_rejects_an_unknown_option_in_nodes_words() {
    assert_node_rejection(&["list", "--jsn"], "Found unknown option \"--jsn\", did you mean --json?\n");
    assert_node_rejection(&["list", "--frobnicate"], "Found unknown option \"--frobnicate\"\n");
    assert_node_rejection(&["list", "--JSON"], "Found unknown option \"--JSON\", did you mean --json?\n");
}

#[test]
fn list_rejects_an_unknown_word_or_short_flag_in_nodes_words() {
    assert_node_rejection(&["list", "extra"], "Found unknown argument \"extra\"\n");
    assert_node_rejection(&["list", "-x"], "Found unknown argument \"-x\"\n");
    assert_node_rejection(&["list", "-xy"], "Found unknown argument \"-xy\"\n");
}

#[test]
fn list_reports_every_token_from_the_first_unknown_one() {
    assert_node_rejection(
        &["list", "--json", "--jsn", "--json", "extra"],
        "Found unknown option \"--jsn\", did you mean --json?\nFound unknown option \"--json\", did you mean --json?\n\
         Found unknown argument \"extra\"\n",
    );
    assert_node_rejection(&["list", "--"], "Found unknown option \"--\"\n");
}

#[test]
fn list_hands_a_declared_flag_it_does_not_reproduce_to_node() {
    for flags in [
        &["--deps"][..],
        &["--targets"],
        &["--inferred"],
        &["--query", "tag=x"],
        &["--tag", "x"],
        &["--tag=x"],
        &["--format=ndjson"],
        &["--format", "yaml"],
        &["--pretty"],
        &["--cwd", "."],
        &["--verbose"],
    ] {
        let scratch = list_root("list-flag");
        let args: Vec<&str> = std::iter::once("list").chain(flags.iter().copied()).collect();
        let output = scratch.run_with(&args, &CI);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}

#[test]
fn list_hands_a_value_clap_rejects_and_node_accepts_to_node() {
    for flags in [&["--format"][..], &["--format", "--json"], &["--json=1"], &["--json=false"], &["--verbose=1"]] {
        let scratch = list_root("list-value");
        let args: Vec<&str> = std::iter::once("list").chain(flags.iter().copied()).collect();

        assert_delegated(&scratch.run_with(&args, &CI), &args.join(" "));
    }
}

#[test]
fn list_leaves_the_rejection_to_node_outside_the_context_it_answers_in() {
    let scratch = list_root("list-context");

    // Not in CI: Node prints tips and notices around the command.
    assert_delegated(&scratch.run_with(&["list", "--jsn"], &[]), "list --jsn");

    for setting in [
        ("NODE_ENV", "test"),
        ("NODE_ENV", "debug"),
        ("DEBUG", "1"),
        ("PAIL_LOG_LEVEL", "error"),
        ("CEREBRO_OUTPUT_LEVEL", "16"),
    ] {
        assert_delegated(&scratch.run_with(&["list", "--jsn"], &[("CI", "1"), setting]), "list --jsn");
    }

    // The runtime warns about the colour variables on stderr, with its process id.
    assert_delegated(
        &scratch.run_with(&["list", "--jsn"], &[("CI", "1"), ("FORCE_COLOR", "1"), ("NO_COLOR", "1")]),
        "list --jsn",
    );

    // A global option stands anywhere in Node's reading: after the unknown token it still turns its tracing on.
    for shape in [
        &["list", "--jsn", "--debug"][..],
        &["list", "extra", "--cwd", "."],
        &["list", "--debug", "--jsn"],
        &["list", "-vx"],
    ] {
        assert_delegated(&scratch.run_with(shape, &CI), &shape.join(" "));
    }

    // A config file is Node's, whatever the arguments.
    scratch.write("vis.config.ts", "export default {};\n");
    assert_delegated(&scratch.run_with(&["list", "--jsn"], &CI), "list --jsn");
}

#[test]
fn list_hands_a_word_that_is_not_utf8_to_node() {
    let scratch = list_root("list-non-utf8");
    let output = scratch.run_raw(&scratch.project, &[OsString::from("list"), non_utf8()], &CI);

    assert!(stdout(&output).contains("NODE:"), "{} {}", stdout(&output), stderr(&output));
}

#[test]
fn list_answers_the_listing_without_node() {
    let scratch = list_root("list-answer");
    let output = scratch.run_without_node(&["list", "--json", "--json"], &CI);

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("\"name\": \"app\""), "{}", stdout(&output));
    assert_eq!(stderr(&output), "");
}

// ---- `vis pm` -----------------------------------------------------------------------------

#[test]
fn pm_runs_a_plain_subcommand_natively_at_the_root() {
    let scratch = pnpm_root("pm-plain");
    let output = scratch.run(&["pm", "cache", "dir"]);

    assert_eq!(stdout(&output), "PNPM:store path\n");
}

#[test]
fn pm_hands_the_cross_manager_dispatch_table_to_node() {
    for subcommand in [
        "audit", "config", "dist-tag", "login", "logout", "owner", "ping", "pkg", "plugin", "prune", "publish",
        "rebuild", "search", "token", "whoami",
    ] {
        let scratch = pnpm_root("pm-table");
        let output = scratch.run(&["pm", subcommand, "--flag"]);

        assert_delegated(&output, &format!("pm {subcommand} --flag"));
    }
}

#[test]
fn pm_below_the_workspace_root_is_left_to_node() {
    let scratch = pnpm_root("pm-below");
    let output = scratch.run_in(&scratch.project.join("packages").join("app"), &["pm", "pack"], &[]);

    assert_delegated(&output, "pm pack");
}

#[test]
fn pm_with_an_installer_chosen_by_the_environment_is_left_to_node() {
    let scratch = pnpm_root("pm-installer");
    let output = scratch.run_with(&["pm", "cache", "dir"], &[("VIS_INSTALLER", "npm")]);

    assert_delegated(&output, "pm cache dir");

    let scratch = pnpm_root("pm-aube");

    scratch.stub("aube", "exit 0");

    assert_delegated(&scratch.run(&["pm", "cache", "dir"]), "pm cache dir");
}

#[test]
fn pm_with_a_package_manager_pin_and_corepack_is_left_to_node() {
    let scratch = pnpm_root("pm-corepack");

    scratch.write("package.json", "{\"name\":\"root\",\"packageManager\":\"pnpm@9.0.0\"}");
    assert_eq!(stdout(&scratch.run(&["pm", "cache", "dir"])), "PNPM:store path\n", "no corepack, nothing to wrap");

    scratch.stub("corepack", "exit 0");
    assert_delegated(&scratch.run(&["pm", "cache", "dir"]), "pm cache dir");
}

#[test]
fn pm_with_a_config_backend_pin_is_left_to_node() {
    let scratch = pnpm_root("pm-config");

    scratch.write("vis.config.ts", "export default { install: { backend: \"npm\" } };\n");

    assert_delegated(&scratch.run(&["pm", "cache", "dir"]), "pm cache dir");
}

#[test]
fn pm_with_a_global_option_is_left_to_node() {
    let scratch = pnpm_root("pm-global");

    assert_delegated(&scratch.run(&["pm", "cache", "dir", "--cwd", "."]), "pm cache dir --cwd .");
}

// ---- `vis exec` ---------------------------------------------------------------------------

#[test]
fn exec_runs_through_the_package_manager_when_no_local_bin_exists() {
    let scratch = pnpm_root("exec-plain");

    assert_eq!(stdout(&scratch.run(&["exec", "eslint", "."])), "PNPM:exec eslint .\n");
}

#[test]
fn exec_with_a_local_bin_is_left_to_node() {
    let scratch = pnpm_root("exec-local");

    scratch.write("node_modules/.bin/eslint", "#!/bin/sh\n");

    assert_delegated(&scratch.run(&["exec", "eslint", "."]), "exec eslint .");

    // Node looks in the `.bin` of every ancestor, nearest first.
    let below = scratch.project.join("packages").join("app");

    assert_delegated(&scratch.run_in(&below, &["exec", "eslint"], &[]), "exec eslint");
}

#[test]
fn exec_with_a_local_bin_still_uses_the_manager_for_shapes_node_sends_there() {
    let scratch = pnpm_root("exec-local-recursive");

    scratch.write("node_modules/.bin/eslint", "#!/bin/sh\n");

    assert_eq!(stdout(&scratch.run(&["exec", "-r", "eslint"])), "PNPM:exec --recursive eslint\n");
}

#[test]
fn exec_with_a_runtime_node_rejects_is_left_to_node() {
    let flag = pnpm_root("exec-runtime-flag");

    assert_delegated(&flag.run(&["exec", "--runtime=deno", "eslint"]), "exec --runtime=deno eslint");

    let env = pnpm_root("exec-runtime-env");

    assert_delegated(&env.run_with(&["exec", "eslint"], &[("VIS_RUNTIME", "deno")]), "exec eslint");
}

#[test]
fn exec_skips_an_empty_runtime_flag_like_node() {
    // `--runtime=` is no request; the environment decides, and bun runs `bun x`.
    let scratch = pnpm_root("exec-runtime-empty");

    scratch.stub("bun", "echo \"BUN:$*\"");
    scratch.stub("bunx", "echo \"BUNX:$*\"");

    let output = scratch.run_with(&["exec", "--runtime=", "eslint"], &[("VIS_RUNTIME", "bun")]);

    assert_eq!(stdout(&output), "BUNX:eslint\n", "{}", stderr(&output));
}

// ---- `vis x` runtime -----------------------------------------------------------------

#[test]
fn x_takes_the_runtime_from_the_nearest_directory_with_a_lockfile() {
    let scratch = Scratch::new("x-nearest");

    scratch.stub("bun", "echo \"BUN:$*\"");
    scratch.write("bun.lock", "{}\n");
    scratch.write("examples/app/package-lock.json", "{}\n");
    scratch.write("examples/app/app.ts", "export {};\n");

    let app = scratch.project.join("examples").join("app");
    let output = scratch.run_in(&app, &["x", "app.ts"], &[]);

    assert!(stdout(&output).starts_with("NODE:--import "), "stdout: {}", stdout(&output));
    assert!(stdout(&output).contains("app.ts"));

    // Within one directory the bun lockfiles win.
    scratch.write("examples/app/bun.lockb", "");

    assert!(stdout(&scratch.run_in(&app, &["x", "app.ts"], &[])).starts_with("BUN:run "));
}

#[test]
fn x_reports_an_unknown_runtime_with_node_s_text() {
    let scratch = Scratch::new("x-unknown");
    let flag = scratch.run(&["x", "--runtime=deno", "app.ts"]);

    assert_eq!(flag.status.code(), Some(1));
    assert_eq!(stderr(&flag), "--runtime requested unknown runtime \"deno\". Supported: bun, node.\n");
    assert_eq!(stdout(&flag), "");

    let env = scratch.run_with(&["x", "app.ts"], &[("VIS_RUNTIME", "deno")]);

    assert_eq!(env.status.code(), Some(1));
    assert_eq!(stderr(&env), "VIS_RUNTIME requested unknown runtime \"deno\". Supported: bun, node.\n");
}

#[test]
fn x_skips_an_empty_runtime_flag_and_reads_the_environment() {
    let scratch = Scratch::new("x-empty");

    scratch.stub("bun", "echo \"BUN:$*\"");

    let output = scratch.run_with(&["x", "--runtime=", "app.ts"], &[("VIS_RUNTIME", "bun")]);

    assert!(stdout(&output).starts_with("BUN:run "), "stdout: {}", stdout(&output));

    // An empty flag and an empty variable are both no request: the lockfile walk decides.
    let output = scratch.run_with(&["x", "--runtime=", "app.ts"], &[("VIS_RUNTIME", "")]);

    assert!(stdout(&output).starts_with("NODE:--import "), "stdout: {}", stdout(&output));
}

// ---- the raw argv reaches Node --------------------------------------------------------

/// A stub `node` printing each argument after the entry, NUL-terminated, as raw bytes.
fn raw_node(scratch: &Scratch) {
    scratch.stub("node", "shift\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done");
}

fn non_utf8() -> OsString {
    OsString::from_vec(vec![b'x', 0xff, b'.', b't', b's'])
}

#[test]
fn x_delegates_non_utf8_argv_unchanged() {
    let scratch = Scratch::new("raw-x");

    raw_node(&scratch);

    let output = scratch.run_raw(&scratch.project, &["x".into(), "--node".into(), non_utf8()], &[]);

    assert_eq!(output.stdout, b"x\0--node\0x\xff.ts\0".to_vec());
}

#[test]
fn pm_family_delegates_non_utf8_argv_unchanged() {
    let scratch = pnpm_root("raw-family");

    raw_node(&scratch);
    scratch.write("vis.config.ts", "export default { lint: { enabled: true } };\n");

    // With a config in play, `--cwd` changes which workspace Node uses, so the call goes to Node with its bytes.
    let output = scratch.run_raw(&scratch.project, &["remove".into(), "--cwd".into(), non_utf8()], &[]);

    assert_eq!(output.stdout, b"remove\0--cwd\0x\xff.ts\0".to_vec());
}

#[test]
fn pm_delegates_non_utf8_argv_unchanged() {
    let scratch = pnpm_root("raw-pm");

    raw_node(&scratch);

    let output = scratch.run_raw(&scratch.project, &["pm".into(), "publish".into(), non_utf8()], &[]);

    assert_eq!(output.stdout, b"pm\0publish\0x\xff.ts\0".to_vec());
}

#[test]
fn exec_delegates_non_utf8_argv_unchanged() {
    let scratch = pnpm_root("raw-exec");

    raw_node(&scratch);
    scratch.write("node_modules/.bin/eslint", "");

    let output = scratch.run_raw(&scratch.project, &["exec".into(), "eslint".into(), non_utf8()], &[]);

    assert_eq!(output.stdout, b"exec\0eslint\0x\xff.ts\0".to_vec());
}

#[test]
fn advisories_delegates_non_utf8_argv_unchanged() {
    let scratch = Scratch::new("raw-advisories");

    raw_node(&scratch);

    // Not a CI context, so the status is Node's; the cache directory keeps its bytes.
    let args = [
        "advisories".into(),
        "bloom".into(),
        "status".into(),
        "--format".into(),
        "json".into(),
        "--cache-dir".into(),
        non_utf8(),
    ];
    let output = scratch.run_raw(&scratch.project, &args, &[]);

    assert_eq!(output.stdout, b"advisories\0bloom\0status\0--format\0json\0--cache-dir\0x\xff.ts\0".to_vec());
}

#[test]
fn hook_run_delegates_non_utf8_argv_unchanged() {
    let scratch = Scratch::new("raw-hook");

    raw_node(&scratch);

    // No hooks configuration here, so the runner hands the invocation over.
    let output = scratch.run_raw(&scratch.project, &["hook".into(), "run".into(), non_utf8()], &[]);

    assert_eq!(output.stdout, b"hook\0run\0x\xff.ts\0".to_vec());
}

// ---- `vis __pm-shim` ------------------------------------------------------------

#[test]
fn shim_guard_reads_only_the_pins_node_reads() {
    // None of these name npm, pnpm or yarn the way Node's `pinnedPm` does, so `npm` is dispatched.
    let cases: [(&str, &[(&str, &str)]); 4] = [
        ("bun-pin", &[("package.json", "{\"packageManager\":\"bun@1.1.0\"}")]),
        ("workspace-file", &[("pnpm-workspace.yaml", "packages: []\n")]),
        ("yarnrc", &[(".yarnrc.yml", "nodeLinker: node-modules\n"), ("package-lock.json", "{}\n")]),
        ("bun-lock", &[("bun.lock", "{}\n")]),
    ];

    for (tag, files) in cases {
        let scratch = Scratch::new(&format!("shim-{tag}"));

        scratch.stub("npm", "echo \"NPM:$*\"");

        for (name, content) in files {
            scratch.write(name, content);
        }

        let output = scratch.run(&["__pm-shim", "npm", "install"]);

        assert_eq!(stdout(&output), "NPM:install\n", "{tag}: {}", stderr(&output));
    }
}

#[test]
fn shim_guard_still_refuses_what_node_refuses() {
    let scratch = Scratch::new("shim-refuse");

    scratch.stub("npm", "echo \"NPM:$*\"");
    scratch.write("package.json", "{\"packageManager\":\"pnpm@9.0.0\"}");

    let output = scratch.run(&["__pm-shim", "npm", "install"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("this project uses pnpm, but `npm` was run."));

    // A package.json without a usable pin falls through to the lockfiles of the same directory.
    let scratch = Scratch::new("shim-refuse-lock");

    scratch.write("package.json", "{ not json");
    scratch.write("yarn.lock", "");

    assert_eq!(scratch.run(&["__pm-shim", "npm", "install"]).status.code(), Some(1));
}

#[test]
fn shim_exits_one_when_the_real_manager_dies_by_signal() {
    let scratch = Scratch::new("shim-signal");

    scratch.stub("npm", "kill -9 $$");

    assert_eq!(scratch.run(&["__pm-shim", "npm", "install"]).status.code(), Some(1));
}

#[test]
fn shim_reports_a_real_manager_that_cannot_start() {
    let scratch = Scratch::new("shim-spawn");

    // Found on PATH (a file) but not executable: the spawn fails, which is an error (exit 1), as in Node.
    std::fs::write(scratch.bin().join("npm"), "#!/bin/sh\n").unwrap();

    let output = scratch.run(&["__pm-shim", "npm", "install"]);

    assert!(stderr(&output).starts_with("vis shim: could not start npm: "), "stderr: {}", stderr(&output));
    assert_eq!(output.status.code(), Some(1));
}

// ---- a child killed by a signal ends the command with 1, as in Node ---------------------

#[test]
fn a_manager_killed_by_a_signal_ends_pm_exec_and_the_family_with_one() {
    let scratch = pnpm_root("signal");

    scratch.stub("pnpm", "kill -9 $$");

    for args in [&["pm", "cache", "dir"][..], &["exec", "eslint"], &["remove", "lodash"]] {
        assert_eq!(scratch.run(args).status.code(), Some(1), "vis {args:?}");
    }

    scratch.stub("bun", "kill -9 $$");
    scratch.write("bun.lock", "{}\n");
    scratch.write("app.ts", "");

    assert_eq!(scratch.run(&["x", "app.ts"]).status.code(), Some(1));
}

// ---- a stderr nobody reads is no panic ----------------------------------------------------

/// Runs `vis <args>` with stderr on a pipe whose reader has already exited (the write fails with
/// EPIPE) and returns the exit code the binary ended with, which a panic would turn into 101.
fn exit_code_with_unreadable_stderr(args: &str) -> i32 {
    let status_file =
        std::env::temp_dir().join(format!("vis-parity-stderr-{}-{}", std::process::id(), args.replace(' ', "_")));
    let script = format!("{{ sleep 0.3; \"$0\" {args} 2>&1 >/dev/null; echo $? >\"$1\"; }} | true");

    Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_vis"))
        .arg(&status_file)
        .env_clear()
        .output()
        .expect("run binary");

    let code = std::fs::read_to_string(&status_file).expect("exit code written").trim().parse().expect("exit code");

    let _ = std::fs::remove_file(&status_file);

    code
}

#[test]
fn rejecting_an_unknown_command_with_an_unreadable_stderr_does_not_panic() {
    assert_eq!(exit_code_with_unreadable_stderr("frobnicate"), 1);
}

#[test]
fn a_missing_help_target_with_an_unreadable_stderr_does_not_panic() {
    assert_eq!(exit_code_with_unreadable_stderr("help frobnicate"), 0);
}

// ---- `vis cache clean` and `vis cache prune` ------------------------------------------------

/// What the Node CLI prints for these arguments (stderr, no stdout, exit 1). The environment is the one the native
/// cache commands answer in: CI, no terminal, a width pail can be given.
/// `__tests__/native/cache-clean-parity.test.ts` and `cache-prune-parity.test.ts` run both and compare.
fn assert_cache_rejection(args: &[&str], expected: &str) {
    static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    let scratch = pnpm_root(&format!("cache-reject-{}", CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let output = scratch.run_without_node(args, &[("CI", "1"), ("COLUMNS", "80")]);

    assert_eq!(stderr(&output), expected, "{args:?}");
    assert_eq!(stdout(&output), "", "{args:?}");
    assert_eq!(output.status.code(), Some(1), "{args:?}");
}

#[test]
fn cache_clean_and_prune_reject_what_they_do_not_declare_in_nodes_words() {
    for command in ["clean", "prune"] {
        assert_cache_rejection(&["cache", command, "--frobnicate"], "Found unknown option \"--frobnicate\"\n");
        assert_cache_rejection(
            &["cache", command, "--cache-dr", "x"],
            "Found unknown option \"--cache-dr\", did you mean --cache-dir?\nFound unknown argument \"x\"\n",
        );
        assert_cache_rejection(&["cache", command, "extra"], "Found unknown argument \"extra\"\n");
        assert_cache_rejection(
            &["cache", command, "--cache-dir", "x", "--frobnicate", "y"],
            "Found unknown option \"--frobnicate\"\nFound unknown argument \"y\"\n",
        );
    }

    assert_cache_rejection(
        &["cache", "clean", "--scope", "all"],
        "Found unknown option \"--scope\"\nFound unknown argument \"all\"\n",
    );
    assert_cache_rejection(&["cache", "prune", "--dry-run"], "Found unknown option \"--dry-run\"\n");
}

#[test]
fn cache_clean_and_prune_hand_over_what_clap_rejects_and_node_accepts() {
    let shapes: [&[&str]; 17] = [
        &["clean", "--force", "true"],
        &["clean", "extra", "--force", "1"],
        &["clean", "--frobnicate", "--force=1"],
        &["clean", "--frobnicate", "--"],
        &["prune", "--5"],
        &["prune", "--keep-last", "1", "--5"],
        &["clean", "--dry-run=1"],
        &["clean", "--type"],
        &["clean", "--cache-dir="],
        &["clean", "--cache-dir", "-x"],
        &["clean", "--dry-run", "--dry-run"],
        &["clean", "--type", "ai", "--type", "snyk"],
        &["clean", "--cwd", "."],
        &["prune", "--keep-last"],
        &["prune", "--keep-last", "-1"],
        &["prune", "--frobnicate", "--debug"],
        &["prune", "--cache-dir=-x"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("cache-value");
        let args: Vec<&str> = std::iter::once("cache").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}

#[test]
fn cache_clean_and_prune_leave_the_rejection_to_node_outside_the_context_they_answer_in() {
    for command in ["clean", "prune"] {
        let scratch = pnpm_root("cache-context");
        let args = ["cache", command, "--frobnicate"];
        let invocation = args.join(" ");

        // Outside CI, off a terminal, Node's error is printed in the same words: it comes before the first-run warning.
        let outside_ci = scratch.run_without_node(&args, &[("COLUMNS", "80")]);

        assert_eq!(stderr(&outside_ci), "Found unknown option \"--frobnicate\"\n", "{invocation}");
        assert_eq!(outside_ci.status.code(), Some(1), "{invocation}");

        for setting in
            [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")]
        {
            assert_delegated(&scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80"), setting]), &invocation);
        }

        // The runtime warns about the colour variables on stderr, with its process id.
        let both = [("CI", "1"), ("COLUMNS", "80"), ("FORCE_COLOR", "1"), ("NO_COLOR", "1")];

        assert_delegated(&scratch.run_with(&args, &both), &invocation);

        // A colour flag is Node's: `bin.ts` turns it into `NO_COLOR`.
        let flagged = ["cache", command, "--frobnicate", "--no-color"];

        assert_delegated(&scratch.run_with(&flagged, &[("CI", "1"), ("COLUMNS", "80")]), &flagged.join(" "));
    }
}

// ---- `vis cache hash` and `vis cache why` ---------------------------------------------------

#[test]
fn cache_hash_and_why_hand_a_token_they_do_not_declare_to_node() {
    let shapes: [&[&str]; 14] = [
        &["app:build", "--format=json", "app:other"],
        &["app:build", "--format", "json", "app:other"],
        &["app:build", "--frobnicate"],
        &["--frobnicate", "app:build"],
        &["app:build", "--formt", "json"],
        &["app:build", "extra"],
        &["app:build", "--format"],
        &["app:build", "--run="],
        &["app:build", "--run", "1", "--run", "2"],
        &["--", "app:build"],
        &["-5"],
        &["app:build", "--cwd", "."],
        &["app:build", "--debug"],
        &[],
    ];

    for command in ["hash", "why"] {
        for shape in shapes {
            let scratch = pnpm_root("cache-tolerant");
            let args: Vec<&str> = ["cache", command].into_iter().chain(shape.iter().copied()).collect();
            let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

            assert_delegated(&output, &args.join(" "));
            assert_eq!(stderr(&output), "", "{args:?}");
        }
    }
}

#[test]
fn cache_hash_and_why_leave_an_unknown_token_to_node_outside_the_context_they_answer_in() {
    for command in ["hash", "why"] {
        let scratch = pnpm_root("cache-tolerant-context");
        let args = ["cache", command, "app:build", "--frobnicate"];
        let invocation = args.join(" ");

        assert_delegated(&scratch.run_with(&args, &[("COLUMNS", "80")]), &invocation);
        assert_delegated(
            &scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80"), ("NODE_ENV", "test")]),
            &invocation,
        );

        let flagged = ["cache", command, "app:build", "--frobnicate", "--no-color"];

        assert_delegated(&scratch.run_with(&flagged, &[("CI", "1"), ("COLUMNS", "80")]), &flagged.join(" "));
    }
}

// ---- `vis cache list`, `vis cache size` and `vis cache verify` ------------------------------

#[test]
fn cache_list_and_size_reject_what_they_do_not_declare_in_nodes_words() {
    for command in ["list", "size"] {
        assert_cache_rejection(&["cache", command, "--frobnicate"], "Found unknown option \"--frobnicate\"\n");
        assert_cache_rejection(
            &["cache", command, "--scop", "all"],
            "Found unknown option \"--scop\", did you mean --scope?\nFound unknown argument \"all\"\n",
        );
        assert_cache_rejection(&["cache", command, "extra"], "Found unknown argument \"extra\"\n");
        assert_cache_rejection(
            &["cache", command, "--format", "json", "--frobnicate", "y"],
            "Found unknown option \"--frobnicate\"\nFound unknown argument \"y\"\n",
        );
    }

    assert_cache_rejection(
        &["cache", "list", "--type", "ai"],
        "Found unknown option \"--type\"\nFound unknown argument \"ai\"\n",
    );
    assert_cache_rejection(
        &["cache", "size", "--typ", "ai"],
        "Found unknown option \"--typ\", did you mean --type?\nFound unknown argument \"ai\"\n",
    );
}

#[test]
fn cache_list_and_size_hand_over_what_clap_rejects_and_node_accepts() {
    let shapes: [&[&str]; 7] = [
        &["list", "--format"],
        &["list", "--cache-dir="],
        &["list", "--format", "json", "--format", "table"],
        &["list", "--cwd", "."],
        &["size", "--frobnicate", "--debug"],
        &["size", "--frobnicate", "--"],
        &["size", "--type=nope", "--frobnicate"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("cache-inspect-value");
        let args: Vec<&str> = std::iter::once("cache").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}

#[test]
fn cache_list_and_size_leave_the_rejection_to_node_when_the_output_settings_are_not_the_default() {
    for command in ["list", "size"] {
        let scratch = pnpm_root("cache-inspect-context");
        let args = ["cache", command, "--frobnicate"];
        let invocation = args.join(" ");

        // Outside CI, off a terminal, Node's error is printed in the same words: it comes before the first-run warning.
        let outside_ci = scratch.run_without_node(&args, &[("COLUMNS", "80")]);

        assert_eq!(stderr(&outside_ci), "Found unknown option \"--frobnicate\"\n", "{invocation}");
        assert_eq!(outside_ci.status.code(), Some(1), "{invocation}");

        for setting in
            [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")]
        {
            assert_delegated(&scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80"), setting]), &invocation);
        }
    }
}

#[test]
fn cache_verify_hands_a_token_it_does_not_declare_to_node() {
    let shapes: [&[&str]; 10] = [
        &["app:build", "--frobnicate"],
        &["--frobnicate", "app:build"],
        &["app:build", "--formt", "json"],
        &["app:build", "extra"],
        &["app:build", "--format"],
        &["app:build", "--cache-dir="],
        &["app:build", "--format=json", "app:other"],
        &["--", "app:build"],
        &["app:build", "--cwd", "."],
        &[],
    ];

    for shape in shapes {
        let scratch = pnpm_root("cache-verify-tolerant");
        let args: Vec<&str> = ["cache", "verify"].into_iter().chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}

// ---- `vis hook list`, `vis hook uninstall` and `vis replay` ---------------------------------

fn join<'a>(command: &[&'a str], extra: &[&'a str]) -> Vec<&'a str> {
    command.iter().chain(extra).copied().collect()
}

#[test]
fn hook_list_uninstall_and_replay_reject_what_they_do_not_declare_in_nodes_words() {
    for command in [&["hook", "list"][..], &["hook", "uninstall"], &["replay"]] {
        let with = |extra: &[&'static str]| join(command, extra);

        assert_cache_rejection(&with(&["--frobnicate"]), "Found unknown option \"--frobnicate\"\n");
        assert_cache_rejection(&with(&["extra"]), "Found unknown argument \"extra\"\n");
        assert_cache_rejection(
            &with(&["--frobnicate", "y"]),
            "Found unknown option \"--frobnicate\"\nFound unknown argument \"y\"\n",
        );
    }

    for command in [&["hook", "list"][..], &["hook", "uninstall"]] {
        let with = |extra: &[&'static str]| join(command, extra);

        assert_cache_rejection(
            &with(&["--hooks-dri", ".githooks"]),
            "Found unknown option \"--hooks-dri\", did you mean --hooks-dir?\nFound unknown argument \".githooks\"\n",
        );
        assert_cache_rejection(&with(&["--hooks-dir", ".githooks", "extra"]), "Found unknown argument \"extra\"\n");
    }

    assert_cache_rejection(&["replay", "--lst"], "Found unknown option \"--lst\", did you mean --list?\n");
    assert_cache_rejection(
        &["replay", "--format", "json", "--frobnicate", "y"],
        "Found unknown option \"--frobnicate\"\nFound unknown argument \"y\"\n",
    );
}

#[test]
fn hook_list_uninstall_and_replay_hand_over_what_clap_rejects_and_node_accepts() {
    let shapes: [&[&str]; 21] = [
        &["hook", "list", "--hooks-dir"],
        &["hook", "list", "--hooks-dir="],
        &["hook", "list", "--hooks-dir=-x"],
        &["hook", "list", "--hooks-dir", "/abs"],
        &["hook", "list", "--hooks-dir", "123"],
        &["hook", "list", "--hooks-dir", "a", "--hooks-dir", "b"],
        &["hook", "list", "--cwd", "."],
        &["hook", "list", "--frobnicate", "--debug"],
        &["hook", "uninstall", "--hooks-dir"],
        &["hook", "uninstall", "--hooks-dir=-x"],
        &["hook", "uninstall", "--hooks-dir", "a", "--hooks-dir", "b"],
        &["hook", "uninstall", "--frobnicate", "--"],
        &["replay", "--format"],
        &["replay", "--task=-x"],
        &["replay", "--failed", "--failed"],
        &["replay", "--format", "yaml", "--frobnicate"],
        &["replay", "--cwd", "."],
        &["replay", "--frobnicate", "--debug"],
        &["hook", "list", "--frobnicate", "-dry-run"],
        &["hook", "uninstall", "--frobnicate", "-dry-run"],
        &["replay", "--frobnicate", "-dry-run"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("family-value");
        let output = scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &shape.join(" "));
        assert_eq!(stderr(&output), "", "{shape:?}");
    }
}

#[test]
fn hook_list_uninstall_and_replay_leave_the_rejection_to_node_when_the_output_settings_are_not_the_default() {
    for command in [&["hook", "list"][..], &["hook", "uninstall"], &["replay"]] {
        let scratch = pnpm_root("family-context");
        let args = join(command, &["--frobnicate"]);
        let invocation = args.join(" ");

        // Outside CI, off a terminal, Node's error is printed in the same words: it comes before the first-run warning.
        let outside_ci = scratch.run_without_node(&args, &[("COLUMNS", "80")]);

        assert_eq!(stderr(&outside_ci), "Found unknown option \"--frobnicate\"\n", "{invocation}");
        assert_eq!(outside_ci.status.code(), Some(1), "{invocation}");

        for setting in
            [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")]
        {
            assert_delegated(&scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80"), setting]), &invocation);
        }
    }
}

// ---- `vis implode` --------------------------------------------------------------------------

/// What the Node CLI prints for `vis implode <shape>` when the shape holds a token `implode` does not declare (stderr, no
/// stdout, exit 1). `__tests__/native/implode-parity.test.ts` runs both and compares.
fn assert_implode_rejection(shape: &[&str], expected: &str) {
    static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    let scratch = pnpm_root(&format!("implode-reject-{}", CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let args: Vec<&str> = std::iter::once("implode").chain(shape.iter().copied()).collect();
    let output = scratch.run_without_node(&args, &[("CI", "1")]);

    assert_eq!(stderr(&output), expected, "{args:?}");
    assert_eq!(stdout(&output), "", "{args:?}");
    assert_eq!(output.status.code(), Some(1), "{args:?}");
}

#[test]
fn implode_rejects_what_it_does_not_declare_in_nodes_words() {
    assert_implode_rejection(&["--frobnicate"], "Found unknown option \"--frobnicate\"\n");
    assert_implode_rejection(&["--ye"], "Found unknown option \"--ye\", did you mean --yes?\n");
    assert_implode_rejection(&["--yes", "extra"], "Found unknown argument \"extra\"\n");
    assert_implode_rejection(
        &["--frobnicate", "--yes"],
        "Found unknown option \"--frobnicate\"\nFound unknown option \"--yes\", did you mean --yes?\n",
    );
}

#[test]
fn implode_hands_over_what_clap_rejects_and_node_accepts() {
    let shapes: [&[&str]; 12] = [
        &["--yes", "--yes"],
        &["-y", "--yes"],
        &["-y="],
        &["-yx=y"],
        &["--force", "-dry-run"],
        &["--zz", "-a-b"],
        &["--yes=true"],
        &["--yes", "false"],
        &["--cwd", "."],
        &["--frobnicate", "--debug"],
        &["--frobnicate", "--no-color"],
        &["-yy"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("implode-value");
        let args: Vec<&str> = std::iter::once("implode").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}

#[test]
fn implode_leaves_the_rejection_to_node_outside_the_context_it_answers_in() {
    let scratch = pnpm_root("implode-context");
    let args = ["implode", "--frobnicate"];
    let invocation = args.join(" ");

    // `implode` is on the skip list of Node's first-run check, so outside CI it prints the same error as in CI.
    let outside_ci = scratch.run_without_node(&args, &[]);

    assert_eq!(stderr(&outside_ci), "Found unknown option \"--frobnicate\"\n");
    assert_eq!(outside_ci.status.code(), Some(1));

    for setting in [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")] {
        assert_delegated(&scratch.run_with(&args, &[("CI", "1"), setting]), &invocation);
        assert_delegated(&scratch.run_with(&args, &[setting]), &invocation);
    }
}

// ---- `vis ignore` ---------------------------------------------------------------------------

/// What the Node CLI prints for `vis ignore <shape>` when the shape holds a token `ignore` does not declare (stderr, no
/// stdout, exit 1). `__tests__/native/ignore-parity.test.ts` runs both and compares.
fn assert_ignore_rejection(shape: &[&str], expected: &str) {
    static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    let scratch = pnpm_root(&format!("ignore-reject-{}", CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let args: Vec<&str> = std::iter::once("ignore").chain(shape.iter().copied()).collect();
    let output = scratch.run_without_node(&args, &[("CI", "1"), ("COLUMNS", "80")]);

    assert_eq!(stderr(&output), expected, "{args:?}");
    assert_eq!(stdout(&output), "", "{args:?}");
    assert_eq!(output.status.code(), Some(1), "{args:?}");
    assert!(!scratch.project.join(".dockerignore").exists(), "{args:?} wrote a file");
}

#[test]
fn ignore_rejects_what_it_does_not_declare_in_nodes_words() {
    assert_ignore_rejection(&["--frobnicate"], "Found unknown option \"--frobnicate\"\n");
    assert_ignore_rejection(&["--jsn"], "Found unknown option \"--jsn\", did you mean --json?\n");
    assert_ignore_rejection(&["extra"], "Found unknown argument \"extra\"\n");
    assert_ignore_rejection(
        &["--write", "--targt", "npm"],
        "Found unknown option \"--targt\", did you mean --target?\nFound unknown argument \"npm\"\n",
    );
    assert_ignore_rejection(
        &["--target", "npm", "--frobnicate", "y"],
        "Found unknown option \"--frobnicate\"\nFound unknown argument \"y\"\n",
    );
}

#[test]
fn ignore_hands_over_what_clap_rejects_and_node_accepts() {
    let shapes: [&[&str]; 11] = [
        &["--json", "--json"],
        &["--target", "npm", "--target=slug"],
        &["--write=true"],
        &["--json", "false"],
        &["--target"],
        &["--target="],
        &["--target", "--write"],
        &["--target=bogus", "--frobnicate"],
        &["--cwd", "."],
        &["--frobnicate", "--debug"],
        &["--frobnicate", "--no-color"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("ignore-value");
        let args: Vec<&str> = std::iter::once("ignore").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
        assert!(!scratch.project.join(".dockerignore").exists(), "{args:?} wrote a file");
    }
}

#[test]
fn ignore_leaves_the_rejection_to_node_outside_the_context_it_answers_in() {
    let scratch = pnpm_root("ignore-context");
    let args = ["ignore", "--frobnicate"];
    let invocation = args.join(" ");

    // Outside CI, off a terminal, Node's error is printed in the same words: it comes before the first-run warning.
    let outside_ci = scratch.run_without_node(&args, &[("COLUMNS", "80")]);

    assert_eq!(stderr(&outside_ci), "Found unknown option \"--frobnicate\"\n");
    assert_eq!(outside_ci.status.code(), Some(1));

    for setting in [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")] {
        assert_delegated(&scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80"), setting]), &invocation);
        assert_delegated(&scratch.run_with(&args, &[("COLUMNS", "80"), setting]), &invocation);
    }

    scratch.write("vis.config.ts", "export default {};\n");
    assert_delegated(&scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]), &invocation);
    assert_delegated(&scratch.run_with(&args, &[("COLUMNS", "80")]), &invocation);
}

// ---- `vis run`, `vis exec` and `vis dlx` read their arguments with the manifest's tree ------

/// The run was handed to Node and nothing ran before it: the manager's stub prints on stdout, so any line before the
/// `NODE:` one would show a child that was started first.
fn assert_handed_over_before_anything_ran(output: &Output, invocation: &str) {
    assert_delegated(output, invocation);
    assert_eq!(stdout(output).trim_end().lines().count(), 1, "something ran first: {}", stdout(output));
    assert_eq!(stderr(output), "", "{invocation}");
}

#[test]
fn exec_hands_over_what_node_reads_before_it_starts_anything() {
    let shapes: [&[&str]; 14] = [
        // An option the command does not know before the command: Node reports the missing command.
        &["exec", "--frobnicate", "eslint"],
        &["exec", "--recursiv", "eslint"],
        &["exec", "-z", "eslint", "."],
        // A `multiple` option takes the command too, with a space or an `=`.
        &["exec", "-F", "eslint"],
        &["exec", "--filter=app", "eslint"],
        &["exec", "-r", "--filter", "eslint"],
        // A declared option the binary does not reproduce, before the command or after it.
        &["exec", "-v", "eslint"],
        &["exec", "--no-color", "eslint"],
        &["exec", "--debug", "eslint"],
        &["exec", "eslint", "-v"],
        &["exec", "eslint", "--no-color", "."],
        &["exec", "eslint", "--", "."],
        &["exec", "-r", "eslint", "--filter=a"],
        &["exec", "--parallel", "true", "eslint"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("exec-tree-handover");

        assert_handed_over_before_anything_ran(&scratch.run(shape), &shape.join(" "));
    }
}

#[test]
fn exec_passes_what_follows_the_command_to_the_manager_as_it_stands() {
    for (shape, printed) in [
        (&["exec", "eslint", "--fix", "src"][..], "PNPM:exec eslint --fix src\n"),
        (&["exec", "eslint", "--frobnicate", "-x", "--y=1", "-1"], "PNPM:exec eslint --frobnicate -x --y=1 -1\n"),
        (&["exec", "--", "eslint", "--fix"], "PNPM:exec eslint --fix\n"),
        (&["exec", "--", "--help"], "PNPM:exec --help\n"),
    ] {
        let scratch = pnpm_root("exec-tree-trailing");

        assert_eq!(stdout(&scratch.run(shape)), printed, "{shape:?}");
    }
}

#[test]
fn dlx_hands_over_what_node_reads_before_it_starts_anything() {
    let shapes: [&[&str]; 14] = [
        &["dlx", "--no-info", "--frobnicate", "cowsay", "hi"],
        &["dlx", "--no-info", "--no-inof", "cowsay"],
        &["dlx", "--no-info", "cowsay", "--frobnicate"],
        &["dlx", "--no-info", "cowsay", "hi", "--frobnicate", "bye"],
        &["dlx", "--no-info", "cowsay", "-x"],
        &["dlx", "--no-info", "--", "cowsay", "hi"],
        &["dlx", "--no-info", "cowsay", "--"],
        &["dlx", "--no-info", "cowsay", "--verbose"],
        &["dlx", "--no-info", "--no-color", "cowsay"],
        &["dlx", "--no-info", "cowsay", "--info"],
        &["dlx", "--no-info", "cowsay", "--yes=false"],
        &["dlx", "--no-info", "-sc", "echo"],
        &["dlx", "--no-info", "cowsay", "-s", "-s"],
        &["dlx", "--no-info", "cowsay", "-p", "x"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("dlx-tree-handover");
        let output = scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_handed_over_before_anything_ran(&output, &shape.join(" "));
    }
}

#[test]
fn dlx_reads_the_words_around_a_flag_as_one_list() {
    let scratch = pnpm_root("dlx-tree-words");
    let output =
        scratch.run_with(&["dlx", "--no-info", "cowsay", "hi", "-y", "there"], &[("CI", "1"), ("COLUMNS", "80")]);

    assert_eq!(stdout(&output), "PNPM:dlx cowsay hi there\n", "{}", stderr(&output));
}

#[test]
fn run_hands_over_what_the_handler_reads_before_it_starts_anything() {
    let shapes: [&[&str]; 13] = [
        &["run", "build", "--frobnicate"],
        &["run", "build", "--no-chache"],
        &["run", "build", "-x"],
        &["run", "--frobnicate", "build"],
        &["run", "build", "--no-cache", "--frobnicate"],
        &["run", "build", "--", "--reporter=verbose"],
        &["run", "build", "--"],
        &["run", "build", "extra"],
        &["run", "build", "--filter", "app"],
        &["run", "build", "--verbose"],
        &["run", "build", "--parallel", "2"],
        &["run", "build", "--cache"],
        &["run"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("run-tree-handover");

        scratch.write("packages/app/package.json", "{\"name\":\"app\",\"scripts\":{\"build\":\"echo built\"}}");

        let output = scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_handed_over_before_anything_ran(&output, &shape.join(" "));
    }
}

// ---- `vis secrets` --------------------------------------------------------------------------

/// `secrets` takes paths as its positional, so a token it does not declare is its handler's: the run is Node's, whole, and
/// the binary prints no error of its own. `__tests__/native/secrets-parity.test.ts` runs both and compares.
#[test]
fn secrets_hands_a_token_it_does_not_declare_to_node() {
    let shapes: [&[&str]; 12] = [
        &["--quiet", "--frobnicate"],
        &["--format", "json", "--quite"],
        &["--quiet", "extra"],
        &["--quiet", "--"],
        &["--quiet", "--quiet"],
        &["--format"],
        &["--quiet=true"],
        &["--quiet", "-q"],
        &["--format", "json", "--cwd", "."],
        &["--format", "json", "--baseline="],
        &["--quiet", "--frobnicate", "-dry-run"],
        &["--format", "csv", "--frobnicate"],
    ];

    for shape in shapes {
        let scratch = secrets_root("secrets-tolerant");
        let args: Vec<&str> = std::iter::once("secrets").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &args.join(" "));
        assert_eq!(stderr(&output), "", "{args:?}");
    }

    // The same root answers the shapes the binary reproduces, so the hand-overs above are the tree's decision.
    for shape in [&["--quiet"][..], &["--format", "json"], &["--format=sarif", "--quiet"]] {
        let scratch = secrets_root("secrets-answered");
        let args: Vec<&str> = std::iter::once("secrets").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert!(!stdout(&output).contains("NODE:"), "{args:?} was delegated: {}", stdout(&output));
    }
}

/// A pnpm root whose Node entry has the scanner's ruleset above it, which the native `secrets` needs to answer.
fn secrets_root(tag: &str) -> Scratch {
    let scratch = pnpm_root(tag);
    let package = scratch.base.join("node_modules").join("@visulima").join("secret-scanner").join("data");

    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("ruleset.json"), "{\"rules\":[]}").unwrap();
    std::fs::create_dir_all(scratch.base.join("dist")).unwrap();
    std::fs::write(scratch.base.join("dist").join("bin.js"), "").unwrap();

    scratch
}

// ---- `vis install` and `vis add` -------------------------------------------------------------

/// What the stub package manager prints when the binary runs it (an install with `--offline` and an add with
/// `--no-marshall-check` ask no registry, so no `HOME` or network is needed).
fn manager_ran(output: &Output, invocation: &str) {
    let text = stdout(output);

    assert!(text.contains("PNPM:"), "{invocation}: the manager did not run: {text} {}", stderr(output));
    assert!(!text.contains("NODE:"), "{invocation}: handed to Node: {text}");
}

#[test]
fn install_and_add_answer_what_they_declare_and_hand_the_rest_to_node() {
    let answered: [&[&str]; 6] = [
        &["install", "--offline"],
        &["install", "--offline", "-D", "--filter=a", "--filter=b"],
        &["install", "--offline", "-F", "app", "-r"],
        &["add", "react", "--no-marshall-check", "-D", "lodash@4"],
        &["add", "react", "--no-marshall-check", "-F", "app", "--filter=lib"],
        &["add", "react", "--no-marshall-check", "--no-socket-check", "--run-scripts"],
    ];

    for shape in answered {
        let scratch = pnpm_root("install-add-answered");
        let output = scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]);

        manager_ran(&output, &shape.join(" "));
    }
}

#[test]
fn install_and_add_hand_a_token_they_do_not_declare_to_node() {
    // Both take a positional, so what they do not declare is their handler's: Node answers, whatever the token looks like,
    // and the binary prints nothing and starts no manager first.
    let shapes: [&[&str]; 26] = [
        &["install", "--offline", "--frobnicate"],
        &["install", "--frobnicate", "--offline"],
        &["install", "--offline", "--forse"],
        &["install", "--offline", "-x"],
        &["install", "--offline", "-5"],
        &["install", "--offline", "--"],
        &["install", "--offline", "extra"],
        &["install", "--offline", "-F", "app", "extra"],
        &["install", "--offline", "--filter=a", "extra"],
        &["install", "--offline", "--exact"],
        &["install", "--offline", "--optional"],
        &["install", "--offline", "--installer", "npm"],
        &["install", "--offline", "--cwd", "."],
        &["install", "--offline", "-Df"],
        &["install", "--offline", "--force", "-f"],
        &["install", "--offline", "-D", "-P"],
        &["add", "react", "--no-marshall-check", "--frobnicate"],
        &["add", "--frobnicate", "react", "--no-marshall-check"],
        &["add", "react", "--no-marshall-check", "--exat"],
        &["add", "react", "--no-marshall-check", "-x"],
        &["add", "react", "--no-marshall-check", "-5"],
        &["add", "-react", "--no-marshall-check"],
        &["add", "react", "--no-marshall-check", "--to", "web"],
        &["add", "react", "--no-marshall-check", "--marshall-check"],
        &["add", "react", "--no-marshall-check", "-F", "app", "lodash"],
        &["add", "react", "--no-marshall-check", "--filter="],
    ];

    for shape in shapes {
        let scratch = pnpm_root("install-add-handed");
        let output = scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_delegated(&output, &shape.join(" "));
        assert!(!stdout(&output).contains("PNPM:"), "{shape:?}");
        assert_eq!(stderr(&output), "", "{shape:?}");
    }
}

#[test]
fn install_and_add_leave_even_a_plain_run_to_node_outside_the_context_they_answer_in() {
    for shape in [&["install", "--offline"][..], &["add", "react", "--no-marshall-check"]] {
        let scratch = pnpm_root("install-add-context");
        let invocation = shape.join(" ");

        manager_ran(&scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80")]), &invocation);

        assert_delegated(&scratch.run_with(shape, &[("COLUMNS", "80")]), &invocation);

        for setting in
            [("NODE_ENV", "test"), ("DEBUG", "1"), ("PAIL_LOG_LEVEL", "error"), ("CEREBRO_OUTPUT_LEVEL", "16")]
        {
            assert_delegated(&scratch.run_with(shape, &[("CI", "1"), ("COLUMNS", "80"), setting]), &invocation);
        }
    }
}

#[test]
fn list_rejects_an_unknown_token_next_to_an_inline_value_of_a_multiple_option_in_nodes_words() {
    assert_cache_rejection(
        &["list", "--bogus", "--tag=a"],
        "Found unknown option \"--bogus\"\nFound unknown option \"--tag=a\", did you mean --tag?\n",
    );
    assert_cache_rejection(
        &["list", "word", "--tag=a"],
        "Found unknown argument \"word\"\nFound unknown option \"--tag=a\", did you mean --tag?\n",
    );
}

// ---- `vis check` ----------------------------------------------------------------------------

/// `check` takes packages as its positional, so a token it does not declare is its handler's: the run is Node's, whole,
/// before any request, and the binary prints no error of its own. `__tests__/native/check-parity.test.ts` runs both and
/// compares.
#[test]
fn check_hands_a_token_it_does_not_declare_to_node() {
    let shapes: [&[&str]; 14] = [
        &["--frobnicate"],
        &["--formt", "json"],
        &["react", "--frobnicate"],
        &["--frobnicate", "react"],
        &["--format", "json", "--cwd", "."],
        &["-D", "--dev"],
        &["--format", "json", "--format", "table"],
        &["--exclude", "a", "react"],
        &["--exit-code=false"],
        &["--include=a", "b"],
        &["--format", "minimal", "-y="],
        &["--format", "minimal", "--", "react"],
        &["--ai"],
        &["--dev", "--prod"],
    ];

    for shape in shapes {
        for command in ["check", "c", "outdated"] {
            let scratch = pnpm_root("check-tolerant");
            let args: Vec<&str> = std::iter::once(command).chain(shape.iter().copied()).collect();
            let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

            assert_delegated(&output, &args.join(" "));
            assert_eq!(stderr(&output), "", "{args:?}");
        }
    }
}

/// What the tree reads the way Node does is answered: no catalog in the root, so no request.
#[test]
fn check_answers_the_shapes_the_tree_reads_as_node_does() {
    let shapes: [&[&str]; 6] = [
        &["--format=json"],
        &["--target=patch", "--no-security"],
        &["-t", "minor", "react", "lodash"],
        &["--exclude", "a", "--exclude", "b", "--include", "c"],
        &["-D", "--exit-code"],
        &["react", "lodash", "--prerelease"],
    ];

    for shape in shapes {
        let scratch = pnpm_root("check-answered");
        let args: Vec<&str> = std::iter::once("check").chain(shape.iter().copied()).collect();
        let output = scratch.run_with(&args, &[("CI", "1"), ("COLUMNS", "80")]);

        assert_eq!(stdout(&output), "No catalogs found.\n", "{args:?}");
        assert_eq!(output.status.code(), Some(0), "{args:?}");
    }
}
