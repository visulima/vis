//! The regex-based parts of the lockfile hasher (`src/lockfile-hasher.ts`) and the import-boundary scan
//! (`src/import-boundaries.ts`), with the JavaScript regular expressions they replace translated to keep their
//! meaning: JavaScript's `\s` (which includes U+FEFF), an ASCII `\d` and `\b`, a `.` that stops at every line
//! terminator, and a multiline `^` that matches after `\r`, U+2028 and U+2029 as well as after `\n`.

use std::fs;
use std::sync::LazyLock;

use rayon::prelude::*;
use regex::Regex;

/// JavaScript's `\s`.
const WS: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
/// The line terminators of a JavaScript multiline `^`.
const LINE_START: &str = r"(?:\A|[\n\r\x{2028}\x{2029}])";

fn js(pattern: &str) -> Regex {
    let source =
        pattern.replace("\\S", &format!("[^{WS}]")).replace("\\s", &format!("[{WS}]")).replace("{LS}", LINE_START);

    Regex::new(&source).expect("a valid translated pattern")
}

/// JavaScript's `String.prototype.trim`.
fn js_trim(text: &str) -> &str {
    let is_ws = |c: char| {
        matches!(
            c,
            '\t' | '\n'
                | '\x0B'
                | '\x0C'
                | '\r'
                | ' '
                | '\u{A0}'
                | '\u{1680}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
        ) || ('\u{2000}'..='\u{200A}').contains(&c)
    };

    text.trim_matches(is_ws)
}

static PNPM_IMPORTER: LazyLock<Regex> =
    LazyLock::new(|| js(r"{LS}\s{4,}(\S+):\n\s+specifier:[^\n\r\x{2028}\x{2029}]*\n\s+version:\s*'?([^'\n(]+)"));
static PNPM_PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| js(r#"{LS}\s{2}[/'"]?(?:@([^/@']+)/)?([^@']+)@([0-9][^:'"\s]*)"#));
static YARN_ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    js(
        r#"{LS}["']?(?:@([^/@"']+)/)?([^@"']+)@[^"'\n]+["']?:?[\t\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]*\n\s+version:?\s+"?([^"\n]+)"?"#,
    )
});
static QUOTE_EDGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\A['"]|['"]\z"#).expect("valid"));

fn push_first(
    versions: &mut Vec<(String, String)>,
    seen: &mut std::collections::HashSet<String>,
    name: String,
    version: String,
) {
    if seen.insert(name.clone()) {
        versions.push((name, version));
    }
}

/// `parsePnpmLockfile`: package names and their resolved versions, first occurrence first.
pub fn parse_pnpm_lockfile(content: &str) -> Vec<(String, String)> {
    let mut versions = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for captures in PNPM_IMPORTER.captures_iter(content) {
        let name = QUOTE_EDGES.replace_all(&captures[1], "").into_owned();
        let mut version = js_trim(&captures[2]).to_owned();

        if let Some(paren) = version.find('(').filter(|&index| index > 0) {
            version = js_trim(&version[..paren]).to_owned();
        }

        push_first(&mut versions, &mut seen, name, version);
    }

    if versions.is_empty() {
        for captures in PNPM_PACKAGE.captures_iter(content) {
            let name = match captures.get(1) {
                Some(scope) if !scope.as_str().is_empty() => format!("@{}/{}", scope.as_str(), &captures[2]),
                _ => captures[2].to_owned(),
            };

            push_first(&mut versions, &mut seen, name, captures[3].to_owned());
        }
    }

    versions
}

/// `parseYarnLockfile`: package names and their resolved versions, first occurrence first.
pub fn parse_yarn_lockfile(content: &str) -> Vec<(String, String)> {
    let mut versions = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for captures in YARN_ENTRY.captures_iter(content) {
        let name = match captures.get(1) {
            Some(scope) if !scope.as_str().is_empty() => format!("@{}/{}", scope.as_str(), &captures[2]),
            _ => captures[2].to_owned(),
        };

        push_first(&mut versions, &mut seen, name, js_trim(&captures[3]).to_owned());
    }

    versions
}

static BLOCK_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/\*(?s:.)*?\*/").expect("valid"));
static LINE_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\A|[^:])//[^\n]*").expect("valid"));
static FROM: LazyLock<Regex> = LazyLock::new(|| js(r#"(?-u:\b)(?:import|export)(\s[^;"'`]*?)from\s+["']([^"']+)["']"#));
static BARE_IMPORT: LazyLock<Regex> = LazyLock::new(|| js(r#"(?-u:\b)import\s+["']([^"']+)["']"#));
static DYNAMIC_IMPORT: LazyLock<Regex> = LazyLock::new(|| js(r#"(?-u:\b)import\s*\(\s*["']([^"']+)["']\s*\)"#));
static REQUIRE: LazyLock<Regex> = LazyLock::new(|| js(r#"(?-u:\b)require\s*\(\s*["']([^"']+)["']\s*\)"#));
static TYPE_CLAUSE: LazyLock<Regex> = LazyLock::new(|| js(r"\A\s*type(?-u:\b)"));

/// One import a source file makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSpecifier {
    pub specifier: String,
    /// `import type …` / `export type …`: no runtime dependency.
    pub type_only: bool,
}

/// `extractSpecifiers`: the `import … from`, `export … from`, side-effect `import`, `import()` and `require()`
/// specifiers of a source text, comments stripped first, in that order.
pub fn extract_specifiers(source: &str) -> Vec<ImportSpecifier> {
    let without_blocks = BLOCK_COMMENT.replace_all(source, " ");
    let cleaned = LINE_COMMENT.replace_all(&without_blocks, "${1}");
    let mut found = Vec::new();

    for captures in FROM.captures_iter(&cleaned) {
        found
            .push(ImportSpecifier { specifier: captures[2].to_owned(), type_only: TYPE_CLAUSE.is_match(&captures[1]) });
    }

    for regex in [&*BARE_IMPORT, &*DYNAMIC_IMPORT, &*REQUIRE] {
        for captures in regex.captures_iter(&cleaned) {
            found.push(ImportSpecifier { specifier: captures[1].to_owned(), type_only: false });
        }
    }

    found
}

/// The specifiers of each file, read as UTF-8 the way Node's `readFile(path, "utf8")` decodes it, or `None` for a file
/// that cannot be read. In parallel; the order is the order of `paths`.
pub fn extract_specifiers_from_files(paths: &[String]) -> Vec<Option<Vec<ImportSpecifier>>> {
    paths
        .par_iter()
        .map(|path| fs::read(path).ok().map(|bytes| extract_specifiers(&String::from_utf8_lossy(&bytes))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(name, version)| ((*name).to_owned(), (*version).to_owned())).collect()
    }

    #[test]
    fn reads_pnpm_importers_then_falls_back_to_packages() {
        let importers = "importers:\n  .:\n    dependencies:\n      lodash:\n        specifier: ^4.0.0\n        version: 4.17.21\n      '@scope/pkg':\n        specifier: ^1.0.0\n        version: 1.2.3(react@18.0.0)\n";

        assert_eq!(parse_pnpm_lockfile(importers), pairs(&[("lodash", "4.17.21"), ("@scope/pkg", "1.2.3")]));

        let packages = "packages:\n  /@scope/name@1.2.3:\n    resolution: {}\n  'plain@2.0.0':\n    resolution: {}\n";

        assert_eq!(parse_pnpm_lockfile(packages), pairs(&[("@scope/name", "1.2.3"), ("plain", "2.0.0")]));
    }

    #[test]
    fn reads_yarn_classic_and_berry() {
        let classic = "\"lodash@^4.0.0\":\n  version \"4.17.21\"\n\n\"@scope/pkg@^1.0.0\":\n  version \"1.0.0\"\n";
        let berry = "\"lodash@npm:^4.0.0\":\n  version: 4.17.21\n";

        assert_eq!(parse_yarn_lockfile(classic), pairs(&[("lodash", "4.17.21"), ("@scope/pkg", "1.0.0")]));
        assert_eq!(parse_yarn_lockfile(berry), pairs(&[("lodash", "4.17.21")]));
    }

    #[test]
    fn extracts_runtime_and_type_imports() {
        let source = "import type { A } from \"a\";\nimport b from 'b';\nexport * from \"./c\";\n// import x from \"commented\";\n/* require(\"block\") */\nimport \"side\";\nconst d = await import(\"d\");\nconst e = require('e');\nconst url = \"http://x\";\n";
        let found: Vec<(String, bool)> =
            extract_specifiers(source).into_iter().map(|s| (s.specifier, s.type_only)).collect();

        assert_eq!(
            found,
            vec![
                ("a".to_owned(), true),
                ("b".to_owned(), false),
                ("./c".to_owned(), false),
                ("side".to_owned(), false),
                ("d".to_owned(), false),
                ("e".to_owned(), false),
            ]
        );
    }
}
