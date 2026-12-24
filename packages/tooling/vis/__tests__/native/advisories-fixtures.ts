import type { ChildProcess } from "node:child_process";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { dirname } from "node:path";
// eslint-disable-next-line n/no-unsupported-features/node-builtins -- node:sqlite is unflagged from Node 22.13, inside the ^22.14.0 engine range
import { DatabaseSync } from "node:sqlite";

/**
 * Fixtures of the advisories parity suites: SQLite databases written with `node:sqlite` (so the tests never depend on the
 * ingest path they check) and a process that holds a lock on a database.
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
