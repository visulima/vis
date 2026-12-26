// ci-shards-probe: throwaway line so that Nx sees vis as affected in this pull request; reverted before the pull request is ready.
import { getVitestConfig } from "../../../tools/get-vitest-config";
import FileProgressReporter from "./scripts/vitest-file-progress-reporter";

const config = getVitestConfig({
    test: {
        // The shared CI reporters (dot, and github-actions on a preflight) say nothing about which file is running. This one
        // adds a line a finished file and a minute-by-minute list of the running ones, so a run that disappears names the
        // files it was in.
        ...(process.env.CI && {
            reporters: ["dot", ...(process.env.CI_PREFLIGHT ? ["github-actions"] : []), new FileProgressReporter()],
        }),
        // With `VIS_DECLINE_LOG` set (CI), the native binary's hand-overs to Node are logged for the decline census; a no-op otherwise.
        setupFiles: ["./__tests__/native/decline-log-setup.ts", "./__tests__/native/plain-npm-setup.ts"],
        // The `vis run`/staged integration tests spawn the CLI -> task-runner,
        // which probes the package manager via `npm config get` (capped at 5s)
        // and then executes real tasks. On Windows that chain routinely exceeds
        // Vitest's default 5s timeout, and the late teardown then races the
        // still-running child (EBUSY on rmdir of the temp workspace). Give the
        // integration suites room; fast unit tests never approach this.
        //
        // 30s held while only vis-affected projects ran. A lockfile change makes
        // every project affected, and the release suites then time out (with the
        // same EBUSY teardown behind them) against a Windows runner carrying the
        // whole workspace at once. 60s covers that; it is still a bound, not a wait.
        testTimeout: 60_000,
    },
});

export default config;
