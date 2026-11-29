//! What the documents of `vis audit` are built from: a JSON tree written the way `JSON.stringify(value, undefined, 2)`
//! writes it, and the SHA-1 behind the GitLab finding ids.

use crate::js::{json_number, json_string};

/// A JSON value with the key order of the TypeScript object literal it stands for.
pub(super) enum J {
    Arr(Vec<J>),
    Obj(Vec<(&'static str, J)>),
    /// A value already written as JSON: a number, `null`.
    Raw(String),
    Str(String),
}

impl J {
    pub(super) fn s(text: impl Into<String>) -> Self {
        Self::Str(text.into())
    }

    pub(super) fn int(value: usize) -> Self {
        Self::Raw(value.to_string())
    }

    /// `JSON.stringify` of a number: `null` for one that is not finite.
    pub(super) fn num(value: f64) -> Self {
        Self::Raw(json_number(value))
    }

    pub(super) fn null() -> Self {
        Self::Raw("null".to_owned())
    }

    pub(super) fn strings<'a>(items: impl IntoIterator<Item = &'a String>) -> Self {
        Self::Arr(items.into_iter().map(Self::s).collect())
    }

    /// `JSON.stringify(self, undefined, 2)` and a line feed.
    pub(super) fn document(&self) -> String {
        let mut out = String::new();

        self.write(0, &mut out);
        out.push('\n');
        out
    }

    fn write(&self, depth: usize, out: &mut String) {
        let pad = |level: usize| "  ".repeat(level);

        match self {
            Self::Raw(text) => out.push_str(text),
            Self::Str(text) => out.push_str(&json_string(text)),
            Self::Arr(items) if items.is_empty() => out.push_str("[]"),
            Self::Obj(fields) if fields.is_empty() => out.push_str("{}"),
            Self::Arr(items) => {
                out.push_str("[\n");

                for (index, item) in items.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    item.write(depth + 1, out);
                    out.push_str(if index + 1 == items.len() { "\n" } else { ",\n" });
                }

                out.push_str(&pad(depth));
                out.push(']');
            }
            Self::Obj(fields) => {
                out.push_str("{\n");

                for (index, (key, value)) in fields.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    out.push_str(&json_string(key));
                    out.push_str(": ");
                    value.write(depth + 1, out);
                    out.push_str(if index + 1 == fields.len() { "\n" } else { ",\n" });
                }

                out.push_str(&pad(depth));
                out.push('}');
            }
        }
    }
}

/// SHA-1 of `bytes` (RFC 3174), which RFC 4122 names for version 5 UUIDs. Not a security boundary: it only has to
/// give the same 20 bytes as the `createHash("sha1")` of the GitLab emitter.
pub(super) fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let mut message = bytes.to_vec();
    let bits = (bytes.len() as u64).wrapping_mul(8);

    message.push(0x80);

    while message.len() % 64 != 56 {
        message.push(0);
    }

    message.extend_from_slice(&bits.to_be_bytes());

    for block in message.as_chunks::<64>().0 {
        let mut words = [0_u32; 80];

        for (slot, word) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }

        for index in 16..80 {
            words[index] = (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = state;

        for (index, word) in words.iter().enumerate() {
            let (mix, constant) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let next = a.rotate_left(5).wrapping_add(mix).wrapping_add(e).wrapping_add(constant).wrapping_add(*word);

            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }

        for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(value);
        }
    }

    let mut digest = [0_u8; 20];

    for (chunk, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }

    digest
}

/// `uuidV5(name)` of the GitLab emitter: the OID namespace of RFC 4122, then the SHA-1 of the name with the version and
/// variant bits set.
pub(super) fn uuid_v5(name: &str) -> String {
    const NAMESPACE_OID: [u8; 16] =
        [0x6b, 0xa7, 0xb8, 0x12, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8];

    let mut input = NAMESPACE_OID.to_vec();

    input.extend_from_slice(name.as_bytes());

    let mut bytes = sha1(&input);

    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;

    let hex: String = bytes[..16].iter().map(|byte| format!("{byte:02x}")).collect();

    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sha1_gives_the_digests_of_the_standard() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(hex(&sha1(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    }

    #[test]
    fn a_uuid_has_the_version_and_variant_bits() {
        let id = uuid_v5("vis-audit|CVE-1|a@1.0.0");

        assert_eq!(id.len(), 36);
        assert_eq!(id.as_bytes()[14], b'5');
        assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn the_tree_is_written_like_json_stringify_with_two_spaces() {
        let tree = J::Obj(vec![
            ("a", J::Arr(vec![])),
            ("b", J::Obj(vec![])),
            ("c", J::Arr(vec![J::s("x\"y"), J::int(2), J::null()])),
            ("d", J::Obj(vec![("e", J::num(2.5))])),
        ]);

        assert_eq!(
            tree.document(),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    \"x\\\"y\",\n    2,\n    null\n  ],\n  \"d\": {\n    \"e\": 2.5\n  }\n}\n"
        );
    }
}
