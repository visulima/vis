import { strip } from "@visulima/colorize";

/**
 * Runner-agnostic check for "this target executed zero tests".
 *
 * vis does not know which test runner a target uses, so this reads the summary
 * lines the common runners print and only claims a zero-test run when it
 * recognises one of them and every count it finds is zero. Output with no
 * recognised summary is never flagged, so a non-test task cannot trip it.
 *
 * Recognised shapes:
 * - vitest / jest: `Tests  1 passed | 2 skipped (3)`, `Tests:  233 skipped, 233 total`,
 *   vitest's `Tests  no tests`, and the no-file messages `No test files found` / `No tests found`.
 * - mocha: `N passing` / `N failing` lines.
 * - node:test: `# pass N` / `# fail N`.
 * - pytest: `=== N passed in 0.1s ===` and `no tests ran` / `collected 0 items`.
 */
export const hasZeroExecutedTests = (terminalOutput: string | undefined): boolean => {
    if (terminalOutput === undefined || terminalOutput.length === 0) {
        return false;
    }

    const text = strip(terminalOutput);
    let recognised = false;
    let executed = 0;

    // vitest and jest summary lines. The body must carry a count, so an unrelated log line that starts with "Tests" is ignored.
    for (const match of text.matchAll(/^\s*Tests:?\s+(.*)$/gm)) {
        const body = match[1] ?? "";

        if (!/\d+\s+(?:passed|failed|skipped|todo|total)\b|\bno tests\b/i.test(body)) {
            continue;
        }

        recognised = true;

        for (const count of body.matchAll(/(\d+)\s+(?:passed|failed)\b/g)) {
            executed += Number(count[1]);
        }
    }

    if (/^\s*No test files found\b/im.test(text) || /^\s*No tests found\b/im.test(text)) {
        recognised = true;
    }

    // mocha
    for (const match of text.matchAll(/^\s*(\d+) (?:passing|failing)\b/gm)) {
        recognised = true;
        executed += Number(match[1]);
    }

    // node:test (`# pass 3`, `# fail 0`)
    for (const match of text.matchAll(/^# (?:pass|fail) (\d+)\s*$/gm)) {
        recognised = true;
        executed += Number(match[1]);
    }

    // pytest
    if (/\bno tests ran\b/i.test(text) || /\bcollected 0 items\b/i.test(text)) {
        recognised = true;
    }

    for (const match of text.matchAll(/^=+ (?:.*\s)?(\d+) (?:passed|failed)\b.* in [\d.]+s\b/gm)) {
        recognised = true;
        executed += Number(match[1]);
    }

    return recognised && executed === 0;
};
