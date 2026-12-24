// The fixture server of `advisories-bloom-sync-parity.test.ts`, run as a child process: the Node CLI runs under `spawnSync`, which
// blocks the test's own event loop, so the mirror has to answer from another process. The routes of a case are put with
// `PUT /__routes` (JSON of `bloom-sync-fixture.ts` `Route`s by path) and the requests it received are read with `GET /__requests`.
import { createServer } from "node:http";

let routes = {};
let requests = [];

const body = (route) => {
    if (route.bodyBase64 !== undefined) {
        return Buffer.from(route.bodyBase64, "base64");
    }

    if (route.bodyRepeat) {
        return Buffer.from(route.bodyRepeat.unit.repeat(route.bodyRepeat.times));
    }

    return Buffer.from(route.body ?? "");
};

const server = createServer((request, response) => {
    const path = (request.url ?? "").split("?")[0];

    if (path === "/__routes" && request.method === "PUT") {
        const chunks = [];

        request.on("data", (chunk) => chunks.push(chunk));
        request.on("end", () => {
            routes = JSON.parse(Buffer.concat(chunks).toString("utf8"));
            requests = [];
            response.end("ok");
        });

        return;
    }

    if (path === "/__requests") {
        response.setHeader("content-type", "application/json");
        response.end(JSON.stringify(requests));

        return;
    }

    const ifNoneMatch = request.headers["if-none-match"] ?? null;

    requests.push({ ifNoneMatch, path });

    const route = routes[path];

    if (route?.onIfNoneMatch !== undefined && ifNoneMatch === route.onIfNoneMatch) {
        response.statusCode = 304;
        response.end();

        return;
    }

    if (!route) {
        response.statusCode = 404;
        response.end();

        return;
    }

    const bytes = body(route);

    response.statusCode = route.status ?? 200;

    for (const [name, value] of Object.entries(route.headers ?? {})) {
        response.setHeader(name, value);
    }

    if (route.truncate === undefined) {
        response.end(bytes);

        return;
    }

    response.setHeader("content-length", bytes.length);
    response.write(bytes.subarray(0, route.truncate), () => {
        response.destroy();
    });
});

server.listen(0, "127.0.0.1", () => {
    process.stdout.write(`${String(server.address().port)}\n`);
});
