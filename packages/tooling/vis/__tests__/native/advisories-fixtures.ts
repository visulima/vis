import type { ChildProcess } from "node:child_process";
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import { createServer } from "node:https";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
// eslint-disable-next-line n/no-unsupported-features/node-builtins -- node:sqlite is unflagged from Node 22.13, inside the ^22.14.0 engine range
import { DatabaseSync } from "node:sqlite";
import { crc32 } from "node:zlib";

/**
 * Fixtures of the advisories parity suites (`advisories-status-parity.test.ts`, `advisories-sync-parity.test.ts`):
 * SQLite databases written with `node:sqlite` (so the tests never depend on the ingest path they check), a zip writer, a
 * TLS server standing in for the OSV mirror, and a process that holds a lock on a database.
 */

/** The DDL the ingest writes (`native/core/src/advisories/schema.rs`). */
const SCHEMA_SQL = `
CREATE TABLE IF NOT EXISTS meta (ecosystem TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (ecosystem, key));
CREATE TABLE IF NOT EXISTS advisory (id TEXT PRIMARY KEY, summary TEXT NOT NULL, severity TEXT NOT NULL, cvss_score REAL, published TEXT NOT NULL, modified TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS advisory_alias (advisory_id TEXT NOT NULL REFERENCES advisory(id) ON DELETE CASCADE, alias TEXT NOT NULL, PRIMARY KEY (advisory_id, alias));
CREATE INDEX IF NOT EXISTS idx_alias_value ON advisory_alias(alias);
CREATE TABLE IF NOT EXISTS affected (advisory_id TEXT NOT NULL REFERENCES advisory(id) ON DELETE CASCADE, ecosystem TEXT NOT NULL, package TEXT NOT NULL, introduced TEXT NOT NULL, fixed TEXT, last_affected TEXT, range_index INTEGER NOT NULL, PRIMARY KEY (advisory_id, ecosystem, package, introduced, range_index));
CREATE INDEX IF NOT EXISTS idx_affected_package ON affected(ecosystem, package);
`;

export interface EcosystemRows {
    count?: string;
    etag?: string;
    last?: string;
    name: string;
}

export interface DatabaseOptions {
    /** One `meta` row set per ecosystem; a name alone writes an unrelated row so the ecosystem exists. */
    ecosystems?: EcosystemRows[];
    /** Runs on the open database before it closes. */
    extra?: (database: DatabaseSync) => void;
    /** The `schema_version` row; `null` writes none. */
    version?: string | null;
    wal?: boolean;
}

/** Writes an advisory database at `path` (its directory is made). */
export const writeAdvisoryDatabase = (path: string, { ecosystems = [], extra, version = "2", wal = false }: DatabaseOptions = {}): void => {
    mkdirSync(dirname(path), { recursive: true });

    const database = new DatabaseSync(path);

    if (wal) {
        database.exec("PRAGMA journal_mode=WAL");
    }

    database.exec(SCHEMA_SQL);

    if (version !== null) {
        database.prepare("INSERT INTO meta VALUES ('', 'schema_version', ?)").run(version);
    }

    const insert = database.prepare("INSERT INTO meta VALUES (?, ?, ?)");

    for (const ecosystem of ecosystems) {
        if (ecosystem.count !== undefined) {
            insert.run(ecosystem.name, "advisory_count", ecosystem.count);
        }

        if (ecosystem.last !== undefined) {
            insert.run(ecosystem.name, "last_sync_iso", ecosystem.last);
        }

        if (ecosystem.etag !== undefined) {
            insert.run(ecosystem.name, "manifest_etag", ecosystem.etag);
        }

        if (ecosystem.count === undefined && ecosystem.last === undefined && ecosystem.etag === undefined) {
            insert.run(ecosystem.name, "other", "x");
        }
    }

    extra?.(database);
    database.close();
};

/** Every row of every table of the database at `path`, with the time of the last sync replaced, as one text. */
export const dumpAdvisoryDatabase = (path: string): string => {
    const database = new DatabaseSync(path, { readOnly: true });
    const lines: string[] = [];

    for (const { name } of database.prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'index') AND name NOT LIKE 'sqlite_%' ORDER BY name").all() as { name: string }[]) {
        lines.push(`# ${name}`);

        const kind = database.prepare("SELECT type FROM sqlite_master WHERE name = ?").get(name) as { type: string };

        if (kind.type === "table") {
            const columns = (database.prepare(`PRAGMA table_info("${name}")`).all() as unknown[]).length;
            const order = Array.from({ length: columns }, (_unused, index) => index + 1).join(", ");

            for (const row of database.prepare(`SELECT * FROM "${name}" ORDER BY ${order}`).all()) {
                lines.push(JSON.stringify(row).replaceAll(/"value":"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z"/g, '"value":"<TIMESTAMP>"'));
            }
        }
    }

    lines.push(`# schema ${JSON.stringify(database.prepare("SELECT type, name, sql FROM sqlite_master ORDER BY name").all())}`);
    database.close();

    return lines.join("\n");
};

/** One advisory of the OSV format, affecting `name` in `ecosystem` before `fixed`. */
export const advisoryJson = (id: string, name: string, ecosystem = "npm", fixed = "1.0.1"): string =>
    JSON.stringify({
        affected: [{ package: { ecosystem, name }, ranges: [{ events: [{ introduced: "0" }, { fixed }], type: "SEMVER" }] }],
        aliases: [`CVE-${id}`],
        id,
        modified: "2024-01-01T00:00:00Z",
        published: "2023-01-01T00:00:00Z",
        summary: `summary of ${id}`,
    });

/** A zip with the entries stored uncompressed (`name` to `content`). */
export const storedZip = (entries: Record<string, Buffer | string>): Buffer => {
    const locals: Buffer[] = [];
    const directory: Buffer[] = [];
    let offset = 0;

    for (const [name, content] of Object.entries(entries)) {
        const data = Buffer.from(content);
        const label = Buffer.from(name);
        const checksum = crc32(data);
        const local = Buffer.alloc(30);

        local.writeUInt32LE(0x04_03_4B_50, 0);
        local.writeUInt16LE(20, 4);
        local.writeUInt32LE(checksum, 14);
        local.writeUInt32LE(data.length, 18);
        local.writeUInt32LE(data.length, 22);
        local.writeUInt16LE(label.length, 26);
        locals.push(local, label, data);

        const central = Buffer.alloc(46);

        central.writeUInt32LE(0x02_01_4B_50, 0);
        central.writeUInt16LE(20, 4);
        central.writeUInt16LE(20, 6);
        central.writeUInt32LE(checksum, 16);
        central.writeUInt32LE(data.length, 20);
        central.writeUInt32LE(data.length, 24);
        central.writeUInt16LE(label.length, 28);
        central.writeUInt32LE(offset, 42);
        directory.push(central, label);
        offset += 30 + label.length + data.length;
    }

    const directoryBytes = Buffer.concat(directory);
    const end = Buffer.alloc(22);

    end.writeUInt32LE(0x06_05_4B_50, 0);
    end.writeUInt16LE(Object.keys(entries).length, 8);
    end.writeUInt16LE(Object.keys(entries).length, 10);
    end.writeUInt32LE(directoryBytes.length, 12);
    end.writeUInt32LE(offset, 16);

    return Buffer.concat([...locals, directoryBytes, end]);
};

export interface Tls {
    /** The certificate authority, as `NODE_EXTRA_CA_CERTS` names it. */
    cert: string;
    /** The certificate the server presents, signed by `cert`. */
    chain: string;
    key: string;
}

let sharedTls: Tls | undefined;

/** The directories of the certificates made, removed when the process ends (they hold private keys). */
const tlsDirectories: string[] = [];

/** A new certificate authority and a leaf for `127.0.0.1` and `localhost` signed by it, with the `openssl` tool (`undefined` without one). */
export const freshTls = (): Tls | undefined => {
    const directory = mkdtempSync(join(tmpdir(), "vis-advisories-tls-"));
    const key = join(directory, "key.pem");
    const cert = join(directory, "cert.pem");
    const run = (args: string[]): boolean => spawnSync("openssl", args, { cwd: directory, encoding: "utf8" }).status === 0;
    const extensions = join(directory, "leaf.ext");

    tlsDirectories.push(directory);

    if (tlsDirectories.length === 1) {
        process.once("exit", () => {
            for (const made of tlsDirectories) {
                rmSync(made, { force: true, recursive: true });
            }
        });
    }

    writeFileSync(extensions, "basicConstraints=CA:FALSE\nsubjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\n");

    // A CA and a leaf signed by it: the verifier of the binary refuses a CA certificate as the server's own. Each CA has a subject of its
    // own: `openssl x509 -req` of OpenSSL 4 no longer adds an authority key identifier to the leaf, so a trust store that holds two
    // authorities of one subject picks the first by name and fails the signature of a leaf the other one signed.
    const made
        = run(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca-key.pem", "-out", cert, "-days", "30", "-subj", `/CN=vis advisories test CA ${basename(directory)}`])
            && run(["req", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", "leaf.csr", "-subj", "/CN=localhost"])
            && run(["x509", "-req", "-in", "leaf.csr", "-CA", cert, "-CAkey", "ca-key.pem", "-CAcreateserial", "-out", "leaf.pem", "-days", "30", "-extfile", extensions]);

    return made ? { cert, chain: join(directory, "leaf.pem"), key } : undefined;
};

/** The certificate of the suite, made once per process. */
export const testTls = (): Tls | undefined => {
    sharedTls ??= freshTls();

    return sharedTls;
};

export interface Answer {
    body?: Buffer | string;
    /** Closes the connection without an answer. */
    hangUp?: boolean;
    headers?: Record<string, string | string[]>;
    status?: number;
}

export type Handler = (request: { method: string; path: string }) => Answer | undefined;

export interface MirrorServer {
    close: () => Promise<void>;
    /** The headers of each request that identify the client (`accept*`, `sec-fetch-mode`, `user-agent`), in the order of `requests`. */
    headers: Record<string, string>[];
    host: string;
    /** `METHOD path` of each request, in the order they arrived. */
    requests: string[];
    url: string;
}

/** An HTTPS server on a free port that answers each request with `handler` (404 for `undefined`). */
export const startMirror = async (tls: Tls, handler: Handler): Promise<MirrorServer> => {
    const requests: string[] = [];
    const headers: Record<string, string>[] = [];
    const server = createServer({ cert: readFileSync(tls.chain), key: readFileSync(tls.key) }, (request: IncomingMessage, response: ServerResponse) => {
        const path = (request.url ?? "").split("?")[0] ?? "";
        const method = request.method ?? "GET";

        requests.push(`${method} ${path}`);
        headers.push(Object.fromEntries(["accept", "accept-encoding", "accept-language", "sec-fetch-mode", "user-agent"].map((name) => [name, String(request.headers[name] ?? "")])));

        const answer = handler({ method, path });

        if (answer?.hangUp) {
            request.socket.destroy();

            return;
        }

        const body = answer?.body ?? "";

        response.writeHead(answer?.status ?? (answer ? 200 : 404), { "content-length": String(Buffer.byteLength(body)), ...answer?.headers });
        response.end(method === "HEAD" ? undefined : body);
    });

    await new Promise<void>((resolve) => {
        server.listen(0, "127.0.0.1", resolve);
    });

    const { port } = server.address() as AddressInfo;

    return {
        close: async () => {
            server.closeAllConnections();
            await new Promise<void>((resolve) => {
                server.close(() => { resolve(); });
            });
        },
        headers,
        host: `127.0.0.1:${port}`,
        requests,
        url: `https://127.0.0.1:${port}`,
    };
};

/** A process that holds an exclusive lock on the database at `path` until `release` is called. */
export const holdLock = async (path: string): Promise<{ release: () => Promise<void> }> => {
    const script = String.raw`
        const { DatabaseSync } = require("node:sqlite");
        const database = new DatabaseSync(process.argv[1]);
        database.exec("BEGIN EXCLUSIVE");
        process.stdout.write("locked\n");
        process.stdin.resume();
        process.stdin.on("end", () => { database.exec("ROLLBACK"); database.close(); });
    `;
    const child: ChildProcess = spawn(process.execPath, ["-e", script, path], { stdio: ["pipe", "pipe", "inherit"] });

    await new Promise<void>((resolve, reject) => {
        child.stdout?.once("data", () => { resolve(); });
        child.once("error", reject);
        child.once("exit", () => { reject(new Error("the lock holder ended before it locked")); });
    });

    return {
        release: async () => {
            const ended = new Promise<void>((resolve) => {
                child.once("exit", () => { resolve(); });
            });

            child.stdin?.end();
            await ended;
        },
    };
};
