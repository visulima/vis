# Agent Instructions

This file provides guidance to AI coding agents when working with code in this directory.

> The root `AGENTS.md` already documents the NAPI platform packages, the `build-native.yml` matrix workflow, the `semantic-release-native-addons.mjs` plugin, and the `binding.js` runtime detection — don't repeat that here.

## Overview

`@visulima/task-runner` is the engine behind `@visulima/vis`: a monorepo task runner with two caching modes (Nx-style explicit inputs or Vite Task-style auto-fingerprinting), dependency-aware scheduling, affected detection, Turborepo-compatible HTTP remote cache, and a Bazel REAPI gRPC backend. Heavy paths (file hashing, concurrent process management, task-graph resolution and graph queries, the local cache and the CAS) run in Rust via NAPI; everything else is TypeScript. The addon is required: `loadNativeBindings` throws when it cannot load, and there is no pure-JS fallback.

## Architecture

Module layout in `src/`:

- `backends/` — remote-cache backends: `http.ts` (Turbo-compatible), `reapi.ts` (Bazel REAPI gRPC), `factory.ts` (selection by `CacheMode`), `hash-bridge.ts` (maps task-hashes <-> action-digests), `types.ts` (the `RemoteCacheBackend` contract).
- `cas/` — content-addressable store primitives (v2 layout): `digest.ts`, `paths.ts`, `store.ts`, `action-cache.ts`. Constants `V2_ROOT`/`V2_CAS`/`V2_AC`/`V2_INDEX`/`V2_TMP` and the path builders live in `paths.ts`; the file work (sha256 of a file, staging and renaming blobs, copying them out, the atomic action-cache and bridge files) is `native/core/src/cas.rs`, handed whole paths. `digestBuffer` stays on Node's own hash.
- `cache.ts` — local cache façade (`Cache`, `DEFAULT_CACHE_DIRECTORY_NAME`, size helpers). `put` resolves the outputs (globs, negatives, `{ auto: true }`) and hands the staged write and swap to `cache_put`; `restoreOutputs` is `cache_restore_outputs`. Both are `native/core` (`cache_write.rs`, `outputs.rs`), the code the native `vis run` writes and restores entries with, so there is one implementation of the entry format. `get`, the task index (`getByTaskId`/`setTaskIndex`, under the cross-process lock) and `removeOldEntries` are `native/core/src/cache_store.rs`; `__tests__/parity/cache-parity.test.ts` and `cas-parity.test.ts` compare them with the former TypeScript (`__tests__/parity/fixtures/legacy-cache.ts`, `legacy-cas.ts`).
- `concurrent.ts` / `concurrent-native.ts` — process orchestration. The native runner owns every concurrent run; there is no JavaScript spawner: a new capability goes into the Rust runner.
- `command-parser/` — `npm:build` shortcuts, `npm run watch-*` wildcard expansion, `{1}` argument placeholders.
- `flow-controllers/` — restart-with-backoff, stdin routing, timing summaries, teardown commands.
- `framework-inference.ts` — Next/Vite/CRA/Gatsby/Nuxt env-var auto-injection.
- `affected.ts` — git-diff-based change detection + dependency expansion.
- `task-graph*.ts`, `task-orchestrator.ts`, `task-scheduler.ts`, `task-hasher.ts` — scheduling and hashing. `createTaskGraph` looks up what JavaScript semantics decide (a target through the `targets` prototype, `dependsOn` falling back to the `tasks` default) and builds the task objects; the walk, the edges and the dev-only cycle breaking are `resolve_task_graph` in `native/core/src/task_graph_resolve.rs`. `__tests__/parity/task-graph-parity.test.ts` compares both against the former TypeScript implementation (`__tests__/parity/fixtures/legacy-task-graph.ts`).
- `native-binding.ts` — single chokepoint for talking to the Rust addon. Every call site requires it; a port from TypeScript keeps the observable behaviour identical and gets a parity test against the former implementation.

## Local development

- `pnpm build` produces the JS bundle only — it does NOT rebuild the native addon. Use `pnpm build:native` (release) or `pnpm build:native:debug` for Rust changes; both emit `task-runner-native.<target>.node` to the package root.
- Native source lives in `native/` (`Cargo.toml`, `src/`, `build.rs`). After editing Rust, run `pnpm build:native:debug` then `pnpm test`. CI invokes `pnpm build:native` per target.
- `__bench__/` holds Vitest benchmarks; run with `pnpm bench` (where defined) or vitest directly. Don't add benchmarks to the regular test suite.
- Optional peer deps `@grpc/grpc-js` + `@grpc/proto-loader` are only required for the REAPI backend — import lazily.

## Related

- Consumed by `@visulima/vis` (`packages/tooling/vis`), which adds the CLI, config schema, plugins, dashboard, and AI/audit features on top.
