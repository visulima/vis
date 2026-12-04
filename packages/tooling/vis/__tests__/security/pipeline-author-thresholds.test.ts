import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runAuthorMarshall } from "../../src/security/marshalls/author";
import { clearPackumentCache } from "../../src/security/marshalls/packument";
import type { MarshallPipelineConfig } from "../../src/security/marshalls/pipeline";
import { runMarshallPipeline } from "../../src/security/marshalls/pipeline";

let homeOverride: string;

vi.mock(import("node:os"), async (importOriginal) => {
    const actual = await importOriginal();

    return {
        ...actual,
        homedir: () => homeOverride,
    };
});

const MS_PER_DAY = 24 * 60 * 60 * 1000;
const agoIso = (days: number): string => new Date(Date.now() - days * MS_PER_DAY).toISOString();

/** A packument whose latest release `demo@1.1.0` was published `latestAgeDays` ago by the one maintainer. */
const stubPackument = (latestAgeDays: number): void => {
    const user = { email: "maintainer@example.com" };
    const body = {
        name: "demo",
        time: { "1.0.0": agoIso(latestAgeDays + 30), "1.1.0": agoIso(latestAgeDays) },
        versions: { "1.0.0": { _npmUser: user, version: "1.0.0" }, "1.1.0": { _npmUser: user, version: "1.1.0" } },
    };

    vi.stubGlobal(
        "fetch",
        vi.fn(async () => {
            return { json: async () => body, ok: true, status: 200 };
        }),
    );
};

/** Every marshall off except the author one, so only its slot can produce a finding. */
const onlyAuthor = (author: MarshallPipelineConfig["author"] = {}): MarshallPipelineConfig => {
    return {
        archivedRepo: { enabled: false },
        author,
        deprecation: { enabled: false },
        downloads: { enabled: false },
        expiredDomains: { enabled: false },
        metadata: { enabled: false },
        newBin: { enabled: false },
        packageAge: { enabled: false },
        provenance: { enabled: false },
        s1ngularity: { enabled: false },
    };
};

const authorFindings = async (config: MarshallPipelineConfig) => {
    const findings = await runMarshallPipeline([{ name: "demo", version: "1.1.0" }], { config });

    return findings.all().filter((finding) => finding.marshall === "author");
};

describe("author thresholds in the marshall pipeline", () => {
    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-author-pipeline-"));
        clearPackumentCache();
        delete process.env.MARSHALL_DISABLE_AUTHOR;
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        delete process.env.MARSHALL_DISABLE_AUTHOR;

        if (existsSync(homeOverride)) {
            rmSync(homeOverride, { force: true, recursive: true });
        }
    });

    it("errors on a version published an hour ago when the config sets no thresholds", async () => {
        expect.assertions(2);

        stubPackument(1 / 24);

        const found = await authorFindings(onlyAuthor());

        expect(found).toHaveLength(1);
        expect(found[0]).toMatchObject({ message: expect.stringContaining("error threshold: 7"), severity: "error" });
    });

    it("warns on a version published 20 days ago", async () => {
        expect.assertions(2);

        stubPackument(20);

        const found = await authorFindings(onlyAuthor());

        expect(found).toHaveLength(1);
        expect(found[0]).toMatchObject({ message: expect.stringContaining("warn threshold: 30"), severity: "warning" });
    });

    it("leaves a version published 40 days ago alone", async () => {
        expect.assertions(1);

        stubPackument(40);

        await expect(authorFindings(onlyAuthor())).resolves.toStrictEqual([]);
    });

    it("applies a threshold the config does set and the default for the one it leaves out", async () => {
        expect.assertions(2);

        stubPackument(20);

        // The error threshold is raised to 25 days; the warn threshold keeps its default of 30.
        const found = await authorFindings(onlyAuthor({ recentVersionErrorDays: 25 }));

        expect(found).toHaveLength(1);
        expect(found[0]).toMatchObject({ message: expect.stringContaining("error threshold: 25"), severity: "error" });
    });

    it("turns the recent-version check off with thresholds of 0", async () => {
        expect.assertions(1);

        stubPackument(1 / 24);

        await expect(authorFindings(onlyAuthor({ recentVersionErrorDays: 0, recentVersionWarnDays: 0 }))).resolves.toStrictEqual([]);
    });

    it("names every setting that turns the author check off, and says the release-age setting is not one of them", async () => {
        expect.assertions(5);

        stubPackument(1 / 24);

        const [found] = await authorFindings(onlyAuthor());

        expect(found?.suggestedAction).toContain("security.marshalls.author.recentVersionErrorDays");
        expect(found?.suggestedAction).toContain("security.marshalls.author.allowlist");
        expect(found?.suggestedAction).toContain("security.marshalls.author.enabled: false");
        expect(found?.suggestedAction).toContain("MARSHALL_DISABLE_AUTHOR=1");
        expect(found?.suggestedAction).toContain("security.policies.firstSeen.minutes does not affect it");
    });

    it("keeps the 7-day author error when the release-age cooldown is switched off with firstSeen.minutes: 0", async () => {
        expect.assertions(2);

        stubPackument(1 / 24);

        const findings = await runMarshallPipeline([{ name: "demo", version: "1.1.0" }], {
            config: onlyAuthor(),
            minReleaseAge: { exclude: [], minutes: 0, source: "config" },
        });

        expect(findings.all().map((finding) => finding.marshall)).toStrictEqual(["author"]);
        expect(findings.errors()).toHaveLength(1);
    });

    it("skips the author marshall with `enabled: false`", async () => {
        expect.assertions(1);

        stubPackument(1 / 24);

        await expect(authorFindings(onlyAuthor({ enabled: false }))).resolves.toStrictEqual([]);
    });

    it("skips the author marshall with MARSHALL_DISABLE_AUTHOR", async () => {
        expect.assertions(1);

        stubPackument(1 / 24);
        process.env.MARSHALL_DISABLE_AUTHOR = "1";

        await expect(authorFindings(onlyAuthor())).resolves.toStrictEqual([]);
    });
});

describe("author thresholds passed as undefined", () => {
    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-author-undefined-"));
        clearPackumentCache();
    });

    afterEach(() => {
        vi.unstubAllGlobals();

        if (existsSync(homeOverride)) {
            rmSync(homeOverride, { force: true, recursive: true });
        }
    });

    it("keeps the defaults for keys that are present but undefined", async () => {
        expect.assertions(2);

        stubPackument(1 / 24);

        const found = await runAuthorMarshall([{ name: "demo", version: "1.1.0" }], {
            thresholds: {
                dormantErrorDays: undefined,
                dormantWarnDays: undefined,
                newPublisherWindowDays: undefined,
                recentVersionErrorDays: undefined,
                recentVersionWarnDays: undefined,
            },
        });

        expect(found).toHaveLength(1);
        expect(found[0]).toMatchObject({ kind: "recent-version", severity: "error" });
    });
});
