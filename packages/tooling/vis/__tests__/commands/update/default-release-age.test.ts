import { describe, expect, it } from "vitest";

import { resolveEffectiveReleaseAge } from "../../../src/commands/update/handler";
import { resolveFirstSeen } from "../../../src/security/first-seen-default";

const none = { configuredAge: undefined, configuredExcludes: undefined, disabled: false, pmNativeAge: undefined, pmNativeExcludes: undefined };

describe(resolveEffectiveReleaseAge, () => {
    it("holds back versions younger than 24 h when nothing is set anywhere, and says it is the default", () => {
        expect.assertions(1);

        expect(resolveEffectiveReleaseAge({ ...none, firstSeen: resolveFirstSeen({}) })).toStrictEqual({ age: 1440, excludes: undefined, fromDefault: true });
    });

    it("lets update.minimumReleaseAge win, an explicit 0 included", () => {
        expect.assertions(2);

        expect(resolveEffectiveReleaseAge({ ...none, configuredAge: 0, firstSeen: resolveFirstSeen({}) })).toStrictEqual({ age: 0, excludes: undefined, fromDefault: false });
        expect(resolveEffectiveReleaseAge({ ...none, configuredAge: 60, firstSeen: resolveFirstSeen({}) }).age).toBe(60);
    });

    it("lets the package manager's own value win over the default", () => {
        expect.assertions(2);

        const result = resolveEffectiveReleaseAge({ ...none, firstSeen: resolveFirstSeen({}), pmNativeAge: 4320, pmNativeExcludes: ["typescript"] });

        expect(result).toStrictEqual({ age: 4320, excludes: ["typescript"], fromDefault: false });
        expect(resolveEffectiveReleaseAge({ ...none, configuredAge: 10, firstSeen: resolveFirstSeen({}), pmNativeAge: 4320 }).age).toBe(10);
    });

    it("follows security.policies.firstSeen when update sets nothing: its value, its excludes, and 0 as the opt-out", () => {
        expect.assertions(3);

        expect(resolveEffectiveReleaseAge({ ...none, firstSeen: resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["@myorg/*"], minutes: 2880 } } } }) })).toStrictEqual({
            age: 2880,
            excludes: ["@myorg/*"],
            fromDefault: false,
        });
        expect(resolveEffectiveReleaseAge({ ...none, firstSeen: resolveFirstSeen({ security: { policies: { firstSeen: { minutes: 0 } } } }) })).toStrictEqual({ age: undefined, excludes: undefined, fromDefault: false });
        expect(resolveEffectiveReleaseAge({ ...none, firstSeen: resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["a"] } } } }) })).toStrictEqual({ age: 1440, excludes: ["a"], fromDefault: true });
    });

    it("applies nothing when the gate is disabled for the run", () => {
        expect.assertions(1);

        expect(resolveEffectiveReleaseAge({ ...none, configuredAge: 60, disabled: true, firstSeen: resolveFirstSeen({}) })).toStrictEqual({ age: undefined, excludes: undefined, fromDefault: false });
    });
});
