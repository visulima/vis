/**
 * CLI tips system - displays contextual hints after command execution.
 *
 * Features (per vite-plus RFC):
 * - Probabilistic frequency control with per-tip cooldowns
 * - Contextual matching based on command, args, and success state
 * - Rate-limited globally (max 1 tip per 5 minutes)
 * - Per-tip cooldown tracking (each tip has its own cooldown)
 * - Suppressed in CI/test environments
 * - Dimmed styling to avoid being intrusive
 */

import { ensureDirSync, isAccessibleSync, readJsonSync, writeFileSync } from "@visulima/fs";
import { join } from "@visulima/path";
import isInCi from "is-in-ci";

import { TIP_TABLE, tipMessageFor, tipRuleMatches } from "./tips-table";
import { getVisStateDir } from "./vis-paths";

interface TipContext {
    args: string[];
    command: string;
    /** A `Dockerfile` exists at the workspace root. */
    hasDockerfile?: boolean;
    /** A `.dockerignore` exists at the workspace root. */
    hasDockerignore?: boolean;
    /** A `vercel.json` / `.vercel/` exists at the workspace root. */
    hasVercelConfig?: boolean;
    hasVisConfig?: boolean;
    success: boolean;
}

interface Tip {
    /** Per-tip cooldown in milliseconds. Default: GLOBAL_COOLDOWN_MS */
    cooldownMs?: number;
    /** Unique identifier for per-tip cooldown tracking */
    id: string;
    matches: (context: TipContext) => boolean;
    message: (context: TipContext) => string;
    /** Probability of showing when matched (0.0 - 1.0). Default: 1.0 */
    probability?: number;
}

const GLOBAL_COOLDOWN_MS = 5 * 60 * 1000; // 5 minutes
const STATE_FILE = join(getVisStateDir(), "tips.json");

interface TipState {
    /** Last time any tip was shown (global rate limit) */
    lastGlobal: number;
    /** Per-tip cooldown timestamps keyed by tip id */
    perTip: Record<string, number>;
}

const readState = (): TipState => {
    try {
        if (isAccessibleSync(STATE_FILE)) {
            const state = readJsonSync(STATE_FILE) as unknown as { perTip?: unknown } | null;

            // A file that holds something else (`null`, a list, no `perTip`) is as good as a corrupted one.
            if (typeof state === "object" && state !== null && typeof state.perTip === "object" && state.perTip !== null) {
                return state as unknown as TipState;
            }
        }
    } catch {
        // Corrupted state, reset
    }

    return { lastGlobal: 0, perTip: {} };
};

const writeState = (state: TipState): void => {
    try {
        ensureDirSync(getVisStateDir());
        writeFileSync(STATE_FILE, JSON.stringify(state));
    } catch {
        // Non-critical, skip
    }
};

/** The tips of `tips-table.ts`, the table the native binary reads too, as matchers and messages. */
const tips: Tip[] = TIP_TABLE.map((definition) => {
    return {
        ...(definition.cooldownMs === undefined ? {} : { cooldownMs: definition.cooldownMs }),
        id: definition.id,
        matches: (context: TipContext) => tipRuleMatches(definition.when, context),
        message: (context: TipContext) => tipMessageFor(definition.message, context.command),
        ...(definition.probability === undefined ? {} : { probability: definition.probability }),
    };
});

/**
 * Show a contextual tip if rate-limits allow and a tip matches.
 *
 * Flow:
 * 1. Check environment (skip in CI/test).
 * 2. Check global cooldown (max 1 tip per 5 minutes).
 * 3. Find matching tips, filter by per-tip cooldowns.
 * 4. Apply probability filter.
 * 5. Show the first surviving tip, update state.
 */
const showTip = (context: TipContext): void => {
    // Skip in test/CI environments
    if (process.env.VIS_CLI_TEST || isInCi) {
        return;
    }

    // A tip is a hint for a person at a terminal, like the upgrade notice and the sponsor line: piped or
    // redirected stderr gets none, so the output of a piped run is the same on every run.
    if (!process.stderr.isTTY) {
        return;
    }

    const now = Date.now();
    const state = readState();

    // Global rate limit
    if (now - state.lastGlobal < GLOBAL_COOLDOWN_MS) {
        return;
    }

    // Find matching tips, respecting per-tip cooldowns
    const candidates = tips.filter((tip) => {
        if (!tip.matches(context)) {
            return false;
        }

        const lastShown = state.perTip[tip.id] ?? 0;
        const cooldown = tip.cooldownMs ?? GLOBAL_COOLDOWN_MS;

        return now - lastShown >= cooldown;
    });

    if (candidates.length === 0) {
        return;
    }

    // Apply probabilistic filtering
    const selected = candidates.find((tip) => {
        const probability = tip.probability ?? 1;

        // eslint-disable-next-line sonarjs/pseudo-random -- tip-of-the-day display: not security-sensitive
        return Math.random() < probability;
    });

    if (!selected) {
        return;
    }

    const message = selected.message(context);

    if (!message) {
        return;
    }

    // Dimmed styling
    process.stderr.write(`\n\u001B[2mtip: ${message}\u001B[0m\n`);

    // Update state
    state.lastGlobal = now;
    state.perTip[selected.id] = now;
    writeState(state);
};

export type { Tip, TipContext };
export { showTip, tips };
