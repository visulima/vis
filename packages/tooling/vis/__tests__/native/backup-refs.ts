const STASH_MESSAGE = /vis_staged_automatic_backup-\d+-\d+-[0-9a-f]{6}/g;

/** The id in the name of a backup ref: a pid, a time and six hex digits. */
export const BACKUP_REF = /(?<=refs\/worktree\/vis-staged\/)\d+-\d+-[0-9a-f]{6}/g;

/** The hint names the commit of the backup, whose message holds a pid and a time. */
export const BACKUP_COMMIT = /(?<=\(commit )[0-9a-f]{7}(?=\))|(?<=--index )[0-9a-f]{40}/g;

/** The backups a run left: each ref with the trees of the working tree and of the index, the parents and the message. */
export const backupsOf = (git: (cwd: string, ...args: string[]) => string, root: string): string =>
    git(root, "for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/")
        .split("\n")
        .filter(Boolean)
        .map((reference) => [
            reference,
            git(root, "rev-parse", `${reference}^{tree}`).trim(),
            git(root, "rev-parse", `${reference}^2^{tree}`).trim(),
            git(root, "log", "-1", "--format=%P", reference).trim(),
            git(root, "log", "-1", "--format=%s", reference).trim(),
        ].join(" "))
        .join("\n")
        .replaceAll(BACKUP_REF, "<BACKUP>")
        .replaceAll(STASH_MESSAGE, "<BACKUP>");
