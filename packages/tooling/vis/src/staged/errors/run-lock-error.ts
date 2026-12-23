import { StagedError } from "./staged-error";

/** Another `vis staged` run holds the lock of this worktree. */
export class RunLockError extends StagedError {}
