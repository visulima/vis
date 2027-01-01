/**
 * semantic-release plugin that publishes NAPI-style native binding platform
 * packages (under ./npm/<platform>/) before the main package is published, and
 * patches the host package's index.js so the NAPI version-check string matches
 * the version semantic-release just bumped to (otherwise loaders running with
 * NAPI_RS_ENFORCE_VERSION_CHECK=1 throw on every install of the new release).
 *
 * Why a plugin instead of @semantic-release/exec?
 * - Runs inside semantic-release's lifecycle with context.{cwd,env,logger},
 *   proper AggregateError surfacing, and no extra node child process.
 * - verifyConditions fails the release early if neither OIDC nor NPM_TOKEN
 *   is available — @semantic-release/exec would only discover this mid-prepare.
 *
 * Auth path (mirrors @anolilab/semantic-release-pnpm/src/trusted-publishing/*):
 * 1. If GH Actions OIDC is available (ACTIONS_ID_TOKEN_REQUEST_URL/TOKEN),
 *    request an id-token scoped to "npm:registry.npmjs.org".
 * 2. For every platform package, exchange it at
 *    https://registry.npmjs.org/-/npm/v1/oidc/token/exchange/package/<name>
 *    and use the returned short-lived token in a per-package temp .npmrc.
 * 3. Fall back to NPM_TOKEN if OIDC isn't available or a package isn't yet
 *    configured as a trusted publisher on npm.
 *
 * Registered via .releaserc.json plugins array:
 *   "../../../scripts/semantic-release-native-addons.mjs"
 * Run by semantic-release during `verifyConditions` + `prepare`.
 */

import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { readdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const OFFICIAL_REGISTRY = "https://registry.npmjs.org/";
const OIDC_AUDIENCE = "npm:registry.npmjs.org";

export const getNpmTag = (version) => {
    if (version.includes("-alpha.")) {
        return "alpha";
    }

    if (version.includes("-beta.")) {
        return "beta";
    }

    // `next` is a prerelease branch, so its versions read `x.y.z-next.N`.
    if (version.includes("-next.") || version.includes("-rc.")) {
        return "next";
    }

    return "latest";
};

const getPlatformDirs = async (cwd) => {
    const npmDir = join(cwd, "npm");

    if (!existsSync(npmDir)) {
        return [];
    }

    return (await readdir(npmDir, { withFileTypes: true })).filter((entry) => entry.isDirectory()).map((entry) => entry.name);
};

const getGithubActionsIdToken = async (env, logger) => {
    const requestUrl = env.ACTIONS_ID_TOKEN_REQUEST_URL;
    const requestToken = env.ACTIONS_ID_TOKEN_REQUEST_TOKEN;

    if (!requestUrl || !requestToken) {
        return undefined;
    }

    const url = `${requestUrl}${requestUrl.includes("?") ? "&" : "?"}audience=${encodeURIComponent(OIDC_AUDIENCE)}`;
    const response = await fetch(url, { headers: { Authorization: `Bearer ${requestToken}` } });

    if (!response.ok) {
        logger.warn(`GitHub Actions OIDC id-token request failed: ${response.status} ${response.statusText}`);

        return undefined;
    }

    const body = await response.json().catch(() => undefined);

    return typeof body?.value === "string" ? body.value : undefined;
};

const exchangeOidcTokenForPackage = async (packageName, idToken, logger) => {
    const response = await fetch(`${OFFICIAL_REGISTRY}-/npm/v1/oidc/token/exchange/package/${encodeURIComponent(packageName)}`, {
        headers: { Authorization: `Bearer ${idToken}` },
        method: "POST",
    });

    const body = await response.json().catch(() => ({}));

    if (!response.ok) {
        logger.warn(`OIDC token exchange failed for ${packageName}: ${response.status} ${body?.message ?? response.statusText}`);

        return undefined;
    }

    return typeof body?.token === "string" ? body.token : undefined;
};

const resolveAuthToken = async (packageName, idToken, env, logger) => {
    if (idToken) {
        const oidcToken = await exchangeOidcTokenForPackage(packageName, idToken, logger);

        if (oidcToken) {
            return { source: "oidc", token: oidcToken };
        }
    }

    if (env.NPM_TOKEN) {
        return { source: "NPM_TOKEN", token: env.NPM_TOKEN };
    }

    throw new Error(`Cannot publish ${packageName}: OIDC exchange did not succeed and NPM_TOKEN is not set.`);
};

const writeNpmrc = (path, token) => {
    writeFileSync(path, `//registry.npmjs.org/:_authToken=${token}\nregistry=${OFFICIAL_REGISTRY}\n`);
};

// napi-rs hard-codes the host package's version into the runtime version check,
// generated per platform branch in index.js: the comparison
// (`bindingPackageVersion !== '<version>'`) and the error string
// (`expected <version> but got ...`). Both are emitted by @napi-rs/cli's loader
// template (see packages/cli/src/api/templates/load-host.ts in napi-rs/napi-rs)
// from the package.json version at build time, which is the previous release —
// so both must be rewritten, or a correctly versioned binding throws
// "expected 6.8.0 but got 6.8.0" when NAPI_RS_ENFORCE_VERSION_CHECK is set. If
// napi-rs changes that template, these patterns need to follow. We validate that
// each matched at least once to fail loudly rather than silently shipping a
// stale version on the next codegen drift.
const VERSION_COMPARE_PATTERN = /bindingPackageVersion !== '[^']*'/g;
const VERSION_MESSAGE_PATTERN = /expected \S+ but got \$\{bindingPackageVersion\}/g;

export const patchVersionCheck = (content, version) => {
    const messages = content.match(VERSION_MESSAGE_PATTERN);
    const comparisons = content.match(VERSION_COMPARE_PATTERN);

    if (!messages || messages.length === 0 || !comparisons || comparisons.length === 0) {
        throw new Error(
            "index.js contains no NAPI version-check strings — napi-rs codegen format may have changed. Update VERSION_COMPARE_PATTERN / VERSION_MESSAGE_PATTERN in scripts/semantic-release-native-addons.mjs.",
        );
    }

    return {
        count: messages.length,
        patched: content
            .replace(VERSION_MESSAGE_PATTERN, `expected ${version} but got \${bindingPackageVersion}`)
            .replace(VERSION_COMPARE_PATTERN, `bindingPackageVersion !== '${version}'`),
    };
};

// A publish retried after a partial release must treat "that version is
// already on the registry" as success: the binding exists, only the parent
// package, tag and release commit still have to land. Matching on
// `error.message` alone is not enough — pnpm 11 writes its publish report to
// stdout and leaves stderr empty, so the registry's 403 text never reaches
// the message and the release aborts on a version that is impossible to
// republish.
const ALREADY_PUBLISHED_PATTERNS = ["EPUBLISHCONFLICT", "cannot publish over", "previously published versions"];

/**
 * True when `error` is a registry "version already exists" rejection, no
 * matter which stream the package manager wrote the report to.
 *
 * @param {unknown} error Thrown by the publish command.
 * @returns {boolean}
 */
export const isAlreadyPublishedError = (error) => {
    const parts = [];

    if (error instanceof Error) {
        parts.push(error.message);
    } else {
        parts.push(String(error));
    }

    for (const stream of ["stdout", "stderr"]) {
        const value = error?.[stream];

        if (typeof value === "string") {
            parts.push(value);
        } else if (value) {
            parts.push(String(value));
        }
    }

    const text = parts.join("\n");

    return ALREADY_PUBLISHED_PATTERNS.some((pattern) => text.includes(pattern));
};

// The parent's `optionalDependencies` must pin every binding to the version released with it. The repo
// writes each binding as `workspace:*`, which pnpm replaces with the binding's on-disk version when it
// packs or publishes the parent; this plugin sets that on-disk version in `prepare`. Any other
// `workspace:` form is not rewritten to it: `workspace:^0.0.1` is published as the literal range
// `^0.0.1`, which resolves to an old binding, or to none, whatever version is released.
const readManifest = (path) => JSON.parse(readFileSync(path, "utf-8"));

const readBindingNames = (cwd, platformDirs) => {
    const names = [];

    for (const dir of platformDirs) {
        try {
            names.push(readManifest(join(cwd, "npm", dir, "package.json")).name);
        } catch (error) {
            // A directory without a package.json is not a binding (`prepare` skips it as well); a manifest that does not parse is.
            if (error?.code !== "ENOENT") {
                throw error;
            }
        }
    }

    if (names.length === 0) {
        throw new Error(`No binding package.json could be read under ${join(cwd, "npm")}.`);
    }

    return names;
};

/**
 * Lists every binding whose range in `optionalDependencies` is not one of `allowed`, and every binding
 * the parent does not list at all (that platform would install no binding).
 *
 * @param {Record<string, string> | undefined} optionalDependencies The parent's `optionalDependencies`.
 * @param {string[]} bindingNames Package names under `npm/`.
 * @param {string[]} allowed The ranges that end up as the released version.
 * @returns {string[]} One line per problem; empty when every binding is pinned.
 */
export const findBindingRangeProblems = (optionalDependencies, bindingNames, allowed) => {
    const problems = [];

    for (const name of bindingNames) {
        const range = optionalDependencies?.[name];

        if (range === undefined) {
            problems.push(`${name} is not in optionalDependencies`);
        } else if (!allowed.includes(range)) {
            problems.push(`${name}: "${range}" (expected ${allowed.map((value) => `"${value}"`).join(" or ")})`);
        }
    }

    return problems;
};

const bindingRangeError = (parentName, stage, problems, version) =>
    new Error(
        `Refusing to publish ${parentName}${version ? `@${version}` : ""}: ${stage} binding ranges do not match the bindings released with it:\n${problems
            .map((problem) => `  - ${problem}`)
            .join("\n")}\nWrite every binding in optionalDependencies as "workspace:*", so pnpm publishes the version of the binding package.`,
    );

export const verifyConditions = async (_pluginConfig, context) => {
    const { cwd, env, logger } = context;
    const platformDirs = await getPlatformDirs(cwd);

    if (platformDirs.length === 0) {
        logger.log("No native addon packages found; nothing to do.");

        return;
    }

    // Nothing is published yet, and no version is known: the only range that can follow it is `workspace:*`.
    const manifest = readManifest(join(cwd, "package.json"));
    const problems = findBindingRangeProblems(manifest.optionalDependencies, readBindingNames(cwd, platformDirs), ["workspace:*"]);

    if (problems.length > 0) {
        throw bindingRangeError(manifest.name, "the source manifest's", problems);
    }

    const hasOidc = Boolean(env.ACTIONS_ID_TOKEN_REQUEST_URL && env.ACTIONS_ID_TOKEN_REQUEST_TOKEN);
    const hasNpmToken = Boolean(env.NPM_TOKEN);

    if (!hasOidc && !hasNpmToken) {
        throw new Error(
            "Cannot publish native addons: no authentication available. Set NPM_TOKEN, or run in a GitHub Actions workflow with `id-token: write`.",
        );
    }

    logger.log(`Verified auth for ${platformDirs.length} native addon package(s) — OIDC: ${hasOidc}, NPM_TOKEN: ${hasNpmToken}`);
};

export const prepare = async (_pluginConfig, context) => {
    const { cwd, env, logger, nextRelease } = context;
    const platformDirs = await getPlatformDirs(cwd);

    if (platformDirs.length === 0) {
        return;
    }

    const { version } = nextRelease;

    // Before the first binding is published: a parent that points at other versions would be left
    // published against bindings that do not belong to it, and a version cannot be published twice.
    const parent = readManifest(join(cwd, "package.json"));
    const problems = findBindingRangeProblems(parent.optionalDependencies, readBindingNames(cwd, platformDirs), ["workspace:*", version]);

    if (problems.length > 0) {
        throw bindingRangeError(parent.name, "the manifest's", problems, version);
    }

    assertPackedBindings({ cwd, env, logger, platformDirs, version });

    const npmTag = getNpmTag(version);
    const npmDir = join(cwd, "npm");

    logger.log(`Publishing ${platformDirs.length} native addon package(s) at version ${version} with tag ${npmTag}`);

    const indexPath = join(cwd, "index.js");

    if (existsSync(indexPath)) {
        const original = readFileSync(indexPath, "utf-8");
        const { count, patched } = patchVersionCheck(original, version);

        if (patched !== original) {
            writeFileSync(indexPath, patched);
            logger.log(`Patched ${count} NAPI version-check string(s) in index.js to ${version}`);
        }
    }

    const idToken = await getGithubActionsIdToken(env, logger);

    if (!idToken) {
        logger.log("No GitHub Actions OIDC context detected; falling back to NPM_TOKEN.");
    }

    const authTempDir = mkdtempSync(join(tmpdir(), "semantic-release-native-addons-"));

    try {
        for (const dir of platformDirs) {
            const platformPath = join(npmDir, dir);
            const pkgPath = join(platformPath, "package.json");
            let pkg;
            let originalVersion;

            try {
                pkg = JSON.parse(readFileSync(pkgPath, "utf-8"));
                originalVersion = pkg.version;
            } catch {
                continue;
            }

            pkg.version = version;
            writeFileSync(pkgPath, JSON.stringify(pkg, null, 4) + "\n");

            const auth = await resolveAuthToken(pkg.name, idToken, env, logger);
            const npmrcPath = join(authTempDir, `${dir}.npmrc`);

            writeNpmrc(npmrcPath, auth.token);

            try {
                const output = execFileSync("pnpm", ["publish", platformPath, "--tag", npmTag, "--access", "public", "--no-git-checks"], {
                    cwd,
                    encoding: "utf-8",
                    env: { ...env, NPM_CONFIG_USERCONFIG: npmrcPath },
                    stdio: "pipe",
                });

                logger.log(output.trimEnd());
                logger.log(`Published ${pkg.name}@${version} (auth: ${auth.source})`);
            } catch (error) {
                const message = error instanceof Error ? error.message : String(error);

                if (isAlreadyPublishedError(error)) {
                    logger.warn(`${pkg.name}@${version} already published, skipping`);
                } else {
                    pkg.version = originalVersion;
                    writeFileSync(pkgPath, JSON.stringify(pkg, null, 4) + "\n");

                    throw new AggregateError([error instanceof Error ? error : new Error(message)], `Failed to publish ${pkg.name}@${version}`);
                }
            }
        }

        logger.log("All native addon packages published successfully");
    } finally {
        rmSync(authTempDir, { force: true, recursive: true });
    }
};

/**
 * Packs the parent the way `pnpm publish` does, with every binding at `version`, and checks the
 * `optionalDependencies` of the manifest inside the tarball: each binding must be pinned to `version`, which
 * this run publishes next or finds already published (a retry after a partial release). The packed manifest is
 * what the registry receives, so this also catches a range that the source manifest check could not see.
 *
 * Runs in `prepare`, before the first binding is published. The release tag and commit are made after `prepare`,
 * so a failure found later would leave a tagged release that has no parent package on the registry.
 * The binding versions are put back afterwards; `prepare` sets them again for the publish.
 */
export const assertPackedBindings = ({ cwd, env, logger, platformDirs, version }) => {
    const originals = new Map();
    const tarballDir = mkdtempSync(join(tmpdir(), "semantic-release-native-addons-pack-"));

    try {
        for (const dir of platformDirs) {
            const manifestPath = join(cwd, "npm", dir, "package.json");

            try {
                const raw = readFileSync(manifestPath, "utf-8");

                originals.set(manifestPath, raw);
                writeFileSync(manifestPath, `${JSON.stringify({ ...JSON.parse(raw), version }, null, 4)}\n`);
            } catch {
                // Not a package directory.
            }
        }

        // `--ignore-scripts`: a `prepack` script would run the build again; the package is already built.
        execFileSync("pnpm", ["pack", "--ignore-scripts", "--pack-destination", tarballDir], { cwd, env, stdio: "pipe" });

        // The directory holds only this tarball. pnpm's stdout is not read for its name: warnings can follow it.
        const [tarball] = readdirSync(tarballDir).filter((file) => file.endsWith(".tgz"));

        // Relative to `tarballDir`: an absolute Windows path makes tar read `C:` as a host.
        execFileSync("tar", ["-xzf", tarball, "package/package.json"], { cwd: tarballDir, stdio: "pipe" });

        const manifest = readManifest(join(tarballDir, "package", "package.json"));
        const problems = findBindingRangeProblems(manifest.optionalDependencies, readBindingNames(cwd, platformDirs), [version]);

        if (problems.length > 0) {
            throw bindingRangeError(manifest.name, "the packed manifest's", problems, version);
        }

        logger.log(`Every binding of ${manifest.name} is pinned to ${version}.`);
    } finally {
        for (const [path, raw] of originals) {
            writeFileSync(path, raw);
        }

        rmSync(tarballDir, { force: true, recursive: true });
    }
};
