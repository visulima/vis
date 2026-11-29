use super::{push_each, push_flags, Manager, ResolveError, ResolvedCommand};

/// Options for `resolve_update`.
#[derive(Clone, Debug, Default)]
pub struct UpdateOptions {
    pub packages: Vec<String>,
    pub filters: Vec<String>,
    pub global: bool,
    pub interactive: bool,
    pub latest: bool,
    pub no_optional: bool,
    pub no_save: bool,
    pub dev: bool,
    pub prod: bool,
    pub recursive: bool,
    pub workspace_root: bool,
}

/// Resolve `vis update` for a package manager other than aube (which has its own resolver in the Node CLI).
///
/// Unlike the other resolvers this one never fails on several filters: yarn classic keeps the first and
/// drops the rest, as the Node resolver does.
pub fn resolve_update(pm: &str, version: &str, opts: UpdateOptions) -> Result<ResolvedCommand, ResolveError> {
    let manager = Manager::new(pm, version)?;
    let mut args = Vec::new();
    let mut warnings = Vec::new();

    // Global updates always use npm.
    if opts.global {
        args.extend(["update".into(), "--global".into()]);
        args.extend(opts.packages);

        return Ok(ResolvedCommand { bin: "npm".into(), args, warnings });
    }

    match manager {
        Manager::Pnpm => {
            push_each(&mut args, "--filter", &opts.filters);

            if opts.workspace_root {
                args.extend(["--filter".into(), ".".into()]);
            }

            args.push("update".into());
            push_flags(
                &mut args,
                &[
                    (opts.latest, "--latest"),
                    (opts.recursive, "--recursive"),
                    (opts.interactive, "--interactive"),
                    (opts.dev, "--dev"),
                    (opts.prod, "--prod"),
                    (opts.no_optional, "--no-optional"),
                    (opts.no_save, "--no-save"),
                ],
            );
        }
        Manager::Npm => {
            args.push("update".into());

            if opts.latest {
                warnings.push(
                    "npm does not support --latest flag. Packages will be updated within their semver range.".into(),
                );
            }

            if opts.interactive {
                warnings.push("npm does not support --interactive mode.".into());
            }

            push_each(&mut args, "--workspace", &opts.filters);
            push_flags(
                &mut args,
                &[
                    (opts.recursive, "--workspaces"),
                    (opts.workspace_root, "--include-workspace-root"),
                    (opts.dev, "--dev"),
                    (opts.prod, "--production"),
                    (opts.no_optional, "--no-optional"),
                    (opts.no_save, "--no-save"),
                ],
            );
        }
        Manager::YarnClassic => {
            if let Some(first) = opts.filters.first() {
                args.extend(["workspace".into(), first.clone()]);
            }

            args.push("upgrade".into());
            push_flags(&mut args, &[(opts.latest, "--latest")]);
        }
        Manager::YarnBerry => {
            if !opts.filters.is_empty() || opts.recursive {
                args.extend(["workspaces".into(), "foreach".into(), "--all".into()]);
                push_each(&mut args, "--include", &opts.filters);
            }

            args.push("up".into());
            push_flags(&mut args, &[(opts.interactive, "--interactive")]);
        }
        Manager::Bun => {
            args.push("update".into());
            push_flags(&mut args, &[(opts.latest, "--latest")]);
            push_each(&mut args, "--filter", &opts.filters);
        }
    }

    args.extend(opts.packages);

    Ok(ResolvedCommand { args, bin: manager.bin().to_owned(), warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(pm: &str, version: &str, opts: UpdateOptions) -> ResolvedCommand {
        resolve_update(pm, version, opts).unwrap()
    }

    fn packages(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn pnpm_orders_the_filters_first_and_the_flags_after_update() {
        let resolved = resolve(
            "pnpm",
            "9.0.0",
            UpdateOptions {
                dev: true,
                filters: packages(&["a", "b"]),
                latest: true,
                no_save: true,
                packages: packages(&["react"]),
                recursive: true,
                workspace_root: true,
                ..UpdateOptions::default()
            },
        );

        assert_eq!(resolved.bin, "pnpm");
        assert_eq!(
            resolved.args,
            [
                "--filter",
                "a",
                "--filter",
                "b",
                "--filter",
                ".",
                "update",
                "--latest",
                "--recursive",
                "--dev",
                "--no-save",
                "react"
            ]
        );
    }

    #[test]
    fn npm_warns_for_latest_and_maps_the_workspace_flags() {
        let resolved = resolve(
            "npm",
            "10.0.0",
            UpdateOptions {
                latest: true,
                packages: packages(&["react"]),
                prod: true,
                recursive: true,
                workspace_root: true,
                ..UpdateOptions::default()
            },
        );

        assert_eq!(resolved.args, ["update", "--workspaces", "--include-workspace-root", "--production", "react"]);
        assert_eq!(
            resolved.warnings,
            ["npm does not support --latest flag. Packages will be updated within their semver range."]
        );
    }

    #[test]
    fn yarn_classic_keeps_the_first_filter_and_berry_runs_foreach() {
        let options = UpdateOptions {
            filters: packages(&["a", "b"]),
            latest: true,
            packages: packages(&["react"]),
            ..UpdateOptions::default()
        };

        assert_eq!(
            resolve("yarn", "1.22.19", options.clone()).args,
            ["workspace", "a", "upgrade", "--latest", "react"]
        );
        assert_eq!(
            resolve("yarn", "4.1.0", options).args,
            ["workspaces", "foreach", "--all", "--include", "a", "--include", "b", "up", "react"]
        );
        assert_eq!(
            resolve("yarn", "4.1.0", UpdateOptions { recursive: true, ..UpdateOptions::default() }).args,
            ["workspaces", "foreach", "--all", "up"]
        );
    }

    #[test]
    fn bun_puts_latest_and_filters_before_the_packages() {
        let resolved = resolve(
            "bun",
            "1.1.0",
            UpdateOptions {
                filters: packages(&["a"]),
                latest: true,
                packages: packages(&["react"]),
                ..UpdateOptions::default()
            },
        );

        assert_eq!(resolved.args, ["update", "--latest", "--filter", "a", "react"]);
    }

    #[test]
    fn a_global_update_is_npm_whatever_the_manager() {
        let resolved = resolve(
            "pnpm",
            "9.0.0",
            UpdateOptions { global: true, packages: packages(&["react"]), ..UpdateOptions::default() },
        );

        assert_eq!(resolved.bin, "npm");
        assert_eq!(resolved.args, ["update", "--global", "react"]);
    }

    #[test]
    fn an_unknown_manager_is_an_error() {
        assert!(resolve_update("aube", "latest", UpdateOptions::default()).is_err());
    }
}
