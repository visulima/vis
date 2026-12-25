import { relative } from "node:path";

import type { Reporter, TestModule, TestSpecification } from "vitest/node";

const HEARTBEAT_MS = 60_000;

/**
 * Writes one line a test file when it ends, and every minute the files that are still running, to stderr.
 *
 * The `dot` reporter names no file, so a run that is killed or hangs leaves a log of dots and nothing that says what
 * was running. With this reporter the last lines of the log name the files that finished and the files that were in
 * flight (the 124 native parity files take minutes each), which is where to look for the process that went away.
 */
export default class FileProgressReporter implements Reporter {
    private total = 0;

    private finished = 0;

    private readonly running = new Map<string, number>();

    private heartbeat: NodeJS.Timeout | undefined;

    public onTestRunStart(specifications: ReadonlyArray<TestSpecification>): void {
        this.total = specifications.length;
        this.finished = 0;
        this.running.clear();

        clearInterval(this.heartbeat);
        this.heartbeat = setInterval(() => {
            if (this.running.size > 0) {
                this.write(`still running ${String(this.running.size)} file(s), oldest first: ${this.describeRunning()}`);
            }
        }, HEARTBEAT_MS);
        this.heartbeat.unref();
    }

    public onTestModuleStart(testModule: TestModule): void {
        this.running.set(testModule.moduleId, Date.now());
    }

    public onTestModuleEnd(testModule: TestModule): void {
        const startedAt = this.running.get(testModule.moduleId) ?? Date.now();

        this.running.delete(testModule.moduleId);
        this.finished += 1;

        const count = [...testModule.children.allTests()].length;
        const seconds = ((Date.now() - startedAt) / 1000).toFixed(1);

        this.write(
            `${String(this.finished)}/${String(this.total)} ${testModule.state()} ${this.name(testModule.moduleId)} (${String(count)} tests, ${seconds}s)`,
        );
    }

    public onTestRunEnd(): void {
        clearInterval(this.heartbeat);
        this.write(`run ended, ${String(this.finished)}/${String(this.total)} files finished, ${String(this.running.size)} still marked running`);
    }

    private name(moduleId: string): string {
        return relative(process.cwd(), moduleId);
    }

    private describeRunning(): string {
        const now = Date.now();

        return [...this.running.entries()]
            .toSorted(([, first], [, second]) => first - second)
            .map(([moduleId, startedAt]) => `${this.name(moduleId)} (${String(Math.round((now - startedAt) / 1000))}s)`)
            .join(", ");
    }

    private write(line: string): void {
        // The dot reporter leaves its cursor mid-line, so start on a line of our own.
        process.stderr.write(`\n[files] ${line}\n`);
    }
}
