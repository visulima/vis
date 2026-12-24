//! What the two readers of a prek config produce: the part of what `@visulima/yaml` and `smol-toml` return that the
//! migration looks at, with JavaScript's types kept apart.

use crate::migrate::Declined;

/// A parsed value. A number is kept as a number only: its value is never needed, because the migration does not carry a
/// number into any file and hands the run to Node wherever one would matter.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Null,
    Bool(bool),
    Num,
    Str(String),
    Seq(Vec<Value>),
    /// The pairs in file order. Keys are unique: a reader that meets a duplicate hands the file to Node, which rejects it.
    Map(Vec<(String, Value)>),
}

impl Value {
    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Map(pairs) => pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    /// JavaScript truthiness. A number's is not known, so the run is Node's.
    pub(super) fn truthy(value: Option<&Value>) -> Result<bool, Declined> {
        match value {
            None | Some(Self::Null | Self::Bool(false)) => Ok(false),
            Some(Self::Bool(true) | Self::Seq(_) | Self::Map(_)) => Ok(true),
            Some(Self::Str(text)) => Ok(!text.is_empty()),
            Some(Self::Num) => Err("a number where the migration tests truthiness"),
        }
    }

    /// The text of a field read with `??` and used as a string: absent and `null` are `None`, anything but text is Node's.
    pub(super) fn text(value: Option<&Value>) -> Result<Option<&str>, Declined> {
        match value {
            None | Some(Self::Null) => Ok(None),
            Some(Self::Str(text)) => Ok(Some(text)),
            Some(_) => Err("a field that is not text where the migration reads text"),
        }
    }

    /// A field read for its truthiness and then used as text (`raw.name`, `raw.entry`, `raw.files`): `None` when it is
    /// falsy, the text when it is a non-empty string, and Node's when it is truthy but not text.
    pub(super) fn text_if_truthy(value: Option<&Value>) -> Result<Option<&str>, Declined> {
        match value {
            None | Some(Self::Null | Self::Bool(false)) => Ok(None),
            Some(Self::Str(text)) if text.is_empty() => Ok(None),
            Some(Self::Str(text)) => Ok(Some(text)),
            Some(_) => Err("a field that is not text where the migration reads text"),
        }
    }

    /// A list of text (`types`, `stages`, `args`): absent and `null` are empty, a sequence of text is its items.
    pub(super) fn texts(value: Option<&Value>) -> Result<Vec<&str>, Declined> {
        match value {
            None | Some(Self::Null) => Ok(Vec::new()),
            Some(Self::Seq(items)) => items
                .iter()
                .map(|item| match item {
                    Self::Str(text) => Ok(text.as_str()),
                    _ => Err("a list item that is not text"),
                })
                .collect(),
            Some(_) => Err("a field that is not a list where the migration reads a list"),
        }
    }

    /// The items of a list the migration loops over (`repos`, `hooks`): absent and `null` are empty, a sequence is its items,
    /// and anything else is Node's (it loops over a string's characters, or throws on a mapping).
    pub(super) fn items(value: Option<&Value>) -> Result<&[Value], Declined> {
        match value {
            None | Some(Self::Null) => Ok(&[]),
            Some(Self::Seq(items)) => Ok(items),
            Some(_) => Err("a field that is not a list where the migration loops"),
        }
    }

    /// The JSON a corpus entry records for a value (see `serialise` in `scripts/hook-migrate-prek-corpus.ts`); every number is
    /// `{ "$num": "*" }`.
    #[cfg(test)]
    pub(super) fn to_json(&self) -> serde_json::Value {
        use serde_json::{json, Map};

        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => json!(value),
            Self::Num => json!({ "$num": "*" }),
            Self::Str(text) => json!(text),
            Self::Seq(items) => serde_json::Value::Array(items.iter().map(Self::to_json).collect()),
            Self::Map(pairs) => {
                let map: Map<String, serde_json::Value> =
                    pairs.iter().map(|(name, value)| (name.clone(), value.to_json())).collect();

                json!({ "$map": map })
            }
        }
    }
}

/// Only printable ASCII, the line feed, and characters from `U+00A1` up that are neither a space, a line or paragraph
/// separator, nor the byte order mark and the non-characters. Everything else is where the readers of YAML differ.
pub(super) fn check_characters(text: &str) -> Result<(), Declined> {
    for character in text.chars() {
        let allowed = match character {
            '\n' | ' '..='~' => true,
            '\u{A1}'..='\u{FFFD}' => {
                !character.is_whitespace() && !matches!(character, '\u{FEFF}' | '\u{2028}' | '\u{2029}' | '\u{85}')
            }
            '\u{10000}'..='\u{10FFFF}' => true,
            _ => false,
        };

        if !allowed {
            return Err("a character the reader leaves to Node (a tab, a control character, an unusual space)");
        }
    }

    Ok(())
}
