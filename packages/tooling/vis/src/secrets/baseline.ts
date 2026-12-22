import { realpathSync } from "node:fs";

import { isAccessibleSync, readJsonSync } from "@visulima/fs";
import { isAbsolute, relative, resolve } from "@visulima/path";
import type { Finding, ScanProfile } from "@visulima/secret-scanner";
import type { BaselineEntry } from "@visulima/secret-scanner";
import { baselineKeys, buildBaselineSet, isHashedBaselineEntry, maskFinding, toBaselineEntry, wholeMatchFingerprint } from "@visulima/secret-scanner";

import { writeReportFileSync } from "./secure-write";

export const toRelative = (file: string, root: string): string => {
    if (!isAbsolute(file)) {
        return file;
    }

    const rel = relative(root, file);

    return rel === "" || rel.startsWith("..") ? file : rel;
};

const realOrSelf = (path: string): string => {
    try {
        return realpathSync(path);
    } catch {
        return path;
    }
};

/** `absolute` relative to `base`, or `absolute` itself when it lies outside `base`. */
const relativeInside = (base: string, absolute: string): string => {
    const rel = relative(base, absolute);

    return rel === "" || rel.startsWith("..") || isAbsolute(rel) ? absolute : rel;
};

/**
 * Convert a finding to the shape we persist in baselines and reports: `file` relative to
 * `root`, without the scan-time `root` field (an absolute path that is no part of the
 * finding's identity).
 */
export const toRelativeFinding = (f: Finding, root: string): Finding => {
    const relativeFinding = { ...f, file: toRelative(f.file, root) };

    delete relativeFinding.root;

    return relativeFinding;
};

const readBaseline = (baselinePath: string): Finding[] => {
    if (!isAccessibleSync(baselinePath)) {
        return [];
    }

    try {
        const parsed = readJsonSync(baselinePath) as unknown;

        return Array.isArray(parsed) ? (parsed as Finding[]) : [];
    } catch {
        return [];
    }
};

export const rebaseFile = (file: string, base: string, root: string): string => {
    const absolute = isAbsolute(file) ? file : resolve(base, file);

    return relativeInside(realOrSelf(root), absolute);
};

/**
 * Rewrite a finding whose `file` is relative to `base` (the scanner reports
 * staged and file-list scans relative to the process cwd) so it is relative
 * to `root`, like every other finding vis reports.
 */
export const rebaseFinding = <F extends Finding>(finding: F, base: string, root: string): F => {
    const file = rebaseFile(finding.file, base, root);

    return file === finding.file ? finding : { ...finding, file };
};

/** The same rewrite for the file rows of a scan profile. */
export const rebaseProfile = (profile: ScanProfile, base: string, root: string): ScanProfile => {
    const files = profile.files.map((entry) => {
        return { ...entry, file: rebaseFile(entry.file, base, root) };
    });

    return { ...profile, files };
};

/**
 * The baseline at `baselinePath` (paths relative to `root`) with every entry
 * also listed under its path relative to `base`, for a scan whose findings
 * the scanner reports relative to `base`. Without it, running from a
 * subdirectory would match no baseline entry.
 */
export const rebaseBaseline = (baselinePath: string, root: string, base: string): Finding[] => {
    const realRoot = realOrSelf(root);
    const realBase = realOrSelf(base);

    return readBaseline(baselinePath).flatMap((entry) => {
        const file = relativeInside(realBase, isAbsolute(entry.file) ? entry.file : resolve(realRoot, entry.file));

        return file === entry.file ? [entry] : [entry, { ...entry, file }];
    });
};

/**
 * Every key a finding matches under: as given and masked. The scanner reports
 * masked findings by default, so a baseline written with real values (before
 * masking became the default) and one written from masked output both match.
 */
const matchKeys = (finding: Finding): string[] => [...baselineKeys(finding), ...baselineKeys(maskFinding(finding))];

const asString = (value: unknown): string => (typeof value === "string" ? value : "");

/** An entry read from a baseline file only needs `ruleId`, `file` and `startLine`; fill in the strings masking reads. */
const normaliseEntry = (entry: Finding): Finding => {
    const normalised: Finding = { ...entry, match: asString(entry.match), secret: asString(entry.secret) };

    if (Array.isArray(entry.requiredFindings)) {
        normalised.requiredFindings = entry.requiredFindings.map((required) => {
            return { ...required, match: asString(required.match), secret: asString(required.secret) };
        });
    } else {
        delete normalised.requiredFindings;
    }

    return normalised;
};

/**
 * The entry a file holds for one finding. A baseline written before the hashed form
 * stores the value itself; it is hashed here, which gives the same keys the scanner
 * already matches it by, so the next write replaces it with the hashed form.
 */
const upgradeEntry = (entry: Finding | BaselineEntry): BaselineEntry => {
    if (isHashedBaselineEntry(entry)) {
        return entry;
    }

    return toBaselineEntry(normaliseEntry(entry as Finding));
};

/** The keys a baseline entry suppresses under, as the scanner indexes a baseline file. */
const entryKeys = (entry: Finding | BaselineEntry): string[] => [...buildBaselineSet([upgradeEntry(entry)])];

export interface BaselineDiff {
    fresh: Finding[];
    resolved: Finding[];
    surviving: Finding[];
}

/**
 * Compare current findings against an existing baseline. `suppressed` are the findings the
 * scan hid (the baseline itself, an allowlist, an inline marker, .gitleaksignore): they still
 * exist in the tree, so a baseline entry for one of them is unchanged, not resolved. Pass the
 * scan's suppressed findings with the findings, unmasked: the hashes are over the real value.
 */
export const diffBaseline = (findings: Finding[], baselinePath: string, root: string, suppressed: Finding[] = []): BaselineDiff => {
    const existing = readBaseline(baselinePath).map((f) => toRelativeFinding(f, root));
    const existingKeys = new Set(existing.flatMap((f) => entryKeys(f)));
    const currentRelative = findings.map((f) => toRelativeFinding(f, root));
    const presentRelative = [...currentRelative, ...suppressed.map((f) => toRelativeFinding(f, root))];
    const presentKeys = new Set(presentRelative.flatMap((f) => matchKeys(f)));
    const isKnown = (f: Finding): boolean => matchKeys(f).some((key) => existingKeys.has(key));

    return {
        fresh: currentRelative.filter((f) => !isKnown(f)),
        resolved: existing.filter((f) => !entryKeys(f).some((key) => presentKeys.has(key))),
        surviving: presentRelative.filter((f) => isKnown(f)),
    };
};

export interface WriteBaselineOptions {
    /** If true, replace the file instead of merging with existing entries. */
    replace?: boolean;
}

/**
 * Write `findings` to `baselinePath` with paths relative to `root`. Each entry keeps the
 * finding's identity and metadata and the hashes of its secret and match; the value itself
 * is never written, so the file holds nothing a reader could copy out of it. Findings must
 * therefore arrive unmasked: a masked value hashes to a different identity.
 *
 * By default merges with any existing baseline (so prior triage decisions for files not
 * rescanned this run are preserved; an existing entry wins over a rescan of the same
 * finding). Pass `replace: true` to overwrite. Existing entries that still hold a value are
 * rewritten in the hashed form. The file is always written 0600.
 */
export const writeBaseline = (findings: Finding[], baselinePath: string, root: string, options: WriteBaselineOptions = {}): number => {
    const incoming = findings.map((f) => toRelativeFinding(f, root));
    const incomingEntries = incoming.map((f) => toBaselineEntry(f));
    let existingEntries: BaselineEntry[] = [];

    if (!options.replace) {
        // Incoming findings supersede entries that recorded the same finding with the
        // whole match as its secret (written before secret-group parity).
        const superseded = new Set(incoming.filter((f) => f.secret !== f.match).map((f) => wholeMatchFingerprint(f)));

        existingEntries = readBaseline(baselinePath)
            .map((f) => toRelativeFinding(f, root))
            .map((f) => upgradeEntry(f))
            .filter((entry) => !superseded.has(entry.fingerprint));
    }

    const seen = new Set<string>();
    const final: BaselineEntry[] = [];

    for (const entry of [...existingEntries, ...incomingEntries]) {
        if (!seen.has(entry.fingerprint)) {
            seen.add(entry.fingerprint);
            final.push(entry);
        }
    }

    writeReportFileSync(baselinePath, `${JSON.stringify(final, null, 4)}\n`, true);

    return final.length;
};
