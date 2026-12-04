// A registry for the `outdated` scenario of run-commands.sh: it answers every `bench-dep-NNN` package with the same
// three versions and `2.0.0` as latest, so a range of `^1.0.0` is outdated by one major release. No network, no state.
//
//   node stub-registry.mjs <fifo>
//
// It listens on a free port on the loopback interface and writes the port number to <fifo>, which the harness reads to
// know when the registry is up. It ends when the harness kills it.
import { writeFileSync } from "node:fs";
import { createServer } from "node:http";

const packument = (name) => {
    return JSON.stringify({
        "dist-tags": { latest: "2.0.0" },
        name,
        versions: { "1.0.0": {}, "1.1.0": {}, "2.0.0": {} },
    });
};

const server = createServer((request, response) => {
    const name = decodeURIComponent((request.url ?? "").split("?")[0].slice(1));

    if (!/^bench-dep-\d+$/.test(name)) {
        response.statusCode = 404;
        response.end("{}");

        return;
    }

    response.setHeader("content-type", "application/json");
    response.end(packument(name));
});

server.listen(0, "127.0.0.1", () => {
    writeFileSync(process.argv[2], `${server.address().port}\n`);
});
