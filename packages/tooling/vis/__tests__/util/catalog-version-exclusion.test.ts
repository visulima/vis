import { describe, expect, it } from "vitest";

import { findTargetVersion } from "../../src/util/catalog";

const hoursAgo = (hours: number): string => new Date(Date.now() - hours * 3_600_000).toISOString();

describe("a name@version release-age exclusion in a catalog update", () => {
    const versions = ["4.17.20", "4.17.21"];
    const publishTimes = new Map([
        ["4.17.20", hoursAgo(24 * 30)],
        ["4.17.21", hoursAgo(1)],
    ]);
    const maturity = (exclude: string[] | undefined) => {
        return { minimumReleaseAge: 1440, minimumReleaseAgeExclude: exclude, packageName: "lodash", publishTimes };
    };

    it("holds back a fresh version when nothing exempts it", () => {
        expect.assertions(2);

        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "latest", false, maturity(undefined))).toBe("4.17.20");
        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "minor", false, maturity(["other"]))).toBe("4.17.20");
    });

    it("lets the fresh version through when the exclude list names that exact version", () => {
        expect.assertions(2);

        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "latest", false, maturity(["lodash@4.17.21"]))).toBe("4.17.21");
        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "minor", false, maturity(["lodash@4.17.21"]))).toBe("4.17.21");
    });

    it("does not exempt a different version of the package", () => {
        expect.assertions(1);

        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "latest", false, maturity(["lodash@4.17.20"]))).toBe("4.17.20");
    });

    it("keeps plain names and globs exempting every version", () => {
        expect.assertions(2);

        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "latest", false, maturity(["lodash"]))).toBe("4.17.21");
        expect(findTargetVersion(versions, "4.17.21", "^4.17.19", "latest", false, maturity(["lod*"]))).toBe("4.17.21");
    });
});
