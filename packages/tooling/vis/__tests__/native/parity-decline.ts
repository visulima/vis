/**
 * Set on every run of the native binary in the parity tests. A run the binary cannot answer then ends silently with exit
 * 70, which is how a suite tells "the binary declined" from a native answer. Without it the binary names the missing Node
 * on stderr and exits 127, as it does for a user (see `process.rs`). Node ignores it, so a shared environment may carry it.
 */
export const PARITY_DECLINE = { VIS_PARITY_DECLINE: "1" } as const;
