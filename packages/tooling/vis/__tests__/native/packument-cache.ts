import { createHash } from "node:crypto";

/** `PACKUMENT_CACHE_VERSION` of `src/security/marshalls/packument.ts`, written by hand so a change to either side shows here. */
export const PACKUMENT_CACHE_VERSION = 4;

/**
 * The name of a packument's cache file: `&lt;encodeURIComponent(name)>@&lt;first 12 hex of sha256(registry without one trailing slash)>.json`.
 * Spelled out here, not imported, so the test fails when Node and the binary stop agreeing on it.
 */
export const packumentCacheFile = (name: string, registryUrl: string): string => {
    const base = registryUrl.endsWith("/") ? registryUrl.slice(0, -1) : registryUrl;

    return `${encodeURIComponent(name)}@${createHash("sha256").update(base).digest("hex").slice(0, 12)}.json`;
};
