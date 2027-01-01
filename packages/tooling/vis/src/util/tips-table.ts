/**
 * The tips `vis` shows after a command, as data: when each one matches, how often it may show and what it says.
 *
 * This is the one table. `src/util/tips.ts` evaluates it for the Node CLI, and the native binary reads the same table from
 * `native/cli/src/tips.json` (`renderNativeTipTable` is that file's text), so a tip added, reworded or re-weighted here
 * reaches both. `__tests__/native/tips-table.test.ts` fails until the file is regenerated:
 * `VIS_UPDATE_TIP_TABLE=1 pnpm exec vitest run __tests__/native/tips-table.test.ts`.
 *
 * A rule is the conjunction of its keys; a key that is left out asks nothing. Only these shapes exist because both
 * evaluators have to implement every one of them.
 */

/** The facts about the command that ran, and the workspace, that a rule can ask for. */
interface TipRule {
    /** None of these may be among the command's arguments. */
    argsExclude?: string[];

    /** Every one of these must be among the command's arguments. */
    argsInclude?: string[];

    /** The command must be one of these. */
    commands?: string[];

    /** A `Dockerfile` must (`true`) or must not (`false`) exist at the workspace root. */
    hasDockerfile?: boolean;

    /** A `.dockerignore` must or must not exist at the workspace root. */
    hasDockerignore?: boolean;

    /** A `vercel.json` or `.vercel` must or must not exist at the workspace root. */
    hasVercelConfig?: boolean;

    /** The workspace must or must not have a vis config. */
    hasVisConfig?: boolean;

    /** The command must not be any of these. */
    notCommands?: string[];

    /** The command must have succeeded. */
    success?: boolean;
}

/** What a tip says: one text, or one text per command (a command that has none says nothing). */
type TipMessage = { byCommand: Record<string, string> } | string;

interface TipDefinition {
    /** Per-tip cooldown in milliseconds. Default: the global cooldown (five minutes). */
    cooldownMs?: number;

    /** Unique identifier for per-tip cooldown tracking. */
    id: string;

    message: TipMessage;

    /** Probability of showing when matched (0.0 - 1.0). Default: 1.0. */
    probability?: number;

    /** When the tip matches. */
    when: TipRule;
}

const MINUTE = 60 * 1000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** The facts a {@link TipRule} is asked about. */
interface TipFacts {
    args: string[];
    command: string;
    hasDockerfile?: boolean;
    hasDockerignore?: boolean;
    hasVercelConfig?: boolean;
    hasVisConfig?: boolean;
    success: boolean;
}

/** Whether `rule` holds for `facts`. The native evaluator (`native/cli/src/run/notices/tips.rs`) does the same, key by key. */
const tipRuleMatches = (rule: TipRule, facts: TipFacts): boolean => {
    if (rule.commands !== undefined && !rule.commands.includes(facts.command)) {
        return false;
    }

    if (rule.notCommands?.includes(facts.command)) {
        return false;
    }

    if (rule.success !== undefined && rule.success !== facts.success) {
        return false;
    }

    if (rule.argsInclude?.some((argument) => !facts.args.includes(argument))) {
        return false;
    }

    if (rule.argsExclude?.some((argument) => facts.args.includes(argument))) {
        return false;
    }

    return (
        (rule.hasDockerfile === undefined || rule.hasDockerfile === Boolean(facts.hasDockerfile))
        && (rule.hasDockerignore === undefined || rule.hasDockerignore === Boolean(facts.hasDockerignore))
        && (rule.hasVercelConfig === undefined || rule.hasVercelConfig === Boolean(facts.hasVercelConfig))
        && (rule.hasVisConfig === undefined || rule.hasVisConfig === Boolean(facts.hasVisConfig))
    );
};

/** The text of a tip for `command`: empty when the tip has none for it. */
const tipMessageFor = (message: TipMessage, command: string): string => {
    if (typeof message === "string") {
        return message;
    }

    return Object.hasOwn(message.byCommand, command) ? (message.byCommand[command] ?? "") : "";
};

const TIP_TABLE: TipDefinition[] = [
    {
        cooldownMs: 30 * MINUTE,
        id: "short-aliases",
        message: {
            byCommand: {
                install: "You can use 'vis i' as a shorthand for 'vis install'",
                link: "You can use 'vis ln' as a shorthand for 'vis link'",
                remove: "You can use 'vis rm' as a shorthand for 'vis remove'",
                uninstall: "You can use 'vis rm' as a shorthand for 'vis uninstall'",
                update: "You can use 'vis up' as a shorthand for 'vis update'",
            },
        },
        probability: 0.5,
        when: { commands: ["install", "link", "remove", "uninstall", "update"] },
    },
    {
        id: "use-exec",
        message: "Use 'vis exec' to run locally installed binaries without downloading.",
        when: { commands: ["dlx"], success: true },
    },
    {
        id: "security-check",
        message: "Add --security to check for known vulnerabilities via OSV.dev",
        probability: 0.3,
        when: { argsExclude: ["--security"], commands: ["check", "update"], success: true },
    },
    {
        cooldownMs: HOUR,
        id: "ai-analysis",
        message: "Add --ai to run AI analysis on outdated packages before updating.",
        probability: 0.2,
        when: { argsExclude: ["--ai"], commands: ["check", "update"], success: true },
    },
    {
        cooldownMs: DAY,
        id: "socket-security",
        message: "Enable Socket.dev in vis.config.ts for security scores and supply chain alerts: security.socket.enabled = true",
        probability: 0.15,
        when: { commands: ["install", "update", "check"], success: true },
    },
    {
        id: "dedupe-after-install",
        message: "Run 'vis dedupe' periodically to remove duplicate dependencies.",
        probability: 0.15,
        when: { commands: ["install"], success: true },
    },
    {
        cooldownMs: 12 * HOUR,
        id: "doctor-checkup",
        message: "Run 'vis doctor' for a full project health check — outdated, security, duplicates, and optimizations in one view.",
        probability: 0.25,
        when: { commands: ["install", "add", "update"], success: true },
    },
    {
        cooldownMs: 7 * DAY,
        id: "init-config",
        message: "Run 'vis init' to create a vis.config.ts with secure defaults — supply chain protection enabled automatically.",
        probability: 0.4,
        when: { commands: ["install", "run"], hasVisConfig: false, success: true },
    },
    {
        id: "why-command",
        message: "Use 'vis why <package>' to understand why a dependency is installed.",
        probability: 0.3,
        when: { commands: ["outdated"], success: true },
    },
    {
        id: "graph-command",
        message: "Use 'vis graph' to visualize your project dependency graph.",
        probability: 0.1,
        when: { commands: ["run"], success: true },
    },
    {
        id: "affected-command",
        message: "Use 'vis affected <target>' to run tasks only on changed projects.",
        probability: 0.2,
        when: { argsExclude: ["--projects"], commands: ["run"], success: true },
    },
    {
        id: "pm-cache",
        message: "Use 'vis pm cache dir' to find your package manager's cache location.",
        probability: 0.1,
        when: { commands: ["install"], success: true },
    },
    {
        id: "create-editor",
        message: "Add --editor vscode to generate VS Code configuration during project creation.",
        probability: 0.5,
        when: { commands: ["create"], success: true },
    },
    {
        id: "env-pin",
        message: "Use 'vis env pin <version>' to pin the Node.js version for your project.",
        probability: 0.5,
        when: { argsInclude: ["install"], commands: ["env"], success: true },
    },
    {
        cooldownMs: 12 * HOUR,
        id: "docker-lint",
        message: "Found a Dockerfile — run 'vis docker lint' to check it against hadolint best practices.",
        probability: 0.3,
        when: { hasDockerfile: true, notCommands: ["docker"], success: true },
    },
    {
        cooldownMs: DAY,
        id: "docker-ignore",
        message: "No .dockerignore next to your Dockerfile — run 'vis ignore --write' to shrink the build context.",
        probability: 0.4,
        when: { hasDockerfile: true, hasDockerignore: false, notCommands: ["ignore"], success: true },
    },
    {
        cooldownMs: DAY,
        id: "vercel-ignore",
        message: "Deploying to Vercel? Run 'vis ignore --target=vercel --write' to generate a deduped .vercelignore.",
        probability: 0.25,
        when: { hasVercelConfig: true, notCommands: ["ignore"], success: true },
    },
    {
        id: "upgrade-check",
        message: "Run 'vis self-update --check' to see if a newer version of vis is available.",
        // Very low probability: an occasional reminder.
        probability: 0.05,
        when: { notCommands: ["self-update"], success: true },
    },
];

/** The text of `native/cli/src/tips.json`. */
const renderNativeTipTable = (): string => `${JSON.stringify(TIP_TABLE, undefined, 4)}\n`;

export type { TipDefinition, TipFacts, TipMessage, TipRule };
export { renderNativeTipTable, TIP_TABLE, tipMessageFor, tipRuleMatches };
