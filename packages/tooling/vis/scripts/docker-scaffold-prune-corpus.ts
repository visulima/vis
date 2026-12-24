/**
 * The inputs of the golden corpus of the pnpm lockfile pruner of `vis docker scaffold`
 * (`native/cli/tests/fixtures/docker-scaffold-prune-corpus.json`).
 *
 * Each case is a `pnpm-lock.yaml` and the project roots of a focus closure (the root importer `.` is always kept).
 * `__tests__/native/docker-scaffold-prune-corpus.test.ts` runs every case through `prunePnpmLockfile`, the function
 * `scaffoldDockerContext` calls, and records what it returned: the text it writes and the line it logs, or the error it throws.
 * The native pruner (`native/cli/src/docker_lockfile.rs`) is replayed against that record without Node: where it answers, its
 * bytes must be Node's; where a case says it must answer (`native: true`), it must; where a case says it must not
 * (`native: false`), it hands the run to Node.
 *
 * What the cases cover:
 *
 * - hand-written lockfiles of the shapes pnpm writes (versions 5.4, 6.0 and 9.0, a single package, a workspace with several
 *   importers, overrides, patched dependencies, catalogs, peer-suffixed snapshots, optional, dev and production
 *   dependencies, workspace links, a missing importer), and the shapes outside the native reader's subset;
 * - slices of real lockfiles (`native/cli/tests/fixtures/docker-scaffold-prune/*.yaml`, cut from this repository's own),
 *   and copies of the lockfiles of the benchmark workspace and of the Docker example (the originals change with every dependency
 *   update, the copies do not);
 * - a matrix of scalars in every position (a value, a key, a block sequence item, a flow mapping value, a flow sequence item,
 *   and as a string in single quotes), to hold the reader and the writer to the library on every spelling they decide on;
 * - texts made from the hand-written ones by a seeded mutator, to hold the reader to the parser on inputs nobody wrote.
 */

import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export interface PruneCase {
    /** A file of the package (relative to `packages/tooling/vis`) instead of `text`. */
    file?: string;
    name: string;
    /**
     * `true`: the native pruner must answer. `false`: it must hand the run to Node. Absent: either, but an answer must be
     * Node's.
     */
    native?: boolean;
    /** The importers of the focus closure, as `project.root` is (the workspace root is always added). */
    roots: string[];
    text?: string;
}

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export const readCase = (item: PruneCase): string => (item.file === undefined ? (item.text ?? "") : readFileSync(join(packageRoot, item.file), "utf8"));

const SLICES = "native/cli/tests/fixtures/docker-scaffold-prune";

// ---- hand-written lockfiles ------------------------------------------------------------------------------------------

const V9_SETTINGS = "settings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\n";

/** A workspace of four importers: `app` uses `lib` and `react`, `lib` uses `lodash`, `other` is on its own. */
const V9_WORKSPACE = `lockfileVersion: '9.0'

${V9_SETTINGS}
overrides:
  '@vitest/mocker@>=2.1.0 <4.1.11': ^4.1.12
  lodash@<=4.17.23: ^4.18.1
  nanoid@<3.3.18: ^3.3.18

patchedDependencies:
  foo@1.0.0:
    hash: abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789
    path: patches/foo@1.0.0.patch

catalogs:
  default:
    react:
      specifier: ^18.3.0
      version: 18.3.1
  build:
    '@scope/tool':
      specifier: 1.2.3
      version: 1.2.3

importers:

  .:
    devDependencies:
      typescript:
        specifier: ^5.4.0
        version: 5.4.5

  packages/app:
    dependencies:
      '@scope/lib':
        specifier: workspace:*
        version: link:../lib
      react:
        specifier: 'catalog:'
        version: 18.3.1
      react-dom:
        specifier: ^18.3.0
        version: 18.3.1(react@18.3.1)
    devDependencies:
      vitest:
        specifier: ^1.0.0
        version: 1.6.0
    optionalDependencies:
      fsevents:
        specifier: ^2.3.3
        version: 2.3.3

  packages/lib:
    dependencies:
      lodash:
        specifier: ^4.17.21
        version: 4.17.21
    dependenciesMeta:
      lodash:
        injected: true

  packages/other:
    dependencies:
      left-pad:
        specifier: 1.3.0
        version: 1.3.0

packages:

  '@types/node@20.12.7':
    resolution: {integrity: sha512-wCdL+UPQ6iL5g7+Z5mWvQ4FrZ6EWJc6a8Gk4kGb9Lg0O0v2q3b1eJxkFQ==}

  fsevents@2.3.3:
    resolution: {integrity: sha512-5xoDfX+fL7faATnagmWPpbFtwh/R77WmMMqqHLS+8Q/HDAvh7mjZLKQ9wZMJ8H3zT0g5kv0wbyV1v1x50Dl2aA==}
    engines: {node: ^8.16.0 || ^10.6.0 || >=11.0.0}
    os: [darwin]

  left-pad@1.3.0:
    resolution: {integrity: sha512-XI5MPzVNApjAyhQzphX8BkmKsKUxD4LdyK24iZeQGinBN9yTQT3bFlCBy/aVx2HrNcqQGsdot8ghrjyrvMCoEA==}
    deprecated: use String.prototype.padStart()

  lodash@4.17.21:
    resolution: {integrity: sha512-v2kDEe57lecTulaDIuNTPy3Ry4gLGJ6Z1O3vE1krgXZNrsQ+LFTGHVxVjcXPs17LhbZVGedAJv8XZ1tvj5FvSg==}

  loose-envify@1.4.0:
    resolution: {integrity: sha512-lyuxPGr/Wfhrlem2CL/UcnUc1zcqKAImBDzukY7Y5F/yQiNdko6+fRLevlw1HgMySw7f611UIY408EtxRSoK3Q==}
    hasBin: true

  react-dom@18.3.1:
    resolution: {integrity: sha512-5m4nQKp+rZRb09LNH59GM4BxTh9251/ylbKIbpe7TpGxfJ+9kv6BLkLBXIjjspbgbnIBNqlI23tRnTWT0snUIw==}
    peerDependencies:
      react: ^18.3.1

  react@18.3.1:
    resolution: {integrity: sha512-wS+hAgJShR0KhEvPJArfuPVN1+Hz1t0Y6n5jLrGQbkb4urgPE/0Rve+1kMB1v/oWc3dNd2kMnTP9qYNxiOGp8A==}
    engines: {node: '>=0.10.0'}

  typescript@5.4.5:
    resolution: {integrity: sha512-vcI4UpRgg81oIRUFwR0WSIHKt11nJ7SUA7SUFvOiEfi0qAQlsJ34zS5ulzWqiL8H1mzHdLuUBgfHBB88G/U2+Q==}
    engines: {node: '>=14.17'}
    hasBin: true

  vitest@1.6.0:
    resolution: {integrity: sha512-H5r/dN06swuFnzNFhq/dnz37bPXnq8xB2xB5JOVk8K09rUtoeNN+LHWkoQ0A/i3hvbUKKcCei9KpbxqHMLhLLA==}
    engines: {node: ^18.0.0 || >=20.0.0}
    hasBin: true
    peerDependencies:
      '@types/node': ^18.0.0 || >=20.0.0
    peerDependenciesMeta:
      '@types/node':
        optional: true

snapshots:

  '@types/node@20.12.7': {}

  fsevents@2.3.3:
    optional: true

  left-pad@1.3.0: {}

  lodash@4.17.21: {}

  loose-envify@1.4.0:
    dependencies:
      js-tokens: 4.0.0

  js-tokens@4.0.0: {}

  react-dom@18.3.1(react@18.3.1):
    dependencies:
      loose-envify: 1.4.0
      react: 18.3.1
      scheduler: 0.23.2

  react@18.3.1:
    dependencies:
      loose-envify: 1.4.0

  scheduler@0.23.2:
    dependencies:
      loose-envify: 1.4.0

  typescript@5.4.5: {}

  vitest@1.6.0(@types/node@20.12.7):
    dependencies:
      '@types/node': 20.12.7
    optionalDependencies:
      fsevents: 2.3.3
`;

const V9_SINGLE = `lockfileVersion: '9.0'

${V9_SETTINGS}
importers:

  .:
    dependencies:
      left-pad:
        specifier: 1.3.0
        version: 1.3.0

packages:

  left-pad@1.3.0:
    resolution: {integrity: sha512-XI5MPzVNApjAyhQzphX8BkmKsKUxD4LdyK24iZeQGinBN9yTQT3bFlCBy/aVx2HrNcqQGsdot8ghrjyrvMCoEA==}

  never-used@1.0.0:
    resolution: {integrity: sha512-aaaa}

snapshots:

  left-pad@1.3.0: {}

  never-used@1.0.0: {}
`;

/** Peer suffixes nested and repeated, scoped names, aliases, a git and a tarball resolution, platform lists. */
const V9_PEERS = `lockfileVersion: '9.0'

${V9_SETTINGS}
importers:

  .: {}

  apps/web:
    dependencies:
      '@babel/core':
        specifier: ^7.24.0
        version: 7.24.5
      alias:
        specifier: npm:real-name@^1.0.0
        version: real-name@1.0.0
      from-git:
        specifier: github:user/repo#abc123
        version: https://codeload.github.com/user/repo/tar.gz/abc123
      next:
        specifier: ^14.2.0
        version: 14.2.3(@babel/core@7.24.5)(react-dom@18.3.1(react@18.3.1))(react@18.3.1)
      react:
        specifier: ^18.3.0
        version: 18.3.1
      react-dom:
        specifier: ^18.3.0
        version: 18.3.1(react@18.3.1)

packages:

  '@babel/core@7.24.5':
    resolution: {integrity: sha512-aaaa+/bb==}
    engines: {node: '>=6.9.0'}

  '@next/swc-darwin-arm64@14.2.3':
    resolution: {integrity: sha512-cccc}
    engines: {node: '>= 10'}
    cpu: [arm64]
    os: [darwin]

  '@next/swc-linux-x64-gnu@14.2.3':
    resolution: {integrity: sha512-dddd}
    engines: {node: '>= 10'}
    cpu: [x64]
    os: [linux]
    libc: [glibc]

  from-git@https://codeload.github.com/user/repo/tar.gz/abc123:
    resolution: {tarball: https://codeload.github.com/user/repo/tar.gz/abc123}
    version: 1.0.0

  next@14.2.3:
    resolution: {integrity: sha512-eeee}
    engines: {node: '>=18.17.0'}
    hasBin: true
    peerDependencies:
      '@opentelemetry/api': ^1.1.0
      react: ^18.2.0
      react-dom: ^18.2.0
    peerDependenciesMeta:
      '@opentelemetry/api':
        optional: true

  react-dom@18.3.1:
    resolution: {integrity: sha512-ffff}
    peerDependencies:
      react: ^18.3.1

  react@18.3.1:
    resolution: {integrity: sha512-gggg}
    engines: {node: '>=0.10.0'}

  real-name@1.0.0:
    resolution: {integrity: sha512-hhhh}
    deprecated: 'This package is deprecated: use "other" instead, it''s better'

  unused@2.0.0:
    resolution: {integrity: sha512-iiii}
    transitivePeerDependencies: [a, b]

snapshots:

  '@babel/core@7.24.5': {}

  '@next/swc-darwin-arm64@14.2.3':
    optional: true

  '@next/swc-linux-x64-gnu@14.2.3':
    optional: true

  from-git@https://codeload.github.com/user/repo/tar.gz/abc123: {}

  next@14.2.3(@babel/core@7.24.5)(react-dom@18.3.1(react@18.3.1))(react@18.3.1):
    dependencies:
      react: 18.3.1
      react-dom: 18.3.1(react@18.3.1)
    optionalDependencies:
      '@next/swc-darwin-arm64': 14.2.3
      '@next/swc-linux-x64-gnu': 14.2.3
    transitivePeerDependencies:
      - '@babel/core'

  react-dom@18.3.1(react@18.3.1):
    dependencies:
      react: 18.3.1

  react@18.3.1: {}

  real-name@1.0.0: {}

  unused@2.0.0: {}
`;

/** Version 6: the edges are in `packages`, the keys start with a slash, and there are no snapshots. */
const V6 = `lockfileVersion: '6.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

importers:

  .:
    dependencies:
      a:
        specifier: ^1.0.0
        version: 1.0.0
    devDependencies:
      b:
        specifier: ^2.0.0
        version: 2.0.0(c@3.0.0)

  packages/p:
    dependencies:
      d:
        specifier: ^1.0.0
        version: 1.0.0

packages:

  /a@1.0.0:
    resolution: {integrity: sha512-aa}
    dependencies:
      e: 1.0.0
    dev: false

  /b@2.0.0(c@3.0.0):
    resolution: {integrity: sha512-bb}
    peerDependencies:
      c: ^3.0.0
    dependencies:
      c: 3.0.0
    dev: true

  /c@3.0.0:
    resolution: {integrity: sha512-cc}
    dev: true

  /d@1.0.0:
    resolution: {integrity: sha512-dd}
    dev: false

  /e@1.0.0:
    resolution: {integrity: sha512-ee}
    dev: false

  /f@9.9.9:
    resolution: {integrity: sha512-ff}
    dev: false
`;

/** Version 5.4: a number as the version, \`specifiers\` and plain version strings in the importers, \`/name/version\` keys. */
const V5 = `lockfileVersion: 5.4

importers:

  .:
    specifiers:
      a: ^1.0.0
    dependencies:
      a: 1.0.0

  packages/p:
    specifiers:
      b: ^1.0.0
    dependencies:
      b: 1.0.0

packages:

  /a/1.0.0:
    resolution: {integrity: sha512-aa}
    dev: false

  /b/1.0.0:
    resolution: {integrity: sha512-bb}
    dev: false
`;

/** Version 5.4 without importers: a lockfile of one package. */
const V5_FLAT = `lockfileVersion: 5.4

specifiers:
  a: ^1.0.0

dependencies:
  a: 1.0.0

packages:

  /a/1.0.0:
    resolution: {integrity: sha512-aa}
    dev: false
`;

/** A snapshot key of more than 1024 characters, which pnpm writes as an explicit key (`? key` and `: value`). */
const LONG_KEY = `next@14.2.3${Array.from({ length: 36 }, (_value, index) => `(@scope/peer-package-${index}@1.${index}.0)`).join("")}`;

const V9_LONG = `lockfileVersion: '9.0'

${V9_SETTINGS}
importers:

  .: {}

  apps/web:
    dependencies:
      next:
        specifier: ^14.2.0
        version: ${LONG_KEY}
      react:
        specifier: ^18.3.0
        version: 18.3.1

packages:

  next@14.2.3:
    resolution: {integrity: sha512-eeee}

  react@18.3.1:
    resolution: {integrity: sha512-gggg}

  unused@1.0.0:
    resolution: {integrity: sha512-hhhh}

snapshots:

  ? ${LONG_KEY}
  : dependencies:
      react: 18.3.1
    optionalDependencies:
      unused: 1.0.0

  ? '@scope/long@1.0.0${"(a@1.0.0)".repeat(130)}'
  : {}

  ? "short@1.0.0"
  :
    dependencies:
      react: 18.3.1

  react@18.3.1: {}

  unused@1.0.0: {}
`;

/** A workspace small enough to mutate: two importers, a peer suffix, an optional and a development dependency. */
const V9_MINI = `lockfileVersion: '9.0'

importers:

  .: {}

  packages/app:
    dependencies:
      lib:
        specifier: workspace:*
        version: link:../lib
      react-dom:
        specifier: ^18.3.0
        version: 18.3.1(react@18.3.1)
    optionalDependencies:
      fsevents:
        specifier: ^2.3.3
        version: 2.3.3

  packages/lib:
    devDependencies:
      lodash:
        specifier: ^4.17.21
        version: 4.17.21

packages:

  fsevents@2.3.3:
    resolution: {integrity: sha512-aa==}
    os: [darwin]

  lodash@4.17.21:
    resolution: {integrity: sha512-bb==}

  react-dom@18.3.1:
    resolution: {integrity: sha512-cc==}
    peerDependencies:
      react: ^18.3.1

  react@18.3.1:
    resolution: {integrity: sha512-dd==}

snapshots:

  fsevents@2.3.3:
    optional: true

  lodash@4.17.21: {}

  react-dom@18.3.1(react@18.3.1):
    dependencies:
      react: 18.3.1

  react@18.3.1: {}
`;

const names = (count: number): string[] => Array.from({ length: count }, (_value, index) => `p${index}`);

/** Many importers and packages: a chain, so that the walk goes deep. */
const chain = (length: number): string => {
    const packages = names(length)
        .map((name, index) => `  ${name}@1.0.${index}:\n    resolution: {integrity: sha512-${name}}\n`)
        .join("\n");
    const snapshots = names(length)
        .map((name, index) => (index + 1 < length ? `  ${name}@1.0.${index}:\n    dependencies:\n      p${index + 1}: 1.0.${index + 1}\n` : `  ${name}@1.0.${index}: {}\n`))
        .join("\n");

    return `lockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n\n  packages/a:\n    dependencies:\n      p0:\n        specifier: 1.0.0\n        version: 1.0.0\n\npackages:\n\n${packages}\nsnapshots:\n\n${snapshots}`;
};

const HAND: PruneCase[] = [
    { name: "workspace, the app and what it reaches", native: true, roots: ["packages/app", "packages/lib"], text: V9_WORKSPACE },
    { name: "workspace, one importer", native: true, roots: ["packages/other"], text: V9_WORKSPACE },
    { name: "workspace, the root only", native: true, roots: [], text: V9_WORKSPACE },
    { name: "workspace, all importers", native: true, roots: ["packages/app", "packages/lib", "packages/other"], text: V9_WORKSPACE },
    { name: "workspace, the lib alone", native: true, roots: ["packages/lib"], text: V9_WORKSPACE },
    { name: "workspace, an importer the lockfile does not have", native: true, roots: ["packages/app", "packages/missing"], text: V9_WORKSPACE },
    { name: "workspace, a root with a trailing slash matches nothing", native: true, roots: ["packages/app/"], text: V9_WORKSPACE },
    { name: "workspace, the root named `.` twice", native: true, roots: [".", ".", "packages/lib"], text: V9_WORKSPACE },
    { name: "single package", native: true, roots: [], text: V9_SINGLE },
    { name: "single package, a root that is not there", native: true, roots: ["packages/x"], text: V9_SINGLE },
    { name: "peer suffixes, aliases, a git resolution, platform lists", native: true, roots: ["apps/web"], text: V9_PEERS },
    { name: "peer suffixes, no importer of the app", native: true, roots: [], text: V9_PEERS },
    { name: "version 6, edges in packages", native: true, roots: ["packages/p"], text: V6 },
    { name: "version 6, the root only", native: true, roots: [], text: V6 },
    { name: "version 5.4, importers with plain versions keep no package", native: true, roots: ["packages/p"], text: V5 },
    { name: "version 5.4 without importers", native: true, roots: [], text: V5_FLAT },
    { name: "the lockfile of an empty workspace", native: true, roots: [], text: "lockfileVersion: 9\n" },
    { name: "an empty workspace with a number as the version and settings", native: true, roots: [], text: `lockfileVersion: 9\n\n${V9_SETTINGS}\nimporters:\n\n  .: {}\n` },
    { name: "importers that have no dependencies", native: true, roots: ["a"], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n\n  a: {}\n\n  b: {}\n" },
    { name: "empty sections", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings: {}\n\noverrides: {}\n\ncatalogs: {}\n\npatchedDependencies: {}\n\nimporters: {}\n\npackages: {}\n\nsnapshots: {}\n" },
    { name: "keys that are dropped: time, checksums, ignored optional dependencies", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  autoInstallPeers: true\n\nneverBuiltDependencies:\n  - a\n\nonlyBuiltDependencies: [b, c]\n\npackageExtensionsChecksum: sha256-abc\n\npnpmfileChecksum: sha256-def\n\nignoredOptionalDependencies:\n  - fsevents\n\nimporters:\n\n  .: {}\n\ntime:\n  a@1.0.0: '2020-01-01T00:00:00.000Z'\n" },
    { name: "an explicit key of more than 1024 characters", native: true, roots: ["apps/web"], text: V9_LONG },
    { name: "an explicit key, the root only", native: true, roots: [], text: V9_LONG },
    { name: "explicit keys, short, with a scalar, a flow mapping and a nested mapping as the value", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  ? a\n  : 1\n  ? 'b'\n  : {c: d}\n  ? \"e\"\n  : f\n  ? g\n  :\n    h: i\n  ? j\n  : k: l\n    m: n\n  o: p\n\nimporters:\n\n  .: {}\n" },
    { name: "an explicit key with no colon line", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  ? a\n  b: c\n\nimporters:\n\n  .: {}\n" },
    { name: "an explicit key with a sequence as the value", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  ? a\n  : - b\n\nimporters:\n\n  .: {}\n" },
    { name: "an explicit key that is a mapping", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  ? a: b\n  : c\n\nimporters:\n\n  .: {}\n" },
    { name: "an explicit key with no value", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  ? a\n\nimporters:\n\n  .: {}\n" },
    { name: "a chain of 40 packages", native: true, roots: ["packages/a"], text: chain(40) },
    { name: "link:, file: and workspace: versions are not followed", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: link:../a\n        version: link:../a\n      b:\n        specifier: file:../b\n        version: file:../b\n      c:\n        specifier: workspace:*\n        version: workspace:*\n      d:\n        specifier: ^1.0.0\n        version: 1.0.0\n\npackages:\n\n  a@link:../a: {}\n\n  d@1.0.0: {}\n\nsnapshots:\n\n  d@1.0.0: {}\n" },
    { name: "the same package under two peer suffixes", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: 1.0.0\n        version: 1.0.0(b@1.0.0)\n\npackages:\n\n  a@1.0.0: {}\n\n  b@1.0.0: {}\n\nsnapshots:\n\n  a@1.0.0(b@1.0.0):\n    dependencies:\n      b: 1.0.0\n\n  a@1.0.0(b@2.0.0):\n    dependencies:\n      b: 2.0.0\n\n  b@1.0.0: {}\n\n  b@2.0.0: {}\n" },
    { name: "an importer entry with no version", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: ^1.0.0\n      b:\n        specifier: ^1.0.0\n        version: ''\n      c:\n        specifier: ^1.0.0\n        version: 1.0.0\n\npackages:\n\n  c@1.0.0: {}\n\nsnapshots:\n\n  c@1.0.0: {}\n" },
    { name: "a mapping in packages where snapshots are absent walks the edges of packages", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: 1.0.0\n        version: 1.0.0\n\npackages:\n\n  a@1.0.0:\n    dependencies:\n      b: 1.0.0\n    optionalDependencies:\n      c: 1.0.0\n\n  b@1.0.0: {}\n\n  c@1.0.0: {}\n\n  d@1.0.0: {}\n" },
    { name: "empty snapshots stop the walk of packages", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: 1.0.0\n        version: 1.0.0\n\npackages:\n\n  a@1.0.0:\n    dependencies:\n      b: 1.0.0\n\n  b@1.0.0: {}\n\nsnapshots: {}\n" },
    { name: "quoted keys and values in the spellings pnpm uses", native: true, roots: [], text: "lockfileVersion: '9.0'\n\noverrides:\n  '@a/b': '>=1.0.0 <2.0.0'\n  'c': 'it''s'\n  \"d\": \"e\"\n  f: 'true'\n  g: '1'\n  h: ''\n  i: '1.0'\n  j: '~'\n  k: '#x'\n  'l:m': 'n: o'\n\nimporters:\n\n  .: {}\n" },
    { name: "booleans and numbers as values", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: true\n  b: false\n  c: 1\n  d: 5.4\n  e: True\n  f: FALSE\n  g: 0\n  h: 123456789012345\n\nimporters:\n\n  .: {}\n" },
    { name: "the keys of a flow mapping, quoted and plain", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: {b: c, 'd': 'e', \"f\": \"g\", h: [i, j], k: {l: m}, n: {}, o: []}\n\nimporters:\n\n  .: {}\n" },
    { name: "a sequence at the indentation of its key", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  list:\n  - a\n  - 'b c'\n  other: x\n\nimporters:\n\n  .: {}\n" },
    { name: "plain scalars with spaces, colons and hashes inside", native: true, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: use this instead\n  b: https://example.com/a#b\n  c: a:b\n  d: npm:foo@^1.0.0\n  e: 'x y'\n  f: a,b\n  g: ^1.0.0 || ^2.0.0\n\nimporters:\n\n  .: {}\n" },
    // outside the subset of the native reader: Node answers
    { name: "a comment", native: false, roots: [], text: "# top\nlockfileVersion: '9.0'\n\nimporters:\n\n  .: {} # root\n" },
    { name: "a second document (pnpm 11)", native: false, roots: [], text: "---\nlockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n\n---\nlockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n" },
    { name: "a document start marker", native: false, roots: [], text: "---\nlockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n" },
    { name: "an anchor and an alias", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: &x 1\n  b: *x\n\nimporters:\n\n  .: {}\n" },
    { name: "a block scalar", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: |\n    text\n\nimporters:\n\n  .: {}\n" },
    { name: "a null value", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a:\n\nimporters:\n\n  .: {}\n" },
    { name: "a tilde as a value", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: ~\n\nimporters:\n\n  .: {}\n" },
    { name: "a duplicate key", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: 1\n  a: 2\n\nimporters:\n\n  .: {}\n" },
    { name: "a number that is written another way than JavaScript prints it", native: false, roots: [], text: "lockfileVersion: 9.0\n\nimporters:\n\n  .: {}\n" },
    { name: "a version in exponent form", native: false, roots: [], text: "lockfileVersion: 1e1\n\nimporters:\n\n  .: {}\n" },
    { name: "a key JavaScript treats as an array index", native: false, roots: [], text: "lockfileVersion: '9.0'\n\noverrides:\n  '2': a\n  b: c\n  '1': d\n\nimporters:\n\n  .: {}\n" },
    { name: "a key that is a number", native: false, roots: [], text: "lockfileVersion: '9.0'\n\noverrides:\n  1: a\n\nimporters:\n\n  .: {}\n" },
    { name: "the key __proto__", native: false, roots: [], text: "lockfileVersion: '9.0'\n\noverrides:\n  __proto__: a\n\nimporters:\n\n  .: {}\n" },
    { name: "no version", native: false, roots: [], text: "importers:\n\n  .: {}\n" },
    { name: "a tab", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n\ta: 1\n\nimporters:\n\n  .: {}\n" },
    { name: "carriage returns", native: false, roots: [], text: "lockfileVersion: '9.0'\r\n\r\nimporters:\r\n\r\n  .: {}\r\n" },
    { name: "non-ASCII text", native: false, roots: [], text: "lockfileVersion: '9.0'\n\noverrides:\n  caf\u00e9: a\n\nimporters:\n\n  .: {}\n" },
    { name: "a multi-line flow mapping", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: {b: c,\n    d: e}\n\nimporters:\n\n  .: {}\n" },
    { name: "a multi-line plain scalar", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: b\n    c\n\nimporters:\n\n  .: {}\n" },
    { name: "an escape in a double-quoted string", native: false, roots: [], text: 'lockfileVersion: \'9.0\'\n\nsettings:\n  a: "b\\nc"\n\nimporters:\n\n  .: {}\n' },
    { name: "a tag", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  a: !!str 1\n\nimporters:\n\n  .: {}\n" },
    { name: "a mapping in a sequence", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nsettings:\n  list:\n    - a: 1\n\nimporters:\n\n  .: {}\n" },
    { name: "an importer whose version is a number", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: 1\n        version: 1\n" },
    { name: "importers that is a sequence", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n  - a\n" },
    { name: "the top level is a sequence", native: false, roots: [], text: "- a\n- b\n" },
    { name: "an empty file", native: false, roots: [], text: "" },
    { name: "only a newline", native: false, roots: [], text: "\n" },
    { name: "text that is not YAML", native: false, roots: [], text: "{{{\n" },
    { name: "an unterminated quote", native: false, roots: [], text: "lockfileVersion: '9.0\n\nimporters:\n\n  .: {}\n" },
    { name: "a bad indentation", native: false, roots: [], text: "lockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n   a: 1\n" },
];

// ---- real lockfiles --------------------------------------------------------------------------------------------------

const REAL: PruneCase[] = [
    // Slices of this repository's own lockfile: catalogs, overrides, a patched dependency, peer suffixes of a few hundred
    // characters, importers of `npm/*: {}` entries.
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, shared/xxh3", native: true, roots: ["shared/xxh3"] },
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, the dashboard", native: true, roots: ["packages/tooling/vis/dashboard"] },
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, every importer", native: true, roots: ["shared/xxh3", "packages/tooling/vis/dashboard", "packages/terminal/tui/npm/darwin-arm64", "packages/terminal/tui/npm/linux-x64-gnu"] },
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, the platform packages", native: true, roots: ["packages/terminal/tui/npm/darwin-arm64", "packages/terminal/tui/npm/linux-x64-gnu"] },
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, the root only", native: true, roots: [] },
    { file: `${SLICES}/workspace-slice.yaml`, name: "slice of a real workspace, an importer it does not have", native: true, roots: ["packages/not/there"] },
    { file: `${SLICES}/benchmark-monorepo.yaml`, name: "benchmark monorepo, api", native: true, roots: ["packages/api"] },
    { file: `${SLICES}/benchmark-monorepo.yaml`, name: "benchmark monorepo, web and shared", native: true, roots: ["packages/web", "packages/shared"] },
    { file: `${SLICES}/benchmark-monorepo.yaml`, name: "benchmark monorepo, the root only", native: true, roots: [] },
    { file: `${SLICES}/docker-example.yaml`, name: "docker example, the api", native: true, roots: ["packages/api"] },
    { file: `${SLICES}/docker-example.yaml`, name: "docker example, the root only", native: true, roots: [] },
];

// ---- generated cases -------------------------------------------------------------------------------------------------

/** A small deterministic generator (mulberry32), so the corpus is the same on every machine. */
export const generator = (seed: number) => {
    let state = seed;

    const next = (): number => {
        state = (state + 0x6D_2B_79_F5) | 0;

        let value = Math.imul(state ^ (state >>> 15), 1 | state);

        value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value;

        return ((value ^ (value >>> 14)) >>> 0) / 4_294_967_296;
    };

    return {
        below: (limit: number): number => Math.floor(next() * limit),
        pick: <T>(items: readonly T[]): T => items[Math.floor(next() * items.length)] as T,
    };
};

export type Random = ReturnType<typeof generator>;

const WORDS = [
    "null", "Null", "NULL", "nULL", "~", "~a", "a~", "true", "True", "TRUE", "tRue", "false", "False", "FALSE", "fALSE", "yes", "no", "on", "off", "y", "n", "Y", "N", "<<", "=", "<", "$x", "a", "A", "z", "_", "x", "latest", "next",
];

const NUMBERS = [
    "0", "00", "01", "1", "10", "-1", "+1", "-0", "+0", "1.0", "1.5", "1.50", "1.", ".5", "-.5", "+.5", "5.", "5.4", "5.40", "6.0", "9.0", "0.5", "00.5", "0.0", "0.10", "1e3", "1E3", "1e+3", "1e-3", "1e", "e1", "1.5e3", ".5e3", "0x1F", "0x", "0X1F", "0o17", "0o", "0o8", "0b11", "1_000", ".inf", "-.inf", "+.inf", ".Inf", ".INF", ".nan", ".NaN", ".NAN", "+.nan", "-.nan", "0.1", "0.000001", "0.0000001", "123456789012345", "1234567890123456", "12345678901234567890", "9007199254740993", "999999999999999999999", "100000000000000000000", "1000000000000000000000", "0.1234567890123456", "123456789.01234", "123456789.012345", "1.2.3", "1.2.3-beta.1", "1.0.0", "1..2", "1-2", "1+2", "--1", "-", "+", ".", "..", "...", "1:30", "2001-01-01", "12:30:45",
];

const SPECS = [
    "^1.0.0", "~1.0", ">=1.0.0 <2", ">=1", "<1", "*", "x", "1.x", "npm:foo@1.0.0", "npm:@s/foo@^1.0.0", "github:a/b#abc", "https://x.y/z.tgz", "https://x.y/z:1", "link:../a", "file:../b", "workspace:*", "catalog:", "foo@1.0.0(bar@2.0.0)", "a@1(b@2(c@3))", "a b", "a  b", "a b c", " a", "a ", "  a", "a: b", "a:b", "a :b", "a:", ":a", "a #b", "a#b", "#a", "a # b", "- a", "-a", "? a", "?a", "a-", "a?", "{a}", "[a]", "a{", "a[", "}a", "]a", "a,b", ",a", "a, b", "'a'", "\"a\"", "a'b", "a\"b", "'", "\"", "''", "\"\"", "'a", "a'", "\\", "a\\b", "\\n", "|", ">", "|a", ">a", "a|", "a>", "!a", "a!", "&a", "a&", "*a", "a*", "%a", "a%", "@a", "a@", "@a/b", "a/b", "/a", "a/", "`a", "a`", "^a", "a^", "(a)", "a(b)", "$a", "a$", "+a", "a+", "=a", "a=", "<a", "a<", ">=a", ".a", "a.", "..a", "a..", "~", "~/a", "---", "--- a", "...", "... a", "a ---", "a: #", "a:#", "- ", "-\t", "a\\\\b", "a/*b*/", "a;b", "a=b", "a&b", "a||b", "a ?? b",
];

/** Every printable ASCII character alone and inside a word. */
const CHARACTERS: string[] = [];

for (let code = 0x20; code <= 0x7E; code += 1) {
    const character = String.fromCodePoint(code);

    CHARACTERS.push(character, `a${character}b`);
}

const ALPHABET = ["a", "b", "1", ".", "-", "_", ":", "@", "/", " ", "#", ",", "[", "]", "{", "}", "'", '"', "\\", "|", ">", "!", "%", "&", "*", "?", "^", "~", "=", "<", "(", ")", "e", "x", "0", "+"];

const randomScalars = (random: Random, count: number): string[] => {
    const scalars: string[] = [];

    for (let index = 0; index < count; index += 1) {
        let scalar = "";

        for (let at = 0, length = 1 + random.below(8); at < length; at += 1) {
            scalar += random.pick(ALPHABET);
        }

        scalars.push(scalar);
    }

    return scalars;
};

const wrap = (section: string): string => `lockfileVersion: '9.0'\n\n${section}\nimporters:\n\n  .: {}\n`;

const quote = (text: string): string => `'${text.replaceAll("'", "''")}'`;

const POSITIONS: { build: (raw: string) => string; name: string }[] = [
    { build: (raw) => wrap(`overrides:\n  k: ${raw}\n`), name: "value" },
    { build: (raw) => wrap(`overrides:\n  ${raw}: v\n`), name: "key" },
    { build: (raw) => wrap(`settings:\n  list:\n    - ${raw}\n`), name: "item" },
    { build: (raw) => wrap(`overrides:\n  k: {a: ${raw}}\n`), name: "flow value" },
    { build: (raw) => wrap(`overrides:\n  k: [${raw}]\n`), name: "flow item" },
    { build: (raw) => wrap(`overrides:\n  k: {${raw}: v}\n`), name: "flow key" },
];

/** The positions every scalar is tried in; the flow ones are only for the spellings of versions and ranges. */
const COMMON_POSITIONS = 3;

const scalarMatrix = (): PruneCase[] => {
    const raws = [...new Set([...WORDS, ...NUMBERS, ...SPECS, ...CHARACTERS, ...randomScalars(generator(20_241_224), 60)])];
    const flowed = new Set([...WORDS, ...NUMBERS, ...SPECS.slice(0, 40)]);
    const cases: PruneCase[] = [];

    for (const raw of raws) {
        for (const position of POSITIONS.filter((_position, index) => index <= COMMON_POSITIONS || flowed.has(raw))) {
            cases.push({ name: `scalar ${JSON.stringify(raw)} as ${position.name}`, roots: [], text: position.build(raw) });
        }

        // The string in single quotes, as a key and a value and an item: the writer on every string.
        cases.push({
            name: `string ${JSON.stringify(raw)} in quotes`,
            roots: [],
            text: wrap(`overrides:\n  ${quote(raw)}: ${quote(raw)}\n  list:\n    - ${quote(raw)}\n`),
        });
    }

    return cases;
};

const INTERESTING = ["'", '"', ": ", " #", "&a ", "*a", "!!str ", "|", "- ", "[", "{", "}", "]", ",", "\t", "---", "\r", "\u00e9", "? ", "~", "null", "1", "0x1", ".5", "''", ":", "#", "\\"];

export const mutate = (text: string, random: Random, rounds = 1 + random.below(3)): string => {
    let lines = text.split("\n");

    for (let round = 0; round < rounds; round += 1) {
        if (lines.length === 0) {
            lines = [""];
        }

        const at = random.below(lines.length);
        const line = lines[at] as string;
        const column = random.below(line.length + 1);

        switch (random.below(12)) {
            case 0: {
                lines[at] = line.slice(0, column) + line.slice(column + 1);

                break;
            }
            case 1: {
                lines[at] = line.slice(0, column) + random.pick(INTERESTING) + line.slice(column);

                break;
            }
            case 2: {
                lines[at] = line.slice(0, column) + random.pick(ALPHABET) + line.slice(column + 1);

                break;
            }
            case 3: {
                lines.splice(at, 1);

                break;
            }
            case 4: {
                lines.splice(at, 0, line);

                break;
            }
            case 5: {
                if (at + 1 < lines.length) {
                    lines[at] = lines[at + 1] as string;
                    lines[at + 1] = line;
                }

                break;
            }
            case 6: {
                lines[at] = `${" ".repeat(1 + random.below(2))}${line}`;

                break;
            }
            case 7: {
                lines[at] = line.replace(/^ {1,2}/, "");

                break;
            }
            case 8: {
                lines[at] = line + random.pick(INTERESTING);

                break;
            }
            case 9: {
                lines = lines.slice(0, at + 1);

                break;
            }
            case 10: {
                lines[at] = line.replaceAll(/'/g, random.pick(["", '"', "''"]));

                break;
            }
            default: {
                lines[at] = line.replace(/: /, random.pick([":", ":  ", " : ", ": : "]));
            }
        }
    }

    return lines.join("\n");
};

export const MUTANT_ROOTS = ["packages/a", "packages/p", "apps/web", "packages/app", "packages/lib"];

export const MUTANT_BASES = [V9_SINGLE, V9_PEERS, V9_LONG.replaceAll(LONG_KEY, "next@14.2.3(a@1)").replace(/\(a@1\.0\.0\)/g, ""), V6, V5, V9_MINI, chain(4)];

const mutants = (): PruneCase[] => {
    const random = generator(20_261_224);
    const cases: PruneCase[] = [];
    const seen = new Set<string>();

    for (const [baseIndex, base] of MUTANT_BASES.entries()) {
        for (let index = 0; index < 60; index += 1) {
            const text = mutate(base, random);

            if (text === base || seen.has(text)) {
                continue;
            }

            seen.add(text);
            cases.push({ name: `mutant ${baseIndex}.${index}`, roots: MUTANT_ROOTS, text });
        }
    }

    return cases;
};


const splitKey = (key: string): [string, string] => [key.slice(0, key.indexOf("@")), key.slice(key.indexOf("@") + 1)];

/** Random dependency graphs with cycles, peer permutations, dangling edges and the two layouts of the lockfile. */
const graphs = (): PruneCase[] => {
    const random = generator(20_271_224);
    const cases: PruneCase[] = [];

    for (let index = 0; index < 40; index += 1) {
        const modern = random.below(3) > 0;
        const count = 3 + random.below(9);
        const keys: string[] = [];

        for (let at = 0; at < count; at += 1) {
            keys.push(`n${at}@1.0.${at}`);

            if (random.below(3) === 0) {
                keys.push(`n${at}@1.0.${at}(n${random.below(count)}@1.0.${random.below(count)})`);
            }
        }

        const reference = (): string => {
            const key = random.pick(keys);

            // A dependency that no package has, and one that points at the wrong version.
            return random.below(12) === 0 ? "n99@9.9.9" : key;
        };
        const edges = (indent: string): string => {
            let text = "";

            for (const section of ["dependencies", "optionalDependencies"]) {
                if (random.below(3) === 0) {
                    continue;
                }

                text += `${indent}${section}:\n`;

                const used = new Set<string>();

                for (let edge = 0, edgeCount = 1 + random.below(3); edge < edgeCount; edge += 1) {
                    const key = reference();
                    const [name, version] = splitKey(key);

                    if (!used.has(name)) {
                        used.add(name);
                        text += `${indent}  ${name}: ${version}\n`;
                    }
                }
            }

            return text;
        };
        const importer = (path: string): string => {
            let text = `  ${path}:\n`;

            for (const section of ["dependencies", "devDependencies", "optionalDependencies"]) {
                if (random.below(3) === 0) {
                    continue;
                }

                text += `    ${section}:\n`;

                const used = new Set<string>();

                for (let edge = 0, edgeCount = 1 + random.below(3); edge < edgeCount; edge += 1) {
                    const [name, version] = splitKey(reference());

                    if (used.has(name)) {
                        continue;
                    }

                    used.add(name);

                    text += random.below(5) === 0 ? `      ${name}:\n        specifier: workspace:*\n        version: link:../${name}\n` : `      ${name}:\n        specifier: ^1.0.0\n        version: ${version}\n`;
                }
            }

            return `${text}\n`;
        };
        const paths = [".", "packages/a", "packages/p", "apps/web", "packages/other"];
        const importers = paths.map((path) => (random.below(6) === 0 ? `  ${path}: {}\n\n` : importer(path))).join("");
        const packages = keys
            .filter((key) => !key.includes("("))
            .map((key) => `  ${modern ? "" : "/"}${key}:\n    resolution: {integrity: sha512-${key.replaceAll(/\W/g, "")}}\n${modern ? "" : edges("    ")}`)
            .join("\n");
        const snapshots = keys
            .map((key) => {
                const body = random.below(4) === 0 ? "" : edges("    ");

                return body === "" ? `  ${key}: {}\n` : `  ${key}:\n${body}`;
            })
            .join("\n");
        const text = modern
            ? `lockfileVersion: '9.0'\n\nimporters:\n\n${importers}packages:\n\n${packages}\nsnapshots:\n\n${snapshots}`
            : `lockfileVersion: '6.0'\n\nimporters:\n\n${importers}packages:\n\n${packages}`;
        const roots = paths.slice(1).filter(() => random.below(2) === 0);

        cases.push({ name: `graph ${index}`, roots, text });
    }

    return cases;
};

/** The lockfiles of the whole-run golden (`__tests__/native/docker-scaffold-prune-golden.test.ts`). */
export const LOCKFILES = { long: V9_LONG, peers: V9_PEERS, single: V9_SINGLE, v5: V5, v6: V6, workspace: V9_WORKSPACE };

export const CASES: PruneCase[] = [...HAND, ...REAL, ...scalarMatrix(), ...mutants(), ...graphs()];
