//! The workspace dependency graph (`src/release/core/dep-graph.ts`): for each package, the packages that depend on it, in
//! the order Node lists them (package order, then `dependencies`, `devDependencies`, `peerDependencies`,
//! `optionalDependencies`, then the order of the keys within a block).

use std::collections::HashMap;
use std::path::PathBuf;

use super::HandOver;

/// The four dependency blocks, in the order the graph reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Dependencies,
    DevDependencies,
    PeerDependencies,
    OptionalDependencies,
}

pub(crate) const KINDS: [Kind; 4] =
    [Kind::Dependencies, Kind::DevDependencies, Kind::PeerDependencies, Kind::OptionalDependencies];

impl Kind {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        KINDS.into_iter().find(|kind| kind.name() == name)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Dependencies => "dependencies",
            Self::DevDependencies => "devDependencies",
            Self::PeerDependencies => "peerDependencies",
            Self::OptionalDependencies => "optionalDependencies",
        }
    }

    fn slot(self) -> usize {
        KINDS.iter().position(|kind| *kind == self).unwrap_or_default()
    }
}

/// A workspace package as the plan sees it. Each block lists `(name, range)` in the order `Object.entries` gives:
/// a caller reading a manifest hands over a block with an integer-like key, because the order of those is not the
/// order of the file.
#[derive(Clone, Debug, Default)]
pub(crate) struct Package {
    pub(crate) blocks: [Vec<(String, String)>; 4],
    /// The package directory as Node's `pkg.dir`: the real path of the workspace root joined with the listed segments.
    pub(crate) dir: PathBuf,
    pub(crate) name: String,
    pub(crate) version: String,
}

impl Package {
    pub(crate) fn block(&self, kind: Kind) -> &[(String, String)] {
        &self.blocks[kind.slot()]
    }
}

/// A package that depends on another one, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dependent {
    pub(crate) kind: Kind,
    pub(crate) name: String,
    pub(crate) range: String,
}

pub(crate) struct Graph {
    dependents: Vec<Vec<Dependent>>,
    index: HashMap<String, usize>,
    packages: Vec<Package>,
}

/// A key a JavaScript object lists ahead of the others, or stores specially: the order of a block that holds one is not
/// the order it was written in.
pub(crate) fn is_integer_key(key: &str) -> bool {
    crate::js::is_index_like(key)
}

impl Graph {
    pub(crate) fn new(packages: Vec<Package>) -> Result<Self, HandOver> {
        let mut index = HashMap::new();

        for (position, package) in packages.iter().enumerate() {
            if index.insert(package.name.clone(), position).is_some() {
                return Err(HandOver::DuplicatePackage);
            }
        }

        let mut dependents = vec![Vec::new(); packages.len()];

        for package in &packages {
            for kind in KINDS {
                for (name, range) in package.block(kind) {
                    if let Some(&target) = index.get(name) {
                        dependents[target].push(Dependent { kind, name: package.name.clone(), range: range.clone() });
                    }
                }
            }
        }

        Ok(Self { dependents, index, packages })
    }

    pub(crate) fn position(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    pub(crate) fn package(&self, name: &str) -> Option<&Package> {
        self.position(name).map(|position| &self.packages[position])
    }

    pub(crate) fn is_internal(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    pub(crate) fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// The packages that depend on the package at `position`.
    pub(crate) fn dependents_at(&self, position: usize) -> &[Dependent] {
        &self.dependents[position]
    }
}
