import type { PatternDescriptor } from "../types";

interface PatternAccess {
    readonly reads: ReadonlySet<string>;
    readonly writes: ReadonlySet<string>;
}

const accessOf = (pattern: PatternDescriptor): PatternAccess => {
    const reads = new Set<string>();
    const writes = new Set<string>();

    for (const command of pattern.commands) {
        if (command.access === undefined) {
            continue;
        }

        for (const file of command.access.files) {
            (command.access.mode === "write" ? writes : reads).add(file);
        }
    }

    return { reads, writes };
};

const intersects = (a: ReadonlySet<string>, b: ReadonlySet<string>): boolean => {
    const [small, large] = a.size <= b.size ? [a, b] : [b, a];

    for (const file of small) {
        if (large.has(file)) {
            return true;
        }
    }

    return false;
};

/**
 * For every pattern, the earlier patterns it has to wait for before it may start.
 *
 * A pattern waits for an earlier one when they share a file and at least one of them writes
 * it: a writer after a writer (the later formatter sees the earlier one's result), a reader
 * after a writer (it reads the finished file) and a writer after a reader (the reader is not
 * rewritten from under it). Two readers never wait for each other, and a command with no
 * declared access neither waits nor is waited on.
 *
 * Every edge points from a later pattern to an earlier one, so the order is the one the
 * config declares, the graph has no cycle, and a run with no declared access waits for
 * nothing.
 */
export const patternWaits = (patterns: ReadonlyArray<PatternDescriptor>): ReadonlyArray<ReadonlyArray<number>> => {
    const accesses = patterns.map((pattern) => accessOf(pattern));

    return accesses.map((later, laterIndex) => {
        const waits: number[] = [];

        for (let earlierIndex = 0; earlierIndex < laterIndex; earlierIndex += 1) {
            const earlier = accesses[earlierIndex] as PatternAccess;

            if (
                intersects(earlier.writes, later.writes)
                || intersects(earlier.writes, later.reads)
                || intersects(earlier.reads, later.writes)
            ) {
                waits.push(earlierIndex);
            }
        }

        return waits;
    });
};
