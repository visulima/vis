/**
 * The corpus the native `vis audit` (`native/cli/src/audit/`) is proved against: OSV answers, and the documents and exit
 * status the TypeScript implementation gives for them, in `native/cli/src/audit-corpus.json`.
 *
 * Each case is a lockfile's packages, the body of OSV's batch answer for them, the options that change what is reported
 * (`--format`, `--severity`, `--fail-on`, `--exit-code`) and the resolution paths of each package. Node's answer comes from
 * the code the handler runs: `fetchVulnerabilities` (with `fetch` answered locally, so `mapOsvVuln` runs on the record,
 * and a record that makes it throw empties the scan, as in the handler), the severity filter, and the emitters
 * (`buildAuditReport`, `emitSarif`, `emitJUnitAudit`, `emitGitlabDepScan`, `emitCsaf`). What the handler does around
 * them (the filter, the exit gates) is private to it, so those few lines are repeated here and the end-to-end runs of
 * `__tests__/native/audit-parity.test.ts` check them against the handler itself.
 *
 * The records are seeded (`SEED`), so the file is the same on every run. A case flagged `odd` holds a record whose
 * shape the native side may decline (a field of another type, a letter `toUpperCase` folds); every other case must be
 * answered natively, byte for byte.
 *
 * Do not hand-edit the output: `VIS_UPDATE_AUDIT_CORPUS=1 pnpm exec vitest run __tests__/native/audit-corpus.test.ts`
 * rewrites it, and that test fails when the file drifts from the TypeScript implementation.
 */

import { satisfies } from "semver";

import { buildAuditReport } from "../src/report/audit/build-report";
import { emitCsaf } from "../src/report/csaf";
import { emitGitlabDepScan } from "../src/report/gitlab-dep-scan";
import { emitJUnitAudit } from "../src/report/junit-audit";
import { emitSarif } from "../src/report/sarif";
import { advisoryKey } from "../src/security/advisories";
import type { DependencyPath, LockfileGraph } from "../src/security/dependency-paths";
import { buildDependencyPaths } from "../src/security/dependency-paths";
import type { SeverityFilter } from "../src/security/severity";
import { severityPassesFilter } from "../src/security/severity";
import type { SecurityVulnerability } from "../src/util/catalog/types";
import { fetchVulnerabilities } from "../src/util/catalog/osv";

/** Fixed seed of the generated cases. Changing it rewrites every case. */
export const SEED = 20_261_129;

/** How many cases the file holds. */
export const CASES = 1200;

/** The clock of every document. */
export const NOW = "2026-01-02T03:04:05.678Z";

const WORKSPACE_ROOT = "/work/app";
const TOOL = { informationUri: "https://github.com/visulima/visulima", name: "vis-audit", version: "alpha" } as const;
const FORMATS = ["json", "sarif", "junit", "gitlab", "csaf"] as const;

export type Format = (typeof FORMATS)[number];

export interface AuditCase {
    /** The body of OSV's answer, as text. */
    answer: string;
    expected: {
        /** How many findings the scan lists in all (the number of the progress row). */
        count: number;
        document: string;
        /** The exit status. */
        exit: number;
    };
    exitCode: boolean;
    failOn: SeverityFilter | null;
    format: Format;
    n: number;
    /** The case holds a record the native side may hand to Node. */
    odd: boolean;
    packages: [string, string][];
    /** The resolution paths of each package, as the handler's lockfile graph would give them. */
    paths: [string, string][][][];
    severity: SeverityFilter | null;
    /** Node's `fetchVulnerabilities` returned nothing though the answer lists findings: a record made `mapOsvVuln` throw. */
    threw: boolean;
}

/** One lockfile entry: `[name, specifiers][]` per kind, in the order `Object.entries` lists them. */
export interface GraphEntry {
    dependencies: [string, string[]][];
    name: string;
    optionalDependencies: [string, string[]][];
    peerDependencies: [string, string[]][];
    version: string;
}

export interface GraphCase {
    entries: GraphEntry[];
    /** `buildDependencyPaths` for each target, in order; `null` when the walk threw. */
    expected: ([string, string][][] | null)[];
    n: number;
    roots: [string, string][];
    targets: [string, string][];
}

export interface SatisfiesCase {
    expected: boolean;
    range: string;
    version: string;
}

export interface AuditCorpus {
    cases: AuditCase[];
    graphs: GraphCase[];
    satisfies: SatisfiesCase[];
}

type Rng = () => number;

const mulberry32 = (seed: number): Rng => {
    let state = seed;

    return () => {
        state = (state + 0x6d_2b_79_f5) | 0;
        let t = Math.imul(state ^ (state >>> 15), 1 | state);

        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;

        return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
    };
};

const pick = <T>(rng: Rng, items: readonly T[]): T => items[Math.floor(rng() * items.length)] as T;
const chance = (rng: Rng, probability: number): boolean => rng() < probability;
const between = (rng: Rng, low: number, high: number): number => low + Math.floor(rng() * (high - low + 1));

const NAMES = ["left-pad", "is-odd", "@scope/pkg", "zod", "a-b", "@a/x", "B", "b", "lodash", "x_y", "Z-pkg", "react-dom", "@types/node", "a.b", "A-b"];
const VERSIONS = ["1.0.0", "2.3.4-rc.1", "0.0.1", "10.0.0", "1.0.0-beta.2", "3.1.4", "1.10.0"];
const IDS = [
    "GHSA-aaaa-bbbb-cccc",
    "GHSA-1234-5678-9abc",
    "ghsa-aaaa-bbbb-cccc",
    "CVE-2024-0001",
    "CVE-2023-99999",
    "OSV-2020-1",
    "MAL-2024-1",
    "PYSEC-2021-7",
    "GO-2022-0001",
    "RUSTSEC-2020-0001",
    "a",
    "Z-1",
    "z-1",
];
const SCORES = ["9.8", "9", "9.0", "10.0", "7.5", "7", "7.0", "8.8", "6.9", "5.25", "4", "4.0", "3.9", "3.95", "0", "0.0", "-1", "-0.5", "-0.04", "-0.06", " 6.5", "7.5abc", "", ".5", "1e1", "+9", "5.", "0.25", "0.75", "2.675", "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H", "CVSS:4.0/AV:N/AC:L", "abc"];
const KINDS = ["CVSS_V3", "CVSS_V3", "CVSS_V3", "CVSS_V2", "CVSS_V4", "other"];
const DATABASE_SEVERITIES = ["HIGH", "high", "High", "hIgH", "CRITICAL", "critical", "Critical", "MODERATE", "moderate", "Moderate", "LOW", "low", "Low", "MEDIUM", "medium", "", "UNKNOWN", "none", "info", "  HIGH", "HIGH ", "H1GH"];
const SUMMARIES = [
    "Prototype pollution in x",
    "ReDoS",
    "Path traversal — arbitrary file write",
    "Uses `eval` \"quoted\" <b>&amp;</b> & more",
    "multi\nline\nsummary",
    "crlf\r\nline two",
    "contains ]]> the end of a CDATA section",
    "control \u0001 char, vt \u000B and bs \u0008",
    "tab\there",
    "unicode é ü 日本語",
    "emoji 😀 summary",
    "",
    "   ",
    "'single' & \"double\"",
    "x".repeat(250),
    "x".repeat(200),
    "x".repeat(201),
    `${"z".repeat(198)}😀 tail`,
    `line1\n${"w".repeat(300)}`,
    "line separator   and paragraph  ",
    "del \u007F char",
    "back\\slash and \u0000 nul",
];
const ALIAS_SETS: string[][] = [
    [],
    ["CVE-2024-0001"],
    ["GHSA-aaaa-bbbb-cccc", "CVE-2023-99999"],
    ["GHSA-aaaa-bbbb-cccc"],
    ["CVE-2024-0001", "CVE-2024-0001"],
    ["PYSEC-2021-7", "GHSA-1234-5678-9abc"],
    ["cve-2024-1"],
    ["ghsa-aaaa-bbbb-cccc", "OSV-2020-1"],
    ["a"],
];

type Record_ = Record<string, unknown>;

const advisoryIds = (rng: Rng): string => pick(rng, IDS);

const severityEntries = (rng: Rng): Record_[] =>
    Array.from({ length: between(rng, 0, 3) }, () => {
        return { score: pick(rng, SCORES), type: pick(rng, KINDS) };
    });

const affectedList = (rng: Rng): unknown => {
    const shape = between(rng, 0, 6);

    if (shape === 0) {
        return [];
    }

    if (shape === 1) {
        return null;
    }

    const events = (): Record_[] => [
        { introduced: "0" },
        ...(chance(rng, 0.7) ? [{ fixed: pick(rng, VERSIONS) }] : []),
        ...(chance(rng, 0.3) ? [{ fixed: pick(rng, ["", "9.9.9", "1.0.0"]) }] : []),
        ...(chance(rng, 0.2) ? [{ last_affected: "1.2.3" }] : []),
    ];

    return Array.from({ length: between(rng, 1, 3) }, () => {
        const item: Record_ = { package: { ecosystem: "npm", name: pick(rng, NAMES) } };

        if (chance(rng, 0.85)) {
            item["ranges"] = Array.from({ length: between(rng, 0, 2) }, () => (chance(rng, 0.9) ? { events: events(), type: "SEMVER" } : { type: "GIT" }));
        }

        if (chance(rng, 0.3)) {
            item["versions"] = [pick(rng, VERSIONS)];
        }

        return item;
    });
};

/** A record of the shape the batch endpoint and the full records document, in key order that varies. */
const genRecord = (rng: Rng): Record_ => {
    const record: Record_ = { id: advisoryIds(rng) };

    if (chance(rng, 0.8)) {
        record["modified"] = "2024-01-01T00:00:00Z";
    }

    if (chance(rng, 0.3)) {
        record["severity"] = severityEntries(rng);
    }

    if (chance(rng, 0.45)) {
        const database: Record_ = chance(rng, 0.9) ? { severity: pick(rng, DATABASE_SEVERITIES) } : chance(rng, 0.5) ? {} : { severity: null };

        if (chance(rng, 0.4)) {
            database["cwe_ids"] = ["CWE-1321"];
        }

        record["database_specific"] = database;
    }

    if (chance(rng, 0.5)) {
        record["affected"] = affectedList(rng);
    }

    if (chance(rng, 0.5)) {
        record["aliases"] = pick(rng, ALIAS_SETS);
    }

    if (chance(rng, 0.65)) {
        record["summary"] = chance(rng, 0.08) ? null : pick(rng, SUMMARIES);
    }

    if (chance(rng, 0.2)) {
        record["details"] = "Long details the handler never reads.";
    }

    return record;
};

/** A record `mapOsvVuln` throws on or passes through with a type the native side does not read. */
const ODD: ((record: Record_) => unknown)[] = [
    (record) => ({ ...record, severity: false }),
    (record) => ({ ...record, severity: [null] }),
    (record) => ({ ...record, severity: [{ score: 9.8, type: "CVSS_V3" }] }),
    (record) => ({ ...record, severity: [{ score: "Infinity", type: "CVSS_V3" }] }),
    (record) => ({ ...record, severity: [{ score: "1e999", type: "CVSS_V3" }] }),
    (record) => ({ ...record, severity: [{ score: "1e21", type: "CVSS_V3" }] }),
    (record) => ({ ...record, database_specific: "HIGH" }),
    (record) => ({ ...record, database_specific: { severity: 7 } }),
    (record) => ({ ...record, database_specific: { severity: "hıgh" } }),
    (record) => ({ ...record, affected: {} }),
    (record) => ({ ...record, affected: [null] }),
    (record) => ({ ...record, affected: [{ ranges: [{ events: [{ fixed: 7 }] }] }] }),
    (record) => ({ ...record, affected: [{ ranges: null, versions: "x" }] }),
    (record) => ({ ...record, aliases: "CVE-2024-0001" }),
    (record) => ({ ...record, aliases: [1] }),
    (record) => ({ ...record, summary: 7 }),
    (record) => ({ ...record, id: 7 }),
    (record) => ({ ...record, id: "has space" }),
    (record) => ({ ...record, id: "café" }),
    (record) => ({ ...record, id: "" }),
    () => null,
    () => "GHSA-x",
    () => ({}),
];

const genVulns = (rng: Rng): { odd: boolean; vulns: unknown[] } => {
    const vulns: unknown[] = [];
    let odd = false;

    for (let index = 0; index < between(rng, 1, 3); index += 1) {
        const record = genRecord(rng);

        if (chance(rng, 0.06)) {
            odd = true;
            vulns.push(pick(rng, ODD)(record));
        } else {
            vulns.push(record);
        }
    }

    return { odd, vulns };
};

const genPackages = (rng: Rng): [string, string][] => {
    const wanted = between(rng, 1, 4);
    const packages: [string, string][] = [];

    while (packages.length < wanted) {
        const name = packages.length > 0 && chance(rng, 0.3) ? (packages[0] as [string, string])[0] : pick(rng, NAMES);
        const version = pick(rng, VERSIONS);

        if (!packages.some(([existing, other]) => existing === name && other === version)) {
            packages.push([name, version]);
        }
    }

    return packages;
};

const genPaths = (rng: Rng, packages: [string, string][]): [string, string][][][] =>
    packages.map(() =>
        Array.from({ length: between(rng, 0, 3) }, () => Array.from({ length: between(rng, 1, 3) }, (): [string, string] => [pick(rng, NAMES), pick(rng, VERSIONS)])),
    );

const genAnswer = (rng: Rng, packages: [string, string][]): { body: string; odd: boolean } => {
    let odd = false;
    const results: Record_[] = packages.map(() => {
        if (chance(rng, 0.4)) {
            return pick(rng, [{}, { vulns: [] }, { vulns: null }, { next_page_token: "x" }]);
        }

        const generated = genVulns(rng);

        odd ||= generated.odd;

        return chance(rng, 0.1) ? { next_page_token: "t", vulns: generated.vulns } : { vulns: generated.vulns };
    });

    // Node reads the answer for the packages it asked about and ignores a longer list.
    if (chance(rng, 0.05)) {
        results.push({ vulns: [genRecord(rng)] });
    }

    return { body: JSON.stringify({ results }), odd };
};

/** The records Node's `fetchVulnerabilities` maps for these packages, or `undefined` when a throw emptied the scan. */
const mapAnswer = async (packages: [string, string][], body: string): Promise<Map<string, SecurityVulnerability[]>> => {
    const original = globalThis.fetch;

    globalThis.fetch = (async () => new Response(body, { headers: { "content-type": "application/json" }, status: 200 })) as typeof fetch;

    try {
        return await fetchVulnerabilities(packages.map(([name, version]) => {
            return { name, version };
        }));
    } finally {
        globalThis.fetch = original;
    }
};

/** `findDuplicateDependencies` for a lockfile that lists these packages once each. */
const duplicatesOf = (packages: [string, string][]): { name: string; versions: string[] }[] => {
    const versions = new Map<string, Set<string>>();

    for (const [name, version] of packages) {
        const set = versions.get(name) ?? new Set<string>();

        set.add(version);
        versions.set(name, set);
    }

    return [...versions.entries()]
        .filter(([, set]) => set.size > 1)
        .map(([name, set]) => {
            return { name, versions: [...set] };
        })
        .toSorted((a, b) => a.name.localeCompare(b.name));
};

const listedIn = (answer: string, packages: number): number => {
    const parsed = JSON.parse(answer) as { results: { vulns?: unknown[] | null }[] };

    return parsed.results.slice(0, packages).reduce((total, result) => total + (result.vulns?.length ?? 0), 0);
};

/** What the handler writes and the status it exits with, for one case. */
const nodeAnswer = async (input: Omit<AuditCase, "expected" | "n" | "threw">): Promise<{ expected: AuditCase["expected"]; threw: boolean }> => {
    try {
        return await nodeRun(input);
    } catch {
        // A record without a string id gets through `mapOsvVuln` and breaks an emitter: the handler ends in an uncaught error. Exit -1 marks it.
        return { expected: { count: 0, document: "", exit: -1 }, threw: false };
    }
};

const nodeRun = async (input: Omit<AuditCase, "expected" | "n" | "threw">): Promise<{ expected: AuditCase["expected"]; threw: boolean }> => {
    const map = await mapAnswer(input.packages, input.answer);
    const level: SeverityFilter = input.severity ?? "low";
    const entries = input.packages.flatMap(([name, version], index) => {
        const vulnerabilities = map.get(advisoryKey(name, version)) ?? [];

        return vulnerabilities.length > 0 ? [{ dependencyPaths: input.paths[index]?.map((path) => path.map(([pathName, pathVersion]) => {
            return { name: pathName, version: pathVersion };
        })) as DependencyPath[], name, version, vulnerabilities }] : [];
    });
    const filtered = entries.filter((entry) => entry.vulnerabilities.some((vulnerability) => severityPassesFilter(vulnerability.severity, level)));
    const findings = filtered.flatMap((entry) =>
        entry.vulnerabilities.map((vulnerability) => {
            return {
                acknowledged: false,
                bundledIn: [] as string[],
                bundledOnly: false,
                dependencyPaths: entry.dependencyPaths,
                packageName: entry.name,
                packageVersion: entry.version,
                vulnerability,
            };
        }),
    );
    const now = new Date(NOW);
    let document: string;

    switch (input.format) {
        case "csaf": {
            document = `${JSON.stringify(emitCsaf({ findings, now, tool: TOOL, workspaceRoot: WORKSPACE_ROOT }), undefined, 2)}\n`;
            break;
        }

        case "gitlab": {
            document = `${JSON.stringify(emitGitlabDepScan({ findings, now, policyDecisions: [], tool: TOOL, workspaceRoot: WORKSPACE_ROOT }), undefined, 2)}\n`;
            break;
        }

        case "json": {
            const report = buildAuditReport({
                bloomHits: [],
                duplicates: duplicatesOf(input.packages),
                explanations: new Map(),
                filtered,
                now,
                packagesScanned: input.packages.length,
                policyDecisions: [],
                tool: TOOL,
                unauditable: [],
                unknownPolicyTokens: [],
                workspaceRoot: WORKSPACE_ROOT,
            });

            document = `${JSON.stringify(report, undefined, 2)}\n`;
            break;
        }

        case "junit": {
            document = emitJUnitAudit({ findings, now, policyDecisions: [] });
            break;
        }

        case "sarif": {
            document = `${JSON.stringify(emitSarif({ findings, policyDecisions: [], tool: TOOL, unauditable: [], workspaceRoot: WORKSPACE_ROOT }), undefined, 2)}\n`;
            break;
        }
    }

    // `applyExitGate` and `applyFailOnGate` with no policy decision, accepted risk or ignored advisory.
    const byExitCode = input.exitCode && filtered.length > 0;
    const byFailOn = input.failOn !== null && filtered.some((entry) => entry.vulnerabilities.some((vulnerability) => severityPassesFilter(vulnerability.severity, input.failOn as SeverityFilter)));
    let count = 0;

    for (const list of map.values()) {
        count += list.length;
    }

    return { expected: { count, document, exit: byExitCode || byFailOn ? 1 : 0 }, threw: map.size === 0 && listedIn(input.answer, input.packages.length) > 0 };
};

const RANGES = [
    "^1.0.0", "^1.2.3", "^0.1.2", "^0.0.3", "^0", "^0.0", "^1", "^1.2", "^1.x", "^1.2.3-beta.2", "^0.0.1-pre",
    "~1.2.3", "~1.2", "~1", "~0.2.3", "~1.2.3-beta.2", "1.x", "1.2.x", "1.*", "*", "", "x", "1", "1.2", "1.2.3", "=1.2.3", "1.2.3-beta.2",
    ">=1.0.0", ">1.2.3", "<2.0.0", "<=1.2.3", ">=1.0.0 <2.0.0", ">=1 <2", ">1", ">1.2", "<=1", "<=1.2", ">=1.2", "<1.2", "<1",
    "1.0.0 || 2.0.0", "^1.0.0 || ^2.0.0", "<1.0.0 || >=2.0.0 <3.0.0-0", "1.0.0 - 2.0.0", "1 - 2", "1.2 - 1.3", "1.2.3 - 2.3.4", "1.x - 2.x", "1.0.0 - 1.2.3-beta.2",
    ">=1.2.3-beta.2 <1.2.3", ">=1.2.3-beta.1", "<1.2.3-beta.5", ">= 1.0.0", ">= 1.0.0 < 2.0.0", "^ 1.2.3", "~ 1.2.3",
    "latest", "next", "workspace:*", "workspace:^1.0.0", "npm:foo@^1.0.0", "github:a/b", "git+https://x/y.git", "file:../x", "link:../x", "https://x/y.tgz",
    "v1.2.3", "^v1.2.3", "1.2.3+build", "1.2.3-beta.2+b", "~> 1.2", "||", "^", "1.2.3.4", "01.2.3", "a.b.c", "1.2.x-beta",
];
const SATISFIES_VERSIONS = ["0.0.1", "0.0.3", "0.1.2", "0.2.3", "1.0.0", "1.2.0", "1.2.3", "1.2.4", "1.3.0", "1.9.9", "2.0.0", "2.3.4", "3.0.0", "1.2.3-beta.1", "1.2.3-beta.2", "1.2.3-beta.5", "1.3.0-0", "2.0.0-0", "2.0.0-rc.1", "0.0.1-pre", "1.2.3+build", "1.0.0-0", "v1.2.3", "1.2", "x", ""];

const genSatisfies = (): SatisfiesCase[] =>
    RANGES.flatMap((range) =>
        SATISFIES_VERSIONS.map((version) => {
            return { expected: satisfies(version, range), range, version };
        }),
    );

const GRAPH_NAMES = ["a", "b", "c", "d", "e", "f", "g", "@s/h", "i-j"];
const GRAPH_VERSIONS = ["1.0.0", "1.2.3", "2.0.0", "2.3.4", "1.0.0-beta.1", "0.1.0", "3.0.0"];
const GRAPH_SPECIFIERS = [...GRAPH_VERSIONS, "^1.0.0", "^1.2.0", "~1.2.3", ">=1.0.0", "^2.0.0", "*", "1.x", "latest", "workspace:*", "^0.1.0", "<3.0.0", "npm:b@1", "^1.0.0-beta.1", "1.0.0 || 2.0.0", "link:../x"];

const genPairs = (rng: Rng, probability: number): [string, string[]][] => {
    if (!chance(rng, probability)) {
        return [];
    }

    const names = [...new Set(Array.from({ length: between(rng, 1, 2) }, () => pick(rng, GRAPH_NAMES)))];

    return names.map((name): [string, string[]] => [name, [...new Set(Array.from({ length: between(rng, 1, 2) }, () => pick(rng, GRAPH_SPECIFIERS)))]]);
};

const genGraph = (rng: Rng, n: number): GraphCase => {
    const entries: GraphEntry[] = [];

    for (const name of GRAPH_NAMES) {
        for (const version of GRAPH_VERSIONS) {
            if (chance(rng, 0.3)) {
                entries.push({ dependencies: genPairs(rng, 0.55), name, optionalDependencies: genPairs(rng, 0.1), peerDependencies: genPairs(rng, 0.15), version });
            }
        }
    }

    const roots = Array.from({ length: between(rng, 1, 6) }, (): [string, string] => [pick(rng, GRAPH_NAMES), pick(rng, GRAPH_SPECIFIERS)]);
    const targets = Array.from({ length: 4 }, (_, index): [string, string] => {
        const entry = entries.length > 0 && index < 3 ? pick(rng, entries) : undefined;

        return entry ? [entry.name, entry.version] : [pick(rng, GRAPH_NAMES), pick(rng, GRAPH_VERSIONS)];
    });
    const graph: LockfileGraph = {
        entries: entries.map((entry) => {
            const record = (pairs: [string, string[]][]): Record<string, string[]> | undefined => (pairs.length > 0 ? Object.fromEntries(pairs) : undefined);

            return { dependencies: record(entry.dependencies), name: entry.name, optionalDependencies: record(entry.optionalDependencies), peerDependencies: record(entry.peerDependencies), version: entry.version };
        }),
        roots: roots.map(([name, version]) => {
            return { name, version };
        }),
    };
    const expected = targets.map(([name, version]) => {
        try {
            return buildDependencyPaths(graph, { name, version }).map((path) => path.map((node): [string, string] => [node.name, node.version]));
        } catch {
            return null;
        }
    });

    return { entries, expected, n, roots, targets };
};

const LEVELS: (SeverityFilter | null)[] = [null, null, "low", "medium", "high", "critical"];

export const generateCorpus = async (): Promise<AuditCorpus> => {
    const rng = mulberry32(SEED);
    const cases: AuditCase[] = [];

    for (let n = 0; n < CASES; n += 1) {
        const packages = genPackages(rng);
        const { body, odd } = genAnswer(rng, packages);
        const input = {
            answer: body,
            exitCode: chance(rng, 0.35),
            failOn: pick(rng, LEVELS),
            format: FORMATS[n % FORMATS.length] as Format,
            odd,
            packages,
            paths: genPaths(rng, packages),
            severity: pick(rng, LEVELS),
        };
        const { expected, threw } = await nodeAnswer(input);

        cases.push({ ...input, expected, n, threw });
    }

    const graphRng = mulberry32(SEED + 1);

    return { cases, graphs: Array.from({ length: 400 }, (_, n) => genGraph(graphRng, n)), satisfies: genSatisfies() };
};

/** One case per line, so a change to one case shows as one changed line. */
export const renderCorpus = (corpus: AuditCorpus): string => {
    const section = (key: string, items: unknown[]): string => `  ${JSON.stringify(key)}: [\n${items.map((entry) => `    ${JSON.stringify(entry)}`).join(",\n")}\n  ]`;

    return `{\n  "version": 1,\n${section("cases", corpus.cases)},\n${section("graphs", corpus.graphs)},\n${section("satisfies", corpus.satisfies)}\n}\n`;
};
