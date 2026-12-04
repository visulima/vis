import { describe, expect, it } from "vitest";

import { applyDefaults } from "../../src/config/config";
import { DEFAULT_FIRST_SEEN_MINUTES, resolveFirstSeen } from "../../src/security/first-seen-default";

describe(resolveFirstSeen, () => {
    it("defaults to 24 hours when nothing is set", () => {
        expect.assertions(4);

        expect(DEFAULT_FIRST_SEEN_MINUTES).toBe(1440);
        expect(resolveFirstSeen(undefined)).toStrictEqual({ exclude: [], minutes: 1440, source: "default" });
        expect(resolveFirstSeen({})).toStrictEqual({ exclude: [], minutes: 1440, source: "default" });
        expect(resolveFirstSeen({ security: { policies: { firstSeen: {} } } }).source).toBe("default");
    });

    it("treats an explicit 0 as the opt-out", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: 0 } } } })).toStrictEqual({ exclude: [], minutes: 0, source: "config" });
    });

    it("clamps a negative cooldown to the opt-out", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: -10 } } } }).minutes).toBe(0);
    });

    it("keeps an explicit value as written", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["@myorg/*"], minutes: 2880 } } } })).toStrictEqual({
            exclude: ["@myorg/*"],
            minutes: 2880,
            source: "config",
        });
    });

    it("falls back to the default for a value that is not a finite number", () => {
        expect.assertions(2);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: Number.NaN } } } }).source).toBe("default");
        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: Number.POSITIVE_INFINITY } } } }).source).toBe("default");
    });

    it("keeps the excludes of a block that sets no cooldown", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["demo"] } } } })).toStrictEqual({ exclude: ["demo"], minutes: 1440, source: "default" });
    });
});

describe("how the defaults reach the loaded config", () => {
    it("leaves firstSeen unset, so `vis security sync` and the drift check see a project with no opinion", () => {
        expect.assertions(2);

        const config = applyDefaults({});

        expect(config.security?.policies?.firstSeen).toBeUndefined();
        expect(resolveFirstSeen(config).source).toBe("default");
    });

    it("keeps the trust policy on by default and honours an explicit off", () => {
        expect.assertions(2);

        expect(applyDefaults({}).security?.policies?.publisherChange?.mode).toBe("no-downgrade");
        expect(applyDefaults({ security: { policies: { publisherChange: { mode: "off" } } } }).security?.policies?.publisherChange?.mode).toBe("off");
    });

    it("keeps an explicit cooldown of 0", () => {
        expect.assertions(1);

        expect(resolveFirstSeen(applyDefaults({ security: { policies: { firstSeen: { minutes: 0 } } } })).minutes).toBe(0);
    });
});
