//! The key rule of the `release` block (`release-plan-config.json`, generated from `scripts/release-plan-tables.ts` and
//! checked by `__tests__/native/release-plan-config.test.ts`): each key of `VisReleaseConfig` is in exactly one class.
//!
//! 1. implemented: [`ReleaseSettings::from_value`] reads it, and rejects a value of another type;
//! 2. read by Node and not implemented: set to anything but an inert value it is a hand-over, except in the shapes the
//!    key's `inertIn` names (`skipRegistryLookup`: status, plan, next-version, ci plan; `notStrict`: check without
//!    `--strict`), where Node does not read it;
//! 3. never read by a plan command: ignored.
//!
//! One more exemption is per shape: `release changelog` reads `changelog` itself (it resolves the formatter), so for that
//! shape [`Shape::reads_changelog`] lets any value of the key through and [`ReleaseSettings::changelog`] keeps it; the command
//! decides what it reproduces and hands over the rest.
//!
//! A key in no class (a typo, or one added to the type after the table) is a hand-over too.

use std::collections::BTreeMap;

use serde_json::Value;

use super::channels::ChannelConfig;
use super::graph::KINDS;
use super::plan::{BumpAs, DevDependencies, PlanConfig, Rule, Rules, UpdateInternalDependencies};
use super::{Bump, HandOver};

const CLASSES_JSON: &str = include_str!("../release-plan-config.json");

#[derive(Debug)]
struct NotImplemented {
    inert: Vec<Value>,
    inert_in: Vec<String>,
}

#[derive(Debug)]
struct Classes {
    implemented: Vec<String>,
    never_read: Vec<String>,
    not_implemented: BTreeMap<String, NotImplemented>,
}

fn classes() -> Classes {
    let document: Value = serde_json::from_str(CLASSES_JSON).expect("release-plan-config.json is valid");
    let names = |value: &Value| value.as_object().map(|object| object.keys().cloned().collect()).unwrap_or_default();
    let strings = |value: &Value| {
        value
            .as_array()
            .map(|array| array.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
            .unwrap_or_default()
    };

    Classes {
        implemented: names(&document["implemented"]),
        never_read: strings(&document["neverRead"]),
        not_implemented: document["notImplemented"]
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .map(|(key, entry)| {
                        (
                            key.clone(),
                            NotImplemented {
                                inert: entry["inert"].as_array().cloned().unwrap_or_default(),
                                inert_in: strings(&entry["inertIn"]),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The command shape the keys are checked for.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shape {
    /// `status`, `plan`, `next-version` and `ci plan` force the current-version resolver to `disk`.
    pub(crate) skip_registry_lookup: bool,
    /// `check --strict`, which reads the git diff and the file patterns.
    pub(crate) strict: bool,
    /// `changelog`, which resolves the formatter: the command reads the value itself and hands over what it does not
    /// reproduce, so the key rule lets any value through (and [`ReleaseSettings::changelog`] holds it).
    pub(crate) reads_changelog: bool,
}

/// The classification of one key, for the tests and for a caller that wants to say why it delegates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Implemented,
    NeverRead,
    NotImplemented,
    Unknown,
}

pub(crate) fn class_of(key: &str) -> Class {
    let classes = classes();

    if classes.implemented.iter().any(|name| name == key) {
        Class::Implemented
    } else if classes.not_implemented.contains_key(key) {
        Class::NotImplemented
    } else if classes.never_read.iter().any(|name| name == key) {
        Class::NeverRead
    } else {
        Class::Unknown
    }
}

/// Every key of `release` is in a class, and a class 2 key holds an inert value (or is not read in this shape).
pub(crate) fn check_keys(release: &Value, shape: Shape) -> Result<(), HandOver> {
    let Some(object) = release.as_object() else {
        return Err(HandOver::ConfigValue("release".to_owned()));
    };
    let classes = classes();

    for (key, value) in object {
        if classes.implemented.contains(key) || classes.never_read.contains(key) {
            continue;
        }

        let Some(entry) = classes.not_implemented.get(key) else {
            return Err(HandOver::ConfigKey(key.clone()));
        };

        if key == "changelog" && shape.reads_changelog {
            continue;
        }

        let skipped = (shape.skip_registry_lookup && entry.inert_in.iter().any(|name| name == "skipRegistryLookup"))
            || (!shape.strict && entry.inert_in.iter().any(|name| name == "notStrict"));

        if !skipped && !entry.inert.contains(value) {
            return Err(HandOver::ConfigKey(key.clone()));
        }
    }

    Ok(())
}

/// What the plan commands read from `release`, with Node's defaults for what is not set.
#[derive(Clone, Debug)]
pub(crate) struct ReleaseSettings {
    pub(crate) acknowledge_unstable: bool,
    pub(crate) bump_minor_pre_major: bool,
    pub(crate) bump_patch_for_minor_pre_major: bool,
    /// `changelog` as the config holds it, kept only so the command that renders it can read it: the plan ignores it.
    pub(crate) changelog: Option<Value>,
    pub(crate) changes_dir: String,
    pub(crate) channels: Vec<(String, ChannelConfig)>,
    pub(crate) default_managed: bool,
    pub(crate) ignore: Vec<String>,
    pub(crate) include: Vec<String>,
    pub(crate) plan: PlanConfig,
    pub(crate) private_version: bool,
}

impl Default for ReleaseSettings {
    fn default() -> Self {
        Self {
            acknowledge_unstable: false,
            bump_minor_pre_major: false,
            bump_patch_for_minor_pre_major: false,
            changelog: None,
            changes_dir: ".vis/release".to_owned(),
            channels: Vec::new(),
            default_managed: false,
            ignore: Vec::new(),
            include: Vec::new(),
            plan: PlanConfig::default(),
            private_version: false,
        }
    }
}

fn bad<T>(key: &str) -> Result<T, HandOver> {
    Err(HandOver::ConfigValue(key.to_owned()))
}

fn boolean(key: &str, value: &Value) -> Result<bool, HandOver> {
    value.as_bool().map_or_else(|| bad(key), Ok)
}

fn string(key: &str, value: &Value) -> Result<String, HandOver> {
    value.as_str().map_or_else(|| bad(key), |text| Ok(text.to_owned()))
}

fn strings(key: &str, value: &Value) -> Result<Vec<String>, HandOver> {
    let Some(array) = value.as_array() else {
        return bad(key);
    };

    array.iter().map(|item| string(key, item)).collect()
}

fn groups(key: &str, value: &Value) -> Result<Vec<Vec<String>>, HandOver> {
    let Some(array) = value.as_array() else {
        return bad(key);
    };

    array
        .iter()
        .map(|group| match group {
            Value::Array(_) => strings(key, group),
            Value::Object(object) => object.get("packages").map_or_else(|| bad(key), |packages| strings(key, packages)),
            _ => bad(key),
        })
        .collect()
}

fn rule(key: &str, value: &Value) -> Result<Option<Rule>, HandOver> {
    if value == &Value::Bool(false) {
        return Ok(None);
    }

    let Some(object) = value.as_object() else {
        return bad(key);
    };

    if object.len() != 2 {
        return bad(key);
    }

    let trigger = object.get("trigger").and_then(Value::as_str).and_then(Bump::parse);
    let bump_as = match object.get("bumpAs").and_then(Value::as_str) {
        Some("match") => Some(BumpAs::Match),
        Some(text) => Bump::parse(text).map(BumpAs::Level),
        None => None,
    };

    match (bump_as, trigger) {
        (Some(bump_as), Some(trigger)) => Ok(Some(Rule { bump_as, trigger })),
        _ => bad(key),
    }
}

/// `dependencyBumpRules`: an object whose keys are the four dependency kinds.
pub(crate) fn rules(key: &str, value: &Value) -> Result<Rules, HandOver> {
    let Some(object) = value.as_object() else {
        return bad(key);
    };
    let mut out = Rules::default();

    for (name, entry) in object {
        let Some(position) = KINDS.iter().position(|kind| kind.name() == name) else {
            return bad(key);
        };

        out.0[position] = Some(rule(key, entry)?);
    }

    Ok(out)
}

fn channel(key: &str, value: &Value) -> Result<ChannelConfig, HandOver> {
    let Some(object) = value.as_object() else {
        return bad(key);
    };

    if object.keys().any(|name| !matches!(name.as_str(), "mode" | "prerelease" | "range" | "tag")) {
        return bad(key);
    }

    let optional = |name: &str| object.get(name).map(|item| string(key, item)).transpose();

    Ok(ChannelConfig {
        mode: optional("mode")?,
        prerelease: optional("prerelease")?,
        range: optional("range")?,
        tag: object.get("tag").map_or_else(|| bad(key), |tag| string(key, tag))?,
    })
}

impl ReleaseSettings {
    /// Reads the plan's keys of a literal `release` block. `channels` is an object whose key order a parsed value does
    /// not keep, so a block with more than one channel is a hand-over until the caller supplies them in file order
    /// ([`Self::from_value_in_order`]).
    pub(crate) fn from_value(release: &Value, shape: Shape) -> Result<Self, HandOver> {
        Self::from_value_in_order(release, shape, None)
    }

    /// [`Self::from_value`] with the keys of `channels` in the order the config file lists them, which `resolveChannel`
    /// depends on. A caller that has read the file (the parsed value cannot say) passes them; `None` keeps the
    /// hand-over of a block with several channels.
    pub(crate) fn from_value_in_order(
        release: &Value,
        shape: Shape,
        channel_order: Option<&[String]>,
    ) -> Result<Self, HandOver> {
        check_keys(release, shape)?;

        let mut settings = Self::default();
        let Some(object) = release.as_object() else {
            return bad("release");
        };

        for (key, value) in object {
            match key.as_str() {
                "acknowledgeUnstable" => settings.acknowledge_unstable = boolean(key, value)?,
                "bumpDevDependencies" => {
                    settings.plan.bump_dev_dependencies = match value {
                        Value::Bool(true) => DevDependencies::All,
                        Value::Bool(false) => DevDependencies::Off,
                        _ => DevDependencies::Only(strings(key, value)?),
                    };
                }
                "bumpMinorPreMajor" => settings.bump_minor_pre_major = boolean(key, value)?,
                "bumpPatchForMinorPreMajor" => settings.bump_patch_for_minor_pre_major = boolean(key, value)?,
                "changelog" => settings.changelog = Some(value.clone()),
                "changesDir" => settings.changes_dir = string(key, value)?,
                "channels" => {
                    let Some(channels) = value.as_object() else {
                        return bad(key);
                    };

                    let order: Vec<&String> = match channel_order {
                        Some(order)
                            if order.len() == channels.len()
                                && order.iter().all(|name| channels.contains_key(name)) =>
                        {
                            order.iter().collect()
                        }
                        Some(_) => return Err(HandOver::ChannelOrder),
                        None if channels.len() > 1 => return Err(HandOver::ChannelOrder),
                        None => channels.keys().collect(),
                    };

                    for branch in order {
                        if crate::js::is_index_like(branch) {
                            return Err(HandOver::IntegerKey);
                        }

                        settings.channels.push((branch.clone(), channel(key, &channels[branch])?));
                    }
                }
                "defaultManaged" => settings.default_managed = boolean(key, value)?,
                "dependencyBumpRules" => settings.plan.dependency_bump_rules = rules(key, value)?,
                "fixed" => settings.plan.fixed = groups(key, value)?,
                "ignore" => settings.ignore = strings(key, value)?,
                "include" => settings.include = strings(key, value)?,
                "linked" => settings.plan.linked = groups(key, value)?,
                "privatePackages" => {
                    let Some(object) = value.as_object() else {
                        return bad(key);
                    };

                    if object.keys().any(|name| name != "tag" && name != "version") {
                        return bad(key);
                    }

                    if let Some(version) = object.get("version") {
                        settings.private_version = boolean(key, version)?;
                    }
                }
                "updateInternalDependencies" => {
                    settings.plan.update_internal_dependencies = match value.as_str() {
                        Some("patch") => UpdateInternalDependencies::Patch,
                        Some("minor") => UpdateInternalDependencies::Minor,
                        Some("out-of-range") => UpdateInternalDependencies::OutOfRange,
                        _ => return bad(key),
                    };
                }
                _ => {}
            }
        }

        Ok(settings)
    }
}
