import type { Renderer } from "../types";

/**
 * Wraps a line-printing renderer so the output of concurrent patterns appears in
 * declaration order, whatever order the patterns finish in.
 *
 * The first pattern that has not yet ended (the head) streams to `inner` live. Events of
 * every later pattern are held and replayed, in their original order, once the patterns
 * before them have ended. Events that belong to no pattern (`warn`, `info`, `error`) pass
 * straight through.
 *
 * The wrapper is only an output sink. Cancelling the run on a failure does not wait for
 * it, so a failed task still stops the other workers at once; only its lines wait for
 * their turn.
 */
export const createOrderedRenderer = (inner: Renderer): Renderer => {
    const order: string[] = [];
    const held = new Map<string, (() => void)[]>();
    const ended = new Set<string>();
    let head = 0;

    const release = (): void => {
        while (head < order.length) {
            const id = order[head] as string;
            const events = held.get(id);

            if (events) {
                held.delete(id);

                for (const event of events) {
                    event();
                }
            }

            if (!ended.has(id)) {
                return;
            }

            head += 1;
        }
    };

    const route = (patternId: string, event: () => void): void => {
        // A pattern the run never announced has no place in the order.
        if (!order.includes(patternId) || order[head] === patternId) {
            event();

            return;
        }

        const events = held.get(patternId) ?? [];

        events.push(event);
        held.set(patternId, events);
    };

    return {
        commandEnd(payload) {
            route(payload.patternId, () => {
                inner.commandEnd(payload);
            });
        },
        commandStart(payload) {
            route(payload.patternId, () => {
                inner.commandStart(payload);
            });
        },
        error: (payload) => {
            inner.error(payload);
        },
        info: (payload) => {
            inner.info(payload);
        },
        patternEnd(payload) {
            route(payload.patternId, () => {
                inner.patternEnd(payload);
            });
            ended.add(payload.patternId);
            release();
        },
        patternStart(payload) {
            route(payload.patternId, () => {
                inner.patternStart(payload);
            });
        },
        start(payload) {
            for (const pattern of payload.patterns) {
                order.push(pattern.id);
            }

            inner.start(payload);
        },
        async stop() {
            // A run that was cut short may leave patterns unfinished: show what they printed, in order.
            for (const id of order) {
                ended.add(id);
            }

            release();

            await inner.stop();
        },
        warn: (payload) => {
            inner.warn(payload);
        },
    };
};
