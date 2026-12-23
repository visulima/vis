//! The files of the three built-in templates `vis create` writes without the network: `vis:library`
//! (`src/commands/create/templates/builtin.ts`), `vis:monorepo` (`monorepo.ts`) and `vis:generator` (`generator.ts`), and the
//! `.ai/instructions` file the handler adds (`scaffold-files.ts`).
//!
//! Each constant is the text the Node template writes, with `@NAME@` where it puts the project name. The name is a plain
//! lowercase word (see [`super::plain_name`]), so no escaping is needed in a JSON or TypeScript string. Every text is
//! compared byte for byte with the Node CLI's by `__tests__/native/create-parity.test.ts`.

/// What a template does, in the order Node does it.
pub(super) struct Template {
    /// The line printed before the files (`Scaffolding library package...`).
    pub(super) banner: &'static str,
    /// Directories below the target, in the order they are created.
    pub(super) directories: &'static [&'static str],
    /// Files below the target, in the order they are written.
    pub(super) files: &'static [File],
    /// Files written without a line of their own in the output (the `.gitkeep` of an empty directory).
    pub(super) quiet_files: &'static [&'static str],
}

pub(super) struct File {
    pub(super) path: &'static str,
    /// The line printed after it is written, without the `Created ` Node puts in front.
    pub(super) shown: &'static str,
    pub(super) contents: &'static str,
    /// Whether the file is made executable (`chmodSync(path, 0o755)`).
    pub(super) executable: bool,
}

const fn file(path: &'static str, contents: &'static str) -> File {
    File { path, shown: path, contents, executable: false }
}

pub(super) const LIBRARY: Template = Template {
    banner: "Scaffolding library package...",
    directories: &["src", "__tests__"],
    files: &[
        file("package.json", LIBRARY_PACKAGE_JSON),
        file("tsconfig.json", LIBRARY_TSCONFIG),
        file("src/index.ts", LIBRARY_SRC_INDEX),
        file("__tests__/index.test.ts", LIBRARY_TEST_INDEX),
        file(".gitignore", "node_modules/\ndist/\n.env\n.DS_Store\n"),
    ],
    quiet_files: &[],
};

pub(super) const GENERATOR: Template = Template {
    banner: "Scaffolding code generator...",
    directories: &["bin", "src"],
    files: &[
        file("package.json", GENERATOR_PACKAGE_JSON),
        File {
            path: "bin/index.js",
            shown: "bin/index.js (executable)",
            contents: GENERATOR_BIN_INDEX,
            executable: true,
        },
        file("tsconfig.json", GENERATOR_TSCONFIG),
        file("src/index.ts", GENERATOR_SRC_INDEX),
    ],
    quiet_files: &[],
};

pub(super) const MONOREPO: Template = Template {
    banner: "Scaffolding monorepo workspace...",
    directories: &["apps", "packages"],
    files: &[
        file("package.json", MONOREPO_PACKAGE_JSON),
        file("pnpm-workspace.yaml", "packages:\n  - \"apps/*\"\n  - \"packages/*\"\n"),
        file(".gitignore", MONOREPO_GITIGNORE),
        file(".editorconfig", MONOREPO_EDITORCONFIG),
        file("README.md", MONOREPO_README),
    ],
    quiet_files: &["apps/.gitkeep", "packages/.gitkeep"],
};

/// `scaffoldedInstructions("pnpm")`: the `.ai/instructions` of a new project (the package manager is pnpm in every
/// context this module answers).
pub(super) const AGENT_INSTRUCTIONS: &str = r##"# Project Instructions

This project was scaffolded with vis create.

## Development

- Package manager: pnpm
- Build: `pnpm run build`
- Test: `pnpm run test`
- Lint: `pnpm run lint`

## Conventions

- Use TypeScript strict mode
- ESM modules (`"type": "module"`)
- Follow Angular-style conventional commits
"##;

const LIBRARY_PACKAGE_JSON: &str = r##"{
    "devDependencies": {
        "typescript": "^5.0.0",
        "vitest": "^3.0.0"
    },
    "exports": {
        ".": {
            "default": "./dist/index.js",
            "types": "./dist/index.d.ts"
        }
    },
    "files": [
        "dist"
    ],
    "main": "./dist/index.js",
    "name": "@NAME@",
    "scripts": {
        "build": "tsc",
        "dev": "tsc --watch",
        "test": "vitest run",
        "test:watch": "vitest"
    },
    "type": "module",
    "types": "./dist/index.d.ts",
    "version": "0.0.1"
}
"##;

const LIBRARY_TSCONFIG: &str = r##"{
    "compilerOptions": {
        "declaration": true,
        "declarationMap": true,
        "esModuleInterop": true,
        "module": "Node16",
        "moduleResolution": "Node16",
        "outDir": "./dist",
        "rootDir": "./src",
        "skipLibCheck": true,
        "sourceMap": true,
        "strict": true,
        "target": "ES2022"
    },
    "include": [
        "src/**/*"
    ]
}
"##;

const LIBRARY_SRC_INDEX: &str = r##"/**
 * @NAME@ — library entry point.
 */

export const greet = (name: string): string => `Hello from @NAME@, ${name}!`;
"##;

const LIBRARY_TEST_INDEX: &str = r##"import { describe, expect, it } from "vitest";

import { greet } from "../src/index";

describe("@NAME@", () => {
    it("should greet", () => {
        expect(greet("world")).toBe("Hello from @NAME@, world!");
    });
});
"##;

const GENERATOR_PACKAGE_JSON: &str = r##"{
    "bin": {
        "@NAME@": "./bin/index.js"
    },
    "description": "Code generator: @NAME@",
    "devDependencies": {
        "typescript": "^5.0.0"
    },
    "name": "@NAME@",
    "private": true,
    "scripts": {
        "build": "tsc",
        "dev": "tsc --watch"
    },
    "type": "module",
    "version": "0.0.1"
}
"##;

const GENERATOR_BIN_INDEX: &str = r##"#!/usr/bin/env node

/**
 * @NAME@ — code generator
 *
 * Usage: npx @NAME@ [options]
 */

console.log("Hello from @NAME@!");
"##;

const GENERATOR_TSCONFIG: &str = r##"{
    "compilerOptions": {
        "declaration": true,
        "esModuleInterop": true,
        "module": "Node16",
        "moduleResolution": "Node16",
        "outDir": "./dist",
        "rootDir": "./src",
        "skipLibCheck": true,
        "strict": true,
        "target": "ES2022"
    },
    "include": [
        "src/**/*",
        "bin/**/*"
    ]
}
"##;

const GENERATOR_SRC_INDEX: &str = r##"/**
 * Generator core logic — export functions used by the CLI entry point.
 */

export const generate = (): void => {
    // TODO: Implement your generator logic here
};
"##;

const MONOREPO_PACKAGE_JSON: &str = r##"{
    "devDependencies": {
        "@visulima/vis": "latest"
    },
    "name": "@NAME@",
    "packageManager": "pnpm@latest",
    "private": true,
    "scripts": {
        "build": "vis run build",
        "dev": "vis run dev",
        "lint": "vis run lint",
        "test": "vis run test"
    },
    "type": "module",
    "version": "0.0.0"
}
"##;

const MONOREPO_GITIGNORE: &str = r##"# Dependencies
node_modules/

# Build output
dist/
.output/

# Environment
.env
.env.local
.env.*.local

# IDE
.vscode/*
!.vscode/settings.json
!.vscode/extensions.json
.idea/

# OS
.DS_Store
Thumbs.db

# Logs
*.log
npm-debug.log*
pnpm-debug.log*

# Cache
.turbo/
.cache/
"##;

const MONOREPO_EDITORCONFIG: &str = r##"root = true

[*]
indent_style = space
indent_size = 4
end_of_line = lf
charset = utf-8
trim_trailing_whitespace = true
insert_final_newline = true

[*.{yml,yaml}]
indent_size = 2

[*.md]
trim_trailing_whitespace = false
"##;

const MONOREPO_README: &str = r##"# @NAME@

A monorepo powered by [vis](https://visulima.com/packages/vis).

## Getting Started

```bash
# Install dependencies
pnpm install

# Run all apps in development mode
pnpm dev

# Build all packages
pnpm build

# Run tests
pnpm test
```

## Structure

```
├── apps/          # Applications
├── packages/      # Shared packages & libraries
├── pnpm-workspace.yaml
└── package.json
```
"##;
