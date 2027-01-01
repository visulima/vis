//! `assembleReleasePlan` (`src/release/core/release-plan.ts`): explicit bumps from the change files, then a fixed-point
//! loop of three propagation phases until nothing new is added or the iteration cap of 100 is reached.
//!
//! - phase A pulls in a dependent whose range the new version leaves, and, when `bumpDevDependencies` allows, every
//!   development dependent;
//! - phase B raises the members of `fixed` groups to the highest level among them, and the already planned members of
//!   `linked` groups;
//! - phase C applies the cascades of change files and of per-package config, and, unless `updateInternalDependencies` is
//!   `out-of-range`, the dependency bump rules.
//!
//! The port keeps the two behaviours of the JavaScript that decide the answer: a `Map` iterates in insertion order and
//! visits entries added while it is being iterated, so the plan is an insertion-ordered vector walked by index; and the
//! entries are objects mutated in place, so the level of an entry is read from the plan at each use, never copied once.

use std::collections::{HashMap, HashSet};

use super::change_file::{ChangeFile, Payload};
use super::graph::{is_integer_key, Graph, Kind, Package, KINDS};
use super::semver::{bump_version, clean_range, satisfies_range, BumpInput};
use super::{glob, Bump, HandOver};
use crate::collation::{collate, root_collation};

const MAX_ITERATIONS: usize = 100;

/// The threshold of the fanout warning of `bumpDevDependencies: true` (fixed in Node).
const DEVDEP_FANOUT_WARN_THRESHOLD: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BumpAs {
    Level(Bump),
    Match,
}

/// `{ bumpAs, trigger }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) bump_as: BumpAs,
    pub(crate) trigger: Bump,
}

/// The rules of `dependencyBumpRules`: per kind, `None` is unset, `Some(None)` is `false`, `Some(Some(rule))` a rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rules(pub(crate) [Option<Option<Rule>>; 4]);

impl Rules {
    fn get(&self, kind: Kind) -> Option<Option<Rule>> {
        self.0[KINDS.iter().position(|candidate| *candidate == kind).unwrap_or_default()]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UpdateInternalDependencies {
    Minor,
    #[default]
    OutOfRange,
    Patch,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum DevDependencies {
    /// `true`: every source cascades to its development dependents.
    All,
    /// `false` or unset.
    #[default]
    Off,
    /// An array of source package names.
    Only(Vec<String>),
}

/// The keys of the `release` block the plan reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct PlanConfig {
    pub(crate) bump_dev_dependencies: DevDependencies,
    pub(crate) dependency_bump_rules: Rules,
    /// The packages of each `fixed` group, as written (names or globs).
    pub(crate) fixed: Vec<Vec<String>>,
    pub(crate) linked: Vec<Vec<String>>,
    pub(crate) update_internal_dependencies: UpdateInternalDependencies,
}

/// The per-package config the plan reads (`package.json["vis-release"]` merged with `release.packages`).
#[derive(Clone, Debug, Default)]
pub(crate) struct PackageConfig {
    pub(crate) cascade_to: Option<Vec<(String, Rule)>>,
    pub(crate) dependency_bump_rules: Option<Rules>,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogConsumer {
    pub(crate) catalog: String,
    pub(crate) dep: String,
    pub(crate) new_version: Option<String>,
    pub(crate) package_name: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    pub(crate) bump_minor_pre_major: bool,
    pub(crate) bump_patch_for_minor_pre_major: bool,
    pub(crate) catalog_consumers: Vec<CatalogConsumer>,
    pub(crate) current_versions: HashMap<String, String>,
    pub(crate) per_package: HashMap<String, PackageConfig>,
    pub(crate) prerelease: Option<String>,
}

pub(crate) struct Input {
    pub(crate) change_files: Vec<ChangeFile>,
    pub(crate) config: PlanConfig,
    pub(crate) options: Options,
    pub(crate) packages: Vec<Package>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    Cascade,
    CascadeTo,
    CatalogChanged,
    DependencyBumped,
    DependencyOutOfRange,
    DevDependencyBumped,
    Explicit,
    FixedGroup,
    LinkedGroup,
    PeerDepMatch,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Cascade => "CASCADE",
            Self::CascadeTo => "CASCADE_TO",
            Self::CatalogChanged => "CATALOG_CHANGED",
            Self::DependencyBumped => "DEPENDENCY_BUMPED",
            Self::DependencyOutOfRange => "DEPENDENCY_OUT_OF_RANGE",
            Self::DevDependencyBumped => "DEVDEPENDENCY_BUMPED",
            Self::Explicit => "EXPLICIT",
            Self::FixedGroup => "FIXED_GROUP",
            Self::LinkedGroup => "LINKED_GROUP",
            Self::PeerDepMatch => "PEER_DEP_MATCH",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) bump_type: Bump,
    pub(crate) name: String,
    pub(crate) new_version: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub(crate) bump: Bump,
    pub(crate) change_files: Vec<String>,
    pub(crate) is_cascade_bump: bool,
    pub(crate) is_dependency_bump: bool,
    pub(crate) is_group_bump: bool,
    pub(crate) name: String,
    pub(crate) new_version: String,
    pub(crate) old_version: String,
    pub(crate) reasons: Vec<Reason>,
    pub(crate) sources: Vec<Source>,
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) consumed_change_files: Vec<String>,
    pub(crate) releases: Vec<Release>,
    pub(crate) warnings: Vec<String>,
}

#[derive(Debug)]
struct Entry {
    bump: Bump,
    is_cascade_bump: bool,
    is_dependency_bump: bool,
    is_group_bump: bool,
    name: String,
    proactive_seen: bool,
    reasons: Vec<Reason>,
    /// Keyed by source name; a later source of the same name replaces the value and keeps its place, like a `Map`.
    sources: Vec<Source>,
}

#[derive(Default)]
struct Flags {
    cascade: bool,
    dependency: bool,
    group: bool,
}

/// The plan under construction: a `Map<string, PlannedEntry>` that keeps insertion order and is walked by index.
#[derive(Default)]
struct Entries {
    index: HashMap<String, usize>,
    list: Vec<Entry>,
}

impl Entries {
    fn position(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// `upsertEntry`: whether the entry is new or its level rose. Flags are sticky; a source of the same name is replaced.
    fn upsert(&mut self, name: &str, bump: Bump, reason: Reason, flags: &Flags, source: Option<Source>) -> bool {
        if let Some(position) = self.position(name) {
            let entry = &mut self.list[position];
            let before = entry.bump;

            entry.bump = entry.bump.max(bump);

            if !entry.reasons.contains(&reason) {
                entry.reasons.push(reason);
            }

            entry.is_dependency_bump |= flags.dependency;
            entry.is_group_bump |= flags.group;
            entry.is_cascade_bump |= flags.cascade;

            if let Some(source) = source {
                match entry.sources.iter_mut().find(|existing| existing.name == source.name) {
                    Some(existing) => *existing = source,
                    None => entry.sources.push(source),
                }
            }

            return entry.bump != before;
        }

        self.index.insert(name.to_owned(), self.list.len());
        self.list.push(Entry {
            bump,
            is_cascade_bump: flags.cascade,
            is_dependency_bump: flags.dependency,
            is_group_bump: flags.group,
            name: name.to_owned(),
            proactive_seen: false,
            reasons: vec![reason],
            sources: source.into_iter().collect(),
        });

        true
    }
}

/// `expandGroupGlobs`: literal names as they are, globs as the workspace names they match, without repeats.
fn expand_globs(patterns: &[String], graph: &Graph) -> Result<Vec<String>, HandOver> {
    let mut out: Vec<String> = Vec::new();

    for pattern in patterns {
        if !glob::has_meta(pattern) {
            if !out.contains(pattern) {
                out.push(pattern.clone());
            }

            continue;
        }

        for package in graph.packages() {
            if glob::matches(pattern, &package.name)? && !out.contains(&package.name) {
                out.push(package.name.clone());
            }
        }
    }

    Ok(out)
}

/// A version cached for the level an entry had is stale once the entry is raised; a `releaseAs` pin is the operator's version whatever the level.
fn drop_stale_version(versions: &mut HashMap<String, String>, pins: &HashSet<String>, name: &str) {
    if !pins.contains(name) {
        versions.remove(name);
    }
}

/// The mutable state of one assembly.
struct Run<'a> {
    change_files: &'a [ChangeFile],
    config: &'a PlanConfig,
    devdep_fanout: Vec<(String, Vec<String>)>,
    entries: Entries,
    graph: &'a Graph,
    options: &'a Options,
    /// The names whose version a `releaseAs` pin fixed: raising their level does not change it.
    pins: HashSet<String>,
    versions: HashMap<String, String>,
    warnings: Vec<String>,
}

impl Run<'_> {
    /// `options.currentVersions?.get(name) ?? pkg.version`.
    fn current_version(&self, name: &str) -> String {
        self.options
            .current_versions
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.graph.package(name).map(|package| package.version.clone()).unwrap_or_default())
    }

    fn compute_version(&self, name: &str, bump: Bump) -> Result<String, HandOver> {
        bump_version(&BumpInput {
            bump,
            bump_minor_pre_major: self.options.bump_minor_pre_major,
            bump_patch_for_minor_pre_major: self.options.bump_patch_for_minor_pre_major,
            current: &self.current_version(name),
            prerelease: self.options.prerelease.as_deref(),
        })
    }

    /// The post-bump version of the entry at `position`, computed on first use and cached.
    fn ensure_version(&mut self, position: usize) -> Result<String, HandOver> {
        let name = self.entries.list[position].name.clone();

        if let Some(cached) = self.versions.get(&name) {
            return Ok(cached.clone());
        }

        let computed = self.compute_version(&name, self.entries.list[position].bump)?;

        self.versions.insert(name, computed.clone());

        Ok(computed)
    }

    fn resolve_rule(&self, dependent: &str, kind: Kind) -> Option<Rule> {
        if let Some(rule) = self
            .options
            .per_package
            .get(dependent)
            .and_then(|config| config.dependency_bump_rules.as_ref())
            .and_then(|rules| rules.get(kind))
        {
            return rule;
        }

        if let Some(rule) = self.config.dependency_bump_rules.get(kind) {
            return rule;
        }

        match kind {
            Kind::Dependencies => Some(Rule { bump_as: BumpAs::Level(Bump::Patch), trigger: Bump::Patch }),
            Kind::DevDependencies => None,
            Kind::OptionalDependencies => Some(Rule { bump_as: BumpAs::Level(Bump::Patch), trigger: Bump::Minor }),
            Kind::PeerDependencies => Some(Rule { bump_as: BumpAs::Match, trigger: Bump::Major }),
        }
    }

    fn dev_cascade_fires(&self, source: &str) -> bool {
        match &self.config.bump_dev_dependencies {
            DevDependencies::All => true,
            DevDependencies::Only(names) => names.iter().any(|name| name == source),
            DevDependencies::Off => false,
        }
    }

    fn phase_a(&mut self) -> Result<bool, HandOver> {
        let mut changed = false;
        let mut position = 0;

        while position < self.entries.list.len() {
            let name = self.entries.list[position].name.clone();
            let Some(package_position) = self.graph.position(&name) else {
                position += 1;

                continue;
            };

            let new_version = match self.versions.get(&name) {
                Some(cached) => cached.clone(),
                None => self.compute_version(&name, self.entries.list[position].bump)?,
            };

            self.versions.insert(name.clone(), new_version.clone());

            for dependent in self.graph.dependents_at(package_position) {
                if dependent.kind == Kind::DevDependencies {
                    if !self.dev_cascade_fires(&name) {
                        continue;
                    }

                    let source = Source {
                        bump_type: self.entries.list[position].bump,
                        name: name.clone(),
                        new_version: new_version.clone(),
                    };
                    let flags = Flags { dependency: true, ..Flags::default() };

                    if self.entries.upsert(
                        &dependent.name,
                        Bump::Patch,
                        Reason::DevDependencyBumped,
                        &flags,
                        Some(source),
                    ) {
                        changed = true;
                        self.versions.remove(&dependent.name);
                    }

                    if self.config.bump_dev_dependencies == DevDependencies::All {
                        match self.devdep_fanout.iter_mut().find(|(source, _)| *source == name) {
                            Some((_, set)) => {
                                if !set.contains(&dependent.name) {
                                    set.push(dependent.name.clone());
                                }
                            }
                            None => self.devdep_fanout.push((name.clone(), vec![dependent.name.clone()])),
                        }
                    }

                    continue;
                }

                // `workspace:*` and `catalog:` are always satisfied: the publish step rewrites them.
                let Some(cleaned) = clean_range(&dependent.range) else {
                    continue;
                };

                if satisfies_range(&new_version, &cleaned)? {
                    continue;
                }

                let (propagated, reason) = if dependent.kind == Kind::PeerDependencies {
                    let own = self.entries.list[position].bump;
                    let propagated = if own == Bump::None { Bump::Patch } else { own };

                    if cleaned.starts_with("^0.") && propagated != Bump::Patch {
                        self.warnings.push(format!(
                            "^0.x peer dep \"{name}\" → \"{}\" produced a {} bump. Consider widening the range manually.",
                            dependent.name,
                            propagated.as_str()
                        ));
                    }

                    (propagated, Reason::PeerDepMatch)
                } else {
                    (Bump::Patch, Reason::DependencyOutOfRange)
                };

                let source = Source {
                    bump_type: self.entries.list[position].bump,
                    name: name.clone(),
                    new_version: new_version.clone(),
                };
                let flags = Flags { dependency: true, ..Flags::default() };

                if self.entries.upsert(&dependent.name, propagated, reason, &flags, Some(source)) {
                    changed = true;
                    self.versions.remove(&dependent.name);
                }
            }

            position += 1;
        }

        Ok(changed)
    }

    fn phase_b(&mut self) -> Result<bool, HandOver> {
        let mut changed = false;

        for group in &self.config.fixed {
            let expanded = expand_globs(group, self.graph)?;
            let planned: Vec<&String> = expanded.iter().filter(|name| self.entries.position(name).is_some()).collect();

            if planned.is_empty() {
                continue;
            }

            let level = planned.iter().fold(Bump::None, |level, name| {
                level.max(self.entries.list[self.entries.position(name).unwrap_or_default()].bump)
            });

            for name in &expanded {
                if !self.graph.is_internal(name) {
                    continue;
                }

                let flags = Flags { group: true, ..Flags::default() };

                if self.entries.upsert(name, level, Reason::FixedGroup, &flags, None) {
                    changed = true;
                    drop_stale_version(&mut self.versions, &self.pins, name);
                }
            }
        }

        for group in &self.config.linked {
            let expanded = expand_globs(group, self.graph)?;
            let planned: Vec<&String> = expanded.iter().filter(|name| self.entries.position(name).is_some()).collect();

            if planned.is_empty() {
                continue;
            }

            let level = planned.iter().fold(Bump::None, |level, name| {
                level.max(self.entries.list[self.entries.position(name).unwrap_or_default()].bump)
            });

            for name in planned {
                let flags = Flags { group: true, ..Flags::default() };

                if self.entries.upsert(name, level, Reason::LinkedGroup, &flags, None) {
                    changed = true;
                    drop_stale_version(&mut self.versions, &self.pins, name);
                }
            }
        }

        Ok(changed)
    }

    fn phase_c(&mut self) -> Result<bool, HandOver> {
        let mut changed = false;
        let mode = self.config.update_internal_dependencies;

        // C1: the `cascade` block of a change file.
        for file in self.change_files {
            let Payload::Nested { cascade: Some(cascade), package, .. } = &file.payload else {
                continue;
            };
            let Some(source_position) = self.entries.position(package) else {
                continue;
            };

            let source_name = self.entries.list[source_position].name.clone();
            let source_version = match self.versions.get(&source_name) {
                Some(cached) => cached.clone(),
                None => self.compute_version(&source_name, self.entries.list[source_position].bump)?,
            };

            self.versions.insert(source_name.clone(), source_version.clone());

            for (pattern, level) in cascade {
                for target in expand_globs(std::slice::from_ref(pattern), self.graph)? {
                    if !self.graph.is_internal(&target) {
                        continue;
                    }

                    let source = Source {
                        bump_type: self.entries.list[source_position].bump,
                        name: source_name.clone(),
                        new_version: source_version.clone(),
                    };
                    let flags = Flags { cascade: true, ..Flags::default() };

                    if self.entries.upsert(&target, *level, Reason::Cascade, &flags, Some(source)) {
                        changed = true;
                        drop_stale_version(&mut self.versions, &self.pins, &target);
                    }
                }
            }
        }

        // C2: the `cascadeTo` rules of the source package's config.
        let mut position = 0;

        while position < self.entries.list.len() {
            let name = self.entries.list[position].name.clone();

            if let Some(cascade_to) = self.options.per_package.get(&name).and_then(|config| config.cascade_to.as_ref())
            {
                for (pattern, rule) in cascade_to {
                    if self.entries.list[position].bump < rule.trigger {
                        continue;
                    }

                    let propagated = match rule.bump_as {
                        BumpAs::Match => self.entries.list[position].bump,
                        BumpAs::Level(level) => level,
                    };
                    let source_version = self.ensure_version(position)?;

                    for target in expand_globs(std::slice::from_ref(pattern), self.graph)? {
                        if !self.graph.is_internal(&target) {
                            continue;
                        }

                        let source = Source {
                            bump_type: self.entries.list[position].bump,
                            name: name.clone(),
                            new_version: source_version.clone(),
                        };
                        let flags = Flags { cascade: true, ..Flags::default() };

                        if self.entries.upsert(&target, propagated, Reason::CascadeTo, &flags, Some(source)) {
                            changed = true;
                            drop_stale_version(&mut self.versions, &self.pins, &target);
                        }
                    }
                }
            }

            position += 1;
        }

        // C3: the dependency bump rules, unless the mode keeps to out-of-range fixes.
        if mode == UpdateInternalDependencies::OutOfRange {
            return Ok(changed);
        }

        let mut position = 0;

        while position < self.entries.list.len() {
            if self.entries.list[position].proactive_seen {
                position += 1;

                continue;
            }

            if mode == UpdateInternalDependencies::Minor && self.entries.list[position].bump < Bump::Minor {
                position += 1;

                continue;
            }

            let name = self.entries.list[position].name.clone();
            let stale = self.entries.list[position].bump;

            if let Some(package_position) = self.graph.position(&name) {
                for dependent in self.graph.dependents_at(package_position) {
                    let Some(rule) = self.resolve_rule(&dependent.name, dependent.kind) else {
                        continue;
                    };

                    if stale < rule.trigger {
                        continue;
                    }

                    let propagated = match rule.bump_as {
                        BumpAs::Match => stale,
                        BumpAs::Level(level) => level,
                    };

                    if propagated == Bump::None {
                        continue;
                    }

                    let source_version = self.ensure_version(position)?;
                    let source = Source {
                        bump_type: self.entries.list[position].bump,
                        name: name.clone(),
                        new_version: source_version,
                    };
                    let flags = Flags { dependency: true, ..Flags::default() };

                    if self.entries.upsert(&dependent.name, propagated, Reason::DependencyBumped, &flags, Some(source))
                    {
                        changed = true;
                        drop_stale_version(&mut self.versions, &self.pins, &dependent.name);
                    }
                }
            }

            self.entries.list[position].proactive_seen = true;
            position += 1;
        }

        Ok(changed)
    }
}

/// `collectExplicitBumps`: the highest level per package over all change files, in first-seen order.
fn collect_explicit_bumps(files: &[ChangeFile]) -> Vec<(String, Bump)> {
    let mut out: Vec<(String, Bump)> = Vec::new();

    let mut note = |name: &str, level: Bump| match out.iter_mut().find(|(existing, _)| existing == name) {
        Some((_, existing)) => {
            if level > *existing {
                *existing = level;
            }
        }
        None => out.push((name.to_owned(), level)),
    };

    for file in files {
        match &file.payload {
            Payload::Bumps(bumps) => {
                for (name, level) in bumps {
                    note(name, *level);
                }
            }
            Payload::Nested { bump, package, .. } => note(package, *bump),
        }
    }

    out
}

/// `findChangeFilesFor`.
fn files_for<'a>(name: &str, files: &'a [ChangeFile]) -> Vec<&'a ChangeFile> {
    files
        .iter()
        .filter(|file| match &file.payload {
            Payload::Bumps(bumps) => bumps.iter().any(|(candidate, _)| candidate == name),
            Payload::Nested { package, .. } => package == name,
        })
        .collect()
}

/// A key or name the plan cannot order the way JavaScript would: integer-like keys list first in a JS object.
fn check_keys(input: &Input) -> Result<(), HandOver> {
    let blocks = input
        .packages
        .iter()
        .flat_map(|package| KINDS.iter().flat_map(|kind| package.block(*kind).iter().map(|(name, _)| name.as_str())));
    let bumps = input.change_files.iter().flat_map(|file| -> Vec<&str> {
        match &file.payload {
            Payload::Bumps(bumps) => bumps.iter().map(|(name, _)| name.as_str()).collect(),
            Payload::Nested { cascade, .. } => cascade.iter().flatten().map(|(glob, _)| glob.as_str()).collect(),
        }
    });
    let cascades = input
        .options
        .per_package
        .values()
        .flat_map(|config| config.cascade_to.iter().flatten().map(|(glob, _)| glob.as_str()));

    if blocks.chain(bumps).chain(cascades).any(is_integer_key) {
        return Err(HandOver::IntegerKey);
    }

    Ok(())
}

/// Hand over anything the engine does not reproduce before computing: a replay file, a package name outside printable
/// ASCII (the sort is the root collation of printable ASCII), a key JavaScript would reorder.
fn validate(input: &Input) -> Result<(), HandOver> {
    let replay = input.change_files.iter().any(|file| matches!(file.payload, Payload::Nested { replay: true, .. }));

    if replay {
        return Err(HandOver::Replay);
    }

    if input.packages.iter().any(|package| !package.name.bytes().all(|byte| (0x20..=0x7e).contains(&byte))) {
        return Err(HandOver::NonAscii);
    }

    check_keys(input)
}

/// `assembleReleasePlan`, for a locale whose `localeCompare` the caller has checked is the root collation.
pub(crate) fn assemble_unchecked(input: &Input) -> Result<Plan, HandOver> {
    validate(input)?;

    let graph = Graph::new(input.packages.clone())?;
    let mut run = Run {
        change_files: &input.change_files,
        config: &input.config,
        devdep_fanout: Vec::new(),
        entries: Entries::default(),
        graph: &graph,
        options: &input.options,
        pins: HashSet::new(),
        versions: HashMap::new(),
        warnings: Vec::new(),
    };

    // Seed: explicit bumps.
    for (name, level) in collect_explicit_bumps(&input.change_files) {
        if !graph.is_internal(&name) {
            run.warnings.push(format!("Change file references non-workspace package \"{name}\" — ignored."));

            continue;
        }

        // `none` is acknowledged but does not produce a direct bump.
        if level == Bump::None {
            continue;
        }

        run.entries.upsert(&name, level, Reason::Explicit, &Flags::default(), None);
    }

    // Seed: packages that consume a catalog entry that moved.
    for consumer in &input.options.catalog_consumers {
        if !graph.is_internal(&consumer.package_name) {
            continue;
        }

        let source = Source {
            bump_type: Bump::Patch,
            name: format!("catalog:{}/{}", consumer.catalog, consumer.dep),
            new_version: consumer.new_version.clone().unwrap_or_default(),
        };
        let flags = Flags { dependency: true, ..Flags::default() };

        run.entries.upsert(&consumer.package_name, Bump::Patch, Reason::CatalogChanged, &flags, Some(source));
    }

    // `releaseAs` pins are resolved before the loop, so dependents see the pinned version.
    let mut release_as: HashMap<String, String> = HashMap::new();

    for entry in &run.entries.list {
        if entry.bump == Bump::None {
            continue;
        }

        let mut pins: Vec<&str> = Vec::new();

        for file in files_for(&entry.name, &input.change_files) {
            if let Payload::Nested { release_as: Some(version), .. } = &file.payload {
                if !pins.contains(&version.as_str()) {
                    pins.push(version);
                }
            }
        }

        if pins.len() > 1 {
            return Err(HandOver::ConflictingReleaseAs);
        }

        if let Some(pin) = pins.first().filter(|pin| !pin.is_empty()) {
            release_as.insert(entry.name.clone(), (*pin).to_owned());
            run.pins.insert(entry.name.clone());
            run.versions.insert(entry.name.clone(), (*pin).to_owned());
        }
    }

    for iteration in 0..MAX_ITERATIONS {
        let a = run.phase_a()?;
        let b = run.phase_b()?;
        let c = run.phase_c()?;

        if !a && !b && !c {
            break;
        }

        if iteration == MAX_ITERATIONS - 1 {
            run.warnings.push(format!(
                "Release plan did not converge after {MAX_ITERATIONS} iterations — releasing the current best plan. This usually indicates a config bug (cyclic cascade?)."
            ));
        }
    }

    for (source, dependents) in &run.devdep_fanout {
        if dependents.len() > DEVDEP_FANOUT_WARN_THRESHOLD {
            run.warnings.push(format!(
                "bumpDevDependencies: true triggered {} patch-cascades to distinct dependents from a single devdep bump ({source}). Consider scoping with the array form ['only', 'these', 'sources'].",
                dependents.len()
            ));
        }
    }

    let mut releases = Vec::new();

    for entry in &run.entries.list {
        if entry.bump == Bump::None {
            continue;
        }

        let Some(package) = graph.package(&entry.name) else {
            continue;
        };

        let resolved_current =
            input.options.current_versions.get(&entry.name).cloned().unwrap_or_else(|| package.version.clone());
        let new_version = match release_as.get(&entry.name).or_else(|| run.versions.get(&entry.name)) {
            Some(version) => version.clone(),
            None => bump_version(&BumpInput {
                bump: entry.bump,
                bump_minor_pre_major: input.options.bump_minor_pre_major,
                bump_patch_for_minor_pre_major: input.options.bump_patch_for_minor_pre_major,
                current: &resolved_current,
                prerelease: input.options.prerelease.as_deref(),
            })?,
        };

        releases.push(Release {
            bump: entry.bump,
            change_files: files_for(&entry.name, &input.change_files)
                .into_iter()
                .map(|file| file.path.clone())
                .collect(),
            is_cascade_bump: entry.is_cascade_bump,
            is_dependency_bump: entry.is_dependency_bump,
            is_group_bump: entry.is_group_bump,
            name: entry.name.clone(),
            new_version,
            old_version: resolved_current,
            reasons: entry.reasons.clone(),
            sources: entry.sources.clone(),
        });
    }

    releases.sort_by(|a, b| collate(&a.name, &b.name));

    Ok(Plan {
        consumed_change_files: input.change_files.iter().map(|file| file.path.clone()).collect(),
        releases,
        warnings: run.warnings,
    })
}

/// `assembleReleasePlan`, answered only under the collation it reproduces.
pub(crate) fn assemble_release_plan(input: &Input) -> Result<Plan, HandOver> {
    if !root_collation() {
        return Err(HandOver::Locale);
    }

    assemble_unchecked(input)
}
