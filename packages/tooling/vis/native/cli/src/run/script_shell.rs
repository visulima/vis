//! Whether npm's `script-shell` setting is certainly unset, so a task runs under `/bin/sh` as it does in Node.
//!
//! Node asks `npm_config_script_shell`, then the files and variables npm reads (`readScriptShellFromNpmConfig` in
//! `task-runner/src/npm-script-shell.ts`), then `npm config get script-shell`. This module reads the same files at
//! the same places and answers only one thing: that none of them, and no `npm_config_*` variable, names
//! `script-shell` or any setting that moves the files (`global`, `globalconfig`, `location`, `prefix`,
//! `userconfig`). Every line it is not sure to read the way npm does, every file it cannot read, an npm it does not
//! know and a `PREFIX` or `DESTDIR` in the environment make it say "not sure", and the run goes to Node.
//!
//! Only keys are judged: a value (an `${NPM_TOKEN}` in an auth line, say) changes nothing here.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The keys that set the shell or decide which files npm reads.
const WATCHED_KEYS: [&str; 6] = ["script-shell", "global", "globalconfig", "location", "prefix", "userconfig"];

/// npm majors whose config loader `npm-script-shell.ts` mirrors.
const SUPPORTED_NPM_MAJORS: [u64; 2] = [10, 11];

/// The name of an `npm_config_*` variable as npm's environment layer reads it, `None` for any other variable.
fn variable_key(name: &str) -> Option<String> {
    let prefix = name.get(..11)?;

    if !prefix.eq_ignore_ascii_case("npm_config_") {
        return None;
    }

    let rest = &name[11..];

    // `npm_config_//registry/:_authToken` keeps its name as it is.
    if rest.starts_with("//") {
        return Some(rest.to_owned());
    }

    // Every `_` but a leading one is a `-`, and the name is lower-cased.
    let mut key = String::with_capacity(rest.len());

    for (index, c) in rest.chars().enumerate() {
        key.push(if c == '_' && index > 0 { '-' } else { c.to_ascii_lowercase() });
    }

    Some(key)
}

/// Whether the environment holds no `npm_config_*` variable with a watched key and a value. Any variable whose name or
/// value is not text counts as one.
fn environment_is_clear(variables: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> bool {
    variables.into_iter().all(|(name, value)| {
        let Some(name) = name.to_str() else { return false };
        let Some(key) = variable_key(name) else { return true };

        value.is_empty() || !WATCHED_KEYS.contains(&key.as_str())
    })
}

/// The key of one npmrc line as the `ini` parser reads it, or `Err` where this module is not sure: a quoted key, a
/// backslash, a `${` expansion. `Ok(None)` for a line that holds no entry.
fn line_key(line: &str) -> Result<Option<String>, ()> {
    if line.is_empty() || line.trim_start().starts_with(['#', ';']) {
        return Ok(None);
    }

    // A section header nests the keys below it.
    if line.starts_with('[') && line.trim_end().ends_with(']') {
        return Err(());
    }

    // `^([^=]+)(=(.*))?$`: a line that starts with `=` holds no entry.
    let raw = line.split('=').next().unwrap_or_default();

    if raw.is_empty() {
        return Ok(None);
    }

    let key = raw.trim();

    if key.starts_with(['"', '\'']) || key.contains('\\') || key.contains("${") {
        return Err(());
    }

    // An unquoted key ends at a comment character.
    let key = key.split(['#', ';']).next().unwrap_or_default().trim();
    let key = key.strip_suffix("[]").filter(|stripped| !stripped.is_empty()).unwrap_or(key);

    Ok(Some(key.to_ascii_lowercase().replace('_', "-")))
}

/// Whether the npmrc at `path` certainly sets no watched key: it is missing, or it is UTF-8 text without a byte order
/// mark, a section, or a line whose key this module cannot read or is watched.
fn file_is_clear(path: &Path) -> bool {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => return matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    };
    let Ok(text) = String::from_utf8(bytes) else { return false };

    if text.starts_with('\u{feff}') {
        return false;
    }

    text.split(['\n', '\r']).all(|line| match line_key(line) {
        Ok(None) => true,
        Ok(Some(key)) => !WATCHED_KEYS.contains(&key.as_str()),
        Err(()) => false,
    })
}

/// The first executable called `name` on `path`, as `execvp` finds it. `None` when an entry is empty (the current
/// directory) or nothing is found.
fn find_executable(name: &str, path: &str) -> Option<PathBuf> {
    for directory in path.split(':') {
        if directory.is_empty() {
            return None;
        }

        let candidate = Path::new(directory).join(name);

        if candidate.is_file() && is_executable(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// `access(path, X_OK)`.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(text) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };

    // SAFETY: `text` is a NUL-terminated path that lives for the call.
    unsafe { libc::access(text.as_ptr(), libc::X_OK) == 0 }
}

/// The npm package a plain `npm` call runs and the directory above the `node` it runs under, or `None` for a shim, a
/// wrapper or an npm major this module does not know.
fn locate_npm(path: &str) -> Option<(PathBuf, PathBuf)> {
    let entry = fs::canonicalize(find_executable("npm", path)?).ok()?;

    if entry.file_name()? != "npm-cli.js" || entry.parent()?.file_name()? != "bin" {
        return None;
    }

    let package = entry.parent()?.parent()?.to_path_buf();
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(package.join("package.json")).ok()?).ok()?;
    let version = manifest.get("version")?.as_str()?;
    let major: u64 = version.split('.').next()?.parse().ok()?;

    if manifest.get("name")?.as_str()? != "npm" || !SUPPORTED_NPM_MAJORS.contains(&major) {
        return None;
    }

    // npm starts with `#!/usr/bin/env node`: the first `node` on `PATH`, links resolved.
    let node = fs::canonicalize(find_executable("node", path)?).ok()?;

    Some((package, node.parent()?.parent()?.to_path_buf()))
}

/// The directory npm treats as the project: the nearest one at or above `cwd` holding a `package.json` or a
/// `node_modules`. `None` when a `package.json` above it declares workspaces, or cannot be read as JSON.
fn local_prefix(cwd: &Path) -> Option<PathBuf> {
    let mut found: Option<PathBuf> = None;

    for directory in cwd.ancestors() {
        let manifest = directory.join("package.json");
        let has_manifest = manifest.is_file();

        if found.is_none() {
            if has_manifest || directory.join("node_modules").is_dir() {
                found = Some(directory.to_path_buf());
            }
        } else if has_manifest {
            let content: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).ok()?).ok()?;

            if content.get("workspaces").is_some_and(crate::js::is_truthy) {
                return None;
            }
        }
    }

    Some(found.unwrap_or_else(|| cwd.to_path_buf()))
}

/// Whether `script-shell` is certainly unset for a task started from `cwd` with this process's environment.
pub(super) fn is_certainly_unset(cwd: &Path) -> bool {
    if !environment_is_clear(env::vars_os()) {
        return false;
    }

    // The default global prefix follows these; the reader does not.
    if env::var_os("PREFIX").is_some() || env::var_os("DESTDIR").is_some() {
        return false;
    }

    let Some(home) = env::var("HOME").ok().filter(|home| !home.is_empty()) else { return false };
    let Some(path) = env::var("PATH").ok() else { return false };
    let Some((npm, node_prefix)) = locate_npm(&path) else { return false };
    let Some(project_directory) = local_prefix(cwd) else { return false };

    let builtin = npm.join("npmrc");
    let user = Path::new(&home).join(".npmrc");
    let global = node_prefix.join("etc").join("npmrc");
    // npm never loads a project file that is also the user file.
    let project = Some(project_directory.join(".npmrc")).filter(|project| *project != user);
    let files: Vec<&PathBuf> =
        [Some(&builtin), project.as_ref(), Some(&user), Some(&global)].into_iter().flatten().collect();

    // npm refuses to load one file as two layers and fails the whole command.
    let distinct = files.iter().enumerate().all(|(index, file)| !files[..index].contains(file));

    distinct && files.iter().all(|file| file_is_clear(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn variables(pairs: &[(&str, &str)]) -> impl Iterator<Item = (OsString, OsString)> {
        pairs.iter().map(|(name, value)| (OsString::from(name), OsString::from(value))).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn a_variable_counts_in_any_case_and_spelling_npm_reads() {
        assert!(environment_is_clear(variables(&[("PATH", "/bin"), ("npm_config_registry", "x")])));
        assert!(environment_is_clear(variables(&[("npm_config_script_shell", "")])));
        assert!(!environment_is_clear(variables(&[("npm_config_script_shell", "/bin/bash")])));
        assert!(!environment_is_clear(variables(&[("NPM_CONFIG_SCRIPT_SHELL", "/bin/bash")])));
        assert!(!environment_is_clear(variables(&[("npm_config_script-shell", "/bin/bash")])));
        assert!(!environment_is_clear(variables(&[("npm_config_userconfig", "/x")])));
        assert!(!environment_is_clear(variables(&[("npm_config_prefix", "/x")])));
        assert!(!environment_is_clear(variables(&[("npm_config_global", "true")])));
        assert!(environment_is_clear(variables(&[("npm_config_//registry/:_authToken", "x")])));
    }

    #[test]
    fn keys_are_read_like_the_ini_parser_reads_them() {
        assert_eq!(line_key(""), Ok(None));
        assert_eq!(line_key("# script-shell=/bin/bash"), Ok(None));
        assert_eq!(line_key("  ; comment"), Ok(None));
        assert_eq!(line_key("=x"), Ok(None));
        assert_eq!(line_key("registry=https://example.test"), Ok(Some("registry".to_owned())));
        assert_eq!(line_key("//registry/:_authToken=${NPM_TOKEN}"), Ok(Some("//registry/:-authtoken".to_owned())));
        assert_eq!(line_key("script-shell=/bin/bash"), Ok(Some("script-shell".to_owned())));
        assert_eq!(line_key("Script_Shell = /bin/bash"), Ok(Some("script-shell".to_owned())));
        assert_eq!(line_key("script-shell[]=a"), Ok(Some("script-shell".to_owned())));
        assert_eq!(line_key("script-shell ;comment=x"), Ok(Some("script-shell".to_owned())));
        assert_eq!(line_key("[section]"), Err(()));
        assert_eq!(line_key("\"script-shell\"=x"), Err(()));
        assert_eq!(line_key("a\\b=x"), Err(()));
        assert_eq!(line_key("${KEY}=x"), Err(()));
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = env::temp_dir().join(format!("vis-script-shell-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("scratch");

        directory
    }

    #[test]
    fn a_file_is_clear_only_when_it_names_no_watched_key() {
        let directory = scratch("files");
        let file = directory.join(".npmrc");

        assert!(file_is_clear(&file), "a missing file");

        for (content, clear) in [
            ("registry=https://example.test\n//registry/:_authToken=${NPM_TOKEN}\n", true),
            ("save-exact=true\r\n# script-shell=/bin/bash\r\n", true),
            ("script-shell=/bin/bash\n", false),
            ("userconfig=/elsewhere\n", false),
            ("globalconfig=/elsewhere\n", false),
            ("prefix=/opt\n", false),
            ("location=global\n", false),
            ("[section]\nregistry=x\n", false),
            ("\u{feff}registry=x\n", false),
        ] {
            fs::write(&file, content).expect("write");
            assert_eq!(file_is_clear(&file), clear, "{content:?}");
        }

        fs::write(&file, [0xff, 0xfe]).expect("write");
        assert!(!file_is_clear(&file), "not UTF-8");

        fs::remove_file(&file).expect("remove");
        fs::create_dir(&file).expect("a directory in its place");
        assert!(!file_is_clear(&file), "unreadable");
    }

    #[test]
    fn a_workspaces_manifest_above_the_project_is_not_followed() {
        let directory = scratch("prefix");
        let project = directory.join("packages/p");

        fs::create_dir_all(&project).expect("project");
        fs::write(project.join("package.json"), "{}").expect("manifest");

        assert_eq!(local_prefix(&project), Some(project.clone()));

        fs::write(directory.join("package.json"), r#"{"workspaces":["packages/*"]}"#).expect("root manifest");
        assert_eq!(local_prefix(&project), None);

        fs::write(directory.join("package.json"), r#"{"workspaces":false}"#).expect("root manifest");
        assert_eq!(local_prefix(&project), Some(project.clone()));

        fs::write(directory.join("package.json"), "not json").expect("root manifest");
        assert_eq!(local_prefix(&project), None);
    }
}
