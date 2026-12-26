#!/usr/bin/env node
/**
 * Splits the vis test files over parallel CI jobs and proves that every file ran exactly once.
 *
 * The suite is dominated by the native parity files, which differ by a factor of fifty in run time, so a split by file
 * count (`vitest --shard`) leaves one job with most of the minutes. This script balances by weight instead:
 *
 *   plan    <shards> <weights.json> <list.json> <plan.json>
 *                                                  reads `vitest list --filesOnly --json=<list.json>` (run it in the package) and writes the plan
 *   files   <plan.json> <shard>                    prints the files of one shard (1-based), one per line
 *   report  <plan.json> <shard> <log> <out.json>  reads what the shard's vitest run printed and writes what it ran
 *   verify  <plan.json> <reports-dir> <weights.json> [summary]
 *                                                  fails unless the reports prove one run of each planned file
 *
 * The weights file lists only the heavy files (seconds each); every other file, including one added after the weights
 * were measured, weighs `default`. A stale or missing entry costs balance, never a test: coverage is checked against
 * the file list of the commit itself, not against the weights.
 *
 * Plain Node with no dependencies, so the gate job can run it without installing anything.
 */

import { createHash } from "node:crypto";
import { appendFileSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";

const fail = (message) => {
    process.stderr.write(`::error::${message}\n`);
    process.exit(1);
};

const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));

const stripAnsi = (text) => text.replaceAll(/\u001B\[[0-9;]*[A-Za-z]/gu, "");

/** Greedy longest-first: each file goes to the lightest shard. Deterministic for one list and one weights file. */
const plan = (files, shardCount, weights) => {
    const weightOf = (file) => weights.files[file] ?? weights.default;
    const shards = Array.from({ length: shardCount }, () => ({ files: [], weight: 0 }));
    const ordered = [...files].toSorted((a, b) => weightOf(b) - weightOf(a) || (a < b ? -1 : 1));

    for (const file of ordered) {
        const lightest = shards.reduce((best, shard) => (shard.weight < best.weight ? shard : best));

        lightest.files.push(file);
        lightest.weight += weightOf(file);
    }

    return shards.map((shard) => ({ files: shard.files.toSorted(), weight: shard.weight }));
};

const parseLog = (text) => {
    const files = [];
    let ended;

    for (const line of stripAnsi(text).split("\n")) {
        const file = /\[files\] (\d+)\/(\d+) (\S+) (\S+) \((\d+) tests?, ([\d.]+)s\)/u.exec(line);

        if (file !== null) {
            files.push({ file: file[4], seconds: Number(file[6]), state: file[3], tests: Number(file[5]) });
            continue;
        }

        const end = /\[files\] run ended, (\d+)\/(\d+) files finished/u.exec(line);

        if (end !== null) {
            ended = { finished: Number(end[1]), total: Number(end[2]) };
        }
    }

    return { ended, files };
};

const [command, ...args] = process.argv.slice(2);

if (command === "plan") {
    const [shardsArgument, weightsPath, listPath, planPath] = args;
    const shardCount = Number(shardsArgument);
    const weights = readJson(weightsPath);
    // `vitest list --filesOnly --json=<file>` writes absolute paths; the progress reporter prints them relative to the
    // package, so the plan uses the same form (run from the package directory).
    const files = [...new Set(readJson(listPath).map((entry) => relative(process.cwd(), entry.file).split(sep).join("/")))].toSorted();

    if (!Number.isInteger(shardCount) || shardCount < 1) {
        fail(`the shard count must be a positive integer, got '${shardsArgument}'`);
    }

    if (files.length < shardCount) {
        fail(`vitest listed ${String(files.length)} test file(s) for ${String(shardCount)} shard(s); a shard would find no tests`);
    }

    const stale = Object.keys(weights.files).filter((file) => !files.includes(file));

    if (stale.length > 0) {
        process.stderr.write(`::warning::${String(stale.length)} weight entr${stale.length === 1 ? "y" : "ies"} name no test file any more: ${stale.join(", ")}\n`);
    }

    const shards = plan(files, shardCount, weights);

    writeFileSync(
        planPath,
        `${JSON.stringify({ hash: createHash("sha256").update(files.join("\n")).digest("hex"), shards: shards.map((shard) => shard.files), total: files.length }, undefined, 2)}\n`,
    );
    shards.forEach((shard, index) => process.stderr.write(`shard ${String(index + 1)}/${String(shardCount)}: ${String(shard.files.length)} files, planned weight ${String(shard.weight)}s\n`));
} else if (command === "files") {
    const [planPath, shard] = args;
    const { shards } = readJson(planPath);
    const files = shards[Number(shard) - 1];

    if (files === undefined || files.length === 0) {
        fail(`shard ${shard} has no files in the plan`);
    }

    process.stdout.write(`${files.join("\n")}\n`);
} else if (command === "report") {
    const [planPath, shard, logPath, outPath] = args;
    const { shards } = readJson(planPath);
    const parsed = parseLog(readFileSync(logPath, "utf8"));

    writeFileSync(
        outPath,
        `${JSON.stringify({ ended: parsed.ended ?? null, planned: shards[Number(shard) - 1], ran: parsed.files, shard: Number(shard) }, undefined, 2)}\n`,
    );
} else if (command === "verify") {
    const [planPath, reportsDirectory, weightsPath, summaryPath] = args;
    const weights = readJson(weightsPath);
    const { shards, total } = readJson(planPath);
    const problems = [];
    const reports = new Map();

    for (const entry of readdirSync(reportsDirectory, { recursive: true })) {
        if (!String(entry).endsWith("report.json")) {
            continue;
        }

        const report = readJson(join(reportsDirectory, String(entry)));

        if (reports.has(report.shard)) {
            problems.push(`shard ${String(report.shard)} reported twice`);
        }

        reports.set(report.shard, report);
    }

    const planned = shards.flat();

    if (new Set(planned).size !== planned.length) {
        problems.push("the plan puts a file in two shards");
    }

    if (planned.length !== total) {
        problems.push(`the plan holds ${String(planned.length)} files but vitest listed ${String(total)}`);
    }

    const rows = [];
    let allFiles = 0;
    let allTests = 0;

    for (const [index, files] of shards.entries()) {
        const shard = index + 1;
        const report = reports.get(shard);

        if (report === undefined) {
            problems.push(`shard ${String(shard)} left no report`);
            continue;
        }

        if (JSON.stringify(report.planned) !== JSON.stringify(files)) {
            problems.push(`shard ${String(shard)} was given a different file list than the plan of this run`);
        }

        const ranFiles = report.ran.map((entry) => entry.file);
        const missing = files.filter((file) => !ranFiles.includes(file));
        const extra = ranFiles.filter((file) => !files.includes(file));
        const tests = report.ran.reduce((sum, entry) => sum + entry.tests, 0);
        const seconds = report.ran.reduce((sum, entry) => sum + entry.seconds, 0);

        if (missing.length > 0) {
            problems.push(`shard ${String(shard)} did not run ${String(missing.length)} planned file(s): ${missing.slice(0, 5).join(", ")}`);
        }

        if (extra.length > 0) {
            problems.push(`shard ${String(shard)} ran ${String(extra.length)} file(s) outside its plan: ${extra.slice(0, 5).join(", ")}`);
        }

        if (new Set(ranFiles).size !== ranFiles.length) {
            problems.push(`shard ${String(shard)} ran a file twice`);
        }

        if (report.ran.length === 0 || tests === 0) {
            problems.push(`shard ${String(shard)} found no tests`);
        }

        const bad = report.ran.filter((entry) => entry.state !== "passed" && entry.state !== "skipped");

        if (bad.length > 0) {
            problems.push(`shard ${String(shard)} has ${String(bad.length)} file(s) that did not pass: ${bad.slice(0, 5).map((entry) => `${entry.file} (${entry.state})`).join(", ")}`);
        }

        if (report.ended === null || report.ended.finished !== files.length || report.ended.total !== files.length) {
            problems.push(`shard ${String(shard)} ended with ${JSON.stringify(report.ended)}, expected ${String(files.length)}/${String(files.length)} files`);
        }

        allFiles += report.ran.length;
        allTests += tests;
        rows.push(`| ${String(shard)} | ${String(files.length)} | ${String(report.ran.length)} | ${String(tests)} | ${String(Math.round(seconds))} |`);
    }

    for (const shard of reports.keys()) {
        if (shard < 1 || shard > shards.length) {
            problems.push(`a report names shard ${String(shard)}, the plan has ${String(shards.length)}`);
        }
    }

    const unweighed = [...reports.values()]
        .flatMap((report) => report.ran)
        .filter((entry) => entry.seconds >= weights.threshold && weights.files[entry.file] === undefined)
        .map((entry) => `${entry.file} (${String(Math.round(entry.seconds))}s)`);

    if (unweighed.length > 0) {
        process.stderr.write(`::warning::${String(unweighed.length)} file(s) ran ${String(weights.threshold)}s or more without a weight in vis-test-weights.json, so the plan counts them as ${String(weights.default)}s: ${unweighed.join(", ")}\n`);
    }

    const table = [
        "### vis tests, by shard",
        "",
        "| Shard | Planned files | Ran files | Tests | Sum of file seconds |",
        "| --- | ---: | ---: | ---: | ---: |",
        ...rows,
        `| **all** | **${String(total)}** | **${String(allFiles)}** | **${String(allTests)}** | |`,
        "",
    ].join("\n");

    process.stdout.write(`${table}\n`);

    if (summaryPath !== undefined) {
        appendFileSync(summaryPath, `${table}\n`);
    }

    if (allFiles !== total) {
        problems.push(`the shards ran ${String(allFiles)} files, the plan lists ${String(total)}`);
    }

    if (problems.length > 0) {
        for (const problem of problems) {
            process.stderr.write(`::error::${problem}\n`);
        }

        process.exit(1);
    }

    process.stdout.write(`every one of ${String(total)} files ran once, ${String(allTests)} tests\n`);
} else {
    fail("usage: vis-test-shards.mjs plan|files|report|verify ...");
}
