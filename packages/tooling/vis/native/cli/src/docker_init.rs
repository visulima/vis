//! `vis docker init [path] [--dry-run] [--force] [--focus <name>] [--node <version>]` — the native fast path.
//!
//! The Node handler (`initExecute` in `src/commands/docker/handler.ts`) fills a static template from the package
//! manager of the workspace root (`detectPackageManager`), the first name of `--focus` and `--node`, then either prints
//! it (`--dry-run`) or creates the file. This module prints and writes the same bytes, with the same log blocks.
//!
//! Everything is decided before the first write, and the run goes to Node, before anything is printed or written,
//! whenever one of these holds:
//!
//! - the arguments are anything but the flags above, each at most once, with plain values and at most one plain path;
//! - the context is not the one the other read-only commands answer (see [`crate::docker`]);
//! - the file exists and `--force` is not given while stdin is a terminal (Node asks whether to overwrite), or the
//!   target is a symbolic link, a directory or a file in a directory that is missing;
//! - the path in the output is not plain ASCII, or the colour of the Node CLI cannot be told (the closing hint is dimmed).
//!
//! The handler prints through the plain `logger` of the toolbox: the info lines go to stdout and the error line to
//! stderr, with no header, and `--dry-run` writes the template to stdout as it is.
//!
//! The one write is the file itself; a write that fails is Node's to report, and nothing else has changed by then.

use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

use crate::cache::flags::{split, take_value};
use crate::docker::{docker_context, plain_value, Context};
use crate::output::{write_stdout, write_streams};
use crate::term::{piped_stdout_colour_level, Style};
use crate::text::is_ascii_printable;

/// The lockfiles of each manager in the order `detectPackageManager` looks for them: aube, bun, npm, pnpm, yarn.
const LOCKFILES: [(&str, &[&str]); 5] = [
    ("aube", &["aube-lock.yaml"]),
    ("bun", &["bun.lock", "bun.lockb"]),
    ("npm", &["npm-shrinkwrap.json", "package-lock.json"]),
    ("pnpm", &["pnpm-lock.yaml"]),
    ("yarn", &["yarn.lock"]),
];

/// What the arguments ask for.
#[derive(Default)]
struct Request<'a> {
    path: Option<&'a str>,
    dry_run: bool,
    force: bool,
    focus: Option<&'a str>,
    node: Option<&'a str>,
}

/// The flags of [`Request`], or `None` for any other shape (a flag Node's parser reads differently, a repeated one,
/// an empty or dash-led value, a second positional).
fn parse(args: &[String]) -> Option<Request<'_>> {
    let mut request = Request::default();
    let mut tokens = args.iter().skip(2);

    while let Some(token) = tokens.next() {
        let (name, inline) = split(token);

        match (name, inline) {
            ("--dry-run", None) if !request.dry_run => request.dry_run = true,
            ("--force", None) if !request.force => request.force = true,
            ("--focus", _) => take_value(&mut request.focus, inline, &mut tokens)?,
            ("--node", _) => take_value(&mut request.node, inline, &mut tokens)?,
            _ if token.starts_with('-') || request.path.is_some() => return None,
            _ => request.path = Some(token),
        }
    }

    Some(request)
}

/// The generated Dockerfile (`generateDockerfile`).
fn dockerfile(manager: &str, focus: Option<&str>, node_version: &str) -> Option<String> {
    let (base, build, install): (&[&str], String, &str) = match manager {
        "aube" => (
            &["RUN corepack enable"],
            focus.map_or_else(|| "RUN aube run build".to_owned(), |name| format!("RUN aube run --filter {name} build")),
            "RUN aube install --frozen-lockfile",
        ),
        "bun" => (
            &["RUN npm install -g bun"],
            focus.map_or_else(|| "RUN bun run build".to_owned(), |name| format!("RUN bun run --filter {name} build")),
            "RUN --mount=type=cache,target=/root/.bun/install/cache bun install --frozen-lockfile",
        ),
        "npm" => (
            &[],
            focus
                .map_or_else(|| "RUN npm run build".to_owned(), |name| format!("RUN npm run build --workspace {name}")),
            "RUN --mount=type=cache,target=/root/.npm npm ci",
        ),
        "pnpm" => (
            &["ENV PNPM_HOME=/pnpm", "ENV PATH=$PNPM_HOME:$PATH", "RUN corepack enable"],
            focus.map_or_else(|| "RUN pnpm build".to_owned(), |name| format!("RUN pnpm --filter {name} build")),
            "RUN --mount=type=cache,id=pnpm,target=/pnpm/store pnpm install --frozen-lockfile",
        ),
        "yarn" => (
            &["RUN corepack enable"],
            focus.map_or_else(|| "RUN yarn build".to_owned(), |name| format!("RUN yarn workspace {name} build")),
            "RUN yarn install --immutable",
        ),
        _ => return None,
    };
    let focus_comment = focus.map_or_else(String::new, |name| format!(" --focus={name}"));
    let mut lines: Vec<String> = vec![
        "# syntax=docker/dockerfile:1".to_owned(),
        String::new(),
        "# Generated by 'vis docker init'. Before building, scaffold the context:".to_owned(),
        format!("#   vis docker scaffold{focus_comment} --include-sources"),
        "# then build with BuildKit enabled (DOCKER_BUILDKIT=1).".to_owned(),
        String::new(),
        format!("FROM node:{node_version}-slim AS base"),
        "WORKDIR /app".to_owned(),
    ];

    lines.extend(base.iter().map(|line| (*line).to_owned()));
    lines.extend([
        String::new(),
        "# --- install dependencies from the scaffolded manifests only ---".to_owned(),
        "FROM base AS deps".to_owned(),
        "COPY .vis/docker/workspace/ ./".to_owned(),
        install.to_owned(),
        String::new(),
        "# --- build the focus project, then drop unfocused workspace projects ---".to_owned(),
        "FROM deps AS build".to_owned(),
        "COPY .vis/docker/sources/ ./".to_owned(),
        build,
        "RUN npx vis docker prune --context=.vis/docker".to_owned(),
        String::new(),
        "# --- minimal runtime image ---".to_owned(),
        format!("FROM node:{node_version}-slim AS runtime"),
        "WORKDIR /app".to_owned(),
        "ENV NODE_ENV=production".to_owned(),
        "COPY --from=build /app ./".to_owned(),
        "USER node".to_owned(),
        "# TODO: point this at your app's entrypoint".to_owned(),
        "CMD [\"node\", \"index.js\"]".to_owned(),
        String::new(),
    ]);

    Some(lines.join("\n"))
}

/// `detectPackageManager(root)?.manager ?? "npm"`: the first manager, in table order, with a lockfile in `root`.
fn detect_manager(root: &Path) -> &'static str {
    LOCKFILES
        .iter()
        .find(|(_, files)| files.iter().any(|file| root.join(file).exists()))
        .map_or("npm", |(manager, _)| manager)
}

/// `join(root, requested)` for a path made of plain segments, or `requested` itself when it is absolute: `None` for a
/// path `join` would normalise (an empty, `.` or `..` segment other than a leading `./`).
fn output_path(root: &Path, requested: &str) -> Option<PathBuf> {
    let absolute = requested.starts_with('/');
    let relative = requested.strip_prefix("./").unwrap_or(requested);
    let body = if absolute { &requested[1..] } else { relative };

    if body.is_empty() || body.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..") {
        return None;
    }

    Some(if absolute { PathBuf::from(requested) } else { root.join(relative) })
}

/// The `focus` Node picks: the first non-blank name of a comma-separated list.
fn first_focus(value: Option<&str>) -> Option<&str> {
    value?.split(',').map(str::trim).find(|name| !name.is_empty())
}

/// What the run prints and writes, decided before anything is done.
struct Plan {
    stdout: String,
    stderr: String,
    exit_code: i32,
    /// The file to create or overwrite, with its content.
    write: Option<(PathBuf, String)>,
}

fn plan(args: &[String]) -> Option<Plan> {
    let request = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let Context { root, .. } = docker_context(&cwd)?;

    for value in [request.focus, request.node].into_iter().flatten() {
        if !plain_value(value) {
            return None;
        }
    }

    if let Some(path) = request.path {
        if !path.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'.' | b'/' | b'_')) {
            return None;
        }
    }

    let focus = first_focus(request.focus);
    let content = dockerfile(detect_manager(&root), focus, request.node.unwrap_or("22"))?;

    // `--dry-run` prints the template as it is.
    if request.dry_run {
        return Some(Plan { stdout: content, stderr: String::new(), exit_code: 0, write: None });
    }

    let out_path = output_path(&root, request.path.unwrap_or("Dockerfile"))?;
    // `console.log` formats a `%` in its first argument.
    let shown = out_path.to_str().filter(|shown| is_ascii_printable(shown) && !shown.contains('%'))?;

    match fs::symlink_metadata(&out_path) {
        Ok(metadata) if !metadata.is_file() => return None,
        Err(error) if error.kind() != io::ErrorKind::NotFound => return None,
        Ok(_) if !request.force => {
            // Node asks whether to overwrite on a terminal and refuses otherwise.
            if io::stdin().is_terminal() {
                return None;
            }

            return Some(Plan {
                stdout: String::new(),
                stderr: format!("{shown} already exists. Re-run with --force to overwrite.\n"),
                exit_code: 1,
                write: None,
            });
        }
        _ => {}
    }

    if !out_path.parent().is_some_and(Path::is_dir) {
        return None;
    }

    // The closing hint is dimmed when the colour of the Node CLI is on.
    let style = Style { colour: piped_stdout_colour_level(args)? > 0 };
    let stdout = format!(
        "Created {shown} (package manager: {}).\n{}\n",
        detect_manager(&root),
        style.dim(&format!(
            "Next: vis docker scaffold{} --include-sources, then DOCKER_BUILDKIT=1 docker build .",
            focus.map_or_else(String::new, |name| format!(" --focus={name}"))
        ))
    );

    Some(Plan { stdout, stderr: String::new(), exit_code: 0, write: Some((out_path, content)) })
}

/// Answers `vis docker init` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(plan) = plan(args) else {
        crate::process::delegate_because(
            "a `docker init` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    if let Some((path, content)) = &plan.write {
        // Node's `writeFile`: created with the default mode, or truncated in place.
        if OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
            .is_err()
        {
            crate::process::delegate_because(
                "the Dockerfile could not be written, which only Node reports",
                crate::process::Kind::Parity,
                raw_args,
            );
        }
    }

    if plan.stderr.is_empty() && plan.write.is_none() {
        write_stdout("docker init", "the Dockerfile", &plan.stdout);
    } else {
        write_streams("docker init", &plan.stdout, &plan.stderr);
    }

    exit(plan.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        ["docker", "init"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_flags_are_read_once_and_anything_else_is_nodes() {
        let owned = words(&["--focus=app", "--node", "24", "--dry-run", "out/Dockerfile"]);
        let request = parse(&owned).expect("a native shape");

        assert_eq!(
            (request.focus, request.node, request.dry_run, request.path),
            (Some("app"), Some("24"), true, Some("out/Dockerfile"))
        );

        for rejected in [
            &["--dry-run", "--dry-run"][..],
            &["--force=false"],
            &["--no-force"],
            &["--focus"],
            &["--focus="],
            &["--node=-1"],
            &["--node=1", "--node=2"],
            &["a", "b"],
            &["--unknown"],
            &["-f"],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn the_focus_is_the_first_name_of_the_list() {
        assert_eq!(first_focus(Some(" ,a, b")), Some("a"));
        assert_eq!(first_focus(Some(" , ")), None);
        assert_eq!(first_focus(None), None);
    }

    #[test]
    fn a_path_is_joined_when_it_is_plain() {
        let root = Path::new("/ws");

        assert_eq!(output_path(root, "Dockerfile"), Some(PathBuf::from("/ws/Dockerfile")));
        assert_eq!(output_path(root, "./a/Dockerfile"), Some(PathBuf::from("/ws/a/Dockerfile")));
        assert_eq!(output_path(root, "/abs/Dockerfile"), Some(PathBuf::from("/abs/Dockerfile")));

        for rejected in ["", "a//b", "a/../b", "a/", "../x", "./", "/", "a/./b"] {
            assert_eq!(output_path(root, rejected), None, "{rejected:?}");
        }
    }

    #[test]
    fn the_template_follows_the_manager_and_the_focus() {
        let pnpm = dockerfile("pnpm", Some("app"), "22").expect("pnpm");

        assert!(pnpm.starts_with("# syntax=docker/dockerfile:1\n\n# Generated by 'vis docker init'."));
        assert!(pnpm.contains("#   vis docker scaffold --focus=app --include-sources\n"));
        assert!(pnpm.contains("ENV PNPM_HOME=/pnpm\nENV PATH=$PNPM_HOME:$PATH\nRUN corepack enable\n"));
        assert!(pnpm.contains("RUN pnpm --filter app build\n"));
        assert!(pnpm.ends_with("CMD [\"node\", \"index.js\"]\n"));
        assert!(dockerfile("npm", None, "24").expect("npm").contains("RUN npm run build\n"));
        assert!(dockerfile("yarn", Some("a"), "22").expect("yarn").contains("RUN yarn workspace a build\n"));
        assert!(dockerfile("npm", None, "24").expect("npm").contains("FROM node:24-slim AS base\n"));
        assert!(dockerfile("other", None, "22").is_none());
    }
}
