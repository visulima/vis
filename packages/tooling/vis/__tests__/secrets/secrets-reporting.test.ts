import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { access, mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Toolbox } from "@visulima/cerebro";
import type { Finding, GitFinding } from "@visulima/secret-scanner";
import { maskFinding } from "@visulima/secret-scanner";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";

import type { SecretsFlags } from "../../src/commands/secrets/flags";
import { assertReportingFlags } from "../../src/commands/secrets/flags";
import execute from "../../src/commands/secrets/handler";
import { formatProfile } from "../../src/commands/secrets/report";
import { csvCell, emitSecretsCsv, emitSecretsGitHub, emitSecretsGitlabCodeQuality, emitSecretsJUnit } from "../../src/report/secrets";
import { writeBaseline } from "../../src/secrets/baseline";
import { toSarifUri } from "../../src/secrets/format";
import { formatSuppressed, formatUnusedIgnores, parseReportTargets } from "../../src/secrets/report";

// Fake GitHub PATs matching the bundled `github-pat` rule.
/* eslint-disable no-useless-concat -- split so GitHub push protection doesn't flag the fake tokens */
const PAT_A = "ghp_aB3dE4fG5hI6jK7l" + "M8nO9pQ0rS1tU2vW3xY4";
const PAT_B = "ghp_Zx9Yw8Vu7Ts6Rq5P" + "o4Nm3Lk2Ji1Hg0Fe9Dc8";
/* eslint-enable no-useless-concat */

const hermeticGitEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_")));

const mode = (path: string): number => statSync(path).mode % 0o1000;

const finding = (overrides: Partial<GitFinding> = {}): Finding => {
    return {
        alternateMatches: [],
        confidence: "low",
        description: "GitHub PAT",
        endColumn: 50,
        endLine: 3,
        entropy: 4,
        file: "src/a.ts",
        match: `token = "${PAT_A}"`,
        ruleId: "github-pat",
        secret: PAT_A,
        startColumn: 10,
        startLine: 3,
        tags: [],
        ...overrides,
    };
};

const tempDir = (): string => {
    const dir = realpathSync(mkdtempSync(join(tmpdir(), "vis-secrets-report-")));

    onTestFinished(() => {
        rmSync(dir, { force: true, recursive: true });
    });

    return dir;
};

describe("report emitters", () => {
    it("neutralises spreadsheet formulas and quotes CSV cells", () => {
        expect.assertions(5);

        expect(csvCell("=cmd|'/c calc'!A1")).toBe("'=cmd|'/c calc'!A1");
        expect(csvCell("@SUM(1)")).toBe("'@SUM(1)");
        expect(csvCell("-2+3")).toBe("'-2+3");
        expect(csvCell('a,"b"')).toBe('"a,""b"""');
        expect(csvCell("plain")).toBe("plain");
    });

    it("emits gitleaks CSV columns with commit metadata and an ignore fingerprint", () => {
        expect.assertions(3);

        const sha = "a".repeat(40);
        const csv = emitSecretsCsv([finding({ commit: { authorEmail: "e@x", authorName: "=HYPERLINK(1)", date: "2026-01-01", message: "add, token", sha } })]);
        const [header, row] = csv.split("\r\n");

        expect(header).toBe("RuleID,Commit,File,Secret,Match,StartLine,EndLine,StartColumn,EndColumn,Author,Message,Date,Email,Fingerprint,Tags");
        expect(row).toContain(',\'=HYPERLINK(1),"add, token",');
        expect(row).toContain(`,${sha}:src/a.ts:github-pat:3,`);
    });

    it("emits one failing JUnit testcase per finding and strips XML-illegal characters", () => {
        expect.assertions(4);

        const xml = emitSecretsJUnit([finding({ description: "bad\u0001desc <x>" }), finding({ file: "b.ts" })], { now: new Date("2026-01-01T00:00:00Z") });

        expect(xml).toContain('<testsuites name="vis-secrets" tests="2" failures="2"');
        expect(xml).toContain('message="baddesc &lt;x&gt;"');
        expect(xml).not.toContain("\u0001");
        expect(emitSecretsJUnit([])).toContain('tests="0" failures="0"');
    });

    it("masks the secret in JUnit output", () => {
        expect.assertions(2);

        const xml = emitSecretsJUnit([finding()]);

        expect(xml).not.toContain(PAT_A);
        expect(xml).toContain(`Secret: ghp${"*".repeat(PAT_A.length - 6)}xY4`);
    });

    it("emits GitLab Code Quality issues without the secret and with stable distinct fingerprints", () => {
        expect.assertions(4);

        const issues = JSON.parse(emitSecretsGitlabCodeQuality([finding(), finding({ startLine: 9 })])) as Record<string, unknown>[];

        expect(issues[0]).toMatchObject({
            categories: ["Security"],
            check_name: "github-pat",
            location: { lines: { begin: 3, end: 3 }, path: "src/a.ts" },
            severity: "critical",
            type: "issue",
        });
        expect(JSON.stringify(issues)).not.toContain(PAT_A);
        expect(issues[0]?.["fingerprint"]).not.toBe(issues[1]?.["fingerprint"]);
        expect(JSON.parse(emitSecretsGitlabCodeQuality([finding()]))[0].fingerprint).toBe(issues[0]?.["fingerprint"]);
    });

    it("doesn't derive the GitLab Code Quality fingerprint from the secret", () => {
        expect.assertions(1);

        const [first, second] = JSON.parse(emitSecretsGitlabCodeQuality([finding(), finding({ match: `token = "${PAT_B}"`, secret: PAT_B })])) as {
            fingerprint: string;
        }[];

        expect(first?.fingerprint).toBe(second?.fingerprint);
    });

    it("emits GitHub annotations with the finding span and no secret value", () => {
        expect.assertions(5);

        const annotation = emitSecretsGitHub([finding()]);

        expect(annotation).toBe("::error file=src/a.ts,line=3,endLine=3,col=10,endColumn=50,title=github-pat::GitHub PAT\n");
        expect(annotation).not.toContain(PAT_A);
        expect(annotation).not.toContain(`ghp${"*".repeat(PAT_A.length - 6)}xY4`);
        expect(emitSecretsGitHub([])).toBe("");
        expect(
            emitSecretsGitHub([finding(), finding({ file: "b.ts" })])
                .split("\n")
                .filter(Boolean),
        ).toHaveLength(2);
    });

    it("percent-encodes GitHub workflow-command properties and message bodies, leaving = alone", () => {
        expect.assertions(4);

        const annotation = emitSecretsGitHub([finding({ description: "first line%\nsecond: line", file: "src/a,b:c%=d.ts", ruleId: "rule:1,x" })]);

        expect(annotation).toContain("::error file=src/a%2Cb%3Ac%25=d.ts,");
        expect(annotation).toContain(",title=rule%3A1%2Cx::");
        expect(annotation).toContain("first line%25%0Asecond: line");
        expect(annotation).not.toContain("%3D");
    });

    it("names history findings by commit in the message, without location properties or the commit message", () => {
        expect.assertions(4);

        const annotation = emitSecretsGitHub([
            finding({ commit: { authorEmail: "e@x", authorName: "A", date: "2026-01-01", message: `leaked ${PAT_A}`, sha: "a".repeat(40) } }),
        ]);

        expect(annotation).toBe("::error title=github-pat::GitHub PAT%0Asrc/a.ts:3 in commit aaaaaaa\n");
        expect(annotation).not.toMatch(/file=|line=|col=/u);
        expect(annotation).not.toContain(PAT_A);
        expect(annotation).not.toContain("leaked");
    });

    it("names staged findings and archive entries in the message, without location properties", () => {
        expect.assertions(3);

        expect(emitSecretsGitHub([finding()], { staged: true })).toBe("::error title=github-pat::GitHub PAT%0Asrc/a.ts:3 (staged)\n");
        expect(emitSecretsGitHub([finding({ file: "dist/bundle.zip!config/.env" })])).toBe("::error title=github-pat::GitHub PAT%0Adist/bundle.zip!config/.env:3\n");
        expect(emitSecretsGitHub([finding({ file: "notes!.md" })])).toContain("::error file=notes!.md,line=3,");
    });
});

describe(toSarifUri, () => {
    it("percent-encodes each relative path segment", () => {
        expect.assertions(3);

        expect(toSarifUri("src/app.ts", "/repo")).toBe("src/app.ts");
        expect(toSarifUri("my dir/#1/100%.ts", "/repo")).toBe("my%20dir/%231/100%25.ts");
        expect(toSarifUri(String.raw`win\a b.ts`, "/repo")).toBe("win/a%20b.ts");
    });
});

describe(parseReportTargets, () => {
    it("parses <format>=<path> pairs", () => {
        expect.assertions(1);

        expect(parseReportTargets(["sarif=out/s.sarif", "csv=a=b.csv"])).toStrictEqual([
            { format: "sarif", path: "out/s.sarif" },
            { format: "csv", path: "a=b.csv" },
        ]);
    });

    it("rejects unknown formats, missing paths and duplicate files", () => {
        expect.assertions(3);

        expect(() => parseReportTargets(["xml=a"])).toThrow(/format must be one of/);
        expect(() => parseReportTargets(["sarif"])).toThrow(/needs a file path/);
        expect(() => parseReportTargets(["json=a", "csv=a"])).toThrow(/twice/);
    });
});

describe(formatProfile, () => {
    const profile = (files: string[]): Parameters<typeof formatProfile>[0] => {
        return { files: files.map((file) => { return { file, ms: 1 }; }), phases: [], rules: [], totalMs: 1 };
    };

    it("cuts long file paths from the left so the file name stays visible", () => {
        expect.assertions(3);

        const long = "packages/some/deeply/nested/workspace/directory/with/many/segments";
        const output = formatProfile(profile([`${long}/alpha.ts`, `${long}/beta.ts`]));

        expect(output).toContain("…");
        expect(output).toMatch(/…\S*alpha\.ts /);
        expect(output).toMatch(/…\S*beta\.ts /);
    });

    it("keeps short paths whole", () => {
        expect.assertions(1);
        expect(formatProfile(profile(["src/a.ts"]))).toContain("  src/a.ts ");
    });
});

describe(assertReportingFlags, () => {
    it("rejects reporting flags in modes that produce no report", () => {
        expect.assertions(3);

        expect(() => {
            assertReportingFlags({ listRules: true, report: ["json=a"] }, false);
        }).toThrow(/--report only applies to a scan report and can't be combined with --list-rules/);
        expect(() => {
            assertReportingFlags({ logIgnored: true, updateBaseline: true }, false);
        }).toThrow(/--update-baseline/);
        expect(() => {
            assertReportingFlags({ init: true, profile: true }, false);
        }).toThrow(/--profile only applies to a scan report and can't be combined with --init/);
    });

    it("rejects --strict in modes that run no scan", () => {
        expect.assertions(1);

        expect(() => {
            assertReportingFlags({ listRules: true, strict: true }, false);
        }).toThrow(/--strict only applies to a scan report and can't be combined with --list-rules/);
    });

    it("rejects scan targets in modes that don't scan them", () => {
        expect.assertions(3);

        expect(() => {
            assertReportingFlags({ init: true, staged: true }, false);
        }).toThrow(/--staged picks what to scan and can't be combined with --init/);
        expect(() => {
            assertReportingFlags({ listRules: true }, true);
        }).toThrow(/explicit paths/);
        expect(() => {
            assertReportingFlags({ staged: true, updateBaseline: true }, false);
        }).not.toThrow();
    });

    it("rejects --fail-on-unused-ignores on partial scans and without the ignore file", () => {
        expect.assertions(4);

        expect(() => {
            assertReportingFlags({ failOnUnusedIgnores: true, staged: true }, false);
        }).toThrow(/needs a full scan: with --staged/);
        expect(() => {
            assertReportingFlags({ failOnUnusedIgnores: true }, true);
        }).toThrow(/explicit paths/);
        expect(() => {
            assertReportingFlags({ failOnUnusedIgnores: true, gitleaksIgnore: false }, false);
        }).toThrow(/--no-gitleaks-ignore/);
        expect(() => {
            assertReportingFlags({ failOnUnusedIgnores: true, history: true }, false);
        }).not.toThrow();
    });
});

describe("diagnostic formatters", () => {
    it("never prints the secret of a secret-value ignore entry", () => {
        expect.assertions(2);

        const text = formatUnusedIgnores([{ kind: "secret", line: 4, raw: `secret:${PAT_A}` }], ".gitleaksignore", false);

        expect(text).toContain("line 4: <secret-value entry>");
        expect(text).not.toContain(PAT_A);
    });

    it("lists suppressed findings with their reason", () => {
        expect.assertions(1);

        const text = formatSuppressed(
            [{ ...finding(), suppressedBy: "gitleaksignore", suppressedByEntry: { kind: "fingerprint", line: 2, raw: "x" } }],
            "/repo",
            false,
        );

        expect(text).toContain("[github-pat] src/a.ts:github-pat:3 (gitleaksignore line 2)");
    });
});

describe(writeBaseline, () => {
    it.skipIf(process.platform === "win32")("always writes 0600", () => {
        expect.assertions(3);

        const root = tempDir();
        const path = join(root, "nested", "baseline.json");

        writeBaseline([finding()], path, root);

        expect(mode(path)).toBe(0o600);

        chmodSync(path, 0o644);
        writeBaseline([finding()], path, root, { replace: true });

        expect(mode(path)).toBe(0o600);

        const redacted = join(root, "redacted.json");

        writeFileSync(redacted, "[]");
        chmodSync(redacted, 0o644);
        writeBaseline([maskFinding(finding())], redacted, root);

        expect(mode(redacted)).toBe(0o600);
    });
});

describe("vis secrets reporting (end-to-end)", () => {
    let stdout: string[];
    let stderr: string[];

    beforeEach(() => {
        stdout = [];
        stderr = [];
        vi.spyOn(process.stdout, "write").mockImplementation((chunk) => {
            stdout.push(String(chunk));

            return true;
        });
        vi.spyOn(process.stderr, "write").mockImplementation((chunk) => {
            stderr.push(String(chunk));

            return true;
        });
        process.exitCode = undefined;
    });

    afterEach(() => {
        vi.restoreAllMocks();
        process.exitCode = undefined;
    });

    const runSecrets = async (options: SecretsFlags, root: string, argument: string[] = []): Promise<void> => {
        await (execute as unknown as (toolbox: Partial<Toolbox>) => Promise<void>)({
            argument,
            fs: { access, mkdir, readdir, readFile, rm, stat, writeFile },
            options: { format: "text", quiet: true, ...options },
            process: { cwd: root } as Toolbox["process"],
            workspaceRoot: root,
        });
    };

    const workspace = (): string => {
        const root = tempDir();

        writeFileSync(join(root, "a.ts"), `const a = "${PAT_A}";\nconst b = "${PAT_B}"; // gitleaks:allow\n`);

        return root;
    };

    it("auto-discovers .gitleaksignore, and --no-gitleaks-ignore turns it off", async () => {
        expect.assertions(3);

        const root = workspace();

        writeFileSync(join(root, ".gitleaksignore"), "a.ts:github-pat:1\n");

        await runSecrets({ format: "json" }, root);

        expect(JSON.parse(stdout.join(""))).toStrictEqual([]);
        expect(process.exitCode).toBeUndefined();

        stdout = [];
        await runSecrets({ format: "json", gitleaksIgnore: false }, root);

        expect(JSON.parse(stdout.join(""))).toHaveLength(1);
    }, 60_000);

    it("prints a timing profile to stderr without corrupting stdout or honouring --quiet", async () => {
        expect.assertions(6);

        const root = workspace();

        await runSecrets({ format: "json", profile: true, quiet: true }, root);

        expect(JSON.parse(stdout.join(""))).toHaveLength(1);

        const profile = stderr.join("");

        expect(profile).toContain("profile:");
        expect(profile).toContain("phases:");
        expect(profile).toContain("github-pat");
        expect(profile).toContain("1 match(es)");
        expect(profile).toContain("files:");
    }, 60_000);

    it("names staged files relative to the workspace root in the profile", async () => {
        expect.assertions(3);

        const root = tempDir();
        const git = (...arguments_: string[]): string => execFileSync("git", arguments_, { cwd: root, encoding: "utf8", env: hermeticGitEnv });

        git("init", "-q", "-b", "main");
        await mkdir(join(root, "sub", "dir"), { recursive: true });
        writeFileSync(join(root, "sub", "dir", "a.ts"), `const a = "${PAT_A}";\n`);
        git("add", "sub/dir/a.ts");

        await runSecrets({ format: "json", profile: true, staged: true }, root);

        const profile = stderr.join("");

        expect(profile).toContain("  sub/dir/a.ts ");
        expect(profile).not.toContain(root);
        expect(JSON.parse(stdout.join("")) as Finding[]).toHaveLength(1);
    }, 60_000);

    it("prints an empty profile when no files are selected", async () => {
        expect.assertions(2);

        const root = tempDir();
        const git = (...arguments_: string[]): string => execFileSync("git", arguments_, { cwd: root, encoding: "utf8", env: hermeticGitEnv });

        git("init", "-q", "-b", "main");
        writeFileSync(join(root, "clean.ts"), "clean\n");
        git("add", "clean.ts");
        git("-c", "user.email=test@example.com", "-c", "user.name=test", "commit", "-q", "-m", "init");

        await runSecrets({ profile: true, since: "HEAD" }, root);

        const profile = stderr.join("");

        expect(profile).toContain("profile: 0.0 ms total, 0 file(s)");
        expect(profile).toContain("phases:");
    }, 60_000);

    it("reports unused entries and fails on them with --fail-on-unused-ignores", async () => {
        expect.assertions(3);

        const root = workspace();

        writeFileSync(join(root, ".gitleaksignore"), "a.ts:github-pat:1\ngone.ts:github-pat:7\n");

        await runSecrets({ quiet: false }, root);

        expect(stderr.join("")).toContain("line 2: gone.ts:github-pat:7");
        expect(process.exitCode).toBeUndefined();

        await runSecrets({ failOnUnusedIgnores: true }, root);

        expect(process.exitCode).toBe(1);
    }, 60_000);

    it("keeps a marker with a renamed rule id suppressing and warns about the unknown id", async () => {
        expect.assertions(4);

        const root = tempDir();

        writeFileSync(join(root, "a.ts"), `const a = "${PAT_A}"; // gitleaks:allow github-pat-v2\nconst b = "${PAT_B}"; // gitleaks:allow github-pat\n`);

        await runSecrets({ format: "json", quiet: false }, root);

        expect(JSON.parse(stdout.join(""))).toStrictEqual([]);
        expect(stderr.join("")).toContain("1 allow marker(s) name unknown rule ids");
        expect(stderr.join("")).toContain("a.ts:1 unknown: github-pat-v2");
        expect(stderr.join("")).not.toContain("a.ts:2");
    }, 60_000);

    it("prints no allow warning for a marker with a valid id", async () => {
        expect.assertions(2);

        const root = tempDir();

        writeFileSync(join(root, "a.ts"), `const b = "${PAT_B}"; // gitleaks:allow github-pat\n`);

        await runSecrets({ format: "json", quiet: false }, root);

        expect(JSON.parse(stdout.join(""))).toStrictEqual([]);
        expect(stderr.join("")).not.toContain("allow marker");
    }, 60_000);

    it("doesn't call entries for files outside a --staged scan unused", async () => {
        expect.assertions(2);

        const root = workspace();
        const git = (...arguments_: string[]): string => execFileSync("git", arguments_, { cwd: root, encoding: "utf8", env: hermeticGitEnv });

        git("init", "-q", "-b", "main");
        writeFileSync(join(root, "staged.ts"), "clean\n");
        writeFileSync(join(root, ".gitleaksignore"), "a.ts:github-pat:1\n");
        git("add", "staged.ts");

        await runSecrets({ quiet: false, staged: true }, root);

        expect(stderr.join("")).not.toContain("unused");
        expect(process.exitCode).toBeUndefined();
    }, 60_000);

    it("--log-ignored lists suppressions and --no-inline-allow reports inline-allowed findings", async () => {
        expect.assertions(3);

        const root = workspace();

        writeFileSync(join(root, ".gitleaksignore"), "a.ts:github-pat:1\n");

        await runSecrets({ logIgnored: true }, root);

        const log = stderr.join("");

        expect(log).toContain("a.ts:github-pat:1 (gitleaksignore line 1)");
        expect(log).toContain("a.ts:github-pat:2 (inline-allow)");

        stdout = [];
        await runSecrets({ format: "json", inlineAllow: false }, root);

        expect((JSON.parse(stdout.join("")) as Finding[]).map((f) => f.startLine)).toStrictEqual([2]);
    }, 60_000);

    it("writes several report formats in one run, keeping stdout", async () => {
        expect.assertions(4);

        const root = workspace();

        await runSecrets({ format: "json", redact: false, report: ["sarif=out/s.sarif", "csv=out/s.csv", "junit=out/s.xml", "gitlab-code-quality=out/gl.json"] }, root);

        expect(JSON.parse(stdout.join(""))).toHaveLength(1);
        expect(JSON.parse(readFileSync(join(root, "out", "s.sarif"), "utf8")).version).toBe("2.1.0");
        expect(readFileSync(join(root, "out", "s.csv"), "utf8")).toContain(PAT_A);
        expect(existsSync(join(root, "out", "s.xml")) && existsSync(join(root, "out", "gl.json"))).toBe(true);
    }, 60_000);

    it("prints GitHub annotations on stdout without the raw secret and can write them to a report", async () => {
        expect.assertions(5);

        const root = workspace();

        await runSecrets({ format: "github", report: ["github=out/annotations.txt"] }, root);

        const annotations = stdout.join("");

        expect(annotations).toMatch(/^::error file=a\.ts,line=1,endLine=1,col=\d+,endColumn=\d+,title=github-pat::/u);
        expect(annotations).not.toContain(PAT_A);
        expect(annotations.split("\n").filter(Boolean)).toHaveLength(1);
        expect(stderr.join("")).not.toContain("::error");
        expect(readFileSync(join(root, "out", "annotations.txt"), "utf8")).toBe(annotations);
    }, 60_000);

    it("never prints or writes a raw secret by default", async () => {
        expect.assertions(5);

        // eslint-disable-next-line no-useless-concat -- split so GitHub push protection doesn't flag the fake tokens
        const [patC, unused] = ["ghp_Qw1Er2Ty3Ui4Op5A" + "s6Df7Gh8Jk9Lz0Xc1Vb2", "ghp_Mn3Bv4Cx5Zl6Kj7H" + "g8Fd9Sa0Po1Iu2Yt3Re4"];
        const root = workspace();
        const reports = ["json=r.json", "csv=r.csv", "junit=r.xml", "sarif=r.sarif", "gitlab-code-quality=r.gl.json"];

        writeFileSync(join(root, "c.ts"), `const c = "${patC}";\n`);
        writeFileSync(join(root, ".gitleaksignore"), `secret:${PAT_A}\npath:a.ts:rule:github-pat:secret:${PAT_B}\nsecret:${unused}\n`);

        await runSecrets({ format: "json", inlineAllow: false, logIgnored: true, quiet: false, report: reports }, root);

        const outputs = [stdout.join(""), stderr.join(""), ...reports.map((report) => readFileSync(join(root, report.split("=")[1] as string), "utf8"))];
        const leaked = outputs.filter((output) => [PAT_A, PAT_B, patC, unused].some((secret) => output.includes(secret)));

        expect(leaked).toStrictEqual([]);
        expect((JSON.parse(stdout.join("")) as Finding[]).map((f) => f.file)).toStrictEqual(["c.ts"]);
        expect(stderr.join("")).toContain("2 finding(s) suppressed");
        expect(stderr.join("")).toContain("line 3: <secret-value entry>");
        expect(process.exitCode).toBe(1);
    }, 60_000);

    it.skipIf(process.platform === "win32")(
        "writes report files owner-only unless findings are masked",
        async () => {
            expect.assertions(2);

            const root = workspace();

            await runSecrets({ redact: false, report: ["csv=raw.csv"] }, root);

            expect(mode(join(root, "raw.csv"))).toBe(0o600);

            await runSecrets({ report: ["csv=masked.csv"] }, root);

            expect(mode(join(root, "masked.csv"))).not.toBe(0o600);
        },
        60_000,
    );

    it("--strict fails a scan that skipped a rule for an invalid regex; without it the skip is only printed", async () => {
        expect.assertions(5);

        const root = tempDir();
        const rules = join(root, "rules.json");

        writeFileSync(join(root, "clean.ts"), "const nothing = 1;\n");
        writeFileSync(
            rules,
            JSON.stringify({ rules: [{ id: "bad.rule", keywords: ["tok"], regex: "(unclosed[" }, { id: "good.rule", keywords: ["tok_"], regex: "tok_[a-z0-9]{12}" }] }),
        );

        await runSecrets({ gitleaksIgnore: false, rulesConfig: rules }, root);

        expect(process.exitCode).toBeUndefined();

        await runSecrets({ gitleaksIgnore: false, rulesConfig: rules, strict: true }, root);

        expect(process.exitCode).toBe(1);
        expect(stderr.join("")).toContain("1 rule(s) failed to compile and were skipped");
        expect(stderr.join("")).toContain("bad.rule");

        process.exitCode = undefined;
        await runSecrets({ gitleaksIgnore: false, strict: true }, root);

        // The bundled ruleset compiles whole, so --strict alone stays green.
        expect(process.exitCode).toBeUndefined();
    }, 120_000);

    it.skipIf(process.platform === "win32" || process.getuid?.() === 0)(
        "--fail-on-unreadable fails a scan that couldn't read a file",
        async () => {
            expect.assertions(3);

            const root = workspace();
            const locked = join(root, "locked.ts");

            writeFileSync(locked, "nothing\n");
            chmodSync(locked, 0o000);

            try {
                await runSecrets({ gitleaksIgnore: false, quiet: false }, root);

                expect(stderr.join("")).toContain("1 file(s) not scanned (permission-denied: 1)");
                expect(process.exitCode).toBe(1); // the PAT on line 1

                writeFileSync(join(root, "a.ts"), "clean\n");
                process.exitCode = undefined;
                await runSecrets({ failOnUnreadable: true }, root);

                expect(process.exitCode).toBe(1);
            } finally {
                chmodSync(locked, 0o644);
            }
        },
        60_000,
    );
});
