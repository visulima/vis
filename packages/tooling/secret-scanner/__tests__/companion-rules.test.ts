import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { listRules } from "../src/index";
import { createSuppressionContext, postProcessDetailed } from "../src/pipeline";
import { prepareScan, resetPrepareScanCacheForTests } from "../src/prepare-scan";
import { scanString } from "../src/scan-string";
import type { Finding, ScanOptions } from "../src/types";

const HOST_LINE = 'host = "myres.example.test"\n';
const HOST_REGEX = String.raw`host = "([a-z.]+)"`;

afterEach(() => {
    resetPrepareScanCacheForTests();
});

describe("companion rules: a dependency that is opt-in and not enabled", () => {
    it("does not let the companion win a span another rule matches, so that rule is still reported", async () => {
        expect.assertions(2);

        const rules = [
            { defaultEnabled: false, id: "a.host", keywords: ["host"], priority: 1, regex: HOST_REGEX },
            { id: "z.mine", keywords: ["host"], priority: 1, regex: HOST_REGEX },
            {
                dependsOnRule: [{ rule_id: "a.host", variable: "HOST" }],
                id: "key.rule",
                keywords: ["keyword-never-present"],
                regex: "keyword-never-present",
                validation: { content: { request: { url: "http://127.0.0.1:9/never" } }, type: "Http" },
            },
        ];
        const findings = await scanString(HOST_LINE, "env/.env", { config: { extendBundled: false, inline: { rules }, validate: true, validateAllowedHosts: ["127.0.0.1:9"] } });

        // `a.host` sorts before `z.mine` at equal priority, so it would take the span and hide the user's rule.
        expect(findings.map((finding) => finding.ruleId)).toStrictEqual(["z.mine"]);
        expect(findings[0]?.alternateMatches).toStrictEqual([]);
    });
});

describe("companion rules: listing", () => {
    it("does not list a compiled-in companion as an active rule", async () => {
        expect.assertions(2);

        const rules = await listRules({ config: { validate: true } });
        const ids = rules.map((rule) => rule.id);

        expect(ids).toContain("kingfisher.azureopenai.1");
        expect(ids).not.toContain("kingfisher.azureopenai.host.1");
    });
});

describe("companion rules: a dependency that only an override enables", () => {
    let server: Server;
    let url: string;

    beforeEach(async () => {
        server = createServer((_request: IncomingMessage, response: ServerResponse) => {
            response.writeHead(200, { "Content-Type": "application/json" });
            response.end('{"ok":true}');
        });

        await new Promise<void>((_resolve) => {
            server.listen(0, "127.0.0.1", _resolve);
        });

        url = `http://127.0.0.1:${String((server.address() as AddressInfo).port)}`;
    });

    afterEach(async () => {
        await new Promise<void>((_resolve) => {
            server.close(() => {
                _resolve();
            });
        });
    });

    const finding = (file: string, ruleId: string): Finding => {
        return {
            alternateMatches: [],
            confidence: "low",
            description: ruleId,
            endColumn: 10,
            endLine: 1,
            entropy: 4,
            file,
            match: "m",
            ruleId,
            secret: `secret-of-${ruleId}`,
            startColumn: 1,
            startLine: 1,
            tags: [],
        };
    };

    it("validates a rule in a file the override skips, and reports the dependency only where the override enables it", async () => {
        expect.assertions(3);

        const rules = [
            { defaultEnabled: false, id: "host.rule", keywords: ["host"], regex: HOST_REGEX },
            {
                dependsOnRule: [{ rule_id: "host.rule", variable: "HOST" }],
                id: "key.rule",
                keywords: ["key"],
                regex: "key",
                validation: { content: { request: { response_matcher: [{ status: [200], type: "StatusMatch" }], url } }, type: "Http" },
            },
        ];
        const options: ScanOptions = {
            config: { extendBundled: false, inline: { rules }, validate: true },
            overrides: [{ files: ["src/**"], rules: { enable: ["host.rule"] } }],
            overridesRoot: "/repo",
        };
        const prepared = prepareScan(options);
        const context = await createSuppressionContext(options, ["/repo"]);
        const result = await postProcessDetailed(
            { findings: [finding("/repo/env/.env", "host.rule"), finding("/repo/env/.env", "key.rule"), finding("/repo/src/a.env", "host.rule"), finding("/repo/src/a.env", "key.rule")], suppressed: [] },
            prepared,
            options,
            context,
        );
        const reported = result.findings.map((found) => `${found.file}:${found.ruleId}:${String(found.validation)}`);

        // The key in `env/.env` is validated through the host that file's override does not report.
        expect(reported).toContain("/repo/env/.env:key.rule:verified");
        expect(reported).not.toContain("/repo/env/.env:host.rule:skipped");
        expect(reported.filter((entry) => entry.includes(":host.rule:"))).toStrictEqual(["/repo/src/a.env:host.rule:skipped"]);
    });
});
