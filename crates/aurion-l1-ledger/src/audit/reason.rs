//! `Reason`: the text an act that needs one carries (D-149).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::LedgerError;

/// Why an act was done. It is built only from text with something in it, so an
/// argument struct that holds a `Reason` cannot be deserialised from an empty
/// text: the refusal is `ReasonRequired`, before any handler runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reason(String);

impl Reason {
    /// Builds a reason from text, trimmed; empty text is `ReasonRequired`.
    pub fn new(text: impl Into<String>) -> Result<Reason, LedgerError> {
        let text = text.into();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            Err(LedgerError::ReasonRequired)
        } else {
            Ok(Reason(trimmed.to_owned()))
        }
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Serialize for Reason {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Reason {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Reason::new(text).map_err(|_| serde::de::Error::custom("ReasonRequired"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_has_something_in_it() {
        assert_eq!(Reason::new("  ").expect_err("empty").code(), "ReasonRequired");
        assert_eq!(Reason::new("").expect_err("empty").code(), "ReasonRequired");
        assert_eq!(Reason::new(" year end ").expect("a reason").as_str(), "year end");
        let error = serde_json::from_str::<Reason>("\"\"").expect_err("empty");
        assert!(error.to_string().contains("ReasonRequired"));
    }
}
