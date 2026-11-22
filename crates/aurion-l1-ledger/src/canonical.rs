//! Canonical JSON (D-46, D-147): the one text form that digests and audit
//! hashes are taken over.
//!
//! Keys are sorted by their bytes, there is no whitespace, a field whose
//! value is absent is left out, amounts and ids are text, and the only
//! numbers are whole. The writer is this module's own, so the form cannot
//! move with a library or with a build feature.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sha2::{Digest, Sha256};

/// A value with exactly one canonical text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Canonical {
    /// Text, written as a JSON string.
    Text(String),
    /// A whole number, written as a JSON integer.
    Integer(i64),
    /// A truth value.
    Flag(bool),
    /// A list, in the order given.
    List(Vec<Canonical>),
    /// An object; its keys are written in byte order.
    Object(BTreeMap<String, Canonical>),
}

/// An object under construction. `set_optional` leaves an absent field out,
/// which is how canonical JSON treats NULL.
#[derive(Debug, Default)]
pub(crate) struct ObjectBuilder {
    fields: BTreeMap<String, Canonical>,
}

impl ObjectBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Sets a field. A key set twice keeps the later value.
    pub(crate) fn set(mut self, key: &str, value: Canonical) -> Self {
        self.fields.insert(key.to_owned(), value);
        self
    }

    /// Sets a text field.
    pub(crate) fn text(self, key: &str, value: impl Into<String>) -> Self {
        self.set(key, Canonical::Text(value.into()))
    }

    /// Sets a text field when there is a value, and nothing otherwise.
    pub(crate) fn optional_text(self, key: &str, value: Option<impl Into<String>>) -> Self {
        match value {
            Some(value) => self.text(key, value),
            None => self,
        }
    }

    /// Sets a whole-number field.
    pub(crate) fn integer(self, key: &str, value: i64) -> Self {
        self.set(key, Canonical::Integer(value))
    }

    /// Sets a whole-number field when there is a value, and nothing otherwise.
    pub(crate) fn optional_integer(self, key: &str, value: Option<i64>) -> Self {
        match value {
            Some(value) => self.integer(key, value),
            None => self,
        }
    }

    /// Sets a truth-value field.
    pub(crate) fn flag(self, key: &str, value: bool) -> Self {
        self.set(key, Canonical::Flag(value))
    }

    /// Sets a truth-value field when there is a value, and nothing
    /// otherwise.
    pub(crate) fn optional_flag(self, key: &str, value: Option<bool>) -> Self {
        match value {
            Some(value) => self.flag(key, value),
            None => self,
        }
    }

    pub(crate) fn build(self) -> Canonical {
        Canonical::Object(self.fields)
    }
}

impl Canonical {
    /// The canonical text of the value.
    pub(crate) fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// SHA-256 of the canonical text, as lowercase hex.
    pub(crate) fn digest(&self) -> String {
        sha256_hex(self.to_text().as_bytes())
    }

    fn write(&self, out: &mut String) {
        match self {
            Canonical::Text(text) => write_string(text, out),
            Canonical::Integer(value) => {
                let _ = write!(out, "{value}");
            }
            Canonical::Flag(true) => out.push_str("true"),
            Canonical::Flag(false) => out.push_str("false"),
            Canonical::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Canonical::Object(fields) => {
                out.push('{');
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_string(key, out);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// Writes `text` as a JSON string: the quote and the backslash are escaped,
/// the control characters below U+0020 are written as their two-letter
/// escape where JSON has one and as `\u00xx` (lowercase hex) otherwise, and
/// every other character is written as itself.
fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{09}' => out.push_str("\\t"),
            '\u{0a}' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0d}' => out.push_str("\\r"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// SHA-256 of `bytes`, as 64 lowercase hex digits.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_sorted_and_nothing_is_padded() {
        let value = ObjectBuilder::new()
            .text("utc", "2030-01-05T09:00:00Z")
            .integer("seq", 1)
            .text("action", "DOCUMENT_POSTED")
            .set(
                "actor",
                ObjectBuilder::new()
                    .text("user_id", "1")
                    .text("kind", "human")
                    .build(),
            )
            .build();
        assert_eq!(
            value.to_text(),
            r#"{"action":"DOCUMENT_POSTED","actor":{"kind":"human","user_id":"1"},"seq":1,"utc":"2030-01-05T09:00:00Z"}"#
        );
    }

    #[test]
    fn an_absent_field_is_left_out() {
        let none: Option<&str> = None;
        let value = ObjectBuilder::new()
            .text("code", "6000")
            .optional_text("alt_name", none)
            .optional_text("control_kind", Some("tax"))
            .optional_flag("guardrails_clear", None)
            .flag("active", true)
            .build();
        assert_eq!(
            value.to_text(),
            r#"{"active":true,"code":"6000","control_kind":"tax"}"#
        );
    }

    #[test]
    fn lists_keep_their_order_and_numbers_are_whole() {
        let value = Canonical::List(vec![
            Canonical::Integer(-5),
            Canonical::Integer(0),
            Canonical::Text("-500000".to_owned()),
            Canonical::Flag(false),
            Canonical::List(Vec::new()),
            ObjectBuilder::new().build(),
        ]);
        assert_eq!(value.to_text(), r#"[-5,0,"-500000",false,[],{}]"#);
    }

    #[test]
    fn text_is_escaped_the_one_way() {
        let value = Canonical::Text("a\"b\\c\n\t\r\u{08}\u{0c}\u{01}\u{1f} é £ 日本".to_owned());
        assert_eq!(
            value.to_text(),
            "\"a\\\"b\\\\c\\n\\t\\r\\b\\f\\u0001\\u001f é £ 日本\""
        );
        // The slash and the characters from U+007F upward are not escaped.
        assert_eq!(
            Canonical::Text("/\u{7f}\u{2028}".to_owned()).to_text(),
            "\"/\u{7f}\u{2028}\""
        );
    }

    #[test]
    fn keys_sort_by_their_bytes() {
        let value = ObjectBuilder::new()
            .integer("b", 2)
            .integer("B", 1)
            .integer("a_b", 4)
            .integer("a", 3)
            .integer("aa", 5)
            .build();
        assert_eq!(value.to_text(), r#"{"B":1,"a":3,"a_b":4,"aa":5,"b":2}"#);
    }

    #[test]
    fn the_digest_is_sha256_of_the_canonical_text() {
        // Published SHA-256 test vectors: the empty message and "abc".
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // An empty object is the two characters "{}".
        assert_eq!(ObjectBuilder::new().build().digest(), sha256_hex(b"{}"));
    }
}
