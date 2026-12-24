// Preloaded into the Node CLI (`NODE_OPTIONS=--import=<this file>`) by `advisories-bloom-sync-parity.test.ts`: the osv-bloom
// mirror is an https host on an allowlist, so the Node side reaches the fixture server by sending the requests the sync makes
// to `endevco.github.io` to a local port instead. The URL the sync prints in its errors is the one it built, not the one sent.
const { fetch: realFetch } = globalThis;
const port = process.env.VIS_TEST_BLOOM_PORT;

globalThis.fetch = (input, init) => {
    const url = new URL(typeof input === "string" || input instanceof URL ? String(input) : input.url);

    if (url.host === "endevco.github.io" && port) {
        return realFetch(new URL(`${url.pathname}${url.search}`, `http://127.0.0.1:${port}`), init);
    }

    return realFetch(input, init);
};
