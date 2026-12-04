// Gives the root package.json of the `check` fixture 20 dependencies the stand-in registry (stub-registry.mjs) knows,
// each a range one major release behind the registry's latest.
//
//   node add-bench-deps.mjs <fixture dir>
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const file = join(process.argv[2], "package.json");
const manifest = JSON.parse(readFileSync(file, "utf8"));

manifest.dependencies = Object.fromEntries(Array.from({ length: 20 }, (_, index) => [`bench-dep-${String(index + 1).padStart(3, "0")}`, "^1.0.0"]));

writeFileSync(file, `${JSON.stringify(manifest, undefined, 2)}\n`);
