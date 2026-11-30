#!/usr/bin/env node
/**
 * Count the hand-overs of the native binary to Node that a test run actually hit: the "parity debt".
 *
 * With `VIS_DECLINE_LOG=<file>` set, the binary appends one `command<TAB>kind<TAB>reason` line to the file for every run it
 * hands to Node (`process::delegate_because` in `native/cli/src/process.rs`). `kind` is `R` (ruled: Node owns the command for
 * good), `J` (user JavaScript or a terminal UI) or `P` (a parity fallback, the kind meant to go away). The parity suites
 * pass the variable on to the binary (see `__tests__/native/decline-log-setup.ts`), and CI runs this script on the log after
 * the tests (`.github/workflows/ci.yml`).
 *
 * Usage (needs Node >= 22.18, where type stripping is on by default):
 *   node scripts/decline-census.ts <log> [output-directory]
 *
 * Writes `decline-census.md` and `decline-census.json` to the output directory (the log's own directory by default), and
 * prints the markdown. Exits 1 when a line of the log is malformed (no valid kind, or an empty reason), after writing both.
 */

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const KINDS = ["P", "J", "R"] as const;

export type Kind = (typeof KINDS)[number];

export interface Handover {
    command: string;
    kind: Kind;
    reason: string;
}

export interface Row extends Handover {
    count: number;
}

export interface InvalidLine {
    line: number;
    problem: string;
    text: string;
}

export interface Census {
    /** The rows, most hit first. */
    rows: Row[];
    /** The hand-overs counted, per kind. */
    totals: Record<Kind, number>;
}

const isKind = (value: string): value is Kind => (KINDS as readonly string[]).includes(value);

/**
 * The reason with what differs from machine to machine taken out, so the same reason counts together: absolute paths, and
 * long runs of digits or hex (process ids, ports, hashes, temporary directory suffixes).
 */
export const normalizeReason = (reason: string): string =>
    reason
        .replaceAll(/(?<![\w.])(?:[A-Za-z]:[\\/]|~?\/)[^\s`'"),;:]+/g, "<path>")
        .replaceAll(/\b[\da-f]{12,}\b/gi, "<hex>")
        .replaceAll(/\b\d{4,}\b/g, "<n>")
        .trim();

/** The hand-overs of a log, and the lines that are not one: a missing field, a kind other than `R`, `J` or `P`, an empty reason. */
export const parseLog = (text: string): { handovers: Handover[]; invalid: InvalidLine[] } => {
    const handovers: Handover[] = [];
    const invalid: InvalidLine[] = [];

    for (const [index, raw] of text.split("\n").entries()) {
        const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;

        if (line === "") {
            continue;
        }

        const fields = line.split("\t");
        const fail = (problem: string): void => {
            invalid.push({ line: index + 1, problem, text: line });
        };

        if (fields.length !== 3) {
            fail(`expected 3 tab separated fields, found ${String(fields.length)}`);
            continue;
        }

        const [command = "", kind = "", reason = ""] = fields;

        if (!isKind(kind)) {
            fail(`"${kind}" is not a kind (R, J or P)`);
        } else if (command.trim() === "") {
            fail("the command is empty");
        } else if (normalizeReason(reason) === "") {
            fail("the reason is empty");
        } else {
            handovers.push({ command: command.trim(), kind, reason: normalizeReason(reason) });
        }
    }

    return { handovers, invalid };
};

/** One row per (command, kind, reason), most hit first, ties by kind (`P` first), command, then reason. */
export const aggregate = (handovers: Handover[]): Census => {
    const counts = new Map<string, Row>();
    const totals: Record<Kind, number> = { J: 0, P: 0, R: 0 };

    for (const handover of handovers) {
        const key = JSON.stringify([handover.command, handover.kind, handover.reason]);
        const row = counts.get(key);

        if (row === undefined) {
            counts.set(key, { ...handover, count: 1 });
        } else {
            row.count += 1;
        }

        totals[handover.kind] += 1;
    }

    const rows = [...counts.values()].toSorted(
        (a, b) =>
            b.count - a.count || KINDS.indexOf(a.kind) - KINDS.indexOf(b.kind) || a.command.localeCompare(b.command, "en") || a.reason.localeCompare(b.reason, "en"),
    );

    return { rows, totals };
};

const cell = (text: string): string => text.replaceAll("|", String.raw`\|`);

export const renderMarkdown = (census: Census, invalid: InvalidLine[] = []): string => {
    const lines = [
        "## Native decline census",
        "",
        `Hand-overs to Node hit by the parity suites: ${KINDS.map((kind) => `${kind} ${String(census.totals[kind])}`).join(", ")}. \`P\` is the parity debt.`,
        "",
        "| Command | Kind | Reason | Count |",
        "| --- | --- | --- | ---: |",
        ...census.rows.map((row) => `| \`${cell(row.command)}\` | ${row.kind} | ${cell(row.reason)} | ${String(row.count)} |`),
    ];

    if (census.rows.length === 0) {
        lines.push("| _none_ | | | 0 |");
    }

    if (invalid.length > 0) {
        lines.push("", `### Malformed log lines (${String(invalid.length)})`, "", ...invalid.map((entry) => `- line ${String(entry.line)}: ${entry.problem}: \`${entry.text.replaceAll("\t", "\\t")}\``));
    }

    return `${lines.join("\n")}\n`;
};

export const renderJson = (census: Census, invalid: InvalidLine[] = []): string => `${JSON.stringify({ invalid, rows: census.rows, totals: census.totals }, undefined, 2)}\n`;

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const [log, directory] = process.argv.slice(2);

    if (log === undefined) {
        // eslint-disable-next-line no-console
        console.error("usage: decline-census.ts <log> [output-directory]");
        process.exit(2);
    }

    let text = "";

    try {
        text = readFileSync(log, "utf8");
    } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
            throw error;
        }
    }

    const { handovers, invalid } = parseLog(text);
    const census = aggregate(handovers);
    const output = resolve(directory ?? dirname(log));
    const markdown = renderMarkdown(census, invalid);

    mkdirSync(output, { recursive: true });
    writeFileSync(join(output, "decline-census.md"), markdown);
    writeFileSync(join(output, "decline-census.json"), renderJson(census, invalid));
    process.stdout.write(markdown);

    if (invalid.length > 0) {
        process.exit(1);
    }
}
