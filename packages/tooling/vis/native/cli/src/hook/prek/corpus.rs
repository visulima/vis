//! Replays `tests/fixtures/hook-migrate-prek-corpus.json` against the two readers and the conversion.
//!
//! `__tests__/native/hook-migrate-prek-corpus.test.ts` records the corpus from the built Node CLI: for every input, what
//! `@visulima/yaml` or `smol-toml` made of the text (`parsed`), and what the command printed and wrote. Two things are held
//! here:
//!
//! - a reader never takes what Node's parser rejects, and when it takes a text it makes the same data of it (numbers are
//!   compared as numbers only: their value is never carried into a file);
//! - an input the corpus marks `native` is read and converted by this crate, with no hand-over.
//!
//! What the whole command writes is compared by `hook-migrate-prek-parity.test.ts` with the binary itself.

use std::path::Path;

use serde_json::Value as Json;

use super::convert::convert;
use super::{config_of, toml, yaml};

fn corpus() -> Vec<Json> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hook-migrate-prek-corpus.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("the corpus is there")).expect("the corpus is JSON")
}

/// The bytes of the config of an entry.
fn content(entry: &Json) -> Vec<u8> {
    if let Some(text) = entry["text"].as_str() {
        return text.as_bytes().to_vec();
    }

    if let Some(hex) = entry["hex"].as_str() {
        return (0..hex.len()).step_by(2).map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex")).collect();
    }

    let repeat = &entry["repeat"];

    if repeat.is_object() {
        let part = |key: &str| repeat[key].as_str().expect("a repeat part").to_owned();
        let times = repeat["times"].as_u64().expect("a repeat count") as usize;

        return format!("{}{}{}", part("head"), part("unit").repeat(times), part("tail")).into_bytes();
    }

    Vec::new()
}

/// Every number is `{ "$num": "*" }`: the corpus keeps the value Node's parser gave, and this crate keeps none.
fn without_numbers(value: &Json) -> Json {
    match value {
        Json::Object(map) if map.len() == 1 && map.contains_key("$num") => serde_json::json!({ "$num": "*" }),
        Json::Object(map) => Json::Object(map.iter().map(|(key, item)| (key.clone(), without_numbers(item))).collect()),
        Json::Array(items) => Json::Array(items.iter().map(without_numbers).collect()),
        other => other.clone(),
    }
}

#[test]
fn the_readers_agree_with_the_parsers_of_node() {
    let mut native = Vec::new();
    let mut handed = Vec::new();
    let mut wrong = Vec::new();
    let mut compared = 0;
    let mut rejected = 0;

    for entry in corpus() {
        let name = entry["name"].as_str().expect("a name");
        let file = entry["file"].as_str().unwrap_or(".pre-commit-config.yaml");
        let toml_file = file.ends_with(".toml");
        let bytes = content(&entry);
        // Node decodes bytes that are not UTF-8 with replacement characters; the command reads such a file as Node's.
        let Ok(text) = String::from_utf8(bytes) else {
            assert_eq!(entry["native"], false, "{name}: bytes that are not UTF-8 are Node's");

            continue;
        };
        let read = if toml_file { toml::parse(&text) } else { yaml::parse(&text) };
        let generated = entry["parseOnly"] == true;

        match (&entry["parsed"], &read) {
            (parsed, Ok(value)) if parsed.get("error").is_some() => {
                wrong.push(format!("{name}: Node's parser rejects this text, the reader took it as {value:?}"));
            }
            (parsed, Ok(_)) if parsed.get("large").is_some() => {
                wrong.push(format!("{name}: a text too large to record was taken"));
            }
            (parsed, Ok(value)) if parsed.get("value").is_some() => {
                let expected = without_numbers(&parsed["value"]);

                compared += 1;

                if value.to_json() != expected {
                    wrong.push(format!("{name}: the data differ: {} against {expected}", value.to_json()));
                }
            }
            (parsed, Err(_)) if parsed.get("error").is_some() => rejected += 1,
            _ => {}
        }

        let converted = read.and_then(|value| match config_of(value) {
            Some(config) => convert(&config).map(|_| ()),
            // `Could not parse`: an answer of its own.
            None => Ok(()),
        });

        if generated {
            if converted.is_ok() {
                native.push(name.to_owned());
            }
        } else if entry["native"] == true {
            if let Err(reason) = &converted {
                wrong.push(format!("{name}: expected native, handed over: {reason}"));
            }

            native.push(name.to_owned());
        } else if converted.is_ok() {
            // Handed over by something other than the reader and the conversion (the files and the repository around).
            native.push(format!("{name} (the state around it decides)"));
        } else {
            handed.push(format!("{name}: {}", converted.err().unwrap_or_default()));
        }
    }

    println!(
        "texts the reader took and compared with Node's data: {compared}; texts Node rejects and the reader did too: {rejected}"
    );
    println!("native by the readers and the conversion: {}\nhanded over: {}", native.len(), handed.len());

    for line in &handed {
        println!("  hand-over {line}");
    }

    assert!(wrong.is_empty(), "{} entries disagree:\n{}", wrong.len(), wrong.join("\n"));
}
