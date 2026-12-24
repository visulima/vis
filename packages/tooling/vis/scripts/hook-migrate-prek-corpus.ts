/**
 * The inputs of the golden corpus of the prek branch of `vis hook migrate` (`native/cli/tests/fixtures/hook-migrate-prek-corpus.json`).
 *
 * Each case is a prek config (`.pre-commit-config.yaml` / `prek.toml`) with the state around it, and an expectation of
 * whether the native binary answers the shape (`native`) or hands it to Node. `__tests__/native/hook-migrate-prek-corpus.test.ts`
 * runs every case through the built Node CLI and records what it printed, its exit status, the files it wrote (paths, modes,
 * bytes) and what Node's own parser (`@visulima/yaml`, `smol-toml`) made of the text; the native parser and the native
 * answer are replayed against that record (`native/cli/src/hook/prek/corpus.rs`,
 * `__tests__/native/hook-migrate-prek-parity.test.ts`).
 */

export interface PrekCase {
    /** Command-line arguments after `hook migrate`. */
    args?: string[];
    /** Other files of the workspace, by relative path. */
    extra?: Record<string, string>;
    /** The name of the config file (default `.pre-commit-config.yaml`). */
    file?: string;
    /** Whether the native binary answers this case (otherwise it hands it to Node before any effect). */
    native: boolean;
    name: string;
    /** Files of the workspace that are not written (`package.json`). */
    drop?: string[];
    /** Extra environment variables of the run. */
    env?: Record<string, string>;
    /** The workspace is not a git repository. */
    notRepository?: boolean;
    /** The config file is not written: `extra` makes the path (a directory there). */
    omit?: boolean;
    /** `core.hooksPath` to set before the run. */
    hooksPath?: string;
    /** What `prek` on `PATH` does (default: there is none). */
    prek?: "absent" | "present" | "uninstall-fails" | "version-fails";
    /** The text, repeated: `head + unit * times + tail` (a file too large to keep in the corpus). */
    repeat?: { head: string; tail: string; times: number; unit: string };
    /** The content as text, or as bytes (a file that is not valid UTF-8). */
    text?: string;
    bytes?: number[];
    /** Whether Node's parser is recorded for the text (default: yes; no for a case that is about the files around). */
    parse?: boolean;
    /** Only Node's parser is recorded, not the command (a generated text, which tests the readers and nothing else). */
    parseOnly?: boolean;
}

export const DEFAULT_FILE = ".pre-commit-config.yaml";

/** The bytes a case puts in its config file. */
export const contentOf = (item: PrekCase): Buffer => {
    if (item.bytes) {
        return Buffer.from(item.bytes);
    }

    if (item.repeat) {
        return Buffer.from(item.repeat.head + item.repeat.unit.repeat(item.repeat.times) + item.repeat.tail, "utf8");
    }

    return Buffer.from(item.text ?? "", "utf8");
};

/** What a parser returned, in a form JSON keeps and the Rust side rebuilds: maps as `{ $map }`, a number as `{ $num }` (its value is not compared). */
export const serialise = (value: unknown, depth = 0): unknown => {
    if (depth > 40) {
        // Deeper than JSON readers with a recursion limit take; the native readers hand such a document to Node.
        return { $other: "nested too deeply" };
    }

    if (value === null) {
        return null;
    }

    if (value === undefined) {
        return { $undefined: true };
    }

    switch (typeof value) {
        case "boolean": {
            return value;
        }
        case "string": {
            // JSON cannot carry a lone surrogate, which a `\ud800` escape makes.
            return value.isWellFormed() ? value : { $other: "string with a lone surrogate" };
        }
        case "bigint":
        case "number": {
            return { $num: String(value) };
        }
        case "object": {
            if (Array.isArray(value)) {
                return value.map((item) => serialise(item, depth + 1));
            }

            const prototype = Object.getPrototypeOf(value);

            if (prototype === Object.prototype || prototype === null) {
                const map: Record<string, unknown> = {};

                for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
                    // `__proto__` as a key is an own property here, and an assignment would set the prototype instead.
                    Object.defineProperty(map, key, { configurable: true, enumerable: true, value: serialise(item, depth + 1), writable: true });
                }

                return { $map: map };
            }

            return { $other: (value as object).constructor.name };
        }
        default: {
            return { $other: typeof value };
        }
    }
};

const y = (text: string): string => text.replace(/^\n/, "");

const LOCAL = "repos:\n  - repo: local\n    hooks:\n      - id: h\n        name: H\n        language: system\n";

/** One local hook whose `entry` is the scalar `scalar`, as written. */
const withEntry = (scalar: string): string => `${LOCAL}        entry: ${scalar}\n`;

/** One local hook with `field: scalar` and the defaults of `id`, `name`, `entry` and `language` the field does not replace. */
const withField = (field: string, scalar: string): string => {
    const base: [string, string][] = [["id", "h"], ["name", "H"], ["entry", "run"], ["language", "system"]];
    const fields = [...base.filter(([name]) => name !== field), [field, scalar]];

    return `repos:\n  - repo: local\n    hooks:\n${fields.map(([name, value], index) => `      ${index === 0 ? "- " : "  "}${name}: ${value}\n`).join("")}`;
};

const SCALARS: [string, string][] = [
    ["plain", "pnpm lint"],
    ["plain-colon-inside", "a:b"],
    ["plain-hash-inside", "a#b"],
    ["plain-trailing-comment", "pnpm lint # why"],
    ["plain-leading-dash", "-x"],
    ["plain-dash-space", "- x"],
    ["plain-star-start", "*.ts"],
    ["plain-at-start", "@scope/x"],
    ["plain-backtick-start", "`x`"],
    ["plain-percent-start", "%x"],
    ["plain-bang-start", "!tagged x"],
    ["plain-amp-start", "&anchor x"],
    ["plain-question-start", "?x"],
    ["plain-question-space", "? x"],
    ["plain-colon-space", "a: b"],
    ["plain-bracket-start", "[a, b]"],
    ["plain-brace-start", "{a: b}"],
    ["plain-pipe", "|"],
    ["plain-fold", ">"],
    ["plain-tilde", "~"],
    ["null-word", "null"],
    ["null-capital", "Null"],
    ["empty", ""],
    ["true", "true"],
    ["true-capital", "True"],
    ["true-upper", "TRUE"],
    ["false", "false"],
    ["yes", "yes"],
    ["no", "no"],
    ["on", "on"],
    ["off", "off"],
    ["int", "123"],
    ["int-signed", "-12"],
    ["int-plus", "+12"],
    ["int-leading-zero", "012"],
    ["int-octal", "0o17"],
    ["int-hex", "0x1F"],
    ["int-binary", "0b101"],
    ["int-underscore", "1_000"],
    ["float", "1.5"],
    ["float-trailing-dot", "1."],
    ["float-leading-dot", ".5"],
    ["float-exp", "1e3"],
    ["float-exp-signed", "-1.5E+3"],
    ["inf", ".inf"],
    ["inf-negative", "-.inf"],
    ["nan", ".NaN"],
    ["version-like", "1.2.3"],
    ["version-v", "v1.2.3"],
    ["inf-plus", "+.inf"],
    ["inf-capital", ".Inf"],
    ["inf-upper", ".INF"],
    ["nan-lower", ".nan"],
    ["nan-upper", ".NAN"],
    ["nan-signed", "-.nan"],
    ["hex-prefix-only", "0x"],
    ["hex-upper-x", "0X1F"],
    ["hex-signed", "-0x1F"],
    ["octal-upper-o", "0O17"],
    ["octal-bad-digit", "0o8"],
    ["exp-without-digits", "1e"],
    ["exp-without-mantissa", "e3"],
    ["lone-minus", "-"],
    ["lone-plus", "+"],
    ["lone-dot", "."],
    ["float-negative-leading-dot", "-.5"],
    ["float-two-dots", "1.5."],
    ["float-signed-exp", "1e-3"],
    ["float-dot-exp", "1.e3"],
    ["null-mixed-case", "nULL"],
    ["bool-mixed-case", "tRue"],
    ["dash-dash", "--fix"],
    ["double-dash-value", "--max-warnings=0"],
    ["question-mark-word", "?"],
    ["path", "./scripts/check.sh --flag"],
    ["env-var", "$HOME/bin/run"],
    ["caret-regex", "^src/.*\\.ts$"],
    ["url", "https://example.com/a:b?c=d#e"],
    ["windows-path", "C:\\tools\\run.exe"],
    ["date", "2024-01-31"],
    ["timestamp", "2024-01-31T10:00:00Z"],
    ["sexagesimal", "1:30"],
    ["double-quoted", '"pnpm lint"'],
    ["double-quoted-escapes", String.raw`"a\tb\n\"c\" \\ \/ \u00e9 \x41"`],
    ["double-quoted-bad-escape", String.raw`"a\qb"`],
    ["double-quoted-empty", '""'],
    ["double-quoted-number", '"123"'],
    ["double-quoted-hash", '"a # b"'],
    ["double-quoted-unterminated", '"abc'],
    ["double-quoted-trailing-text", '"abc" def'],
    ["double-quoted-multiline", '"abc\n          def"'],
    ["single-quoted", "'pnpm lint'"],
    ["single-quoted-escape", "'it''s'"],
    ["single-quoted-backslash", String.raw`'a\nb'`],
    ["single-quoted-empty", "''"],
    ["single-quoted-unterminated", "'abc"],
    ["single-quoted-multiline", "'abc\n          def'"],
    ["unicode", "pnpm läuft ✓"],
    ["emoji", "run 🚀"],
    ["plain-multiline", "first\n          second"],
    ["block-literal", "|\n          echo one\n          echo two"],
    ["block-literal-strip", "|-\n          echo one"],
    ["block-folded", ">\n          echo one\n          echo two"],
    ["alias-unknown", "*missing"],
    ["tag-str", "!!str 123"],
    ["tag-custom", "!custom x"],
    ["flow-seq", "[a, b]"],
    ["flow-map", "{a: 1}"],
    ["flow-unterminated", "[a, b"],
    ["tab-after-colon", "\tx"],
    ["trailing-spaces", "x   "],
    ["plain-colon-end", "x:"],
    ["plain-dash-dash-dash", "---"],
    ["plain-dots", "..."],
];

const SCALAR_CASES: PrekCase[] = SCALARS.map(([name, scalar]) => {
    return { name: `entry-scalar-${name}`, native: true, text: withEntry(scalar) };
});

const FIELD_CASES: PrekCase[] = [
    ["files-int", "files", "123"],
    ["files-null", "files", "~"],
    ["files-empty", "files", ""],
    ["files-bool", "files", "true"],
    ["files-seq", "files", "[a]"],
    ["files-quoted", "files", String.raw`'\.ts$'`],
    ["files-double-quoted", "files", String.raw`"\\.ts$"`],
    ["exclude-plain", "exclude", String.raw`^dist/`],
    ["pass-filenames-false", "pass_filenames", "false"],
    ["pass-filenames-true", "pass_filenames", "true"],
    ["pass-filenames-no", "pass_filenames", "no"],
    ["pass-filenames-string", "pass_filenames", '"false"'],
    ["pass-filenames-null", "pass_filenames", "~"],
    ["always-run-true", "always_run", "true"],
    ["always-run-yes", "always_run", "yes"],
    ["always-run-zero", "always_run", "0"],
    ["verbose-true", "verbose", "true"],
    ["verbose-string", "verbose", '"yes"'],
    ["args-flow", "args", "[--fix, --max-warnings=0]"],
    ["args-flow-quoted", "args", `["--fix", '--cache']`],
    ["args-empty", "args", "[]"],
    ["args-null", "args", "~"],
    ["args-string", "args", "--fix"],
    ["args-numbers", "args", "[1, 2]"],
    ["args-mixed", "args", "[a, 1, true, ~]"],
    ["args-nested", "args", "[[a], b]"],
    ["types-flow", "types", "[python, text]"],
    ["types-unknown", "types", "[nonsense]"],
    ["types-vis-overlay", "types", "[vis-config]"],
    ["types-or", "types_or", "[ts, tsx]"],
    ["exclude-types", "exclude_types", "[markdown]"],
    ["types-null", "types", "~"],
    ["types-string", "types", "python"],
    ["stages-flow", "stages", "[pre-commit, pre-push]"],
    ["stages-legacy", "stages", "[commit, push, merge-commit]"],
    ["stages-manual", "stages", "[manual]"],
    ["stages-unsupported", "stages", "[bogus]"],
    ["stages-empty", "stages", "[]"],
    ["stages-string", "stages", "pre-commit"],
    ["stages-null", "stages", "~"],
    ["stages-git-args", "stages", "[commit-msg, post-checkout]"],
    ["name-null", "name", "~"],
    ["name-int", "name", "5"],
    ["id-int", "id", "5"],
    ["language-int", "language", "5"],
    ["language-python", "language", "python"],
    ["language-fail", "language", "fail"],
    ["language-script", "language", "script"],
    ["language-null", "language", "~"],
    ["deps-flow", "additional_dependencies", "[eslint@9.0.0, '@scope/pkg@^1', typescript]"],
    ["deps-pip", "additional_dependencies", "[black==24.1.0, 'flake8>=6']"],
    ["deps-scoped-no-version", "additional_dependencies", "['@scope/pkg']"],
    ["deps-empty-version", "additional_dependencies", "['pkg@']"],
    ["deps-int", "additional_dependencies", "[1]"],
    ["deps-string", "additional_dependencies", "eslint"],
    ["unknown-key", "mystery", "1"],
    ["rev-field", "rev", "v1"],
].map(([name, field, scalar]) => {
    return { name: `field-${name}`, native: true, text: withField(field as string, scalar as string) };
});

const yaml = (name: string, text: string, native = true, more: Partial<PrekCase> = {}): PrekCase => {
    return { name, native, text, ...more };
};

const toml = (name: string, text: string, native = true, more: Partial<PrekCase> = {}): PrekCase => {
    return { file: "prek.toml", name, native, text, ...more };
};

const FULL = y(`
repos:
  - repo: local
    hooks:
      - id: eslint
        name: ESLint
        entry: pnpm eslint --fix
        language: system
        files: \\.(ts|tsx)$
        exclude: ^dist/
        types: [ts]
        stages: [pre-commit]
        pass_filenames: true
        args: [--max-warnings=0]
        additional_dependencies: [eslint@9.0.0, black==24.1.0]
      - id: typecheck
        name: Types
        entry: pnpm tsc --noEmit
        language: system
        pass_filenames: false
        always_run: true
        verbose: true
  - repo: https://github.com/pre-commit/pre-commit-hooks
    rev: v4.6.0
    hooks:
      - id: trailing-whitespace
      - id: end-of-file-fixer
        exclude: ^snapshots/
      - id: check-yaml
  - repo: https://github.com/psf/black
    rev: 24.1.0
    hooks:
      - id: black
`);

export const CASES: PrekCase[] = [
    // The shapes a real config has.
    yaml("local-system-hook", y(`
repos:
  - repo: local
    hooks:
      - id: lint
        name: Lint
        entry: pnpm lint
        language: system
`)),
    yaml("full-config", FULL),
    yaml("local-hook-without-language", y(`
repos:
  - repo: local
    hooks:
      - id: lint
        entry: pnpm lint
`)),
    yaml("local-hook-without-entry", y(`
repos:
  - repo: local
    hooks:
      - id: lint
        language: system
`)),
    yaml("local-hook-language-fail", y(`
repos:
  - repo: local
    hooks:
      - id: no-commit
        name: Do not commit
        entry: Please do not commit to main
        language: fail
        files: ^main\\.ts$
`)),
    yaml("local-hook-language-fail-without-entry", y(`
repos:
  - repo: local
    hooks:
      - id: no-commit
        name: Do not commit
        language: fail
`)),
    yaml("local-hook-language-fail-without-name-and-entry", y(`
repos:
  - repo: local
    hooks:
      - id: no-commit
        language: fail
`)),
    yaml("local-hook-script", y(`
repos:
  - repo: local
    hooks:
      - id: script
        entry: ./scripts/check.sh
        language: script
`)),
    yaml("local-hook-python", y(`
repos:
  - repo: local
    hooks:
      - id: py
        entry: python check.py
        language: python
`)),
    yaml("local-hook-without-id", y(`
repos:
  - repo: local
    hooks:
      - entry: pnpm lint
        language: system
`)),
    yaml("remote-builtins-only", y(`
repos:
  - repo: https://github.com/pre-commit/pre-commit-hooks
    rev: v4.6.0
    hooks:
      - id: check-json
      - id: check-merge-conflict
      - id: end-of-file-fixer
      - id: mixed-line-ending
        args: [--fix=lf]
      - id: trailing-whitespace
`)),
    yaml("remote-builtin-ssh-url", y(`
repos:
  - repo: git@github.com:pre-commit/pre-commit-hooks.git
    rev: v4.6.0
    hooks:
      - id: check-json
`)),
    yaml("remote-builtin-upper-case-url", y(`
repos:
  - repo: https://GitHub.com/Pre-Commit/pre-commit-hooks
    rev: v4.6.0
    hooks:
      - id: check-json
`)),
    yaml("remote-builtin-trailing-slash-and-git", y(`
repos:
  - repo: https://github.com/pre-commit/pre-commit-hooks.git/
    rev: v4.6.0
    hooks:
      - id: check-json
`)),
    yaml("remote-skipped-only", y(`
repos:
  - repo: https://github.com/psf/black
    rev: 24.1.0
    hooks:
      - id: black
`)),
    yaml("remote-skipped-without-rev", y(`
repos:
  - repo: https://github.com/psf/black
    hooks:
      - id: black
`)),
    yaml("remote-skipped-numeric-rev", y(`
repos:
  - repo: https://github.com/psf/black
    rev: 24
    hooks:
      - id: black
`)),
    yaml("remote-without-repo-key", y(`
repos:
  - hooks:
      - id: black
`)),
    yaml("remote-repo-meta", y(`
repos:
  - repo: meta
    hooks:
      - id: check-hooks-apply
`)),
    yaml("repo-without-hooks", y(`
repos:
  - repo: local
`)),
    yaml("repos-empty-list", "repos: []\n"),
    yaml("repos-null", "repos:\n"),
    yaml("repos-string", "repos: local\n"),
    yaml("repos-map", "repos:\n  repo: local\n"),
    yaml("repos-list-of-strings", "repos:\n  - local\n"),
    yaml("hooks-not-a-list", "repos:\n  - repo: local\n    hooks: lint\n"),
    yaml("hooks-list-of-strings", "repos:\n  - repo: local\n    hooks:\n      - lint\n"),
    yaml("hooks-list-with-null", "repos:\n  - repo: local\n    hooks:\n      -\n"),
    yaml("no-repos-key", "fail_fast: true\n"),
    yaml("only-unknown-keys", "foo: bar\nbaz:\n  - 1\n"),

    // Top-level keys.
    yaml("fail-fast-true", `fail_fast: true\n${LOCAL}        entry: run\n`),
    yaml("fail-fast-false", `fail_fast: false\n${LOCAL}        entry: run\n`),
    yaml("fail-fast-yes", `fail_fast: yes\n${LOCAL}        entry: run\n`),
    yaml("fail-fast-string", `fail_fast: "true"\n${LOCAL}        entry: run\n`),
    yaml("fail-fast-after-repos", `${LOCAL}        entry: run\nfail_fast: true\n`),
    yaml("top-level-files", `files: ^src/\n${LOCAL}        entry: run\n`),
    yaml("top-level-exclude", `exclude: ^dist/\n${LOCAL}        entry: run\n`),
    yaml("top-level-files-and-exclude", `files: ^src/\nexclude: ^dist/\n${LOCAL}        entry: run\n`),
    yaml("top-level-files-empty", `files: ''\n${LOCAL}        entry: run\n`),
    yaml("top-level-files-int", `files: 5\n${LOCAL}        entry: run\n`),
    yaml("default-stages", `default_stages: [pre-push]\n${LOCAL}        entry: run\n`),
    yaml("default-stages-legacy", `default_stages: [push, commit]\n${LOCAL}        entry: run\n`),
    yaml("default-stages-empty", `default_stages: []\n${LOCAL}        entry: run\n`),
    yaml("default-stages-string", `default_stages: pre-push\n${LOCAL}        entry: run\n`),
    yaml("default-stages-overridden", `default_stages: [pre-push]\n${LOCAL}        entry: run\n        stages: [pre-commit]\n`),
    yaml("default-language-version", `default_language_version:\n  python: python3.11\n${LOCAL}        entry: run\n`),
    yaml("minimum-version-quoted", `minimum_pre_commit_version: '3.2.0'\n${LOCAL}        entry: run\n`),
    yaml("minimum-version-number", `minimum_pre_commit_version: 3.2\n${LOCAL}        entry: run\n`),
    yaml("ci-block", `ci:\n  autofix_prs: false\n  skip: [lint]\n${LOCAL}        entry: run\n`),

    // Stage handling.
    yaml("stages-several-hooks-one-stage", y(`
repos:
  - repo: local
    hooks:
      - id: a
        entry: a
        language: system
      - id: b
        entry: b
        language: system
        stages: [pre-push]
      - id: c
        entry: c
        language: system
        stages: [commit-msg]
        files: \\.md$
        types: [markdown]
        pass_filenames: true
        always_run: false
`)),
    yaml("stage-duplicates", `${LOCAL}        entry: run\n        stages: [commit, pre-commit]\n`),
    yaml("stage-all-supported", `${LOCAL}        entry: run\n        stages: [commit-msg, post-checkout, post-commit, post-merge, post-rewrite, pre-commit, pre-merge-commit, pre-push, pre-rebase, prepare-commit-msg]\n`),
    yaml("stage-manual-and-real", `${LOCAL}        entry: run\n        stages: [manual, pre-commit]\n`),
    yaml("stage-manual-only-no-other-hooks", `${LOCAL}        entry: run\n        stages: [manual]\n`),
    yaml("stage-unsupported-and-real", `${LOCAL}        entry: run\n        stages: [pre-auto-gc, pre-commit]\n`),
    yaml("stage-git-args-drops-filters", `${LOCAL}        entry: run\n        stages: [commit-msg]\n        files: x\n        exclude: y\n        types: [text]\n        types_or: [ts]\n        exclude_types: [binary]\n        pass_filenames: true\n        always_run: false\n        args: [a]\n`),

    // Scalars and fields, one change at a time.
    ...SCALAR_CASES,
    ...FIELD_CASES,

    // Structure.
    yaml("comments-everywhere", y(`
# header
repos: # the repos
  # first
  - repo: local # local
    hooks:
      # a hook
      - id: lint # id
        name: Lint
        entry: pnpm lint
        language: system

      # trailing
`)),
    yaml("document-start-marker", `---\n${LOCAL}        entry: run\n`),
    yaml("document-start-and-end-markers", `---\n${LOCAL}        entry: run\n...\n`),
    yaml("document-start-with-comment", `--- # doc\n${LOCAL}        entry: run\n`),
    yaml("multi-document", `${LOCAL}        entry: run\n---\nrepos: []\n`),
    yaml("multi-document-second-empty", `${LOCAL}        entry: run\n---\n`),
    yaml("yaml-directive", `%YAML 1.2\n---\n${LOCAL}        entry: run\n`),
    yaml("tag-directive", `%TAG !e! tag:example.com,2000:\n---\n${LOCAL}        entry: run\n`),
    yaml("yaml-1-1-directive", `%YAML 1.1\n---\n${LOCAL}        entry: run\n        always_run: yes\n`),
    yaml("indentation-four-spaces", y(`
repos:
    - repo: local
      hooks:
          - id: lint
            entry: pnpm lint
            language: system
`)),
    yaml("sequence-not-indented", y(`
repos:
- repo: local
  hooks:
  - id: lint
    entry: pnpm lint
    language: system
`)),
    yaml("mixed-indentation", y(`
repos:
- repo: local
  hooks:
      - id: lint
        entry: pnpm lint
        language: system
`)),
    yaml("bad-indentation", y(`
repos:
  - repo: local
    hooks:
      - id: lint
       entry: pnpm lint
        language: system
`)),
    yaml("tab-indentation", "repos:\n\t- repo: local\n"),
    yaml("tab-between-tokens", "repos:\n  - repo:\tlocal\n    hooks: []\n"),
    yaml("trailing-whitespace-lines", "repos:   \n  - repo: local   \n    hooks:   \n      - id: h  \n        entry: run  \n        language: system  \n"),
    yaml("blank-lines-between", "repos:\n\n  - repo: local\n\n    hooks:\n\n      - id: h\n\n        entry: run\n\n        language: system\n\n"),
    yaml("no-trailing-newline", `${LOCAL}        entry: run`),
    yaml("crlf", `${LOCAL}        entry: run\n`.replaceAll("\n", "\r\n")),
    yaml("crlf-in-quoted", `${LOCAL}        entry: "a\r\n          b"\n`),
    yaml("cr-only", `${LOCAL}        entry: run\n`.replaceAll("\n", "\r")),
    yaml("bom", `\uFEFF${LOCAL}        entry: run\n`),
    yaml("bom-and-crlf", `\uFEFF${LOCAL}        entry: run\n`.replaceAll("\n", "\r\n")),
    yaml("nul-byte", `${LOCAL}        entry: "a\u0000b"\n`),
    yaml("control-character", `${LOCAL}        entry: a\u0007b\n`),
    yaml("nel-and-line-separator", `${LOCAL}        entry: a\u0085b\u2028c\n`),
    yaml("non-breaking-space-indent", `repos:\n\u00A0 - repo: local\n`),
    yaml("unicode-key", `${LOCAL}        entry: run\n        ключ: значение\n`),
    yaml("unicode-id", `repos:\n  - repo: local\n    hooks:\n      - id: ünï-çödé\n        name: 日本語\n        entry: echo 🚀\n        language: system\n`),
    yaml("lone-surrogate-escape", `${LOCAL}        entry: "\\ud800"\n`),
    yaml("empty-file", ""),
    yaml("only-newline", "\n"),
    yaml("only-whitespace", "  \n \n"),
    yaml("only-comments", "# nothing here\n# at all\n"),
    yaml("only-document-marker", "---\n"),
    yaml("only-null", "null\n"),
    yaml("only-tilde", "~\n"),
    yaml("scalar-root-string", "just text\n"),
    yaml("scalar-root-number", "42\n"),
    yaml("scalar-root-bool", "true\n"),
    yaml("sequence-root", "- a\n- b\n"),
    yaml("sequence-root-of-maps", "- repo: local\n  hooks: []\n"),
    yaml("empty-flow-map-root", "{}\n"),
    yaml("empty-flow-seq-root", "[]\n"),
    yaml("flow-map-root", "{repos: [{repo: local, hooks: [{id: h, entry: run, language: system}]}]}\n"),
    yaml("flow-style-hooks", y(`
repos:
  - repo: local
    hooks: [{id: h, name: H, entry: run, language: system, types: [ts]}]
`)),
    yaml("flow-style-multiline", y(`
repos:
  - repo: local
    hooks: [
      {id: h, entry: run, language: system},
      {id: i, entry: run2, language: system}
    ]
`)),
    yaml("flow-style-trailing-comma", "repos: [{repo: local, hooks: [{id: h, entry: run, language: system},],},]\n"),
    yaml("flow-style-quoted-keys", `repos: [{"repo": "local", 'hooks': [{id: h, entry: run}]}]\n`),
    yaml("flow-style-implicit-null", "repos: [{repo: local, hooks: [{id: h, entry, language: system}]}]\n"),
    yaml("flow-style-comments", "repos: [ # first\n  {repo: local, hooks: []} # second\n]\n"),
    yaml("flow-style-unterminated", "repos: [{repo: local\n"),
    yaml("flow-style-extra-closing", "repos: []]\n"),
    yaml("flow-seq-of-seqs", "repos: [[a]]\n"),
    yaml("anchors-and-aliases", y(`
x-hook: &base
  language: system
  entry: pnpm lint
repos:
  - repo: local
    hooks:
      - id: a
        <<: *base
      - id: b
        language: *lang
`)),
    yaml("anchor-on-scalar-and-alias", y(`
repos:
  - repo: local
    hooks:
      - id: a
        entry: &cmd pnpm lint
        language: system
      - id: b
        entry: *cmd
        language: system
`)),
    yaml("anchor-on-sequence-and-alias", y(`
.types: &t [ts, tsx]
repos:
  - repo: local
    hooks:
      - id: a
        entry: run
        language: system
        types: *t
      - id: b
        entry: run
        language: system
        types_or: *t
`)),
    yaml("anchor-on-map-and-alias", y(`
repos:
  - repo: local
    hooks:
      - &hook
        id: a
        entry: run
        language: system
      - *hook
`)),
    yaml("anchor-without-alias", `${LOCAL}        entry: &unused run\n`),
    yaml("alias-undefined", `${LOCAL}        entry: *nothing\n`),
    yaml("merge-key", y(`
base: &base
  language: system
  entry: run
repos:
  - repo: local
    hooks:
      - id: a
        <<: *base
`)),
    yaml("merge-key-list", y(`
a: &a {language: system}
b: &b {entry: run}
repos:
  - repo: local
    hooks:
      - id: a
        <<: [*a, *b]
`)),
    yaml("merge-key-not-an-alias", `${LOCAL}        entry: run\n        <<: x\n`),
    yaml("billion-laughs", y(`
a: &a [x, x, x, x, x, x, x, x, x]
b: &b [*a, *a, *a, *a, *a, *a, *a, *a, *a]
c: &c [*b, *b, *b, *b, *b, *b, *b, *b, *b]
d: &d [*c, *c, *c, *c, *c, *c, *c, *c, *c]
e: &e [*d, *d, *d, *d, *d, *d, *d, *d, *d]
f: &f [*e, *e, *e, *e, *e, *e, *e, *e, *e]
repos: *f
`)),
    yaml("duplicate-key-top-level", `fail_fast: true\nfail_fast: false\n${LOCAL}        entry: run\n`),
    yaml("duplicate-key-in-hook", `${LOCAL}        entry: run\n        entry: other\n`),
    yaml("duplicate-key-repos", `repos: []\n${LOCAL}        entry: run\n`),
    yaml("duplicate-key-different-spelling", `${LOCAL}        entry: run\n        "entry": other\n`),
    yaml("duplicate-key-null-vs-string", "a:\n~: 1\nnull: 2\n"),
    yaml("proto-key", `${LOCAL}        entry: run\n        __proto__: x\n`),
    yaml("proto-key-top-level", `__proto__:\n  repos: []\n${LOCAL}        entry: run\n`),
    yaml("constructor-key", `${LOCAL}        entry: run\n        constructor: x\n`),
    yaml("complex-key", `? [a, b]\n: c\n${LOCAL}        entry: run\n`),
    yaml("explicit-key", `? repos\n: []\n`),
    yaml("non-string-keys", `1: a\ntrue: b\n~: c\n${LOCAL}        entry: run\n`),
    yaml("numeric-key-order", `b: 1\n2: x\n1: y\n${LOCAL}        entry: run\n`),
    yaml("key-with-spaces", `"repos": \n  - "repo": 'local'\n    "hooks": []\n`),
    yaml("key-no-space-after-colon", "repos:\n  - repo:local\n"),
    yaml("key-colon-in-plain", "repos:\n  - repo: local\n    url: https://example.com/a:b\n    hooks: []\n"),
    yaml("missing-colon", "repos\n  - repo: local\n"),
    yaml("unclosed-quote", `${LOCAL}        entry: "run\n`),
    yaml("unclosed-single-quote", `${LOCAL}        entry: 'run\n`),
    yaml("garbage", "}{ ][ :: --- @@@\n"),
    yaml("binary-looking", "\u0001\u0002\u0003"),
    yaml("map-in-sequence-inline", "repos:\n  - {repo: local, hooks: []}\n"),
    yaml("empty-item-before-an-outer-item", `${LOCAL}        entry: run\n        foo:\n          -\n      - id: b\n        entry: other\n        language: system\n`),
    yaml("dash-dash-before-an-outer-item", "foo:\n- -\n- a\n"),
    yaml("empty-items-nested-by-indentation", "foo:\n-\n -\n- a\n"),
    yaml("sequence-in-sequence-with-content", "foo:\n-\n  - a\n- b\n"),
    yaml("empty-item-with-a-block", `${LOCAL}        entry: run\n        foo:\n          -\n            a: 1\n`),
    yaml("sequence-in-sequence", "repos:\n  - - a\n    - b\n"),
    yaml("nested-sequences-hooks", "repos:\n  - repo: local\n    hooks:\n      - - id: x\n"),
    yaml("deeply-nested", `${"[".repeat(200)}${"]".repeat(200)}\n`),
    yaml("deeply-nested-block", `${Array.from({ length: 80 }, (_, index) => `${"  ".repeat(index)}k${index}:`).join("\n")}\n${"  ".repeat(80)}x\n`),
    yaml("long-line", `${LOCAL}        entry: ${"x".repeat(10_000)}\n`),
    yaml("many-hooks", `repos:\n  - repo: local\n    hooks:\n${Array.from({ length: 100 }, (_, index) => `      - id: h${index}\n        entry: run ${index}\n        language: system\n`).join("")}`),
    {
        name: "huge-file-of-comments",
        native: true,
        repeat: { head: `${LOCAL}        entry: run\n`, tail: "", times: 60_000, unit: "# padding padding padding padding padding\n" },
    },
    {
        name: "huge-file-many-hooks",
        native: true,
        repeat: { head: "repos:\n  - repo: local\n    hooks:\n", tail: "", times: 800, unit: "      - id: hook\n        entry: run\n        language: system\n" },
    },
    { bytes: [0x72, 0x65, 0x70, 0x6F, 0x73, 0x3A, 0x20, 0x5B, 0x5D, 0x0A, 0x23, 0xFF, 0xFE, 0x0A], name: "non-utf8-in-comment", native: false },
    { bytes: [0x72, 0x65, 0x70, 0x6F, 0x73, 0x3A, 0x0A, 0x20, 0x20, 0x2D, 0x20, 0x72, 0x65, 0x70, 0x6F, 0x3A, 0x20, 0x6C, 0x6F, 0x63, 0x61, 0x6C, 0x20, 0xC3, 0x28, 0x0A], name: "non-utf8-in-value", native: false },
    { bytes: [0xFF, 0xFE, 0x72, 0x00, 0x65, 0x00], name: "utf16-bom", native: false },
    { bytes: [0xC0, 0xAF], name: "overlong-utf8", native: false },
    { bytes: [0xED, 0xA0, 0x80], name: "encoded-surrogate", native: false },
    { bytes: [0xEF, 0xBB, 0xBF, 0xEF, 0xBB, 0xBF, 0x61, 0x3A, 0x20, 0x31, 0x0A], name: "double-bom", native: false },

    // The file chosen, and the state around it.
    yaml("yml-extension-only", `${LOCAL}        entry: run\n`, true, { file: ".pre-commit-config.yml" }),
    yaml("yaml-wins-over-yml", `${LOCAL}        entry: run\n`, true, { extra: { ".pre-commit-config.yml": "repos: []\n" } }),
    yaml("yaml-wins-over-toml", `${LOCAL}        entry: run\n`, true, { extra: { "prek.toml": '[[repos]]\nrepo = "local"\n' } }),
    yaml("yml-wins-over-toml", `${LOCAL}        entry: run\n`, true, { extra: { "prek.toml": '[[repos]]\nrepo = "local"\n' }, file: ".pre-commit-config.yml" }),
    yaml("config-is-a-directory", "", false, { extra: { ".pre-commit-config.yaml/x": "y" }, omit: true, parse: false }),
    yaml("dry-run", `${FULL}`, true, { args: ["--dry-run"] }),
    yaml("dry-run-no-hooks", "repos: []\n", true, { args: ["--dry-run"] }),
    yaml("dry-run-unparsable", "a: [\n", true, { args: ["--dry-run"] }),
    yaml("custom-hooks-dir", FULL, true, { args: ["--hooks-dir", "tools/hooks"] }),
    yaml("custom-hooks-dir-dry-run", FULL, true, { args: ["--hooks-dir", ".githooks", "--dry-run"] }),
    yaml("hooks-dir-with-dotdot", FULL, false, { args: ["--hooks-dir", "../x"] }),
    yaml("hooks-dir-named-like-the-backup", FULL, false, { args: ["--hooks-dir", ".pre-commit-config.yaml.bak"] }),
    yaml("hooks-dir-named-like-the-config", FULL, false, { args: ["--hooks-dir", ".pre-commit-config.yaml"] }),
    yaml("hooks-dir-inside-a-directory-named-like-the-backup", FULL, false, { args: ["--hooks-dir", ".pre-commit-config.yaml.bak/hooks"] }),
    yaml("hooks-dir-is-a-file", FULL, false, { extra: { ".vis/hooks": "x" } }),
    yaml("hooks-dir-with-existing-files", FULL, true, { extra: { ".vis/hooks/pre-commit": "old\n", ".vis/hooks/keep.txt": "keep\n" } }),
    yaml("existing-readme-and-config", FULL, true, { extra: { ".vis/hooks/README.md": "old\n", ".vis/hooks/config.json": '{ "version": 1, "stages": {} }\n' } }),
    yaml("existing-config-that-is-not-a-hook-config", FULL, false, { extra: { ".vis/hooks/config.json": "{}\n" } }),
    yaml("existing-backup-is-kept", FULL, true, { extra: { ".pre-commit-config.yaml.bak": "old backup\n" } }),
    yaml("husky-and-prek", FULL, true, { extra: { ".husky/pre-commit": "x\n" } }),
    yaml("legacy-vis-hooks-dir", FULL, false, { extra: { ".vis-hooks/pre-commit": "x\n" } }),
    yaml("not-a-git-repository", FULL, true, { notRepository: true }),
    yaml("git-hooks-disabled", FULL, true, { env: { VIS_GIT_HOOKS: "0" } }),
    yaml("git-hooks-disabled-outside-a-repository", FULL, true, { env: { VIS_GIT_HOOKS: "0" }, notRepository: true }),
    yaml("deps-without-a-package-json", FULL, true, { drop: ["package.json"] }),
    yaml("custom-hooks-dir-nested", FULL, true, { args: ["--hooks-dir", "tools/git/hooks"] }),
    yaml("hooks-path-empty", FULL, true, { hooksPath: "" }),
    yaml("hooks-path-prek", FULL, true, { hooksPath: ".prek/hooks" }),
    yaml("hooks-path-prek-hooks", FULL, true, { hooksPath: "prek-hooks" }),
    yaml("hooks-path-contains-prek-in-the-middle", FULL, true, { hooksPath: "tools/.prek/x" }),
    yaml("hooks-path-other", FULL, false, { hooksPath: ".githooks" }),
    yaml("hooks-path-dispatcher", FULL, true, { hooksPath: ".vis/hooks/_" }),
    yaml("prek-present", FULL, true, { prek: "present" }),
    yaml("prek-uninstall-fails", FULL, true, { prek: "uninstall-fails" }),
    yaml("prek-version-fails", FULL, true, { prek: "version-fails" }),
    yaml("prek-present-dry-run", FULL, true, { args: ["--dry-run"], prek: "present" }),
    yaml("prek-present-no-hooks", "repos: []\n", true, { prek: "present" }),

    // `package.json` and `additional_dependencies`.
    yaml("deps-added-to-package-json", y(`
repos:
  - repo: local
    hooks:
      - id: h
        entry: run
        language: system
        additional_dependencies: [eslint@9.0.0, '@scope/pkg@^1.2.0', typescript, 'pkg@', black==1.0]
`), true),
    yaml("deps-already-declared", y(`
repos:
  - repo: local
    hooks:
      - id: h
        entry: run
        language: system
        additional_dependencies: [eslint@9.0.0, prettier@3.0.0, lodash]
`), true, { extra: { "package.json": `${JSON.stringify({ dependencies: { lodash: "^4" }, devDependencies: { eslint: "^8" }, name: "root", private: true }, null, 2)}\n` } }),
    yaml("deps-all-declared", "repos:\n  - repo: local\n    hooks:\n      - id: h\n        entry: run\n        language: system\n        additional_dependencies: [eslint]\n", true, { extra: { "package.json": `${JSON.stringify({ devDependencies: { eslint: "^8" }, name: "root", private: true }, null, 2)}\n` } }),
    yaml("deps-in-two-hooks-same-name", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8]\n      - id: b\n        entry: run\n        language: system\n        additional_dependencies: [eslint@9]\n", true),
    yaml("deps-tab-indented-package-json", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8]\n", true, { extra: { "package.json": '{\n\t"name": "root",\n\t"private": true\n}\n' } }),
    yaml("deps-editorconfig-indent", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8]\n", true, { extra: { ".editorconfig": "root = true\n[*.json]\nindent_style = space\nindent_size = 3\n" } }),
    yaml("deps-package-json-without-trailing-newline", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8]\n", true, { extra: { "package.json": '{"name":"root","private":true}' } }),
    yaml("deps-package-json-invalid", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8]\n", false, { extra: { "package.json": "{ nope" } }),
    yaml("deps-dry-run", "repos:\n  - repo: local\n    hooks:\n      - id: a\n        entry: run\n        language: system\n        additional_dependencies: [eslint@8, black==1]\n", true, { args: ["--dry-run"] }),
    yaml("package-json-invalid-without-deps", FULL.replace(/        additional_dependencies:.*\n/, ""), true, { extra: { "package.json": "{ nope" } }),

    // TOML.
    toml("toml-local-hook", y(`
[[repos]]
repo = "local"

[[repos.hooks]]
id = "lint"
name = "Lint"
entry = "pnpm lint"
language = "system"
files = '\\.ts$'
types = ["ts"]
stages = ["pre-commit"]
`)),
    toml("toml-full", y(`
fail_fast = true
files = "^src/"

[[repos]]
repo = "local"

[[repos.hooks]]
id = "lint"
entry = "pnpm lint"
language = "system"
pass_filenames = false
always_run = true
verbose = true
args = ["--fix"]
additional_dependencies = ["eslint@9.0.0", "black==1.0"]

[[repos]]
repo = "https://github.com/pre-commit/pre-commit-hooks"
rev = "v4.6.0"

[[repos.hooks]]
id = "check-json"

[[repos.hooks]]
id = "check-yaml"
`)),
    toml("toml-inline-tables", 'repos = [{ repo = "local", hooks = [{ id = "h", entry = "run", language = "system" }] }]\n'),
    toml("toml-dotted-keys", 'repos = []\nfail_fast = true\n[ci]\nskip.a = 1\n'),
    toml("toml-dotted-keys-in-hook", y(`
[[repos]]
repo = "local"

[[repos.hooks]]
id = "h"
entry = "run"
language = "system"
x.y.z = "deep"
`)),
    toml("toml-comments", "# c\n[[repos]] # c\nrepo = \"local\" # c\n[[repos.hooks]]\nid = \"h\" # c\nentry = \"run\"\n"),
    toml("toml-crlf", '[[repos]]\r\nrepo = "local"\r\n[[repos.hooks]]\r\nid = "h"\r\nentry = "run"\r\n'),
    toml("toml-bom", '\uFEFF[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = "run"\n'),
    toml("toml-empty", ""),
    toml("toml-only-comments", "# nothing\n"),
    toml("toml-no-repos", "fail_fast = true\n"),
    toml("toml-repos-empty-array", "repos = []\n"),
    toml("toml-repos-not-array", 'repos = "local"\n'),
    toml("toml-repos-table", '[repos]\nrepo = "local"\n'),
    toml("toml-hooks-not-array", '[[repos]]\nrepo = "local"\nhooks = "x"\n'),
    toml("toml-multiline-basic-string", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = """\nline one\nline two"""\n'),
    toml("toml-multiline-literal-string", "[[repos]]\nrepo = \"local\"\n[[repos.hooks]]\nid = \"h\"\nentry = '''\nline one\nline two'''\n"),
    toml("toml-string-escapes", String.raw`[[repos]]
repo = "local"
[[repos.hooks]]
id = "h"
entry = "a\tb\n\"c\" \\ \u00e9 \U0001F680"
`),
    toml("toml-bad-escape", String.raw`entry = "a\qb"` + "\n"),
    toml("toml-literal-string", "[[repos]]\nrepo = 'local'\n[[repos.hooks]]\nid = 'h'\nentry = 'a\\b'\n"),
    toml("toml-integer-and-float", "a = 1\nb = 1.5\nc = 0xFF\nd = 1_000\ne = inf\nf = nan\ng = +1\nrepos = []\n"),
    toml("toml-datetime", "a = 1979-05-27T07:32:00Z\nb = 1979-05-27\nc = 07:32:00\nrepos = []\n"),
    toml("toml-quoted-keys", '"repos" = []\n"a b" = 1\n'),
    toml("toml-duplicate-key", "a = 1\na = 2\nrepos = []\n"),
    toml("toml-duplicate-table", "[a]\nx = 1\n[a]\ny = 2\n"),
    toml("toml-table-after-dotted", "a.b = 1\n[a]\nc = 2\n"),
    toml("toml-redefine-array-as-table", "[[a]]\nx = 1\n[a]\ny = 2\n"),
    toml("toml-array-of-tables-and-sub-tables", '[[repos]]\nrepo = "local"\n[repos.meta]\nx = 1\n[[repos.hooks]]\nid = "h"\nentry = "run"\n'),
    toml("toml-hooks-before-repo-key", '[[repos]]\n[[repos.hooks]]\nid = "h"\nentry = "run"\n[[repos]]\nrepo = "local"\n'),
    toml("toml-invalid-syntax", "[[repos]\nrepo = \n"),
    toml("toml-unterminated-string", 'repo = "local\n'),
    toml("toml-missing-value", "repo =\n"),
    toml("toml-key-without-equals", "repo\n"),
    toml("toml-trailing-garbage", 'repo = "local" x\n'),
    toml("toml-array-mixed-types", 'a = [1, "x", true]\nrepos = []\n'),
    toml("toml-array-multiline", 'repos = [\n  { repo = "local",\n    hooks = [] },\n]\n'),
    toml("toml-nested-arrays", 'a = [[1], [2]]\nrepos = []\n'),
    toml("toml-boolean-values", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = "run"\nverbose = true\nalways_run = false\npass_filenames = false\n'),
    toml("toml-booleans-as-strings", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = "run"\nverbose = "true"\n'),
    toml("toml-integer-where-string-expected", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = 5\n'),
    toml("toml-unicode", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "ünï"\nentry = "echo 🚀"\n'),
    toml("toml-proto-key", '[[repos]]\nrepo = "local"\n__proto__ = "x"\n'),
    toml("toml-huge", "", true, {
        repeat: { head: 'repos = []\n', tail: "", times: 60_000, unit: "# padding padding padding padding padding\n" },
    }),
    toml("toml-large-array", `repos = [${Array.from({ length: 100 }, () => '{ repo = "local", hooks = [{ id = "h", entry = "run", language = "system" }] }').join(", ")}]\n`),
    toml("toml-nul-byte", 'repo = "a\u0000b"\n'),
    toml("toml-control-character", 'repo = "a\u0007b"\n'),
    toml("toml-integer-at-the-safe-limit", "a = 9007199254740991\nb = -9007199254740991\nrepos = []\n"),
    toml("toml-integer-beyond-the-safe-limit", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "a"\nentry = "x"\npriority = 9007199254740993\n'),
    toml("toml-negative-integer-beyond-the-safe-limit", "a = [-9007199254740993]\nrepos = []\n"),
    toml("toml-integer-with-fifteen-digits", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "a"\nentry = "x"\npriority = 123456789012345\n'),
    toml("toml-dry-run", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = "run"\n', true, { args: ["--dry-run"] }),
    toml("toml-with-prek", '[[repos]]\nrepo = "local"\n[[repos.hooks]]\nid = "h"\nentry = "run"\n', true, { prek: "present" }),
    { bytes: [0x61, 0x20, 0x3D, 0x20, 0x22, 0xFF, 0x22, 0x0A], file: "prek.toml", name: "toml-non-utf8", native: false },
];

export const PREK_STUBS: Record<NonNullable<PrekCase["prek"]>, string | undefined> = {
    absent: undefined,
    present: "#!/bin/sh\nexit 0\n",
    "uninstall-fails": '#!/bin/sh\n[ "$1" = "--version" ] && exit 0\nexit 1\n',
    "version-fails": "#!/bin/sh\nexit 1\n",
};

/**
 * The cases whose text or fields the readers and the conversion hand to Node, by input class: YAML anchors, aliases, tags, merge
 * keys, directives, further documents, block and multi-line scalars, flow mappings and nested or multi-line flow sequences,
 * quoted keys, duplicate keys, tabs, control characters and other characters the readers leave out, and a text Node's parser
 * rejects; TOML inline tables, dotted keys, multi-line strings and arrays, floats, dates, a key or table defined twice, and
 * every syntax error; and fields of a type the conversion would have JavaScript treat differently (a number, a string where a
 * list is looped over, a type outside the tag universe the binary knows). The corpus test of the Rust crate fails when one of
 * the others is handed over, and the parity suite when one of these is answered.
 */
const HANDED_OVER_BY_THE_READERS = new Set([
    "dash-dash-before-an-outer-item",
    "empty-item-before-an-outer-item",
    "empty-items-nested-by-indentation",
    "sequence-in-sequence-with-content",
    "toml-integer-at-the-safe-limit",
    "toml-integer-beyond-the-safe-limit",
    "toml-negative-integer-beyond-the-safe-limit",
    "alias-undefined",
    "anchor-on-map-and-alias",
    "anchor-on-scalar-and-alias",
    "anchor-on-sequence-and-alias",
    "anchor-without-alias",
    "anchors-and-aliases",
    "bad-indentation",
    "billion-laughs",
    "binary-looking",
    "complex-key",
    "control-character",
    "cr-only",
    "crlf-in-quoted",
    "deeply-nested",
    "deeply-nested-block",
    "default-stages-string",
    "document-start-and-end-markers",
    "dry-run-unparsable",
    "duplicate-key-different-spelling",
    "duplicate-key-in-hook",
    "duplicate-key-null-vs-string",
    "duplicate-key-repos",
    "duplicate-key-top-level",
    "empty-flow-map-root",
    "entry-scalar-alias-unknown",
    "entry-scalar-block-folded",
    "entry-scalar-block-literal",
    "entry-scalar-block-literal-strip",
    "entry-scalar-double-quoted-bad-escape",
    "entry-scalar-double-quoted-escapes",
    "entry-scalar-double-quoted-multiline",
    "entry-scalar-double-quoted-trailing-text",
    "entry-scalar-double-quoted-unterminated",
    "entry-scalar-float",
    "entry-scalar-float-dot-exp",
    "entry-scalar-float-exp",
    "entry-scalar-float-exp-signed",
    "entry-scalar-float-leading-dot",
    "entry-scalar-float-negative-leading-dot",
    "entry-scalar-float-signed-exp",
    "entry-scalar-float-trailing-dot",
    "entry-scalar-flow-map",
    "entry-scalar-flow-seq",
    "entry-scalar-flow-unterminated",
    "entry-scalar-inf",
    "entry-scalar-inf-capital",
    "entry-scalar-inf-negative",
    "entry-scalar-inf-plus",
    "entry-scalar-inf-upper",
    "entry-scalar-int",
    "entry-scalar-int-hex",
    "entry-scalar-int-leading-zero",
    "entry-scalar-int-octal",
    "entry-scalar-int-plus",
    "entry-scalar-int-signed",
    "entry-scalar-lone-minus",
    "entry-scalar-nan",
    "entry-scalar-nan-lower",
    "entry-scalar-nan-upper",
    "entry-scalar-plain-amp-start",
    "entry-scalar-plain-at-start",
    "entry-scalar-plain-backtick-start",
    "entry-scalar-plain-bang-start",
    "entry-scalar-plain-brace-start",
    "entry-scalar-plain-bracket-start",
    "entry-scalar-plain-colon-end",
    "entry-scalar-plain-colon-space",
    "entry-scalar-plain-dash-dash-dash",
    "entry-scalar-plain-dash-space",
    "entry-scalar-plain-dots",
    "entry-scalar-plain-fold",
    "entry-scalar-plain-multiline",
    "entry-scalar-plain-percent-start",
    "entry-scalar-plain-pipe",
    "entry-scalar-plain-question-space",
    "entry-scalar-plain-star-start",
    "entry-scalar-question-mark-word",
    "entry-scalar-single-quoted-multiline",
    "entry-scalar-single-quoted-unterminated",
    "entry-scalar-tab-after-colon",
    "entry-scalar-tag-custom",
    "entry-scalar-tag-str",
    "entry-scalar-true",
    "entry-scalar-true-capital",
    "entry-scalar-true-upper",
    "explicit-key",
    "field-always-run-zero",
    "field-args-mixed",
    "field-args-nested",
    "field-args-numbers",
    "field-deps-int",
    "field-files-bool",
    "field-files-int",
    "field-files-seq",
    "field-id-int",
    "field-language-int",
    "field-name-int",
    "field-stages-string",
    "field-types-string",
    "field-types-unknown",
    "field-types-vis-overlay",
    "flow-map-root",
    "flow-seq-of-seqs",
    "flow-style-comments",
    "flow-style-extra-closing",
    "flow-style-hooks",
    "flow-style-implicit-null",
    "flow-style-multiline",
    "flow-style-quoted-keys",
    "flow-style-trailing-comma",
    "flow-style-unterminated",
    "garbage",
    "hooks-list-of-strings",
    "hooks-list-with-null",
    "hooks-not-a-list",
    "key-no-space-after-colon",
    "key-with-spaces",
    "lone-surrogate-escape",
    "map-in-sequence-inline",
    "merge-key",
    "merge-key-list",
    "merge-key-not-an-alias",
    "missing-colon",
    "multi-document",
    "multi-document-second-empty",
    "nel-and-line-separator",
    "nested-sequences-hooks",
    "non-breaking-space-indent",
    "non-string-keys",
    "nul-byte",
    "numeric-key-order",
    "proto-key",
    "proto-key-top-level",
    "remote-skipped-numeric-rev",
    "repos-list-of-strings",
    "repos-map",
    "repos-string",
    "sequence-in-sequence",
    "tab-between-tokens",
    "tab-indentation",
    "tag-directive",
    "toml-array-multiline",
    "toml-bad-escape",
    "toml-control-character",
    "toml-datetime",
    "toml-dotted-keys",
    "toml-dotted-keys-in-hook",
    "toml-duplicate-key",
    "toml-duplicate-table",
    "toml-hooks-not-array",
    "toml-inline-tables",
    "toml-integer-and-float",
    "toml-integer-where-string-expected",
    "toml-invalid-syntax",
    "toml-key-without-equals",
    "toml-large-array",
    "toml-missing-value",
    "toml-multiline-basic-string",
    "toml-multiline-literal-string",
    "toml-nested-arrays",
    "toml-nul-byte",
    "toml-proto-key",
    "toml-quoted-keys",
    "toml-redefine-array-as-table",
    "toml-repos-not-array",
    "toml-repos-table",
    "toml-table-after-dotted",
    "toml-trailing-garbage",
    "toml-unterminated-string",
    "top-level-files-int",
    "unclosed-quote",
    "unclosed-single-quote",
    "unicode-key",
    "yaml-1-1-directive",
    "yaml-directive",
]);

for (const item of CASES) {
    if (HANDED_OVER_BY_THE_READERS.has(item.name)) {
        item.native = false;
    }
}

// ---- generated texts: the readers are held to the parsers of Node on inputs nobody wrote by hand ----

/** A small deterministic generator (mulberry32), so the corpus is the same on every machine. */
const generator = (seed: number) => {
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

const PUNCTUATION = [":", "#", "-", "[", "]", "{", "}", "&", "*", "!", "|", ">", "'", '"', "%", "@", ",", "?", " ", "  ", "\n", "\\", "`", "~", ".", "=", "\u00e9"];

const YAML_BASES = [FULL, LOCAL + "        entry: run\n", `${LOCAL}        entry: pnpm lint\n        files: \\.ts$\n        types: [ts, tsx]\n        args: [--fix, "--cache"]\n        stages: [commit, push]\n`, "default_stages: [pre-push]\nfail_fast: true\nrepos:\n- repo: local\n  hooks:\n  - id: a\n    entry: x # note\n    language: system\n    additional_dependencies: ['a@1', b]\n"];

const TOML_BASES = [
    '[[repos]]\nrepo = "local"\n\n[[repos.hooks]]\nid = "lint"\nentry = "pnpm lint"\nlanguage = "system"\ntypes = ["ts", "tsx"]\nverbose = true\n',
    'fail_fast = true\n[[repos]]\nrepo = "https://github.com/pre-commit/pre-commit-hooks"\nrev = "v4.6.0"\n[[repos.hooks]]\nid = "check-json"\n[[repos.hooks]]\nid = "trailing-whitespace"\nargs = [\'--fix\']\n',
];

const mutate = (text: string, random: ReturnType<typeof generator>, scalars: readonly string[]): string => {
    let lines = text.split("\n");

    for (let round = 0, rounds = 1 + random.below(3); round < rounds; round += 1) {
        const at = random.below(lines.length);
        const line = lines[at] as string;

        switch (random.below(9)) {
            case 0: {
                lines[at] = random.below(2) === 0 ? ` ${line}` : line.replace(/^ {1,2}/, "");
                break;
            }
            case 1: {
                if (line.length > 0) {
                    const index = random.below(line.length);

                    lines[at] = line.slice(0, index) + line.slice(index + 1);
                }

                break;
            }
            case 2: {
                const index = random.below(line.length + 1);

                lines[at] = line.slice(0, index) + random.pick(PUNCTUATION) + line.slice(index);
                break;
            }
            case 3: {
                lines.splice(at, 0, line);
                break;
            }
            case 4: {
                const other = random.below(lines.length);

                [lines[at], lines[other]] = [lines[other] as string, line];
                break;
            }
            case 5: {
                lines[at] = line.replace(/(: |- )[^\n]*$/, (_, head: string) => `${head}${random.pick(scalars)}`);
                break;
            }
            case 6: {
                lines[at] = `${line} # ${random.pick(["c", "x: y", "-", ""])}`;
                break;
            }
            case 7: {
                lines = lines.map((entry) => `${entry}\r`);
                break;
            }
            default: {
                lines.splice(at, 1);
            }
        }
    }

    return lines.join("\n").replaceAll("\r\r", "\r");
};

const generated = (): PrekCase[] => {
    const random = generator(20_241_224);
    const scalars = SCALARS.map(([, scalar]) => scalar.split("\n")[0] as string);
    const cases: PrekCase[] = [];

    for (let index = 0; index < 450; index += 1) {
        cases.push({ name: `generated-yaml-${String(index).padStart(3, "0")}`, native: false, parseOnly: true, text: mutate(random.pick(YAML_BASES), random, scalars) });
    }

    const tomlScalars = ['"x"', "'x'", "true", "1", "[1, 2]", '["a", "b"]', "{ a = 1 }", "1.5", "0x1F", '"""x"""', "1979-05-27"];

    for (let index = 0; index < 150; index += 1) {
        cases.push({ file: "prek.toml", name: `generated-toml-${String(index).padStart(3, "0")}`, native: false, parseOnly: true, text: mutate(random.pick(TOML_BASES), random, tomlScalars).replaceAll(": ", " = ") });
    }

    return cases;
};

CASES.push(...generated());
