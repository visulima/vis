## @visulima/vis [8.0.0-next.24](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.23...@visulima/vis@8.0.0-next.24) (2027-01-02)

### Features

* **vis:** answer a terminal run whose tasks wait for each other in the native view ([61bfa66](https://github.com/visulima/vis/commit/61bfa66d7b6037e14b44adb7bc8e37c5424667a3))

### Bug Fixes

* **vis:** order a run of hits by start, keep a skipped task's key, hand over a long-lived dependency ([eb602ec](https://github.com/visulima/vis/commit/eb602ecb67aae0e5105749abf75812ec6bdb2a8a))

### Documentation

* **vis:** describe how the native view runs tasks that wait for each other ([bde0bf1](https://github.com/visulima/vis/commit/bde0bf1baca6fa570b2cb1938a316d94d8bcc936))

### Tests

* **vis:** Node's captures of runs whose tasks wait for each other ([0587819](https://github.com/visulima/vis/commit/05878196cb9206382b800ae7a88a3a13f1c0004d))
* **vis:** replay harness scenarios for runs whose tasks wait for each other ([6e72772](https://github.com/visulima/vis/commit/6e72772d40d3b299c6198a77fa422b4f0a557de8))
* **vis:** replay scenarios for a combined graph, a rerun of hits, a break after a pass ([21f9e15](https://github.com/visulima/vis/commit/21f9e155de0cb3b86a67f51861b69e6c2a9ae0c3))

## @visulima/vis [8.0.0-next.23](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.22...@visulima/vis@8.0.0-next.23) (2027-01-02)

### Features

* **vis:** answer the project selectors of a dependsOn ([b5e36ee](https://github.com/visulima/vis/commit/b5e36eed453dcd1442538c94411b9ad70b494b0d))

### Documentation

* **vis:** describe the shapes the run answers in its module docs ([9bb7ee9](https://github.com/visulima/vis/commit/9bb7ee9f808c908bc03b301f50adce3d8cfab4ed))
* **vis:** say why the summary-width start check of the view stays ([fcfe628](https://github.com/visulima/vis/commit/fcfe6281069db218d7362aa9199465f98dd26cc9))

### Tests

* **vis:** build the restore-key unit test on unix only ([a893632](https://github.com/visulima/vis/commit/a893632140243510f5d32a7936ac06f457aef27a))

## @visulima/vis [8.0.0-next.22](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.21...@visulima/vis@8.0.0-next.22) (2027-01-02)

### Bug Fixes

* **release:** publish native bindings pinned to the version released with them ([#481](https://github.com/visulima/vis/issues/481)) ([b6c22e0](https://github.com/visulima/vis/commit/b6c22e08d70e0dd04c83868b70f48316670ce946))

### Continuous Integration

* **native:** run the Rust tests and the install smoke on pushes to next, and make them pass ([#482](https://github.com/visulima/vis/issues/482)) ([efd88ee](https://github.com/visulima/vis/commit/efd88eeeec34333d22b154780c33af081a92cd1a))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.1.0-next.4
* **@visulima/task-runner:** upgraded to 4.0.0-next.11
* **@visulima/tui:** upgraded to 5.1.0-next.4

## @visulima/vis [8.0.0-next.21](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.20...@visulima/vis@8.0.0-next.21) (2027-01-01)

### Features

* **vis:** answer a run whose config makes each task wait for the same target of its dependencies ([f53b825](https://github.com/visulima/vis/commit/f53b82534afcb4115d4a4578356718ad7f5c0d20))
* **vis:** answer a run whose tasks wait for tasks of other targets ([d3a9019](https://github.com/visulima/vis/commit/d3a901910a2f2b650645a56b3e67a8881fa3aada))

### Bug Fixes

* finish the scanner and CLI points [#419](https://github.com/visulima/vis/issues/419) left open ([#407](https://github.com/visulima/vis/issues/407) [#402](https://github.com/visulima/vis/issues/402) [#406](https://github.com/visulima/vis/issues/406) [#412](https://github.com/visulima/vis/issues/412) [#404](https://github.com/visulima/vis/issues/404)) ([#480](https://github.com/visulima/vis/issues/480)) ([18470d5](https://github.com/visulima/vis/commit/18470d50dffacf8b76e9de9e4f101a31fb42d8e1))
* **vis:** tag a merged release PR of private packages, read additionalPaths and the root package in generate, warn on unreleased dependencies ([#478](https://github.com/visulima/vis/issues/478)) ([a8bef86](https://github.com/visulima/vis/commit/a8bef86575cec3c9670dc776df8805ef15273a68)), closes [#475](https://github.com/visulima/vis/issues/475) [#418](https://github.com/visulima/vis/issues/418) [#418](https://github.com/visulima/vis/issues/418)

### Tests

* **vis:** expect what the run answers for a dependsOn beside outputs, not a hand-over ([e86fcef](https://github.com/visulima/vis/commit/e86fcefc2c0158f24592572087d6a0c90b3e4bc7))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.1.0-next.3
* **@visulima/task-runner:** upgraded to 4.0.0-next.10

## @visulima/vis [8.0.0-next.20](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.19...@visulima/vis@8.0.0-next.20) (2027-01-01)

### Features

* **vis:** answer a run over projects that depend on each other in the order Node starts them ([4b1e739](https://github.com/visulima/vis/commit/4b1e739a5c0d8663ab5a7d660c5b99b6a244d5cc))
* **vis:** lay the help popup out as a scroll view in the tree, so its window behaves as Node's does after a resize ([4d86dd9](https://github.com/visulima/vis/commit/4d86dd98bcfd61bf85fcd5202ea0a0a75e06dfc2))

### Bug Fixes

* **vis:** build the quit dialog as the same dialog tree, remount both dialogs across the layout switch and keep the engine's cache ring ([d2e852d](https://github.com/visulima/vis/commit/d2e852d04f829c584d9c2648277781293741f9a8))
* **vis:** keep a scrollbar's glyphs the layout they had, as the layout engine's cache does ([7db04c5](https://github.com/visulima/vis/commit/7db04c5d264c9d20c2f549e633f2201f67c4c3b3))
* **vis:** keep the layout engine's cache for every node that did not change, and measure text as the renderer does ([c63f40e](https://github.com/visulima/vis/commit/c63f40e17d47458582b0e35b0303df0d6383c1c4))

### Documentation

* **vis:** record what slice 10 proved and what it left ([5d111e4](https://github.com/visulima/vis/commit/5d111e44485172d98f93f6fd932dd6871a457c0c))

### Miscellaneous Chores

* **vis:** remove the throwaway comment from the vitest config ([#477](https://github.com/visulima/vis/issues/477)) ([83986ba](https://github.com/visulima/vis/commit/83986bae91c7d6ee9336e356045f47e7aa4a6fb2))

### Tests

* **vis:** open the panel before the task prints, so the pty test does not depend on how soon the key is read ([3db3077](https://github.com/visulima/vis/commit/3db307744c505789848958ab77150629b5af67f4))
* **vis:** order the keys of the project-edge shapes and pad the new expectations as the lint rules ask ([ce8446d](https://github.com/visulima/vis/commit/ce8446dc5b2319a045b6d33e86a833bc56a642f9))

## @visulima/vis [8.0.0-next.19](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.18...@visulima/vis@8.0.0-next.19) (2027-01-01)

### Bug Fixes

* **vis:** keep a C1 colour to its line, let a restore finish on the other abrupt exits, and make two twins independent of the title's duration ([9d870bc](https://github.com/visulima/vis/commit/9d870bc922fd817280be04db0dae806a6f387369))
* **vis:** keep the timer's keys a turn of their own and the composition ahead of a timed-out Esc ([dfc58cd](https://github.com/visulima/vis/commit/dfc58cd79dff6a61b4ccd8f70ed44914e4d0f2d1))

### Documentation

* **vis:** record what was measured of the help popup, the scrollbar and narrow layouts, and what removing them needs ([a902ac8](https://github.com/visulima/vis/commit/a902ac879a7c39ef4a4e148429d46c4f3aa74e53))

## @visulima/vis [8.0.0-next.18](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.17...@visulima/vis@8.0.0-next.18) (2027-01-01)

### Features

* **vis:** hold text above U+00FF back for 50 ms as Node's input layer does, and bound an open paste ([8035d75](https://github.com/visulima/vis/commit/8035d759d949a2b2fb1f1d400faf5cc4d70c3b87))
* **vis:** print the notices after a terminal run natively ([02f8ec2](https://github.com/visulima/vis/commit/02f8ec280bf8afb75eac3539c2a267104f1c8bc5))
* **vis:** read a bracketed paste, kitty keyboard reports and an overdue Esc as Node's input layer does ([017cc67](https://github.com/visulima/vis/commit/017cc67025de62c48ea0ead1c80721a7122abd3c))
* **vis:** restore the outputs of a cache hit found when a task starts in the native run view ([3fc4576](https://github.com/visulima/vis/commit/3fc45763d935607d4b6aa77c9ed8aa3cfdc82f7e))
* **vis:** wrap the exit summary's banner and count to the terminal's width when the view ends, and the quit dialog to its own ([f8faa00](https://github.com/visulima/vis/commit/f8faa00753878b73d3177b30e80f5e60d524b47d))

### Bug Fixes

* **vis:** give a task on a pty the login shell as `SHELL` when the run's environment has none ([73030ba](https://github.com/visulima/vis/commit/73030ba7554c870fd80e552af4138a8670bf56e0))
* **vis:** go on with an open colour at the next line of a task's output and read SGR parameters as Node does ([6dba01a](https://github.com/visulima/vis/commit/6dba01a126ce3c133191a3c3b073b80f4a9b8257))
* **vis:** lay a task's output out as Node's text layer does: tabs, C1 controls, control strings ([0e0ef35](https://github.com/visulima/vis/commit/0e0ef35e2e7631b6c1e5b096361e48b8ba4a4e0a))
* **vis:** leave more of the notice step to Node and compare versions as semver does ([0919606](https://github.com/visulima/vis/commit/0919606d3337f986e683b122d5e7c6633828a236))

### Documentation

* **vis:** record the measured cost and the limits of the native notice step ([0f4ae61](https://github.com/visulima/vis/commit/0f4ae61fe23eff3b2bb7bfca5f79a80c07e705b5))

### Code Refactoring

* **vis:** keep the tips as data that both CLIs read ([c10d11a](https://github.com/visulima/vis/commit/c10d11aa2b27c5f0816cde333f99564d9da5a25b))

### Tests

* **vis:** hold a rerun over inputs that cannot be read to Node's captures ([11447e8](https://github.com/visulima/vis/commit/11447e88f61725f3361224f48b99ecf4c799d095))
* **vis:** hold the notice refresh to its limits and check the timing script ([48c4655](https://github.com/visulima/vis/commit/48c4655106a96a7d0f681f66142411cc91e997aa))
* **vis:** hold the wrapped filter bar and Backspace over a long filter to Node's captures ([fcfa356](https://github.com/visulima/vis/commit/fcfa35690394a3c873c776028ac959f1428f9baa))
* **vis:** seed the quiet notice state with the workspace ([78bcdc2](https://github.com/visulima/vis/commit/78bcdc2de0ac282884a1c12a63406d99bdeb8470))

## @visulima/vis [8.0.0-next.17](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.16...@visulima/vis@8.0.0-next.17) (2026-12-29)

### Features

* **vis:** hand the notices after a native terminal run to Node's entry ([98fc139](https://github.com/visulima/vis/commit/98fc139185e4dde45022162df23c079cf41d761c))
* **vis:** print the notices after a command from an internal entry the native binary can start ([b9ef2cb](https://github.com/visulima/vis/commit/b9ef2cb8a88f3b14d87c501634d487fb91563a35))
* **vis:** render a failed task's block from an internal entry the native binary can start ([b1f6aad](https://github.com/visulima/vis/commit/b1f6aad3b5e0e1de0f68b431619c28d213032c39))
* **vis:** show a failed task's source-mapped block in the native panel through Node's own function ([df0efe4](https://github.com/visulima/vis/commit/df0efe44aee30eb9981a904e85bae77b68565e4f))

### Documentation

* **vis:** record what slice 8 of the native live view did, measured and not ([8be1f1a](https://github.com/visulima/vis/commit/8be1f1a3cc5432374236bf8ef02ea9ff601ad64c))

### Tests

* **vis:** add a retry, a rerun and an overflowing block to the failure-block capture ([1b2150a](https://github.com/visulima/vis/commit/1b2150ab389cea0543ddadea216ab86b5ea78076))
* **vis:** capture the failed task's source-mapped block in Node's live view ([9d414da](https://github.com/visulima/vis/commit/9d414dad2a5e8ac3bd1f55bd3248fd00ec6839ce))
* **vis:** hold every hand-over of a terminal run to be decided before the screen or a file is touched ([32a4d0c](https://github.com/visulima/vis/commit/32a4d0ca19b2e28930c471b09ff9e2abf180b4a3))
* **vis:** replay the live view without VIS_CLI_TEST and never block on a process that waits for its output ([c26a37b](https://github.com/visulima/vis/commit/c26a37bab1a7fc844a9205ae31fc52b5c50314f0))

## @visulima/vis [8.0.0-next.16](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.15...@visulima/vis@8.0.0-next.16) (2026-12-26)

### Features

* **vis:** draw a view of cache hits with auto-exit or quiet output and read --output-style in the native `vis run` view ([4972543](https://github.com/visulima/vis/commit/49725435023fe8b94c4f95f849ceca57172704c5))
* **vis:** run a persistent target in the native `vis run` view ([aa69145](https://github.com/visulima/vis/commit/aa691452d7e796dacf2f20a563f10bf659f93b34))

### Bug Fixes

* **vis:** end the native live view with 1 while a task is failed, as Node's now does ([edebeb8](https://github.com/visulima/vis/commit/edebeb88ac6ec514c89cb9e67b8c6c650c997e5b))
* **vis:** exit with 1 when a failed run is closed in the terminal view ([40ed8a3](https://github.com/visulima/vis/commit/40ed8a3e0304e0bc2edfa4145a56e3e5b6636525))
* **vis:** stop each server once, keep a leaver's group in view and say why a server did not start ([50f9462](https://github.com/visulima/vis/commit/50f9462690893a8a218bcfe5defae6b6d5cd0944))

### Documentation

* **vis:** record the native `vis run` view replayed on x86_64 Linux ([d4717e1](https://github.com/visulima/vis/commit/d4717e1b0633fa4f707bdd84f92d2d78924a4ba7))
* **vis:** record what slice 7 of the native live view did, measured and not ([f50c2e5](https://github.com/visulima/vis/commit/f50c2e56265e9d458f247dfd6a6a434aed822f16))

### Tests

* **vis:** capture the service dock of `vis run` in Node and record its layout ([cb59a0e](https://github.com/visulima/vis/commit/cb59a0e05bf8cbb79211b97421cc0a972640c0e1))

### Continuous Integration

* split the vis tests into four balanced parallel jobs ([#474](https://github.com/visulima/vis/issues/474)) ([eb02750](https://github.com/visulima/vis/commit/eb027504508e602b1059c98cd151e96aa74ae914))

## @visulima/vis [8.0.0-next.15](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.14...@visulima/vis@8.0.0-next.15) (2026-12-26)

### Features

* **vis:** add a full-screen terminal session with Node's escape contract ([912a3a3](https://github.com/visulima/vis/commit/912a3a39bc864844db5e2fccac09258b183b04e9))
* **vis:** add an inline ratatui spinner and y/N prompt spike to the native CLI ([6720418](https://github.com/visulima/vis/commit/672041855071f47217dd7e313f06a0139eccf346))
* **vis:** answer `advisories prune --db` in the native binary ([36ee271](https://github.com/visulima/vis/commit/36ee271c21d567117c26f79a1732d4992c69a0f0))
* **vis:** answer `docker init` and `docker prune` natively ([c84180d](https://github.com/visulima/vis/commit/c84180d292ec9c9834732743b4b63b88c36a8af7))
* **vis:** answer `hook add secrets` natively ([3104001](https://github.com/visulima/vis/commit/3104001f602d613158a36d5b4f8679bf57b5584c))
* **vis:** answer `import --dry-run` natively ([#447](https://github.com/visulima/vis/issues/447)) ([9235ba1](https://github.com/visulima/vis/commit/9235ba14ff09a5576f67a33d7630cdae0d915726))
* **vis:** answer `split --dry-run` natively ([#445](https://github.com/visulima/vis/issues/445)) ([4f748a2](https://github.com/visulima/vis/commit/4f748a2df7ce104a85508e21a45e2eedb17db025))
* **vis:** answer `toolchain detect` and `toolchain which` natively ([#446](https://github.com/visulima/vis/issues/446)) ([a91aca1](https://github.com/visulima/vis/commit/a91aca18a562b7bdffebfcb07b9ad5d815aa8afa))
* **vis:** answer `version` and `completion` natively ([b03a0a7](https://github.com/visulima/vis/commit/b03a0a7c9862ba147f6d72eeb62c0ca815fb97d3))
* **vis:** answer `vis advisories bloom sync` in the native binary ([75bae43](https://github.com/visulima/vis/commit/75bae439c70d3a97be836a42e44a9adbef8b0724))
* **vis:** answer `vis advisories status` in the native binary ([49adeee](https://github.com/visulima/vis/commit/49adeee9685b62c93bd61b145da7e19d3e5ad076))
* **vis:** answer `vis advisories sync --format json` in the native binary ([c26c309](https://github.com/visulima/vis/commit/c26c3097a89e548933578825ffe2542b7caf3c64))
* **vis:** answer `vis create --list` and the local templates natively ([#465](https://github.com/visulima/vis/issues/465)) ([25d7ba7](https://github.com/visulima/vis/commit/25d7ba754870bb6435f77202e6d3b499846d0ea7))
* **vis:** answer `vis docker lint` in the native binary ([#467](https://github.com/visulima/vis/issues/467)) ([9afb0e0](https://github.com/visulima/vis/commit/9afb0e0478b3ae47e06140913b793db7b9b84df5))
* **vis:** answer `vis docker scaffold --no-prune-lockfile` in the native binary ([184f18e](https://github.com/visulima/vis/commit/184f18ea6b942dce67683f719922c9091a893c1e))
* **vis:** answer `vis toolchain install` in the native binary ([d210b3d](https://github.com/visulima/vis/commit/d210b3d17fa75c3b7eb9c88ddfb3b5a404b7114b))
* **vis:** answer `vis toolchain status` in the native binary ([ca27a35](https://github.com/visulima/vis/commit/ca27a35b655907c32aa83ce79896a0918f21c776))
* **vis:** answer `vis toolchain use` in the native binary ([c06a223](https://github.com/visulima/vis/commit/c06a223c44f14c9c8940869a8dabcc98a668c88e))
* **vis:** answer cache verify natively ([43487e4](https://github.com/visulima/vis/commit/43487e465ed9ceb8925ba986319a4cff8e4a1189))
* **vis:** answer the husky branch of `vis hook migrate` in the native binary ([42c2cb2](https://github.com/visulima/vis/commit/42c2cb2f00074add691bf3e3c1f0cb9f6259f014))
* **vis:** answer the prek branch of `vis hook migrate` in the native binary ([9790e91](https://github.com/visulima/vis/commit/9790e91dfa1c0dbbd4914b1cd801ab561038e89f))
* **vis:** answer what `vis import` refuses before it starts git in the native binary ([b7cc32c](https://github.com/visulima/vis/commit/b7cc32c88cd5dbedada5d4345d498b16672eda95))
* **vis:** answer what `vis split` refuses before it starts git in the native binary ([a4c65a2](https://github.com/visulima/vis/commit/a4c65a241e6d41be6a7db03549fc1fee365a32a3))
* **vis:** back up `vis staged` under a private per-worktree ref instead of a stash entry ([#463](https://github.com/visulima/vis/issues/463)) ([91b6d9f](https://github.com/visulima/vis/commit/91b6d9fcbf211c7ae9e9ee83216cd882d7996b56))
* **vis:** draw a fully cached `vis run` on the alternate screen natively ([c8f9c84](https://github.com/visulima/vis/commit/c8f9c844a73546954738fa527c02be883a5705ad))
* **vis:** draw the output panel in the native view of a terminal run ([e661035](https://github.com/visulima/vis/commit/e66103592d06263e3d052014106d11c078d39ed5))
* **vis:** hide and restore the unstaged hunks of partially staged files in the native `vis staged` ([589a82c](https://github.com/visulima/vis/commit/589a82c032019ccd2c565bccce93bacee0342893))
* **vis:** lay the native live view out with the engine of Node's renderer ([3b0d502](https://github.com/visulima/vis/commit/3b0d5020e027cee1ff79300c2fc40dba54b456d9))
* **vis:** navigate, filter and ask for help in the native view of a cached `vis run` ([ad60caf](https://github.com/visulima/vis/commit/ad60caf8000c12af72cf3fd33b27b1560c51c13b))
* **vis:** parse `vis cache clean` and `vis cache prune` in the native binary with the manifest's argument tree ([c76a40b](https://github.com/visulima/vis/commit/c76a40bc73750ea98f5f003ffc1b10e77ef53058))
* **vis:** parse `vis cache hash` and `vis cache why` in the native binary with the manifest's argument tree ([5c463d4](https://github.com/visulima/vis/commit/5c463d48cd3bc49644cb7573f5d6be411b3d6b9b))
* **vis:** parse `vis cache list`, `vis cache size` and `vis cache verify` in the native binary with the manifest's argument tree ([39cacf9](https://github.com/visulima/vis/commit/39cacf95141d1431cddcc5fb309eaaafb640aff4))
* **vis:** parse the arguments of `vis list` in the native binary with a tree built from the manifest ([#462](https://github.com/visulima/vis/issues/462)) ([39adc37](https://github.com/visulima/vis/commit/39adc37b4d00278d3e231748ca0dd1cfd85738b8))
* **vis:** print parallel `vis staged` output in declaration order and run writers of one file in order ([#460](https://github.com/visulima/vis/issues/460)) ([256cce3](https://github.com/visulima/vis/commit/256cce3f9873709cbe0ebf2f42468bb9f5339017))
* **vis:** prune the pnpm lockfile of `vis docker scaffold` in the native binary ([26a702a](https://github.com/visulima/vis/commit/26a702a96e229b240ccd1d4f36e0294da50f43cc))
* **vis:** record a recovery state per `vis staged` run and report a leftover one on the next run ([c3e63b5](https://github.com/visulima/vis/commit/c3e63b501c7f63a76fe5c27e1fa92d66097f64db))
* **vis:** restore what a killed `vis staged` run hid and drop its backup after two clean looks ([e7657db](https://github.com/visulima/vis/commit/e7657dbe8e83e260cd73abc03a622c13b36fe61f))
* **vis:** run the tasks that miss on ptys in the native view of a terminal run ([21c8ff1](https://github.com/visulima/vis/commit/21c8ff1b60bfa8d0a02143a8039c49181513bd15))
* **vis:** stop the task groups of a live view on every way out of it ([e895573](https://github.com/visulima/vis/commit/e895573bf69f11bf3b67fbb76b0d0fde7ce112b2))
* **vis:** take a per-worktree run lock in `vis staged`, in Node and in the native binary ([#456](https://github.com/visulima/vis/issues/456)) ([62b0002](https://github.com/visulima/vis/commit/62b0002b1a3300d13c6265da32b4abc1004ab4fc))
* **vis:** tell the native argument tree which commands hand unknown tokens to their handler ([#464](https://github.com/visulima/vis/issues/464)) ([b8b9850](https://github.com/visulima/vis/commit/b8b985091e79265e8b3f19ad03b08a80d3f312bb))
* **vis:** type into a running task, run every task again and retry a failed one in the native live view ([20afac0](https://github.com/visulima/vis/commit/20afac0c7a95e6593344deaaceb12270a10ce487))

### Bug Fixes

* resolve the open issues on next ([#419](https://github.com/visulima/vis/issues/419)) ([a053a05](https://github.com/visulima/vis/commit/a053a056e098c9be7a88b26ab8b2f7ad4054c007)), closes [#365](https://github.com/visulima/vis/issues/365) [#368](https://github.com/visulima/vis/issues/368) [#369](https://github.com/visulima/vis/issues/369) [#402](https://github.com/visulima/vis/issues/402) [#403](https://github.com/visulima/vis/issues/403) [#404](https://github.com/visulima/vis/issues/404) [#405](https://github.com/visulima/vis/issues/405) [#406](https://github.com/visulima/vis/issues/406) [#407](https://github.com/visulima/vis/issues/407) [#408](https://github.com/visulima/vis/issues/408) [#409](https://github.com/visulima/vis/issues/409) [#410](https://github.com/visulima/vis/issues/410) [#411](https://github.com/visulima/vis/issues/411) [#412](https://github.com/visulima/vis/issues/412) [#413](https://github.com/visulima/vis/issues/413) [#414](https://github.com/visulima/vis/issues/414) [#415](https://github.com/visulima/vis/issues/415) [#416](https://github.com/visulima/vis/issues/416) [#417](https://github.com/visulima/vis/issues/417) [#366](https://github.com/visulima/vis/issues/366) [#367](https://github.com/visulima/vis/issues/367) [#408](https://github.com/visulima/vis/issues/408) [#412](https://github.com/visulima/vis/issues/412) [#407](https://github.com/visulima/vis/issues/407) [#366](https://github.com/visulima/vis/issues/366) [#367](https://github.com/visulima/vis/issues/367) [#414](https://github.com/visulima/vis/issues/414) [#410](https://github.com/visulima/vis/issues/410) [#409](https://github.com/visulima/vis/issues/409) [#411](https://github.com/visulima/vis/issues/411) [#403](https://github.com/visulima/vis/issues/403) [#405](https://github.com/visulima/vis/issues/405) [#369](https://github.com/visulima/vis/issues/369) [#413](https://github.com/visulima/vis/issues/413) [#417](https://github.com/visulima/vis/issues/417) [#416](https://github.com/visulima/vis/issues/416) [#415](https://github.com/visulima/vis/issues/415) [#404](https://github.com/visulima/vis/issues/404) [#406](https://github.com/visulima/vis/issues/406) [#365](https://github.com/visulima/vis/issues/365) [#368](https://github.com/visulima/vis/issues/368) [#402](https://github.com/visulima/vis/issues/402) [#402](https://github.com/visulima/vis/issues/402) [#402](https://github.com/visulima/vis/issues/402) [#402](https://github.com/visulima/vis/issues/402) [#412](https://github.com/visulima/vis/issues/412)
* **vis:** build the screen example on Windows, where tasks of the live view are not started ([950275f](https://github.com/visulima/vis/commit/950275f42ee59b18ca907067cb818dea5d2a8d8f))
* **vis:** check the hidden hunks file by file and undo a three-way merge that fails ([df97f93](https://github.com/visulima/vis/commit/df97f935d047684b8ecb4917b0c9e8d2e7c33102))
* **vis:** close the native parity gaps behind the failing native tests ([#472](https://github.com/visulima/vis/issues/472)) ([0a00097](https://github.com/visulima/vis/commit/0a00097c217be329469e793ea028a10638ca5b53))
* **vis:** end the whole process tree of a `vis staged` task when the native run is cancelled ([#461](https://github.com/visulima/vis/issues/461)) ([e67b3fb](https://github.com/visulima/vis/commit/e67b3fb8042cf66e7cbaf38d77dc7c1d5abcb52e))
* **vis:** end the whole process tree of a `vis staged` task when the run is cancelled ([#455](https://github.com/visulima/vis/issues/455)) ([9792dd1](https://github.com/visulima/vis/commit/9792dd19dbafba03a5013d87e078715ba4ff2cd2))
* **vis:** fail a --hide-all run whose stash cannot be made or cannot be put back ([b78ecee](https://github.com/visulima/vis/commit/b78ecee90dc68e3af97a7c023bd130c38d2866a7))
* **vis:** harden the release lockfile sync and generated workflow, and clear the preflight after a no-op pnpm install ([#372](https://github.com/visulima/vis/issues/372)) ([ffb9922](https://github.com/visulima/vis/commit/ffb9922ff580239b0e7a681bbc1a8a5f5a534221)), closes [#365](https://github.com/visulima/vis/issues/365) [#369](https://github.com/visulima/vis/issues/369)
* **vis:** keep the hidden unstaged edit when a staged run returns early ([71da623](https://github.com/visulima/vis/commit/71da623ee74fae51cdab185760ea3502b3c1e25b))
* **vis:** keep the live view's panels as Node's are when a timer finds none, the terminal is too small or a window is dragged ([52751ec](https://github.com/visulima/vis/commit/52751ece969d323a8aba3b1c5cbb6de8f95d6854))
* **vis:** keep the unstaged hunks of a run without a backup in a patch file until they are back ([7681518](https://github.com/visulima/vis/commit/768151851204f6c9e9e342ca0f158b6c9fc6c057))
* **vis:** lay the output panel out the way Node does where a review found it did not ([c65d3f3](https://github.com/visulima/vis/commit/c65d3f3181ede4ac9607935f763eefe1423ccd90))
* **vis:** let a held-back Esc time out while tasks wake the view, and read keys before the wake-up ([6e070cf](https://github.com/visulima/vis/commit/6e070cf9fbacaf3b33758efe3f4e3da8d695a239))
* **vis:** make the native Rust and test jobs hold on all three platforms ([#473](https://github.com/visulima/vis/issues/473)) ([5ce06d0](https://github.com/visulima/vis/commit/5ce06d02eb600bbf88debb2977f0f6d5b85587d7))
* **vis:** make the outside-CI parity assertions unconditional ([2027f18](https://github.com/visulima/vis/commit/2027f189e412702ca4f5fdb9dbe718000a34277d))
* **vis:** merge the hidden unstaged hunks three ways without staging them ([9cd0d89](https://github.com/visulima/vis/commit/9cd0d89a3f70995891a405b7bbf4b8cdcea4d8bf))
* **vis:** put a hidden unstaged insertion back where it was written and tell a hunk that is back by its content ([7b61e5b](https://github.com/visulima/vis/commit/7b61e5b922c7251db1be65b254836578b0ba081d))
* **vis:** put the hidden unstaged hunks back when the preparation of a staged run fails ([1331c48](https://github.com/visulima/vis/commit/1331c48c686ca4886544cf156f4ec31a3f7e7d0b))
* **vis:** say that the stash is kept and why it no longer applies when --hide-all meets --revert ([f529f15](https://github.com/visulima/vis/commit/f529f15458876eb8b0e358b6f5eed3f9566e6407))
* **vis:** wait for the package manager's pipes and refuse a linked dispatcher directory in the native `hook migrate` ([5d2d796](https://github.com/visulima/vis/commit/5d2d79625ac2f5981c8e36dc9aac125ab16595f0))
* **vis:** write the prune warning first and read COLUMNS the way pail does ([6f48c4b](https://github.com/visulima/vis/commit/6f48c4bc9e6bc3ca25b97126c0e8a92d2af88ed8))

### Documentation

* **vis:** design the native rebuild of the `vis run` terminal live view ([25de338](https://github.com/visulima/vis/commit/25de338cb97e1610d36377d83eec3953dfdee2e7))
* **vis:** record what slice 3 of the native live view did, measured and not ([5af6233](https://github.com/visulima/vis/commit/5af62332795fc4454965492529e024502fd5879d))
* **vis:** record what slice 4 of the native live view did, measured and not ([dcb77a5](https://github.com/visulima/vis/commit/dcb77a5668683c310cbe8c6b2e37fb9b5d760500))
* **vis:** record what slice 5 of the native live view did, measured and not ([72a2b92](https://github.com/visulima/vis/commit/72a2b92b38b2bbfda9e1ac80ce051046a4765711))
* **vis:** record what slice 6 of the native live view did, measured and not ([6cfd924](https://github.com/visulima/vis/commit/6cfd9248477976dbd8bafd86bf597923a3ec79b6))
* **vis:** record where a hidden replacement or deletion can still be put back in the wrong place ([2f2aa9b](https://github.com/visulima/vis/commit/2f2aa9b80d2b065c7c9d5e438a26cdc74b7c9d05))

### Styles

* **vis:** clear the formatter and lint failures on the native routes ([3089c60](https://github.com/visulima/vis/commit/3089c604b4963f2ef78dd4510de307b3d1b71fcd))
* **vis:** clear the lint errors of the toolchain port ([#448](https://github.com/visulima/vis/issues/448)) ([a30dfe9](https://github.com/visulima/vis/commit/a30dfe9adbdad1071a4f7b62b09476b1939d4bfa))

### Miscellaneous Chores

* update dependencies and the pnpm pin ([#454](https://github.com/visulima/vis/issues/454)) ([bd0b40f](https://github.com/visulima/vis/commit/bd0b40f210d0b97af695e741351f284a1ae29ffe))

### Code Refactoring

* **vis:** answer `vis add` natively outside CI ([40b13e4](https://github.com/visulima/vis/commit/40b13e4e6ac9f97ebfe0bf499f0fca16607c79de))
* **vis:** answer `vis check` natively outside CI ([a1229b4](https://github.com/visulima/vis/commit/a1229b4e0912b473cd6b8d5c03466d0620fdf2b1))
* **vis:** answer `vis hook list` and `vis hook uninstall` natively outside CI ([6fdab0a](https://github.com/visulima/vis/commit/6fdab0afac352b68096e9c1226f23df91dd1bdb9))
* **vis:** answer `vis ignore` natively outside CI ([78eac7c](https://github.com/visulima/vis/commit/78eac7cc2212358ba20890c092eb3fe0d737ea74))
* **vis:** answer `vis implode` natively outside CI ([b8c8ced](https://github.com/visulima/vis/commit/b8c8ced8a5d74309aa980d4030d448f01a6f3ac0))
* **vis:** answer `vis install` natively outside CI ([ff7d11f](https://github.com/visulima/vis/commit/ff7d11fec2ba1799aae6c38997e2c7fb6c829d7f))
* **vis:** answer `vis replay` natively outside CI ([e09e7bd](https://github.com/visulima/vis/commit/e09e7bdc4bec7865f0bc7f16040a28c43eff7647))
* **vis:** answer `vis secrets` natively outside CI ([e032131](https://github.com/visulima/vis/commit/e032131c48d37d7f58eb0b7161f47698124aad5b))
* **vis:** answer `vis up` natively outside CI ([2e0f6da](https://github.com/visulima/vis/commit/2e0f6daad0ff91ccdde24f8ba40efba60b803c45))
* **vis:** answer the `vis cache` subcommands natively outside CI ([da24dd0](https://github.com/visulima/vis/commit/da24dd06a18ea3f14d27c0373760e494dafd6fc8))
* **vis:** drop the unused binding the panic hook kept for non-unix builds ([e1691c5](https://github.com/visulima/vis/commit/e1691c5bfc58836f09b8019e062cf7f12bf64b91))
* **vis:** name the planned write apart from the function that does it ([d743924](https://github.com/visulima/vis/commit/d7439242b29a4b64402a896530ae325ff13d9e9a))
* **vis:** name the replacement install command of the native `hook migrate` once ([d93bb22](https://github.com/visulima/vis/commit/d93bb229ff5d0f5cb73bbbe736d98d58e1b1ca0d))
* **vis:** parse `vis check` in the native binary with the manifest's argument tree ([6dbdd2e](https://github.com/visulima/vis/commit/6dbdd2ed5790941c0935b799e249afc71f73e447))
* **vis:** parse `vis hook list`, `vis hook uninstall` and `vis replay` in the native binary with the manifest's argument tree ([571284a](https://github.com/visulima/vis/commit/571284a14ef93f8f7a961e3852e0b7edd0343325))
* **vis:** parse `vis ignore` in the native binary with the manifest's argument tree ([fe6ff36](https://github.com/visulima/vis/commit/fe6ff367902bec49f67dd83449f93bde6c5d719d))
* **vis:** parse `vis implode` in the native binary with the manifest's argument tree ([c974b8c](https://github.com/visulima/vis/commit/c974b8cd335e33a7315758f8a7a9e6071ace2c91))
* **vis:** parse `vis install` and `vis add` in the native binary with the manifest's argument tree ([7e024df](https://github.com/visulima/vis/commit/7e024dfec31db91d04e359ba4f1cb8278459b24a))
* **vis:** parse `vis run`, `vis exec` and `vis dlx` in the native binary with the manifest's argument tree ([e08a6b1](https://github.com/visulima/vis/commit/e08a6b1ecfb9f9bfa1ff1585d10c0598ae73a893))
* **vis:** parse `vis secrets` in the native binary with the manifest's argument tree ([b7a13fe](https://github.com/visulima/vis/commit/b7a13fed36a4f8b6f33828cccdcd03944ca96894))
* **vis:** tidy the advisories prune plan comment and one weak test ([64b1ed7](https://github.com/visulima/vis/commit/64b1ed75d62e2838248ea207ffbe6f875a799382))
* **vis:** tidy the staged restore fields and comments ([b11c470](https://github.com/visulima/vis/commit/b11c47086b6f5ee0986339b9f6b82c1467f4b658))
* **vis:** trim the docker init output path and a duplicate test ([d117008](https://github.com/visulima/vis/commit/d117008fae08f16910305a69c933f48a86874225))

### Tests

* **vis:** add a pty capture harness and reference captures for the run live view ([a83de64](https://github.com/visulima/vis/commit/a83de64544b8bea11770569138ee1714f4867776))
* **vis:** capture cached-view at the sizes that decide the layout rules ([8e1a27b](https://github.com/visulima/vis/commit/8e1a27b85a5ef2a4d386c45105ad1d89fcda0938))
* **vis:** capture runs that execute tasks on a fixture the native run can answer ([1951451](https://github.com/visulima/vis/commit/1951451d74b2e2b55f224a807857465a72633e7f))
* **vis:** capture the cached list views, their keys and the sizes that decide their layout ([4c44271](https://github.com/visulima/vis/commit/4c44271d5f510c818665a6e96c5324f8bbe8100d))
* **vis:** capture the input mode, the rerun and the retry in Node and replay them ([eea366c](https://github.com/visulima/vis/commit/eea366c0572231f00089ca331ba4d1bc2010d37a))
* **vis:** capture the output panel of the terminal run on a fixture the native run can answer ([a2043d7](https://github.com/visulima/vis/commit/a2043d7551c3f03651f683634353a9257d95ef12))
* **vis:** capture the stacked layout and the resized view in Node and replay them ([aefc6d7](https://github.com/visulima/vis/commit/aefc6d7c2d018d28dc51c252a62c84c64e4fb33b))
* **vis:** cover a dotted hooks directory and two paths the hook add parity hands over ([4db3cd7](https://github.com/visulima/vis/commit/4db3cd7d8d86a24bfaefaf003fa37795762026d2))
* **vis:** cover format characters in cache verify names and task ids ([de4f454](https://github.com/visulima/vis/commit/de4f454b2a7aac3231b312598046eaa86c3fd6d5))
* **vis:** cover more words that are no shell in the completion parity test ([99a4144](https://github.com/visulima/vis/commit/99a41447ff3120cbf15137f36eedc30852688f39))
* **vis:** drop an assertion that proved nothing in the recovery-state workflow test ([f27383a](https://github.com/visulima/vis/commit/f27383a7beea3aa8f7704d2f2a64d899fedef0c3))
* **vis:** hold a colour reply cut after its ESC to the wait of a lone ESC without a sleep ([21e7bf8](https://github.com/visulima/vis/commit/21e7bf8773bb17ad5333b8da019e7854b9a90a21))
* **vis:** hold the input mode, the rerun and the retry to a real terminal ([0ca68e9](https://github.com/visulima/vis/commit/0ca68e997b574fbe9bb73948ff5b90632c0d5cc8))
* **vis:** hold the narrow side-by-side captures to the width at which the slots' waiting row fits ([b15afd5](https://github.com/visulima/vis/commit/b15afd5859b1888be1a63159f2826ceed5111565))
* **vis:** hold the view to a resize storm, dialogs resized open and the stacked panel on a pty ([aae2538](https://github.com/visulima/vis/commit/aae253895ca25ef2e9378c8d747b8ded52d37efa))
* **vis:** make a run whose driver was stalled between cut key writes no failure of the view ([a467dd1](https://github.com/visulima/vis/commit/a467dd15dd2b223a258a1fb26f83ca0936401f18))
* **vis:** make every cut key or reply of the pty tests count only when the driver wrote it in time ([1448a0e](https://github.com/visulima/vis/commit/1448a0ec9b3ccebf466ad0dd49cc307afc65debd))
* **vis:** make the cached-view fixture one the native run can answer ([775a756](https://github.com/visulima/vis/commit/775a756e9ac3c60bdc8972819e529a2f23d357ba))
* **vis:** name the live directories of the cache verify parity cases ([53625b9](https://github.com/visulima/vis/commit/53625b9db09be1eb339e8541c33b4a3394475dc3))
* **vis:** name the npm a handed-over plain run looked for in the failure of the view tests ([4cf989c](https://github.com/visulima/vis/commit/4cf989c78548dbd4ee8508ea82be9c32c9ac2176))
* **vis:** read a hung-up terminal's settings only where the platform still answers ([3b4d638](https://github.com/visulima/vis/commit/3b4d638b5d1658227aca4d5f8d2fffa80db10d55))
* **vis:** record the prek branch of `vis hook migrate` in a golden corpus ([109585d](https://github.com/visulima/vis/commit/109585d04c641859ed4924dceeacd9dbbfb16359))
* **vis:** word one completion parity test title plainly ([4b87f5b](https://github.com/visulima/vis/commit/4b87f5b9fb441111b91d9f4b5a82230c889165b6))
* **vis:** write the parts of a cut key as soon as the child has read the one before ([b2d8830](https://github.com/visulima/vis/commit/b2d88300bc96e92da187fac5c83a4886c05e4015))

### Continuous Integration

* stream the vis test output and fix the stale expectations that keep Test red ([#471](https://github.com/visulima/vis/issues/471)) ([6ddbb53](https://github.com/visulima/vis/commit/6ddbb536690cd9a998f5f069c79b1e1d40229c60))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.1.0-next.2
* **@visulima/task-runner:** upgraded to 4.0.0-next.9
* **@visulima/tui:** upgraded to 5.1.0-next.3

## @visulima/vis [8.0.0-next.14](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.13...@visulima/vis@8.0.0-next.14) (2026-12-13)

### Features

* **task-runner, vis:** say that a refused restore left the outputs as they were ([#389](https://github.com/visulima/vis/issues/389)) ([8783339](https://github.com/visulima/vis/commit/878333937744609a13a600c44053db39b934abb0))
* **task-runner:** archive empty files and empty directories of an output ([a46ac4e](https://github.com/visulima/vis/commit/a46ac4e83d327908dc46af20b1eb8c15985d3d4f))

### Bug Fixes

* **task-runner, vis:** refuse a restore through a parent link that leaves the workspace ([#388](https://github.com/visulima/vis/issues/388)) ([398735c](https://github.com/visulima/vis/commit/398735c15073653a2d05357e38fb535d0badb6b2))
* **task-runner, vis:** run a task whose cache hit cannot take its restore locks ([#384](https://github.com/visulima/vis/issues/384)) ([c7dbc3a](https://github.com/visulima/vis/commit/c7dbc3a39ace6889b7d954d748f661cffe3acb85))
* **task-runner:** harden the restore of empty files and directories ([8ad2c71](https://github.com/visulima/vis/commit/8ad2c718843043f18c607f2a728cb1283108631e))
* **vis:** print the user mistakes of hook add, hook migrate, import and split as a message ([#390](https://github.com/visulima/vis/issues/390)) ([940af18](https://github.com/visulima/vis/commit/940af18a9aeb308e2e5b71ecf717c5fc79b847d9))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.8

## @visulima/vis [8.0.0-next.13](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.12...@visulima/vis@8.0.0-next.13) (2026-12-12)

### Features

* **task-runner:** store and restore a task's outputs in the cache entry layout ([b76ac10](https://github.com/visulima/vis/commit/b76ac10240ac05a74c012b20d7e7d630d2a3642b))
* **vis:** restore a cache hit's outputs in the native `vis run` ([bc48db8](https://github.com/visulima/vis/commit/bc48db87e0b664c9cc561e71c9e21fb20fc1c87d))
* **vis:** run several tasks that miss the cache in the native `vis run` ([#360](https://github.com/visulima/vis/issues/360)) ([ec07f51](https://github.com/visulima/vis/commit/ec07f51d2d2f103aab288b470bb20e8216a4c71a))
* **vis:** store a miss's outputs in the native vis run ([#378](https://github.com/visulima/vis/issues/378)) ([fab5770](https://github.com/visulima/vis/commit/fab57708122f7159f5b68cb930c15f2e9cb04490))

### Bug Fixes

* **task-runner:** lock output restores per destination ([#376](https://github.com/visulima/vis/issues/376)) ([93a7e20](https://github.com/visulima/vis/commit/93a7e201cc9e186e24a44cf80950baf5dc673ba3))
* **vis:** hand a run of cached tasks over when projects depend on each other ([bc54b19](https://github.com/visulima/vis/commit/bc54b19a555c74519453c1c1c0a48735943e9527))
* **vis:** leave a lockfile the manager may write to Node's check ([1a44909](https://github.com/visulima/vis/commit/1a44909cbafd46154578af2b840f9b7bf5f90c8b))
* **vis:** wait for pending output before the CLI exits ([#358](https://github.com/visulima/vis/issues/358)) ([4678b26](https://github.com/visulima/vis/commit/4678b2625e860f1b6593ce9373275bf3e6c00c8b))

### Performance Improvements

* **task-runner:** move task-graph, file hashing, affected detection, the local cache and the CAS to Rust ([#373](https://github.com/visulima/vis/issues/373)) ([af97c78](https://github.com/visulima/vis/commit/af97c78c4cb448afde48fd0842566c4a893f3470))
* **vis:** check the lockfile natively around `vis install` ([575b9e9](https://github.com/visulima/vis/commit/575b9e943fbe09b76ab2be79be325713278414ff))

### Documentation

* **vis:** describe the outputs a native cached `vis run` restores ([2a0cb11](https://github.com/visulima/vis/commit/2a0cb11de9ffec40a1e6b6dbc889318ec50af84c))
* **vis:** say why a lockfile the manager may write goes to Node ([4e36baa](https://github.com/visulima/vis/commit/4e36baa74df7aff73dc2bcab0736d9807317c960))

### Tests

* **vis:** answer a tasks block like Node, restore modes and four projects ([f970a1e](https://github.com/visulima/vis/commit/f970a1efc86ea92819dc8b3819a3fa8d836f19e4))
* **vis:** capture how the Node run handles task dependencies ([#377](https://github.com/visulima/vis/issues/377)) ([93e814b](https://github.com/visulima/vis/commit/93e814b9b2ae7f9f30c1925fd6138513c8a6eb6b))
* **vis:** capture how the Node run orders, keys and cascades tasks with dependencies ([0845eef](https://github.com/visulima/vis/commit/0845eef86a82e17563a6290623a17cd6dd865ac1))
* **vis:** compare hit tasks by id in the four-project outputs case ([6e79a69](https://github.com/visulima/vis/commit/6e79a69657f93a91fba71be39665942a4f701262))
* **vis:** compare hit tasks by id in the four-project outputs case ([#375](https://github.com/visulima/vis/issues/375)) ([4efcd44](https://github.com/visulima/vis/commit/4efcd44e78f449fa80431457a93217848af6c8b1))
* **vis:** expect the native answer for a cache-less run, a flag and --parallel on every platform ([#387](https://github.com/visulima/vis/issues/387)) ([b947215](https://github.com/visulima/vis/commit/b9472158b85312bbcf32a9cdd5236d83fa5a3594))
* **vis:** expect the project-edge reason for a cached-outputs run that misses ([#383](https://github.com/visulima/vis/issues/383)) ([3fd2346](https://github.com/visulima/vis/commit/3fd2346c6d22a9d1c3d1c26cb77ce5f2ee9a1dd5))
* **vis:** harden the dependsOn capture suite against review findings ([2ffee42](https://github.com/visulima/vis/commit/2ffee42b4a19b85379e48dbb278d55732dd82362))
* **vis:** hold the native `vis run` to Node for hits that restore outputs ([ecd77ce](https://github.com/visulima/vis/commit/ecd77ce81bcbbbade633aef178d65a1d62610a94))
* **vis:** make the native run parity suites hold on Linux ([7a149bf](https://github.com/visulima/vis/commit/7a149bfa5d8f94000d3e8499b732a98246c9f506))
* **vis:** pin literal brace and token names in outputs, assert hand-over reasons in CI ([0b795b8](https://github.com/visulima/vis/commit/0b795b8ba43d87c213c73687fdddfe287eead8e7))
* **vis:** record what `vis run` does with declared task outputs ([d6e7588](https://github.com/visulima/vis/commit/d6e7588eb0fd3f094e53778c07e1f875d4a24c9b))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.7

## @visulima/vis [8.0.0-next.12](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.11...@visulima/vis@8.0.0-next.12) (2026-12-05)

### Features

* **vis:** render a task that ran, and its failure, in the native run answer ([717c6c6](https://github.com/visulima/vis/commit/717c6c6198a970b849e2f51d279fde4d65e6d01a))
* **vis:** route a run that may miss to the native binary and pass signals on ([85267df](https://github.com/visulima/vis/commit/85267df5ed036bcc997b2566b0db0a2f7e51fbdd))
* **vis:** run a task that misses the cache in the native `vis run` ([5e4ad6e](https://github.com/visulima/vis/commit/5e4ad6eb44957589204f7f826a890dcf290bf878))

### Bug Fixes

* **vis:** follow the Node run's signal windows in a native miss run ([fbec92b](https://github.com/visulima/vis/commit/fbec92baf7f93928364dad6ddcc1364198d17732))
* **vis:** keep waiting for a started binary when the launcher sees an error ([76dd159](https://github.com/visulima/vis/commit/76dd1595594726e836a97b45f51ace41d0aaf44d))
* **vis:** leave a run with a NODE_OPTIONS preload to Node ([625da1d](https://github.com/visulima/vis/commit/625da1dd08c335edb50293631479eeea48a7d4f2))
* **vis:** leave the version probes out of a native miss run's duration ([0372f55](https://github.com/visulima/vis/commit/0372f559a989ff1297dd89a81cfe3fe9fdad0784))
* **vis:** let a signal sent to the process group reach a native run once ([70b04a1](https://github.com/visulima/vis/commit/70b04a1f4f85926de374a6e69a91af5b17815451))
* **vis:** make and check the workspace's service registry in a native run ([b8ae62b](https://github.com/visulima/vis/commit/b8ae62b7a528ff2a435ede5aa7214c60f68d09de))
* **vis:** print a failed cache or summary write as the Node run prints it ([c839613](https://github.com/visulima/vis/commit/c8396132cfdf70e57f8d89cb78a362e9ddfdd3a9))
* **vis:** satisfy the toml lint and start a limited program through a helper script ([933f39c](https://github.com/visulima/vis/commit/933f39c38c9f02df28a091959ce5b4fa84f920bb))
* **vis:** stop a task that a signal reached while it was being started ([e601741](https://github.com/visulima/vis/commit/e601741727e0c4d32d3b57b95afe826fd6b094a3))

### Performance Improvements

* **vis:** start a pinned manager through corepack in the binary for install and add ([a65ac53](https://github.com/visulima/vis/commit/a65ac5303e63b2f05637cd1e37d7148f7075d230))

### Documentation

* **vis:** name both one-task flags and show the error frame Node prints ([91fd5fe](https://github.com/visulima/vis/commit/91fd5fe1b83fdeb77a59a0a0a2189e382ff10f68))

### Tests

* **vis:** a piped run outside CI reaches the binary in the routing fixture ([076c776](https://github.com/visulima/vis/commit/076c776653dda3c5ebf625444c506cd478c4bc53))
* **vis:** compare a native miss outside CI with the Node CLI ([5b7681b](https://github.com/visulima/vis/commit/5b7681b6b386dffd3b4e6fb8a198692846eaef11))
* **vis:** compare a native run of one task that misses with the Node CLI ([82333d3](https://github.com/visulima/vis/commit/82333d3fcc04b3405c9f155201eb3349c27e82fb))
* **vis:** cover a pinned add with the marshall check and a pin with workspaces and no lockfile ([9cca8c2](https://github.com/visulima/vis/commit/9cca8c20252258e51d0068c91063d990d450f615))
* **vis:** fail the miss parity suite in CI where npm's script-shell cannot be read ([b747293](https://github.com/visulima/vis/commit/b747293525261dea08fdd8a47134d51d2527aa53))
* **vis:** give the run parity cleanup hook a longer timeout ([762f2dc](https://github.com/visulima/vis/commit/762f2dcc992774356c2c57c98ec81630da5e8a11))
* **vis:** move only Node's CA warning out of the stderr order ([fbeb940](https://github.com/visulima/vis/commit/fbeb940de51d537a0460a7e640a88181541630c4))
* **vis:** read both sides of the miss parity suite through files ([d1faf81](https://github.com/visulima/vis/commit/d1faf81d202adfb2831cd76fd324bb4ca3e28960))
* **vis:** remove two order races from the native parity tests ([4c8f63a](https://github.com/visulima/vis/commit/4c8f63ab00ce03ed76769d1b8f45381777e0b56e))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.6

## @visulima/vis [8.0.0-next.11](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.10...@visulima/vis@8.0.0-next.11) (2026-12-05)

### ⚠ BREAKING CHANGES

* **vis:** `vis add`, `vis update` (catalog mode), `vis security verify-lockfile`
and `vis audit` now refuse, hold back or flag versions published less than 24 hours ago for
projects that never configured these settings. To opt out, set
`security: { policies: { firstSeen: { minutes: 0 }, publisherChange: { mode: "off" } } }`
in `vis.config.ts`. For one run use `MARSHALL_DISABLE_MIN_RELEASE_AGE=1`;
for one package use `security.policies.firstSeen.exclude`. `vis add` also
runs a provenance check, which `security.marshalls.provenance.enabled: false`
turns off.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

### Features

* **vis:** add `vis add --save-types` to save the [@types](https://github.com/types) package of untyped additions ([da0e586](https://github.com/visulima/vis/commit/da0e586896a4154f8e37b8570a2cab9554b585ce))
* **vis:** append every hand-over to a decline log when VIS_DECLINE_LOG is set ([727f60f](https://github.com/visulima/vis/commit/727f60fd0c1d94fbd6e7f628cea1f51af91024b7))
* **vis:** check the lockfile against the release-age and trust policies in `vis install` ([f8a7cb6](https://github.com/visulima/vis/commit/f8a7cb6f2d85df58ee8b81969c137792c594cc12))
* **vis:** check workspace import boundaries from the CLI ([b72e852](https://github.com/visulima/vis/commit/b72e852a22e130de8cb28455ca9d05d776d353a7))
* **vis:** count the hand-overs to Node that the parity suites hit ([aa3847a](https://github.com/visulima/vis/commit/aa3847a8463abe8307cfaf6eb39afe347d369165))
* **vis:** enforce a 24 h release-age cooldown and the no-downgrade trust policy by default ([d4d8141](https://github.com/visulima/vis/commit/d4d81411975675e0957564ba8eadb587e402a383))
* **vis:** print the dry-run plan of vis run as JSON ([3cfd1c0](https://github.com/visulima/vis/commit/3cfd1c0e9521ce70e0c558f657c546a042f1ce5b))

### Bug Fixes

* **security:** key the packument cache by registry, pin the launcher identity and benchmark the native check path ([#346](https://github.com/visulima/vis/issues/346)) ([c444340](https://github.com/visulima/vis/commit/c4443405e7294e416b1731ac6bd045238fd2b1b7))
* **task-runner:** keep match-all and shell variables out of the tracked env fingerprint ([5d944f3](https://github.com/visulima/vis/commit/5d944f3f101d8b12b59a40406b2947349890a2da))
* **task-runner:** track a shell variable named exactly through getEnvs ([4dd1ea7](https://github.com/visulima/vis/commit/4dd1ea75a806158c91d36d9e8d94d834b612ace9))
* **vis:** apply the default author thresholds in the marshall pipeline ([6a2da11](https://github.com/visulima/vis/commit/6a2da1113edd40839f9730ce21b28fc893e719f9))
* **vis:** check the release age of the version the manager picks and honour its exclusions ([e1e4f45](https://github.com/visulima/vis/commit/e1e4f4508904f928d155a54f230b869b5b17f697))
* **vis:** chunk staged file lists under the cmd.exe command line limit ([be5fc68](https://github.com/visulima/vis/commit/be5fc681857d033ca503d2813dcf98cf0d5d9281))
* **vis:** do not let event-loop timing decide the typeless-config warning ([9c6b643](https://github.com/visulima/vis/commit/9c6b643285b6143d5c857dfaf9528de9832635d8))
* **vis:** keep the decline census variable out of the compared child environments ([9df03b0](https://github.com/visulima/vis/commit/9df03b01e232f0a0867306923f13fa26dbaafa98))
* **vis:** keep the dry-run plan free of side effects and in step with the runner ([df5415e](https://github.com/visulima/vis/commit/df5415e3174f418ae2cb54ae78d7359e18eac0bb))
* **vis:** keep the lockfile check and always-task reporting on a dry run ([173eb98](https://github.com/visulima/vis/commit/173eb98c6f0154479823de81f2adc3ad1d04c51a))
* **vis:** keep the registry token out of the Node setup step ([c1d6d00](https://github.com/visulima/vis/commit/c1d6d00df0106b6b656446cdd5cb7d92129fd69d))
* **vis:** label a decline-log line with a command word, never an option value ([932dc58](https://github.com/visulima/vis/commit/932dc58ec53fca86bd97d41ec835b1c632034b71))
* **vis:** list the release subcommands when help is registered lazily ([26f616f](https://github.com/visulima/vis/commit/26f616f27b7ecbe154ac5fd03f782bd5ff6c4e40))
* **vis:** make import boundary checks match how packages are imported ([7a2ac6d](https://github.com/visulima/vis/commit/7a2ac6d85042892dd77426584ec40f3dd3028dc6))
* **vis:** make the native local-bin exec safe for FIFOs, non-UTF-8 environments and negated option words ([5f5fa6d](https://github.com/visulima/vis/commit/5f5fa6de7a81c761db0169f318c3ac904051baf5))
* **vis:** print no tip when stderr is not a terminal ([#352](https://github.com/visulima/vis/issues/352)) ([097d4d4](https://github.com/visulima/vis/commit/097d4d4c1a9bd644b657c07c16205f40b645e546))
* **vis:** read package.json as JSON in the setup action and handle unpinned pnpm projects ([16cb25f](https://github.com/visulima/vis/commit/16cb25f5a4ef2cf6381feb540fd81473f7b952a5))
* **vis:** read the reason module of process.rs the same on a CRLF checkout ([071abb7](https://github.com/visulima/vis/commit/071abb72e9f9df03f459696e1456a75ffb7a0955))
* **vis:** tighten the `--save-types` checks for typed packages and registry lookups ([cb17c24](https://github.com/visulima/vis/commit/cb17c24c63168c48b7e1fb2003c777bbb63e558c))

### Performance Improvements

* **vis:** answer a cached `run` in CI when the vis.config cannot change it ([#351](https://github.com/visulima/vis/issues/351)) ([d8a78ee](https://github.com/visulima/vis/commit/d8a78eec8cb10e9bd984734bec39958a427621fc))
* **vis:** answer a piped cached `run` outside CI in a project with a config ([#353](https://github.com/visulima/vis/issues/353)) ([2071572](https://github.com/visulima/vis/commit/20715724c500ff38b3d8b54bea407f48bef6b0f6))
* **vis:** import a command's dependencies only when it runs ([82dc313](https://github.com/visulima/vis/commit/82dc31305423b5f85ff42d3a59535978b61e263b))
* **vis:** load the help renderer only when help is shown ([57989fc](https://github.com/visulima/vis/commit/57989fce72eed53909b00e61bbb051a3bf175e4b))
* **vis:** run a local node_modules/.bin command from the native exec ([85f8815](https://github.com/visulima/vis/commit/85f8815a44f3b3b609348ae1473802548ea0dccc))
* **vis:** skip the heap-tuning re-exec for `run` when the default heap limit is already large ([02f0525](https://github.com/visulima/vis/commit/02f0525f1c49ced93e3e18300655cbabde520c85))

### Documentation

* **vis:** add dashboard, import, split and x command pages ([11e846e](https://github.com/visulima/vis/commit/11e846e28e4eafcdbe22d5542a613ef86148ff4a))
* **vis:** add the --save-types flag to the generated command reference ([1697e74](https://github.com/visulima/vis/commit/1697e7422de7e6b7a47cf025eb9aa40f386c32ac))
* **vis:** document the setup action for GitHub Actions ([a8a0fff](https://github.com/visulima/vis/commit/a8a0fff03b77784f286afb6c55ace5cbee020724))
* **vis:** generate a command reference page from the command manifest ([21a564f](https://github.com/visulima/vis/commit/21a564f0a01dcf9ed972508442ad007e53175e74))
* **vis:** regenerate the command reference for the add option description ([d2d1c9d](https://github.com/visulima/vis/commit/d2d1c9da218fe8d15bd2360b6dea6c2d2ff6b71d))
* **vis:** state the Node-only and output-path limits, and list the file runner's own options ([c05d92e](https://github.com/visulima/vis/commit/c05d92e99bdf2bb90f3f87abedba9814ae644edc))

### Code Refactoring

* **vis:** inline the single-use setting string in the release-age finding ([e6b7b19](https://github.com/visulima/vis/commit/e6b7b19fd3a29cffdfa649c3d19d04223240a9c8))
* **vis:** inline the single-use Windows limit constant ([8aaa942](https://github.com/visulima/vis/commit/8aaa942d9b5d37d2587157b06127f2ac0cfce749))
* **vis:** keep the command reference generator internals private ([e7157b1](https://github.com/visulima/vis/commit/e7157b167fd9a75aaa0e5160a2d13c6565d566e9))
* **vis:** share the dry-run JSON writer ([36de916](https://github.com/visulima/vis/commit/36de91691bb85b27c0097a3066b8d7afce14bc8e))

### Tests

* **vis:** guard the startup module count and that lazy commands resolve ([fc940a0](https://github.com/visulima/vis/commit/fc940a0b29c13eb50a5738d86cbd9d0470377d8e))
* **vis:** leave the decline census variable out of the exec parity comparison ([5dc6a56](https://github.com/visulima/vis/commit/5dc6a568df18e8e7ab1007c7b92b035028498374))
* **vis:** name the census variable away on the binary's side only ([12bfb5d](https://github.com/visulima/vis/commit/12bfb5d5faae4bdc8c5b0d4387fbdfcfd79a1a28))
* **vis:** record that a local bin goes to Node on Windows in the routing fixture ([d9807ec](https://github.com/visulima/vis/commit/d9807ecd77857f85183e6d9f8229a0aec136147c))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.5

## @visulima/vis [8.0.0-next.10](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.9...@visulima/vis@8.0.0-next.10) (2026-11-30)

### Features

* **vis:** answer `migrate lint-staged` natively ([16a6892](https://github.com/visulima/vis/commit/16a6892d8b6c872b02319ec605bd27b3859987eb))
* **vis:** answer `migrate nano-staged` natively ([39312c9](https://github.com/visulima/vis/commit/39312c900519f99405f3cc9dded0de916cc52528))
* **vis:** answer `migrate turborepo` natively ([49f714b](https://github.com/visulima/vis/commit/49f714b8496b6d00479fbf561d6e1a7e475b891c))
* **vis:** name the reason when a run needs Node and none is available ([f6ea625](https://github.com/visulima/vis/commit/f6ea62540e0b980f7281a7726b7251001be6de9f))

### Bug Fixes

* **vis:** allow the unix-only turbo helpers to be unused on Windows ([4631392](https://github.com/visulima/vis/commit/4631392cba6fced889a9cfa9eb0b3d8a683b2a1c))
* **vis:** hand over two hook directories that share an inode, not only a canonical path ([37e29bf](https://github.com/visulima/vis/commit/37e29bfb69559020a37a8567ff76780122d8f570))
* **vis:** label the hand-overs of `x` as user JavaScript ([b933435](https://github.com/visulima/vis/commit/b93343520396a0d1b201a9d8100b9bb7cee80847))
* **vis:** name the config when a literal config sends `pm` to Node ([01f072d](https://github.com/visulima/vis/commit/01f072de85335ce672c5beb9c0a5373bb36d3f62))
* **vis:** route `outdated` to `check`, its manifest alias ([2e34b8c](https://github.com/visulima/vis/commit/2e34b8c39b6c33db49c488696e23b58ac96d9e83))
* **vis:** search the native audit dependency paths without queueing every partial path ([#329](https://github.com/visulima/vis/issues/329)) ([38db002](https://github.com/visulima/vis/commit/38db002471f5e637abd0576e89f8d785e2028739))
* **vis:** tell a config Node evaluates from an unsupported `staged` shape ([bfb4f7d](https://github.com/visulima/vis/commit/bfb4f7ddf5aed4aa8463d280261f92b49c873d28))
* **vis:** tell a literal config from one Node evaluates when handing over ([513e056](https://github.com/visulima/vis/commit/513e0562b3c1a50ce725428fb3de90ec5b490a63))

### Documentation

* **vis:** describe `outdated` as the alias of `check` ([542ac82](https://github.com/visulima/vis/commit/542ac825599b55c630d2f5f92039fdb874abbc2b))

### Styles

* **vis:** format the hook identity check ([754aa63](https://github.com/visulima/vis/commit/754aa631f89e751a94da9f38db58f9ad3efe15a9))
* **vis:** rustfmt the hand-over kind tests ([f3613f5](https://github.com/visulima/vis/commit/f3613f56373c70e25c4eb4471139cf452d86b7c4))
* **vis:** satisfy eslint on the staged parity suite and fixture ([340ed45](https://github.com/visulima/vis/commit/340ed45b9024cf232baa99d2384216b51db3856c))

### Miscellaneous Chores

* **vis:** leave the generated staged corpus out of eslint ([b5d3837](https://github.com/visulima/vis/commit/b5d38374b2b8f964c9efe0ed2a8cc14381264d0b))

### Code Refactoring

* **vis:** name the kind of every hand-over to Node ([855598e](https://github.com/visulima/vis/commit/855598e3bf51e675d108409f8e5b8d2a7a86367e))
* **vis:** tell the kind of a hand-over from its reason ([76012a7](https://github.com/visulima/vis/commit/76012a735e1bce0dc735eca66d51c9333e7a5a04))

### Tests

* **vis:** fail when a module hands over to Node without a kind ([0a7c1a8](https://github.com/visulima/vis/commit/0a7c1a85df1ff8c4caa3b451e95a8a2d433fe00b))
* **vis:** have the native parity suites ask for the silent decline ([ab62206](https://github.com/visulima/vis/commit/ab622068d13f7d5772189a67b7502b044e9f5b1e))
* **vis:** normalise the staged-write name in the parity harness output ([b3811fb](https://github.com/visulima/vis/commit/b3811fb54f4cdf29cff8e4a0110d38965f5b7ff8))
* **vis:** pin each hook runner of the staged migrations on a line of its own ([81e9a10](https://github.com/visulima/vis/commit/81e9a1026b6f57e6202d46271217564cc03e523b))
* **vis:** pin the non-JSON rc check and the config file order of the staged migrations ([1cc0b52](https://github.com/visulima/vis/commit/1cc0b5253d92af51b1f81202b63d805d8e98dd63))

## @visulima/vis [8.0.0-next.9](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.8...@visulima/vis@8.0.0-next.9) (2026-11-29)

### Features

* **vis:** add the default changelog formatter in Rust, not routed ([#312](https://github.com/visulima/vis/issues/312)) ([ac8ad9b](https://github.com/visulima/vis/commit/ac8ad9bd1fd1fede8edb9032484bdf40d2395cc4))
* **vis:** answer `audit` scans whose OSV records carry a severity natively ([#315](https://github.com/visulima/vis/issues/315)) ([768df6d](https://github.com/visulima/vis/commit/768df6d325c732ea92e97f4eebd3846ba8a44206))
* **vis:** answer `migrate gitleaks` natively ([#323](https://github.com/visulima/vis/issues/323)) ([2059583](https://github.com/visulima/vis/commit/2059583a99b8f09c870bb5440eae61202aa64284))
* **vis:** answer `release changelog` natively ([e72eee6](https://github.com/visulima/vis/commit/e72eee6a16ab66516e772daa05dca981da7a04e0))
* **vis:** answer `release next-version` natively ([#314](https://github.com/visulima/vis/issues/314)) ([04aae4f](https://github.com/visulima/vis/commit/04aae4fe4c93a8623edaa01a525e72bc486deda8)), closes [#316](https://github.com/visulima/vis/issues/316) [#319](https://github.com/visulima/vis/issues/319)
* **vis:** answer `security verify-lockfile` against the registry and `keys-refresh` as text natively ([#317](https://github.com/visulima/vis/issues/317)) ([16b6413](https://github.com/visulima/vis/commit/16b641360be2f69116776d12f419d4b011aea0a1))
* **vis:** answer `update --rollback` natively without a backup ([9c6c889](https://github.com/visulima/vis/commit/9c6c889a71f47cd9b636b5eb02a19ed0d31395d2))
* **vis:** answer `update <pkg> --dry-run --no-catalog` natively ([#311](https://github.com/visulima/vis/issues/311)) ([04531c4](https://github.com/visulima/vis/commit/04531c4c85d3ef9ca0325011888acb093b04ec04))
* **vis:** answer a blanket `update --dry-run` natively without ecosystems ([c443852](https://github.com/visulima/vis/commit/c443852d45cb523982c075943ea4dfa254b52434))
* **vis:** answer a blanket `update --latest` without a terminal natively ([648c9cf](https://github.com/visulima/vis/commit/648c9cfcf2ce8ab411874b6dfeea671cca6fc977))
* **vis:** take more options in the native `update <pkg> --dry-run` ([c50d86d](https://github.com/visulima/vis/commit/c50d86db1874629c648a46876b2ed598d8cea309))

### Bug Fixes

* **vis:** follow the shared collation rule in SARIF and `TERM=linux` in the native run output ([#320](https://github.com/visulima/vis/issues/320)) ([0cbafd4](https://github.com/visulima/vis/commit/0cbafd4fa1b71c98e51c8f77b69a3ba47362b7ec))
* **vis:** leave audit records without an id out and search dependency paths without queueing every partial path ([23d86a7](https://github.com/visulima/vis/commit/23d86a7bd01c1ae29a07e87c87f42fb94aa70e90))

### Code Refactoring

* **vis:** trim the comments of the dependency path search ([1c35177](https://github.com/visulima/vis/commit/1c35177814588c7cbc9f7fd0f4d62b55ae1f7374))

### Tests

* **vis:** give each optimize config test its own temp directory ([#318](https://github.com/visulima/vis/issues/318)) ([1dcf1ca](https://github.com/visulima/vis/commit/1dcf1cac827ced988d2b620da5e7184bdff6f7aa))

### Continuous Integration

* **vis:** let the install smoke registry take a publish above 10 MB ([424a095](https://github.com/visulima/vis/commit/424a095a6d4507fed82b7dfb79be0c53804153c9))

## @visulima/vis [8.0.0-next.8](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.7...@visulima/vis@8.0.0-next.8) (2026-11-28)

### Features

* **vis:** add the release plan engine in Rust, not routed ([f8854f5](https://github.com/visulima/vis/commit/f8854f519427ed91805fc42a4cb6a4e12247082f))

### Miscellaneous Chores

* **vis:** leave the generated release plan corpus out of eslint ([e7eae2b](https://github.com/visulima/vis/commit/e7eae2b57c4ab6427f7516241c9c3ec5ff6ea798))

### Tests

* **vis:** read the file name of a change file without assuming a slash ([b092e82](https://github.com/visulima/vis/commit/b092e82050d219d239b5c763b6e75726b964c972))

## @visulima/vis [8.0.0-next.7](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.6...@visulima/vis@8.0.0-next.7) (2026-11-28)

### Performance Improvements

* **vis:** skip the heap-tuning re-exec for read-only release commands ([872cf3e](https://github.com/visulima/vis/commit/872cf3eb679f6c10313b4aa1a36f785d1cd77f90))

## @visulima/vis [8.0.0-next.6](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.5...@visulima/vis@8.0.0-next.6) (2026-11-28)

### Features

* **vis:** answer `migrate verify` natively ([cdde91d](https://github.com/visulima/vis/commit/cdde91d44c0fd73883f33cf346c42f34bd5944c1))
* **vis:** answer `vis audit --format csaf` natively for an empty report ([84c0ee2](https://github.com/visulima/vis/commit/84c0ee20391333e7bd75a7406297071fc4e73945))
* **vis:** answer `vis audit --format gitlab` natively for an empty report ([a9bd354](https://github.com/visulima/vis/commit/a9bd3549d1af4370a9b4d8555d444b363cfa9be3))
* **vis:** answer `vis audit --format json` natively when OSV lists only ids ([f2a1c61](https://github.com/visulima/vis/commit/f2a1c61ad1f5a7c7b0a57a8081d7e8fe26e98a48))
* **vis:** answer `vis audit --format junit` natively for an empty report ([f9453e7](https://github.com/visulima/vis/commit/f9453e782d9844acbc3cadf2866cb0a4da8cb845))
* **vis:** answer `vis audit --format sarif` natively for an empty report ([c79a1fc](https://github.com/visulima/vis/commit/c79a1fc47ac90530a06469b7791777ba0d0876c9))
* **vis:** answer `vis check` natively for a workspace of plain version ranges ([3a810ce](https://github.com/visulima/vis/commit/3a810ce0f236d22c65e3b84d9f0e241857ea3c14))
* **vis:** answer `vis init` natively for the flags that ask nothing ([707d3ba](https://github.com/visulima/vis/commit/707d3bae18b46d0ecb3e5aac91b897d94c24f874))
* **vis:** answer `vis optimize` natively for a workspace with a literal vis.config ([345d62d](https://github.com/visulima/vis/commit/345d62d0394c38d285856befa945ac27a49bfbdb))
* **vis:** answer `vis optimize` natively for npm and yarn workspaces ([c02292a](https://github.com/visulima/vis/commit/c02292af304374eba5acf75722e1f0a9a46d87fc))
* **vis:** answer `vis optimize` natively from a directory below the workspace root ([bf660c8](https://github.com/visulima/vis/commit/bf660c8388f68d0371fa06926fabf1e30f26290c))
* **vis:** answer `vis sbom --format xml` natively ([9e0edb2](https://github.com/visulima/vis/commit/9e0edb24be399ca37ee9502ef320a4425a35385e))
* **vis:** answer `vis sbom` natively beside a lock file of a gated ecosystem ([c5bf07a](https://github.com/visulima/vis/commit/c5bf07a63d6088173e74828853f49583a6a005e8))
* **vis:** answer `vis sbom` natively for a workspace with a literal `vis.config` ([bb56b2f](https://github.com/visulima/vis/commit/bb56b2f3a0d694c445258758c17ee9603e627632))
* **vis:** answer `vis staged` natively for a git range and for a quiet run ([a78b746](https://github.com/visulima/vis/commit/a78b746ed34d7ed9cbcc71421fd4c6d1c6d5d1e8))

### Bug Fixes

* **vis:** hand `vis optimize` configs Node cannot load as ES modules to Node ([96746e0](https://github.com/visulima/vis/commit/96746e071e05453afb55854e20e7ae724bc722be))
* **vis:** hand a `vis optimize` script config to a Node that has no module.registerHooks ([5007f6c](https://github.com/visulima/vis/commit/5007f6c31abb39c126bea0f57f187784b323c97e))
* **vis:** keep the mode of a git hook that migrate rewrites ([192a0e7](https://github.com/visulima/vis/commit/192a0e7fb2eeaa917b9a28ae20a0a1766c847692))

### Performance Improvements

* **vis:** list a pnpm workspace from its files in read-only release commands ([22f5980](https://github.com/visulima/vis/commit/22f5980e71f816c2ab2d01ee805c3322115bb992))
* **vis:** skip the package manager's version gate for read-only release commands ([fc44cbc](https://github.com/visulima/vis/commit/fc44cbcf49180f1f3547179e83fb867f3d9c3c96))

### Styles

* **vis:** run cargo fmt over the optimize shapes ([c9b04ae](https://github.com/visulima/vis/commit/c9b04aefea50ef373f5a7c727ac2dad0501bdca5))
* **vis:** satisfy the lint rules in the optimize parity test ([4bfaa58](https://github.com/visulima/vis/commit/4bfaa58eaa9c82acb5502fd9b514bedb0d784e5e))
* **vis:** satisfy the lint rules in the sbom parity test ([d60c8cf](https://github.com/visulima/vis/commit/d60c8cf4e03aa948004f25bbecff21516969da08))
* **vis:** wrap the audit test case that cargo fmt reflowed ([9682057](https://github.com/visulima/vis/commit/9682057cd5c62d45ef8ccf00651cc578eeab1276))

### Code Refactoring

* **vis:** drop a single-use alias in the sbom context ([77d935e](https://github.com/visulima/vis/commit/77d935e913b2f8e7202c0861bc344be46c91bd21))
* **vis:** drop the audit scan that only the tests called ([f21f647](https://github.com/visulima/vis/commit/f21f64782fbec774819b3e90253e3dc1c784993c))

### Tests

* **vis:** cover `vis sbom` configuration beside the XML format and in the routing fixture ([a9eee0d](https://github.com/visulima/vis/commit/a9eee0d5d560b9253f120d26541854a09a0a72e1))
* **vis:** make the staged parity case with side-by-side patterns deterministic ([8ad1534](https://github.com/visulima/vis/commit/8ad15340292a8bfa807b4755c44d0d390dd004f6))
* **vis:** make the staged parity case with side-by-side patterns deterministic ([838921f](https://github.com/visulima/vis/commit/838921fe7ae1895f8a26e8bfe0eb71d6ec631f18))
* **vis:** make the staged parity case with side-by-side patterns deterministic ([70a1913](https://github.com/visulima/vis/commit/70a1913e5750092837f3a25f28994770a7e59ecb))
* **vis:** make the staged parity case with side-by-side patterns deterministic ([18deeca](https://github.com/visulima/vis/commit/18deeca71ad05d7498f945a92ae25a1c242b4120))
* **vis:** make the staged parity case with side-by-side patterns deterministic ([114ea94](https://github.com/visulima/vis/commit/114ea94d8d5497ea63b97179d72216eb19ff2bd2))

## @visulima/vis [8.0.0-next.5](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.4...@visulima/vis@8.0.0-next.5) (2026-11-28)

### Features

* **vis:** answer `graph` natively for a workspace with a literal vis.config ([ee6e477](https://github.com/visulima/vis/commit/ee6e477c830d0b0786049ed2a530411606aa191f))
* **vis:** answer `status` natively for a workspace with a literal vis.config ([144e11b](https://github.com/visulima/vis/commit/144e11b8c23548f24b66b1ee5ca24d68bfd2b310))
* **vis:** answer a cached `vis run` whose directories are not in byte order ([44a935f](https://github.com/visulima/vis/commit/44a935fc1a8566434d9c9e90c215957dc92d70cc))
* **vis:** answer a fully cached `vis run` natively on Windows ([c15ba88](https://github.com/visulima/vis/commit/c15ba88309630547ab87fd032700ba1f3098a50f))

### Bug Fixes

* **vis:** list projects in the order Node finds them on Windows ([a746f89](https://github.com/visulima/vis/commit/a746f899f3c775dd8f8b3812514ef91af2153d64))
* **vis:** read the Windows user locale where Node's collation comes from ([cd25db5](https://github.com/visulima/vis/commit/cd25db5de2e84fa3e101b994de64f8f47876a100))

### Documentation

* **vis:** say how a projectIgnore entry reaches the gitignore matcher ([a419944](https://github.com/visulima/vis/commit/a419944e04f63ed5852a7b6b8d69b8af4c8c8e4b))

### Styles

* **vis:** break the windows-sys feature list over lines ([39da400](https://github.com/visulima/vis/commit/39da400e3b3887d2954c01b7565ddfb9fe617a65))

### Tests

* **vis:** make the locale check prove the hook hand-over and the all-hit Node run ([339158d](https://github.com/visulima/vis/commit/339158d038f0a55140f2175cfb87d541365e0c05))
* **vis:** show the locale check's cache check in its output ([a5cb31a](https://github.com/visulima/vis/commit/a5cb31ad8876e2f9e37b923fa6b469e049b4764b))

## @visulima/vis [8.0.0-next.4](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.3...@visulima/vis@8.0.0-next.4) (2026-11-27)

### Features

* **audit:** hand the native fast path to Node when a package bundles or vendors ([d45ea1a](https://github.com/visulima/vis/commit/d45ea1a4305b06c1db7b92e2c5f6cdbf913cedd6))
* **audit:** report vendored packages with no version as not scanned ([2432588](https://github.com/visulima/vis/commit/24325886b151094f3f8415aae3aa6e7fae30ce6f))
* **audit:** scan the dependencies a package ships bundled inside itself ([72bb265](https://github.com/visulima/vis/commit/72bb265751bcb01677baf594ce78612f06c9c10d))
* **task-runner:** build the configured task graph natively, or refuse it ([ccad361](https://github.com/visulima/vis/commit/ccad36160f8767929793817e815617b0cecab6d7))
* **vis:** answer a passing `security verify-lockfile --offline` natively ([16a0827](https://github.com/visulima/vis/commit/16a08275ed2dfbf96ca44916f94a1d268b02e3bd))
* **vis:** answer task-why natively for a workspace with a literal tasks config ([def6601](https://github.com/visulima/vis/commit/def6601efb2e81ca0ec032a86ab5153e2d0cb805))
* **vis:** answer the read-only runs of `security tripwire` natively ([5699284](https://github.com/visulima/vis/commit/5699284eb7541f2c096590ae6684cf31a18900ed))
* **vis:** install git hooks natively ([657e8e9](https://github.com/visulima/vis/commit/657e8e9671ca8c3f8c6bc389054a574e443d82e3))
* **vis:** uninstall git hooks natively ([06bd9c5](https://github.com/visulima/vis/commit/06bd9c5e504bfa375f4c4d232eac9dc4d8675b44))

### Bug Fixes

* **audit:** decide the native hand-over by parsing the manifest ([a42721c](https://github.com/visulima/vis/commit/a42721c9bed60c72d62f0aa7ff77d752f70344d7))
* **audit:** read every package a bundling host ships, and say where a copy lives ([1c130fc](https://github.com/visulima/vis/commit/1c130fc56731511b9c5f8783fd1925449cd589a9))

### Documentation

* **audit:** describe the whole-tree read, the table lines and the policy ([5a48ade](https://github.com/visulima/vis/commit/5a48ade328c4129b940fe2efd3401c78fb83aa12))
* **audit:** document bundled dependencies and the not-scanned report ([f4d792c](https://github.com/visulima/vis/commit/f4d792c984fc67765115255e9b6f1210f55e3c16))

### Code Refactoring

* **audit:** share the scope-directory walk between bundled and vendored reads ([e4bcb31](https://github.com/visulima/vis/commit/e4bcb31b7830b747fd8f4c4889df2a661eb8140e))
* **vis:** drop the Windows colour fallback that the detection now answers itself ([aa7f6f3](https://github.com/visulima/vis/commit/aa7f6f35c4aed349fd06fd68948ce8e43df0c652))
* **vis:** hand `security tripwire` back to Node ([597ef8c](https://github.com/visulima/vis/commit/597ef8ce459aed91490381369ea91f3c86a0f277))
* **vis:** run `attest verify` in Node in every shape ([1f966b2](https://github.com/visulima/vis/commit/1f966b282b1bc1a73f1b2b63ee03b2eaa6a10edf))

### Tests

* **vis:** ignore the padding moved by the duration in the audit parity masks ([b380c6f](https://github.com/visulima/vis/commit/b380c6f0e8b21561a446ad5a7cffa5afba4d970e))
* **vis:** ignore the padding moved by the duration in the audit parity masks ([b057f39](https://github.com/visulima/vis/commit/b057f39caa5d0447a5d822e188a51f54f128e38f))
* **vis:** ignore the spinner frames in the audit parity masks ([b912f77](https://github.com/visulima/vis/commit/b912f77499ede4c3e98c9cfe0318f865268a32a8))
* **vis:** ignore the spinner frames in the audit parity masks ([c65e790](https://github.com/visulima/vis/commit/c65e790229af07990bb762c2d1d1d79bc5fbd1fd))
* **vis:** ignore the spinner frames in the audit parity masks ([8481801](https://github.com/visulima/vis/commit/848180146b2f26861e41345a71e15eda7ccaec1d))
* **vis:** share the Node fallback environment of the hook parity suites ([122a1cb](https://github.com/visulima/vis/commit/122a1cb8d9e356734b5c47af8ba52b45bc4dad68))
* **vis:** stub the package manager in the new parity suites, document the native paths ([0e34fdf](https://github.com/visulima/vis/commit/0e34fdfdfb7adbcc24a0fa19fcd2ad8999060c3f))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.4

## @visulima/vis [8.0.0-next.3](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.2...@visulima/vis@8.0.0-next.3) (2026-11-27)

### Features

* **task-runner:** compute run keys natively on Windows ([efee6f2](https://github.com/visulima/vis/commit/efee6f2fca46239262e5a3ce52cd408e2f14cf6b))
* **vis:** answer deps, task-why and hook list natively on Windows ([4b10311](https://github.com/visulima/vis/commit/4b10311b2d04735066879222af89d79d8ce75fb9))
* **vis:** answer list, graph and status natively on Windows ([023afb8](https://github.com/visulima/vis/commit/023afb83bf79bee1f2d51b4dcbe6f0fef2a444b9))
* **vis:** print help natively on Windows ([ffe5713](https://github.com/visulima/vis/commit/ffe5713794280e41000648acffe930727f3be7a4))
* **vis:** read a workspace's projects natively on a Windows drive path ([25bf61b](https://github.com/visulima/vis/commit/25bf61b52fb569bd1399cd6788220e7d0f57a8ce))

### Styles

* **vis:** format the Windows root test with rustfmt ([3feddb1](https://github.com/visulima/vis/commit/3feddb10ad80e46174ceaab96b7e3d6f5c315f58))

### Tests

* **vis:** build the vis-cli tests without warnings on Windows ([93d9933](https://github.com/visulima/vis/commit/93d9933e5e41ce4dd4260f6218d1ad85ec4ed6f9))
* **vis:** run the workspace, graph, targets and optimize tests on Windows ([79e8adb](https://github.com/visulima/vis/commit/79e8adb480e06771a8680b8e144e814aa467f10e))
* **vis:** write the Windows root of the routing test as a raw string ([fd0f3b3](https://github.com/visulima/vis/commit/fd0f3b32c23a00bfecb4b0747fa55b9e8d6556a0))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.3

## @visulima/vis [8.0.0-next.2](https://github.com/visulima/vis/compare/@visulima/vis@8.0.0-next.1...@visulima/vis@8.0.0-next.2) (2026-11-27)

### Miscellaneous Chores

* **deps:** point vis and vis-mcp at the released task-runner and vis versions ([a5a5783](https://github.com/visulima/vis/commit/a5a5783824d897f685b141706b394bc8e2915891))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.2

## @visulima/vis [8.0.0-next.1](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.14...@visulima/vis@8.0.0-next.1) (2026-11-27)

### ⚠ BREAKING CHANGES

* **task-runner:** `runConcurrentFallback` is no longer exported from
`@visulima/task-runner`, and `VIS_CONCURRENT_RUNNER=js` no longer selects
another runner.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

### Bug Fixes

* **vis:** hand output-setting runs to Node for the native commands that skipped the check ([593ee9d](https://github.com/visulima/vis/commit/593ee9d27611ae2907c940487add019472e91df4))
* **vis:** join the lines of a native help section with the platform line ending ([c27a9b7](https://github.com/visulima/vis/commit/c27a9b7722f85df9223243e73c38b5e9332f6354))

### Performance Improvements

* **task-runner:** make the native event path as fast as the JS spawner for output and pty runs ([158867f](https://github.com/visulima/vis/commit/158867ff89164f86ab9c6bb31754971abdc0cb08))

### Code Refactoring

* **task-runner:** remove the TypeScript spawner and the VIS_CONCURRENT_RUNNER switch ([4bf89db](https://github.com/visulima/vis/commit/4bf89db679ab6fdf61b0bd76de12f730be530734))
* **vis:** check inference detectors in one place for list, affected, status and script targets ([1f4506a](https://github.com/visulima/vis/commit/1f4506a70c479c173cc7a19409c947253253bb71))
* **vis:** drop the repeated comment on the output-settings guards ([7b10632](https://github.com/visulima/vis/commit/7b106324d19f2656177489b3388f813f7dad10d9))
* **vis:** match workspace .gitignore rules with the shared matcher ([aea3c97](https://github.com/visulima/vis/commit/aea3c977473cc8c0e2d7b5fdb7c82b1b3fe3f9ab))
* **vis:** read and parse each project's package.json once in the native listing ([e4ee3ba](https://github.com/visulima/vis/commit/e4ee3bab0322afcb2949c75546df29d5e1062450))
* **vis:** share one root search between the config lookup, the root gate and the install check ([f4a04d8](https://github.com/visulima/vis/commit/f4a04d8983fd4eb4aa8b1f6e8c714e6c542d068c))

### Tests

* **vis:** cover link and outdated, and keep inherited output settings out of the native parity suites ([3154169](https://github.com/visulima/vis/commit/31541698a5e0fb3c47eb4a62097b0c13d2763e19))
* **vis:** drop the test that restates the line-ending constant ([d00668c](https://github.com/visulima/vis/commit/d00668c678287658ac3f42d1e932448fa1b711f8))
* **vis:** ignore the random tip line when comparing a Node run outside CI ([0d6cbdb](https://github.com/visulima/vis/commit/0d6cbdbdec6640616f686c67325dceb39d5ef248))
* **vis:** match the tip line without a control character in the pattern ([44c0d3d](https://github.com/visulima/vis/commit/44c0d3d6847cac811f89713517afefedc4a460b0))
* **vis:** point the optimize decline test at gitignore shapes that are still declined ([02a2f5d](https://github.com/visulima/vis/commit/02a2f5daff15d858851afa727bd677535138df22))
* **vis:** satisfy the lint rules in the two workspace test files ([21ec288](https://github.com/visulima/vis/commit/21ec28890d29e9a5e975b79a4e5ed6c849d3f7d4))


### Dependencies

* **@visulima/task-runner:** upgraded to 4.0.0-next.1

## @visulima/vis [7.1.0-next.14](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.13...@visulima/vis@7.1.0-next.14) (2026-11-26)

### Features

* **task-runner:** run concurrent commands on the native runner by default ([ddc4a69](https://github.com/visulima/vis/commit/ddc4a69b7eff587d769c4a5d6e265692c0d886a6))
* **vis:** add a lazily built blocking HTTPS client to the native binary ([67f0941](https://github.com/visulima/vis/commit/67f0941dadfa85df8a6f2eb5842f893410782362))
* **vis:** answer `inspect --json` natively for the packument marshalls ([74b668e](https://github.com/visulima/vis/commit/74b668eb148caa53662bd6176c625bfa5e305b8c))
* **vis:** answer `security sync` natively for pnpm workspaces ([83835c3](https://github.com/visulima/vis/commit/83835c39679b427a6b2b4fb9fd570a1afab40ecb))
* **vis:** answer `vis audit --format json --policies none` natively when the scan finds nothing ([2e80ee8](https://github.com/visulima/vis/commit/2e80ee85d1744d42eeaa1b593f8a7113ce69e26c))
* **vis:** answer `vis cache clean` natively in a CI-like context ([3907217](https://github.com/visulima/vis/commit/3907217fc8c352d46278925d2ad14bb80d933333))
* **vis:** answer `vis cache prune` natively in a CI-like context ([#215](https://github.com/visulima/vis/issues/215)) ([f7182e4](https://github.com/visulima/vis/commit/f7182e4529f96edd63fe00b2ea221201564cf283))
* **vis:** answer `vis deps` natively when nothing drifts ([e9f42d1](https://github.com/visulima/vis/commit/e9f42d1456890f16052caace828a276b18166444))
* **vis:** answer `vis graph` natively for the ascii, dot and json formats ([44fc644](https://github.com/visulima/vis/commit/44fc644a81d496620d1ed80364a3adb6823ba57a))
* **vis:** answer `vis hook list` natively ([1a702b5](https://github.com/visulima/vis/commit/1a702b5c751b7f9a7f6fae54606e4f5f239abc00))
* **vis:** answer `vis implode` natively in a CI-like context ([56a8e19](https://github.com/visulima/vis/commit/56a8e19b6ba5df99cd6cd4d42685e4f5b1887d21))
* **vis:** answer `vis inspect --json --only signatures` natively ([ea5b8d8](https://github.com/visulima/vis/commit/ea5b8d89120636f49e49aff9e9f83f2723ae739e))
* **vis:** answer `vis optimize` reports and `vis security list --json` natively ([#199](https://github.com/visulima/vis/issues/199)) ([4f5f876](https://github.com/visulima/vis/commit/4f5f8760c0e8f5bb120e6356cc19ce12efa6e511))
* **vis:** answer `vis shim status` natively ([#213](https://github.com/visulima/vis/issues/213)) ([36b6fb7](https://github.com/visulima/vis/commit/36b6fb7e680d451c7940cfc15e0839dc461eaae7))
* **vis:** answer `vis status` natively for workspaces with no Node pin ([0b9a9fd](https://github.com/visulima/vis/commit/0b9a9fd231fce11d18e69da4251138f389556568))
* **vis:** answer a cached `vis run <target>` natively in CI output, with pins and without the launcher ([#201](https://github.com/visulima/vis/issues/201)) ([4b17e1d](https://github.com/visulima/vis/commit/4b17e1d8a1c9c150233922579146073ec470f31a))
* **vis:** answer a clean `vis hook validate` natively ([12723e3](https://github.com/visulima/vis/commit/12723e3daf960d008f788eca57ce581fdcd7a9d5))
* **vis:** answer attest natively for the skip path and for verify ([cebbf45](https://github.com/visulima/vis/commit/cebbf45b09302203e06daf71ca4218a35c5cbb4b))
* **vis:** answer dlx natively when its first-run gate has nothing to show ([404901f](https://github.com/visulima/vis/commit/404901ff2c1be5ebd4097d62694e63ee5437aa70))
* **vis:** answer the archivedRepo marshall of `vis inspect --json` natively ([7a4f3a7](https://github.com/visulima/vis/commit/7a4f3a79a8925e103ddec51b1dff5cd872ee64b1))
* **vis:** answer the downloads marshall of `vis inspect --json` natively ([b29485f](https://github.com/visulima/vis/commit/b29485fe4385640190fc88c1363d0d0002136cb5))
* **vis:** answer the expiredDomains marshall natively and run the default `vis inspect --json` without Node ([dea54a7](https://github.com/visulima/vis/commit/dea54a7c66314d715476a43db2a8275edecbc2b9))
* **vis:** answer vis sbom natively for pnpm workspaces ([#197](https://github.com/visulima/vis/issues/197)) ([97308d3](https://github.com/visulima/vis/commit/97308d3126de4bd750947b042215a2ac981d6580))
* **vis:** answer vis task-why natively in a script-only workspace ([#206](https://github.com/visulima/vis/issues/206)) ([e2a5957](https://github.com/visulima/vis/commit/e2a59570b766b07019118600252385add088759a))
* **vis:** count the runtime findings in the native `vis status` ([e94da85](https://github.com/visulima/vis/commit/e94da850d156727b20e925e7f7c059c36b1d2d4d))
* **vis:** run `security keys-refresh --json` natively over the HTTP client ([2d020a5](https://github.com/visulima/vis/commit/2d020a55ebc6c15010fda76ee5e66dd2c5543aa1))
* **vis:** run the add marshall check natively ([cc40e06](https://github.com/visulima/vis/commit/cc40e06d30c37e8a552989ba8bbd6fe78de65b8d))

### Bug Fixes

* **bench:** make the command benchmark setup rerunnable and give the stub package the secret scanner ([#207](https://github.com/visulima/vis/issues/207)) ([57cecfd](https://github.com/visulima/vis/commit/57cecfd441fd5688fede8e1829c0d71d1e352107))
* **optimize:** read the replacements and mappings shape of the module-replacements manifests ([#205](https://github.com/visulima/vis/issues/205)) ([31a308f](https://github.com/visulima/vis/commit/31a308f76556b71f8b5cb5d68bbc2e59ab6ef87f)), closes [#200](https://github.com/visulima/vis/issues/200)
* **task-runner:** anchor the shared cache at the main worktree's top level ([5699685](https://github.com/visulima/vis/commit/5699685401c14ecd624ab08d7b91b0217e339d7c))
* **vis-core:** ignore an indent_size too large to repeat ([4f5d935](https://github.com/visulima/vis/commit/4f5d9351564577862c1619dfcfc2b1c439814db4))
* **vis:** answer --help of the package-manager commands from the manifest ([090e441](https://github.com/visulima/vis/commit/090e4413fde8df2ab7ca620f71322925cfe63013))
* **vis:** build `security sync` on every platform, document its native path ([4e26e9d](https://github.com/visulima/vis/commit/4e26e9d14c3dc0e74391023897c22dd27d7ef57f))
* **vis:** correct npm exec/dlx/remove, dlx -p and exec flag handling ([59d31fc](https://github.com/visulima/vis/commit/59d31fc57d3c68af5613fb953394c42b771d1cf6))
* **vis:** decide native help colour, width and `--version --help` as the Node CLI does ([d644cb1](https://github.com/visulima/vis/commit/d644cb16e2555aa8f401eb9a3c0a0d2708e2893b))
* **vis:** decline control characters and any `overrides` word in `vis deps` ([c383765](https://github.com/visulima/vis/commit/c3837650be188d21cbd5893a17099ce98a9759be))
* **vis:** detect yarn classic from the lockfile header ([5866000](https://github.com/visulima/vis/commit/5866000c1a959d7dfbbc5073ce03dafc7719fff5))
* **vis:** do not report a cache removal that failed as a success ([698fb38](https://github.com/visulima/vis/commit/698fb3859f612977aae106b6b6bb39873ed0cd5d))
* **vis:** exit 1 with a message when the shim cannot start the package manager ([22bd679](https://github.com/visulima/vis/commit/22bd6790fcfedf3c068bb9db1261913af91e16ff))
* **vis:** follow as many redirects as fetch does in the HTTP client ([f0147cd](https://github.com/visulima/vis/commit/f0147cd7710f418f8b163908ace4a605978ca564))
* **vis:** hand `vis graph` to Node when an output setting is configured ([ec744d3](https://github.com/visulima/vis/commit/ec744d33e049fc690c7652b6933926df635774a2))
* **vis:** hand a config with a lone-surrogate key to Node ([3744655](https://github.com/visulima/vis/commit/3744655f90b86d3d95b779c8110a7b7517121956))
* **vis:** import the JSON codec from its neutral module ([64d427b](https://github.com/visulima/vis/commit/64d427b3e1654d79ac5eb644ee99f4e49acf63af))
* **vis:** import the JSON codec from its own module in run and security list ([8b404b1](https://github.com/visulima/vis/commit/8b404b15629a8bcda9283353df39bcacd0d38153))
* **vis:** import the json helpers from their own module ([2e0134a](https://github.com/visulima/vis/commit/2e0134ad5f78d5ff6c01965bdf34228a65ca6b1e))
* **vis:** import the json module from its new home ([9f84b9a](https://github.com/visulima/vis/commit/9f84b9a26e23c877b1b82b42652c2b7abfecb0f8))
* **vis:** keep credentials on their origin in the HTTP client and report DNS failures ([dca71ef](https://github.com/visulima/vis/commit/dca71ef6074a50ad7156eac1c72119886d8365bc))
* **vis:** keep going when native `implode` cannot replace a shell profile ([1750950](https://github.com/visulima/vis/commit/17509506e95b43c128f743d8ed72f8c4b758413c))
* **vis:** keep other ecosystems' advisory rows when an id spans ecosystems ([07ca899](https://github.com/visulima/vis/commit/07ca8990b2c651f3c25861d95629c0d31e055bba))
* **vis:** keep the colour setting out of the keys-refresh stub's port ([9b8b104](https://github.com/visulima/vis/commit/9b8b10451fcafc35fdd6c6d9b807238183a898fb))
* **vis:** keep the lean help check on the invoked argument and pin the terminal size in tests ([ba0f5c4](https://github.com/visulima/vis/commit/ba0f5c40f8754e6b3875bb165d1d28901d88c1c6))
* **vis:** keep the native pm, exec, x and shim commands in step with the Node CLI ([f51cc05](https://github.com/visulima/vis/commit/f51cc057d3be046ec5294021684b2e342560a95f))
* **vis:** keep the unix-only entropy read out of the js module's imports ([fa6ebbd](https://github.com/visulima/vis/commit/fa6ebbde2f33d733a48528e1c66dd8f3ed1255e8))
* **vis:** leave the cache of a failed attest verify to Node, and lint the gate ([1623708](https://github.com/visulima/vis/commit/1623708eb61d8ead42adb12c0ab8010b4ba711b2))
* **vis:** list online `vis audit` findings so --exit-code and --fail-on trip ([2792a3a](https://github.com/visulima/vis/commit/2792a3a3c29f3f144495337bdf8fca6b45fa5da6))
* **vis:** match Node's key cache bytes and limits in native `security keys-refresh` ([2d1244f](https://github.com/visulima/vis/commit/2d1244f8874250f1cfd0486312fad72a1e6f0b73))
* **vis:** match the add pipeline's author check and name the check that finds ([c3ae7d7](https://github.com/visulima/vis/commit/c3ae7d79069dbccc778fa620b182fd86c2a7c267))
* **vis:** name the failing cache file in inspect cache errors ([9c9f642](https://github.com/visulima/vis/commit/9c9f642b13a051f453637ec5d51cf4613ee77e2b))
* **vis:** never follow a symlink while `clean` looks for node_modules ([84de38f](https://github.com/visulima/vis/commit/84de38fb6159e64bbfd8ba6bab9740e4144066b3))
* **vis:** put --json before `--` in `vis info` ([efbc871](https://github.com/visulima/vis/commit/efbc8710a0bde439f5047cede57733ef66d6e62a))
* **vis:** read the config for every `cache clean` target and cover worktrees and refusals ([3ca6b19](https://github.com/visulima/vis/commit/3ca6b191f48ca7d1b19ea95c1ab01fffe77ca365))
* **vis:** read the merge queue base in native `affected --sparse-checkout` ([6b8dfdf](https://github.com/visulima/vis/commit/6b8dfdfb682d7b6549158479c98ee8b2188a86ec))
* **vis:** refuse a cached config when a file changed while it was evaluated ([6f32974](https://github.com/visulima/vis/commit/6f329742628c991ce6bef8f9b7a6b5d48abd1d5e))
* **vis:** report syntax errors from the TS transform with file, line and column ([3f762ca](https://github.com/visulima/vis/commit/3f762cae8e75387caed6106e0b6763c4d84a03af))
* **vis:** resolve redirects exactly and let a caller refuse to follow them ([bdac58f](https://github.com/visulima/vis/commit/bdac58f7aaa6b29399261fe5f3d3f7f841eff87f))
* **vis:** satisfy clippy 1.100 in the status runtime check ([a4d5324](https://github.com/visulima/vis/commit/a4d53247207982d975ace8fd957fdbcef9d6c71f))
* **vis:** satisfy eslint in the graph launcher gate ([3f99576](https://github.com/visulima/vis/commit/3f9957622752d8af6e225a7690b63c5dfb3eb72f))
* **vis:** satisfy eslint in the status parity test and launcher gate ([e5cdb4a](https://github.com/visulima/vis/commit/e5cdb4aadf085e32f78f20a6d45d0f2fb650bb7d))
* **vis:** skip the dlx first-run panel and registry fetch in CI and without a terminal ([#198](https://github.com/visulima/vis/issues/198)) ([98551d6](https://github.com/visulima/vis/commit/98551d665a95c83a3c5a0444631ba89483033f4d))
* **vis:** stop removing at the first failure Node reports, and tighten tests ([f87e05c](https://github.com/visulima/vis/commit/f87e05c3f3f61c75e3e0dca7bed26138245ee304))
* **vis:** write the unknown-command and help-miss notices without panicking ([ef83126](https://github.com/visulima/vis/commit/ef83126350f353f5eb9e15c0a665e1a8aa00ef5e))

### Performance Improvements

* **task-runner:** start native commands with posix_spawn on macOS ([d78c97a](https://github.com/visulima/vis/commit/d78c97a0e3b5ac4a59d70b78216bf49a81cfe758))
* **vis:** ask for the Node version after the other status checks ([18688d4](https://github.com/visulima/vis/commit/18688d4158c5a207e26384f4f105197d4107e50e))
* **vis:** list a project directory once when checking inference triggers ([#203](https://github.com/visulima/vis/issues/203)) ([f2dab3e](https://github.com/visulima/vis/commit/f2dab3ee4f1006eb6d7aa9196643053034115833))
* **vis:** stop a native run at the first task that is not a cache hit ([#204](https://github.com/visulima/vis/issues/204)) ([1845aba](https://github.com/visulima/vis/commit/1845aba1a2d698b8802df57a39cef5ae2b84a9ea))

### Documentation

* **vis:** say that pm_run also holds run_resolved ([0d3bfb2](https://github.com/visulima/vis/commit/0d3bfb232dd2cb04b3eba2c2dc4704a0f0dfc29f))

### Styles

* **vis:** format the package-manager help test ([e024c52](https://github.com/visulima/vis/commit/e024c5229e75c976b84867643a375b3ec433a2f6))
* **vis:** put the doc comment before the cfg attribute on the unix-only cache helpers ([cef71d0](https://github.com/visulima/vis/commit/cef71d04d6404c853815a5241a38d6c9281c836c))
* **vis:** separate the config lookup from the hand-off conditions in pm ([826c49e](https://github.com/visulima/vis/commit/826c49ee84b4e74ffb5a8e54bf9ebc9ba16398e9))

### Miscellaneous Chores

* **vis:** build the unix-only cache helpers on unix only ([b85f754](https://github.com/visulima/vis/commit/b85f754508cc623f67caca02f1241531fd3cc8b1))
* **vis:** lock the pty dependency that task-runner-core now pulls in ([c13ea2b](https://github.com/visulima/vis/commit/c13ea2b950f3f62deda8567c4803b995fed082e7))

### Code Refactoring

* **vis-core:** compute civil dates in one place ([15eaaa0](https://github.com/visulima/vis/commit/15eaaa003373dafdc7883a3eef3aa6295eb04f78))
* **vis-core:** own the lockfile table ([067fd68](https://github.com/visulima/vis/commit/067fd68f2483d213f9a99d230857e16987ffdf2c))
* **vis-core:** push flags and repeated values through two helpers ([d69695d](https://github.com/visulima/vis/commit/d69695df8d128ab983e772ec9d821776098112f5))
* **vis-core:** resolve the package manager once into an enum ([ae3e257](https://github.com/visulima/vis/commit/ae3e257283e92152f05249c9eba1ae68ae2f57db))
* **vis-core:** return a typed error from the resolvers ([af43c4f](https://github.com/visulima/vis/commit/af43c4f536afcb0416cd7fe3e9725e7516aab79b))
* **vis-core:** share the name table and the upward walk in detection ([eba8331](https://github.com/visulima/vis/commit/eba8331dca368db7aa9b6aecea7dea06b7da7918))
* **vis-core:** split resolve.rs into one module per verb ([b6ff009](https://github.com/visulima/vis/commit/b6ff009044ea57f8e47dac558580fcd8eb33f5bc))
* **vis-core:** type the format of `vis outdated` ([e31262b](https://github.com/visulima/vis/commit/e31262b5d4dac96921c48c9448d594b2b17dd0c5))
* **vis:** classify the security list allow keys once ([af6a3ec](https://github.com/visulima/vis/commit/af6a3ec1fcec0ab9af4d848013607523a5504eca))
* **vis:** drop a comment the helper doc already carries ([bfa413c](https://github.com/visulima/vis/commit/bfa413cc56ec69fdbf910c6e6ce7e37161c4dc6e))
* **vis:** drop a single-use wrapper and a duplicated test helper ([739a875](https://github.com/visulima/vis/commit/739a875e60c3f113c291955a53d46464e69ec84a))
* **vis:** fold the status task-list match into one pattern ([d1e81b9](https://github.com/visulima/vis/commit/d1e81b9a16cdfac46569414f65c6ca27f2cd937f))
* **vis:** give the JS-compat helpers one home ([882f77e](https://github.com/visulima/vis/commit/882f77e9e5430c0effd76c74dae033d9c12c5e93))
* **vis:** inline the single-use marshall selection in inspect ([b97a4f1](https://github.com/visulima/vis/commit/b97a4f15ace4efeb533a155d940dbadb6b2cb4be))
* **vis:** keep the file-flag check private to the removal module ([3be46c6](https://github.com/visulima/vis/commit/3be46c6d7e44841d5d8a7f56241da43915e9a4a7))
* **vis:** keep the project graph in one map ([5ba5680](https://github.com/visulima/vis/commit/5ba5680e93e6b4485fe65b2f8a0ce5ed07804033))
* **vis:** let pail own the printable-text checks ([c369a8c](https://github.com/visulima/vis/commit/c369a8c94773fdedfb01242c91e27f2bd9167540))
* **vis:** move delegate and the Node launch facts into process.rs ([6484b94](https://github.com/visulima/vis/commit/6484b947f1679a8c7ad04292a5604a6b18bcf648))
* **vis:** move the JSON codec and the in-place writer to neutral modules ([996e9d7](https://github.com/visulima/vis/commit/996e9d79c5bb6a00381e519fcded7d768f089eea))
* **vis:** move the Node-context and output helpers out of advisories ([b154503](https://github.com/visulima/vis/commit/b154503ded7cfb57d899ad5ffabdcc213a9371f0))
* **vis:** move the package-manager detection checks out of pm_family ([10ad32d](https://github.com/visulima/vis/commit/10ad32d34079fc232fac0b0990cb5e469416d60a))
* **vis:** move the package-manager runner gates into pm_run ([11e4378](https://github.com/visulima/vis/commit/11e4378dbaafc36dee7911b8bcbfd89b705e43f1))
* **vis:** name the all-lints and any-selected cases of the deps selection ([9e60d3e](https://github.com/visulima/vis/commit/9e60d3efefd456cd7b8fe6eb290446b62c73b21d))
* **vis:** name the printable-ASCII predicates in one text module ([02f7aaa](https://github.com/visulima/vis/commit/02f7aaa846f69ae03a99f3e66ea248b3d72c1d31))
* **vis:** name the process module where delegate and node_exit_code are used ([a43c6e4](https://github.com/visulima/vis/commit/a43c6e475aea2eb1fcb27a9ac24be72bedd90293))
* **vis:** name the range operators in the toolchain matcher ([88402f6](https://github.com/visulima/vis/commit/88402f61b350fed8d1fe5404ec36e5d35df353a8))
* **vis:** name the thirteen deps lints with an enum ([a558db4](https://github.com/visulima/vis/commit/a558db40cb3b2f739ce1cc4d874da35996f07ad1))
* **vis:** pass the ingest progress callback as a closure ([44d4bd1](https://github.com/visulima/vis/commit/44d4bd129546b761881bc1a839858d7caadc9a5a))
* **vis:** read a dependency alias once in the typosquat scan ([c82d3fa](https://github.com/visulima/vis/commit/c82d3fa36ce9cf61c22e938377426a205808133a))
* **vis:** read the package version in one place ([13144b7](https://github.com/visulima/vis/commit/13144b7424f6c237f2f07fe92cf7dfddff6d7be9))
* **vis:** read the workspace YAML once and share the deps lint predicates ([71066dc](https://github.com/visulima/vis/commit/71066dc1389c43eaef24f68e8319037f374dd2af))
* **vis:** remove native exports that nothing in production calls ([db0c6ed](https://github.com/visulima/vis/commit/db0c6ed57dadea512907976c67dcdba773f03b8e))
* **vis:** route native commands through a table ([caeea49](https://github.com/visulima/vis/commit/caeea4921584b976b48db3bf178a0313b1e7dfb8))
* **vis:** run git once for affected and name the "inside a project" test ([d32d30b](https://github.com/visulima/vis/commit/d32d30ba284130ac8a4ddddaed23fbc2e36c7de8))
* **vis:** run the package manager through one ManagerRun ([2a10b86](https://github.com/visulima/vis/commit/2a10b8666696dacc51513a7777a08236e0b9a25b))
* **vis:** share colour parsing, styling and request words in the help surface ([505909c](https://github.com/visulima/vis/commit/505909c08efa0fadcb540181072def10e6734ae2))
* **vis:** share one Output with say and emit ([14a5866](https://github.com/visulima/vis/commit/14a5866be79086a4033389b8fe3ee9408ef43bf3))
* **vis:** share run_resolved between exec, pm and the pm family ([773f493](https://github.com/visulima/vis/commit/773f4932fe6fe0029990fbe817ef3d7eaa47e0ae))
* **vis:** share the cache helpers and a removal precheck with the deleting commands ([6a643cb](https://github.com/visulima/vis/commit/6a643cb594fb80fb8300365c4bdc69aa16f07293))
* **vis:** share the cache sweep window and the entries it skips ([6d9af73](https://github.com/visulima/vis/commit/6d9af730bbd012f7949ad3960e8ad2a179b1eb58))
* **vis:** share the fetch checks, the pnpm lock reader and the stream limit ([ca3f003](https://github.com/visulima/vis/commit/ca3f003b61d4b1ac847e52741d1fae87efa5958e))
* **vis:** share the hook command arguments and the shim names ([f9a158b](https://github.com/visulima/vis/commit/f9a158bfff87caa76b56624b2e25353ea46917e3))
* **vis:** share the quiet-workspace gate of the native cache commands ([bc80a32](https://github.com/visulima/vis/commit/bc80a32eca4a6bd78b66accaf9d90d82578b4bae))
* **vis:** share the quiet-workspace gate of the native cache commands ([f4dd0fb](https://github.com/visulima/vis/commit/f4dd0fbb08ba677383f539819e43ece6f65641f4))
* **vis:** split cache_hash.rs and unify the run summary readers ([3023a85](https://github.com/visulima/vis/commit/3023a852f289a2b4e7e26e284b0f05b672c01926))
* **vis:** split cache.rs into settings, dirs, entries and format ([a5fbf83](https://github.com/visulima/vis/commit/a5fbf83a7a91f66c322dd839e2049d4ae8e01dcd))
* **vis:** split run.rs into preflight, render and summary_json ([5cf612e](https://github.com/visulima/vis/commit/5cf612e812fc21b128e801db450c39007503ce95))
* **vis:** split the cache why table into its three parts ([a8d6e12](https://github.com/visulima/vis/commit/a8d6e12dccc09c166b882820c49351d5a464f436))
* **vis:** split the native secrets command into modules ([31c30d7](https://github.com/visulima/vis/commit/31c30d7d69110e5eedcc5e2e2543723ae9d7eef6))
* **vis:** take the pinned-config names from the config name list ([700f58d](https://github.com/visulima/vis/commit/700f58de36c4a0ddc6ad322dffc0f1bc13354cf4))
* **vis:** tidy the native secrets context and ruleset lookup ([0a59a5e](https://github.com/visulima/vis/commit/0a59a5ef70faf8b25cee8349b84300d29c08a5e9))
* **vis:** tidy the package-manager resolver ([17e817e](https://github.com/visulima/vis/commit/17e817e6d3f2a56a28402b402dda81c6806af302))
* **vis:** tidy the security sync module ([36ba381](https://github.com/visulima/vis/commit/36ba381ca8a454bb007d2c5af9d86251416c5566))
* **vis:** type the config cache's emitter status and stored result ([f14b47d](https://github.com/visulima/vis/commit/f14b47d4e878d4239ac7829a9ef8a1f640bd98dc))
* **vis:** use the shared output, context and config-name helpers ([19e8678](https://github.com/visulima/vis/commit/19e8678e526c9462fe3a271e7b4735ad953df62d))
* **vis:** use the shared text helpers in the pail layout after the merge ([ea48f73](https://github.com/visulima/vis/commit/ea48f7308ed0622f25c99972092be64bef6d8bab))

### Tests

* **vis:** add a parity harness for the commands that delete files ([d260553](https://github.com/visulima/vis/commit/d2605536652725f08365bd4a0905d3d59a7f39bb))
* **vis:** assert declined pm runs exit 70 and lint the pm/exec/x parity suite ([be7e412](https://github.com/visulima/vis/commit/be7e412ac0e99bb8705ffb42b11c65d8bbe42551))
* **vis:** benchmark the natively routed commands against Node and real tools ([#202](https://github.com/visulima/vis/issues/202)) ([1e5804e](https://github.com/visulima/vis/commit/1e5804ee2a6b4bd04295af03359854933e2846d3))
* **vis:** compare `clean` with Node across symlinks to outside and to the root ([86d1e87](https://github.com/visulima/vis/commit/86d1e8722c79b3cc611bbf74dd0aec4377ede21b))
* **vis:** compare an empty key in a run summary against Node ([818cbc2](https://github.com/visulima/vis/commit/818cbc2b544627428104f5c6530b1f258eda2345))
* **vis:** compare package-manager help across widths, colour and a leading flag ([3b27e08](https://github.com/visulima/vis/commit/3b27e08d29c0d9641794656b335ac9ad5fa62152))
* **vis:** cover format characters and braces in `hook list` output ([8df89f5](https://github.com/visulima/vis/commit/8df89f50156619f9dfb97f9725611c2072866850))
* **vis:** cover graph discovery order and runs from a project directory ([ffe755e](https://github.com/visulima/vis/commit/ffe755e0d62226edfc1eb09ae3a8ca6750ffedfa))
* **vis:** drop a duplicate route test and repeated fixture notes ([d76afae](https://github.com/visulima/vis/commit/d76afaef8a52472f1a218b14299f46b106b3de70))
* **vis:** keep the colour setting out of the keys-refresh stub's port ([be86ead](https://github.com/visulima/vis/commit/be86eadacc376c0f754d52ce3e1e5c907479631f))
* **vis:** keep the key of a non-UTF-8 name from matching a valid one ([06d95e2](https://github.com/visulima/vis/commit/06d95e2ee789e16c46e8d2039adf870df49ad107))
* **vis:** mask a duration of a second or more in the all-hit parity comparison ([#209](https://github.com/visulima/vis/issues/209)) ([447df93](https://github.com/visulima/vis/commit/447df93971f8df8e5dc89cde33be3e8f6769d9c2))
* **vis:** pin the inspect downloads gate, the scoped cache name and the hand-overs ([294bf73](https://github.com/visulima/vis/commit/294bf73bb6104cb399f352048759ceaa123b94d2))
* **vis:** pin which entry answers each native invocation ([b6ba86d](https://github.com/visulima/vis/commit/b6ba86dc0a3958c21c5b17bb3035ccf5fb2dc0b2))
* **vis:** read the package-manager help without its colour codes ([5e6de0a](https://github.com/visulima/vis/commit/5e6de0a796ca65d86509121c767a1034d3220b50))
* **vis:** run the route snapshot tests on Unix only ([61905b3](https://github.com/visulima/vis/commit/61905b3f574448818e752442ae0e8b0fb2535d0d))
* **vis:** run the route snapshot tests on Unix only ([3b0a544](https://github.com/visulima/vis/commit/3b0a54469ceddc79eff42686aab2348400c9f793))
* **vis:** share the audit handler call between online findings tests ([1825744](https://github.com/visulima/vis/commit/1825744ca53623cc4d1ec0cc825482a701390477))
* **vis:** snapshot trees with non-UTF-8 names on Linux ([93e7ad0](https://github.com/visulima/vis/commit/93e7ad07cd5595492a51a2a3587fbb6e8a7c9e03))
* **vis:** start the help golden captures without the runner's colour variables ([19403aa](https://github.com/visulima/vis/commit/19403aa609fdd25b01620f10068cee3e5d0b55ff))
* **vis:** tidy the inspect test names and expectations ([e3eac13](https://github.com/visulima/vis/commit/e3eac133255ded017bfe15ec67342971ae0e5d73))
* **vis:** use a command that stays on Node for the launcher fall-through test ([19bb8b8](https://github.com/visulima/vis/commit/19bb8b845bcf9d379ef1514ba0ab67b653343984))
* **vis:** use a TUI command for the launcher fall-through example ([029b70c](https://github.com/visulima/vis/commit/029b70ce6c82abd514d34ac8d35d8932a6d4c599))


### Dependencies

* **@visulima/task-runner:** upgraded to 3.1.0-next.3

## @visulima/vis [7.1.0-next.13](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.12...@visulima/vis@7.1.0-next.13) (2026-11-24)

### Features

* **vis:** answer a fully cached `vis run <target>` natively ([#195](https://github.com/visulima/vis/issues/195)) ([565a1ca](https://github.com/visulima/vis/commit/565a1cac1723f0f2d953bbd97d3d9562a511fec0))

## @visulima/vis [7.1.0-next.12](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.11...@visulima/vis@7.1.0-next.12) (2026-11-24)

### Features

* **vis:** answer `vis info` and the gate-free `vis dlx` runs natively ([1641481](https://github.com/visulima/vis/commit/1641481bad04711c0515ce59a8d7f82e690fd1f3))
* **vis:** sort package.json files in the native binary ([59fbdeb](https://github.com/visulima/vis/commit/59fbdeb1e852009c50e2e70e15b6e80c560937da))

### Code Refactoring

* **vis:** drop a single-use wrapper in the sort-package-json exports step ([65138ad](https://github.com/visulima/vis/commit/65138ad82a04a1349f73fccc78a107054089b430))
* **vis:** drop the unused `yes` field from the dlx flag parser ([9563b9f](https://github.com/visulima/vis/commit/9563b9f51005bea0f4054cd4b598b9628a0647c2))

### Tests

* **vis:** cover the files left behind and the update check for info and dlx ([15403d4](https://github.com/visulima/vis/commit/15403d4b3ab248ac38ac168511dc21e943305224))
* **vis:** run the already-sorted flag sets of sort-package-json one by one ([b9f0108](https://github.com/visulima/vis/commit/b9f01085b995ff34c173b7bb03b0cb0566584616))

## @visulima/vis [7.1.0-next.11](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.10...@visulima/vis@7.1.0-next.11) (2026-11-23)

### Features

* **vis:** answer cache why and replay natively ([2b42f65](https://github.com/visulima/vis/commit/2b42f6560be55339b18d39c05769d5bb5f890058))

### Bug Fixes

* **vis:** show the package manager's output when vis runs it ([246daab](https://github.com/visulima/vis/commit/246daab1d0f26ec96280030a1ba4ffa1afd21d54))

### Code Refactoring

* **vis:** tighten the stdio test and comment of the package-manager spawn ([2d3bd6c](https://github.com/visulima/vis/commit/2d3bd6cd362e494ae333a570e69261a37e7de3f9))


### Dependencies

* **@visulima/task-runner:** upgraded to 3.1.0-next.2

## @visulima/vis [7.1.0-next.10](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.9...@visulima/vis@7.1.0-next.10) (2026-11-23)

### Features

* **vis:** answer the native commands where the CI system colours the log lines ([4408b3a](https://github.com/visulima/vis/commit/4408b3a6a72516d3b999b5ed0f04719794e86d95))

### Bug Fixes

* **vis:** keep the native add out of environments that can turn colour on ([cb6f031](https://github.com/visulima/vis/commit/cb6f0319628a037ab297239f313e8617df324d28))

### Tests

* **vis:** compare native and Node output in every colour environment ([9c139cc](https://github.com/visulima/vis/commit/9c139cc9c547e6f1da0d3fb7afc6c2642f249151))
* **vis:** point the entry at a missing file for the declined-run colour cases ([7fad066](https://github.com/visulima/vis/commit/7fad066a49b132af6c1e7ab2d3a9f82b39fca746))


### Dependencies

* **@visulima/tui:** upgraded to 5.1.0-next.2

## @visulima/vis [7.1.0-next.9](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.8...@visulima/vis@7.1.0-next.9) (2026-11-23)

### Features

* **vis:** run vis add --no-marshall-check natively in a CI context ([911f4a3](https://github.com/visulima/vis/commit/911f4a3d7c1f825703e2e2981190db898fa14613))

### Miscellaneous Chores

* **deps:** align the vis tui range and the lockfile with the released prereleases ([#189](https://github.com/visulima/vis/issues/189)) ([10b027d](https://github.com/visulima/vis/commit/10b027d83c5d1bcbfa3f0a4768284eb10f39053d))

## @visulima/vis [7.1.0-next.8](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.7...@visulima/vis@7.1.0-next.8) (2026-11-23)

### Features

* **vis:** add a Prettier step to `vis migrate` ([4efbc32](https://github.com/visulima/vis/commit/4efbc32dcf7b4081e5c1910484008a33064c8da0))
* **vis:** answer `vis sync ci-workflow` natively ([8c3512e](https://github.com/visulima/vis/commit/8c3512eb52a49d0605c6d70bb45ad5a67fe0c582))
* **vis:** answer vis self-update natively in a CI context ([ed8e121](https://github.com/visulima/vis/commit/ed8e121d2552d7d65139833b1339759b58eb0fd3))
* **vis:** build the shared dependencies of a generated workflow in one command ([0e105bc](https://github.com/visulima/vis/commit/0e105bc6b66d3597008f8096d9c6d75e10954917))
* **vis:** fmt --doctor, Vite fmt key as a config source, .editorconfig coverage ([#169](https://github.com/visulima/vis/issues/169)) ([8af8ac1](https://github.com/visulima/vis/commit/8af8ac1456a29b644c49be7857b63d8b4383a53e))
* **vis:** run a plain vis install natively in a CI context ([027ce83](https://github.com/visulima/vis/commit/027ce834299a5cb8689ec6e835be27e5ab3bc992))
* **vis:** run several targets as one dependency step with vis run a,b --deps-only ([#170](https://github.com/visulima/vis/issues/170)) ([d48b452](https://github.com/visulima/vis/commit/d48b45239682edd40ceda3c040eb84199fd3a3dc))

### Bug Fixes

* **vis:** depend on the released task-runner and relock ([#173](https://github.com/visulima/vis/issues/173)) ([21a7646](https://github.com/visulima/vis/commit/21a7646dfa787ca62c355bf22245e1116cb13286))
* **vis:** hand the whole self-update install to Node before printing anything ([e5dddd9](https://github.com/visulima/vis/commit/e5dddd93c5c0853dd3cf7711d33c413caa24eff3))
* **vis:** keep the native CI workflow's log lines in Node's order and refuse lone surrogates ([f15db88](https://github.com/visulima/vis/commit/f15db889a9a0c0b21d1ca7b2c86a53f4fd555ca8))
* **vis:** make the Prettier migration's script rewrite and precedence checks stricter ([a1ba1fa](https://github.com/visulima/vis/commit/a1ba1fa97b232b63c0f3cabc639e47b05fadf603))
* **vis:** split the group-listing and complete routing out of routesCommandToNative ([5b43593](https://github.com/visulima/vis/commit/5b435930e2893ac20064c5b2354bb61f53cfece6))

### Documentation

* **vis:** describe the stricter Prettier script rewrite and precedence ([56b0876](https://github.com/visulima/vis/commit/56b0876ed4fa78d7d525d7ab88e75f695bdbceba))

### Code Refactoring

* **vis:** drop a config clone and a function-local import in native install ([a9ac53c](https://github.com/visulima/vis/commit/a9ac53cbda95708c1a6a84f69b05261ad26c8c67))
* **vis:** drop the empty-target handling of the dependency step ([54ee46b](https://github.com/visulima/vis/commit/54ee46b1db40f0271d178c5e412bf8d28ee8fa97))
* **vis:** let the self-update verdict produce its lines instead of an unreachable arm ([e6e625e](https://github.com/visulima/vis/commit/e6e625e5ed41275a6811d91f760fd1dc360c6ea1))

### Tests

* **vis:** add the migrate prettier row to the golden help captures ([c1f70b5](https://github.com/visulima/vis/commit/c1f70b5617e63bd4fa7c68c7f89e4c0c8ff55ae3))
* **vis:** clear the vitest lint warnings in the native and secrets reporting tests ([511f774](https://github.com/visulima/vis/commit/511f7749dcc48d2686a717dbbc66a91f97c16d9d))
* **vis:** cover config imports, files written and the aube case for native install ([4bb148b](https://github.com/visulima/vis/commit/4bb148bedca8c209552dbb9326f61806238a5df6))
* **vis:** import mkdirSync at the top of the Prettier migration test ([36a3f4c](https://github.com/visulima/vis/commit/36a3f4c4037aefd49cdd9cc77de7edadf36cdc30))
* **vis:** name the unknown-steps-position config case after what it checks ([43beafd](https://github.com/visulima/vis/commit/43beafdc5bb9db3e6fa36fc2d1d70031aed998e2))
* **vis:** simplify the it.each tables and env filter after review ([4c34b1f](https://github.com/visulima/vis/commit/4c34b1f8504289912e3af8cd1f97593dbe92972b))


### Dependencies

* **@visulima/tui:** upgraded to 5.1.0-next.1

## @visulima/vis [7.1.0-next.7](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.6...@visulima/vis@7.1.0-next.7) (2026-11-22)

### Features

* **vis:** detect the CI provider for `vis sync ci-workflow` ([10a08e1](https://github.com/visulima/vis/commit/10a08e1f23c5344a3e41e1031d0a29e4699e7587))
* **vis:** format with a bundled oxfmt and a config fallback chain ([#162](https://github.com/visulima/vis/issues/162)) ([17e607c](https://github.com/visulima/vis/commit/17e607cf49fe13abad53c092ba95d836341d70d8))
* **vis:** generate CI workflows that run targets as parallel steps ([88cdbea](https://github.com/visulima/vis/commit/88cdbea0303c11246e5cf948a0880fd7fee44245))
* **vis:** harden generated CI workflows and support non-JS toolchains ([4a486f6](https://github.com/visulima/vis/commit/4a486f664ed9dbe1eb74e310f25796dc049f2a5f))
* **vis:** keep the fmt config in the vis cache when it has no globs ([#165](https://github.com/visulima/vis/issues/165)) ([3a4d727](https://github.com/visulima/vis/commit/3a4d727afcfaa3e33e476cfe60bc0f6e18b0c8bd))
* **vis:** let a workflow target carry a project query ([1e55891](https://github.com/visulima/vis/commit/1e558915a6133787239a9f020cf376cb7afb89ca))
* **vis:** run the generated GitHub workflow in a merge queue ([fa53fe3](https://github.com/visulima/vis/commit/fa53fe37e5e0f30fec375bfccbca69d1b765cfda))
* **vis:** typed extension points for the generated CI workflow ([2661053](https://github.com/visulima/vis/commit/26610534019a171a112f60ac40f6dc6fbd0d9f47))

### Bug Fixes

* **vis:** address review feedback on the ci-workflow generator ([3d17402](https://github.com/visulima/vis/commit/3d174020f7ea4261970442e8b7d0e4d8790d4a9d))
* **vis:** check the workflow drift against the providers it was generated for ([dec7e60](https://github.com/visulima/vis/commit/dec7e60bb0ffd2508b5008b6bdee43a8547f1365))
* **vis:** drop `--skip-toolchain` from the `vis ci` parallel-step example ([f2786f8](https://github.com/visulima/vis/commit/f2786f8184ad27fa9fd871907b18853841a95301))
* **vis:** give each non-PR CI run its own concurrency group ([f2a1995](https://github.com/visulima/vis/commit/f2a19958e73aad2d3fbbb6f1c02aed0f3e84f945))
* **vis:** install the aube executable in generated CI workflows ([ed58e59](https://github.com/visulima/vis/commit/ed58e592f9c137ae8d7afc13484bd50e83653f77))
* **vis:** keep a dependency's services and drop finalizers from `vis run --deps-only` ([4fbec78](https://github.com/visulima/vis/commit/4fbec78eb47de0f57342fe2bc98825b159e0e91c))
* **vis:** let the generated GitLab jobs use the including pipeline's stage, and refuse values GitLab rejects ([5cad57e](https://github.com/visulima/vis/commit/5cad57e6d283efbd16df05a1b2385b68e14280d8))
* **vis:** pin .NET from a project's global.json in the generated GitHub workflow ([8644b87](https://github.com/visulima/vis/commit/8644b87f2f89dc24990227f506bfb1c5bd3add7e))
* **vis:** refuse a workflow partition whose target reaches itself through another target ([d7b41ad](https://github.com/visulima/vis/commit/d7b41ad59cad27f7ed71ed74d4fbafbf8d849cd7))
* **vis:** reject a GitLab cache directory that climbs out of the project through an inner `..` ([a856f4e](https://github.com/visulima/vis/commit/a856f4e9f1b256fd1bb6e23ac230e7cdb10f3e1b))
* **vis:** run a dependency's finally-task once, after the dependencies ([6e7ac42](https://github.com/visulima/vis/commit/6e7ac42a1b9ee528df9123e113b144dec873a1fa))

### Performance Improvements

* **vis:** do not re-exec Node with a larger heap for vis fmt ([e69f91b](https://github.com/visulima/vis/commit/e69f91b61023e4c1e605d0fb8651f1fb066abc33))

### Reverts

* drop the per-target project query from the CI workflow generator ([4c8a2be](https://github.com/visulima/vis/commit/4c8a2be7d69898aae22f760ccf9e8d59c2c73d30))

### Documentation

* **vis:** describe the drift check's `--provider` flag ([08baa36](https://github.com/visulima/vis/commit/08baa3685dc941f76b4104af58ae6aea6794e40f))

### Miscellaneous Chores

* **vis:** regenerate the command manifest for the dependency-scope flags ([8f84bbd](https://github.com/visulima/vis/commit/8f84bbd89bfde24984fc72a028df6b76af48f7fb))

### Code Refactoring

* **vis:** drop redundant parentheses in the YAML list renderer ([c126d40](https://github.com/visulima/vis/commit/c126d40f59015bfbbd7c81c53b480e332b114a33))
* **vis:** drop unused ci-workflow exports ([99ec322](https://github.com/visulima/vis/commit/99ec322cbeec7b8bf0ec48bc9aec7f80fd3f5740))
* **vis:** replace an identity map with a type guard ([ea66017](https://github.com/visulima/vis/commit/ea66017674594a4c0a8c66f56684361191e140e1))

### Tests

* **vis:** add a formatter benchmark of vis fmt, the bundled oxfmt and bun fmt ([#166](https://github.com/visulima/vis/issues/166)) ([002c9aa](https://github.com/visulima/vis/commit/002c9aabb684990fb67b34c61c2398b257488923))
* **vis:** write the GitLab limit test's layer helper with a block body ([7eb69f1](https://github.com/visulima/vis/commit/7eb69f1e4b09df25b2eb360debed031d4266df4b))


### Dependencies

* **@visulima/task-runner:** upgraded to 3.1.0-next.1

## @visulima/vis [7.1.0-next.6](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.5...@visulima/vis@7.1.0-next.6) (2026-11-22)

### Features

* **vis:** answer `affected --sparse-checkout` natively ([#155](https://github.com/visulima/vis/issues/155)) ([54d0fc7](https://github.com/visulima/vis/commit/54d0fc7d097f118d3299f29091087144f304823b))
* **vis:** answer the working-tree vis secrets scan natively ([#159](https://github.com/visulima/vis/issues/159)) ([c1ed22c](https://github.com/visulima/vis/commit/c1ed22cce1c80c65836c66abc4efed9ba4af10b4))
* **vis:** answer vis cache hash natively from the recorded run summary ([#156](https://github.com/visulima/vis/issues/156)) ([22b9a4c](https://github.com/visulima/vis/commit/22b9a4c958b6d687c8ca8d27bc5cf2f2157df0fb))

### Bug Fixes

* **vis:** publish the manifest the version step wrote ([#160](https://github.com/visulima/vis/issues/160)) ([0cca730](https://github.com/visulima/vis/commit/0cca730e29fd66ad63af358d1d4939b343305348))

### Code Refactoring

* **vis:** pull the always-native launcher cases into a helper ([#161](https://github.com/visulima/vis/issues/161)) ([f5916eb](https://github.com/visulima/vis/commit/f5916eb1b88dcbab5e09ad6335866464f4119fb9))

### Tests

* **vis:** keep the runner's colour variables out of the secrets parity environment ([#163](https://github.com/visulima/vis/issues/163)) ([1bb0bb3](https://github.com/visulima/vis/commit/1bb0bb3b27c58a4fd4270287e81f2d63d80a8be7))
* **vis:** set the minute-aged cache entry's age again before each parity pair ([#164](https://github.com/visulima/vis/issues/164)) ([88ef067](https://github.com/visulima/vis/commit/88ef067f7ded3929f651b921aa952e60e298a868))

## @visulima/vis [7.1.0-next.5](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.4...@visulima/vis@7.1.0-next.5) (2026-11-22)

### Features

* **vis:** answer `cache list` and `cache size` natively ([#158](https://github.com/visulima/vis/issues/158)) ([d39ba3a](https://github.com/visulima/vis/commit/d39ba3a62c8e93b798bf022c5509dc3b4ca928ea))

## @visulima/vis [7.1.0-next.4](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.3...@visulima/vis@7.1.0-next.4) (2026-11-22)

### Bug Fixes

* **deps:** point vis at the released secret-scanner version ([#157](https://github.com/visulima/vis/issues/157)) ([dcfdf13](https://github.com/visulima/vis/commit/dcfdf13f8b4bc6e9718014f9e20950187b8b24c8))

## @visulima/vis [7.1.0-next.3](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.2...@visulima/vis@7.1.0-next.3) (2026-11-22)

### Features

* **vis:** scan standard input with vis secrets --stdin <filename> ([#129](https://github.com/visulima/vis/issues/129)) ([09db062](https://github.com/visulima/vis/commit/09db06296bae7f51578c617e326a571e348eea2b))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.1.0-next.1

## @visulima/vis [7.1.0-next.2](https://github.com/visulima/vis/compare/@visulima/vis@7.1.0-next.1...@visulima/vis@7.1.0-next.2) (2026-11-22)

### Features

* **vis:** list the cache subcommands for `vis cache`, `cache --help` and `cache -h` ([#149](https://github.com/visulima/vis/issues/149)) ([6b800ee](https://github.com/visulima/vis/commit/6b800eeea1c0aa3d8b16ee2299d8ee4dea91ce20))
* **vis:** serve an evaluated vis.config from a revalidating cache in the native CLI ([#150](https://github.com/visulima/vis/issues/150)) ([0c4781f](https://github.com/visulima/vis/commit/0c4781fa90a2c21c06eeb375ebcfc8d5e113f513))

### Tests

* **vis:** share one routing fixture between the launcher and the native binary ([#148](https://github.com/visulima/vis/issues/148)) ([25de704](https://github.com/visulima/vis/commit/25de704151b3be74d62c26f9b54c287c3ec8d51e))

## @visulima/vis [7.1.0-next.1](https://github.com/visulima/vis/compare/@visulima/vis@7.0.0...@visulima/vis@7.1.0-next.1) (2026-11-22)

### Features

* **vis:** add a pnpm 10 row to the install smoke ([#144](https://github.com/visulima/vis/issues/144)) ([12f1ef9](https://github.com/visulima/vis/commit/12f1ef927a692bfcbc38e8820047f17282bfa0b6))
* **vis:** enable ANSI virtual terminal processing on the Windows console ([#142](https://github.com/visulima/vis/issues/142)) ([84fc691](https://github.com/visulima/vis/commit/84fc691b76539f96e8deaf2195badf1c4a018d10))

### Bug Fixes

* **release:** publish next as a prerelease channel ([#145](https://github.com/visulima/vis/issues/145)) ([23f5391](https://github.com/visulima/vis/commit/23f5391cf38011ee141dbeba0cc353f39a1e93ca))
* **task-runner:** separate the identity fields in the command hash ([#143](https://github.com/visulima/vis/issues/143)) ([e8b7404](https://github.com/visulima/vis/commit/e8b7404f1b75df67fed628f30318f27147e9a596))
* **vis:** apply the filter when adding a package with Yarn Berry ([#140](https://github.com/visulima/vis/issues/140)) ([a2b16bd](https://github.com/visulima/vis/commit/a2b16bd65e7ab5cda6edd3a80e1dd9d472c81f40))
* **vis:** run the unversioned bin when dlx pins an unscoped package on npm ([#141](https://github.com/visulima/vis/issues/141)) ([c175f84](https://github.com/visulima/vis/commit/c175f84801c96520599dffa05d614e05f48ace65))

### Miscellaneous Chores

* merge main back into next after the 6.8.0 release ([#137](https://github.com/visulima/vis/issues/137)) ([b30add6](https://github.com/visulima/vis/commit/b30add6ebc1086958aeb598e1b3ba73cac03fcf8))

### Code Refactoring

* **vis:** report native wrapper failures through one error type ([#147](https://github.com/visulima/vis/issues/147)) ([2955c43](https://github.com/visulima/vis/commit/2955c43984924b8401595fbdad351916ab9194b0))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.0.1-next.1
* **@visulima/task-runner:** upgraded to 3.0.5-next.1
* **@visulima/tui:** upgraded to 5.0.2-next.1

## @visulima/vis [7.0.0](https://github.com/visulima/vis/compare/@visulima/vis@6.7.0...@visulima/vis@7.0.0) (2026-11-21)

### ⚠ BREAKING CHANGES

* **secrets:** mask findings by default (#120)

### Features

* **secret-scanner:** add per-file rule overrides ([#122](https://github.com/visulima/vis/issues/122)) ([aaadd9b](https://github.com/visulima/vis/commit/aaadd9be5f23bd260d8dc5f0e0de9a275d7afa09))
* **secret-scanner:** auto-discover .secretlintignore files ([#121](https://github.com/visulima/vis/issues/121)) ([084b09e](https://github.com/visulima/vis/commit/084b09eeb7452af85d41918b747955de97af7654))
* **secret-scanner:** scope allow markers to rule ids ([#124](https://github.com/visulima/vis/issues/124)) ([6c2df64](https://github.com/visulima/vis/commit/6c2df64f501592fe81c3ed4592a609a553bc265c))
* **secrets:** add opt-in scan profiling ([#125](https://github.com/visulima/vis/issues/125)) ([e303a83](https://github.com/visulima/vis/commit/e303a83e8505746098673816850da75f17f43682))
* **secrets:** emit GitHub Actions annotations ([#126](https://github.com/visulima/vis/issues/126)) ([04a6be9](https://github.com/visulima/vis/commit/04a6be9a63b2b6386a55296f2664d0cadf3d9d64))
* **secrets:** mask findings by default ([#120](https://github.com/visulima/vis/issues/120)) ([13581c2](https://github.com/visulima/vis/commit/13581c292b6177604522a09599c627a1f42cdb83))
* **vis:** add masked working-tree secret rewrites ([#131](https://github.com/visulima/vis/issues/131)) ([f4d4964](https://github.com/visulima/vis/commit/f4d4964105beb9d2a98aa3ae253b2c08444ced31))
* **vis:** answer the plain vis list natively ([#117](https://github.com/visulima/vis/issues/117)) ([cfc7f1b](https://github.com/visulima/vis/commit/cfc7f1b7f98a91c5448e05cda4c8d57f13ab43db))
* **vis:** answer vis clean natively for the plain and dry-run shapes ([15211e8](https://github.com/visulima/vis/commit/15211e8bc64f13c4215df3067b29031b082c9bda))
* **vis:** link the native binary as the vis command on install ([#103](https://github.com/visulima/vis/issues/103)) ([afcf849](https://github.com/visulima/vis/commit/afcf84957980a19cb8ba35b34706512d73fc1082))
* **vis:** native project names and graph for JS-only workspaces ([f8fb104](https://github.com/visulima/vis/commit/f8fb1040ab992eb1b5e60f9a38f3567b8c51be97))
* **vis:** port vis ignore to the native front-end ([24ccd56](https://github.com/visulima/vis/commit/24ccd564ea9097a4988d16db45cf9b8c41710b97))
* **vis:** read package.json script targets for JS-only projects natively ([f28a3b8](https://github.com/visulima/vis/commit/f28a3b834c47743ec58c6a503aff5ddda14bf1ea))
* **vis:** read vis.config as data in the native pm commands ([c470623](https://github.com/visulima/vis/commit/c470623749bc37332070750b73fdabab6881f44e))
* **vis:** run a plain npm, pnpm or bun install.backend pin natively ([#118](https://github.com/visulima/vis/issues/118)) ([b139087](https://github.com/visulima/vis/commit/b139087b08301bda03d95347a49aadb819dbfb3a))
* **vis:** scan piped input with secrets --stdin ([#123](https://github.com/visulima/vis/issues/123)) ([a14c35f](https://github.com/visulima/vis/commit/a14c35fac1462955a7e05ef66b6ae2bbe82d03bf))

### Bug Fixes

* **release:** patch the native loader's version comparison, not only its error message ([#151](https://github.com/visulima/vis/issues/151)) ([be73924](https://github.com/visulima/vis/commit/be7392497284c448224b0a18a9a59179923b1908))
* **vis:** address Qodo findings on the native list, clean and ignore paths ([#134](https://github.com/visulima/vis/issues/134)) ([1078fa9](https://github.com/visulima/vis/commit/1078fa9569e4a9a997578415c3ede405a7c981ed))
* **vis:** address Qodo review findings from PR [#105](https://github.com/visulima/vis/issues/105) ([#132](https://github.com/visulima/vis/issues/132)) ([a02467e](https://github.com/visulima/vis/commit/a02467ecd20e468e52db93fa885d42807db30c17))
* **vis:** address the CodeRabbit review on the native launcher ([#107](https://github.com/visulima/vis/issues/107)) ([9227cbb](https://github.com/visulima/vis/commit/9227cbbd285cab295a97330d8037bf9e2950d468))
* **vis:** close the remaining native config gaps found in review ([a756c20](https://github.com/visulima/vis/commit/a756c20e02111369ec626852601e4eafc90a9d17))
* **vis:** compute the native root gate instead of trusting VIS_MONOREPO_ROOT ([#119](https://github.com/visulima/vis/issues/119)) ([5a2d4b5](https://github.com/visulima/vis/commit/5a2d4b5e4e0dd7e1692cf24aafefeffe4f4f74a0))
* **vis:** delegate native config handling for the cases Node resolves itself ([da75fdf](https://github.com/visulima/vis/commit/da75fdf007e4c017e949c589598c0b64fedc418c))
* **vis:** detect the registry's listening line in a large output chunk ([8dce751](https://github.com/visulima/vis/commit/8dce751ad722d5686ff72ade0246666f178b48ab))
* **vis:** end the whole registry process tree in the install smoke on Windows ([#138](https://github.com/visulima/vis/issues/138)) ([2203f60](https://github.com/visulima/vis/commit/2203f6047d2ccf9fe94bc57fade9e2d512f42c09))
* **vis:** finish the native launcher hardening from PR [#105](https://github.com/visulima/vis/issues/105) review ([#106](https://github.com/visulima/vis/issues/106)) ([9432ceb](https://github.com/visulima/vis/commit/9432ceb309f3eedf0717f87e6b43c6d459a9372e))
* **vis:** give the smoke registry long enough to start on a cold runner ([#110](https://github.com/visulima/vis/issues/110)) ([1f813e6](https://github.com/visulima/vis/commit/1f813e6561b69addf0068a9dfec3553c0d906a9a))
* **vis:** keep native ignore fallbacks lossless, gate its launcher route, write atomically ([c4cf57f](https://github.com/visulima/vis/commit/c4cf57fe0b71a4ecbb53d90e792291c9c2959178))
* **vis:** match Node for bare pnpm pins and workspace-root verbs ([#133](https://github.com/visulima/vis/issues/133)) ([d2911df](https://github.com/visulima/vis/commit/d2911df786287831e9b72b07705d6431b56dde8b))
* **vis:** refuse to replace a read-only ignore file on native write ([c2f9d10](https://github.com/visulima/vis/commit/c2f9d10d1585cbfc6d3c79027d06a9c1e05015e0))
* **vis:** stop npm add from treating the package as a workspace name ([#139](https://github.com/visulima/vis/issues/139)) ([4775a81](https://github.com/visulima/vis/commit/4775a8128f5533f0cdf9c1e996daf614a39b1bf3))

### Styles

* **vis:** fix lint in the ignore route test ([d76c879](https://github.com/visulima/vis/commit/d76c8799bbd2e026168abb1cc8abd31dc7f882ee))
* **vis:** match the repo's TOML array spacing for serde_json features ([420f9bd](https://github.com/visulima/vis/commit/420f9bd0a4453d0f8b2f886afa85170e7708a218))
* **vis:** use block bodies in the project-graph parity test ([0794c27](https://github.com/visulima/vis/commit/0794c271cb00eeb5c7049047b953d30676d40ccb))

### Code Refactoring

* **native:** move task-runner, secret-scanner and package-manager logic into napi-free core crates ([#102](https://github.com/visulima/vis/issues/102)) ([8440280](https://github.com/visulima/vis/commit/84402805dc753dfd501ff92e6f6eff82bc008ae5))
* **vis:** drop a doc comment that restated its type ([733b677](https://github.com/visulima/vis/commit/733b6778def7cdb9786e60fe5ffe05db6b76ab7d))
* **vis:** drop enum variant docs that restate their names ([f2b810c](https://github.com/visulima/vis/commit/f2b810cda3f01486bdf4d79b00e0759ea107271d))
* **vis:** split the per-command launcher routing out of routesToNative ([#128](https://github.com/visulima/vis/issues/128)) ([4cc5313](https://github.com/visulima/vis/commit/4cc5313b9199a38a97ccf25aa0015414660fbf48))

### Tests

* **vis:** cover the graph's own name checks and pin the fixture count ([a0d5329](https://github.com/visulima/vis/commit/a0d53290dd117e7b8d98cac92981b1bfea0ac27d))
* **vis:** fail the install smoke when a package manager named with --pm is missing ([#104](https://github.com/visulima/vis/issues/104)) ([120c2c6](https://github.com/visulima/vis/commit/120c2c6b6a1324454e1953b37005f5a1eaccf7e5))
* **vis:** give the list parity test's binary the entry and version a launcher passes ([#130](https://github.com/visulima/vis/issues/130)) ([d891c38](https://github.com/visulima/vis/commit/d891c384c8145538e82daead123a66e0e161ca50))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 3.0.0
* **@visulima/task-runner:** upgraded to 3.0.4

## @visulima/vis [6.8.0](https://github.com/visulima/vis/compare/@visulima/vis@6.7.0...@visulima/vis@6.8.0) (2026-11-20)

### Features

* **vis:** answer the plain vis list natively ([#117](https://github.com/visulima/vis/issues/117)) ([cfc7f1b](https://github.com/visulima/vis/commit/cfc7f1b7f98a91c5448e05cda4c8d57f13ab43db))
* **vis:** answer vis clean natively for the plain and dry-run shapes ([15211e8](https://github.com/visulima/vis/commit/15211e8bc64f13c4215df3067b29031b082c9bda))
* **vis:** link the native binary as the vis command on install ([#103](https://github.com/visulima/vis/issues/103)) ([afcf849](https://github.com/visulima/vis/commit/afcf84957980a19cb8ba35b34706512d73fc1082))
* **vis:** native project names and graph for JS-only workspaces ([f8fb104](https://github.com/visulima/vis/commit/f8fb1040ab992eb1b5e60f9a38f3567b8c51be97))
* **vis:** port vis ignore to the native front-end ([24ccd56](https://github.com/visulima/vis/commit/24ccd564ea9097a4988d16db45cf9b8c41710b97))
* **vis:** read package.json script targets for JS-only projects natively ([f28a3b8](https://github.com/visulima/vis/commit/f28a3b834c47743ec58c6a503aff5ddda14bf1ea))
* **vis:** read vis.config as data in the native pm commands ([c470623](https://github.com/visulima/vis/commit/c470623749bc37332070750b73fdabab6881f44e))
* **vis:** run a plain npm, pnpm or bun install.backend pin natively ([#118](https://github.com/visulima/vis/issues/118)) ([b139087](https://github.com/visulima/vis/commit/b139087b08301bda03d95347a49aadb819dbfb3a))

### Bug Fixes

* **vis:** address Qodo findings on the native list, clean and ignore paths ([#134](https://github.com/visulima/vis/issues/134)) ([1078fa9](https://github.com/visulima/vis/commit/1078fa9569e4a9a997578415c3ede405a7c981ed))
* **vis:** address Qodo review findings from PR [#105](https://github.com/visulima/vis/issues/105) ([#132](https://github.com/visulima/vis/issues/132)) ([a02467e](https://github.com/visulima/vis/commit/a02467ecd20e468e52db93fa885d42807db30c17))
* **vis:** address the CodeRabbit review on the native launcher ([#107](https://github.com/visulima/vis/issues/107)) ([9227cbb](https://github.com/visulima/vis/commit/9227cbbd285cab295a97330d8037bf9e2950d468))
* **vis:** close the remaining native config gaps found in review ([a756c20](https://github.com/visulima/vis/commit/a756c20e02111369ec626852601e4eafc90a9d17))
* **vis:** compute the native root gate instead of trusting VIS_MONOREPO_ROOT ([#119](https://github.com/visulima/vis/issues/119)) ([5a2d4b5](https://github.com/visulima/vis/commit/5a2d4b5e4e0dd7e1692cf24aafefeffe4f4f74a0))
* **vis:** delegate native config handling for the cases Node resolves itself ([da75fdf](https://github.com/visulima/vis/commit/da75fdf007e4c017e949c589598c0b64fedc418c))
* **vis:** detect the registry's listening line in a large output chunk ([8dce751](https://github.com/visulima/vis/commit/8dce751ad722d5686ff72ade0246666f178b48ab))
* **vis:** finish the native launcher hardening from PR [#105](https://github.com/visulima/vis/issues/105) review ([#106](https://github.com/visulima/vis/issues/106)) ([9432ceb](https://github.com/visulima/vis/commit/9432ceb309f3eedf0717f87e6b43c6d459a9372e))
* **vis:** give the smoke registry long enough to start on a cold runner ([#110](https://github.com/visulima/vis/issues/110)) ([1f813e6](https://github.com/visulima/vis/commit/1f813e6561b69addf0068a9dfec3553c0d906a9a))
* **vis:** keep native ignore fallbacks lossless, gate its launcher route, write atomically ([c4cf57f](https://github.com/visulima/vis/commit/c4cf57fe0b71a4ecbb53d90e792291c9c2959178))
* **vis:** match Node for bare pnpm pins and workspace-root verbs ([#133](https://github.com/visulima/vis/issues/133)) ([d2911df](https://github.com/visulima/vis/commit/d2911df786287831e9b72b07705d6431b56dde8b))
* **vis:** refuse to replace a read-only ignore file on native write ([c2f9d10](https://github.com/visulima/vis/commit/c2f9d10d1585cbfc6d3c79027d06a9c1e05015e0))

### Styles

* **vis:** fix lint in the ignore route test ([d76c879](https://github.com/visulima/vis/commit/d76c8799bbd2e026168abb1cc8abd31dc7f882ee))
* **vis:** match the repo's TOML array spacing for serde_json features ([420f9bd](https://github.com/visulima/vis/commit/420f9bd0a4453d0f8b2f886afa85170e7708a218))
* **vis:** use block bodies in the project-graph parity test ([0794c27](https://github.com/visulima/vis/commit/0794c271cb00eeb5c7049047b953d30676d40ccb))

### Code Refactoring

* **native:** move task-runner, secret-scanner and package-manager logic into napi-free core crates ([#102](https://github.com/visulima/vis/issues/102)) ([8440280](https://github.com/visulima/vis/commit/84402805dc753dfd501ff92e6f6eff82bc008ae5))
* **vis:** drop a doc comment that restated its type ([733b677](https://github.com/visulima/vis/commit/733b6778def7cdb9786e60fe5ffe05db6b76ab7d))
* **vis:** drop enum variant docs that restate their names ([f2b810c](https://github.com/visulima/vis/commit/f2b810cda3f01486bdf4d79b00e0759ea107271d))
* **vis:** split the per-command launcher routing out of routesToNative ([#128](https://github.com/visulima/vis/issues/128)) ([4cc5313](https://github.com/visulima/vis/commit/4cc5313b9199a38a97ccf25aa0015414660fbf48))

### Tests

* **vis:** cover the graph's own name checks and pin the fixture count ([a0d5329](https://github.com/visulima/vis/commit/a0d53290dd117e7b8d98cac92981b1bfea0ac27d))
* **vis:** fail the install smoke when a package manager named with --pm is missing ([#104](https://github.com/visulima/vis/issues/104)) ([120c2c6](https://github.com/visulima/vis/commit/120c2c6b6a1324454e1953b37005f5a1eaccf7e5))
* **vis:** give the list parity test's binary the entry and version a launcher passes ([#130](https://github.com/visulima/vis/issues/130)) ([d891c38](https://github.com/visulima/vis/commit/d891c384c8145538e82daead123a66e0e161ca50))

## @visulima/vis [6.7.0](https://github.com/visulima/vis/compare/@visulima/vis@6.6.1...@visulima/vis@6.7.0) (2026-11-17)

### Features

* **vis-cli:** answer help, completion and unknown commands natively ([#101](https://github.com/visulima/vis/issues/101)) ([fa62ab8](https://github.com/visulima/vis/commit/fa62ab85a4b838ab6f6aa6bf72fde8949c708d4a))

## @visulima/vis [6.6.1](https://github.com/visulima/vis/compare/@visulima/vis@6.6.0...@visulima/vis@6.6.1) (2026-11-17)

### Performance Improvements

* **vis:** run git hooks through the native binary ([#100](https://github.com/visulima/vis/issues/100)) ([9036a34](https://github.com/visulima/vis/commit/9036a343c8d5470217bc2fd76939cedb1da46807))

## @visulima/vis [6.6.0](https://github.com/visulima/vis/compare/@visulima/vis@6.5.4...@visulima/vis@6.6.0) (2026-11-04)

### Features

* **vis:** staged dependsOn and root script forwarding ([#92](https://github.com/visulima/vis/issues/92)) ([8627e61](https://github.com/visulima/vis/commit/8627e6193bb7feb9dc659d788e690805d0715a95))

## @visulima/vis [6.5.4](https://github.com/visulima/vis/compare/@visulima/vis@6.5.3...@visulima/vis@6.5.4) (2026-11-04)

### Bug Fixes

* **vis:** never release against an unpublished workspace dependency ([#88](https://github.com/visulima/vis/issues/88)) ([cdf088a](https://github.com/visulima/vis/commit/cdf088a190d6b149ca8860b80786505e7e871ef7))
* **vis:** release every package a commit changes, not only the scope's ([#89](https://github.com/visulima/vis/issues/89)) ([95671f1](https://github.com/visulima/vis/commit/95671f19b7950a831f6094e61e77a352df1fa7ab))

## @visulima/vis [6.5.3](https://github.com/visulima/vis/compare/@visulima/vis@6.5.2...@visulima/vis@6.5.3) (2026-11-03)

### Bug Fixes

* **vis:** address review on stranded release recovery ([#86](https://github.com/visulima/vis/issues/86)) ([c7c0302](https://github.com/visulima/vis/commit/c7c0302c5d44ca3cf0e14dc03da6f0336da0c08b))

### Miscellaneous Chores

* **vis:** add the blank line the lint rule requires ([#87](https://github.com/visulima/vis/issues/87)) ([4b0e33f](https://github.com/visulima/vis/commit/4b0e33f00f25f8f49c3b22fccfee2f6bc2b429bf))

## @visulima/vis [6.5.2](https://github.com/visulima/vis/compare/@visulima/vis@6.5.1...@visulima/vis@6.5.2) (2026-11-03)

### Bug Fixes

* **vis:** release versions a release commit set but never published ([#85](https://github.com/visulima/vis/issues/85)) ([839d9ae](https://github.com/visulima/vis/commit/839d9aead60f16f22627ac067ac3570bb40b675f))

## @visulima/vis [6.5.1](https://github.com/visulima/vis/compare/@visulima/vis@6.5.0...@visulima/vis@6.5.1) (2026-11-03)

### Bug Fixes

* **vis:** fail release when npm cannot do trusted publishing ([#84](https://github.com/visulima/vis/issues/84)) ([b88a085](https://github.com/visulima/vis/commit/b88a0852d9aee4c057a8c5455c3ee7b0a0982b11))

### Miscellaneous Chores

* **vis:** make prettier --check pass ([#83](https://github.com/visulima/vis/issues/83)) ([64cd5f5](https://github.com/visulima/vis/commit/64cd5f5ee7c41d0ca2ee17ca2979eee935b879b3))

## @visulima/vis [6.5.0](https://github.com/visulima/vis/compare/@visulima/vis@6.4.4...@visulima/vis@6.5.0) (2026-11-03)

### Features

* **secret-scanner:** gitleaks parity (decoding, archives, composite rules, history fixes) ([#82](https://github.com/visulima/vis/issues/82)) ([69cf04a](https://github.com/visulima/vis/commit/69cf04a8f450e2052d7250a6d42ca0966ee98190))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 2.1.0

## @visulima/vis [6.4.4](https://github.com/visulima/vis/compare/@visulima/vis@6.4.3...@visulima/vis@6.4.4) (2026-11-03)

### Bug Fixes

* **vis:** discover a root project.json and name the failed nvm check ([#81](https://github.com/visulima/vis/issues/81)) ([6c47e7d](https://github.com/visulima/vis/commit/6c47e7dff965a2ebfceb040afb1b067e389711ce))


### Dependencies

* **@visulima/task-runner:** upgraded to 3.0.3

## @visulima/vis [6.4.3](https://github.com/visulima/vis/compare/@visulima/vis@6.4.2...@visulima/vis@6.4.3) (2026-11-03)

### Bug Fixes

* **release:** scope the git-tag current version to the active channel ([#75](https://github.com/visulima/vis/issues/75)) ([90eacb7](https://github.com/visulima/vis/commit/90eacb790cd9e1c5df902cc20a87eba139b5301e))

## @visulima/vis [6.4.2](https://github.com/visulima/vis/compare/@visulima/vis@6.4.1...@visulima/vis@6.4.2) (2026-11-01)

### Bug Fixes

* **deps:** update dependency body-parser@<1.20.6 to ^1.20.9 [security] ([#73](https://github.com/visulima/vis/issues/73)) ([ace09b5](https://github.com/visulima/vis/commit/ace09b538e396c4f6c499751cd8160b327fe68ef))

## @visulima/vis [6.4.1](https://github.com/visulima/vis/compare/@visulima/vis@6.4.0...@visulima/vis@6.4.1) (2026-10-30)

### Bug Fixes

* **vis:** print per-package results and warnings in release ci ([#72](https://github.com/visulima/vis/issues/72)) ([7e017f7](https://github.com/visulima/vis/commit/7e017f72be56f4ceb7dfc9d3e35460f5d2b3ce5c))

## @visulima/vis [6.4.0](https://github.com/visulima/vis/compare/@visulima/vis@6.3.0...@visulima/vis@6.4.0) (2026-10-29)

### Features

* **vis:** source tags, rebase-retry push, one branch push per run, lockfile check ([#71](https://github.com/visulima/vis/issues/71)) ([b8431b1](https://github.com/visulima/vis/commit/b8431b17e5ca3def62347ad1358adcae639530f7))

## @visulima/vis [6.3.0](https://github.com/visulima/vis/compare/@visulima/vis@6.2.0...@visulima/vis@6.3.0) (2026-10-29)

### Features

* **vis:** keep internal dependency ranges that still satisfy ([#70](https://github.com/visulima/vis/issues/70)) ([7150403](https://github.com/visulima/vis/commit/715040313c28ef806d63b383c64a8ed18fc75296))
* **vis:** list every released package in success-walk comments ([#69](https://github.com/visulima/vis/issues/69)) ([3405e8c](https://github.com/visulima/vis/commit/3405e8c54688ece21b5fde8a970b6f0f29bd666c))

## @visulima/vis [6.2.0](https://github.com/visulima/vis/compare/@visulima/vis@6.1.5...@visulima/vis@6.2.0) (2026-10-29)

### Features

* **vis:** recover versions a failed publish left behind ([#66](https://github.com/visulima/vis/issues/66)) ([745e2d8](https://github.com/visulima/vis/commit/745e2d885c98ca5999d2120a1d0b3eeff5fc43de))

### Bug Fixes

* **vis:** write one generated change file per package ([#68](https://github.com/visulima/vis/issues/68)) ([16cc461](https://github.com/visulima/vis/commit/16cc4618d2a1788750d913882c7cc348fa244410))

## @visulima/vis [6.1.5](https://github.com/visulima/vis/compare/@visulima/vis@6.1.4...@visulima/vis@6.1.5) (2026-10-29)

### Bug Fixes

* **vis:** graduate prerelease versions to their base on channel promotion ([#64](https://github.com/visulima/vis/issues/64)) ([51dd022](https://github.com/visulima/vis/commit/51dd022e0a475588796403517b8bae5f4b902690))
* **vis:** release breaking changes under ignored types and parse comma scopes ([#65](https://github.com/visulima/vis/issues/65)) ([3beed52](https://github.com/visulima/vis/commit/3beed52851a5197558226a6a57682c64dac82aba))

## @visulima/vis [6.1.4](https://github.com/visulima/vis/compare/@visulima/vis@6.1.3...@visulima/vis@6.1.4) (2026-10-27)

### Bug Fixes

* **deps:** bump npm and rust dependencies ([#33](https://github.com/visulima/vis/issues/33)) ([bb0d78e](https://github.com/visulima/vis/commit/bb0d78e0f7d55608761a24c21e445bf9fff707ab))
* **deps:** update dependency @vitest/mocker@>=2.1.0 <4.1.11 to ^4.1.12 [security] ([#44](https://github.com/visulima/vis/issues/44)) ([7e1f9d2](https://github.com/visulima/vis/commit/7e1f9d2008f89d0bdcf4e46eefcd2f9293929dbe))
* harden cache resilience and support external task inputs ([#38](https://github.com/visulima/vis/issues/38)) ([92c7907](https://github.com/visulima/vis/commit/92c7907a39b6e70f3b85b4a49d10fcd1fcb2e019))
* **vis:** keep the CI log alive when the runner stops draining stdout ([#36](https://github.com/visulima/vis/issues/36)) ([957fb70](https://github.com/visulima/vis/commit/957fb70067c8af58f81bad174d978befde461e25))
* **vis:** resolve issues 49-57 across graph, discovery, colour, staged and hook migration ([#58](https://github.com/visulima/vis/issues/58)) ([2d64f0c](https://github.com/visulima/vis/commit/2d64f0cd2a7604ab31f65afb152b222b927f52a5))
* **vis:** stop config cache from dropping plugin hooks and going stale ([#37](https://github.com/visulima/vis/issues/37)) ([b59ffc0](https://github.com/visulima/vis/commit/b59ffc09dc4c0537e58da3bb78f74b8e2e952041))

### Tests

* **vis:** fuzz untrusted lockfile parsers ([#32](https://github.com/visulima/vis/issues/32)) ([c71b539](https://github.com/visulima/vis/commit/c71b5393948f24bd3d1607fa99591d8d02100f96))

### Build System

* **deps:** bump follow-redirects from 1.16.0 to 1.16.1 ([#41](https://github.com/visulima/vis/issues/41)) ([ce36a5d](https://github.com/visulima/vis/commit/ce36a5da6dfb7bc1432a9dd40f7820c56ca0dd05))


### Dependencies

* **@visulima/tui:** upgraded to 5.0.1
* **react:** 19.2.8 → 19.2.6

## @visulima/vis [6.1.3](https://github.com/visulima/vis/compare/@visulima/vis@6.1.2...@visulima/vis@6.1.3) (2026-10-17)

### Bug Fixes

* **vis:** tear down run services and report preflight errors ([#30](https://github.com/visulima/vis/issues/30)) ([80d5a91](https://github.com/visulima/vis/commit/80d5a91718a11ebedd7386b72c85e56568f37bb4))

## @visulima/vis [6.1.2](https://github.com/visulima/vis/compare/@visulima/vis@6.1.1...@visulima/vis@6.1.2) (2026-10-17)

### Bug Fixes

* **bench:** bump fixture express to 4.22.3 so path-to-regexp resolves patched ([#29](https://github.com/visulima/vis/issues/29)) ([ccb03ee](https://github.com/visulima/vis/commit/ccb03eecc172389d2f532f17af71493ca3c6e24b))

## @visulima/vis [6.1.1](https://github.com/visulima/vis/compare/@visulima/vis@6.1.0...@visulima/vis@6.1.1) (2026-10-17)

### Bug Fixes

* **vis:** export the dynamic output result type ([f4d74ac](https://github.com/visulima/vis/commit/f4d74acb7c638e0ce591fa7e27cb54d86e0b6dfb))
* **vis:** format the typosquats blocklist with the repo's JSON indent ([66c3029](https://github.com/visulima/vis/commit/66c3029601e10651a7efdc5e966b0c7ec56d9134))
* **vis:** sync typosquats blocklist ([2b703eb](https://github.com/visulima/vis/commit/2b703ebbdd15e8a398313dc98f00bf46fd15b810))
* **vis:** write the typosquats blocklist with four-space indent ([9e9e25a](https://github.com/visulima/vis/commit/9e9e25a32d5d07b42b04e335a2435d28945a68f2))

### Documentation

* **vis:** describe release note behaviour without external references ([5a58123](https://github.com/visulima/vis/commit/5a5812398159e5960f230bc6687c197d7c9957ce))
* **vis:** rewrap the per-package release commit comment ([0486063](https://github.com/visulima/vis/commit/0486063bff0f9fc83865273f8367fe6c87253ee8))

### Code Refactoring

* **vis:** drop unused snapshotVersion from snapshot publish deps ([eddde20](https://github.com/visulima/vis/commit/eddde203db8744ecc8ddf44f22d25d179ba53864))
* **vis:** extract config type groups ([e18eeb1](https://github.com/visulima/vis/commit/e18eeb15400e8c5bd20073637d9deb04cee7fcf0))
* **vis:** flatten run handler helpers into commands/run ([ba116df](https://github.com/visulima/vis/commit/ba116df2778f930170dcedaa2ba53803e3bc0758))
* **vis:** give release hook runner and publish types their own modules ([ab23740](https://github.com/visulima/vis/commit/ab23740aaec742d946f47c8cc91b20e1fe9d8d97))
* **vis:** import isGemVersionRbPath from ecosystems in its test ([0f9a984](https://github.com/visulima/vis/commit/0f9a984ad7a215e4ecc68de610cd0f59ac30d00c))
* **vis:** import run retry budget from its defining module ([2fb8b9b](https://github.com/visulima/vis/commit/2fb8b9b65fc00825195a49fb92534bc223e9096a))
* **vis:** move applyContext steps into their own modules ([7543484](https://github.com/visulima/vis/commit/754348492973522b39fb5340e583c8254bdfb0e7))
* **vis:** move buildContext loading steps into their own modules ([ffa64a8](https://github.com/visulima/vis/commit/ffa64a8712dd7db643dfbbdde75ddf9c72519cd7))
* **vis:** move catalog composite parser ([4c33f47](https://github.com/visulima/vis/commit/4c33f471b685148130f7b1a8ae90efdec3a7847e))
* **vis:** move config type parts into types directory ([e79a50e](https://github.com/visulima/vis/commit/e79a50e3e124a961de2aa46b39cd816c0e581646))
* **vis:** move detectJsonIndent out of the bun catalog module ([0c0ef7d](https://github.com/visulima/vis/commit/0c0ef7d6160b294671526c3d2cd39897b3bda66e))
* **vis:** move run argument, initial task and graph setup out of execute ([42a88ee](https://github.com/visulima/vis/commit/42a88ee39d3d4402d2140a8d47f805c071d5ae0c))
* **vis:** move run handler helpers ([cb94e15](https://github.com/visulima/vis/commit/cb94e1586ec8da6b72f67e84ea1ede84bcc3029d))
* **vis:** move run preflight, remote cache, dry-run and reporting out of execute ([404d388](https://github.com/visulima/vis/commit/404d3880d3ad7fca64539e3655c3a036905f3f72))
* **vis:** move run service wiring out of execute ([6759a11](https://github.com/visulima/vis/commit/6759a11619030cd6f0d45dff565f4a09cc6feb3e))
* **vis:** move run task construction out of execute ([24d600d](https://github.com/visulima/vis/commit/24d600d05382ea090b2b13bfe1983ce18aa05104))
* **vis:** move the security, policy and update config sections out of types.ts ([23379d3](https://github.com/visulima/vis/commit/23379d3cc833254fe24a6092a4256bcf6a2bf9cb))
* **vis:** reduce cache why/verify complexity ([eddea62](https://github.com/visulima/vis/commit/eddea6252564f0ff3b5a0fac03d8602bc0bcc8eb))
* **vis:** reduce runSnapshot complexity ([80fdcb7](https://github.com/visulima/vis/commit/80fdcb720f39ed63f858d1b20f8dc40ce83122b7))
* **vis:** split cache and snapshot helpers ([15efc74](https://github.com/visulima/vis/commit/15efc747799331721de89b9d38e681e3a8d4af56))
* **vis:** split cache command handler into per-subcommand modules ([790f47f](https://github.com/visulima/vis/commit/790f47f609ab8f1ca0ad2bf33f628afc1df79f3e))
* **vis:** split catalog helpers ([7e319b6](https://github.com/visulima/vis/commit/7e319b65a1016ec3d5941288a2bd0039319e16b7))
* **vis:** split publishContext into publish stages ([1812426](https://github.com/visulima/vis/commit/18124268a76bf33d2e96036200a9cdd6ed19adbd))
* **vis:** split release orchestrator ([c5eec08](https://github.com/visulima/vis/commit/c5eec085da36f698f831422e800de57fc94cfbc3))
* **vis:** split run runtime, interactive and static execution out of execute ([1ff7c9d](https://github.com/visulima/vis/commit/1ff7c9d336663c554c861932ddd154e37abb2303))
* **vis:** split run target and project selection out of execute ([eb53369](https://github.com/visulima/vis/commit/eb53369b19ae5c2fb6cdcf1d3a253cbd150ee90d))

## @visulima/vis [6.1.0](https://github.com/visulima/vis/compare/@visulima/vis@6.0.1...@visulima/vis@6.1.0) (2026-10-17)

### Features

* **vis:** flag doubled vite and vitest, check devEngines pins ([a47185d](https://github.com/visulima/vis/commit/a47185d00a58d665abb38f7744145034fa5bc661))
* **vis:** scaffold editor and agent files from init, opt out of agent files in create ([be5afeb](https://github.com/visulima/vis/commit/be5afebf0fd3fc9c7867477ab0cf7d0a7189e93b))

### Tests

* **vis:** cover GitLab, Bitbucket and self-hosted GitLab remote template forms ([8b832c9](https://github.com/visulima/vis/commit/8b832c995ab7bd04afa365625d87af7e511c554d)), closes [#ref](https://github.com/visulima/vis/issues/ref)

## @visulima/vis [6.0.1](https://github.com/visulima/vis/compare/@visulima/vis@6.0.0...@visulima/vis@6.0.1) (2026-10-16)

### Bug Fixes

* **ci:** resolve benches from the repo root and retry watcher writes ([5f2a7cd](https://github.com/visulima/vis/commit/5f2a7cda132bb624ac35ec4bc5230632530630fa))
* **deps:** resolve audit findings in the benchmark fixtures ([aeec812](https://github.com/visulima/vis/commit/aeec812ff72973bea1d21f32775488388a1a7269))
* **deps:** update dependency drizzle-orm to ^0.45.0 [security] ([7531967](https://github.com/visulima/vis/commit/7531967d48d9d4dbbdd15081a37db98577dfdedf))
* **deps:** update dependency express to v4.20.0 [security] ([adbd076](https://github.com/visulima/vis/commit/adbd0768099f510ae43a341177b11d045b500c1b))
* **deps:** update dependency next to v16.3.8 [security] ([bc83b50](https://github.com/visulima/vis/commit/bc83b508f863d0b565597c98dedea1e244eb3e93))
* **deps:** update dependency next-auth to v5.0.0-beta.32 [security] ([9bb3876](https://github.com/visulima/vis/commit/9bb38767f93273c97c8404fd0b28b8b8eae83f84))
* **deps:** update dependency postcss to v8.5.23 [security] ([bc4caac](https://github.com/visulima/vis/commit/bc4caace200682ac40b26e90193fe49394437544))
* **vis:** satisfy arrow-body lint rule in pm-runner ([818a47d](https://github.com/visulima/vis/commit/818a47d67148c4957543d60049f287064739afe3))

### Reverts

* Revert "style(vis): format pm-runner to match prettier" ([beff276](https://github.com/visulima/vis/commit/beff276e3d3aaa90610a718d6724529511ca8362))

### Styles

* **vis:** format pm-runner to match prettier ([b6d57d6](https://github.com/visulima/vis/commit/b6d57d65fea5331c32b0e61aae42088e85bbe777))

### Miscellaneous Chores

* **deps:** merge renovate branch npm-drizzle-orm-vulnerability ([59de3b6](https://github.com/visulima/vis/commit/59de3b65acd9fd45574da4b5aa13a4ede87e83e2))
* **deps:** merge renovate branch npm-next-auth-vulnerability ([2e94a35](https://github.com/visulima/vis/commit/2e94a3564a67f5ac571f0293730399498a66db89))
* **deps:** merge renovate branch npm-next-vulnerability ([7fbd4f6](https://github.com/visulima/vis/commit/7fbd4f692ade178a5c94cd044ccef198ac115787))
* **deps:** merge renovate branch npm-postcss-vulnerability ([e41310d](https://github.com/visulima/vis/commit/e41310d64d94593cb7f476b4b9b50aab4f90db40))
* point package repository urls at visulima/vis ([8f43d61](https://github.com/visulima/vis/commit/8f43d618694dde94f06867ee6155315714238b1c))

### Tests

* **vis:** skip cerebro env scan when its source is absent ([b3d3587](https://github.com/visulima/vis/commit/b3d35870c5c5552ab70c4fdd4128e433993ba3e3))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 2.0.2

## @visulima/vis [6.0.0](https://github.com/visulima/visulima/compare/@visulima/vis@5.0.0...@visulima/vis@6.0.0) (2026-10-15)

### ⚠ BREAKING CHANGES

* Deno is no longer a supported runtime or package manager.
vis targets node/bun runtimes and aube/npm/pnpm/yarn package managers; the
deno-lint/deno-fmt adapters and deno inference targets are removed.

* fix: resolve eslint errors after deno removal

- vis: use a block body for applyIgnoreScripts (arrow-body-style)
- is-ansi-color-supported: drop stale eslint-disable directives and
  replace the raw-release if/else with a ternary (unicorn/prefer-ternary)

* docs(cron-parser): remove remaining deno runtime mentions

These doc/config files arrived with main's dialect-gating commit after this
branch's base, so they still listed Deno as a supported runtime.

* feat!: remove deno runtime and tooling support

Deno is being wound down: Cloudflare is acquiring the Deno team, the runtime
gets one more year of monthly maintenance before development ends, and Deno
Deploy shuts down. Drop Deno as a supported runtime, package manager, and
lint/fmt/inference target across the monorepo.

- vis: remove the deno runtime path, deno-lint/deno-fmt adapters, the
  deno.json inference detector, Deno PM handling (TypeScript + Rust native
  resolver), and the devcontainer deno mount; regenerate the JSON schemas.
- libraries: drop Deno runtime detection from cerebro, ono,
  is-ansi-color-supported, and task-runner command parsing; remove Deno
  wording from package docs and READMEs.
- delete the examples/deno directories (ono, pail, storage) and Deno docs.
- keep JSR publishing (registry usable from Node), license/attribution
  comments, the secret-scanner Deno-token rule, and the historical RFCs.
* Deno is no longer a supported runtime or package manager.
vis targets node/bun runtimes and aube/npm/pnpm/yarn package managers; the
deno-lint/deno-fmt adapters and deno inference targets are removed.

* fix: resolve eslint errors after deno removal

- vis: use a block body for applyIgnoreScripts (arrow-body-style)
- is-ansi-color-supported: drop stale eslint-disable directives and
  replace the raw-release if/else with a ternary (unicorn/prefer-ternary)

* chore(vis): tidy deno-removal leftovers from review

* fix(vis): drop unused logger from x handler, restore bun typing

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs: add migration notes for removed deno exports

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(vis): warn on stale adapter ids and deno-only projects

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* refactor(vis): derive runtime ids and reuse bun detection

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* refactor(vis): drop jsr deno option and deno auth reference

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): restore runtime id schema description

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* refactor(vis): remove jsr publishing support

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(bytes): port @std/bytes helpers back in

Carries the Uint8Array helpers from @std/bytes@1.0.6 (MIT, Copyright the Deno authors)
into src/std-bytes.ts and re-exports them from the package entry. Keeps the public API that
the Deno-removal commit dropped, without the jsr: devDependency. Docs and AGENTS notes are
restored to describe the ported functions.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(bytes): attribute ported @std/bytes source

The license file still listed @jsr/std__bytes as a bundled dependency.
Replace it with the MIT notice for the ported src/std-bytes.ts, placed outside
the generated dependency blocks.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(cron-parser): keep reviewed docs and 1.1.0 version

The rebase onto the remote branch dropped the reviewed dialect sentence in the README and
the installation table row, and the release commit's 1.1.0 version bump.

### Features

* remove deno runtime and tooling support ([#973](https://github.com/visulima/visulima/issues/973)) ([26fada1](https://github.com/visulima/visulima/commit/26fada1ac04731cba9db8f74fe20849c0a15db74))

## @visulima/vis [5.0.0](https://github.com/visulima/visulima/compare/@visulima/vis@4.3.1...@visulima/vis@5.0.0) (2026-10-14)

### ⚠ BREAKING CHANGES

* **vis:** vis run <target> now exits 1 when no project defines the
target. Scripts that relied on the silent exit 0 must pass --if-present.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* feat(task-runner): add tracker kind to trace key

The trace key now includes which mechanism observed the file accesses:
seccomp, strace, interpose, iat or preload. The same workspace traced on
Linux and macOS can no longer produce the same key for different
observations.

Upgrade notes:
- Traced entries written after this change are keyed on the new digest.
  Entries written before it stay reachable through the task index and
  are validated against their files as before, so there is no forced
  miss on upgrade.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(task-runner): fall back to declared hash

A traced task whose tracker observed no workspace access was never
cached. That left targets which declare inputs uncached on hosts without
a working tracker. When the target declares inputs, such a run is now
keyed on its declared hash instead. Targets without inputs keep the
previous behaviour: no cache entry and a warning.

The declared hash is computed only when the tracker is empty, so traced
runs that observe files do no extra hashing. A fallback entry is stored
without a fingerprint, and the next run validates it by recomputing the
declared hash. A changed hash is reported as declared-changed. The task
result and the run summary record hashSource: "declared-fallback".

Upgrade notes:
- Existing entries are unchanged. Only runs that observe no workspace
  access, for targets that declare inputs, gain a cache entry.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(vis): show declared-fallback key in cache why

cache why and cache hash now say when a traced run was keyed on its
declared hash, and the JSON output carries hashSource. The vis config
schema is regenerated for the updated autoFingerprint description.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): describe declared fallback and trace key

The caching guide and configuration reference now explain when an empty
trace is keyed on the declared hash, how a trace key is built, and what
cache why reports. The RFC marks G1-B and G4 done.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(task-runner): describe declared fallback for empty traces

The empty-fingerprint section now explains both outcomes: a target that
declares inputs is keyed on its declared hash, and one that does not is
left uncached with a warning.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): correct trace caching claim in why-vis

A run the tracker cannot observe is keyed on its declared inputs when
the target declares them. It is not cached otherwise.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(task-runner): parse top-level && chains

Add splitCompoundCommand, a quote-aware splitter that cuts a shell
command on top-level && only. Anything it does not model (;, ||, a
background &, subshells, command substitution, heredocs, comments,
empty segments, cd/export/source/set/trap/exec and VAR=value prefixes)
leaves the whole command unsplit and reports why.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* feat(task-runner): add splitCompound segment chains

Add the splitCompound target option. A declared-mode target whose
* **vis:** `vis run` with --filter, --query or --tag that selects no
project now exits 1. Scripts that relied on the silent exit 0 must pass
--if-present.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* test(vis): keep empty --affected results exit 0

Pins the behaviour the empty-selection fix must not change: when a --tag
selects a project that --affected then excludes, the run prints "No
projects affected by the changes." and returns. A mutation that throws
there fails the test.

The fixture repo runs with GIT_* variables cleared, so it cannot act on
the repository that a git hook is committing.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): let ci and affected opt out of empty runs

vis run now fails when a target, --query or tag selects no projects, and
vis ci / vis affected hand their --query to it. A job whose query can
legitimately match nothing had no way to say so. Add --if-present to both
and forward it to vis run.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(task-runner): match excludes inside the workspace

The tracker tested its exclude patterns (/dev/, /tmp/, /etc/, ...) against
the absolute path before checking containment. A workspace under any of
those directory names, such as ~/dev/project or a /tmp CI checkout,
recorded no accesses at all on the strace, seccomp, interpose and IAT
paths, so traced caching never engaged. The Windows IAT check was also a
lowercase startsWith without a separator boundary, so a workspace /ws/app
accepted /ws/app-other.

Every path now goes through resolveAccessPath: containment first, then the
patterns against the path inside the workspace.

Upgrade notes: traced targets in a workspace under a dev, tmp or etc
directory now cache where they previously never did. The IAT path no longer
accepts sibling directories that share the workspace prefix.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(task-runner): key unset env names apart from empty ones

A traced key recorded an unset name and an empty value the same way, so a
name that went from unset to "" hit a stale entry. An unset name now keys
differently from an empty one, using the same presence scheme as the
declared hasher.

validate takes the env to check against. It defaults to process.env, so
existing callers see no change; the next commit passes the child env.

Upgrade notes: traced entries that key an env name miss once after
upgrading, because the stored env key format changed.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(task-runner): key traced runs on the child env

A traced run keyed the parent's env values, so a value the child receives
from another source (an envFile, service env, VIS_ARG_* or a per-target env)
was not in the key, and changing it left a stale hit.

The key now reads the names it covers from the resolved child env
(TaskRunnerContext.resolveChildEnv). A name the clean policy hides hashes as
unset. Validation reads the same env, so a hit needs the values the child
will see. Untracked names stay out of the key, and the key does not cover
the whole environment.

The key also covers the command the run spawns. TaskRunnerContext.resolveCommand
supplies it, so caller-side arguments and shell wrapping change the key.
Without it the project target command is used, as before.

TaskRunnerContext.preTraceCheck runs on a cache miss before tracking. A
returned message fails the task with exit code 1; the child does not spawn
and nothing is cached.

Upgrade notes: a traced key changes when the spawned command differs from
the configured one. Traced entries that key an env name also miss once,
as in the previous commit.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): traced targets run the executor command

A traced target ran the raw project command. Forwarded arguments
(`vis run build -- --flag`) and `affectedFiles: "args"` paths never reached
the child, `${...}` tokens and a custom `shell` did not apply, and
`strictEnv` was not checked.

The executor and the traced run now share one resolver for the spawned
command, and one strict-env check that reads the child env the spawn gets.
Both spawn the same string, and the traced key hashes it, so the arguments
and affected files change the key.

Upgrade notes:
- Traced targets now receive forwarded arguments and `affectedFiles: "args"`
  paths. A traced run with these misses once, since the key includes them.
- Traced targets now run their configured command, with tokens expanded and
  any custom shell applied, as the executor does. They used to run the raw
  project command.
- `strictEnv` (flag or config) now fails a traced target that references an
  unset variable, before the child starts. A traced target that passed with
  an unset reference now fails.
- Traced keys hash the env values the child receives (see the task-runner
  commits), so traced targets with env names in the key miss once.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): document the traced key and strict env

The caching guide lists what a traced key covers: the spawned command and
the env values the child receives for the names the key covers. The run
guide says the strict-env check runs for traced targets too. The RFC
records the resolution and the gaps that remain: the declared hasher still
reads process.env for fingerprintEnv and envVars, and persistent targets and
the TUI retry spawn the raw command, so forwarded arguments do not reach them.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): persistent and retried tasks keep args

Persistent targets and a TUI retry spawned the raw override command, so
forwarded arguments, affectedFiles args and a custom shell were dropped
while the first attempt of the same task had them. Both now spawn the
command the executor and the traced run use.

Upgrade notes: vis run <persistent> -- <args> now passes the arguments to
the persistent command.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(task-runner): key declared env on the child env

The declared hasher read fingerprintEnv, envVars, env:// inputs,
autoEnvVars and framework names from the parent's process.env, but the
child also gets values from envFile layering, service env, task arguments
and per-target env. A cached target keyed on a variable only its env file
defines kept serving a stale hit after the file changed, and fingerprintEnv
wildcards never matched names the parent lacked.

The hasher takes a childEnv resolver, supplied from resolveChildEnv, and
keys and expands patterns against the environment the task will receive.
globalEnv is workspace-wide and still reads the parent's.

Upgrade notes: a declared target whose child sees a different value than
the parent for a keyed name gets one new key, and so one cache miss. Keys
for names with equal values are unchanged.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(vis): doctor no longer crashes without a lockfile

vis doctor looked the package manager up twice with a strict resolver that
throws when a workspace has no lockfile and no packageManager field, the
state of every new project. It crashed with a stack trace instead of
reporting. Reuse the tolerant detection the command already performed.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* docs(vis-mcp): fix lint and cache tool text

The lint description listed the default adapters without the opt-in
typecheck adapter. cache_why and cache_hash described hashDetails only,
but trace-mode tasks have no hashDetails: their reasons are in
task.cacheMissReasons and their tracked state is in trackedFingerprint.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): cover run, cache and lint in the skill

Add the tools the table left out, correct the tool count, and document
the empty-selection exit code, the opt-in typecheck adapter, the trace
miss reasons, and the doctor env coverage check. Replace the cache-miss
flow's invented status and stderr fields with the real summary fields.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): sync ai guide tool reference

The guide listed eight tools and described a run_task tool that does
not exist. Add the five missing tools and the trace-mode fields that
cache_why and cache_hash return.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis-mcp): read the run summary vis really writes

list_runs read runId, startedAt, status and tasks[].status, none of which
the run summary has: it carries id, startTime, stats and per-task
exitCode. Every run therefore showed as a success with no failures and no
start time, including failed ones, and get_run_logs echoed an undefined
run id. Read the real fields, fall back to the old spellings, and test
against a summary shaped like the one vis writes.

Upgrade notes: list_runs now reports failed runs as failures, with their
start time and task counts.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* feat(task-runner): chain trace keys per segment

A `splitCompound` target with `hashMode: "trace"` (or workspace
`autoFingerprint`) was refused and ran whole. It now splits like a declared
target. Each segment runs through the tracker on its own command, and its
trace key folds in the trace key of the segment before it.

- fingerprint: `TaskFingerprint.chainKey` holds the predecessor's trace key.
  It joins `hashFingerprint` only when set, so keys of ordinary tasks do not
  move (a test pins two of them). `validateChain` checks it on lookup, after
  the command and tracker checks and before any file is hashed, and a moved
  predecessor misses with `chain-changed`.
- orchestrator: a segment after the first keys on its predecessor's trace key.
  A segment whose predecessor has no key this run is neither served nor stored.
  A traced segment publishes its key on a hit as well as on a store.
- default resolver: reads a segment's command from `overrides`, so the tracker
  and the tracker-kind prediction see that segment's command, not the chain.
- Refusals kept: `{ auto: true }` outputs, `when`, `always`, custom shell and
  unsupported shell syntax. The trace and auto-fingerprint refusals are removed.

Upgrade notes:

- Targets that set `splitCompound` together with `hashMode: "trace"` or
  `taskRunner.autoFingerprint` now run as `target#n` segments. They used to run
  whole. Their first run after upgrading misses, because the segment entries
  are new.
- Keys of targets that do not split are unchanged, both traced and declared.
- `vis run --dry-run` lists the segments of these targets, each marked `(trace)`.
- `SplitCompoundOptions` (exported from `@visulima/task-runner`) no longer has
  `autoFingerprint`. Passing it is now a type error. It had no effect once the
  split refusal was gone.
- The `splitCompound` description in the vis config schemas is regenerated.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): give segments their target's service env

The service env of a run is keyed on the target's id, before a
`splitCompound` target is split. A segment runs under its own id
(`target#n`), so its spawn found no service env. A split target therefore
lost the variables of the services it depends on, in declared mode as well
as traced mode.

`resolveTaskSpawn` now reads a segment's entry from the target it runs in
place of. Every spawn path reads through that function, so the executor, the
persistent launch and the retry get the same environment.

Upgrade notes:

- A `splitCompound` target's segments now receive the service env they used
  to miss. A segment's key changes once after upgrading only when it names a
  service variable, because keys cover the env values the child receives.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* test(vis): cover traced segments through vis run

Runs a `hashMode: "trace"` target with `splitCompound` through the run
handler. Covers the last-segment-only re-run, the re-run of every segment
when the first segment's input changes, forwarded arguments on the last
segment only, and the `(trace)` annotation on each segment in the dry-run
plan.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): document traced segment keys

The `splitCompound` option no longer refuses trace hashing. The run option
row and the caching guide now describe how a traced segment's key chains to
its predecessor, and the cases where a segment is neither served nor stored.
The RFC marks G3.3 done and records the chain, the kept refusals and the
limits found while implementing it.

Upgrade notes:

- The caching guide and the run option table no longer list trace hashing as
  a reason the split is refused. Targets that combine `splitCompound` with
  `hashMode: "trace"` split as described in the previous commits.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): annotate traced tasks under auto-fingerprint

The dry-run plan marked a task `(trace)` only when its own `hashMode` was
`"trace"`. Under `taskRunner.autoFingerprint` the engine traces every task,
segments included, so their plan lines showed no trace mark.

The annotation now follows the engine: `hashMode: "trace"` or the workspace
switch.

Tests cover the dry-run annotation under the workspace switch, and
`vis cache why` on a segment that missed because the segment before it moved.

Upgrade notes:

- Under `taskRunner.autoFingerprint`, `vis run --dry-run` now marks every task
  `(trace)`, including targets that do not split. Before, only per-target trace
  targets were marked. The run itself is unchanged.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* test(task-runner): guard segment tests for win32

Two segment tests use a bare `true` command as a segment whose tracker sees
nothing. `true` is a POSIX builtin that cmd.exe lacks, so they now skip on
win32. The clean-environment test passes the platform's essential names
(SystemRoot on Windows) to the child, so node can start there.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* docs(vis): correct the chain miss reason in the RFC

A moved predecessor misses with `chain-changed`, which `vis cache why` prints
as `Previous segment changed`. The reason does not name the predecessor, so
the RFC no longer says it does.

Co-Authored-By: Claude Haiku 5.5 <noreply@anthropic.com>

* fix(vis): report target properties under options

splitCompound, hashMode, fingerprintEnv and the other target-level
properties are read from the target, not from its options bag. Written
under options they parsed fine and did nothing, and the run.mdx options
table listed splitCompound there. Warn when a run finds one under options,
and move splitCompound out of the options table with a note on which keys
are target-level.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(task-runner): key dependents on traced hits

A traced task published its key only when it ran and stored, not when
it was served from cache. A declared task that dependsOn it then folded
the traced key on a cold run and nothing on a warm one, so its key
flipped with whether the dependency ran. Worse, the key without the
dependency was shared across dependency states, so after the dependency
changed and then hit again the dependent was served output built from
the older state.

Publish the key on every traced hit, as segments already did.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(vis): replace every match in two rewrites

CodeQL flagged two string replaces that rewrite only the first match.
Neither input holds a second match today, but replaceAll states the
intent and keeps the code scan green.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(vis): check referenced tsconfigs in build mode

tsc -b rejects --noEmit once one project references another (TS6310),
so a solution-style workspace whose projects import each other could
never pass the type check. Drop the flag in build mode and document
that it writes each project's own outDir and tsbuildinfo.

Also decide config ownership with a relative path, so a root with
Windows separators still finds its own tsconfig.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(vis): keep the GitLab token off self-hosted hosts

GITLAB_TOKEN belongs to gitlab.com, but a gitlab://host source names a
host the template author chose, so the token was sent wherever the URL
pointed. Skip the environment token there; create.auth, a token in the
URL and GIGET_AUTH still apply.

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* fix(vis): apply review fixes to create, doctor, run

- resolve a create.defaultTemplate alias before the org preflight
- pass the config to the task overlay loader in the env check
- keep doctor running when the env coverage check throws
- retry a split target by segment id
- declare if-present with negatable() and drop the tag claim from ci
- correct the clean-env note for traced targets and the splitCompound
  and if-present wording in the docs

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

* test: fix windows paths, quoting and env names

- pass a file path to node as an argument, not inside a JS string
- quote only values that contain whitespace, as cmd drops the first
  and last quote of a command that starts with one
- match env names without regard to case and allow the names Windows
  adds to every process
- compare paths in the normalised form the code returns
- expect cmd to leave $VAR unexpanded

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>

### Features

* **vis:** git templates, clean env cache keys, trace segments ([#969](https://github.com/visulima/visulima/issues/969)) ([f16cf03](https://github.com/visulima/visulima/commit/f16cf038f9827abcf814fa1c2a5821c004d6d746)), closes [id#1](https://github.com/visulima/id/issues/1) [id#2](https://github.com/visulima/id/issues/2)


### Dependencies

* **@visulima/task-runner:** upgraded to 2.0.0

## @visulima/vis [4.3.1](https://github.com/visulima/visulima/compare/@visulima/vis@4.3.0...@visulima/vis@4.3.1) (2026-10-14)


### Dependencies

* **@visulima/tui:** upgraded to 5.0.0
* **@visulima/tui-kit:** upgraded to 1.0.34

## @visulima/vis [4.3.0](https://github.com/visulima/visulima/compare/@visulima/vis@4.2.0...@visulima/vis@4.3.0) (2026-10-13)

### Features

* **vis:** release, task, audit and SBOM support for all languages ([#954](https://github.com/visulima/visulima/issues/954)) ([3bbd816](https://github.com/visulima/visulima/commit/3bbd816777b409d841bb6a2501ebc96db9bf0233)), closes [#947](https://github.com/visulima/visulima/issues/947)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.30
* **@visulima/tui-kit:** upgraded to 1.0.33
* **@visulima/cerebro:** upgraded to 3.1.3
* **@visulima/colorize:** upgraded to 2.2.0
* **@visulima/fs:** upgraded to 6.1.0
* **@visulima/package:** upgraded to 5.0.43
* **@visulima/pail:** upgraded to 5.0.1
* **@visulima/tsconfig:** upgraded to 3.2.37

## @visulima/vis [4.2.0](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.20...@visulima/vis@4.2.0) (2026-10-09)

### Features

* **vis:** add affectedIgnore config option ([#937](https://github.com/visulima/visulima/issues/937)) ([3576acb](https://github.com/visulima/visulima/commit/3576acbf523007b0244815f34ca7e309f69396b7))

### Bug Fixes

* **vis:** stop clean --empty-packages from deleting source directories ([#939](https://github.com/visulima/visulima/issues/939)) ([08ef1fd](https://github.com/visulima/visulima/commit/08ef1fded6f3cb0af1464ddc7716a86bedd513a7))

### Build System

* **deps:** bump proxy-addr ([#934](https://github.com/visulima/visulima/issues/934)) ([11ef6ee](https://github.com/visulima/visulima/commit/11ef6eecbf8c3e1089993d5cab010ed7fd0f3951))
* **deps:** combine open Dependabot dependency updates ([#926](https://github.com/visulima/visulima/issues/926)) ([1f276d6](https://github.com/visulima/visulima/commit/1f276d60e2b0c08059ccccfc9b7c8e5bd61f8c7c))

### Continuous Integration

* **cargo-test:** gate clippy and record fat-lto evidence ([#929](https://github.com/visulima/visulima/issues/929)) ([fb6bef8](https://github.com/visulima/visulima/commit/fb6bef801299981ae74b62f531c0254d5c710112))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.1.0

## @visulima/vis [4.1.20](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.19...@visulima/vis@4.1.20) (2026-10-05)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.29
* **@visulima/tui-kit:** upgraded to 1.0.32
* **@visulima/string:** upgraded to 3.1.1

## @visulima/vis [4.1.19](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.18...@visulima/vis@4.1.19) (2026-10-04)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.28
* **@visulima/tui-kit:** upgraded to 1.0.31
* **@visulima/fs:** upgraded to 6.0.28
* **@visulima/package:** upgraded to 5.0.41
* **@visulima/tsconfig:** upgraded to 3.2.35

## @visulima/vis [4.1.18](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.17...@visulima/vis@4.1.18) (2026-10-04)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.27
* **@visulima/tui-kit:** upgraded to 1.0.30
* **@visulima/fs:** upgraded to 6.0.27
* **@visulima/package:** upgraded to 5.0.40
* **@visulima/tsconfig:** upgraded to 3.2.34

## @visulima/vis [4.1.17](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.16...@visulima/vis@4.1.17) (2026-10-04)

### Bug Fixes

* **vis:** authenticate release git pushes with the CI token ([#904](https://github.com/visulima/visulima/issues/904)) ([c0220d1](https://github.com/visulima/visulima/commit/c0220d1eea9dd0f50dd5cf6d95735c405a9a9162))


### Dependencies

* **@visulima/tui:** upgraded to 4.0.26
* **@visulima/tui-kit:** upgraded to 1.0.29
* **@visulima/fs:** upgraded to 6.0.26
* **@visulima/package:** upgraded to 5.0.39
* **@visulima/tsconfig:** upgraded to 3.2.33

## @visulima/vis [4.1.16](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.15...@visulima/vis@4.1.16) (2026-10-03)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.25
* **@visulima/tui-kit:** upgraded to 1.0.28
* **@visulima/fs:** upgraded to 6.0.25
* **@visulima/package:** upgraded to 5.0.38
* **@visulima/tsconfig:** upgraded to 3.2.32

## @visulima/vis [4.1.15](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.14...@visulima/vis@4.1.15) (2026-10-03)

### Continuous Integration

* cache nx tasks, slim pr test matrix, stop bailing ([#889](https://github.com/visulima/visulima/issues/889)) ([d83f551](https://github.com/visulima/visulima/commit/d83f5515b59a4027b56c6b3de55c2b4017e15ec7))


### Dependencies

* **@visulima/tui:** upgraded to 4.0.24
* **@visulima/tui-kit:** upgraded to 1.0.27
* **@visulima/fs:** upgraded to 6.0.24
* **@visulima/package:** upgraded to 5.0.37
* **@visulima/tsconfig:** upgraded to 3.2.31

## @visulima/vis [4.1.14](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.13...@visulima/vis@4.1.14) (2026-10-03)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.23
* **@visulima/tui-kit:** upgraded to 1.0.26
* **@visulima/fs:** upgraded to 6.0.23
* **@visulima/package:** upgraded to 5.0.36
* **@visulima/tsconfig:** upgraded to 3.2.30

## @visulima/vis [4.1.13](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.12...@visulima/vis@4.1.13) (2026-10-03)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.22
* **@visulima/tui-kit:** upgraded to 1.0.25
* **@visulima/fs:** upgraded to 6.0.22
* **@visulima/package:** upgraded to 5.0.35
* **@visulima/tsconfig:** upgraded to 3.2.29

## @visulima/vis [4.1.12](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.11...@visulima/vis@4.1.12) (2026-10-02)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.21
* **@visulima/tui-kit:** upgraded to 1.0.24
* **@visulima/fs:** upgraded to 6.0.21
* **@visulima/package:** upgraded to 5.0.34
* **@visulima/tsconfig:** upgraded to 3.2.28

## @visulima/vis [4.1.11](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.10...@visulima/vis@4.1.11) (2026-10-01)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.20
* **@visulima/tui-kit:** upgraded to 1.0.23
* **@visulima/fs:** upgraded to 6.0.20
* **@visulima/package:** upgraded to 5.0.33
* **@visulima/tsconfig:** upgraded to 3.2.27

## @visulima/vis [4.1.10](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.9...@visulima/vis@4.1.10) (2026-09-30)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.19
* **@visulima/tui-kit:** upgraded to 1.0.22
* **@visulima/fs:** upgraded to 6.0.19
* **@visulima/package:** upgraded to 5.0.32
* **@visulima/tsconfig:** upgraded to 3.2.26

## @visulima/vis [4.1.9](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.8...@visulima/vis@4.1.9) (2026-09-29)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.18
* **@visulima/tui-kit:** upgraded to 1.0.21
* **@visulima/fs:** upgraded to 6.0.18
* **@visulima/package:** upgraded to 5.0.31
* **@visulima/tsconfig:** upgraded to 3.2.25

## @visulima/vis [4.1.8](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.7...@visulima/vis@4.1.8) (2026-09-28)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.17
* **@visulima/tui-kit:** upgraded to 1.0.20
* **@visulima/fs:** upgraded to 6.0.17
* **@visulima/package:** upgraded to 5.0.30
* **@visulima/tsconfig:** upgraded to 3.2.24

## @visulima/vis [4.1.7](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.6...@visulima/vis@4.1.7) (2026-09-27)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.16
* **@visulima/tui-kit:** upgraded to 1.0.19
* **@visulima/fs:** upgraded to 6.0.16
* **@visulima/package:** upgraded to 5.0.29
* **@visulima/tsconfig:** upgraded to 3.2.23

## @visulima/vis [4.1.6](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.5...@visulima/vis@4.1.6) (2026-09-26)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.15
* **@visulima/tui-kit:** upgraded to 1.0.18
* **@visulima/fs:** upgraded to 6.0.15
* **@visulima/package:** upgraded to 5.0.28
* **@visulima/tsconfig:** upgraded to 3.2.22

## @visulima/vis [4.1.5](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.4...@visulima/vis@4.1.5) (2026-09-25)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.14
* **@visulima/tui-kit:** upgraded to 1.0.17
* **@visulima/fs:** upgraded to 6.0.14
* **@visulima/package:** upgraded to 5.0.27
* **@visulima/tsconfig:** upgraded to 3.2.21

## @visulima/vis [4.1.4](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.3...@visulima/vis@4.1.4) (2026-09-24)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.13
* **@visulima/tui-kit:** upgraded to 1.0.16
* **@visulima/fs:** upgraded to 6.0.13
* **@visulima/package:** upgraded to 5.0.26
* **@visulima/tsconfig:** upgraded to 3.2.20

## @visulima/vis [4.1.3](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.2...@visulima/vis@4.1.3) (2026-09-23)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.12
* **@visulima/tui-kit:** upgraded to 1.0.15
* **@visulima/fs:** upgraded to 6.0.12
* **@visulima/package:** upgraded to 5.0.25
* **@visulima/tsconfig:** upgraded to 3.2.19

## @visulima/vis [4.1.2](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.1...@visulima/vis@4.1.2) (2026-09-22)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.11
* **@visulima/tui-kit:** upgraded to 1.0.14
* **@visulima/fs:** upgraded to 6.0.11
* **@visulima/package:** upgraded to 5.0.24
* **@visulima/tsconfig:** upgraded to 3.2.18

## @visulima/vis [4.1.1](https://github.com/visulima/visulima/compare/@visulima/vis@4.1.0...@visulima/vis@4.1.1) (2026-09-21)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.10
* **@visulima/tui-kit:** upgraded to 1.0.13
* **@visulima/fs:** upgraded to 6.0.10
* **@visulima/package:** upgraded to 5.0.23
* **@visulima/tsconfig:** upgraded to 3.2.17

## @visulima/vis [4.1.0](https://github.com/visulima/visulima/compare/@visulima/vis@4.0.2...@visulima/vis@4.1.0) (2026-09-21)

### Features

* **vis:** group changelog entries by commit type ([#870](https://github.com/visulima/visulima/issues/870)) ([7d585a9](https://github.com/visulima/visulima/commit/7d585a9ea8e20ef5e826c9546804c5d786afef14)), closes [#865](https://github.com/visulima/visulima/issues/865)
* **vis:** support commit-driven release ci flows ([#869](https://github.com/visulima/visulima/issues/869)) ([53f7969](https://github.com/visulima/visulima/commit/53f7969bd713688d891d17dec28cef8a0a3188d1))

### Bug Fixes

* unblock the failing pipelines (audit gate, mjml, semver ban, data sync) ([#873](https://github.com/visulima/visulima/issues/873)) ([18709d4](https://github.com/visulima/visulima/commit/18709d48e80109c3ac02d3b6217812d759f1a572)), closes [#869](https://github.com/visulima/visulima/issues/869) [#870](https://github.com/visulima/visulima/issues/870)
* **vis:** make release init --apply per-package opt-in ([#867](https://github.com/visulima/visulima/issues/867)) ([632d9e0](https://github.com/visulima/visulima/commit/632d9e0cd7d78b69a7c7367fc7d9696a1bb2515f)), closes [#862](https://github.com/visulima/visulima/issues/862)
* **vis:** surface release in help and fix doctor cause ([#868](https://github.com/visulima/visulima/issues/868)) ([e826ef9](https://github.com/visulima/visulima/commit/e826ef96162a6d59443f1174f4ca75240cf6e917)), closes [#863](https://github.com/visulima/visulima/issues/863)

### Miscellaneous Chores

* point every Discord link at the anolilab server ([#858](https://github.com/visulima/visulima/issues/858)) ([4002bfc](https://github.com/visulima/visulima/commit/4002bfcd8d3c748d7008efe208e6aaae7bd18753))

### Build System

* **deps:** Bump fastify in /packages/tooling/vis/examples/docker ([#856](https://github.com/visulima/visulima/issues/856)) ([4cbfa90](https://github.com/visulima/visulima/commit/4cbfa90be8d6c6d36c4c6b4fc76d62e18dc383cd))

### Continuous Integration

* **task-runner,vis:** track native criterion benches on CodSpeed ([#866](https://github.com/visulima/visulima/issues/866)) ([846be71](https://github.com/visulima/visulima/commit/846be71ace30bc4e69b7458418dfa4a440f9f97b))


### Dependencies

* **@visulima/tui:** upgraded to 4.0.9
* **@visulima/tui-kit:** upgraded to 1.0.12
* **@visulima/cerebro:** upgraded to 3.1.2
* **@visulima/fs:** upgraded to 6.0.9
* **@visulima/package:** upgraded to 5.0.22
* **@visulima/tsconfig:** upgraded to 3.2.16

## @visulima/vis [4.0.2](https://github.com/visulima/visulima/compare/@visulima/vis@4.0.1...@visulima/vis@4.0.2) (2026-09-07)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.8
* **@visulima/tui-kit:** upgraded to 1.0.11
* **@visulima/fs:** upgraded to 6.0.8
* **@visulima/package:** upgraded to 5.0.21
* **@visulima/tsconfig:** upgraded to 3.2.15

## @visulima/vis [4.0.1](https://github.com/visulima/visulima/compare/@visulima/vis@4.0.0...@visulima/vis@4.0.1) (2026-09-06)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.7
* **@visulima/tui-kit:** upgraded to 1.0.10
* **@visulima/fs:** upgraded to 6.0.7
* **@visulima/package:** upgraded to 5.0.20
* **@visulima/tsconfig:** upgraded to 3.2.14

## @visulima/vis [4.0.0](https://github.com/visulima/visulima/compare/@visulima/vis@3.0.6...@visulima/vis@4.0.0) (2026-09-03)

### ⚠ BREAKING CHANGES

* **redact:** make nlp detection opt-in via injection (#852)

### Features

* **redact:** make nlp detection opt-in via injection ([#852](https://github.com/visulima/visulima/issues/852)) ([78e60fd](https://github.com/visulima/visulima/commit/78e60fd3821dbe8c267c6ec71d90659ab4e4b2e1))

### Bug Fixes

* stop vis ci, cache, preflight and inference failing silently ([#854](https://github.com/visulima/visulima/issues/854)) ([45a97b0](https://github.com/visulima/visulima/commit/45a97b02684c8336662f23a3f2cd2f7227c14692))
* unbreak the nightly Data Sync job ([#851](https://github.com/visulima/visulima/issues/851)) ([4f94b42](https://github.com/visulima/visulima/commit/4f94b429596b7047cd9b3a2ec2bd9c49caac4a82))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.6
* **@visulima/tui:** upgraded to 4.0.6
* **@visulima/tui-kit:** upgraded to 1.0.9
* **@visulima/cerebro:** upgraded to 3.1.1
* **@visulima/fs:** upgraded to 6.0.6
* **@visulima/package:** upgraded to 5.0.19
* **@visulima/pail:** upgraded to 5.0.0
* **@visulima/redact:** upgraded to 5.0.0
* **@visulima/tsconfig:** upgraded to 3.2.13

## @visulima/vis [3.0.6](https://github.com/visulima/visulima/compare/@visulima/vis@3.0.5...@visulima/vis@3.0.6) (2026-08-19)

### Bug Fixes

* restore commit groups in generated changelogs ([#850](https://github.com/visulima/visulima/issues/850)) ([409ff00](https://github.com/visulima/visulima/commit/409ff0034963eb2ec9ac1b7e85d52916fc1a661f))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 2.0.1
* **@visulima/task-runner:** upgraded to 1.0.5
* **@visulima/tui:** upgraded to 4.0.5
* **@visulima/tui-kit:** upgraded to 1.0.8
* **@visulima/fs:** upgraded to 6.0.5
* **@visulima/package:** upgraded to 5.0.18
* **@visulima/tsconfig:** upgraded to 3.2.12

## @visulima/vis [3.0.5](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%403.0.4...%40visulima%2Fvis%403.0.5) (2026-08-19)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.4
* **@visulima/tui-kit:** upgraded to 1.0.7
* **@visulima/fs:** upgraded to 6.0.4
* **@visulima/package:** upgraded to 5.0.17
* **@visulima/tsconfig:** upgraded to 3.2.11

## @visulima/vis [3.0.4](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%403.0.3...%40visulima%2Fvis%403.0.4) (2026-08-19)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.3
* **@visulima/tui-kit:** upgraded to 1.0.6
* **@visulima/cerebro:** upgraded to 3.1.0
* **@visulima/fs:** upgraded to 6.0.3
* **@visulima/package:** upgraded to 5.0.16
* **@visulima/tsconfig:** upgraded to 3.2.10

## @visulima/vis [3.0.3](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%403.0.2...%40visulima%2Fvis%403.0.3) (2026-08-18)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.2
* **@visulima/tui-kit:** upgraded to 1.0.5
* **@visulima/ansi:** upgraded to 4.2.0
* **@visulima/fs:** upgraded to 6.0.2
* **@visulima/package:** upgraded to 5.0.15
* **@visulima/tsconfig:** upgraded to 3.2.9

## @visulima/vis [3.0.2](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%403.0.1...%40visulima%2Fvis%403.0.2) (2026-08-17)


### Dependencies

* **@visulima/tui:** upgraded to 4.0.1
* **@visulima/tui-kit:** upgraded to 1.0.4
* **@visulima/fs:** upgraded to 6.0.1
* **@visulima/package:** upgraded to 5.0.14
* **@visulima/tsconfig:** upgraded to 3.2.8

## @visulima/vis [3.0.1](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%403.0.0...%40visulima%2Fvis%403.0.1) (2026-08-17)


### Dependencies

* **@visulima/find-ai-runner:** upgraded to 1.0.2
* **@visulima/package:** upgraded to 5.0.13

## @visulima/vis [3.0.0](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%402.0.2...%40visulima%2Fvis%403.0.0) (2026-08-08)


### Dependencies

* **@visulima/secret-scanner:** upgraded to 2.0.0
* **@visulima/task-runner:** upgraded to 1.0.4
* **@visulima/tui:** upgraded to 4.0.0
* **@visulima/tui-kit:** upgraded to 1.0.3
* **@visulima/cerebro:** upgraded to 3.0.6
* **@visulima/colorize:** upgraded to 2.1.1
* **@visulima/fs:** upgraded to 6.0.0
* **@visulima/humanizer:** upgraded to 4.0.0
* **@visulima/package:** upgraded to 5.0.12
* **@visulima/pail:** upgraded to 4.1.1
* **@visulima/path:** upgraded to 4.0.0
* **@visulima/redact:** upgraded to 4.0.0
* **@visulima/tsconfig:** upgraded to 3.2.7
* **@visulima/yaml:** upgraded to 1.0.0

## @visulima/vis [2.0.2](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%402.0.1...%40visulima%2Fvis%402.0.2) (2026-08-02)


### Dependencies

* **@visulima/error:** upgraded to 6.1.0
* **@visulima/secret-scanner:** upgraded to 1.1.0
* **@visulima/source-map:** upgraded to 3.0.1
* **@visulima/tabular:** upgraded to 4.1.0
* **@visulima/task-runner:** upgraded to 1.0.3
* **@visulima/tui:** upgraded to 3.0.0
* **@visulima/tui-kit:** upgraded to 1.0.2
* **@visulima/ansi:** upgraded to 4.1.0
* **@visulima/cerebro:** upgraded to 3.0.5
* **@visulima/colorize:** upgraded to 2.1.0
* **@visulima/find-ai-runner:** upgraded to 1.0.1
* **@visulima/find-cache-dir:** upgraded to 3.0.1
* **@visulima/fs:** upgraded to 5.1.0
* **@visulima/humanizer:** upgraded to 3.1.0
* **@visulima/interactive-manager:** upgraded to 1.0.1
* **@visulima/package:** upgraded to 5.0.11
* **@visulima/pail:** upgraded to 4.1.0
* **@visulima/path:** upgraded to 3.1.0
* **@visulima/redact:** upgraded to 3.1.0
* **@visulima/spinner:** upgraded to 1.0.1
* **@visulima/string:** upgraded to 3.1.0
* **@visulima/tsconfig:** upgraded to 3.2.6

## @visulima/vis [2.0.1](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%402.0.0...%40visulima%2Fvis%402.0.1) (2026-07-27)


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.2
* **@visulima/tui:** upgraded to 2.0.1
* **@visulima/tui-kit:** upgraded to 1.0.1
* **@visulima/cerebro:** upgraded to 3.0.4
* **@visulima/fs:** upgraded to 5.0.11
* **@visulima/package:** upgraded to 5.0.10
* **@visulima/tsconfig:** upgraded to 3.2.5

## @visulima/vis [2.0.0](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.8...%40visulima%2Fvis%402.0.0) (2026-07-27)


### Dependencies

* **@visulima/tui:** upgraded to 2.0.0
* **@visulima/tui-kit:** upgraded to 1.0.0
* **@visulima/cerebro:** upgraded to 3.0.3
* **@visulima/fs:** upgraded to 5.0.10
* **@visulima/package:** upgraded to 5.0.9
* **@visulima/pail:** upgraded to 4.0.2
* **@visulima/tsconfig:** upgraded to 3.2.4

## @visulima/vis [1.0.8](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.7...%40visulima%2Fvis%401.0.8) (2026-07-27)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.8
* **@visulima/fs:** upgraded to 5.0.8
* **@visulima/package:** upgraded to 5.0.8
* **@visulima/tsconfig:** upgraded to 3.2.3

## @visulima/vis [1.0.7](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.6...%40visulima%2Fvis%401.0.7) (2026-07-26)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.7
* **@visulima/cerebro:** upgraded to 3.0.2
* **@visulima/colorize:** upgraded to 2.0.1
* **@visulima/fs:** upgraded to 5.0.7
* **@visulima/package:** upgraded to 5.0.7
* **@visulima/pail:** upgraded to 4.0.1
* **@visulima/tsconfig:** upgraded to 3.2.2

## @visulima/vis [1.0.6](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.5...%40visulima%2Fvis%401.0.6) (2026-07-26)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.6
* **@visulima/cerebro:** upgraded to 3.0.1
* **@visulima/fs:** upgraded to 5.0.6
* **@visulima/package:** upgraded to 5.0.6
* **@visulima/tsconfig:** upgraded to 3.2.1

## @visulima/vis [1.0.5](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.4...%40visulima%2Fvis%401.0.5) (2026-07-19)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.5
* **@visulima/fs:** upgraded to 5.0.5
* **@visulima/package:** upgraded to 5.0.5
* **@visulima/tsconfig:** upgraded to 3.2.0

## @visulima/vis [1.0.4](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.3...%40visulima%2Fvis%401.0.4) (2026-07-17)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.4
* **@visulima/fs:** upgraded to 5.0.4
* **@visulima/package:** upgraded to 5.0.4
* **@visulima/tsconfig:** upgraded to 3.1.1

## @visulima/vis [1.0.3](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.2...%40visulima%2Fvis%401.0.3) (2026-07-17)


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.1
* **@visulima/tui:** upgraded to 1.0.3
* **@visulima/fs:** upgraded to 5.0.3
* **@visulima/humanizer:** upgraded to 3.0.1
* **@visulima/package:** upgraded to 5.0.3
* **@visulima/tsconfig:** upgraded to 3.1.0

## @visulima/vis [1.0.2](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.1...%40visulima%2Fvis%401.0.2) (2026-07-15)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.2
* **@visulima/fs:** upgraded to 5.0.2
* **@visulima/package:** upgraded to 5.0.2
* **@visulima/tsconfig:** upgraded to 3.0.2

## @visulima/vis [1.0.1](https://github.com/visulima/visulima/compare/%40visulima%2Fvis%401.0.0...%40visulima%2Fvis%401.0.1) (2026-07-15)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.1
* **@visulima/fs:** upgraded to 5.0.1
* **@visulima/package:** upgraded to 5.0.1
* **@visulima/tsconfig:** upgraded to 3.0.1

## @visulima/vis 1.0.0 (2026-07-03)

### ⚠ BREAKING CHANGES

* **vis:** the following security.* keys were renamed:
- security.minimumReleaseAge          -> security.policies.first_seen.minutes
- security.minimumReleaseAgeExclude   -> security.policies.first_seen.exclude
- security.trustPolicy                -> security.policies.publisher_change.mode
- security.trustPolicyExclude         -> security.policies.publisher_change.exclude
- security.trustPolicyIgnoreAfter     -> security.policies.publisher_change.ignoreAfter
- security.allowBuilds                -> security.policies.install_scripts.allow
- security.strictDepBuilds            -> security.policies.install_scripts.strict
- security.socket.minimumScore        -> security.policies.score.minimum
- security.socket.acceptedRisks       -> security.acceptedRisks
- security.audit.failOn               -> security.policies.vulnerability.failOn
- security.audit.usage                -> security.policies.vulnerability.usage

AcceptedRisk now carries optional policies[] and expiresAt fields so
risks can be scoped per-policy and time-boxed. Native PM sync writers
keep emitting pnpm-native field names since pnpm owns that schema.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): address coderabbit review feedback

- Add JSDoc to exported items across hook builtins, advisories, audit, docker
- Document OSV `last_affected` inclusive-upper semantics with a focused test
- Annotate NAPI u64→u32 truncations with JS Number range rationale
- Switch vis-mcp tool payloads to zod schemas with `.catchall(z.unknown())`
  so unknown CLI fields stay forward-compatible
- Fence RFC code blocks with explicit languages and tidy hook-command
  formatting (multi-line type, implicit-return arrows)

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): address second-round coderabbit feedback on policies rename

- Drift report labels now reference `security.policies.*` paths so the
  hint matches the keys users edit
- `defineConfig` JSDoc examples use the new `security.policies` shape
- `mergeSecurityDefaults` deep-merges every defaulted sub-policy
  generically; `mergeVisConfigs` deep-merges `policies` and
  `acceptedRisks` so presets aren't clobbered
- Config-writer scopes its `allow:` match to follow an
  `install_scripts:` opener
- JSDoc clarifications for `audit.advisories.source` default,
  `acceptedRisks.expiresAt`/`acceptedScore` ranges, `malware.mode`
  cross-field default, and the current `policies.score.minimum`
  wiring gap

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): finish coderabbit round-2 fixes — camelCase policies + wire score.minimum

- Rename `PolicyName` union to camelCase (`firstSeen`, `installScripts`,
  `publisherChange`, `unexpectedDeps`). Updates every consumer in src/,
  test fixtures, schemas, and docs. JSON schema regenerated.
- Add `types` mapping to the `#native` package.json import so TypeScript
  resolves `index.d.ts` when consumers import the alias.
- Thread `socketOptions.minimumScore` through `audit`, `doctor`, `check`,
  `update`, `add`, `formatSecurityOverview`, `formatSummary`, and
  `applyFilter`. `buildSocketOptions` now resolves the effective minimum
  once (from `security.policies.score.minimum` or
  `DEFAULT_LOW_SCORE_THRESHOLD`) so every consumer sees the same value
  instead of comparing scores against the hard-coded constant.
- Update the JSDoc on `policies.score.minimum` to reflect the new wiring.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* feat(vis): add Socket-style policy engine with 4 offline-clean policies

Introduce a unified `evaluatePolicies()` engine under `src/security/policies/`
with four offline-clean modules: license, install_scripts, vulnerability,
and unexpected_deps (baseline mode). Each policy emits PolicyDecisions
(block/warn/info) keyed by package, with per-policy accepted-risk scoping
and expiresAt support reused from the shared matcher.

Wires the engine into `vis audit`: a new `--policies <names>` flag
(comma-list, `all`, or `none`) narrows evaluation. Block-severity
decisions feed into `--exit-code` and `--fail-on`. JSON output gains
`policies[]` + `summary.policyBlocks`. SARIF and HTML formatters render
policy decisions alongside vulnerabilities; CSAF and CycloneDX-VEX are
intentionally left untouched (vuln-specific data models).

Adds `readNodeModulesManifests()` to walk `node_modules/` (including the
pnpm `.pnpm/` content-addressed store) and surface license + scripts +
maintainers metadata for the offline policies.

33 new unit + integration tests; full vitest suite (3582/3582) green;
`tsc --noEmit` clean.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* fix(vis): close three audit policy gating gaps surfaced by CodeRabbit

- applyExitGate's fallthrough call to applyFailOnGate was dropping the
  policyDecisions argument, so `vis audit --format sarif --fail-on high`
  exited 0 when the only signal was a block-severity policy decision.
  Forward the argument.
- Unknown --policies tokens were silently swallowed when format was
  json/sarif/csaf/cyclonedx-vex, so a typoed CI invocation reduced
  enforcement with no log. Always emit the warning to stderr and
  surface the tokens in JSON output as `warnings[]`.
- Vulnerability-policy block decisions whose advisory was masked by
  --severity used to exit 1 with no visible reason. Surface those
  decisions in the human-readable "Policy Decisions" section so the
  gate is always traceable.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* fix(vis): correct npm/yarn min-release-age native config writers

npm CLI types `min-release-age` as `Number` in days, not a duration string —
vis wrote `48h`/`15m`, which npm's parseInt would silently read as 48/15 days.
Write integer days rounded up so the native gate is never weaker than vis-config.

Yarn Berry silently treats day suffixes in `npmMinimalAgeGate` as minutes
* **vis:** replace prek runner with in-process hook dispatcher
* **vis:** vis sbom now emits CycloneDX 1.7. Downstream consumers
pinned to a 1.6 validator must upgrade.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

### Features

* Add @visulima/task-runner , vis and find-ai-runner ([#594](https://github.com/visulima/visulima/issues/594)) ([034b5db](https://github.com/visulima/visulima/commit/034b5db8aadcc02e23abe007208c5196859c7755))
* add comprehensive `vis create` scaffolding command ([#602](https://github.com/visulima/visulima/issues/602)) ([e029146](https://github.com/visulima/visulima/commit/e0291469fc8c55e76721333a20753c802820d3de))
* Add comprehensive workspace configuration and command infrastructure ([#609](https://github.com/visulima/visulima/issues/609)) ([f4347bf](https://github.com/visulima/visulima/commit/f4347bfdcdd1b228cd9d842a927e446aaf23f035))
* Add CycloneDX 1.6 SBOM generation with `vis sbom` command ([#611](https://github.com/visulima/visulima/issues/611)) ([1e95276](https://github.com/visulima/visulima/commit/1e9527630958722a0f0f7e79d18bb23b5a57e0df))
* Add CycloneDX SBOM schema validation and TypeScript types ([#610](https://github.com/visulima/visulima/issues/610)) ([bd37e64](https://github.com/visulima/visulima/commit/bd37e6454f43116af94b5b6ae59d70d2cbe51d45))
* Add native Rust bindings for package manager operations ([#596](https://github.com/visulima/visulima/issues/596)) ([2ec22d0](https://github.com/visulima/visulima/commit/2ec22d023eade3fed67fb811696fbd8f7b52569d))
* add service and tool projectType variants ([61858ad](https://github.com/visulima/visulima/commit/61858ad4c044b5f30318f282615c83f716667053)), closes [#21](https://github.com/visulima/visulima/issues/21)
* Add Socket.dev security intelligence integration ([#599](https://github.com/visulima/visulima/issues/599)) ([c2e2b8a](https://github.com/visulima/visulima/commit/c2e2b8a55d1688c43b1deed82b8d954bc294fa11))
* Add sort-package-json command with native Rust implementation ([#601](https://github.com/visulima/visulima/issues/601)) ([8c5d2c3](https://github.com/visulima/visulima/commit/8c5d2c311d30077384df1b9194a870ac6687a0a4))
* Add toolchain management with version manager detection and delegation ([#617](https://github.com/visulima/visulima/issues/617)) ([548b0e8](https://github.com/visulima/visulima/commit/548b0e8f9d59743be25abb97b5de3fdbeb681bd6))
* Add typosquat detection for package names ([#603](https://github.com/visulima/visulima/issues/603)) ([16ef5e8](https://github.com/visulima/visulima/commit/16ef5e8acc3670cf1bf883f7a5d9483f331b6133))
* **cerebro:** add addGlobalOption API for CLI-wide options ([ccc1cc0](https://github.com/visulima/visulima/commit/ccc1cc085ed0189be49ab8da7d9dbbc69ba07c72))
* Migrate pnpm config from .npmrc to pnpm-workspace.yaml for v11 ([#608](https://github.com/visulima/visulima/issues/608)) ([af9321c](https://github.com/visulima/visulima/commit/af9321ccd2bacefbbda95248aea155c76c5d53ad))
* **secret-scanner:** regroup ScanOptions, add weak-passwords preset, polish SARIF ([1ddbfac](https://github.com/visulima/visulima/commit/1ddbfac6781408d750856003b5b5f53408afa5b3))
* **secret-scanner:** rust-native secret scanner with vis integration ([926a583](https://github.com/visulima/visulima/commit/926a5830efca68d9956f053496b0a5efb359eccd))
* **task-runner, vis:** project constraints, CI partitioning, affected scopes ([29295e9](https://github.com/visulima/visulima/commit/29295e989ecdfe2019469d1917a6c90a92e17bcf))
* **task-runner,vis:** cache restoration fidelity ([a15cb22](https://github.com/visulima/visulima/commit/a15cb22bde832cfe76ee017722b8b9f9102dac8f))
* **task-runner,vis:** per-task pty + concurrency weight, abort cache gate, fspy scaffolds ([#656](https://github.com/visulima/visulima/issues/656)) ([ca64010](https://github.com/visulima/visulima/commit/ca64010b236903e08273680ea65dec7046fcd18b))
* **task-runner:** add REAPI gRPC backend, cacheMode, and cache doctor ([03e6da9](https://github.com/visulima/visulima/commit/03e6da97beb84f6adc4a07a1c7ca4acf28be3b33))
* **task-runner:** add resolveTurboEnvCompat helper ([a8e73ef](https://github.com/visulima/visulima/commit/a8e73ef324dd8d1bc1f1f471f59f9292f9f01745))
* **task-runner:** add URI-based input format ([050b583](https://github.com/visulima/visulima/commit/050b5838c15590a3ccba0ca99ad585cbabc36d99))
* **task-runner:** auto-capture outputs for compound build scripts ([e084434](https://github.com/visulima/visulima/commit/e0844344cf184177999a82b708299f08fbfd31ec))
* **task-runner:** output globs, auto-writes, parallel cache IO ([137f53f](https://github.com/visulima/visulima/commit/137f53f7f5a4d8c16df511c9d145b2c158025a32))
* **task-runner:** per-target hashMode "trace" opt-in ([#643](https://github.com/visulima/visulima/issues/643)) ([32353ff](https://github.com/visulima/visulima/commit/32353ff7a760ae9486e23cc4042fab46a2f2cc11))
* **task-runner:** warn when a cacheable task's inputs resolve to zero files ([3a4ecbb](https://github.com/visulima/visulima/commit/3a4ecbbef46b49afa4cb8b3e0b741fae0de42b3c))
* **tui:** add TreeView component with keyboard navigation and selection ([f3421e3](https://github.com/visulima/visulima/commit/f3421e36540f8c7a229e0176c683cb94c0d46e0f))
* **vis, staged:** add env-var concurrency + fast-fail SIGKILL ([8fc5ae3](https://github.com/visulima/visulima/commit/8fc5ae3147901560f4b06848187da61d7a98819d))
* **vis, staged:** case-insensitive globs, auto-stage, parseConcurrent extraction ([671fa42](https://github.com/visulima/visulima/commit/671fa424f57cb1a94ef3d95be3d60b8632201675))
* **vis:** [@inherit](https://github.com/inherit) array merge sentinel ([c1334ab](https://github.com/visulima/visulima/commit/c1334ab75a84e12aa972aa1aba57ee74edbcc17d))
* **vis:** add --json and --describe to vis generate ([396c89b](https://github.com/visulima/visulima/commit/396c89b29ddca99b01394508fda4b3d6b1804a3a))
* **vis:** add --last-commit shortcut for hook run ([a841c8e](https://github.com/visulima/visulima/commit/a841c8ebfaf69d196cdc3115757c65705204d850))
* **vis:** add --peer and --include-internal flags to update and check ([900bbbe](https://github.com/visulima/visulima/commit/900bbbed6ec3611e993cf4fcc929c8b9b7cc7d60)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** add --reverse for leaves-first task order ([9d02f37](https://github.com/visulima/visulima/commit/9d02f373ff08ed94c95055725ce43ed42ea8c9aa))
* **vis:** add --skip-cache for selective per-task cache bypass ([28cfa7a](https://github.com/visulima/visulima/commit/28cfa7afc03ace27a4ff41746e91c70006cb9e9e))
* **vis:** add `vis add --to <pkg>` auto-conforming to catalogs (syncpack[#285](https://github.com/visulima/visulima/issues/285)) ([03a5641](https://github.com/visulima/visulima/commit/03a56411fe88165395ec081f1d9caee2474fbf2a))
* **vis:** add `vis migrate kingfisher` for MongoDB Kingfisher users ([d7d8a5e](https://github.com/visulima/visulima/commit/d7d8a5e43c3d1d588180fcbe37e6789f68fa8d74))
* **vis:** add 33 inferTargets detectors ([b4b4684](https://github.com/visulima/visulima/commit/b4b468436ed2c48484ecbf69539b0121870fd124))
* **vis:** add ai heal + heal accept commands ([3c6fa32](https://github.com/visulima/visulima/commit/3c6fa323c8133d95a17fe9bc19ffd3d8aeb37c4e))
* **vis:** add aube as default installer with PM fallback ([79a9933](https://github.com/visulima/visulima/commit/79a99333c0e73e69f375b36c56e40b2693dc4c90))
* **vis:** add Buildkite CI provider and `vis generate buildkite-ci` builtin ([845ac99](https://github.com/visulima/visulima/commit/845ac99a37dc9f280d5bba11aad4cf196cdaaebc)), closes [#19](https://github.com/visulima/visulima/issues/19)
* **vis:** add built-in staged-files workflow ([34c005a](https://github.com/visulima/visulima/commit/34c005a2fef371bda48139a5aba8c8858a1c8a42)), closes [#990](https://github.com/visulima/visulima/issues/990) [#1713](https://github.com/visulima/visulima/issues/1713) [#1722](https://github.com/visulima/visulima/issues/1722) [#33](https://github.com/visulima/visulima/issues/33)
* **vis:** add cache command for task runner cache ([#607](https://github.com/visulima/visulima/issues/607)) ([6752769](https://github.com/visulima/visulima/commit/67527692562b3dd9c03bb6a67c084ff1e694a560))
* **vis:** add Claude skill for vis-mcp consumption ([434ceb2](https://github.com/visulima/visulima/commit/434ceb2e8d6c49f31a3b7f84d45c35de247a4806))
* **vis:** add composite s1ngularity supply-chain marshall ([44cdeaf](https://github.com/visulima/visulima/commit/44cdeafb58eefcef061ffaab6822d4628cb06b2c))
* **vis:** add corepack passthrough + unified dry/silent/env ([0ba38b2](https://github.com/visulima/visulima/commit/0ba38b297385497deb167efd03349f38ef1a7049)), closes [#6](https://github.com/visulima/visulima/issues/6) [#10](https://github.com/visulima/visulima/issues/10) [#11](https://github.com/visulima/visulima/issues/11)
* **vis:** add custom-types lint for engines/packageManager/volta drift ([149455a](https://github.com/visulima/visulima/commit/149455a114b76c86ea12b7f271450297f38eeff6))
* **vis:** add dashboard command with browser UI for cache and run metrics ([f94fcd9](https://github.com/visulima/visulima/commit/f94fcd94ef04f74e20ce308769d79cbd21d9fd60))
* **vis:** add deno as first-class package manager + --auto-install-peers ([90d6d0f](https://github.com/visulima/visulima/commit/90d6d0fd98d531e1f76de42848da27605509f7d3))
* **vis:** add deprecation + package-age marshalls ([5547840](https://github.com/visulima/visulima/commit/5547840b5aef9689f4080c77c44d3884309b0601))
* **vis:** add deps.dev as supply-chain security provider alongside Socket ([7f752d2](https://github.com/visulima/visulima/commit/7f752d250fa3c96d2ec01ca58bddf911586ea949))
* **vis:** add discover-help subcommand, drop --format from ai root ([36d3990](https://github.com/visulima/visulima/commit/36d3990f7ee6368687af8151454a86181f188511))
* **vis:** add git-history secret scanning via --history ([bf8b26c](https://github.com/visulima/visulima/commit/bf8b26c5990a7cc4f3630504f18c7cbc7c2e9372))
* **vis:** add GitLab and JUnit audit report formats ([18e8bc2](https://github.com/visulima/visulima/commit/18e8bc204cc5ce2bac8e83a043ede9cf51d57a70))
* **vis:** add HTML graph report ([92865a2](https://github.com/visulima/visulima/commit/92865a2973a36f8c43adaf023ecd68e3859d0c68))
* **vis:** add ignore option to update config and check non-catalog package.json deps ([27e22dd](https://github.com/visulima/visulima/commit/27e22dd7efa30b7d77b8360b9eac9c7245de92a7))
* **vis:** add ignore/sortOrder/unsorted/finalNewline/lineEnding to sort-package-json ([50f68df](https://github.com/visulima/visulima/commit/50f68dfc2bc31c082ef98b3ddcf73d3dee0cc080))
* **vis:** add includeLocked, packageMode, depFields, maturity period to update command ([4cf85e1](https://github.com/visulima/visulima/commit/4cf85e163e392d9dd48c3119c13d3e7a7c9a782e))
* **vis:** add info command for registry metadata lookup ([6e9c43d](https://github.com/visulima/visulima/commit/6e9c43d480445ff5b932193c44bbd9556cca3180))
* **vis:** add interactive devcontainer command for creating/editing .devcontainer/devcontainer.json ([9e1665f](https://github.com/visulima/visulima/commit/9e1665fb5a8cee7979a15d6b0a4ba7fa10cfe27c))
* **vis:** add interactive progress bar and replace CI detection with is-in-ci ([255a1b1](https://github.com/visulima/visulima/commit/255a1b100d0dd4bc614094f292b61fc88bc4ad62))
* **vis:** add interactive TUI for update and check commands ([3e96e7e](https://github.com/visulima/visulima/commit/3e96e7e68c444368ed91bc0654bbbfb9b857e7c5))
* **vis:** add LavaMoat allow-scripts parity (run/tripwire/--write/allowBins) ([84218d3](https://github.com/visulima/visulima/commit/84218d392abcde8d76b9b92de7d220be2b08e854))
* **vis:** add lockfile supply-chain verification ([a8c741d](https://github.com/visulima/visulima/commit/a8c741d80b52b275cde11be188ab22c41a11f5f4))
* **vis:** add manual typosquat list and scoped brand-jacks ([1eaef11](https://github.com/visulima/visulima/commit/1eaef1154bb3ca18f09cebee290a9857c5171339))
* **vis:** add migrate verify-graph equivalence verification ([697e2c0](https://github.com/visulima/visulima/commit/697e2c0888c596e4bcee0a12922db76937a29175))
* **vis:** add navigation and scrollbar to run command task list ([83abf11](https://github.com/visulima/visulima/commit/83abf11670ea924e9df0a966bd9ce1049dcdcb5e))
* **vis:** add quiet-on-success run mode and harden spawn/history/hadolint ([9b6e3bf](https://github.com/visulima/visulima/commit/9b6e3bf7c764c0962d633bebdd6f16d2e3ae73ed))
* **vis:** add replay + strict env, finish service registry ([c6db6d5](https://github.com/visulima/visulima/commit/c6db6d54688c43960b5aef9650b3bbc0292c0a58)), closes [#10](https://github.com/visulima/visulima/issues/10) [#16](https://github.com/visulima/visulima/issues/16) [#20](https://github.com/visulima/visulima/issues/20)
* **vis:** add run --hash-mode override flag ([b9c5efa](https://github.com/visulima/visulima/commit/b9c5efa05b9e9f142e8d52fa9d88ddac10d2d4f0))
* **vis:** add runtime detection abstraction (phase 0) ([8dca5b2](https://github.com/visulima/visulima/commit/8dca5b235e3f7427937f60e8ec13ab90e4c698af)), closes [#native](https://github.com/visulima/visulima/issues/native)
* **vis:** add Snyk security provider ([aba3571](https://github.com/visulima/visulima/commit/aba35710719d1325b311bf80d81a91c91e75aa1f))
* **vis:** add split and import workspace commands ([#680](https://github.com/visulima/visulima/issues/680)) ([4077e1c](https://github.com/visulima/visulima/commit/4077e1c2d018c9e92f820f339967c1c583afd9b5))
* **vis:** add sponsor notice after successful commands ([86ebd1c](https://github.com/visulima/visulima/commit/86ebd1c3270c3241c76577eae8bb889690b71e53))
* **vis:** add syncpack migrate adapter and audit ([6e07ae8](https://github.com/visulima/visulima/commit/6e07ae86401f374d76206c81d1c6131bc08618e2))
* **vis:** add task-level runner tags for capability-gated CI lanes ([8980e03](https://github.com/visulima/visulima/commit/8980e0319e99b4f79c5e049509d7dc2039f2092d))
* **vis:** add terminal links, use cerebro performance helpers ([abc7f89](https://github.com/visulima/visulima/commit/abc7f8937ce43c8446e422f48e5e307b7d0843b0))
* **vis:** add toolbox-fs helper utilities ([f34f2aa](https://github.com/visulima/visulima/commit/f34f2aa7a38fec0e13b3b991a3221905d736c1da))
* **vis:** add TUI lifecycles with dynamic and static terminal output ([d7eeae1](https://github.com/visulima/visulima/commit/d7eeae1e51c4ffa707f7506ef0ed2f7860f37faf))
* **vis:** add vis generate scaffolding command ([5e0bea1](https://github.com/visulima/visulima/commit/5e0bea179dd93bac8a5663e9d51a843c8f626c1b))
* **vis:** add vis x file runner (phase 2) ([213fadf](https://github.com/visulima/visulima/commit/213fadf99f2de8126749c317ae3f002f174f39cc))
* **vis:** add vis-mcp post-command promotion nudge ([9244fad](https://github.com/visulima/visulima/commit/9244fad8a8f9164ce99b2ab3cb771d53f926e788))
* **vis:** add visx/vx npx-style entry point ([3802695](https://github.com/visulima/visulima/commit/3802695f3a0cf2776aaf706183ed2032324532bd))
* **vis:** add write guard, watchman backend, vcs hints ([5127d79](https://github.com/visulima/visulima/commit/5127d79ad2aa523760517601f71fdf38571ca4d3))
* **vis:** added --ignore-release-age ([1767805](https://github.com/visulima/visulima/commit/1767805cb2a46c135a33429edf764f6760737ffc))
* **vis:** attested keyless-signed remote cache (Sigstore) ([4732610](https://github.com/visulima/visulima/commit/47326103a668ab99fcfc4e21f2c9efeaa5892944))
* **vis:** audit hardening — ca-cert flag, dep-path walker, report parity ([eb187ab](https://github.com/visulima/visulima/commit/eb187ab4e9ee04357d142c438f428b556a68ff79))
* **vis:** auto-generate JSON schemas from TypeScript types ([391a3f0](https://github.com/visulima/visulima/commit/391a3f0d253b3b55d02346bbb0dbeb061d8ec06f))
* **vis:** auto-recover orphaned runners via doctor --fix ([7c68a6e](https://github.com/visulima/visulima/commit/7c68a6e1fd163fdcfb2f4f663f78b5b81cf4df09))
* **vis:** auto-start declared service deps for vis run with TUI dock ([adeb316](https://github.com/visulima/visulima/commit/adeb3164d29aec6da2eeed03d46fc0502aec5d6a))
* **vis:** auto-update GitHub Actions, Docker, and GitLab CI references ([9a3c767](https://github.com/visulima/visulima/commit/9a3c7679c1aa981eb889250ddd841b6feb213b55))
* **vis:** breaking-change UI + interactive picker for ecosystem updates ([75b7e33](https://github.com/visulima/visulima/commit/75b7e33eb9a460036cf8f8feff5197b1fb2db010))
* **vis:** bump sbom to cyclonedx 1.7 ([904075f](https://github.com/visulima/visulima/commit/904075fd9353e40b593d5a13f53307c584e31da7))
* **vis:** cache diagnostics, retention, and quiet output style ([9ec307b](https://github.com/visulima/visulima/commit/9ec307b06cec5c3114a6e70abbf1f2346ce61910))
* **vis:** changelog URLs, docker min-age gate, action advisories, TUI sort ([23d65e1](https://github.com/visulima/visulima/commit/23d65e1f020dd723b900c5d25f9eb384be0bece8))
* **vis:** clean --empty-packages and staged per-package/cwd tasks ([cdba002](https://github.com/visulima/visulima/commit/cdba002af4714e3e74c1f832919855d0dd7f3a72)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** close 7 syncpack-parity gaps ([85bc6b1](https://github.com/visulima/visulima/commit/85bc6b169fbc75cc4cc1b43b5bea85e673253f06)), closes [pnpm-workspace.yaml#overrides](https://github.com/visulima/pnpm-workspace.yaml/issues/overrides) [#623](https://github.com/visulima/visulima/issues/623) [#624](https://github.com/visulima/visulima/issues/624) [#625](https://github.com/visulima/visulima/issues/625) [#626](https://github.com/visulima/visulima/issues/626) [#627](https://github.com/visulima/visulima/issues/627) [#628](https://github.com/visulima/visulima/issues/628) [#629](https://github.com/visulima/visulima/issues/629)
* **vis:** cross-PM dispatch for vis pm (yarn berry, pnpm 11, bun pm) ([fd56b86](https://github.com/visulima/visulima/commit/fd56b86317f4141227814504845f03ce777c0b88))
* **vis:** declarative task arguments + per-target script mode ([#662](https://github.com/visulima/visulima/issues/662)) ([417ca53](https://github.com/visulima/visulima/commit/417ca5395728a0776cbfcd0122ae21e3159a4c48))
* **vis:** default inferTargets on with guarded script enrichment ([29cabd1](https://github.com/visulima/visulima/commit/29cabd1763ce915cbfa6aaa85b1c29a020d72b01))
* **vis:** docker lint/init + ignore-file commands ([#675](https://github.com/visulima/visulima/issues/675)) ([f22c9f3](https://github.com/visulima/visulima/commit/f22c9f34304a41e257f9f0371d1aaa312f90df25))
* **vis:** docker lint/init, ci-ignore, hadolint + toolbox DI ([#677](https://github.com/visulima/visulima/issues/677)) ([e5b5bd1](https://github.com/visulima/visulima/commit/e5b5bd164ed648341d4e1d655098b72bd040e4ed))
* **vis:** doctor checks for watch/signal runtime ([d7d53a7](https://github.com/visulima/visulima/commit/d7d53a7f520b64e72aa193e0beacf2722a82a6f4))
* **vis:** expand devcontainer command with templates, validation, and config properties ([807e730](https://github.com/visulima/visulima/commit/807e730a43f0ea644d016b4f5506706972d2ff41))
* **vis:** expand nx migrator and add --force overwrite ([d6e5a91](https://github.com/visulima/visulima/commit/d6e5a91c4bc44a34dd770dd0b8298b5017bdd6df))
* **vis:** expand secrets.config.presets to tag selectors ([77b8d2b](https://github.com/visulima/visulima/commit/77b8d2bbc951d5180753f37a45d2313c01fcf47f))
* **vis:** expand typed plugin hook surface ([d0784df](https://github.com/visulima/visulima/commit/d0784df2b0c422002ec21c3c8da0002e0ff70dee))
* **vis:** finish vis-side when:/always:/tokens migration ([3c3c759](https://github.com/visulima/visulima/commit/3c3c75946d716efa5971f6cf1fa9ae8d139d9652))
* **vis:** first-run info gate for visx/dlx ([53dd31e](https://github.com/visulima/visulima/commit/53dd31e39659d1281d8e94e174475e209bcb8b11))
* **vis:** group CLI commands into logical categories for help output ([0a4cac8](https://github.com/visulima/visulima/commit/0a4cac859c8edf7aacdacca7b9a03219967d525a))
* **vis:** harden bootstrap installers + add lint CI ([49ec0a2](https://github.com/visulima/visulima/commit/49ec0a25e76ab5865cd2a2dce49413311fcf389c))
* **vis:** honor editorconfig in all JSON writers ([859e925](https://github.com/visulima/visulima/commit/859e92533d0349be37c1a750cb80582c14acb715))
* **vis:** honor project.json[#name](https://github.com/visulima/visulima/issues/name) as the workspace identity ([4a97c92](https://github.com/visulima/visulima/commit/4a97c9203df1398265196161213f1aa5736ea4c0)), closes [package.json#dependencies](https://github.com/visulima/package.json/issues/dependencies)
* **vis:** honour TURBO_API/TURBO_TOKEN/TURBO_TEAM env vars ([0d4fc8c](https://github.com/visulima/visulima/commit/0d4fc8c1ad617ba27c436e40e520ddcbb19ebeca))
* **vis:** implement vis sync package-json-fields ([87e1fa1](https://github.com/visulima/visulima/commit/87e1fa11f2be741a768fe0c6c04238427823623a))
* **vis:** inferred targets, preflight, services ([9697571](https://github.com/visulima/visulima/commit/96975719f12ccaf051452ecc60f07f1df0b5bc69)), closes [#11](https://github.com/visulima/visulima/issues/11) [#21](https://github.com/visulima/visulima/issues/21)
* **vis:** integrate aube package manager + offline OSV bloom prefilter ([9513e09](https://github.com/visulima/visulima/commit/9513e0930c6fbcdb00e42df2ab9c650194a35eb4))
* **vis:** interactive TUI for bare `vis migrate` ([2171441](https://github.com/visulima/visulima/commit/217144190520447ba9fbe66a9a8f0c452469151e))
* **vis:** interactive TUI graph viewer, enriched sample workspace ([b821f34](https://github.com/visulima/visulima/commit/b821f34b5b125aef107c7bca1b2aab7d84826651))
* **vis:** lint + fmt orchestrator ([3a78ed7](https://github.com/visulima/visulima/commit/3a78ed709922e6a35648e0d0eb3f41cc49f89b7a))
* **vis:** list --targets table with type, cache, description ([a480e27](https://github.com/visulima/visulima/commit/a480e27a8d9a938a5225b9ebfda918de6c569f21)), closes [#22](https://github.com/visulima/visulima/issues/22) [#23](https://github.com/visulima/visulima/issues/23)
* **vis:** migrate command handlers to toolbox.fs and toolbox.process ([c582c74](https://github.com/visulima/visulima/commit/c582c740150a7eab6b34e4eabe68f521471186c1))
* **vis:** migrate prek hooks to vis ([92fec22](https://github.com/visulima/visulima/commit/92fec22f61d1882eecd78ff139e4632f55ee3e00))
* **vis:** multi-source codeowners aggregation ([d22df81](https://github.com/visulima/visulima/commit/d22df81214899209be3fd9fa4d83372be97552ef))
* **vis:** native Rust CLI front-end + nub-parity for x/run ([#697](https://github.com/visulima/visulima/issues/697)) ([88d505b](https://github.com/visulima/visulima/commit/88d505bef74f08a895849e41f26682e684aa67be))
* **vis:** nx migrator hardening + smart --affected SHA resolution ([631351e](https://github.com/visulima/visulima/commit/631351ef32b9367a37c6ca0931673f0e08c103a9)), closes [VisConfig#defaultBase](https://github.com/visulima/VisConfig/issues/defaultBase)
* **vis:** offline OSV scanner + unified security.policies ([#632](https://github.com/visulima/visulima/issues/632)) ([6461902](https://github.com/visulima/visulima/commit/646190243bf51bb6df172665d70fd501644e7bc3)), closes [#631](https://github.com/visulima/visulima/issues/631) [#631](https://github.com/visulima/visulima/issues/631) [yarnpkg/berry#6991](https://github.com/yarnpkg/berry/issues/6991)
* **vis:** OTel plugin, --last-details, per-instance hook errors ([79c660f](https://github.com/visulima/visulima/commit/79c660f92e6982248dacd5e2bba0f113df338baf))
* **vis:** parse prek.toml via @visulima/fs/toml ([4599680](https://github.com/visulima/visulima/commit/459968089e8968f58edea35c5e2d801cdfbd2913))
* **vis:** per-package vis.task.ts overlay ([14f6adf](https://github.com/visulima/visulima/commit/14f6adfc37b7ff552629309bd555d1fd3dd317f9)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** plugin API, task metadata, watch ergonomics, and run polish ([065c0dc](https://github.com/visulima/visulima/commit/065c0dc646f7e2769dcab9c01e0db52b401fcf99)), closes [#324](https://github.com/visulima/visulima/issues/324)
* **vis:** port sherif lint rules and add migrate sherif command ([243324b](https://github.com/visulima/visulima/commit/243324b440a31831b6c6d93219d8cb3a3ab48495))
* **vis:** prune workspace lockfile in docker scaffold ([d1c0904](https://github.com/visulima/visulima/commit/d1c090425d130b3e18b6e64e44fe81eb1e08b923))
* **vis:** rebuild dashboard with Hono SSE + Vite + shadcn/ui ([f9df814](https://github.com/visulima/visulima/commit/f9df814683c6a1c967d8cbe15bee1b13959b5ab7))
* **vis:** redesign audit HTML report + add --explain AI helper ([6b0ab9f](https://github.com/visulima/visulima/commit/6b0ab9ffe36c732a4ac0c05a4ad9453d51fbe89b))
* **vis:** redesign dashboard with Nothing-inspired UI ([7cfc81d](https://github.com/visulima/visulima/commit/7cfc81d8592cdfda0086700363dbeac39650d1d7))
* **vis:** redesign TUI with 3-view architecture and NX-style layout ([72da46f](https://github.com/visulima/visulima/commit/72da46fd9dac1227c0abc80709196e7c9b89c017))
* **vis:** release features + npm pretrust ([#719](https://github.com/visulima/visulima/issues/719)) ([c19a814](https://github.com/visulima/visulima/commit/c19a8142ccf0bc86ce232c9aaa7f79f3bf7c21f2))
* **vis:** release manager subsystem ([#679](https://github.com/visulima/visulima/issues/679)) ([0a41889](https://github.com/visulima/visulima/commit/0a418897062a164ad7e8034eab77a7f70a3817e1)), closes [#620](https://github.com/visulima/visulima/issues/620)
* **vis:** replace inline TUI with full-screen Nx-style interactive task runner ([1409aad](https://github.com/visulima/visulima/commit/1409aad879c713051bba12298a3feb1d5ba852f2))
* **vis:** replace prek runner with in-process hook dispatcher ([659ba07](https://github.com/visulima/visulima/commit/659ba07fc311c36783e8900188b9753276a961fe))
* **vis:** rewrite doctor with TUI store and live scan progress ([84f4923](https://github.com/visulima/visulima/commit/84f492376ef9129781464b26a50b1954b7e3b206))
* **vis:** route dlx/exec through the runtime resolver (phase 1) ([5186df4](https://github.com/visulima/visulima/commit/5186df43a850bc8b0642608643095faa8b1ebc6f))
* **vis:** route install/add/remove/dedupe through runtime resolver (phase 1) ([8aaa3e1](https://github.com/visulima/visulima/commit/8aaa3e1d8f9ac73debfd6fc81808b570a25a1337))
* **vis:** route remaining pm verbs through runtime resolver (phase 1) ([e18a44f](https://github.com/visulima/visulima/commit/e18a44f975ce6b744c5e6a9237e056de8a5f230e))
* **vis:** runtime multi-tool ([#683](https://github.com/visulima/visulima/issues/683)) ([ee84daa](https://github.com/visulima/visulima/commit/ee84daa56434bfb487abccd27e9e2661c0492132))
* **vis:** scan npm-shrinkwrap.json with precedence ([ae907f1](https://github.com/visulima/visulima/commit/ae907f18e560eed7c80c7738650330909a254148))
* **vis:** scope banned-deps rules with packages/paths globs ([82fbaf2](https://github.com/visulima/visulima/commit/82fbaf2ffac946f032fc872ee2a428989ebf8c57))
* **vis:** secure-by-default install/add and lint cleanup ([28df4c4](https://github.com/visulima/visulima/commit/28df4c40504b7414460c57ef563593cfe14c5eeb))
* **vis:** security check on by default for update, add --no-security ([e8db4c8](https://github.com/visulima/visulima/commit/e8db4c88a4c64038ca00c46b2a63083fee224637))
* **vis:** set terminal title to project name on startup ([204622a](https://github.com/visulima/visulima/commit/204622acd943ccad738b33f5e945190e38f5839f))
* **vis:** show flakiness table on successful runs too ([085b219](https://github.com/visulima/visulima/commit/085b219a4472ceb0fd2f507c7bc3b3b1780a014a))
* **vis:** skip ignored paths in sort-package-json ([74215c0](https://github.com/visulima/visulima/commit/74215c06fd0e0f562b97e803a95b9e662e9980e2)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** source-mapped, code-framed task failure rendering ([95b2343](https://github.com/visulima/visulima/commit/95b2343d7299ab8537c5a4ef0205ddeee9146c58))
* **vis:** split ai into nested subcommands, add discovery, unify cache type filter ([51d2b5e](https://github.com/visulima/visulima/commit/51d2b5ee9fdfcee0cbd4d5e5b9f2f1d08f9ef2ea))
* **vis:** support extends in vis.config.ts ([70d7b36](https://github.com/visulima/visulima/commit/70d7b36b362b0a7340e4717bdae12db355bf05e9))
* **vis:** surface leftover migration references in vis doctor ([ebd3a48](https://github.com/visulima/visulima/commit/ebd3a4841a736209cdbf2641ac6e27ec2e69f886))
* **vis:** surface peer-dependency hint after install ([4a140b0](https://github.com/visulima/visulima/commit/4a140b0d8e80f3dda82d0af645272e1149867d02))
* **vis:** surface retried-but-passed tasks and add CI log grouping ([2bdceaa](https://github.com/visulima/visulima/commit/2bdceaacf3f69c99a08c9e1b3b6eda0ee3528cd2))
* **vis:** task-runner feedback fixes + CI hook skip ([#696](https://github.com/visulima/visulima/issues/696)) ([450412c](https://github.com/visulima/visulima/commit/450412cb92eee1397edaa46447128b1487d06369))
* **vis:** translate remote prek hooks, file filters, and deps ([2705c8f](https://github.com/visulima/visulima/commit/2705c8f99e287bb93d0865361f376bafa8043736))
* **vis:** translate syncpack isBanned versionGroups to policy.bannedDeps ([f95d01b](https://github.com/visulima/visulima/commit/f95d01bda6a5add3f7fa0d48c1c955942b5c7fc3))
* **vis:** typed errors for vis config loader ([0dce143](https://github.com/visulima/visulima/commit/0dce143247ba695eb7fa46f3b59c709c473bdc57))
* **vis:** update secrets command for new scanner API + docs ([00bb0f0](https://github.com/visulima/visulima/commit/00bb0f057237e0ce88043f2c120d23b84f59d818))
* **vis:** use concurrent process runner with bounded output buffering ([901c02f](https://github.com/visulima/visulima/commit/901c02fc5a5e131c1d3316c869b321390de901a4))
* **vis:** user-defined customTypes for vis lint ([51fa21f](https://github.com/visulima/visulima/commit/51fa21f4193913f64e4abcd1dc9f97322dd21553))
* **vis:** validate runtime selection in run (phase 1) ([efaa952](https://github.com/visulima/visulima/commit/efaa95251519ad4ed3db77ed42421fd85756dbb2))
* **vis:** vis hook run/list/validate, migrate --dry-run, runner extras ([bce23d9](https://github.com/visulima/visulima/commit/bce23d912790f9fc2eafa7ce4596e66d0a70e97e))
* **vis:** watch keybinds and timeout escalation ([3181bb5](https://github.com/visulima/visulima/commit/3181bb50986b4d7e924a2d5b053a9883228ab08f))
* **vis:** wire marshall env-var matrix into install/audit/check + add keys-refresh ([e1e2d6c](https://github.com/visulima/visulima/commit/e1e2d6c2dc81cfdf442b6f75b6497150b368565f))
* **vis:** worktree-aware shared task cache with --scope flag ([4328542](https://github.com/visulima/visulima/commit/4328542a9abfa16a40fa62cfe9e8d688eb0d9d81))
* **web:** auto-generate packages page from workspace metadata ([623e520](https://github.com/visulima/visulima/commit/623e5207693a7fe720f5f2f179593a3654c880e3))

### Bug Fixes

* add tabular to dep ([92d578e](https://github.com/visulima/visulima/commit/92d578e7e2ce558f5e8947bd1d9c2b1da879e351))
* added [@bomb](https://github.com/bomb).sh/tab ([8be4063](https://github.com/visulima/visulima/commit/8be40636caff4e7eb4776869bb71e11cc6c76298))
* added missing deps ([de0522f](https://github.com/visulima/visulima/commit/de0522f18286b23489cf6a51007ef3a4e7c5fd76))
* added tabular to the excluded packges ([20799d6](https://github.com/visulima/visulima/commit/20799d66f3cf73381b7fd3e7bd8776401eef399f))
* **ci:** address review findings — injection, perms, defaults, fetch hardening ([0192278](https://github.com/visulima/visulima/commit/0192278b63a0178262c08a3d77fa0e832d085147))
* **ci:** publish native addons via local semantic-release plugin ([974beb2](https://github.com/visulima/visulima/commit/974beb2d021e7b2afc86b958bd2137be88d2f464))
* declare libc on linux binding subpackages ([078b31f](https://github.com/visulima/visulima/commit/078b31f1a9029487c86651e75ecdad70f02b37e8)), closes [npm/cli#4828](https://github.com/npm/cli/issues/4828)
* fixed spacing ([1544af2](https://github.com/visulima/visulima/commit/1544af21294edaaf5799846e6c6063c86def3d29))
* moved deps to dev dep ([62a47f2](https://github.com/visulima/visulima/commit/62a47f29b182b202c9956819f3b4a32da38c14cd))
* **release:** patch NAPI version-check string and ship fresh loader on release ([0676e33](https://github.com/visulima/visulima/commit/0676e336f453c9ae38c9f3a5fbbb675f9bff7ea0))
* resolve eslint errors in fmt, jsdoc-open-api, vis ([43bf450](https://github.com/visulima/visulima/commit/43bf45081e46b042a08b555c3fcb60391b82d06f))
* resolve failing tests across multiple packages ([2b4b6f0](https://github.com/visulima/visulima/commit/2b4b6f04169b60fdc4cf77b293015436a272c0fb))
* **storage-client:** percent-encode user fields in defaultFingerprint ([7c78a0f](https://github.com/visulima/visulima/commit/7c78a0f9512e2a673b941d80839e9f1e86b7b5d0))
* **task-runner:** resolve workspace .bin binaries in spawned tasks ([69bd30c](https://github.com/visulima/visulima/commit/69bd30c95fb1e70aba1f7c5b4d3d17b8f0465c11))
* **task-runner:** tolerate dev-only dependency cycles ([#664](https://github.com/visulima/visulima/issues/664)) ([9ad384e](https://github.com/visulima/visulima/commit/9ad384e34927b40823ae104d6b05a581dcd05705)), closes [#411](https://github.com/visulima/visulima/issues/411)
* **tooling:** resolve eslint and formatting issues ([399d292](https://github.com/visulima/visulima/commit/399d29282be5b29bb26b4e5b24d45e2a6cdeeca3))
* **tsconfig:** add node types and fix implicit any parameter ([1744d82](https://github.com/visulima/visulima/commit/1744d82a07fca03f2e6ff660b918e9b2623acf69))
* **tui:** apply upstream ResizeObserver NaN guard and measurement extraction ([bcd4fd1](https://github.com/visulima/visulima/commit/bcd4fd16e7e0fda7d3de09657dfe76ce46fa370a))
* **tui:** inline component and hook barrel exports in ink entry ([1cf8dd2](https://github.com/visulima/visulima/commit/1cf8dd25c91a2001268fb9d964d95df649bf7832))
* **tui:** prevent interactive apps from exiting on beforeExit ([449e84c](https://github.com/visulima/visulima/commit/449e84ca739d9dd48728f40ad9514359306f9527))
* **vis,secret-scanner:** windows absolute-path handling ([b1a3d67](https://github.com/visulima/visulima/commit/b1a3d673b3fe4f918c44b1cd33b62bf15d3687fc))
* **vis,tui:** fix 10 code review issues across TUI components ([3410347](https://github.com/visulima/visulima/commit/34103473cb661cca4187661e59b396eecff1bdec))
* **vis,tui:** validate directory in detectPm and use useLayoutEffect in StaticRender ([de53e9b](https://github.com/visulima/visulima/commit/de53e9b7a944a3778f0d10f1daa1653a1063d9b3))
* **vis:** 1 bug fix + 2 perf ([fdf3eb8](https://github.com/visulima/visulima/commit/fdf3eb86c19b471fd9891721e83fff7578df1da0))
* **vis:** add explicit type annotation for isolatedDeclarations compatibility ([235d389](https://github.com/visulima/visulima/commit/235d389f8fd3ffa4de2d867eaff781dccd99be20))
* **vis:** add explicit type annotations for isolatedDeclarations compatibility ([5a5f35c](https://github.com/visulima/visulima/commit/5a5f35cd0e92aff38f4c7bd8f31dda5e813ff568))
* **vis:** add missing space and drop extra line in update progress UI ([db1bac1](https://github.com/visulima/visulima/commit/db1bac1ecff50eac682a5cb33958cd30e4da2bf6))
* **vis:** address audit findings on dashboard + visx + defineConfig refactor ([1eb8ae5](https://github.com/visulima/visulima/commit/1eb8ae5820d425780b9f5c05f153b68fe74a8a36))
* **vis:** address coderabbit feedback on ecosystem updates ([#654](https://github.com/visulima/visulima/issues/654)) ([049f0b4](https://github.com/visulima/visulima/commit/049f0b40aa890978b43104cd15f238800d62d981))
* **vis:** address dlx first-run gate review comments ([6b833d1](https://github.com/visulima/visulima/commit/6b833d105f0827a3a41140e646d3b548509ccd2d))
* **vis:** address ecosystem-update review findings ([88ac870](https://github.com/visulima/visulima/commit/88ac8703eaab7ad9741aa94a4addf77d618a2464))
* **vis:** address review findings on services + inference ([c191cbc](https://github.com/visulima/visulima/commit/c191cbc3661a2885488daa44554b642e64785e52))
* **vis:** address review findings on watch UX bundle ([edee703](https://github.com/visulima/visulima/commit/edee7038fe23a488791682dd8ce5c469b40a3e8c))
* **vis:** align native binding version check with package version ([4075bae](https://github.com/visulima/visulima/commit/4075bae7c37a4e34fc1416cba7bad1436e3f8090))
* **vis:** apply pnpm !-exclusions and root .gitignore in workspace resolver ([b08a1be](https://github.com/visulima/visulima/commit/b08a1be4391e362dca4f935541362bae01b859d9)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** bump stale workspace dep versions so Nx links them ([448ce87](https://github.com/visulima/visulima/commit/448ce87dd146bd696fd0cb0b5ad6deabb7ffc9d6))
* **vis:** bundle react stack to dedupe react copies ([#672](https://github.com/visulima/visulima/issues/672)) ([fc35522](https://github.com/visulima/visulima/commit/fc35522a8414922c0b99a60c2f13d73e4767a6ac))
* **vis:** clean up dashboard audit nits — typos, dead code, redundant calls ([46a5c0e](https://github.com/visulima/visulima/commit/46a5c0ed8116f79c0307d51a1eb7c9d8ae419dde))
* **vis:** clear lint findings in hook dispatch, builtins, and util ([d05204c](https://github.com/visulima/visulima/commit/d05204c9a88d300b2b4ba3c2dd4169a9860a1d86))
* **vis:** coalesce wheel-burst input and group sort-package-json TUI ([97aa78b](https://github.com/visulima/visulima/commit/97aa78bc445fc234e1473986a867e70f8d15d7b4))
* **vis:** correct flag name in conflicting-schema error (--projects) ([#667](https://github.com/visulima/visulima/issues/667)) ([c56122b](https://github.com/visulima/visulima/commit/c56122bc6bc654e4a9e118e96b9ba852bc9b784f))
* **vis:** declare missing editorconfig field on VisConfig type ([4a33428](https://github.com/visulima/visulima/commit/4a334285b396ee41a1dbe507eb27fb2894055463))
* **vis:** disable class-methods-use-this for tui lifecycle ([182c972](https://github.com/visulima/visulima/commit/182c9727dcbef66a8609a864133fb2869bd2d9c4))
* **vis:** drop duplicate --no-color global option ([c50879a](https://github.com/visulima/visulima/commit/c50879a7ab2b195b4decf81d2cca5d3a39b8f137))
* **vis:** drop pinned packageManager from release test fixtures ([d8c6a35](https://github.com/visulima/visulima/commit/d8c6a35326b12d5785cc8060a5aadb4cdc3d75be))
* **vis:** dump successful task output after TUI exit ([ab51784](https://github.com/visulima/visulima/commit/ab517843910dadf543575c57466c5da01ef9401d))
* **vis:** enhance PATH inside ephemeral service bootstrap config ([30c6364](https://github.com/visulima/visulima/commit/30c6364cceff0d3c48fe5e7e4a996b77a1ed224c))
* **vis:** escape control chars in shell history ([86471d2](https://github.com/visulima/visulima/commit/86471d27d68d9790eae005e5d2dfe561efbae700))
* **vis:** exclude native binding deps from unused dependency check ([0e8409e](https://github.com/visulima/visulima/commit/0e8409e66676803fb1494fa32df64cdc44969966))
* **vis:** exit explicitly after cli.run settles ([2dc28e2](https://github.com/visulima/visulima/commit/2dc28e2d0d735526c9c551aeae72af63a2deee4d))
* **vis:** expand {projectRoot}/{projectName} tokens in task outputs ([d32a206](https://github.com/visulima/visulima/commit/d32a206dde082276f3fe06c032d07373a0c9a59e))
* **vis:** expand StagedConfig type and support Bun object-form workspaces ([af810bc](https://github.com/visulima/visulima/commit/af810bc10a512ec0ed390152e9d59ece681f7360))
* **vis:** expand windows 8.3 short names in workspace containment ([dbfe9b1](https://github.com/visulima/visulima/commit/dbfe9b152154b1f7526d7e0cbfd48cd0d94e6cc0))
* **vis:** fall back to package.json deps when pnpm/bun have no catalogs ([8da8e19](https://github.com/visulima/visulima/commit/8da8e190a40abc22e18e3af740a594edc8cc382d))
* **vis:** filter truncated SBOM hashes that fail CycloneDX 1.6 schema validation ([34c7b22](https://github.com/visulima/visulima/commit/34c7b2268f68eac1095835aa65e21f998c3a63dc))
* **vis:** fix broken lib-a dep in sample workspace example ([538b7d4](https://github.com/visulima/visulima/commit/538b7d42d0b09313ff87342143f0c7502788092b))
* **vis:** fix failing tests across tui, catalog, and pm-runner modules ([1c29189](https://github.com/visulima/visulima/commit/1c29189ad39061085cc10ca316d1128d52e88811))
* **vis:** fix tips CI test by resetting modules before doMock ([c578ef5](https://github.com/visulima/visulima/commit/c578ef55c1176397448136c8e190992cdf50eb08))
* **vis:** fix Windows-only release test failures ([158a6a3](https://github.com/visulima/visulima/commit/158a6a39a69d3a59bba9503c1fbcde19048378fc))
* **vis:** fixed types ([ff39190](https://github.com/visulima/visulima/commit/ff39190d92644bf592cbb1df81d69c224ede2bff))
* **vis:** forward config.namedInputs to the task runner ([02201de](https://github.com/visulima/visulima/commit/02201ded24b2881df8d6f7f0e6c573f4bd3123dc))
* **vis:** group failed tasks in ci log output ([0fb8678](https://github.com/visulima/visulima/commit/0fb8678d9b66c6b587fb113310cfe9abce9aa6d0))
* **vis:** harden dashboard server, metrics, and live UI ([be4c6a1](https://github.com/visulima/visulima/commit/be4c6a134410ef9e2b893d57ee6e2c1b163c4b88))
* **vis:** harden dlx first-run gate per review ([a370a57](https://github.com/visulima/visulima/commit/a370a579c4df1f6852bd9591701ce85ff674401c))
* **vis:** harden extraTypes per review ([8b56f48](https://github.com/visulima/visulima/commit/8b56f48fce55ac133bd20f181133ad17e06a9825))
* **vis:** harden marshall pipeline and failure-render ANSI stripping ([22dc431](https://github.com/visulima/visulima/commit/22dc431ac3e841a2a342f297673b4d5f1a0a8a43))
* **vis:** harden vis generate edge cases and migrate moon templates ([ed37000](https://github.com/visulima/visulima/commit/ed3700059e34c2fb563890edf49fd6050ddfad37))
* **vis:** hash expanded command so token-driven cache keys vary per affected set ([636b1ac](https://github.com/visulima/visulima/commit/636b1ac843381cf7df3fec844431ec0123b5f565))
* **vis:** improve devcontainer TUI scrolling, mount suggestions, and review fixes ([6bb03da](https://github.com/visulima/visulima/commit/6bb03dae9f48d9a6461bdfce2ad29da3f16c4ecf))
* **vis:** isolate git env vars in staged integration tests ([18900a1](https://github.com/visulima/visulima/commit/18900a126bfb16f6d70ab81cbe5248720b03ac40))
* **vis:** isolate loadNpmrc test from host ~/.npmrc ([a7016d6](https://github.com/visulima/visulima/commit/a7016d6ce8770c1d462ebfb9b2dab530fcedac5d))
* **vis:** key doctor cache on the resolved npm lockfile ([628a21d](https://github.com/visulima/visulima/commit/628a21d62285d6299fe399409783c297c64f9e1b))
* **vis:** make write guard github/gitlab asymmetry explicit ([0202fd9](https://github.com/visulima/visulima/commit/0202fd99e920173cbbb5e9711bb2df9528d25e42))
* **vis:** measure update list viewport for scrollbar ([4451cd3](https://github.com/visulima/visulima/commit/4451cd3726598ad1848c61800410f6d3146ec817))
* **vis:** move default task cache out of source-bearing .vis/ ([b76ee30](https://github.com/visulima/visulima/commit/b76ee303c94eb69cccb40fe2f49afb8c7569630b))
* **vis:** name the actual lockfile in npm pruner messages ([c783683](https://github.com/visulima/visulima/commit/c78368392930c3eafdb6e0c056535217665b2f07))
* **vis:** narrow secret-scanner baseline to string path in secrets handler ([9bc36e9](https://github.com/visulima/visulima/commit/9bc36e9e780a25d542417361d31403613d4c2c5a))
* **vis:** overhaul TUI with pail InteractiveManager and tabular layout ([ecab9ff](https://github.com/visulima/visulima/commit/ecab9ffc61531b76a58b89202401f1266a5decea))
* **vis:** parse pnpm v11 multi-document lockfiles ([94024b6](https://github.com/visulima/visulima/commit/94024b65310ab70ef4a3d4fed93f4987203f4a57))
* **vis:** preserve probe error on close failure and clamp formatAge ([f1d71d6](https://github.com/visulima/visulima/commit/f1d71d63a5432fc2ed8c09c9a0a87e4e59b83b0b))
* **vis:** prune npm-shrinkwrap.json into the Docker context ([ecfb54c](https://github.com/visulima/visulima/commit/ecfb54c7c515a14509c71458468c99c000b07d21))
* **vis:** raise timeout for exposed-files preset tests to 15s ([433db73](https://github.com/visulima/visulima/commit/433db7319ecf4720664bc199582d571ea6a3630b))
* **vis:** read bun minimumReleaseAge from bunfig.toml, not package.json ([78fe9f4](https://github.com/visulima/visulima/commit/78fe9f40452ddfc93d4bd3d66ec49f269b6085e6))
* **vis:** reconcile run status-line task counts ([8ebee32](https://github.com/visulima/visulima/commit/8ebee32912227176ff1f361f37b2ea856d780895))
* **vis:** recover -- passthrough in generate and create commands ([688e6a9](https://github.com/visulima/visulima/commit/688e6a9b58766b341cc510d048669b753a30345a))
* **vis:** regenerate vis-config schema for the runtime field ([1de4ef0](https://github.com/visulima/visulima/commit/1de4ef0f50b6620f981b081b6ff746306b948a76))
* **vis:** release stdin and label persistent quits in dynamic TUI ([7350547](https://github.com/visulima/visulima/commit/7350547363fcbd4ec4d845d2194c22188605f34f))
* **vis:** render task failure block lazily at the consumer ([cb35aa7](https://github.com/visulima/visulima/commit/cb35aa78550408b462e9a1ec2af3eddb65a27b87))
* **vis:** replace editorconfig with ec4rs binding ([3a83ed0](https://github.com/visulima/visulima/commit/3a83ed0f9de3e4202dfa51cf9bf4e6d8c3b0134d))
* **vis:** require explicit opt-in to apply ecosystem updates ([#663](https://github.com/visulima/visulima/issues/663)) ([90cf12d](https://github.com/visulima/visulima/commit/90cf12dffa9dd53cc21849e9a41488dfbe2c8221))
* **vis:** resolve eslint errors ([b9ee58b](https://github.com/visulima/visulima/commit/b9ee58b179588fa9f3c08178f26dac7cc8e7f6c5))
* **vis:** resolve lint + Windows test failures from [#655](https://github.com/visulima/visulima/issues/655) ([#673](https://github.com/visulima/visulima/issues/673)) ([de2586d](https://github.com/visulima/visulima/commit/de2586dd1e04b8c61cc9f6fff05ecb666881253d))
* **vis:** resolve test failures across multiple modules ([5728d8a](https://github.com/visulima/visulima/commit/5728d8aabae0fb0bb8c64527f61b8663b73148f2))
* **vis:** resolve tsc errors in create handler and watch keybinds ([033760d](https://github.com/visulima/visulima/commit/033760d83c8a7252dadbd716ecd04f80f54816e9))
* **vis:** resolve type errors across commands, tui and utils ([187d460](https://github.com/visulima/visulima/commit/187d4607732799ac1711d2097f90666674850c75))
* **vis:** run persistent tasks under a PTY in the live TUI ([77b2a26](https://github.com/visulima/visulima/commit/77b2a263b9563f8ee894671f910e013f2c95077a))
* **vis:** stop corepack prompt hanging release pm probes ([ddb5f2d](https://github.com/visulima/visulima/commit/ddb5f2de908ffe187162ad13d3f1cd7024a4b6c8))
* **vis:** stop Windows test hangs; start fallow dead-code cleanup ([e87ca70](https://github.com/visulima/visulima/commit/e87ca708223560775c2bd9ec7a59e1aa5853b5de))
* **vis:** support Bun object-form workspaces in migration catalog handling ([f44a17f](https://github.com/visulima/visulima/commit/f44a17fe7836febfac4012f744438df70f36af6b))
* **vis:** tighten update command view and reduce duplicated security warnings ([4002b43](https://github.com/visulima/visulima/commit/4002b4379aadd00bac5c5e3d9c4eb5796b9d7b3d))
* **vis:** TUI polish - compact split, responsive layout, double output fix ([e0487ea](https://github.com/visulima/visulima/commit/e0487ea735ecc2734046ccaedc9588a8ca165674)), closes [#1e1e1e](https://github.com/visulima/visulima/issues/1e1e1e)
* **vis:** unbreak full build — exclude variable-import modules from dynamic-import-vars ([#712](https://github.com/visulima/visulima/issues/712)) ([29d46eb](https://github.com/visulima/visulima/commit/29d46eb719de11ab8f09e5303748264607b04fe3)), closes [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697)
* **vis:** use camelCase option names for cerebro CLI flags ([7f187a5](https://github.com/visulima/visulima/commit/7f187a557eb85ced5e2995b4e1a7cebc61484c45))
* **vis:** use default colorize import ([2b95ad2](https://github.com/visulima/visulima/commit/2b95ad28207e699161ed201a43f175a630a06c61))
* **vis:** use platform-aware PATH delimiter in toolchain detection ([0a1294f](https://github.com/visulima/visulima/commit/0a1294f3bcf9265e6908e15dfdcffb439b5f0e81))
* **vis:** version the packument cache so stale entries can't blind marshalls ([6741f55](https://github.com/visulima/visulima/commit/6741f551ed9c1a28a2184672ed644dd06344c93b))
* **vis:** warm default ruleset for exposed-files preset tests ([9c76250](https://github.com/visulima/visulima/commit/9c76250d2ee6e8e2be878e5dcfb149d38126d60d))
* **vis:** wire s1ngularity into the vis inspect dispatch ([0e355eb](https://github.com/visulima/visulima/commit/0e355eb44acfcf50caf09f7b0954038def735278))
* **vis:** wrap native crate-type array to satisfy toml lint rule ([9470654](https://github.com/visulima/visulima/commit/94706547342291197afb8babd5d2929ae9e0bb9b))

### Performance Improvements

* **vis:** fast-path local .bin in exec command ([#716](https://github.com/visulima/visulima/issues/716)) ([dec9d37](https://github.com/visulima/visulima/commit/dec9d37829ded30c7be0c0c9d4649f726b8fbe94))
* **vis:** skip heap-tuning re-exec for light commands (~290ms) ([885aebe](https://github.com/visulima/visulima/commit/885aebe0993210727f82918cb0474e14a8414ae6))
* **vis:** wrap immutable TUI components with StaticRender ([00e47e9](https://github.com/visulima/visulima/commit/00e47e9f7a6c562570e0b090b7940389451aa1ef))

### Documentation

* re-scope RFCs against what task-runner/vis already ship ([d6cf42c](https://github.com/visulima/visulima/commit/d6cf42c964b738c9872fb205b8c90b99bc7655e0))
* **task-runner,vis:** add nub MIT attribution to ported native code ([9305f59](https://github.com/visulima/visulima/commit/9305f592da38dd13a179ef1af75fb0c8f5d84693))
* **vis:** add AI integration guide ([a6dbbe0](https://github.com/visulima/visulima/commit/a6dbbe0bf8c03519764ff41da9efdd4cb4439b77))
* **vis:** add ai/list pages, stub 18 commands, refresh flags ([71b81ca](https://github.com/visulima/visulima/commit/71b81ca8704548bca0ec33437854476eb425c411))
* **vis:** add MARSHALL_DISABLE_S1NGULARITY to shell-alias guide ([fee4979](https://github.com/visulima/visulima/commit/fee4979338cd255ee5c4ff1e52e99e545695e4d7))
* **vis:** add migration sources to credits section ([2caddce](https://github.com/visulima/visulima/commit/2caddcea6755bdc73780b559243cc27d4f2d48f7))
* **vis:** add vltpkg/security-archive attribution ([019d6fd](https://github.com/visulima/visulima/commit/019d6fd4d4426991f2fb31450f72616b14874aff))
* **vis:** correct and complete command reference ([b8c6c11](https://github.com/visulima/visulima/commit/b8c6c11e289c509a7d479e2371d8df63b710ce9b))
* **vis:** correct cold-start profile with measured findings ([d02a8c1](https://github.com/visulima/visulima/commit/d02a8c1f2212ce61a5ecf9f396976f1031996557))
* **vis:** correct vis generate partial detection and lock CLI surface ([45b40a0](https://github.com/visulima/visulima/commit/45b40a072ffd61274309b3dbe63a3413e764cb9d))
* **vis:** cover template introspection in AI guide and skill ([7763283](https://github.com/visulima/visulima/commit/7763283dfd0f94dc8ef25800fa9f48e6d7888c8e))
* **vis:** document --last-commit and nested hook/migrate/cache commands ([a1f14d7](https://github.com/visulima/visulima/commit/a1f14d7ff5c1bfa2b038501f3c83c458746d3f31))
* **vis:** document doctor command and Phase 2 watch/signal flow ([4e66350](https://github.com/visulima/visulima/commit/4e663505be135666757d9e90bbfd033f66466220)), closes [doctor#runtime](https://github.com/visulima/doctor/issues/runtime)
* **vis:** document json deps, sync fields, post-sort flags ([d244ddd](https://github.com/visulima/visulima/commit/d244ddd2b2e88d53e756fef57e4024cd46a57430))
* **vis:** document layered configuration ([9a0f303](https://github.com/visulima/visulima/commit/9a0f3037f94992887e3551fbcd72f2dc73260305))
* **vis:** document lockfile supply-chain verification ([05c338f](https://github.com/visulima/visulima/commit/05c338f55f7069ed59018e64be3d24016ab3fb66))
* **vis:** document missing cache subcommands and run flags ([cf093a1](https://github.com/visulima/visulima/commit/cf093a1879ff414d0500ac91d76bba98352ed97e))
* **vis:** document new update command options and configuration ([3e72240](https://github.com/visulima/visulima/commit/3e72240dbddebb3abf896a6c941e713ba460a73d))
* **vis:** document patchedDependencies supply-chain check ([b373960](https://github.com/visulima/visulima/commit/b373960d6d7dc38db9eeb8437cec33d47f9102ab))
* **vis:** document s1ngularity marshall in add/update/inspect ([6a14d5c](https://github.com/visulima/visulima/commit/6a14d5c190a6125817abe9c3e35afde87893228a))
* **vis:** document vis lint and mark syncpack item 6 shipped ([73cbd44](https://github.com/visulima/visulima/commit/73cbd4457810a91ecce99856522904885e80c4d6))
* **vis:** mark `${affected.files}` token wiring as shipped ([e4d306e](https://github.com/visulima/visulima/commit/e4d306e5ddd1eba30a404bf3d03efc5d976f0e9a)), closes [#6](https://github.com/visulima/visulima/issues/6)
* **vis:** mark syncpack ports shipped, link [#622](https://github.com/visulima/visulima/issues/622) ([2fdb8de](https://github.com/visulima/visulima/commit/2fdb8de9d1b6946208a34a4da491918820f8c815))
* **vis:** mention ecosystem updates in README and ci-cd guide ([1577e95](https://github.com/visulima/visulima/commit/1577e95accc4a91a67ece2c7a25ad1a8b26bc784))
* **vis:** mention TURBO_API fallback in help text and migrate hint ([f9bd7ac](https://github.com/visulima/visulima/commit/f9bd7acd7a53837e40376f9b0dcf54040bbc50a1))
* **vis:** spec for layered configuration ([bcd830d](https://github.com/visulima/visulima/commit/bcd830dc9f1ed7e9dfc39f91649f839afe29bd87))

### Styles

* cs fixes ([2a960bb](https://github.com/visulima/visulima/commit/2a960bb1772c9dc70080e2d75d3a0d827034e294))
* cs fixs ([0666662](https://github.com/visulima/visulima/commit/066666293c50cde41c796dc38b4b62c48531a3c0))
* **vis:** clear pre-existing eslint findings in run handler ([ba423ad](https://github.com/visulima/visulima/commit/ba423adad677c2a9ffb6051743e463a33cb44541))
* **vis:** prettier/eslint conformance sweep ([dd200bd](https://github.com/visulima/visulima/commit/dd200bd84c022f5fd8819ce23bab2c1c4cace1ed))

### Miscellaneous Chores

* add fallow code-intelligence across all packages ([a3b4821](https://github.com/visulima/visulima/commit/a3b48215002e86fed20f2973038b5d4a0aa1ce04))
* added [@bomb](https://github.com/bomb).sh/tab to exclude ([6e3839e](https://github.com/visulima/visulima/commit/6e3839e5973bac479d6b2e0cb2c3d3c59db3d416))
* added fixtures to prettier ignore ([13bda29](https://github.com/visulima/visulima/commit/13bda2942d5d95fedeec7c07937fdfc37cf960c7))
* added missing version key ([036d86e](https://github.com/visulima/visulima/commit/036d86e6cfa078e4f651327f630cec721f1bbc47))
* added og images ([02d9d1e](https://github.com/visulima/visulima/commit/02d9d1e47be3ce75679ea89e857dc4e4bfe4946b))
* **api-platform:** apply pending lint and source updates ([3fb0043](https://github.com/visulima/visulima/commit/3fb0043a4cf35f752ca89a09a077100ae0142da8))
* apply linting and formatting fixes across packages ([5d150a5](https://github.com/visulima/visulima/commit/5d150a578f9ce861c791843c683deeb849b774a9))
* bump engines.node to ^22.14.0 || >=24.10.0 ([c3d0931](https://github.com/visulima/visulima/commit/c3d0931d1504e4f21ebf50ea680cfa7ce4ba15ce))
* catalog refresh + task-runner binding bump to 1.0.0-alpha.8 ([ff4548a](https://github.com/visulima/visulima/commit/ff4548a5678c992048a57e73c310757733c04756))
* **ci-stability:** green CI across vis, native, lint, tests, attw ([#651](https://github.com/visulima/visulima/issues/651)) ([d4eb684](https://github.com/visulima/visulima/commit/d4eb684b5f75c818c9251048c605a0ed54a268e3))
* commit pnpm-lock and vis syncpack roadmap ([5138981](https://github.com/visulima/visulima/commit/5138981ee04b45900c6cf1ba41f8e18025d4ba63))
* **deps:** bump rust crates to current majors ([3a1d9bb](https://github.com/visulima/visulima/commit/3a1d9bb7f6e2c6b2d3862e212ae62707d60815cc))
* **fallow:** resolve dead-code findings ([c4125d5](https://github.com/visulima/visulima/commit/c4125d53e03ac9d90115399634535991927a96cc))
* fixed build ([ec156bf](https://github.com/visulima/visulima/commit/ec156bf08859e81186b74533610357d85c38f64e))
* ignore sample-workspace .vis dirs and refresh license artifact ([0f88438](https://github.com/visulima/visulima/commit/0f884380bcc7b25ac0beec5994256cc5b956a167))
* prettier sweep + catalog refresh ([5c7a610](https://github.com/visulima/visulima/commit/5c7a610d9b33d6df3eb3d3ba77b79759241ee1a4))
* re-enable antfu/if-newline in vis and secret-scanner ([bcd84de](https://github.com/visulima/visulima/commit/bcd84de019b60f6bc474852e7ae6b7da822a9185))
* re-enable jsdoc/match-description in api-platform and tighten config docs ([4ecaa31](https://github.com/visulima/visulima/commit/4ecaa315064cdd798af1ea1296be1fe52967bf9a))
* refresh generated license bundles and disposable-domain stats ([a389f38](https://github.com/visulima/visulima/commit/a389f38484788aafa8ba9b698e2dd5805a982d98))
* **release:** @visulima/vis@1.0.0-alpha.1 [skip ci]\n\n## @visulima/vis 1.0.0-alpha.1 (2026-03-26) ([2c8eb1e](https://github.com/visulima/visulima/commit/2c8eb1ede395c612fddd31317c518215f1e4ccf9))
* **release:** @visulima/vis@1.0.0-alpha.10 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.10](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.9...@visulima/vis@1.0.0-alpha.10) (2026-04-30) ([b50bc57](https://github.com/visulima/visulima/commit/b50bc577c90122fd780bd1950f5fbc8519f5d44d))
* **release:** @visulima/vis@1.0.0-alpha.11 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.11](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.10...@visulima/vis@1.0.0-alpha.11) (2026-05-04) ([4ce09cd](https://github.com/visulima/visulima/commit/4ce09cdab8c130f7902ff2678685762d2b106172))
* **release:** @visulima/vis@1.0.0-alpha.12 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.12](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.11...@visulima/vis@1.0.0-alpha.12) (2026-05-06) ([f7ab813](https://github.com/visulima/visulima/commit/f7ab8138dc971295989a0329ed89fb8ad734cc81))
* **release:** @visulima/vis@1.0.0-alpha.13 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.13](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.12...@visulima/vis@1.0.0-alpha.13) (2026-05-06) ([8b4573a](https://github.com/visulima/visulima/commit/8b4573acc970312cc02b5ad6dcd01095cb773676))
* **release:** @visulima/vis@1.0.0-alpha.14 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.14](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.13...@visulima/vis@1.0.0-alpha.14) (2026-05-07) ([976451c](https://github.com/visulima/visulima/commit/976451c45456f66e70fe4d69afd7559bbb32cc47))
* **release:** @visulima/vis@1.0.0-alpha.15 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.15](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.14...@visulima/vis@1.0.0-alpha.15) (2026-05-07) ([ded99ef](https://github.com/visulima/visulima/commit/ded99ef83cb6d142ab58832030af9e655a781618))
* **release:** @visulima/vis@1.0.0-alpha.16 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.16](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.15...@visulima/vis@1.0.0-alpha.16) (2026-05-10) ([43ab07d](https://github.com/visulima/visulima/commit/43ab07d46fdc2bf3773b36fb7b84d0cd428a722b))
* **release:** @visulima/vis@1.0.0-alpha.17 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.17](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.16...@visulima/vis@1.0.0-alpha.17) (2026-05-10) ([719cb1a](https://github.com/visulima/visulima/commit/719cb1a8af6dc3d7bf91f1e8c568fde9e59526ff))
* **release:** @visulima/vis@1.0.0-alpha.18 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.18](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.17...@visulima/vis@1.0.0-alpha.18) (2026-05-11) ([5fd25a7](https://github.com/visulima/visulima/commit/5fd25a7f6f4b6d36ecf86c86d299517a05d9b07e))
* **release:** @visulima/vis@1.0.0-alpha.19 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.19](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.18...@visulima/vis@1.0.0-alpha.19) (2026-05-11) ([cb4b86d](https://github.com/visulima/visulima/commit/cb4b86dbc42414e6a854e74c14b7a8c60ec10780))
* **release:** @visulima/vis@1.0.0-alpha.2 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.2](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.1...@visulima/vis@1.0.0-alpha.2) (2026-03-26) ([69adbdf](https://github.com/visulima/visulima/commit/69adbdff41d82ff96820a19eb32af533e63025d0))
* **release:** @visulima/vis@1.0.0-alpha.20 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.20](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.19...@visulima/vis@1.0.0-alpha.20) (2026-05-14) ([ed353ab](https://github.com/visulima/visulima/commit/ed353ab62cb9f689d62570b10217e2338fdc3e03))
* **release:** @visulima/vis@1.0.0-alpha.21 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.21](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.20...@visulima/vis@1.0.0-alpha.21) (2026-05-16) ([38b6046](https://github.com/visulima/visulima/commit/38b60468af0d43977a103404e6928f9347a46a19))
* **release:** @visulima/vis@1.0.0-alpha.22 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.22](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.21...@visulima/vis@1.0.0-alpha.22) (2026-05-19) ([3fe5332](https://github.com/visulima/visulima/commit/3fe5332f2d4b515f514cfe8ed2e7bde53fb7e7ad))
* **release:** @visulima/vis@1.0.0-alpha.23 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.23](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.22...@visulima/vis@1.0.0-alpha.23) (2026-05-20) ([8e64a66](https://github.com/visulima/visulima/commit/8e64a66b3a77c53580306d04a22b1b0a2f21c78c))
* **release:** @visulima/vis@1.0.0-alpha.24 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.24](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.23...@visulima/vis@1.0.0-alpha.24) (2026-05-26) ([b1f5502](https://github.com/visulima/visulima/commit/b1f5502306f002d3a444884df3a83d9c9fbd89c5))
* **release:** @visulima/vis@1.0.0-alpha.25 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.25](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.24...@visulima/vis@1.0.0-alpha.25) (2026-05-27) ([687f31f](https://github.com/visulima/visulima/commit/687f31fdf30b5789e97f6725dbf68c7b44755ef6))
* **release:** @visulima/vis@1.0.0-alpha.26 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.26](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.25...@visulima/vis@1.0.0-alpha.26) (2026-05-29) ([ed3da66](https://github.com/visulima/visulima/commit/ed3da66f33825060c9862d03359f132fb57390a2))
* **release:** @visulima/vis@1.0.0-alpha.27 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.27](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.26...@visulima/vis@1.0.0-alpha.27) (2026-06-02) ([9d2a668](https://github.com/visulima/visulima/commit/9d2a66893fe580811747c3cbe4d7f12841ad9a11))
* **release:** @visulima/vis@1.0.0-alpha.28 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.28](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.27...@visulima/vis@1.0.0-alpha.28) (2026-06-03) ([e25b5dd](https://github.com/visulima/visulima/commit/e25b5dd895258748984d842464ccff6a42ea344d))
* **release:** @visulima/vis@1.0.0-alpha.29 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.29](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.28...@visulima/vis@1.0.0-alpha.29) (2026-06-04) ([2b642d9](https://github.com/visulima/visulima/commit/2b642d9539915cb13e0fdf6ccdbc5d9c462e61dd))
* **release:** @visulima/vis@1.0.0-alpha.3 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.3](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.2...@visulima/vis@1.0.0-alpha.3) (2026-03-26) ([7658db7](https://github.com/visulima/visulima/commit/7658db7ee798a1b1a0203d4945b07760c9eae721))
* **release:** @visulima/vis@1.0.0-alpha.30 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.30](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.29...@visulima/vis@1.0.0-alpha.30) (2026-06-04) ([2467e20](https://github.com/visulima/visulima/commit/2467e20954e2fecc4d354b4d7dd4a733ab04f05e))
* **release:** @visulima/vis@1.0.0-alpha.31 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.31](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.30...@visulima/vis@1.0.0-alpha.31) (2026-06-06) ([227a3d4](https://github.com/visulima/visulima/commit/227a3d4903ef2f9bd1d2a9b3410f80aaeadaf764))
* **release:** @visulima/vis@1.0.0-alpha.32 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.32](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.31...@visulima/vis@1.0.0-alpha.32) (2026-06-07) ([62c9bc5](https://github.com/visulima/visulima/commit/62c9bc52b767fa33ccf548148fd3f7694061fb13))
* **release:** @visulima/vis@1.0.0-alpha.33 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.33](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.32...@visulima/vis@1.0.0-alpha.33) (2026-06-07) ([840bea1](https://github.com/visulima/visulima/commit/840bea18aa9fb1b74a403e789175fa6dc6adf2b3))
* **release:** @visulima/vis@1.0.0-alpha.34 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.34](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.33...@visulima/vis@1.0.0-alpha.34) (2026-06-08) ([00475c7](https://github.com/visulima/visulima/commit/00475c7d1b93287e796af0dfea12956bf13ad2c3))
* **release:** @visulima/vis@1.0.0-alpha.35 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.35](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.34...@visulima/vis@1.0.0-alpha.35) (2026-06-09) ([618bc19](https://github.com/visulima/visulima/commit/618bc199b57dc7b80f1ccf1e1ab2ce70e47b5061))
* **release:** @visulima/vis@1.0.0-alpha.36 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.36](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.35...@visulima/vis@1.0.0-alpha.36) (2026-06-13) ([7a84281](https://github.com/visulima/visulima/commit/7a842813b2904cdb85a09d0533ca5fc767331114))
* **release:** @visulima/vis@1.0.0-alpha.37 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.37](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.36...@visulima/vis@1.0.0-alpha.37) (2026-06-15) ([1d94b65](https://github.com/visulima/visulima/commit/1d94b65c9333caf5e9314e753a97a34c13c03d01))
* **release:** @visulima/vis@1.0.0-alpha.38 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.38](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.37...@visulima/vis@1.0.0-alpha.38) (2026-06-16) ([c66c1a8](https://github.com/visulima/visulima/commit/c66c1a89770d98591591c8e9a8072f2ad6d063af))
* **release:** @visulima/vis@1.0.0-alpha.39 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.39](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.38...@visulima/vis@1.0.0-alpha.39) (2026-06-16) ([2dbfb22](https://github.com/visulima/visulima/commit/2dbfb2257ecfc10dd1711807b7d1493ed2fd9244))
* **release:** @visulima/vis@1.0.0-alpha.4 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.4](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.3...@visulima/vis@1.0.0-alpha.4) (2026-04-08) ([a6d2d79](https://github.com/visulima/visulima/commit/a6d2d7902dc27c11c015f64bb19d9bc62cd4fce3))
* **release:** @visulima/vis@1.0.0-alpha.40 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.40](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.39...@visulima/vis@1.0.0-alpha.40) (2026-06-17) ([b2f49e4](https://github.com/visulima/visulima/commit/b2f49e48ca74316cf01199cfd9f522ba1864ff08))
* **release:** @visulima/vis@1.0.0-alpha.41 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.41](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.40...@visulima/vis@1.0.0-alpha.41) (2026-06-19) ([653e217](https://github.com/visulima/visulima/commit/653e217e7b37c7289ddc249ef5fc006785094ccd))
* **release:** @visulima/vis@1.0.0-alpha.42 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.42](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.41...@visulima/vis@1.0.0-alpha.42) (2026-06-19) ([ece2dad](https://github.com/visulima/visulima/commit/ece2dad9a4a805283df520614d80dcaab806e30d))
* **release:** @visulima/vis@1.0.0-alpha.43 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.43](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.42...@visulima/vis@1.0.0-alpha.43) (2026-06-20) ([06a4d58](https://github.com/visulima/visulima/commit/06a4d58900e6baefd398c7cb1978c163d3a1c46e))
* **release:** @visulima/vis@1.0.0-alpha.44 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.44](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.43...@visulima/vis@1.0.0-alpha.44) (2026-06-23) ([37881a2](https://github.com/visulima/visulima/commit/37881a2e7066edebf8321a3430d7889af26f13f2))
* **release:** @visulima/vis@1.0.0-alpha.45 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.45](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.44...@visulima/vis@1.0.0-alpha.45) (2026-06-30) ([c6ce72e](https://github.com/visulima/visulima/commit/c6ce72e7313156f11f77714aeee6915e99e2fb4c))
* **release:** @visulima/vis@1.0.0-alpha.46 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.46](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.45...@visulima/vis@1.0.0-alpha.46) (2026-07-01) ([59ee55c](https://github.com/visulima/visulima/commit/59ee55ce10bd6df2ef98cd69392ab443ff9b83aa))
* **release:** @visulima/vis@1.0.0-alpha.47 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.47](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.46...@visulima/vis@1.0.0-alpha.47) (2026-07-03) ([d13d861](https://github.com/visulima/visulima/commit/d13d861669bcee008755789d55c1f337faa7131b))
* **release:** @visulima/vis@1.0.0-alpha.5 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.5](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.4...@visulima/vis@1.0.0-alpha.5) (2026-04-09) ([d9ef946](https://github.com/visulima/visulima/commit/d9ef946ee2be81c7393b0feec9cb1b101e879d7c))
* **release:** @visulima/vis@1.0.0-alpha.6 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.6](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.5...@visulima/vis@1.0.0-alpha.6) (2026-04-22) ([2304040](https://github.com/visulima/visulima/commit/23040404a41d480aa0e73e80d248044e8a5c719d))
* **release:** @visulima/vis@1.0.0-alpha.7 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.7](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.6...@visulima/vis@1.0.0-alpha.7) (2026-04-22) ([e44d81b](https://github.com/visulima/visulima/commit/e44d81b6934a5301578287fddd7b33d0279608ea))
* **release:** @visulima/vis@1.0.0-alpha.8 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.8](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.7...@visulima/vis@1.0.0-alpha.8) (2026-04-22) ([23187f1](https://github.com/visulima/visulima/commit/23187f1dd1b09dd4287d4e96b55bfbeba7554649))
* **release:** @visulima/vis@1.0.0-alpha.9 [skip ci]\n\n## @visulima/vis [1.0.0-alpha.9](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.8...@visulima/vis@1.0.0-alpha.9) (2026-04-28) ([d97453e](https://github.com/visulima/visulima/commit/d97453e29b91e87c2a93b19c3f00dbbe8d714bd3))
* remove unused deprecated aliases ([#612](https://github.com/visulima/visulima/issues/612)) ([24ee546](https://github.com/visulima/visulima/commit/24ee546bcb2c17b8915622e4878797c00aa1d813))
* **repo:** apply eslint --fix and prettier --fix across packages ([#650](https://github.com/visulima/visulima/issues/650)) ([2e26a84](https://github.com/visulima/visulima/commit/2e26a84774f218f21345e9a8ecd68236b6542743)), closes [#620](https://github.com/visulima/visulima/issues/620)
* **repo:** sort package.json keys across all packages ([e1fd9ab](https://github.com/visulima/visulima/commit/e1fd9ab467ef96a98c777da1572ff6a50fcf7e71))
* sorted package.json ([b47c545](https://github.com/visulima/visulima/commit/b47c545591600fdab17d5cd3a3fbc68b61e199da))
* sorted package.json v2 ([70f0116](https://github.com/visulima/visulima/commit/70f01166709d5db1bd8cb309758e86edd4127eb5))
* update git ignore ([67ac9cf](https://github.com/visulima/visulima/commit/67ac9cfd5969f54fbbbb426b3277472f75b0d520))
* update license file ([8a84e10](https://github.com/visulima/visulima/commit/8a84e10f2077779159f2f1e186be1d461c47e043))
* update license.md ([d4fb70e](https://github.com/visulima/visulima/commit/d4fb70ec954722345967ef2c607322402d25f2d9))
* update lock file ([e58ef7c](https://github.com/visulima/visulima/commit/e58ef7c5764fc262e72504f31b4d97def449ee89))
* **vis:** add .gitignore for cache, update changelog and lint fixes ([32d5ae8](https://github.com/visulima/visulima/commit/32d5ae841e79cb436273a73003ca42e610e912a5))
* **vis:** alphabetize VisConfig members in workspace.ts ([b7869a6](https://github.com/visulima/visulima/commit/b7869a650641a55d895dbf135bfec1a94f9f50e7))
* **vis:** apply auto-fix formatting ([098aa0f](https://github.com/visulima/visulima/commit/098aa0fabf17efee373987006a9ed9bad150f69d))
* **vis:** apply eslint and formatter sweep ([d3a48c5](https://github.com/visulima/visulima/commit/d3a48c577a77864b1aae52e6061a8aad1554f273))
* **vis:** apply linter auto-fixes ([c6ca2aa](https://github.com/visulima/visulima/commit/c6ca2aa6b648fcb90ef16a24502bbc753cdce712))
* **vis:** apply pending eslint autofixes and regenerate bundled licenses ([742c613](https://github.com/visulima/visulima/commit/742c61358fcc6b07a62f3c4f688320335aeca27b))
* **vis:** apply pending lint and source updates ([f1f3a92](https://github.com/visulima/visulima/commit/f1f3a92c952d129cdcedae137de4b0e77ea787b4))
* **vis:** apply prettier and declare staged killSignal option ([23af135](https://github.com/visulima/visulima/commit/23af1357f19c22f3d4a67962ab2e28ac2ce64af1))
* **vis:** apply prettier and eslint --fix sweep ([ec64552](https://github.com/visulima/visulima/commit/ec645524984f0e767ba63b3fcaaf60e184d31edf))
* **vis:** apply prettier and eslint quote-style auto-fix ([f477246](https://github.com/visulima/visulima/commit/f47724629e5708ca45bb7891fdc03411088f0d00))
* **vis:** apply prettier and eslint quote-style auto-fix ([915d80b](https://github.com/visulima/visulima/commit/915d80b4eca4e8da8ca36154a994f9048d1c1e28))
* **vis:** apply prettier formatting ([05476bc](https://github.com/visulima/visulima/commit/05476bc9d9c1fd8a34423081159558576bfa6490))
* **vis:** bump @eslint-react/eslint-plugin + fix revealed issues ([1c19670](https://github.com/visulima/visulima/commit/1c1967040e627d29857768150a992ff1e77fd3c1))
* **vis:** bump example setup-wizard @inquirer/prompts to v8 ([1974734](https://github.com/visulima/visulima/commit/1974734c34d49c61ce62b663a999a6161e679251))
* **vis:** bundle internal deps as devDeps and extend packem hoisted exclude ([9cd6cba](https://github.com/visulima/visulima/commit/9cd6cba0ed89e26b6def141433d024c7a5851578))
* **vis:** clear all eslint warnings across vis package ([f0c513e](https://github.com/visulima/visulima/commit/f0c513ead5761ebba35379099bcfa50ee006e44f))
* **vis:** clear remaining ESLint findings across marshalls and tests ([29f87c5](https://github.com/visulima/visulima/commit/29f87c56d8c4aadfe5e270e67901435af31b8eae))
* **vis:** commit pending lint+tsc fixes ([3d7a519](https://github.com/visulima/visulima/commit/3d7a5193f729e70444bdac983afdcf39828b4ad6))
* **vis:** destructure runtime to satisfy prefer-destructuring in custom-types tests ([4802c91](https://github.com/visulima/visulima/commit/4802c912dda97ffd04182c1d9d4169c58b3c5aac))
* **vis:** drop redundant section banners and pure-WHAT docblocks ([745844b](https://github.com/visulima/visulima/commit/745844b601cf111d362718611fa7021c19f2e939))
* **vis:** drop stale planning doc and exclude sherif-lint fixtures ([6002fd2](https://github.com/visulima/visulima/commit/6002fd273242f357eb8884a1d3cfe2526c769d61))
* **vis:** enforce @stylistic/quotes — auto-fix 333 single→double quote sites ([b33bdcb](https://github.com/visulima/visulima/commit/b33bdcbb52ecba14b8088053df5653adba0b5b6e))
* **vis:** enforce curly braces and apply lint fixes ([9cf1d21](https://github.com/visulima/visulima/commit/9cf1d21f53bdb09fd93b30c7f9de758f16f8960d))
* **vis:** expand braceless if/else statements to block syntax ([85f2595](https://github.com/visulima/visulima/commit/85f259532872b6d478e96a42b8122db6730ef280))
* **vis:** expand inline if-return to block syntax ([69a6c77](https://github.com/visulima/visulima/commit/69a6c7778eb40c33fd945e85a1c11607ae8c62c5))
* **vis:** finish .vis/ cutover for stragglers ([3053347](https://github.com/visulima/visulima/commit/30533478e084b9ae84aefe191d57c672ca0797fa))
* **vis:** fix indent-binary-ops and silence default-log no-console ([9c8d5e1](https://github.com/visulima/visulima/commit/9c8d5e1cc07e6e5f3c01d0b79715f074dbda9b0b))
* **vis:** fix lint errors ([0898454](https://github.com/visulima/visulima/commit/0898454c6119b2eaf77836015bc078a8afd2a1c0))
* **vis:** housekeeping cleanup ([59a33fb](https://github.com/visulima/visulima/commit/59a33fba3ed65ae965b227d1e860e05e1b707bfa))
* **vis:** make sample-workspace tasks cacheable ([a1db143](https://github.com/visulima/visulima/commit/a1db143b57a594470b9bf5695c60a0ced18344e3))
* **vis:** merge clean/staged/hooks/docs feature branch ([f61821d](https://github.com/visulima/visulima/commit/f61821d9fb0e7f36769025edaa1d73993bf91c54))
* **vis:** migrate .prettierrc.cjs to prettier.config.js ([2caed59](https://github.com/visulima/visulima/commit/2caed5911cd31a89f4db68c570a11cc74080820a))
* **vis:** regenerate vis-config.schema.json for defaultBase ([4a847e9](https://github.com/visulima/visulima/commit/4a847e9a7e193880546c295920c29b2c67265a16)), closes [VisConfig#defaultBase](https://github.com/visulima/VisConfig/issues/defaultBase)
* **vis:** remove ~10 eslint disables and fix mid-tier violations ([6a8a960](https://github.com/visulima/visulima/commit/6a8a960289c31d495cd3d37d2b28022516c02cd5))
* **vis:** remove ~10 stale-zero/trivial eslint disables ([ffda729](https://github.com/visulima/visulima/commit/ffda72972a7d44d3b6eb2d1942897ff211811172))
* **vis:** remove ~21 eslint disables and fix the violations ([6aec6e8](https://github.com/visulima/visulima/commit/6aec6e830c6e8816036f5dce8c6f57178f1e1af6))
* **vis:** remove competitive-analysis and priority-roadmap docs ([3116348](https://github.com/visulima/visulima/commit/3116348a5f76772ace9f285d136d352a815c3f0a))
* **vis:** rename PascalCase TUI components to kebab-case ([3aaa398](https://github.com/visulima/visulima/commit/3aaa398125f722770c1b44d0edb45ddfec2d0802))
* **vis:** sort docker example api/package.json deps ([28fdbd7](https://github.com/visulima/visulima/commit/28fdbd780fb3384dcfc3f06db4145fafaeef52d2))
* **vis:** style normalization sweep + scopedTasks/allowBins config fields ([ff97758](https://github.com/visulima/visulima/commit/ff977584da0afdf61d619b7a5fb7536f80c782a6))
* **vis:** tighten toolbox, cache, and TUI typings ([a761ad7](https://github.com/visulima/visulima/commit/a761ad76d9200e1751e4ac1c7efd6619d1d1cde0))
* **vis:** upgrade packem to 2.0.0-alpha.76 ([9753759](https://github.com/visulima/visulima/commit/97537598a23a4f680e332ca2ea73ad64f301252a))

### Code Refactoring

* address thermos code-quality findings ([392ed96](https://github.com/visulima/visulima/commit/392ed96b489b1c4df30157ad2f33fc9b3fd82fef))
* replace execa with tinyexec ([56ec776](https://github.com/visulima/visulima/commit/56ec776908fe0c068c54542f3885cb29f061fea7))
* replace inline import() types with top-level imports ([4569a4c](https://github.com/visulima/visulima/commit/4569a4ca04723da069f985855dcfab292f7347e1))
* **task-runner,vis:** consolidate helpers and tighten branches ([d1290d1](https://github.com/visulima/visulima/commit/d1290d1f614036902c6803d8ff51df100fdd07ab))
* **task-runner,vis:** expose worktree helpers from task-runner ([12468d7](https://github.com/visulima/visulima/commit/12468d76bb03278ec56691ba0c6d9821c9482f94))
* **vis, staged:** move env-var concurrency fallback to the CLI layer ([31cb567](https://github.com/visulima/visulima/commit/31cb56767158e53f02ce2c5602a0221a774995b0))
* **vis:** address review findings across optimize and audit ([317dca8](https://github.com/visulima/visulima/commit/317dca88a16f6604c267f9240556d7e15a563a95))
* **vis:** adopt cerebro lazy commands; split each command into folder ([e1efc0f](https://github.com/visulima/visulima/commit/e1efc0fe57e39433c33c50b1ad2c9e971ea596ba))
* **vis:** apply Nothing design system to TUI components ([3d0517d](https://github.com/visulima/visulima/commit/3d0517d6225f75ea2e2ccf6170efdfa7911bf0c2))
* **vis:** centralize per-user filesystem layout in vis-paths helpers ([9a06751](https://github.com/visulima/visulima/commit/9a0675131e7da5bc338bcaf438574a4a5930d239))
* **vis:** consolidate workspace state under .vis/ ([9e89d52](https://github.com/visulima/visulima/commit/9e89d52f03cc8b3a6a51c13a2359e9b93532c1dd))
* **vis:** drop --json alias from vis list, use --format=json ([30251b0](https://github.com/visulima/visulima/commit/30251b016c5631bb200d580ece891ff783d67930))
* **vis:** drop native-binding wrapper; preserve indent in sort-package-json ([efcccb8](https://github.com/visulima/visulima/commit/efcccb8bedac2f7e7e0819b8eb12277e5bf71312))
* **vis:** expose /config via folder barrel ([0cd155a](https://github.com/visulima/visulima/commit/0cd155a872dda22d201fd86f16f056dced9886be))
* **vis:** expose VisConfig types and move RFC under rfc/ ([3baa115](https://github.com/visulima/visulima/commit/3baa1151b6ec5d611135cc77e1b39911a4592470))
* **vis:** extract definePlugin and fix jiti temp config path under pnpm hoisting ([8cda079](https://github.com/visulima/visulima/commit/8cda079c22686121c966befb25295bc3511bf29b))
* **vis:** extract tryLoadSourceMap helper ([5b06bb6](https://github.com/visulima/visulima/commit/5b06bb69876e4870e75985a75ff22e299c8cf583))
* **vis:** fold vis json deps into vis list --deps --format=ndjson ([1d0c859](https://github.com/visulima/visulima/commit/1d0c85981b9b1db1a49a6932dd4986e1862f4725))
* **vis:** humanizer formatBytes + remaining dlx gate review nits ([7e1495b](https://github.com/visulima/visulima/commit/7e1495b9ca962d2e4b4adbabf2f150830a1d3bda))
* **vis:** import @visulima/tui components and hooks from subpaths ([2d9245d](https://github.com/visulima/visulima/commit/2d9245d81c9555b87c3803a428b1a306ae242da0))
* **vis:** make defineConfig a pure typed-identity ([28f6f3f](https://github.com/visulima/visulima/commit/28f6f3f909a89103b972ca50a502fb6145d87794))
* **vis:** migrate five pilot handlers to toolbox.fs ([97ca31c](https://github.com/visulima/visulima/commit/97ca31c9afa94a69449b03a4ba848104e9bd1ea3))
* **vis:** migrate handlers to toolbox.fs ([e545a1e](https://github.com/visulima/visulima/commit/e545a1ee56b0464b8c90dfa42b7179400af58e83))
* **vis:** migrate otel plugin to @opentelemetry/api types ([6440f20](https://github.com/visulima/visulima/commit/6440f201e5c15013a941f014fc4a979c80314bcf))
* **vis:** mirror src/ layout in __tests__/ and lift __fixtures__ ([ddedc1b](https://github.com/visulima/visulima/commit/ddedc1bbf87d8e572e40cb6ad65452a947dac148))
* **vis:** move git hooks dir from .vis-hooks to .vis/hooks ([b3cc45b](https://github.com/visulima/visulima/commit/b3cc45b9dd82bea9ab60fcd387a6c95833555a39))
* **vis:** polish derivations across vis-* TUI apps ([47a7945](https://github.com/visulima/visulima/commit/47a79456341282f945689e40c8b174e92b8dc6df))
* **vis:** read negative flags via cerebro's options.X === false idiom ([c52f39f](https://github.com/visulima/visulima/commit/c52f39f9294c42e69be2e4e3c327330875aef37b))
* **vis:** read passthrough from toolbox.rawUnknown ([8d73d9c](https://github.com/visulima/visulima/commit/8d73d9c00924e02b98965d4cd89c8672a4fdffb8))
* **vis:** reformat source for prettier line-length rules ([3809217](https://github.com/visulima/visulima/commit/3809217337a14f42220cfb48e3f5f75fa9c72163))
* **vis:** regroup src into folders and reuse visulima primitives ([18250d7](https://github.com/visulima/visulima/commit/18250d7bd39bccfdccc9737e13a8b0e7c28ffca2))
* **vis:** resolve fallow dead-code findings ([fd0c8ae](https://github.com/visulima/visulima/commit/fd0c8aed0126db0d4bfa6fb0acfcad2780d7f615))
* **vis:** split hook/migrate/cache into nested cerebro commands ([42c04fc](https://github.com/visulima/visulima/commit/42c04fc90b16b1538eddb77cf00b1d5d20372dba))
* **vis:** tighten verify+syncpack types from audit feedback ([277bf93](https://github.com/visulima/visulima/commit/277bf93f810e034c98b83c53a5ff09b7b4fe8688))
* **vis:** tighten versionGroups remainder filter ([9965d34](https://github.com/visulima/visulima/commit/9965d34e5425d9307f1a2207058c3916d2b76cfb))
* **vis:** unify path imports on @visulima/path ([06632ab](https://github.com/visulima/visulima/commit/06632aba64e0985bb24d476cbba7bebeebe08724))
* **vis:** unify TUI style across run and update commands ([2c85520](https://github.com/visulima/visulima/commit/2c855204a1972596e079a42e12b3a79aba6c657c))
* **vis:** update commands, TUI components, and project scaffolding ([26b40fb](https://github.com/visulima/visulima/commit/26b40fb3521411f750d176ad638c353bd7e36f44))
* **vis:** use @visulima/fs helpers, remove compiled artifacts from src ([dc03e7c](https://github.com/visulima/visulima/commit/dc03e7c053e8d7fb747cde38924efce6f489ca7f))

### Tests

* added more tests ([33f3f19](https://github.com/visulima/visulima/commit/33f3f191332ff9590d94ae543f3b7ef0b82de291))
* fix failing and flaky package tests ([3f2894e](https://github.com/visulima/visulima/commit/3f2894e816e99f465abb0d3b7d5161af69bbb4ec))
* **repo:** add dist runtime + types integration tests ([32ee300](https://github.com/visulima/visulima/commit/32ee300b7184117a0ddf9f9d390f75f8932d5ed9))
* **repo:** cover bin entry points in dist integration suite ([7479ef1](https://github.com/visulima/visulima/commit/7479ef113cf5ccef25692619082afb1b6a0eecab))
* **vis,task-runner:** address review on native benches ([f89dd33](https://github.com/visulima/visulima/commit/f89dd335d103744308a48568e49577d2019aca35))
* **vis:** add 50 sample workspace packages for TUI testing ([579d05b](https://github.com/visulima/visulima/commit/579d05b46e2f5bad73297dfab823016663d3041e))
* **vis:** add cli benchmark harness + codspeed wiring ([c3b1a79](https://github.com/visulima/visulima/commit/c3b1a79cc1814276e95b946d2d227f56942a48cf))
* **vis:** add criterion transpile bench + harness docs ([fb34159](https://github.com/visulima/visulima/commit/fb341597b498916afb398bfc1be66944f2967c98)), closes [nubjs/nub#17](https://github.com/nubjs/nub/issues/17)
* **vis:** add gated remote template integration test ([a626e56](https://github.com/visulima/visulima/commit/a626e5675630db044230400794a02d37ecbc0d31)), closes [visulima/visulima#alpha](https://github.com/visulima/visulima/issues/alpha)
* **vis:** add tests for update command features and fix config tests ([52635db](https://github.com/visulima/visulima/commit/52635db43243e47f781bc8bd3e79d620b72ecfb5))
* **vis:** align task-store tests with lazy failure rendering ([9ddf5de](https://github.com/visulima/visulima/commit/9ddf5de95a41d89b4c9a33bbb88e777b909b6aee))
* **vis:** assert index excludes unstaged hunk on modify ([371063e](https://github.com/visulima/visulima/commit/371063ebc5fb2c4a90a3aa3cb377fdcc3d2d34ea))
* **vis:** bump docker-lockfile prune test timeout for CI ([ef57ec2](https://github.com/visulima/visulima/commit/ef57ec21799b1158b972ff92568db111daa2e74f))
* **vis:** bump loader-resolution timeout to 30s to survive suite contention ([17d738d](https://github.com/visulima/visulima/commit/17d738db8aee272fb9abbb40d0f2a094f16c5eae))
* **vis:** cover custom-types format outputs ([b99ea50](https://github.com/visulima/visulima/commit/b99ea50a7b270bbc56984adf8a3f3c7b154559bb))
* **vis:** cover dlx gatherPackageInfo ([f998e0b](https://github.com/visulima/visulima/commit/f998e0b3bb66042aac60eff312e948ab6604b837))
* **vis:** cover docker scaffold with example workspace and real-lockfile fixture ([9104638](https://github.com/visulima/visulima/commit/910463861d1200773b163acdc8bff919e37d6b97))
* **vis:** cover highlight-preservation on sort + symmetric newRef on min-age skip ([5d383c7](https://github.com/visulima/visulima/commit/5d383c70a16c1a3b2243cb3d4503a547036a0d7c))
* **vis:** cover syncpack-parity features and wire --query into --deps ([f913f51](https://github.com/visulima/visulima/commit/f913f51ba78e427c57099c9819f3013c5c88231d)), closes [pnpm-workspace.yaml#overrides](https://github.com/visulima/pnpm-workspace.yaml/issues/overrides)
* **vis:** fix toolchain corepack-suppression test on Windows ([32d532c](https://github.com/visulima/visulima/commit/32d532cc191d274f920e7b7ca3d0c90b0590abc1))
* **vis:** fix two windows-only test failures ([6fd8467](https://github.com/visulima/visulima/commit/6fd84671a63d7ae2483bdc8db05fc65c0d9e30ab))
* **vis:** fix windows timeout/EBUSY in release command suites ([a822cf7](https://github.com/visulima/visulima/commit/a822cf79a719fd0005ff7cda9ba81c9a2c9b7462))
* **vis:** guard command-definition laziness against regressions ([25f438f](https://github.com/visulima/visulima/commit/25f438f5eda837ce63c2abacd8e5eb0561e7cabb))
* **vis:** isolate host env in toolchain tests, fix assertion count ([d472635](https://github.com/visulima/visulima/commit/d4726350c3a68d574b08aff88369751f07216137))
* **vis:** make 8.3 containment mock separator-agnostic ([c2cf820](https://github.com/visulima/visulima/commit/c2cf8208e43ad38f526b16f0546e5c45fddc94d6))
* **vis:** make release path/shell-quote assertions OS-aware ([8280b28](https://github.com/visulima/visulima/commit/8280b288ccf63fe7181ace194c22390501d5e7b1))
* **vis:** raise audit-offline gate to 5× budget for CI hosts ([345b159](https://github.com/visulima/visulima/commit/345b1590cd5f0fbe432855aafde8e7cb3ab19c84))
* **vis:** raise testTimeout for Windows integration suites ([88117ba](https://github.com/visulima/visulima/commit/88117baa741da21a45698489d37855872db2cfa4))
* **vis:** remove native binding guard from tests ([40e8707](https://github.com/visulima/visulima/commit/40e870700930b1284701d0a33a72e589e1d3facd))
* **vis:** scope PATH in ensureToolchain engines-pnpm test ([ced1571](https://github.com/visulima/visulima/commit/ced157139ba8c6140b85a11d6c3655b2412620ac))
* **vis:** scrub leaked GIT_* env vars in worktree fixture tests ([f066775](https://github.com/visulima/visulima/commit/f0667756c16cd3ad4e25541113e481966606fe62))
* **vis:** skip docker-lockfile fixture suite in CI ([af7503e](https://github.com/visulima/visulima/commit/af7503eea3d76ace9b9703332456b771bfd91380))
* **vis:** skip flaky windows-only release/staged suites with TODO ([c568088](https://github.com/visulima/visulima/commit/c5680882df82341ce2cca220972a09e1b030f2de))
* **vis:** skip windows-deadlock release/commands suites ([1d48a62](https://github.com/visulima/visulima/commit/1d48a6272228629d95ec9620c6b7d0860a184cd3))
* **vis:** split catalog.test.ts into per-area suites ([bedd877](https://github.com/visulima/visulima/commit/bedd877afa7efaf03586a8dff3037b5cb240f27f))
* **vis:** use camelCase cacheDir key in cache verify tests ([5b08c11](https://github.com/visulima/visulima/commit/5b08c1116d97c45dd9eb2728b25bfd4b446614bf))
* **vis:** use median-of-11 samples for audit-offline perf gate ([3225515](https://github.com/visulima/visulima/commit/3225515f9bf67149b8e0cb42812bc21729b6d750))

### Build System

* **deps:** update vis dependencies ([afac044](https://github.com/visulima/visulima/commit/afac044fecd71956199e0203e1e5a3d988c8a966))
* regenerate bundled-license manifests and types ordering ([af26588](https://github.com/visulima/visulima/commit/af26588d75aaa937fd4862800560bd4070a4878c))
* regenerate NAPI-RS bindings as ESM ([f202caf](https://github.com/visulima/visulima/commit/f202caf3dc383a2ec24815c4935d8d68c29f33d0))
* switch NAPI-RS native builds to ESM output ([3d7cd61](https://github.com/visulima/visulima/commit/3d7cd615ad830392005915735c11771e0247ef3f))

### Continuous Integration

* distribute native artifacts for all three packages (task-runner, tui, vis) ([78760ec](https://github.com/visulima/visulima/commit/78760ec805ee4ed38a134ab18fa39b398527cef9))
* **fallow:** make fallow:health advisory (--report-only) ([d57148e](https://github.com/visulima/visulima/commit/d57148ea0e3556b4c24d8d336b9fa14987f5dc7d))
* tighten workflow yaml + restore missing publint dep ([b478f9a](https://github.com/visulima/visulima/commit/b478f9a9329d9c7243e694e3f360d385cc34567c))
* **vis:** move schemas drift check out of vitest ([6da612b](https://github.com/visulima/visulima/commit/6da612bf459095777c163707747f6f0a29bf2fec))
* **vis:** track index.d.ts so loader artifact survives cache hits ([b9a439f](https://github.com/visulima/visulima/commit/b9a439f178f1849cc14233ad76e51fe38e5d180f))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0
* **@visulima/secret-scanner:** upgraded to 1.0.0
* **@visulima/source-map:** upgraded to 3.0.0
* **@visulima/tabular:** upgraded to 4.0.0
* **@visulima/task-runner:** upgraded to 1.0.0
* **@visulima/tui:** upgraded to 1.0.0
* **@visulima/ansi:** upgraded to 4.0.0
* **@visulima/cerebro:** upgraded to 3.0.0
* **@visulima/colorize:** upgraded to 2.0.0
* **@visulima/find-ai-runner:** upgraded to 1.0.0
* **@visulima/find-cache-dir:** upgraded to 3.0.0
* **@visulima/fs:** upgraded to 5.0.0
* **@visulima/humanizer:** upgraded to 3.0.0
* **@visulima/interactive-manager:** upgraded to 1.0.0
* **@visulima/package:** upgraded to 5.0.0
* **@visulima/pail:** upgraded to 4.0.0
* **@visulima/path:** upgraded to 3.0.0
* **@visulima/redact:** upgraded to 3.0.0
* **@visulima/spinner:** upgraded to 1.0.0
* **@visulima/string:** upgraded to 3.0.0
* **@visulima/tsconfig:** upgraded to 3.0.0

## @visulima/vis [1.0.0-alpha.47](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.46...@visulima/vis@1.0.0-alpha.47) (2026-07-03)

### Bug Fixes

* **vis:** move default task cache out of source-bearing .vis/ ([b76ee30](https://github.com/visulima/visulima/commit/b76ee303c94eb69cccb40fe2f49afb8c7569630b))

### Tests

* **vis:** use camelCase cacheDir key in cache verify tests ([5b08c11](https://github.com/visulima/visulima/commit/5b08c1116d97c45dd9eb2728b25bfd4b446614bf))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.8
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.26
* **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.9

## @visulima/vis [1.0.0-alpha.46](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.45...@visulima/vis@1.0.0-alpha.46) (2026-07-01)

### Features

* **vis:** release features + npm pretrust ([#719](https://github.com/visulima/visulima/issues/719)) ([c19a814](https://github.com/visulima/visulima/commit/c19a8142ccf0bc86ce232c9aaa7f79f3bf7c21f2))

## @visulima/vis [1.0.0-alpha.45](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.44...@visulima/vis@1.0.0-alpha.45) (2026-06-30)

### Bug Fixes

* resolve eslint errors in fmt, jsdoc-open-api, vis ([43bf450](https://github.com/visulima/visulima/commit/43bf45081e46b042a08b555c3fcb60391b82d06f))
* **vis:** disable class-methods-use-this for tui lifecycle ([182c972](https://github.com/visulima/visulima/commit/182c9727dcbef66a8609a864133fb2869bd2d9c4))
* **vis:** drop pinned packageManager from release test fixtures ([d8c6a35](https://github.com/visulima/visulima/commit/d8c6a35326b12d5785cc8060a5aadb4cdc3d75be))
* **vis:** stop corepack prompt hanging release pm probes ([ddb5f2d](https://github.com/visulima/visulima/commit/ddb5f2de908ffe187162ad13d3f1cd7024a4b6c8))
* **vis:** stop Windows test hangs; start fallow dead-code cleanup ([e87ca70](https://github.com/visulima/visulima/commit/e87ca708223560775c2bd9ec7a59e1aa5853b5de))

### Performance Improvements

* **vis:** fast-path local .bin in exec command ([#716](https://github.com/visulima/visulima/issues/716)) ([dec9d37](https://github.com/visulima/visulima/commit/dec9d37829ded30c7be0c0c9d4649f726b8fbe94))

### Styles

* cs fixes ([2a960bb](https://github.com/visulima/visulima/commit/2a960bb1772c9dc70080e2d75d3a0d827034e294))

### Miscellaneous Chores

* add fallow code-intelligence across all packages ([a3b4821](https://github.com/visulima/visulima/commit/a3b48215002e86fed20f2973038b5d4a0aa1ce04))
* **fallow:** resolve dead-code findings ([c4125d5](https://github.com/visulima/visulima/commit/c4125d53e03ac9d90115399634535991927a96cc))

### Code Refactoring

* address thermos code-quality findings ([392ed96](https://github.com/visulima/visulima/commit/392ed96b489b1c4df30157ad2f33fc9b3fd82fef))
* **vis:** resolve fallow dead-code findings ([fd0c8ae](https://github.com/visulima/visulima/commit/fd0c8aed0126db0d4bfa6fb0acfcad2780d7f615))

### Tests

* fix failing and flaky package tests ([3f2894e](https://github.com/visulima/visulima/commit/3f2894e816e99f465abb0d3b7d5161af69bbb4ec))
* **vis:** fix windows timeout/EBUSY in release command suites ([a822cf7](https://github.com/visulima/visulima/commit/a822cf79a719fd0005ff7cda9ba81c9a2c9b7462))

### Continuous Integration

* **fallow:** make fallow:health advisory (--report-only) ([d57148e](https://github.com/visulima/visulima/commit/d57148ea0e3556b4c24d8d336b9fa14987f5dc7d))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0-alpha.35
* **@visulima/tui:** upgraded to 1.0.0-alpha.27
* **@visulima/ansi:** upgraded to 4.0.0-alpha.18
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.33
* **@visulima/colorize:** upgraded to 2.0.0-alpha.15
* **@visulima/fs:** upgraded to 5.0.0-alpha.33
* **@visulima/package:** upgraded to 5.0.0-alpha.32
* **@visulima/pail:** upgraded to 4.0.0-alpha.23
* **@visulima/string:** upgraded to 3.0.0-alpha.18
* **@visulima/tsconfig:** upgraded to 3.0.0-alpha.32

## @visulima/vis [1.0.0-alpha.44](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.43...@visulima/vis@1.0.0-alpha.44) (2026-06-23)

### Features

* **vis:** native Rust CLI front-end + nub-parity for x/run ([#697](https://github.com/visulima/visulima/issues/697)) ([88d505b](https://github.com/visulima/visulima/commit/88d505bef74f08a895849e41f26682e684aa67be))
* **vis:** task-runner feedback fixes + CI hook skip ([#696](https://github.com/visulima/visulima/issues/696)) ([450412c](https://github.com/visulima/visulima/commit/450412cb92eee1397edaa46447128b1487d06369))

### Bug Fixes

* **vis:** group failed tasks in ci log output ([0fb8678](https://github.com/visulima/visulima/commit/0fb8678d9b66c6b587fb113310cfe9abce9aa6d0))
* **vis:** unbreak full build — exclude variable-import modules from dynamic-import-vars ([#712](https://github.com/visulima/visulima/issues/712)) ([29d46eb](https://github.com/visulima/visulima/commit/29d46eb719de11ab8f09e5303748264607b04fe3)), closes [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697) [#697](https://github.com/visulima/visulima/issues/697)
* **vis:** wrap native crate-type array to satisfy toml lint rule ([9470654](https://github.com/visulima/visulima/commit/94706547342291197afb8babd5d2929ae9e0bb9b))

### Documentation

* **task-runner,vis:** add nub MIT attribution to ported native code ([9305f59](https://github.com/visulima/visulima/commit/9305f592da38dd13a179ef1af75fb0c8f5d84693))

### Tests

* **vis,task-runner:** address review on native benches ([f89dd33](https://github.com/visulima/visulima/commit/f89dd335d103744308a48568e49577d2019aca35))
* **vis:** add criterion transpile bench + harness docs ([fb34159](https://github.com/visulima/visulima/commit/fb341597b498916afb398bfc1be66944f2967c98)), closes [nubjs/nub#17](https://github.com/nubjs/nub/issues/17)


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.25

## @visulima/vis [1.0.0-alpha.43](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.42...@visulima/vis@1.0.0-alpha.43) (2026-06-20)

### Features

* **vis:** first-run info gate for visx/dlx ([53dd31e](https://github.com/visulima/visulima/commit/53dd31e39659d1281d8e94e174475e209bcb8b11))

### Bug Fixes

* **vis,secret-scanner:** windows absolute-path handling ([b1a3d67](https://github.com/visulima/visulima/commit/b1a3d673b3fe4f918c44b1cd33b62bf15d3687fc))
* **vis:** address dlx first-run gate review comments ([6b833d1](https://github.com/visulima/visulima/commit/6b833d105f0827a3a41140e646d3b548509ccd2d))
* **vis:** align native binding version check with package version ([4075bae](https://github.com/visulima/visulima/commit/4075bae7c37a4e34fc1416cba7bad1436e3f8090))
* **vis:** expand windows 8.3 short names in workspace containment ([dbfe9b1](https://github.com/visulima/visulima/commit/dbfe9b152154b1f7526d7e0cbfd48cd0d94e6cc0))
* **vis:** fix Windows-only release test failures ([158a6a3](https://github.com/visulima/visulima/commit/158a6a39a69d3a59bba9503c1fbcde19048378fc))
* **vis:** harden dlx first-run gate per review ([a370a57](https://github.com/visulima/visulima/commit/a370a579c4df1f6852bd9591701ce85ff674401c))

### Code Refactoring

* **vis:** humanizer formatBytes + remaining dlx gate review nits ([7e1495b](https://github.com/visulima/visulima/commit/7e1495b9ca962d2e4b4adbabf2f150830a1d3bda))

### Tests

* **vis:** cover dlx gatherPackageInfo ([f998e0b](https://github.com/visulima/visulima/commit/f998e0b3bb66042aac60eff312e948ab6604b837))
* **vis:** make 8.3 containment mock separator-agnostic ([c2cf820](https://github.com/visulima/visulima/commit/c2cf8208e43ad38f526b16f0546e5c45fddc94d6))
* **vis:** make release path/shell-quote assertions OS-aware ([8280b28](https://github.com/visulima/visulima/commit/8280b288ccf63fe7181ace194c22390501d5e7b1))
* **vis:** skip flaky windows-only release/staged suites with TODO ([c568088](https://github.com/visulima/visulima/commit/c5680882df82341ce2cca220972a09e1b030f2de))
* **vis:** skip windows-deadlock release/commands suites ([1d48a62](https://github.com/visulima/visulima/commit/1d48a6272228629d95ec9620c6b7d0860a184cd3))

## @visulima/vis [1.0.0-alpha.42](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.41...@visulima/vis@1.0.0-alpha.42) (2026-06-19)

### Features

* **vis:** runtime multi-tool ([#683](https://github.com/visulima/visulima/issues/683)) ([ee84daa](https://github.com/visulima/visulima/commit/ee84daa56434bfb487abccd27e9e2661c0492132))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0-alpha.34
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.24
* **@visulima/tui:** upgraded to 1.0.0-alpha.26
* **@visulima/humanizer:** upgraded to 3.0.0-alpha.15

## @visulima/vis [1.0.0-alpha.41](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.40...@visulima/vis@1.0.0-alpha.41) (2026-06-19)

### Features

* **vis:** add runtime detection abstraction (phase 0) ([8dca5b2](https://github.com/visulima/visulima/commit/8dca5b235e3f7427937f60e8ec13ab90e4c698af)), closes [#native](https://github.com/visulima/visulima/issues/native)
* **vis:** add vis x file runner (phase 2) ([213fadf](https://github.com/visulima/visulima/commit/213fadf99f2de8126749c317ae3f002f174f39cc))
* **vis:** route dlx/exec through the runtime resolver (phase 1) ([5186df4](https://github.com/visulima/visulima/commit/5186df43a850bc8b0642608643095faa8b1ebc6f))
* **vis:** route install/add/remove/dedupe through runtime resolver (phase 1) ([8aaa3e1](https://github.com/visulima/visulima/commit/8aaa3e1d8f9ac73debfd6fc81808b570a25a1337))
* **vis:** route remaining pm verbs through runtime resolver (phase 1) ([e18a44f](https://github.com/visulima/visulima/commit/e18a44f975ce6b744c5e6a9237e056de8a5f230e))
* **vis:** validate runtime selection in run (phase 1) ([efaa952](https://github.com/visulima/visulima/commit/efaa95251519ad4ed3db77ed42421fd85756dbb2))

### Bug Fixes

* **vis:** regenerate vis-config schema for the runtime field ([1de4ef0](https://github.com/visulima/visulima/commit/1de4ef0f50b6620f981b081b6ff746306b948a76))

### Performance Improvements

* **vis:** skip heap-tuning re-exec for light commands (~290ms) ([885aebe](https://github.com/visulima/visulima/commit/885aebe0993210727f82918cb0474e14a8414ae6))

### Documentation

* **vis:** correct cold-start profile with measured findings ([d02a8c1](https://github.com/visulima/visulima/commit/d02a8c1f2212ce61a5ecf9f396976f1031996557))

### Tests

* **vis:** add cli benchmark harness + codspeed wiring ([c3b1a79](https://github.com/visulima/visulima/commit/c3b1a79cc1814276e95b946d2d227f56942a48cf))

## @visulima/vis [1.0.0-alpha.40](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.39...@visulima/vis@1.0.0-alpha.40) (2026-06-17)

### Features

* **vis:** added --ignore-release-age ([1767805](https://github.com/visulima/visulima/commit/1767805cb2a46c135a33429edf764f6760737ffc))

## @visulima/vis [1.0.0-alpha.39](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.38...@visulima/vis@1.0.0-alpha.39) (2026-06-16)

### Bug Fixes

* **vis:** reconcile run status-line task counts ([8ebee32](https://github.com/visulima/visulima/commit/8ebee32912227176ff1f361f37b2ea856d780895))

## @visulima/vis [1.0.0-alpha.38](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.37...@visulima/vis@1.0.0-alpha.38) (2026-06-16)

### Features

* **vis:** release manager subsystem ([#679](https://github.com/visulima/visulima/issues/679)) ([0a41889](https://github.com/visulima/visulima/commit/0a418897062a164ad7e8034eab77a7f70a3817e1)), closes [#620](https://github.com/visulima/visulima/issues/620)

## @visulima/vis [1.0.0-alpha.37](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.36...@visulima/vis@1.0.0-alpha.37) (2026-06-15)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.0-alpha.25

## @visulima/vis [1.0.0-alpha.36](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.35...@visulima/vis@1.0.0-alpha.36) (2026-06-13)

### Features

* **vis:** add git-history secret scanning via --history ([bf8b26c](https://github.com/visulima/visulima/commit/bf8b26c5990a7cc4f3630504f18c7cbc7c2e9372))
* **vis:** add quiet-on-success run mode and harden spawn/history/hadolint ([9b6e3bf](https://github.com/visulima/visulima/commit/9b6e3bf7c764c0962d633bebdd6f16d2e3ae73ed))
* **vis:** add split and import workspace commands ([#680](https://github.com/visulima/visulima/issues/680)) ([4077e1c](https://github.com/visulima/visulima/commit/4077e1c2d018c9e92f820f339967c1c583afd9b5))
* **vis:** add toolbox-fs helper utilities ([f34f2aa](https://github.com/visulima/visulima/commit/f34f2aa7a38fec0e13b3b991a3221905d736c1da))

### Bug Fixes

* **vis:** dump successful task output after TUI exit ([ab51784](https://github.com/visulima/visulima/commit/ab517843910dadf543575c57466c5da01ef9401d))
* **vis:** escape control chars in shell history ([86471d2](https://github.com/visulima/visulima/commit/86471d27d68d9790eae005e5d2dfe561efbae700))
* **vis:** narrow secret-scanner baseline to string path in secrets handler ([9bc36e9](https://github.com/visulima/visulima/commit/9bc36e9e780a25d542417361d31403613d4c2c5a))
* **vis:** use platform-aware PATH delimiter in toolchain detection ([0a1294f](https://github.com/visulima/visulima/commit/0a1294f3bcf9265e6908e15dfdcffb439b5f0e81))

### Documentation

* re-scope RFCs against what task-runner/vis already ship ([d6cf42c](https://github.com/visulima/visulima/commit/d6cf42c964b738c9872fb205b8c90b99bc7655e0))

### Styles

* **vis:** clear pre-existing eslint findings in run handler ([ba423ad](https://github.com/visulima/visulima/commit/ba423adad677c2a9ffb6051743e463a33cb44541))

### Code Refactoring

* **vis:** migrate five pilot handlers to toolbox.fs ([97ca31c](https://github.com/visulima/visulima/commit/97ca31c9afa94a69449b03a4ba848104e9bd1ea3))
* **vis:** migrate handlers to toolbox.fs ([e545a1e](https://github.com/visulima/visulima/commit/e545a1ee56b0464b8c90dfa42b7179400af58e83))
* **vis:** reformat source for prettier line-length rules ([3809217](https://github.com/visulima/visulima/commit/3809217337a14f42220cfb48e3f5f75fa9c72163))

### Tests

* **vis:** fix toolchain corepack-suppression test on Windows ([32d532c](https://github.com/visulima/visulima/commit/32d532cc191d274f920e7b7ca3d0c90b0590abc1))
* **vis:** fix two windows-only test failures ([6fd8467](https://github.com/visulima/visulima/commit/6fd84671a63d7ae2483bdc8db05fc65c0d9e30ab))
* **vis:** guard command-definition laziness against regressions ([25f438f](https://github.com/visulima/visulima/commit/25f438f5eda837ce63c2abacd8e5eb0561e7cabb))
* **vis:** raise testTimeout for Windows integration suites ([88117ba](https://github.com/visulima/visulima/commit/88117baa741da21a45698489d37855872db2cfa4))
* **vis:** split catalog.test.ts into per-area suites ([bedd877](https://github.com/visulima/visulima/commit/bedd877afa7efaf03586a8dff3037b5cb240f27f))

### Build System

* **deps:** update vis dependencies ([afac044](https://github.com/visulima/visulima/commit/afac044fecd71956199e0203e1e5a3d988c8a966))
* regenerate bundled-license manifests and types ordering ([af26588](https://github.com/visulima/visulima/commit/af26588d75aaa937fd4862800560bd4070a4878c))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.6
* **@visulima/tabular:** upgraded to 4.0.0-alpha.14
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.23
* **@visulima/tui:** upgraded to 1.0.0-alpha.24
* **@visulima/ansi:** upgraded to 4.0.0-alpha.17
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.32
* **@visulima/colorize:** upgraded to 2.0.0-alpha.14
* **@visulima/error:** upgraded to 6.0.0-alpha.33
* **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.8
* **@visulima/find-cache-dir:** upgraded to 3.0.0-alpha.12
* **@visulima/fs:** upgraded to 5.0.0-alpha.32
* **@visulima/humanizer:** upgraded to 3.0.0-alpha.14
* **@visulima/interactive-manager:** upgraded to 1.0.0-alpha.5
* **@visulima/package:** upgraded to 5.0.0-alpha.31
* **@visulima/pail:** upgraded to 4.0.0-alpha.22
* **@visulima/path:** upgraded to 3.0.0-alpha.13
* **@visulima/redact:** upgraded to 3.0.0-alpha.14
* **@visulima/source-map:** upgraded to 3.0.0-alpha.12
* **@visulima/spinner:** upgraded to 1.0.0-alpha.4
* **@visulima/string:** upgraded to 3.0.0-alpha.17

## @visulima/vis [1.0.0-alpha.35](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.34...@visulima/vis@1.0.0-alpha.35) (2026-06-09)

### Features

* **vis:** add run --hash-mode override flag ([b9c5efa](https://github.com/visulima/visulima/commit/b9c5efa05b9e9f142e8d52fa9d88ddac10d2d4f0))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.22

## @visulima/vis [1.0.0-alpha.34](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.33...@visulima/vis@1.0.0-alpha.34) (2026-06-08)

### Features

* **vis:** clean --empty-packages and staged per-package/cwd tasks ([cdba002](https://github.com/visulima/visulima/commit/cdba002af4714e3e74c1f832919855d0dd7f3a72)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)

### Documentation

* **vis:** correct and complete command reference ([b8c6c11](https://github.com/visulima/visulima/commit/b8c6c11e289c509a7d479e2371d8df63b710ce9b))

### Miscellaneous Chores

* **vis:** merge clean/staged/hooks/docs feature branch ([f61821d](https://github.com/visulima/visulima/commit/f61821d9fb0e7f36769025edaa1d73993bf91c54))

### Code Refactoring

* **vis:** move git hooks dir from .vis-hooks to .vis/hooks ([b3cc45b](https://github.com/visulima/visulima/commit/b3cc45b9dd82bea9ab60fcd387a6c95833555a39))

## @visulima/vis [1.0.0-alpha.33](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.32...@visulima/vis@1.0.0-alpha.33) (2026-06-07)

### Features

* **task-runner:** warn when a cacheable task's inputs resolve to zero files ([3a4ecbb](https://github.com/visulima/visulima/commit/3a4ecbbef46b49afa4cb8b3e0b741fae0de42b3c))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.21

## @visulima/vis [1.0.0-alpha.32](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.31...@visulima/vis@1.0.0-alpha.32) (2026-06-07)

### Bug Fixes

* **vis:** forward config.namedInputs to the task runner ([02201de](https://github.com/visulima/visulima/commit/02201ded24b2881df8d6f7f0e6c573f4bd3123dc))

## @visulima/vis [1.0.0-alpha.31](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.30...@visulima/vis@1.0.0-alpha.31) (2026-06-06)

### Bug Fixes

* **vis:** expand {projectRoot}/{projectName} tokens in task outputs ([d32a206](https://github.com/visulima/visulima/commit/d32a206dde082276f3fe06c032d07373a0c9a59e))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.20

## @visulima/vis [1.0.0-alpha.30](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.29...@visulima/vis@1.0.0-alpha.30) (2026-06-04)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.0-alpha.23
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.31
* **@visulima/fs:** upgraded to 5.0.0-alpha.31
* **@visulima/package:** upgraded to 5.0.0-alpha.30
* **@visulima/pail:** upgraded to 4.0.0-alpha.21
* **@visulima/string:** upgraded to 3.0.0-alpha.16

## @visulima/vis [1.0.0-alpha.29](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.28...@visulima/vis@1.0.0-alpha.29) (2026-06-04)

### Features

* **vis:** docker lint/init + ignore-file commands ([#675](https://github.com/visulima/visulima/issues/675)) ([f22c9f3](https://github.com/visulima/visulima/commit/f22c9f34304a41e257f9f0371d1aaa312f90df25))
* **vis:** docker lint/init, ci-ignore, hadolint + toolbox DI ([#677](https://github.com/visulima/visulima/issues/677)) ([e5b5bd1](https://github.com/visulima/visulima/commit/e5b5bd164ed648341d4e1d655098b72bd040e4ed))

### Bug Fixes

* **vis:** 1 bug fix + 2 perf ([fdf3eb8](https://github.com/visulima/visulima/commit/fdf3eb86c19b471fd9891721e83fff7578df1da0))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.5
* **@visulima/tabular:** upgraded to 4.0.0-alpha.13
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.19
* **@visulima/tui:** upgraded to 1.0.0-alpha.22
* **@visulima/ansi:** upgraded to 4.0.0-alpha.16
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.30
* **@visulima/colorize:** upgraded to 2.0.0-alpha.13
* **@visulima/error:** upgraded to 6.0.0-alpha.32
* **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.7
* **@visulima/find-cache-dir:** upgraded to 3.0.0-alpha.11
* **@visulima/fs:** upgraded to 5.0.0-alpha.30
* **@visulima/humanizer:** upgraded to 3.0.0-alpha.13
* **@visulima/interactive-manager:** upgraded to 1.0.0-alpha.4
* **@visulima/package:** upgraded to 5.0.0-alpha.29
* **@visulima/pail:** upgraded to 4.0.0-alpha.20
* **@visulima/path:** upgraded to 3.0.0-alpha.12
* **@visulima/redact:** upgraded to 3.0.0-alpha.13
* **@visulima/source-map:** upgraded to 3.0.0-alpha.11
* **@visulima/spinner:** upgraded to 1.0.0-alpha.3
* **@visulima/string:** upgraded to 3.0.0-alpha.15

## @visulima/vis [1.0.0-alpha.28](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.27...@visulima/vis@1.0.0-alpha.28) (2026-06-03)

### Bug Fixes

* **vis:** bundle react stack to dedupe react copies ([#672](https://github.com/visulima/visulima/issues/672)) ([fc35522](https://github.com/visulima/visulima/commit/fc35522a8414922c0b99a60c2f13d73e4767a6ac))
* **vis:** resolve lint + Windows test failures from [#655](https://github.com/visulima/visulima/issues/655) ([#673](https://github.com/visulima/visulima/issues/673)) ([de2586d](https://github.com/visulima/visulima/commit/de2586dd1e04b8c61cc9f6fff05ecb666881253d))

## @visulima/vis [1.0.0-alpha.27](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.26...@visulima/vis@1.0.0-alpha.27) (2026-06-02)

### Features

* **task-runner,vis:** per-task pty + concurrency weight, abort cache gate, fspy scaffolds ([#656](https://github.com/visulima/visulima/issues/656)) ([ca64010](https://github.com/visulima/visulima/commit/ca64010b236903e08273680ea65dec7046fcd18b))
* **vis:** declarative task arguments + per-target script mode ([#662](https://github.com/visulima/visulima/issues/662)) ([417ca53](https://github.com/visulima/visulima/commit/417ca5395728a0776cbfcd0122ae21e3159a4c48))
* **vis:** lint + fmt orchestrator ([3a78ed7](https://github.com/visulima/visulima/commit/3a78ed709922e6a35648e0d0eb3f41cc49f89b7a))

### Bug Fixes

* **task-runner:** tolerate dev-only dependency cycles ([#664](https://github.com/visulima/visulima/issues/664)) ([9ad384e](https://github.com/visulima/visulima/commit/9ad384e34927b40823ae104d6b05a581dcd05705)), closes [#411](https://github.com/visulima/visulima/issues/411)
* **vis:** correct flag name in conflicting-schema error (--projects) ([#667](https://github.com/visulima/visulima/issues/667)) ([c56122b](https://github.com/visulima/visulima/commit/c56122bc6bc654e4a9e118e96b9ba852bc9b784f))
* **vis:** require explicit opt-in to apply ecosystem updates ([#663](https://github.com/visulima/visulima/issues/663)) ([90cf12d](https://github.com/visulima/visulima/commit/90cf12dffa9dd53cc21849e9a41488dfbe2c8221))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.18
* **@visulima/tui:** upgraded to 1.0.0-alpha.21
* **@visulima/error:** upgraded to 6.0.0-alpha.31
* **@visulima/fs:** upgraded to 5.0.0-alpha.29
* **@visulima/package:** upgraded to 5.0.0-alpha.28

## @visulima/vis [1.0.0-alpha.26](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.25...@visulima/vis@1.0.0-alpha.26) (2026-05-29)

### Bug Fixes

* **vis:** isolate git env vars in staged integration tests ([18900a1](https://github.com/visulima/visulima/commit/18900a126bfb16f6d70ab81cbe5248720b03ac40))
* **vis:** run persistent tasks under a PTY in the live TUI ([77b2a26](https://github.com/visulima/visulima/commit/77b2a263b9563f8ee894671f910e013f2c95077a))

### Tests

* **vis:** assert index excludes unstaged hunk on modify ([371063e](https://github.com/visulima/visulima/commit/371063ebc5fb2c4a90a3aa3cb377fdcc3d2d34ea))


### Dependencies

* **@visulima/cerebro:** upgraded to 3.0.0-alpha.29
* **@visulima/pail:** upgraded to 4.0.0-alpha.19

## @visulima/vis [1.0.0-alpha.25](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.24...@visulima/vis@1.0.0-alpha.25) (2026-05-27)

### Features

* **vis:** add GitLab and JUnit audit report formats ([18e8bc2](https://github.com/visulima/visulima/commit/18e8bc204cc5ce2bac8e83a043ede9cf51d57a70))
* **vis:** audit hardening — ca-cert flag, dep-path walker, report parity ([eb187ab](https://github.com/visulima/visulima/commit/eb187ab4e9ee04357d142c438f428b556a68ff79))
* **vis:** auto-update GitHub Actions, Docker, and GitLab CI references ([9a3c767](https://github.com/visulima/visulima/commit/9a3c7679c1aa981eb889250ddd841b6feb213b55))
* **vis:** breaking-change UI + interactive picker for ecosystem updates ([75b7e33](https://github.com/visulima/visulima/commit/75b7e33eb9a460036cf8f8feff5197b1fb2db010))
* **vis:** changelog URLs, docker min-age gate, action advisories, TUI sort ([23d65e1](https://github.com/visulima/visulima/commit/23d65e1f020dd723b900c5d25f9eb384be0bece8))
* **vis:** honor project.json[#name](https://github.com/visulima/visulima/issues/name) as the workspace identity ([4a97c92](https://github.com/visulima/visulima/commit/4a97c9203df1398265196161213f1aa5736ea4c0)), closes [package.json#dependencies](https://github.com/visulima/package.json/issues/dependencies)
* **vis:** migrate command handlers to toolbox.fs and toolbox.process ([c582c74](https://github.com/visulima/visulima/commit/c582c740150a7eab6b34e4eabe68f521471186c1))
* **vis:** nx migrator hardening + smart --affected SHA resolution ([631351e](https://github.com/visulima/visulima/commit/631351ef32b9367a37c6ca0931673f0e08c103a9)), closes [VisConfig#defaultBase](https://github.com/visulima/VisConfig/issues/defaultBase)

### Bug Fixes

* add tabular to dep ([92d578e](https://github.com/visulima/visulima/commit/92d578e7e2ce558f5e8947bd1d9c2b1da879e351))
* added tabular to the excluded packges ([20799d6](https://github.com/visulima/visulima/commit/20799d66f3cf73381b7fd3e7bd8776401eef399f))
* **storage-client:** percent-encode user fields in defaultFingerprint ([7c78a0f](https://github.com/visulima/visulima/commit/7c78a0f9512e2a673b941d80839e9f1e86b7b5d0))
* **task-runner:** resolve workspace .bin binaries in spawned tasks ([69bd30c](https://github.com/visulima/visulima/commit/69bd30c95fb1e70aba1f7c5b4d3d17b8f0465c11))
* **vis:** address coderabbit feedback on ecosystem updates ([#654](https://github.com/visulima/visulima/issues/654)) ([049f0b4](https://github.com/visulima/visulima/commit/049f0b40aa890978b43104cd15f238800d62d981))
* **vis:** address ecosystem-update review findings ([88ac870](https://github.com/visulima/visulima/commit/88ac8703eaab7ad9741aa94a4addf77d618a2464))
* **vis:** bump stale workspace dep versions so Nx links them ([448ce87](https://github.com/visulima/visulima/commit/448ce87dd146bd696fd0cb0b5ad6deabb7ffc9d6))
* **vis:** enhance PATH inside ephemeral service bootstrap config ([30c6364](https://github.com/visulima/visulima/commit/30c6364cceff0d3c48fe5e7e4a996b77a1ed224c))

### Documentation

* **vis:** mention ecosystem updates in README and ci-cd guide ([1577e95](https://github.com/visulima/visulima/commit/1577e95accc4a91a67ece2c7a25ad1a8b26bc784))

### Miscellaneous Chores

* refresh generated license bundles and disposable-domain stats ([a389f38](https://github.com/visulima/visulima/commit/a389f38484788aafa8ba9b698e2dd5805a982d98))
* sorted package.json ([b47c545](https://github.com/visulima/visulima/commit/b47c545591600fdab17d5cd3a3fbc68b61e199da))
* sorted package.json v2 ([70f0116](https://github.com/visulima/visulima/commit/70f01166709d5db1bd8cb309758e86edd4127eb5))
* **vis:** regenerate vis-config.schema.json for defaultBase ([4a847e9](https://github.com/visulima/visulima/commit/4a847e9a7e193880546c295920c29b2c67265a16)), closes [VisConfig#defaultBase](https://github.com/visulima/VisConfig/issues/defaultBase)

### Tests

* **vis:** cover highlight-preservation on sort + symmetric newRef on min-age skip ([5d383c7](https://github.com/visulima/visulima/commit/5d383c70a16c1a3b2243cb3d4503a547036a0d7c))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.4
* **@visulima/tabular:** upgraded to 4.0.0-alpha.12
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.16
* **@visulima/tui:** upgraded to 1.0.0-alpha.20
* **@visulima/ansi:** upgraded to 4.0.0-alpha.15
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.28
* **@visulima/colorize:** upgraded to 2.0.0-alpha.12
* **@visulima/error:** upgraded to 6.0.0-alpha.30
* **@visulima/find-cache-dir:** upgraded to 3.0.0-alpha.10
* **@visulima/fs:** upgraded to 5.0.0-alpha.28
* **@visulima/interactive-manager:** upgraded to 1.0.0-alpha.3
* **@visulima/package:** upgraded to 5.0.0-alpha.27
* **@visulima/pail:** upgraded to 4.0.0-alpha.18
* **@visulima/path:** upgraded to 3.0.0-alpha.11
* **@visulima/redact:** upgraded to 3.0.0-alpha.12
* **@visulima/source-map:** upgraded to 3.0.0-alpha.10
* **@visulima/spinner:** upgraded to 1.0.0-alpha.2
* **@visulima/string:** upgraded to 3.0.0-alpha.14

## @visulima/vis [1.0.0-alpha.24](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.23...@visulima/vis@1.0.0-alpha.24) (2026-05-26)

### Features

* **vis:** surface peer-dependency hint after install ([4a140b0](https://github.com/visulima/visulima/commit/4a140b0d8e80f3dda82d0af645272e1149867d02))

### Miscellaneous Chores

* **ci-stability:** green CI across vis, native, lint, tests, attw ([#651](https://github.com/visulima/visulima/issues/651)) ([d4eb684](https://github.com/visulima/visulima/commit/d4eb684b5f75c818c9251048c605a0ed54a268e3))
* **repo:** apply eslint --fix and prettier --fix across packages ([#650](https://github.com/visulima/visulima/issues/650)) ([2e26a84](https://github.com/visulima/visulima/commit/2e26a84774f218f21345e9a8ecd68236b6542743)), closes [#620](https://github.com/visulima/visulima/issues/620)
* **repo:** sort package.json keys across all packages ([e1fd9ab](https://github.com/visulima/visulima/commit/e1fd9ab467ef96a98c777da1572ff6a50fcf7e71))

### Tests

* **repo:** add dist runtime + types integration tests ([32ee300](https://github.com/visulima/visulima/commit/32ee300b7184117a0ddf9f9d390f75f8932d5ed9))
* **repo:** cover bin entry points in dist integration suite ([7479ef1](https://github.com/visulima/visulima/commit/7479ef113cf5ccef25692619082afb1b6a0eecab))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0-alpha.28
* **@visulima/tui:** upgraded to 1.0.0-alpha.19
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.27
* **@visulima/fs:** upgraded to 5.0.0-alpha.26
* **@visulima/package:** upgraded to 5.0.0-alpha.25
* **@visulima/pail:** upgraded to 4.0.0-alpha.17

## @visulima/vis [1.0.0-alpha.23](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.22...@visulima/vis@1.0.0-alpha.23) (2026-05-20)

### Features

* **vis:** add dashboard command with browser UI for cache and run metrics ([f94fcd9](https://github.com/visulima/visulima/commit/f94fcd94ef04f74e20ce308769d79cbd21d9fd60))
* **vis:** add HTML graph report ([92865a2](https://github.com/visulima/visulima/commit/92865a2973a36f8c43adaf023ecd68e3859d0c68))
* **vis:** add visx/vx npx-style entry point ([3802695](https://github.com/visulima/visulima/commit/3802695f3a0cf2776aaf706183ed2032324532bd))
* **vis:** rebuild dashboard with Hono SSE + Vite + shadcn/ui ([f9df814](https://github.com/visulima/visulima/commit/f9df814683c6a1c967d8cbe15bee1b13959b5ab7))
* **vis:** redesign audit HTML report + add --explain AI helper ([6b0ab9f](https://github.com/visulima/visulima/commit/6b0ab9ffe36c732a4ac0c05a4ad9453d51fbe89b))
* **vis:** redesign dashboard with Nothing-inspired UI ([7cfc81d](https://github.com/visulima/visulima/commit/7cfc81d8592cdfda0086700363dbeac39650d1d7))

### Bug Fixes

* **ci:** address review findings — injection, perms, defaults, fetch hardening ([0192278](https://github.com/visulima/visulima/commit/0192278b63a0178262c08a3d77fa0e832d085147))
* **vis:** address audit findings on dashboard + visx + defineConfig refactor ([1eb8ae5](https://github.com/visulima/visulima/commit/1eb8ae5820d425780b9f5c05f153b68fe74a8a36))
* **vis:** clean up dashboard audit nits — typos, dead code, redundant calls ([46a5c0e](https://github.com/visulima/visulima/commit/46a5c0ed8116f79c0307d51a1eb7c9d8ae419dde))
* **vis:** harden dashboard server, metrics, and live UI ([be4c6a1](https://github.com/visulima/visulima/commit/be4c6a134410ef9e2b893d57ee6e2c1b163c4b88))
* **vis:** key doctor cache on the resolved npm lockfile ([628a21d](https://github.com/visulima/visulima/commit/628a21d62285d6299fe399409783c297c64f9e1b))
* **vis:** name the actual lockfile in npm pruner messages ([c783683](https://github.com/visulima/visulima/commit/c78368392930c3eafdb6e0c056535217665b2f07))
* **vis:** prune npm-shrinkwrap.json into the Docker context ([ecfb54c](https://github.com/visulima/visulima/commit/ecfb54c7c515a14509c71458468c99c000b07d21))
* **vis:** render task failure block lazily at the consumer ([cb35aa7](https://github.com/visulima/visulima/commit/cb35aa78550408b462e9a1ec2af3eddb65a27b87))

### Miscellaneous Chores

* ignore sample-workspace .vis dirs and refresh license artifact ([0f88438](https://github.com/visulima/visulima/commit/0f884380bcc7b25ac0beec5994256cc5b956a167))
* **vis:** make sample-workspace tasks cacheable ([a1db143](https://github.com/visulima/visulima/commit/a1db143b57a594470b9bf5695c60a0ced18344e3))

### Code Refactoring

* **vis:** extract tryLoadSourceMap helper ([5b06bb6](https://github.com/visulima/visulima/commit/5b06bb69876e4870e75985a75ff22e299c8cf583))
* **vis:** make defineConfig a pure typed-identity ([28f6f3f](https://github.com/visulima/visulima/commit/28f6f3f909a89103b972ca50a502fb6145d87794))

### Tests

* **vis:** align task-store tests with lazy failure rendering ([9ddf5de](https://github.com/visulima/visulima/commit/9ddf5de95a41d89b4c9a33bbb88e777b909b6aee))

### Continuous Integration

* tighten workflow yaml + restore missing publint dep ([b478f9a](https://github.com/visulima/visulima/commit/b478f9a9329d9c7243e694e3f360d385cc34567c))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0-alpha.27
* **@visulima/tui:** upgraded to 1.0.0-alpha.18
* **@visulima/ansi:** upgraded to 4.0.0-alpha.14
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.26
* **@visulima/fs:** upgraded to 5.0.0-alpha.25
* **@visulima/package:** upgraded to 5.0.0-alpha.24

## @visulima/vis [1.0.0-alpha.22](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.21...@visulima/vis@1.0.0-alpha.22) (2026-05-19)

### Features

* **task-runner:** auto-capture outputs for compound build scripts ([e084434](https://github.com/visulima/visulima/commit/e0844344cf184177999a82b708299f08fbfd31ec))
* **task-runner:** per-target hashMode "trace" opt-in ([#643](https://github.com/visulima/visulima/issues/643)) ([32353ff](https://github.com/visulima/visulima/commit/32353ff7a760ae9486e23cc4042fab46a2f2cc11))
* **vis:** add composite s1ngularity supply-chain marshall ([44cdeaf](https://github.com/visulima/visulima/commit/44cdeafb58eefcef061ffaab6822d4628cb06b2c))
* **vis:** add deprecation + package-age marshalls ([5547840](https://github.com/visulima/visulima/commit/5547840b5aef9689f4080c77c44d3884309b0601))
* **vis:** add deps.dev as supply-chain security provider alongside Socket ([7f752d2](https://github.com/visulima/visulima/commit/7f752d250fa3c96d2ec01ca58bddf911586ea949))
* **vis:** add lockfile supply-chain verification ([a8c741d](https://github.com/visulima/visulima/commit/a8c741d80b52b275cde11be188ab22c41a11f5f4))
* **vis:** add migrate verify-graph equivalence verification ([697e2c0](https://github.com/visulima/visulima/commit/697e2c0888c596e4bcee0a12922db76937a29175))
* **vis:** add Snyk security provider ([aba3571](https://github.com/visulima/visulima/commit/aba35710719d1325b311bf80d81a91c91e75aa1f))
* **vis:** add write guard, watchman backend, vcs hints ([5127d79](https://github.com/visulima/visulima/commit/5127d79ad2aa523760517601f71fdf38571ca4d3))
* **vis:** attested keyless-signed remote cache (Sigstore) ([4732610](https://github.com/visulima/visulima/commit/47326103a668ab99fcfc4e21f2c9efeaa5892944))
* **vis:** default inferTargets on with guarded script enrichment ([29cabd1](https://github.com/visulima/visulima/commit/29cabd1763ce915cbfa6aaa85b1c29a020d72b01))
* **vis:** harden bootstrap installers + add lint CI ([49ec0a2](https://github.com/visulima/visulima/commit/49ec0a25e76ab5865cd2a2dce49413311fcf389c))
* **vis:** integrate aube package manager + offline OSV bloom prefilter ([9513e09](https://github.com/visulima/visulima/commit/9513e0930c6fbcdb00e42df2ab9c650194a35eb4))
* **vis:** scan npm-shrinkwrap.json with precedence ([ae907f1](https://github.com/visulima/visulima/commit/ae907f18e560eed7c80c7738650330909a254148))
* **vis:** security check on by default for update, add --no-security ([e8db4c8](https://github.com/visulima/visulima/commit/e8db4c88a4c64038ca00c46b2a63083fee224637))
* **vis:** source-mapped, code-framed task failure rendering ([95b2343](https://github.com/visulima/visulima/commit/95b2343d7299ab8537c5a4ef0205ddeee9146c58))

### Bug Fixes

* **vis:** harden marshall pipeline and failure-render ANSI stripping ([22dc431](https://github.com/visulima/visulima/commit/22dc431ac3e841a2a342f297673b4d5f1a0a8a43))
* **vis:** make write guard github/gitlab asymmetry explicit ([0202fd9](https://github.com/visulima/visulima/commit/0202fd99e920173cbbb5e9711bb2df9528d25e42))
* **vis:** parse pnpm v11 multi-document lockfiles ([94024b6](https://github.com/visulima/visulima/commit/94024b65310ab70ef4a3d4fed93f4987203f4a57))
* **vis:** version the packument cache so stale entries can't blind marshalls ([6741f55](https://github.com/visulima/visulima/commit/6741f551ed9c1a28a2184672ed644dd06344c93b))
* **vis:** wire s1ngularity into the vis inspect dispatch ([0e355eb](https://github.com/visulima/visulima/commit/0e355eb44acfcf50caf09f7b0954038def735278))

### Documentation

* **vis:** add MARSHALL_DISABLE_S1NGULARITY to shell-alias guide ([fee4979](https://github.com/visulima/visulima/commit/fee4979338cd255ee5c4ff1e52e99e545695e4d7))
* **vis:** document lockfile supply-chain verification ([05c338f](https://github.com/visulima/visulima/commit/05c338f55f7069ed59018e64be3d24016ab3fb66))
* **vis:** document s1ngularity marshall in add/update/inspect ([6a14d5c](https://github.com/visulima/visulima/commit/6a14d5c190a6125817abe9c3e35afde87893228a))

### Styles

* **vis:** prettier/eslint conformance sweep ([dd200bd](https://github.com/visulima/visulima/commit/dd200bd84c022f5fd8819ce23bab2c1c4cace1ed))

### Miscellaneous Chores

* **vis:** remove competitive-analysis and priority-roadmap docs ([3116348](https://github.com/visulima/visulima/commit/3116348a5f76772ace9f285d136d352a815c3f0a))


### Dependencies

* **@visulima/error:** upgraded to 6.0.0-alpha.26
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.15
* **@visulima/tui:** upgraded to 1.0.0-alpha.17
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.25
* **@visulima/fs:** upgraded to 5.0.0-alpha.24
* **@visulima/package:** upgraded to 5.0.0-alpha.23

## @visulima/vis [1.0.0-alpha.21](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.20...@visulima/vis@1.0.0-alpha.21) (2026-05-16)


### Dependencies

* **@visulima/tui:** upgraded to 1.0.0-alpha.16
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.24
* **@visulima/fs:** upgraded to 5.0.0-alpha.23
* **@visulima/package:** upgraded to 5.0.0-alpha.22

## @visulima/vis [1.0.0-alpha.20](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.19...@visulima/vis@1.0.0-alpha.20) (2026-05-14)

### ⚠ BREAKING CHANGES

* **vis:** the following security.* keys were renamed:
- security.minimumReleaseAge          -> security.policies.first_seen.minutes
- security.minimumReleaseAgeExclude   -> security.policies.first_seen.exclude
- security.trustPolicy                -> security.policies.publisher_change.mode
- security.trustPolicyExclude         -> security.policies.publisher_change.exclude
- security.trustPolicyIgnoreAfter     -> security.policies.publisher_change.ignoreAfter
- security.allowBuilds                -> security.policies.install_scripts.allow
- security.strictDepBuilds            -> security.policies.install_scripts.strict
- security.socket.minimumScore        -> security.policies.score.minimum
- security.socket.acceptedRisks       -> security.acceptedRisks
- security.audit.failOn               -> security.policies.vulnerability.failOn
- security.audit.usage                -> security.policies.vulnerability.usage

AcceptedRisk now carries optional policies[] and expiresAt fields so
risks can be scoped per-policy and time-boxed. Native PM sync writers
keep emitting pnpm-native field names since pnpm owns that schema.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): address coderabbit review feedback

- Add JSDoc to exported items across hook builtins, advisories, audit, docker
- Document OSV `last_affected` inclusive-upper semantics with a focused test
- Annotate NAPI u64→u32 truncations with JS Number range rationale
- Switch vis-mcp tool payloads to zod schemas with `.catchall(z.unknown())`
  so unknown CLI fields stay forward-compatible
- Fence RFC code blocks with explicit languages and tidy hook-command
  formatting (multi-line type, implicit-return arrows)

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): address second-round coderabbit feedback on policies rename

- Drift report labels now reference `security.policies.*` paths so the
  hint matches the keys users edit
- `defineConfig` JSDoc examples use the new `security.policies` shape
- `mergeSecurityDefaults` deep-merges every defaulted sub-policy
  generically; `mergeVisConfigs` deep-merges `policies` and
  `acceptedRisks` so presets aren't clobbered
- Config-writer scopes its `allow:` match to follow an
  `install_scripts:` opener
- JSDoc clarifications for `audit.advisories.source` default,
  `acceptedRisks.expiresAt`/`acceptedScore` ranges, `malware.mode`
  cross-field default, and the current `policies.score.minimum`
  wiring gap

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* chore(vis): finish coderabbit round-2 fixes — camelCase policies + wire score.minimum

- Rename `PolicyName` union to camelCase (`firstSeen`, `installScripts`,
  `publisherChange`, `unexpectedDeps`). Updates every consumer in src/,
  test fixtures, schemas, and docs. JSON schema regenerated.
- Add `types` mapping to the `#native` package.json import so TypeScript
  resolves `index.d.ts` when consumers import the alias.
- Thread `socketOptions.minimumScore` through `audit`, `doctor`, `check`,
  `update`, `add`, `formatSecurityOverview`, `formatSummary`, and
  `applyFilter`. `buildSocketOptions` now resolves the effective minimum
  once (from `security.policies.score.minimum` or
  `DEFAULT_LOW_SCORE_THRESHOLD`) so every consumer sees the same value
  instead of comparing scores against the hard-coded constant.
- Update the JSDoc on `policies.score.minimum` to reflect the new wiring.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* feat(vis): add Socket-style policy engine with 4 offline-clean policies

Introduce a unified `evaluatePolicies()` engine under `src/security/policies/`
with four offline-clean modules: license, install_scripts, vulnerability,
and unexpected_deps (baseline mode). Each policy emits PolicyDecisions
(block/warn/info) keyed by package, with per-policy accepted-risk scoping
and expiresAt support reused from the shared matcher.

Wires the engine into `vis audit`: a new `--policies <names>` flag
(comma-list, `all`, or `none`) narrows evaluation. Block-severity
decisions feed into `--exit-code` and `--fail-on`. JSON output gains
`policies[]` + `summary.policyBlocks`. SARIF and HTML formatters render
policy decisions alongside vulnerabilities; CSAF and CycloneDX-VEX are
intentionally left untouched (vuln-specific data models).

Adds `readNodeModulesManifests()` to walk `node_modules/` (including the
pnpm `.pnpm/` content-addressed store) and surface license + scripts +
maintainers metadata for the offline policies.

33 new unit + integration tests; full vitest suite (3582/3582) green;
`tsc --noEmit` clean.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* fix(vis): close three audit policy gating gaps surfaced by CodeRabbit

- applyExitGate's fallthrough call to applyFailOnGate was dropping the
  policyDecisions argument, so `vis audit --format sarif --fail-on high`
  exited 0 when the only signal was a block-severity policy decision.
  Forward the argument.
- Unknown --policies tokens were silently swallowed when format was
  json/sarif/csaf/cyclonedx-vex, so a typoed CI invocation reduced
  enforcement with no log. Always emit the warning to stderr and
  surface the tokens in JSON output as `warnings[]`.
- Vulnerability-policy block decisions whose advisory was masked by
  --severity used to exit 1 with no visible reason. Surface those
  decisions in the human-readable "Policy Decisions" section so the
  gate is always traceable.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

* fix(vis): correct npm/yarn min-release-age native config writers

npm CLI types `min-release-age` as `Number` in days, not a duration string —
vis wrote `48h`/`15m`, which npm's parseInt would silently read as 48/15 days.
Write integer days rounded up so the native gate is never weaker than vis-config.

Yarn Berry silently treats day suffixes in `npmMinimalAgeGate` as minutes

### Features

* **vis:** add LavaMoat allow-scripts parity (run/tripwire/--write/allowBins) ([84218d3](https://github.com/visulima/visulima/commit/84218d392abcde8d76b9b92de7d220be2b08e854))
* **vis:** multi-source codeowners aggregation ([d22df81](https://github.com/visulima/visulima/commit/d22df81214899209be3fd9fa4d83372be97552ef))
* **vis:** offline OSV scanner + unified security.policies ([#632](https://github.com/visulima/visulima/issues/632)) ([6461902](https://github.com/visulima/visulima/commit/646190243bf51bb6df172665d70fd501644e7bc3)), closes [#631](https://github.com/visulima/visulima/issues/631) [#631](https://github.com/visulima/visulima/issues/631) [yarnpkg/berry#6991](https://github.com/yarnpkg/berry/issues/6991)
* **vis:** wire marshall env-var matrix into install/audit/check + add keys-refresh ([e1e2d6c](https://github.com/visulima/visulima/commit/e1e2d6c2dc81cfdf442b6f75b6497150b368565f))

### Bug Fixes

* **release:** patch NAPI version-check string and ship fresh loader on release ([0676e33](https://github.com/visulima/visulima/commit/0676e336f453c9ae38c9f3a5fbbb675f9bff7ea0))
* **vis:** clear lint findings in hook dispatch, builtins, and util ([d05204c](https://github.com/visulima/visulima/commit/d05204c9a88d300b2b4ba3c2dd4169a9860a1d86))

### Documentation

* **vis:** add vltpkg/security-archive attribution ([019d6fd](https://github.com/visulima/visulima/commit/019d6fd4d4426991f2fb31450f72616b14874aff))

### Miscellaneous Chores

* fixed build ([ec156bf](https://github.com/visulima/visulima/commit/ec156bf08859e81186b74533610357d85c38f64e))
* update license file ([8a84e10](https://github.com/visulima/visulima/commit/8a84e10f2077779159f2f1e186be1d461c47e043))
* **vis:** apply prettier and eslint --fix sweep ([ec64552](https://github.com/visulima/visulima/commit/ec645524984f0e767ba63b3fcaaf60e184d31edf))
* **vis:** clear remaining ESLint findings across marshalls and tests ([29f87c5](https://github.com/visulima/visulima/commit/29f87c56d8c4aadfe5e270e67901435af31b8eae))
* **vis:** fix indent-binary-ops and silence default-log no-console ([9c8d5e1](https://github.com/visulima/visulima/commit/9c8d5e1cc07e6e5f3c01d0b79715f074dbda9b0b))
* **vis:** style normalization sweep + scopedTasks/allowBins config fields ([ff97758](https://github.com/visulima/visulima/commit/ff977584da0afdf61d619b7a5fb7536f80c782a6))

### Tests

* **vis:** raise audit-offline gate to 5× budget for CI hosts ([345b159](https://github.com/visulima/visulima/commit/345b1590cd5f0fbe432855aafde8e7cb3ab19c84))
* **vis:** use median-of-11 samples for audit-offline perf gate ([3225515](https://github.com/visulima/visulima/commit/3225515f9bf67149b8e0cb42812bc21729b6d750))

### Continuous Integration

* **vis:** track index.d.ts so loader artifact survives cache hits ([b9a439f](https://github.com/visulima/visulima/commit/b9a439f178f1849cc14233ad76e51fe38e5d180f))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.3
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.14
* **@visulima/tui:** upgraded to 1.0.0-alpha.15
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.23
* **@visulima/colorize:** upgraded to 2.0.0-alpha.11
* **@visulima/fs:** upgraded to 5.0.0-alpha.22
* **@visulima/package:** upgraded to 5.0.0-alpha.21
* **@visulima/pail:** upgraded to 4.0.0-alpha.16

## @visulima/vis [1.0.0-alpha.19](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.18...@visulima/vis@1.0.0-alpha.19) (2026-05-11)

### ⚠ BREAKING CHANGES

* **vis:** replace prek runner with in-process hook dispatcher
* **vis:** vis sbom now emits CycloneDX 1.7. Downstream consumers
pinned to a 1.6 validator must upgrade.

Co-Authored-By: Claude Opus 4.7 <noreply@anthropic.com>

### Features

* **vis:** bump sbom to cyclonedx 1.7 ([904075f](https://github.com/visulima/visulima/commit/904075fd9353e40b593d5a13f53307c584e31da7))
* **vis:** replace prek runner with in-process hook dispatcher ([659ba07](https://github.com/visulima/visulima/commit/659ba07fc311c36783e8900188b9753276a961fe))


### Dependencies

* **@visulima/tui:** upgraded to 1.0.0-alpha.14
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.22
* **@visulima/fs:** upgraded to 5.0.0-alpha.21
* **@visulima/package:** upgraded to 5.0.0-alpha.20

## @visulima/vis [1.0.0-alpha.18](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.17...@visulima/vis@1.0.0-alpha.18) (2026-05-11)

### Features

* **task-runner:** add resolveTurboEnvCompat helper ([a8e73ef](https://github.com/visulima/visulima/commit/a8e73ef324dd8d1bc1f1f471f59f9292f9f01745))
* **vis:** add vis-mcp post-command promotion nudge ([9244fad](https://github.com/visulima/visulima/commit/9244fad8a8f9164ce99b2ab3cb771d53f926e788))
* **vis:** expand secrets.config.presets to tag selectors ([77b8d2b](https://github.com/visulima/visulima/commit/77b8d2bbc951d5180753f37a45d2313c01fcf47f))
* **vis:** honour TURBO_API/TURBO_TOKEN/TURBO_TEAM env vars ([0d4fc8c](https://github.com/visulima/visulima/commit/0d4fc8c1ad617ba27c436e40e520ddcbb19ebeca))
* **vis:** show flakiness table on successful runs too ([085b219](https://github.com/visulima/visulima/commit/085b219a4472ceb0fd2f507c7bc3b3b1780a014a))
* **vis:** surface retried-but-passed tasks and add CI log grouping ([2bdceaa](https://github.com/visulima/visulima/commit/2bdceaacf3f69c99a08c9e1b3b6eda0ee3528cd2))

### Bug Fixes

* **vis:** raise timeout for exposed-files preset tests to 15s ([433db73](https://github.com/visulima/visulima/commit/433db7319ecf4720664bc199582d571ea6a3630b))
* **vis:** warm default ruleset for exposed-files preset tests ([9c76250](https://github.com/visulima/visulima/commit/9c76250d2ee6e8e2be878e5dcfb149d38126d60d))

### Documentation

* **vis:** mention TURBO_API fallback in help text and migrate hint ([f9bd7ac](https://github.com/visulima/visulima/commit/f9bd7acd7a53837e40376f9b0dcf54040bbc50a1))

### Miscellaneous Chores

* added fixtures to prettier ignore ([13bda29](https://github.com/visulima/visulima/commit/13bda2942d5d95fedeec7c07937fdfc37cf960c7))
* **vis:** apply eslint and formatter sweep ([d3a48c5](https://github.com/visulima/visulima/commit/d3a48c577a77864b1aae52e6061a8aad1554f273))


### Dependencies

* **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.2
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.13
* **@visulima/tui:** upgraded to 1.0.0-alpha.13
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.21
* **@visulima/fs:** upgraded to 5.0.0-alpha.20
* **@visulima/package:** upgraded to 5.0.0-alpha.19

## @visulima/vis [1.0.0-alpha.17](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.16...@visulima/vis@1.0.0-alpha.17) (2026-05-10)

### Features

* **vis:** expand typed plugin hook surface ([d0784df](https://github.com/visulima/visulima/commit/d0784df2b0c422002ec21c3c8da0002e0ff70dee))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.12
* **@visulima/tui:** upgraded to 1.0.0-alpha.12
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.20
* **@visulima/fs:** upgraded to 5.0.0-alpha.19
* **@visulima/package:** upgraded to 5.0.0-alpha.18

## @visulima/vis [1.0.0-alpha.16](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.15...@visulima/vis@1.0.0-alpha.16) (2026-05-10)

### Features

* add service and tool projectType variants ([61858ad](https://github.com/visulima/visulima/commit/61858ad4c044b5f30318f282615c83f716667053)), closes [#21](https://github.com/visulima/visulima/issues/21)
* **vis:** auto-start declared service deps for vis run with TUI dock ([adeb316](https://github.com/visulima/visulima/commit/adeb3164d29aec6da2eeed03d46fc0502aec5d6a))
* **vis:** cross-PM dispatch for vis pm (yarn berry, pnpm 11, bun pm) ([fd56b86](https://github.com/visulima/visulima/commit/fd56b86317f4141227814504845f03ce777c0b88))
* **vis:** expand nx migrator and add --force overwrite ([d6e5a91](https://github.com/visulima/visulima/commit/d6e5a91c4bc44a34dd770dd0b8298b5017bdd6df))
* **vis:** prune workspace lockfile in docker scaffold ([d1c0904](https://github.com/visulima/visulima/commit/d1c090425d130b3e18b6e64e44fe81eb1e08b923))

### Bug Fixes

* **vis:** exit explicitly after cli.run settles ([2dc28e2](https://github.com/visulima/visulima/commit/2dc28e2d0d735526c9c551aeae72af63a2deee4d))
* **vis:** release stdin and label persistent quits in dynamic TUI ([7350547](https://github.com/visulima/visulima/commit/7350547363fcbd4ec4d845d2194c22188605f34f))

### Documentation

* **vis:** document missing cache subcommands and run flags ([cf093a1](https://github.com/visulima/visulima/commit/cf093a1879ff414d0500ac91d76bba98352ed97e))

### Miscellaneous Chores

* **vis:** drop redundant section banners and pure-WHAT docblocks ([745844b](https://github.com/visulima/visulima/commit/745844b601cf111d362718611fa7021c19f2e939))
* **vis:** finish .vis/ cutover for stragglers ([3053347](https://github.com/visulima/visulima/commit/30533478e084b9ae84aefe191d57c672ca0797fa))
* **vis:** sort docker example api/package.json deps ([28fdbd7](https://github.com/visulima/visulima/commit/28fdbd780fb3384dcfc3f06db4145fafaeef52d2))

### Code Refactoring

* replace execa with tinyexec ([56ec776](https://github.com/visulima/visulima/commit/56ec776908fe0c068c54542f3885cb29f061fea7))
* **vis:** consolidate workspace state under .vis/ ([9e89d52](https://github.com/visulima/visulima/commit/9e89d52f03cc8b3a6a51c13a2359e9b93532c1dd))
* **vis:** extract definePlugin and fix jiti temp config path under pnpm hoisting ([8cda079](https://github.com/visulima/visulima/commit/8cda079c22686121c966befb25295bc3511bf29b))
* **vis:** import @visulima/tui components and hooks from subpaths ([2d9245d](https://github.com/visulima/visulima/commit/2d9245d81c9555b87c3803a428b1a306ae242da0))
* **vis:** polish derivations across vis-* TUI apps ([47a7945](https://github.com/visulima/visulima/commit/47a79456341282f945689e40c8b174e92b8dc6df))

### Tests

* **vis:** bump docker-lockfile prune test timeout for CI ([ef57ec2](https://github.com/visulima/visulima/commit/ef57ec21799b1158b972ff92568db111daa2e74f))
* **vis:** cover docker scaffold with example workspace and real-lockfile fixture ([9104638](https://github.com/visulima/visulima/commit/910463861d1200773b163acdc8bff919e37d6b97))
* **vis:** skip docker-lockfile fixture suite in CI ([af7503e](https://github.com/visulima/visulima/commit/af7503eea3d76ace9b9703332456b771bfd91380))


### Dependencies

* **@visulima/task-runner:** upgraded to 1.0.0-alpha.11
* **@visulima/tui:** upgraded to 1.0.0-alpha.11
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.19
* **@visulima/fs:** upgraded to 5.0.0-alpha.18
* **@visulima/package:** upgraded to 5.0.0-alpha.17
* **@visulima/string:** upgraded to 3.0.0-alpha.13

## @visulima/vis [1.0.0-alpha.15](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.14...@visulima/vis@1.0.0-alpha.15) (2026-05-07)

### Bug Fixes

* moved deps to dev dep ([62a47f2](https://github.com/visulima/visulima/commit/62a47f29b182b202c9956819f3b4a32da38c14cd))


### Dependencies

* **@visulima/tui:** upgraded to 1.0.0-alpha.10
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.18
* **@visulima/fs:** upgraded to 5.0.0-alpha.17
* **@visulima/package:** upgraded to 5.0.0-alpha.16
* **@visulima/pail:** upgraded to 4.0.0-alpha.15
* **@visulima/redact:** upgraded to 3.0.0-alpha.11
* **@visulima/string:** upgraded to 3.0.0-alpha.12

## @visulima/vis [1.0.0-alpha.14](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.13...@visulima/vis@1.0.0-alpha.14) (2026-05-07)

### Features

* **vis:** add --peer and --include-internal flags to update and check ([900bbbe](https://github.com/visulima/visulima/commit/900bbbed6ec3611e993cf4fcc929c8b9b7cc7d60)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)

### Bug Fixes

* **vis:** apply pnpm !-exclusions and root .gitignore in workspace resolver ([b08a1be](https://github.com/visulima/visulima/commit/b08a1be4391e362dca4f935541362bae01b859d9)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)

### Miscellaneous Chores

* **vis:** bump example setup-wizard @inquirer/prompts to v8 ([1974734](https://github.com/visulima/visulima/commit/1974734c34d49c61ce62b663a999a6161e679251))
* **vis:** bundle internal deps as devDeps and extend packem hoisted exclude ([9cd6cba](https://github.com/visulima/visulima/commit/9cd6cba0ed89e26b6def141433d024c7a5851578))

### Code Refactoring

* **vis:** centralize per-user filesystem layout in vis-paths helpers ([9a06751](https://github.com/visulima/visulima/commit/9a0675131e7da5bc338bcaf438574a4a5930d239))
* **vis:** read negative flags via cerebro's options.X === false idiom ([c52f39f](https://github.com/visulima/visulima/commit/c52f39f9294c42e69be2e4e3c327330875aef37b))


### Dependencies

* **@visulima/fs:** upgraded to 5.0.0-alpha.16
* **@visulima/tui:** upgraded to 1.0.0-alpha.9
* **@visulima/cerebro:** upgraded to 3.0.0-alpha.17
* **@visulima/package:** upgraded to 5.0.0-alpha.15

## @visulima/vis [1.0.0-alpha.13](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.12...@visulima/vis@1.0.0-alpha.13) (2026-05-06)


### Dependencies

* **@visulima/cerebro:** upgraded to 3.0.0-alpha.16
* **@visulima/fs:** upgraded to 5.0.0-alpha.15
* **@visulima/package:** upgraded to 5.0.0-alpha.14
* **@visulima/pail:** upgraded to 4.0.0-alpha.14
* **@visulima/tui:** upgraded to 1.0.0-alpha.8

## @visulima/vis [1.0.0-alpha.12](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.11...@visulima/vis@1.0.0-alpha.12) (2026-05-06)

### Features

* **vis:** add --reverse for leaves-first task order ([9d02f37](https://github.com/visulima/visulima/commit/9d02f373ff08ed94c95055725ce43ed42ea8c9aa))
* **vis:** add --skip-cache for selective per-task cache bypass ([28cfa7a](https://github.com/visulima/visulima/commit/28cfa7afc03ace27a4ff41746e91c70006cb9e9e))
* **vis:** add corepack passthrough + unified dry/silent/env ([0ba38b2](https://github.com/visulima/visulima/commit/0ba38b297385497deb167efd03349f38ef1a7049)), closes [#6](https://github.com/visulima/visulima/issues/6) [#10](https://github.com/visulima/visulima/issues/10) [#11](https://github.com/visulima/visulima/issues/11)
* **vis:** add custom-types lint for engines/packageManager/volta drift ([149455a](https://github.com/visulima/visulima/commit/149455a114b76c86ea12b7f271450297f38eeff6))
* **vis:** add deno as first-class package manager + --auto-install-peers ([90d6d0f](https://github.com/visulima/visulima/commit/90d6d0fd98d531e1f76de42848da27605509f7d3))
* **vis:** add sponsor notice after successful commands ([86ebd1c](https://github.com/visulima/visulima/commit/86ebd1c3270c3241c76577eae8bb889690b71e53))
* **vis:** add syncpack migrate adapter and audit ([6e07ae8](https://github.com/visulima/visulima/commit/6e07ae86401f374d76206c81d1c6131bc08618e2))
* **vis:** add task-level runner tags for capability-gated CI lanes ([8980e03](https://github.com/visulima/visulima/commit/8980e0319e99b4f79c5e049509d7dc2039f2092d))
* **vis:** auto-generate JSON schemas from TypeScript types ([391a3f0](https://github.com/visulima/visulima/commit/391a3f0d253b3b55d02346bbb0dbeb061d8ec06f))
* **vis:** close 7 syncpack-parity gaps ([85bc6b1](https://github.com/visulima/visulima/commit/85bc6b169fbc75cc4cc1b43b5bea85e673253f06)), closes [pnpm-workspace.yaml#overrides](https://github.com/visulima/pnpm-workspace.yaml/issues/overrides) [#623](https://github.com/visulima/visulima/issues/623) [#624](https://github.com/visulima/visulima/issues/624) [#625](https://github.com/visulima/visulima/issues/625) [#626](https://github.com/visulima/visulima/issues/626) [#627](https://github.com/visulima/visulima/issues/627) [#628](https://github.com/visulima/visulima/issues/628) [#629](https://github.com/visulima/visulima/issues/629)
* **vis:** honor editorconfig in all JSON writers ([859e925](https://github.com/visulima/visulima/commit/859e92533d0349be37c1a750cb80582c14acb715))
* **vis:** implement vis sync package-json-fields ([87e1fa1](https://github.com/visulima/visulima/commit/87e1fa11f2be741a768fe0c6c04238427823623a))
* **vis:** port sherif lint rules and add migrate sherif command ([243324b](https://github.com/visulima/visulima/commit/243324b440a31831b6c6d93219d8cb3a3ab48495))
* **vis:** scope banned-deps rules with packages/paths globs ([82fbaf2](https://github.com/visulima/visulima/commit/82fbaf2ffac946f032fc872ee2a428989ebf8c57))
* **vis:** skip ignored paths in sort-package-json ([74215c0](https://github.com/visulima/visulima/commit/74215c06fd0e0f562b97e803a95b9e662e9980e2)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
* **vis:** surface leftover migration references in vis doctor ([ebd3a48](https://github.com/visulima/visulima/commit/ebd3a4841a736209cdbf2641ac6e27ec2e69f886))
* **vis:** translate syncpack isBanned versionGroups to policy.bannedDeps ([f95d01b](https://github.com/visulima/visulima/commit/f95d01bda6a5add3f7fa0d48c1c955942b5c7fc3))
* **vis:** user-defined customTypes for vis lint ([51fa21f](https://github.com/visulima/visulima/commit/51fa21f4193913f64e4abcd1dc9f97322dd21553))

### Bug Fixes

* **vis:** coalesce wheel-burst input and group sort-package-json TUI ([97aa78b](https://github.com/visulima/visulima/commit/97aa78bc445fc234e1473986a867e70f8d15d7b4))
* **vis:** declare missing editorconfig field on VisConfig type ([4a33428](https://github.com/visulima/visulima/commit/4a334285b396ee41a1dbe507eb27fb2894055463))
* **vis:** drop duplicate --no-color global option ([c50879a](https://github.com/visulima/visulima/commit/c50879a7ab2b195b4decf81d2cca5d3a39b8f137))
* **vis:** harden extraTypes per review ([8b56f48](https://github.com/visulima/visulima/commit/8b56f48fce55ac133bd20f181133ad17e06a9825))
* **vis:** hash expanded command so token-driven cache keys vary per affected set ([636b1ac](https://github.com/visulima/visulima/commit/636b1ac843381cf7df3fec844431ec0123b5f565))
* **vis:** read bun minimumReleaseAge from bunfig.toml, not package.json ([78fe9f4](https://github.com/visulima/visulima/commit/78fe9f40452ddfc93d4bd3d66ec49f269b6085e6))
* **vis:** replace editorconfig with ec4rs binding ([3a83ed0](https://github.com/visulima/visulima/commit/3a83ed0f9de3e4202dfa51cf9bf4e6d8c3b0134d))
* **vis:** resolve tsc errors in create handler and watch keybinds ([033760d](https://github.com/visulima/visulima/commit/033760d83c8a7252dadbd716ecd04f80f54816e9))

### Documentation

* **vis:** add migration sources to credits section ([2caddce](https://github.com/visulima/visulima/commit/2caddcea6755bdc73780b559243cc27d4f2d48f7))
* **vis:** document json deps, sync fields, post-sort flags ([d244ddd](https://github.com/visulima/visulima/commit/d244ddd2b2e88d53e756fef57e4024cd46a57430))
* **vis:** document patchedDependencies supply-chain check ([b373960](https://github.com/visulima/visulima/commit/b373960d6d7dc38db9eeb8437cec33d47f9102ab))
* **vis:** document vis lint and mark syncpack item 6 shipped ([73cbd44](https://github.com/visulima/visulima/commit/73cbd4457810a91ecce99856522904885e80c4d6))
* **vis:** mark `${affected.files}` token wiring as shipped ([e4d306e](https://github.com/visulima/visulima/commit/e4d306e5ddd1eba30a404bf3d03efc5d976f0e9a)), closes [#6](https://github.com/visulima/visulima/issues/6)
* **vis:** mark syncpack ports shipped, link [#622](https://github.com/visulima/visulima/issues/622) ([2fdb8de](https://github.com/visulima/visulima/commit/2fdb8de9d1b6946208a34a4da491918820f8c815))

### Miscellaneous Chores

* commit pnpm-lock and vis syncpack roadmap ([5138981](https://github.com/visulima/visulima/commit/5138981ee04b45900c6cf1ba41f8e18025d4ba63))
* re-enable antfu/if-newline in vis and secret-scanner ([bcd84de](https://github.com/visulima/visulima/commit/bcd84de019b60f6bc474852e7ae6b7da822a9185))
* re-enable jsdoc/match-description in api-platform and tighten config docs ([4ecaa31](https://github.com/visulima/visulima/commit/4ecaa315064cdd798af1ea1296be1fe52967bf9a))
* **vis:** apply pending eslint autofixes and regenerate bundled licenses ([742c613](https://github.com/visulima/visulima/commit/742c61358fcc6b07a62f3c4f688320335aeca27b))
* **vis:** apply prettier and eslint quote-style auto-fix ([f477246](https://github.com/visulima/visulima/commit/f47724629e5708ca45bb7891fdc03411088f0d00))
* **vis:** apply prettier and eslint quote-style auto-fix ([915d80b](https://github.com/visulima/visulima/commit/915d80b4eca4e8da8ca36154a994f9048d1c1e28))
* **vis:** clear all eslint warnings across vis package ([f0c513e](https://github.com/visulima/visulima/commit/f0c513ead5761ebba35379099bcfa50ee006e44f))
* **vis:** commit pending lint+tsc fixes ([3d7a519](https://github.com/visulima/visulima/commit/3d7a5193f729e70444bdac983afdcf39828b4ad6))
* **vis:** destructure runtime to satisfy prefer-destructuring in custom-types tests ([4802c91](https://github.com/visulima/visulima/commit/4802c912dda97ffd04182c1d9d4169c58b3c5aac))
* **vis:** drop stale planning doc and exclude sherif-lint fixtures ([6002fd2](https://github.com/visulima/visulima/commit/6002fd273242f357eb8884a1d3cfe2526c769d61))
* **vis:** enforce @stylistic/quotes — auto-fix 333 single→double quote sites ([b33bdcb](https://github.com/visulima/visulima/commit/b33bdcbb52ecba14b8088053df5653adba0b5b6e))
* **vis:** fix lint errors ([0898454](https://github.com/visulima/visulima/commit/0898454c6119b2eaf77836015bc078a8afd2a1c0))
* **vis:** housekeeping cleanup ([59a33fb](https://github.com/visulima/visulima/commit/59a33fba3ed65ae965b227d1e860e05e1b707bfa))
* **vis:** remove ~10 eslint disables and fix mid-tier violations ([6a8a960](https://github.com/visulima/visulima/commit/6a8a960289c31d495cd3d37d2b28022516c02cd5))
* **vis:** remove ~10 stale-zero/trivial eslint disables ([ffda729](https://github.com/visulima/visulima/commit/ffda72972a7d44d3b6eb2d1942897ff211811172))
* **vis:** remove ~21 eslint disables and fix the violations ([6aec6e8](https://github.com/visulima/visulima/commit/6aec6e830c6e8816036f5dce8c6f57178f1e1af6))
* **vis:** rename PascalCase TUI components to kebab-case ([3aaa398](https://github.com/visulima/visulima/commit/3aaa398125f722770c1b44d0edb45ddfec2d0802))

### Code Refactoring

* **vis:** drop --json alias from vis list, use --format=json ([30251b0](https://github.com/visulima/visulima/commit/30251b016c5631bb200d580ece891ff783d67930))
* **vis:** fold vis json deps into vis list --deps --format=ndjson ([1d0c859](https://github.com/visulima/visulima/commit/1d0c85981b9b1db1a49a6932dd4986e1862f4725))
* **vis:** tighten verify+syncpack types from audit feedback ([277bf93](https://github.com/visulima/visulima/commit/277bf93f810e034c98b83c53a5ff09b7b4fe8688))
* **vis:** tighten versionGroups remainder filter ([9965d34](https://github.com/visulima/visulima/commit/9965d34e5425d9307f1a2207058c3916d2b76cfb))

### Tests

* **vis:** bump loader-resolution timeout to 30s to survive suite contention ([17d738d](https://github.com/visulima/visulima/commit/17d738db8aee272fb9abbb40d0f2a094f16c5eae))
* **vis:** cover custom-types format outputs ([b99ea50](https://github.com/visulima/visulima/commit/b99ea50a7b270bbc56984adf8a3f3c7b154559bb))
* **vis:** cover syncpack-parity features and wire --query into --deps ([f913f51](https://github.com/visulima/visulima/commit/f913f51ba78e427c57099c9819f3013c5c88231d)), closes [pnpm-workspace.yaml#overrides](https://github.com/visulima/pnpm-workspace.yaml/issues/overrides)

### Continuous Integration

* **vis:** move schemas drift check out of vitest ([6da612b](https://github.com/visulima/visulima/commit/6da612bf459095777c163707747f6f0a29bf2fec))


### Dependencies

* **@visulima/cerebro:** upgraded to 3.0.0-alpha.15
* **@visulima/fs:** upgraded to 5.0.0-alpha.14
* **@visulima/package:** upgraded to 5.0.0-alpha.13
* **@visulima/pail:** upgraded to 4.0.0-alpha.13
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.10
* **@visulima/tui:** upgraded to 1.0.0-alpha.7

## @visulima/vis [1.0.0-alpha.11](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.10...@visulima/vis@1.0.0-alpha.11) (2026-05-04)

### Features

* **task-runner,vis:** cache restoration fidelity ([a15cb22](https://github.com/visulima/visulima/commit/a15cb22bde832cfe76ee017722b8b9f9102dac8f))
* **task-runner:** add REAPI gRPC backend, cacheMode, and cache doctor ([03e6da9](https://github.com/visulima/visulima/commit/03e6da97beb84f6adc4a07a1c7ca4acf28be3b33))
* **task-runner:** add URI-based input format ([050b583](https://github.com/visulima/visulima/commit/050b5838c15590a3ccba0ca99ad585cbabc36d99))
* **vis:** add --json and --describe to vis generate ([396c89b](https://github.com/visulima/visulima/commit/396c89b29ddca99b01394508fda4b3d6b1804a3a))
* **vis:** add `vis add --to <pkg>` auto-conforming to catalogs (syncpack[#285](https://github.com/visulima/visulima/issues/285)) ([03a5641](https://github.com/visulima/visulima/commit/03a56411fe88165395ec081f1d9caee2474fbf2a))
* **vis:** add 33 inferTargets detectors ([b4b4684](https://github.com/visulima/visulima/commit/b4b468436ed2c48484ecbf69539b0121870fd124))
* **vis:** add ai heal + heal accept commands ([3c6fa32](https://github.com/visulima/visulima/commit/3c6fa323c8133d95a17fe9bc19ffd3d8aeb37c4e))
* **vis:** add Buildkite CI provider and `vis generate buildkite-ci` builtin ([845ac99](https://github.com/visulima/visulima/commit/845ac99a37dc9f280d5bba11aad4cf196cdaaebc)), closes [#19](https://github.com/visulima/visulima/issues/19)
* **vis:** add Claude skill for vis-mcp consumption ([434ceb2](https://github.com/visulima/visulima/commit/434ceb2e8d6c49f31a3b7f84d45c35de247a4806))
* **vis:** add discover-help subcommand, drop --format from ai root ([36d3990](https://github.com/visulima/visulima/commit/36d3990f7ee6368687af8151454a86181f188511))
* **vis:** add replay + strict env, finish service registry ([c6db6d5](https://github.com/visulima/visulima/commit/c6db6d54688c43960b5aef9650b3bbc0292c0a58)), closes [#10](https://github.com/visulima/visulima/issues/10) [#16](https://github.com/visulima/visulima/issues/16) [#20](https://github.com/visulima/visulima/issues/20)
* **vis:** inferred targets, preflight, services ([9697571](https://github.com/visulima/visulima/commit/96975719f12ccaf051452ecc60f07f1df0b5bc69)), closes [#11](https://github.com/visulima/visulima/issues/11) [#21](https://github.com/visulima/visulima/issues/21)
* **vis:** list --targets table with type, cache, description ([a480e27](https://github.com/visulima/visulima/commit/a480e27a8d9a938a5225b9ebfda918de6c569f21)), closes [#22](https://github.com/visulima/visulima/issues/22) [#23](https://github.com/visulima/visulima/issues/23)

### Bug Fixes

* declare libc on linux binding subpackages ([078b31f](https://github.com/visulima/visulima/commit/078b31f1a9029487c86651e75ecdad70f02b37e8)), closes [npm/cli#4828](https://github.com/npm/cli/issues/4828)
* **vis:** address review findings on services + inference ([c191cbc](https://github.com/visulima/visulima/commit/c191cbc3661a2885488daa44554b642e64785e52))
* **vis:** preserve probe error on close failure and clamp formatAge ([f1d71d6](https://github.com/visulima/visulima/commit/f1d71d63a5432fc2ed8c09c9a0a87e4e59b83b0b))
* **vis:** tighten update command view and reduce duplicated security warnings ([4002b43](https://github.com/visulima/visulima/commit/4002b4379aadd00bac5c5e3d9c4eb5796b9d7b3d))

### Documentation

* **vis:** add AI integration guide ([a6dbbe0](https://github.com/visulima/visulima/commit/a6dbbe0bf8c03519764ff41da9efdd4cb4439b77))
* **vis:** add ai/list pages, stub 18 commands, refresh flags ([71b81ca](https://github.com/visulima/visulima/commit/71b81ca8704548bca0ec33437854476eb425c411))
* **vis:** cover template introspection in AI guide and skill ([7763283](https://github.com/visulima/visulima/commit/7763283dfd0f94dc8ef25800fa9f48e6d7888c8e))

### Miscellaneous Chores

* catalog refresh + task-runner binding bump to 1.0.0-alpha.8 ([ff4548a](https://github.com/visulima/visulima/commit/ff4548a5678c992048a57e73c310757733c04756))
* **deps:** bump rust crates to current majors ([3a1d9bb](https://github.com/visulima/visulima/commit/3a1d9bb7f6e2c6b2d3862e212ae62707d60815cc))
* prettier sweep + catalog refresh ([5c7a610](https://github.com/visulima/visulima/commit/5c7a610d9b33d6df3eb3d3ba77b79759241ee1a4))

### Code Refactoring

* **task-runner,vis:** consolidate helpers and tighten branches ([d1290d1](https://github.com/visulima/visulima/commit/d1290d1f614036902c6803d8ff51df100fdd07ab))
* **task-runner,vis:** expose worktree helpers from task-runner ([12468d7](https://github.com/visulima/visulima/commit/12468d76bb03278ec56691ba0c6d9821c9482f94))
* **vis:** expose /config via folder barrel ([0cd155a](https://github.com/visulima/visulima/commit/0cd155a872dda22d201fd86f16f056dced9886be))
* **vis:** migrate otel plugin to @opentelemetry/api types ([6440f20](https://github.com/visulima/visulima/commit/6440f201e5c15013a941f014fc4a979c80314bcf))
* **vis:** mirror src/ layout in __tests__/ and lift __fixtures__ ([ddedc1b](https://github.com/visulima/visulima/commit/ddedc1bbf87d8e572e40cb6ad65452a947dac148))
* **vis:** unify path imports on @visulima/path ([06632ab](https://github.com/visulima/visulima/commit/06632aba64e0985bb24d476cbba7bebeebe08724))


### Dependencies

* **@visulima/cerebro:** upgraded to 3.0.0-alpha.14
* **@visulima/fs:** upgraded to 5.0.0-alpha.13
* **@visulima/package:** upgraded to 5.0.0-alpha.12
* **@visulima/task-runner:** upgraded to 1.0.0-alpha.9
* **@visulima/tui:** upgraded to 1.0.0-alpha.6

## @visulima/vis [1.0.0-alpha.10](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.9...@visulima/vis@1.0.0-alpha.10) (2026-04-30)

### Features

- **vis:** [@inherit](https://github.com/inherit) array merge sentinel ([c1334ab](https://github.com/visulima/visulima/commit/c1334ab75a84e12aa972aa1aba57ee74edbcc17d))
- **vis:** add manual typosquat list and scoped brand-jacks ([1eaef11](https://github.com/visulima/visulima/commit/1eaef1154bb3ca18f09cebee290a9857c5171339))
- **vis:** auto-recover orphaned runners via doctor --fix ([7c68a6e](https://github.com/visulima/visulima/commit/7c68a6e1fd163fdcfb2f4f663f78b5b81cf4df09))
- **vis:** cache diagnostics, retention, and quiet output style ([9ec307b](https://github.com/visulima/visulima/commit/9ec307b06cec5c3114a6e70abbf1f2346ce61910))
- **vis:** doctor checks for watch/signal runtime ([d7d53a7](https://github.com/visulima/visulima/commit/d7d53a7f520b64e72aa193e0beacf2722a82a6f4))
- **vis:** finish vis-side when:/always:/tokens migration ([3c3c759](https://github.com/visulima/visulima/commit/3c3c75946d716efa5971f6cf1fa9ae8d139d9652))
- **vis:** per-package vis.task.ts overlay ([14f6adf](https://github.com/visulima/visulima/commit/14f6adfc37b7ff552629309bd555d1fd3dd317f9)), closes [package.json#workspaces](https://github.com/visulima/package.json/issues/workspaces)
- **vis:** rewrite doctor with TUI store and live scan progress ([84f4923](https://github.com/visulima/visulima/commit/84f492376ef9129781464b26a50b1954b7e3b206))
- **vis:** secure-by-default install/add and lint cleanup ([28df4c4](https://github.com/visulima/visulima/commit/28df4c40504b7414460c57ef563593cfe14c5eeb))
- **vis:** split ai into nested subcommands, add discovery, unify cache type filter ([51d2b5e](https://github.com/visulima/visulima/commit/51d2b5ee9fdfcee0cbd4d5e5b9f2f1d08f9ef2ea))
- **vis:** support extends in vis.config.ts ([70d7b36](https://github.com/visulima/visulima/commit/70d7b36b362b0a7340e4717bdae12db355bf05e9))
- **vis:** typed errors for vis config loader ([0dce143](https://github.com/visulima/visulima/commit/0dce143247ba695eb7fa46f3b59c709c473bdc57))
- **vis:** watch keybinds and timeout escalation ([3181bb5](https://github.com/visulima/visulima/commit/3181bb50986b4d7e924a2d5b053a9883228ab08f))
- **vis:** worktree-aware shared task cache with --scope flag ([4328542](https://github.com/visulima/visulima/commit/4328542a9abfa16a40fa62cfe9e8d688eb0d9d81))

### Bug Fixes

- **vis:** address review findings on watch UX bundle ([edee703](https://github.com/visulima/visulima/commit/edee7038fe23a488791682dd8ce5c469b40a3e8c))
- **vis:** measure update list viewport for scrollbar ([4451cd3](https://github.com/visulima/visulima/commit/4451cd3726598ad1848c61800410f6d3146ec817))

### Documentation

- **vis:** document doctor command and Phase 2 watch/signal flow ([4e66350](https://github.com/visulima/visulima/commit/4e663505be135666757d9e90bbfd033f66466220)), closes [doctor#runtime](https://github.com/visulima/doctor/issues/runtime)
- **vis:** document layered configuration ([9a0f303](https://github.com/visulima/visulima/commit/9a0f3037f94992887e3551fbcd72f2dc73260305))
- **vis:** spec for layered configuration ([bcd830d](https://github.com/visulima/visulima/commit/bcd830dc9f1ed7e9dfc39f91649f839afe29bd87))

### Miscellaneous Chores

- **vis:** alphabetize VisConfig members in workspace.ts ([b7869a6](https://github.com/visulima/visulima/commit/b7869a650641a55d895dbf135bfec1a94f9f50e7))

### Code Refactoring

- **vis:** expose VisConfig types and move RFC under rfc/ ([3baa115](https://github.com/visulima/visulima/commit/3baa1151b6ec5d611135cc77e1b39911a4592470))
- **vis:** regroup src into folders and reuse visulima primitives ([18250d7](https://github.com/visulima/visulima/commit/18250d7bd39bccfdccc9737e13a8b0e7c28ffca2))

### Tests

- added more tests ([33f3f19](https://github.com/visulima/visulima/commit/33f3f191332ff9590d94ae543f3b7ef0b82de291))
- **vis:** scrub leaked GIT\_\* env vars in worktree fixture tests ([f066775](https://github.com/visulima/visulima/commit/f0667756c16cd3ad4e25541113e481966606fe62))

### Dependencies

- **@visulima/cerebro:** upgraded to 3.0.0-alpha.13
- **@visulima/task-runner:** upgraded to 1.0.0-alpha.8

## @visulima/vis [1.0.0-alpha.9](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.8...@visulima/vis@1.0.0-alpha.9) (2026-04-28)

### Features

- Add toolchain management with version manager detection and delegation ([#617](https://github.com/visulima/visulima/issues/617)) ([548b0e8](https://github.com/visulima/visulima/commit/548b0e8f9d59743be25abb97b5de3fdbeb681bd6))
- **vis:** add aube as default installer with PM fallback ([79a9933](https://github.com/visulima/visulima/commit/79a99333c0e73e69f375b36c56e40b2693dc4c90))
- **vis:** add ignore/sortOrder/unsorted/finalNewline/lineEnding to sort-package-json ([50f68df](https://github.com/visulima/visulima/commit/50f68dfc2bc31c082ef98b3ddcf73d3dee0cc080))
- **vis:** interactive TUI for bare `vis migrate` ([2171441](https://github.com/visulima/visulima/commit/217144190520447ba9fbe66a9a8f0c452469151e))

### Bug Fixes

- fixed spacing ([1544af2](https://github.com/visulima/visulima/commit/1544af21294edaaf5799846e6c6063c86def3d29))
- **vis:** use default colorize import ([2b95ad2](https://github.com/visulima/visulima/commit/2b95ad28207e699161ed201a43f175a630a06c61))

### Miscellaneous Chores

- added missing version key ([036d86e](https://github.com/visulima/visulima/commit/036d86e6cfa078e4f651327f630cec721f1bbc47))
- **vis:** upgrade packem to 2.0.0-alpha.76 ([9753759](https://github.com/visulima/visulima/commit/97537598a23a4f680e332ca2ea73ad64f301252a))

### Code Refactoring

- **vis:** adopt cerebro lazy commands; split each command into folder ([e1efc0f](https://github.com/visulima/visulima/commit/e1efc0fe57e39433c33c50b1ad2c9e971ea596ba))
- **vis:** drop native-binding wrapper; preserve indent in sort-package-json ([efcccb8](https://github.com/visulima/visulima/commit/efcccb8bedac2f7e7e0819b8eb12277e5bf71312))

### Tests

- **vis:** isolate host env in toolchain tests, fix assertion count ([d472635](https://github.com/visulima/visulima/commit/d4726350c3a68d574b08aff88369751f07216137))
- **vis:** scope PATH in ensureToolchain engines-pnpm test ([ced1571](https://github.com/visulima/visulima/commit/ced157139ba8c6140b85a11d6c3655b2412620ac))

### Dependencies

- **@visulima/cerebro:** upgraded to 3.0.0-alpha.12
- **@visulima/tui:** upgraded to 1.0.0-alpha.5

## @visulima/vis [1.0.0-alpha.8](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.7...@visulima/vis@1.0.0-alpha.8) (2026-04-22)

### Features

- **vis:** add --last-commit shortcut for hook run ([a841c8e](https://github.com/visulima/visulima/commit/a841c8ebfaf69d196cdc3115757c65705204d850))
- **vis:** migrate prek hooks to vis ([92fec22](https://github.com/visulima/visulima/commit/92fec22f61d1882eecd78ff139e4632f55ee3e00))
- **vis:** parse prek.toml via @visulima/fs/toml ([4599680](https://github.com/visulima/visulima/commit/459968089e8968f58edea35c5e2d801cdfbd2913))
- **vis:** translate remote prek hooks, file filters, and deps ([2705c8f](https://github.com/visulima/visulima/commit/2705c8f99e287bb93d0865361f376bafa8043736))
- **vis:** vis hook run/list/validate, migrate --dry-run, runner extras ([bce23d9](https://github.com/visulima/visulima/commit/bce23d912790f9fc2eafa7ce4596e66d0a70e97e))

### Bug Fixes

- added missing deps ([de0522f](https://github.com/visulima/visulima/commit/de0522f18286b23489cf6a51007ef3a4e7c5fd76))

### Documentation

- **vis:** document --last-commit and nested hook/migrate/cache commands ([a1f14d7](https://github.com/visulima/visulima/commit/a1f14d7ff5c1bfa2b038501f3c83c458746d3f31))

### Code Refactoring

- **vis:** split hook/migrate/cache into nested cerebro commands ([42c04fc](https://github.com/visulima/visulima/commit/42c04fc90b16b1538eddb77cf00b1d5d20372dba))

### Dependencies

- **@visulima/tui:** upgraded to 1.0.0-alpha.4

## @visulima/vis [1.0.0-alpha.7](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.6...@visulima/vis@1.0.0-alpha.7) (2026-04-22)

### Bug Fixes

- added [@bomb](https://github.com/bomb).sh/tab ([8be4063](https://github.com/visulima/visulima/commit/8be40636caff4e7eb4776869bb71e11cc6c76298))

### Miscellaneous Chores

- added [@bomb](https://github.com/bomb).sh/tab to exclude ([6e3839e](https://github.com/visulima/visulima/commit/6e3839e5973bac479d6b2e0cb2c3d3c59db3d416))

## @visulima/vis [1.0.0-alpha.6](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.5...@visulima/vis@1.0.0-alpha.6) (2026-04-22)

### Features

- Add comprehensive workspace configuration and command infrastructure ([#609](https://github.com/visulima/visulima/issues/609)) ([f4347bf](https://github.com/visulima/visulima/commit/f4347bfdcdd1b228cd9d842a927e446aaf23f035))
- Add CycloneDX 1.6 SBOM generation with `vis sbom` command ([#611](https://github.com/visulima/visulima/issues/611)) ([1e95276](https://github.com/visulima/visulima/commit/1e9527630958722a0f0f7e79d18bb23b5a57e0df))
- Add CycloneDX SBOM schema validation and TypeScript types ([#610](https://github.com/visulima/visulima/issues/610)) ([bd37e64](https://github.com/visulima/visulima/commit/bd37e6454f43116af94b5b6ae59d70d2cbe51d45))
- Migrate pnpm config from .npmrc to pnpm-workspace.yaml for v11 ([#608](https://github.com/visulima/visulima/issues/608)) ([af9321c](https://github.com/visulima/visulima/commit/af9321ccd2bacefbbda95248aea155c76c5d53ad))
- **secret-scanner:** regroup ScanOptions, add weak-passwords preset, polish SARIF ([1ddbfac](https://github.com/visulima/visulima/commit/1ddbfac6781408d750856003b5b5f53408afa5b3))
- **secret-scanner:** rust-native secret scanner with vis integration ([926a583](https://github.com/visulima/visulima/commit/926a5830efca68d9956f053496b0a5efb359eccd))
- **task-runner:** output globs, auto-writes, parallel cache IO ([137f53f](https://github.com/visulima/visulima/commit/137f53f7f5a4d8c16df511c9d145b2c158025a32))
- **vis, staged:** add env-var concurrency + fast-fail SIGKILL ([8fc5ae3](https://github.com/visulima/visulima/commit/8fc5ae3147901560f4b06848187da61d7a98819d))
- **vis, staged:** case-insensitive globs, auto-stage, parseConcurrent extraction ([671fa42](https://github.com/visulima/visulima/commit/671fa424f57cb1a94ef3d95be3d60b8632201675))
- **vis:** add `vis migrate kingfisher` for MongoDB Kingfisher users ([d7d8a5e](https://github.com/visulima/visulima/commit/d7d8a5e43c3d1d588180fcbe37e6789f68fa8d74))
- **vis:** add built-in staged-files workflow ([34c005a](https://github.com/visulima/visulima/commit/34c005a2fef371bda48139a5aba8c8858a1c8a42)), closes [#990](https://github.com/visulima/visulima/issues/990) [#1713](https://github.com/visulima/visulima/issues/1713) [#1722](https://github.com/visulima/visulima/issues/1722) [#33](https://github.com/visulima/visulima/issues/33)
- **vis:** add cache command for task runner cache ([#607](https://github.com/visulima/visulima/issues/607)) ([6752769](https://github.com/visulima/visulima/commit/67527692562b3dd9c03bb6a67c084ff1e694a560))
- **vis:** add info command for registry metadata lookup ([6e9c43d](https://github.com/visulima/visulima/commit/6e9c43d480445ff5b932193c44bbd9556cca3180))
- **vis:** add vis generate scaffolding command ([5e0bea1](https://github.com/visulima/visulima/commit/5e0bea179dd93bac8a5663e9d51a843c8f626c1b))
- **vis:** OTel plugin, --last-details, per-instance hook errors ([79c660f](https://github.com/visulima/visulima/commit/79c660f92e6982248dacd5e2bba0f113df338baf))
- **vis:** plugin API, task metadata, watch ergonomics, and run polish ([065c0dc](https://github.com/visulima/visulima/commit/065c0dc646f7e2769dcab9c01e0db52b401fcf99)), closes [#324](https://github.com/visulima/visulima/issues/324)
- **vis:** update secrets command for new scanner API + docs ([00bb0f0](https://github.com/visulima/visulima/commit/00bb0f057237e0ce88043f2c120d23b84f59d818))

### Bug Fixes

- **ci:** publish native addons via local semantic-release plugin ([974beb2](https://github.com/visulima/visulima/commit/974beb2d021e7b2afc86b958bd2137be88d2f464))
- **tooling:** resolve eslint and formatting issues ([399d292](https://github.com/visulima/visulima/commit/399d29282be5b29bb26b4e5b24d45e2a6cdeeca3))
- **tui:** inline component and hook barrel exports in ink entry ([1cf8dd2](https://github.com/visulima/visulima/commit/1cf8dd25c91a2001268fb9d964d95df649bf7832))
- **vis:** add missing space and drop extra line in update progress UI ([db1bac1](https://github.com/visulima/visulima/commit/db1bac1ecff50eac682a5cb33958cd30e4da2bf6))
- **vis:** filter truncated SBOM hashes that fail CycloneDX 1.6 schema validation ([34c7b22](https://github.com/visulima/visulima/commit/34c7b2268f68eac1095835aa65e21f998c3a63dc))
- **vis:** fixed types ([ff39190](https://github.com/visulima/visulima/commit/ff39190d92644bf592cbb1df81d69c224ede2bff))
- **vis:** harden vis generate edge cases and migrate moon templates ([ed37000](https://github.com/visulima/visulima/commit/ed3700059e34c2fb563890edf49fd6050ddfad37))
- **vis:** recover -- passthrough in generate and create commands ([688e6a9](https://github.com/visulima/visulima/commit/688e6a9b58766b341cc510d048669b753a30345a))
- **vis:** resolve type errors across commands, tui and utils ([187d460](https://github.com/visulima/visulima/commit/187d4607732799ac1711d2097f90666674850c75))

### Documentation

- **vis:** correct vis generate partial detection and lock CLI surface ([45b40a0](https://github.com/visulima/visulima/commit/45b40a072ffd61274309b3dbe63a3413e764cb9d))

### Miscellaneous Chores

- **api-platform:** apply pending lint and source updates ([3fb0043](https://github.com/visulima/visulima/commit/3fb0043a4cf35f752ca89a09a077100ae0142da8))
- bump engines.node to ^22.14.0 || >=24.10.0 ([c3d0931](https://github.com/visulima/visulima/commit/c3d0931d1504e4f21ebf50ea680cfa7ce4ba15ce))
- remove unused deprecated aliases ([#612](https://github.com/visulima/visulima/issues/612)) ([24ee546](https://github.com/visulima/visulima/commit/24ee546bcb2c17b8915622e4878797c00aa1d813))
- **vis:** apply pending lint and source updates ([f1f3a92](https://github.com/visulima/visulima/commit/f1f3a92c952d129cdcedae137de4b0e77ea787b4))
- **vis:** apply prettier and declare staged killSignal option ([23af135](https://github.com/visulima/visulima/commit/23af1357f19c22f3d4a67962ab2e28ac2ce64af1))
- **vis:** bump @eslint-react/eslint-plugin + fix revealed issues ([1c19670](https://github.com/visulima/visulima/commit/1c1967040e627d29857768150a992ff1e77fd3c1))
- **vis:** enforce curly braces and apply lint fixes ([9cf1d21](https://github.com/visulima/visulima/commit/9cf1d21f53bdb09fd93b30c7f9de758f16f8960d))
- **vis:** tighten toolbox, cache, and TUI typings ([a761ad7](https://github.com/visulima/visulima/commit/a761ad76d9200e1751e4ac1c7efd6619d1d1cde0))

### Code Refactoring

- replace inline import() types with top-level imports ([4569a4c](https://github.com/visulima/visulima/commit/4569a4ca04723da069f985855dcfab292f7347e1))
- **vis, staged:** move env-var concurrency fallback to the CLI layer ([31cb567](https://github.com/visulima/visulima/commit/31cb56767158e53f02ce2c5602a0221a774995b0))
- **vis:** read passthrough from toolbox.rawUnknown ([8d73d9c](https://github.com/visulima/visulima/commit/8d73d9c00924e02b98965d4cd89c8672a4fdffb8))
- **vis:** use @visulima/fs helpers, remove compiled artifacts from src ([dc03e7c](https://github.com/visulima/visulima/commit/dc03e7c053e8d7fb747cde38924efce6f489ca7f))

### Tests

- **vis:** add gated remote template integration test ([a626e56](https://github.com/visulima/visulima/commit/a626e5675630db044230400794a02d37ecbc0d31)), closes [visulima/visulima#alpha](https://github.com/visulima/visulima/issues/alpha)
- **vis:** remove native binding guard from tests ([40e8707](https://github.com/visulima/visulima/commit/40e870700930b1284701d0a33a72e589e1d3facd))

### Dependencies

- **@visulima/cerebro:** upgraded to 3.0.0-alpha.11
- **@visulima/secret-scanner:** upgraded to 1.0.0-alpha.1
- **@visulima/tui:** upgraded to 1.0.0-alpha.3

## @visulima/vis [1.0.0-alpha.5](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.4...@visulima/vis@1.0.0-alpha.5) (2026-04-09)

### Features

- **vis:** add includeLocked, packageMode, depFields, maturity period to update command ([4cf85e1](https://github.com/visulima/visulima/commit/4cf85e163e392d9dd48c3119c13d3e7a7c9a782e))

### Bug Fixes

- **vis:** use camelCase option names for cerebro CLI flags ([7f187a5](https://github.com/visulima/visulima/commit/7f187a557eb85ced5e2995b4e1a7cebc61484c45))

### Documentation

- **vis:** document new update command options and configuration ([3e72240](https://github.com/visulima/visulima/commit/3e72240dbddebb3abf896a6c941e713ba460a73d))

### Tests

- **vis:** add tests for update command features and fix config tests ([52635db](https://github.com/visulima/visulima/commit/52635db43243e47f781bc8bd3e79d620b72ecfb5))

### Dependencies

- **@visulima/tui:** upgraded to 1.0.0-alpha.2

## @visulima/vis [1.0.0-alpha.4](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.3...@visulima/vis@1.0.0-alpha.4) (2026-04-08)

### Features

- add comprehensive `vis create` scaffolding command ([#602](https://github.com/visulima/visulima/issues/602)) ([e029146](https://github.com/visulima/visulima/commit/e0291469fc8c55e76721333a20753c802820d3de))
- Add native Rust bindings for package manager operations ([#596](https://github.com/visulima/visulima/issues/596)) ([2ec22d0](https://github.com/visulima/visulima/commit/2ec22d023eade3fed67fb811696fbd8f7b52569d))
- Add Socket.dev security intelligence integration ([#599](https://github.com/visulima/visulima/issues/599)) ([c2e2b8a](https://github.com/visulima/visulima/commit/c2e2b8a55d1688c43b1deed82b8d954bc294fa11))
- Add sort-package-json command with native Rust implementation ([#601](https://github.com/visulima/visulima/issues/601)) ([8c5d2c3](https://github.com/visulima/visulima/commit/8c5d2c311d30077384df1b9194a870ac6687a0a4))
- Add typosquat detection for package names ([#603](https://github.com/visulima/visulima/issues/603)) ([16ef5e8](https://github.com/visulima/visulima/commit/16ef5e8acc3670cf1bf883f7a5d9483f331b6133))
- **cerebro:** add addGlobalOption API for CLI-wide options ([ccc1cc0](https://github.com/visulima/visulima/commit/ccc1cc085ed0189be49ab8da7d9dbbc69ba07c72))
- **task-runner, vis:** project constraints, CI partitioning, affected scopes ([29295e9](https://github.com/visulima/visulima/commit/29295e989ecdfe2019469d1917a6c90a92e17bcf))
- **tui:** add TreeView component with keyboard navigation and selection ([f3421e3](https://github.com/visulima/visulima/commit/f3421e36540f8c7a229e0176c683cb94c0d46e0f))
- **vis:** add ignore option to update config and check non-catalog package.json deps ([27e22dd](https://github.com/visulima/visulima/commit/27e22dd7efa30b7d77b8360b9eac9c7245de92a7))
- **vis:** add interactive devcontainer command for creating/editing .devcontainer/devcontainer.json ([9e1665f](https://github.com/visulima/visulima/commit/9e1665fb5a8cee7979a15d6b0a4ba7fa10cfe27c))
- **vis:** add interactive progress bar and replace CI detection with is-in-ci ([255a1b1](https://github.com/visulima/visulima/commit/255a1b100d0dd4bc614094f292b61fc88bc4ad62))
- **vis:** add interactive TUI for update and check commands ([3e96e7e](https://github.com/visulima/visulima/commit/3e96e7e68c444368ed91bc0654bbbfb9b857e7c5))
- **vis:** add navigation and scrollbar to run command task list ([83abf11](https://github.com/visulima/visulima/commit/83abf11670ea924e9df0a966bd9ce1049dcdcb5e))
- **vis:** add terminal links, use cerebro performance helpers ([abc7f89](https://github.com/visulima/visulima/commit/abc7f8937ce43c8446e422f48e5e307b7d0843b0))
- **vis:** add TUI lifecycles with dynamic and static terminal output ([d7eeae1](https://github.com/visulima/visulima/commit/d7eeae1e51c4ffa707f7506ef0ed2f7860f37faf))
- **vis:** expand devcontainer command with templates, validation, and config properties ([807e730](https://github.com/visulima/visulima/commit/807e730a43f0ea644d016b4f5506706972d2ff41))
- **vis:** group CLI commands into logical categories for help output ([0a4cac8](https://github.com/visulima/visulima/commit/0a4cac859c8edf7aacdacca7b9a03219967d525a))
- **vis:** interactive TUI graph viewer, enriched sample workspace ([b821f34](https://github.com/visulima/visulima/commit/b821f34b5b125aef107c7bca1b2aab7d84826651))
- **vis:** redesign TUI with 3-view architecture and NX-style layout ([72da46f](https://github.com/visulima/visulima/commit/72da46fd9dac1227c0abc80709196e7c9b89c017))
- **vis:** replace inline TUI with full-screen Nx-style interactive task runner ([1409aad](https://github.com/visulima/visulima/commit/1409aad879c713051bba12298a3feb1d5ba852f2))
- **vis:** set terminal title to project name on startup ([204622a](https://github.com/visulima/visulima/commit/204622acd943ccad738b33f5e945190e38f5839f))
- **vis:** use concurrent process runner with bounded output buffering ([901c02f](https://github.com/visulima/visulima/commit/901c02fc5a5e131c1d3316c869b321390de901a4))

### Bug Fixes

- resolve failing tests across multiple packages ([2b4b6f0](https://github.com/visulima/visulima/commit/2b4b6f04169b60fdc4cf77b293015436a272c0fb))
- **tsconfig:** add node types and fix implicit any parameter ([1744d82](https://github.com/visulima/visulima/commit/1744d82a07fca03f2e6ff660b918e9b2623acf69))
- **tui:** apply upstream ResizeObserver NaN guard and measurement extraction ([bcd4fd1](https://github.com/visulima/visulima/commit/bcd4fd16e7e0fda7d3de09657dfe76ce46fa370a))
- **tui:** prevent interactive apps from exiting on beforeExit ([449e84c](https://github.com/visulima/visulima/commit/449e84ca739d9dd48728f40ad9514359306f9527))
- **vis,tui:** fix 10 code review issues across TUI components ([3410347](https://github.com/visulima/visulima/commit/34103473cb661cca4187661e59b396eecff1bdec))
- **vis,tui:** validate directory in detectPm and use useLayoutEffect in StaticRender ([de53e9b](https://github.com/visulima/visulima/commit/de53e9b7a944a3778f0d10f1daa1653a1063d9b3))
- **vis:** add explicit type annotation for isolatedDeclarations compatibility ([235d389](https://github.com/visulima/visulima/commit/235d389f8fd3ffa4de2d867eaff781dccd99be20))
- **vis:** add explicit type annotations for isolatedDeclarations compatibility ([5a5f35c](https://github.com/visulima/visulima/commit/5a5f35cd0e92aff38f4c7bd8f31dda5e813ff568))
- **vis:** exclude native binding deps from unused dependency check ([0e8409e](https://github.com/visulima/visulima/commit/0e8409e66676803fb1494fa32df64cdc44969966))
- **vis:** expand StagedConfig type and support Bun object-form workspaces ([af810bc](https://github.com/visulima/visulima/commit/af810bc10a512ec0ed390152e9d59ece681f7360))
- **vis:** fix broken lib-a dep in sample workspace example ([538b7d4](https://github.com/visulima/visulima/commit/538b7d42d0b09313ff87342143f0c7502788092b))
- **vis:** fix failing tests across tui, catalog, and pm-runner modules ([1c29189](https://github.com/visulima/visulima/commit/1c29189ad39061085cc10ca316d1128d52e88811))
- **vis:** fix tips CI test by resetting modules before doMock ([c578ef5](https://github.com/visulima/visulima/commit/c578ef55c1176397448136c8e190992cdf50eb08))
- **vis:** improve devcontainer TUI scrolling, mount suggestions, and review fixes ([6bb03da](https://github.com/visulima/visulima/commit/6bb03dae9f48d9a6461bdfce2ad29da3f16c4ecf))
- **vis:** overhaul TUI with pail InteractiveManager and tabular layout ([ecab9ff](https://github.com/visulima/visulima/commit/ecab9ffc61531b76a58b89202401f1266a5decea))
- **vis:** resolve eslint errors ([b9ee58b](https://github.com/visulima/visulima/commit/b9ee58b179588fa9f3c08178f26dac7cc8e7f6c5))
- **vis:** resolve test failures across multiple modules ([5728d8a](https://github.com/visulima/visulima/commit/5728d8aabae0fb0bb8c64527f61b8663b73148f2))
- **vis:** support Bun object-form workspaces in migration catalog handling ([f44a17f](https://github.com/visulima/visulima/commit/f44a17fe7836febfac4012f744438df70f36af6b))
- **vis:** TUI polish - compact split, responsive layout, double output fix ([e0487ea](https://github.com/visulima/visulima/commit/e0487ea735ecc2734046ccaedc9588a8ca165674)), closes [#1e1e1e](https://github.com/visulima/visulima/issues/1e1e1e)

### Performance Improvements

- **vis:** wrap immutable TUI components with StaticRender ([00e47e9](https://github.com/visulima/visulima/commit/00e47e9f7a6c562570e0b090b7940389451aa1ef))

### Styles

- cs fixs ([0666662](https://github.com/visulima/visulima/commit/066666293c50cde41c796dc38b4b62c48531a3c0))

### Miscellaneous Chores

- added og images ([02d9d1e](https://github.com/visulima/visulima/commit/02d9d1e47be3ce75679ea89e857dc4e4bfe4946b))
- apply linting and formatting fixes across packages ([5d150a5](https://github.com/visulima/visulima/commit/5d150a578f9ce861c791843c683deeb849b774a9))
- update git ignore ([67ac9cf](https://github.com/visulima/visulima/commit/67ac9cfd5969f54fbbbb426b3277472f75b0d520))
- update license.md ([d4fb70e](https://github.com/visulima/visulima/commit/d4fb70ec954722345967ef2c607322402d25f2d9))
- update lock file ([e58ef7c](https://github.com/visulima/visulima/commit/e58ef7c5764fc262e72504f31b4d97def449ee89))
- **vis:** add .gitignore for cache, update changelog and lint fixes ([32d5ae8](https://github.com/visulima/visulima/commit/32d5ae841e79cb436273a73003ca42e610e912a5))
- **vis:** apply auto-fix formatting ([098aa0f](https://github.com/visulima/visulima/commit/098aa0fabf17efee373987006a9ed9bad150f69d))
- **vis:** apply linter auto-fixes ([c6ca2aa](https://github.com/visulima/visulima/commit/c6ca2aa6b648fcb90ef16a24502bbc753cdce712))
- **vis:** apply prettier formatting ([05476bc](https://github.com/visulima/visulima/commit/05476bc9d9c1fd8a34423081159558576bfa6490))
- **vis:** expand braceless if/else statements to block syntax ([85f2595](https://github.com/visulima/visulima/commit/85f259532872b6d478e96a42b8122db6730ef280))
- **vis:** expand inline if-return to block syntax ([69a6c77](https://github.com/visulima/visulima/commit/69a6c7778eb40c33fd945e85a1c11607ae8c62c5))
- **vis:** migrate .prettierrc.cjs to prettier.config.js ([2caed59](https://github.com/visulima/visulima/commit/2caed5911cd31a89f4db68c570a11cc74080820a))

### Code Refactoring

- **vis:** address review findings across optimize and audit ([317dca8](https://github.com/visulima/visulima/commit/317dca88a16f6604c267f9240556d7e15a563a95))
- **vis:** apply Nothing design system to TUI components ([3d0517d](https://github.com/visulima/visulima/commit/3d0517d6225f75ea2e2ccf6170efdfa7911bf0c2))
- **vis:** unify TUI style across run and update commands ([2c85520](https://github.com/visulima/visulima/commit/2c855204a1972596e079a42e12b3a79aba6c657c))
- **vis:** update commands, TUI components, and project scaffolding ([26b40fb](https://github.com/visulima/visulima/commit/26b40fb3521411f750d176ad638c353bd7e36f44))

### Tests

- **vis:** add 50 sample workspace packages for TUI testing ([579d05b](https://github.com/visulima/visulima/commit/579d05b46e2f5bad73297dfab823016663d3041e))

### Build System

- regenerate NAPI-RS bindings as ESM ([f202caf](https://github.com/visulima/visulima/commit/f202caf3dc383a2ec24815c4935d8d68c29f33d0))
- switch NAPI-RS native builds to ESM output ([3d7cd61](https://github.com/visulima/visulima/commit/3d7cd615ad830392005915735c11771e0247ef3f))

### Continuous Integration

- distribute native artifacts for all three packages (task-runner, tui, vis) ([78760ec](https://github.com/visulima/visulima/commit/78760ec805ee4ed38a134ab18fa39b398527cef9))

### Dependencies

- **@visulima/ansi:** upgraded to 4.0.0-alpha.8
- **@visulima/cerebro:** upgraded to 3.0.0-alpha.10
- **@visulima/colorize:** upgraded to 2.0.0-alpha.8
- **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.3
- **@visulima/find-cache-dir:** upgraded to 3.0.0-alpha.7
- **@visulima/fs:** upgraded to 5.0.0-alpha.7
- **@visulima/humanizer:** upgraded to 3.0.0-alpha.9
- **@visulima/package:** upgraded to 5.0.0-alpha.7
- **@visulima/path:** upgraded to 3.0.0-alpha.8
- **@visulima/task-runner:** upgraded to 1.0.0-alpha.4
- **@visulima/tui:** upgraded to 1.0.0-alpha.1

## @visulima/vis [1.0.0-alpha.3](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.2...@visulima/vis@1.0.0-alpha.3) (2026-03-26)

### Features

- **web:** auto-generate packages page from workspace metadata ([623e520](https://github.com/visulima/visulima/commit/623e5207693a7fe720f5f2f179593a3654c880e3))

### Dependencies

- **@visulima/boxen:** upgraded to 3.0.0-alpha.8
- **@visulima/cerebro:** upgraded to 3.0.0-alpha.9
- **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.2
- **@visulima/fs:** upgraded to 5.0.0-alpha.6
- **@visulima/package:** upgraded to 5.0.0-alpha.6
- **@visulima/path:** upgraded to 3.0.0-alpha.7
- **@visulima/tabular:** upgraded to 4.0.0-alpha.8
- **@visulima/task-runner:** upgraded to 1.0.0-alpha.3

## @visulima/vis [1.0.0-alpha.2](https://github.com/visulima/visulima/compare/@visulima/vis@1.0.0-alpha.1...@visulima/vis@1.0.0-alpha.2) (2026-03-26)

### Dependencies

- **@visulima/task-runner:** upgraded to 1.0.0-alpha.2

## @visulima/vis 1.0.0-alpha.1 (2026-03-26)

### Features

- Add @visulima/task-runner , vis and find-ai-runner ([#594](https://github.com/visulima/visulima/issues/594)) ([034b5db](https://github.com/visulima/visulima/commit/034b5db8aadcc02e23abe007208c5196859c7755))

### Bug Fixes

- **vis:** fall back to package.json deps when pnpm/bun have no catalogs ([8da8e19](https://github.com/visulima/visulima/commit/8da8e190a40abc22e18e3af740a594edc8cc382d))
- **vis:** isolate loadNpmrc test from host ~/.npmrc ([a7016d6](https://github.com/visulima/visulima/commit/a7016d6ce8770c1d462ebfb9b2dab530fcedac5d))

### Dependencies

- **@visulima/boxen:** upgraded to 3.0.0-alpha.7
- **@visulima/cerebro:** upgraded to 3.0.0-alpha.8
- **@visulima/find-ai-runner:** upgraded to 1.0.0-alpha.1
- **@visulima/fs:** upgraded to 5.0.0-alpha.5
- **@visulima/package:** upgraded to 5.0.0-alpha.5
- **@visulima/path:** upgraded to 3.0.0-alpha.6
- **@visulima/tabular:** upgraded to 4.0.0-alpha.7
- **@visulima/task-runner:** upgraded to 1.0.0-alpha.1
