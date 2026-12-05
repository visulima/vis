//! What Node decides about the package manager before it looks at a lockfile: the installer chosen from the
//! environment, a `packageManager` pin in an ancestor, and Corepack. The native commands leave the run to Node when
//! any of these applies, because the manager they would pick from the lockfile could differ; `install` and `add`
//! instead start the manager as Node does for a pin they reproduce ([`start_for`]).

use std::env;
use std::fs;
use std::path::Path;

/// Node picks the installer from `VIS_INSTALLER` and from `aube` on PATH before it looks at
/// lockfiles, so a native choice from the lockfile would differ.
pub(crate) fn installer_selected_by_environment() -> bool {
    env::var_os("VIS_INSTALLER").is_some() || env::var_os("VIS_RUNTIME").is_some() || binary_on_path("aube")
}

/// Whether `name` (with the Windows executable extensions) is a file in a `PATH` directory. This is the question
/// Node's own `which` asks; `pm_run::on_path` asks `execvp`'s (an executable file of exactly that name) instead.
pub(crate) fn binary_on_path(name: &str) -> bool {
    let names = [name.to_owned(), format!("{name}.exe"), format!("{name}.cmd"), format!("{name}.bat")];

    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|directory| names.iter().any(|name| directory.join(name).is_file()))
    })
}

/// Node runs the installer a `packageManager` pin names through Corepack, which can differ from the
/// one native finds. Any pin in an ancestor `package.json` leaves the command to Node.
pub(crate) fn ancestor_pins_package_manager(cwd: &Path) -> bool {
    cwd.ancestors().any(|directory| {
        fs::read_to_string(directory.join("package.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|manifest| manifest.get("packageManager").is_some())
    })
}

/// Whether Node wraps the package manager in Corepack: a `packageManager` pin in `cwd` or an ancestor
/// (`install.corepack` left on `auto`) and `corepack` on `PATH`. The commands that do not call [`start_for`] never do.
pub(crate) fn corepack_applies(cwd: &Path) -> bool {
    binary_on_path("corepack") && ancestor_pins_package_manager(cwd)
}

/// What the `packageManager` field of one manifest says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pin {
    /// No such field, or no manifest that parses (the caller has its own answer for a manifest that does not).
    Absent,
    /// `npm`, `pnpm` or `yarn` at an exact version, with an optional integrity suffix: the pin Corepack runs and the
    /// detector, the root search and Node's `shouldUseCorepack` all read as the same manager.
    Exact(&'static str),
    /// A field of another shape (a range, a manager Corepack does not run, no version, a value that is no string).
    Other,
}

/// The `packageManager` pin of the manifest in `directory`.
pub(crate) fn manifest_pin(directory: &Path) -> Pin {
    let Some(manifest) = fs::read_to_string(directory.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    else {
        return Pin::Absent;
    };

    match manifest.get("packageManager") {
        None => Pin::Absent,
        Some(serde_json::Value::String(field)) => exact_pin(field).map_or(Pin::Other, Pin::Exact),
        Some(_) => Pin::Other,
    }
}

/// The manager a field of the form `name@major.minor.patch[-prerelease][+algorithm.hex]` pins, for the three managers
/// Corepack runs.
fn exact_pin(field: &str) -> Option<&'static str> {
    let (name, rest) = field.split_once('@')?;
    let name = ["npm", "pnpm", "yarn"].into_iter().find(|candidate| *candidate == name)?;
    let (version, integrity) =
        rest.split_once('+').map_or((rest, None), |(version, integrity)| (version, Some(integrity)));
    let (core, prerelease) = version.split_once('-').map_or((version, None), |(core, pre)| (core, Some(pre)));
    let numbers: Vec<&str> = core.split('.').collect();

    let exact = numbers.len() == 3
        && numbers.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && prerelease.is_none_or(|pre| {
            !pre.is_empty() && pre.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        })
        && integrity.is_none_or(|text| {
            text.split_once('.').is_some_and(|(algorithm, hex)| {
                ["sha1", "sha224", "sha256", "sha384", "sha512"].contains(&algorithm)
                    && !hex.is_empty()
                    && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        });

    exact.then_some(name)
}

/// How a run that leaves `install.corepack` on `auto` starts the package manager.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// The manager itself.
    Manager,
    /// `corepack <manager> ...`.
    Corepack,
}

/// How Node starts `manager` for the project whose manifest is in `cwd` (with no manifest above it), as
/// `resolveInstaller` and `applyCorepack` decide: through Corepack when the pin names that manager and a `corepack` is
/// found, the manager itself otherwise. `None` for what the native path does not reproduce: a pin of another shape, a pin
/// of a different manager than the one found (Corepack refuses to run it), and a `corepack` that Node's lookup and
/// `execvp`'s tell apart (a file on `PATH` without an execute bit).
pub(crate) fn start_for(cwd: &Path, manager: &str) -> Option<Start> {
    match manifest_pin(cwd) {
        Pin::Absent => Some(Start::Manager),
        Pin::Other => None,
        Pin::Exact(name) if name != manager => None,
        Pin::Exact(_) => match (binary_on_path("corepack"), crate::pm_run::on_path("corepack")) {
            (false, false) => Some(Start::Manager),
            (true, true) => Some(Start::Corepack),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_manager_pin_in_any_ancestor_counts() {
        let root = env::temp_dir().join(format!("vis-pm-detect-{}", std::process::id()));
        let app = root.join("packages").join("app");

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&app).unwrap();
        // A manifest that does not parse pins nothing, and the walk goes on above it.
        fs::write(app.join("package.json"), "not json").unwrap();

        fs::write(root.join("package.json"), r#"{"packageManager":"pnpm@9.0.0"}"#).unwrap();

        assert!(ancestor_pins_package_manager(&app));
        assert!(ancestor_pins_package_manager(&root));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_an_exact_pin_of_a_manager_corepack_runs_is_one() {
        let sha512 = format!("sha512.{}", "0f9e".repeat(32));

        for pin in [
            "pnpm@9.0.0",
            "pnpm@12.15.0",
            "pnpm@10.0.0-rc.1",
            "npm@10.9.0",
            "yarn@1.22.22",
            "yarn@4.1.0+sha256.ab12",
            &format!("pnpm@9.0.0+{sha512}"),
        ] {
            assert!(exact_pin(pin).is_some(), "{pin}");
        }

        assert_eq!(exact_pin("pnpm@9.0.0"), Some("pnpm"));
        assert_eq!(exact_pin("yarn@4.1.0"), Some("yarn"));

        for pin in [
            "pnpm",
            "pnpm@",
            "pnpm@9",
            "pnpm@9.0",
            "pnpm@^9.0.0",
            "pnpm@9.0.0-",
            "pnpm@9.0.0+",
            "pnpm@9.0.0+sha512",
            "pnpm@9.0.0+sha512.",
            "pnpm@9.0.0+sha512.XYZ",
            "pnpm@9.0.0+sha512.AB12",
            "pnpm@9.0.0+md5.ab12",
            "bun@1.1.0",
            "deno@1.0.0",
            "PNPM@9.0.0",
            "pnpm@v9.0.0",
            " pnpm@9.0.0",
            "",
        ] {
            assert_eq!(exact_pin(pin), None, "{pin:?}");
        }
    }

    #[test]
    fn the_pin_is_read_from_the_manifest_of_the_directory() {
        let root = env::temp_dir().join(format!("vis-pm-pin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        assert_eq!(manifest_pin(&root), Pin::Absent);

        for (manifest, pin) in [
            (r#"{"name":"a"}"#, Pin::Absent),
            ("not json", Pin::Absent),
            (r#"{"packageManager":"pnpm@9.0.0"}"#, Pin::Exact("pnpm")),
            (r#"{"packageManager":"pnpm@^9"}"#, Pin::Other),
            (r#"{"packageManager":9}"#, Pin::Other),
            (r#"{"packageManager":null}"#, Pin::Other),
        ] {
            fs::write(root.join("package.json"), manifest).unwrap();

            assert_eq!(manifest_pin(&root), pin, "{manifest}");
        }

        let _ = fs::remove_dir_all(&root);
    }
}
