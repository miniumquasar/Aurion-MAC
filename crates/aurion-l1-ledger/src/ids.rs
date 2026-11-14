//! Opaque record ids (D-147): assigned from 1 upward per record kind in
//! insertion order, written as decimal text wherever they leave the kernel.

/// The id written as `text`: decimal digits, no sign, no leading zero, from
/// 1 to `i64::MAX`.
pub(crate) fn parse_id(text: &str) -> Option<i64> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Defines an opaque id type: ordered, displayed and serialised as decimal
/// text, read back only from that form.
macro_rules! opaque_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub(crate) i64);

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::LedgerError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                $crate::ids::parse_id(text)
                    .map($name)
                    .ok_or($crate::LedgerError::ShapeInvalid)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(deserializer)?;
                text.parse()
                    .map_err(|_| serde::de::Error::custom("an id is decimal text from 1 upward"))
            }
        }
    };
}

pub(crate) use opaque_id;

#[cfg(test)]
mod tests {
    use super::*;

    opaque_id!(
        /// An id used only by these tests.
        SampleId
    );

    #[test]
    fn an_id_is_decimal_text_from_one_upward() {
        assert_eq!(parse_id("1"), Some(1));
        assert_eq!(parse_id("42"), Some(42));
        assert_eq!(parse_id("9223372036854775807"), Some(i64::MAX));
        for text in [
            "",
            "0",
            "01",
            "-1",
            "+1",
            " 1",
            "1 ",
            "1.0",
            "one",
            "9223372036854775808",
            "١",
        ] {
            assert_eq!(parse_id(text), None, "{text:?}");
        }
    }

    #[test]
    fn an_id_type_shows_and_serialises_as_text() {
        let id: SampleId = "7".parse().expect("an id");
        assert_eq!(id, SampleId(7));
        assert_eq!(id.to_string(), "7");
        assert_eq!(serde_json::to_string(&id).expect("serialises"), "\"7\"");
        let back: SampleId = serde_json::from_str("\"7\"").expect("deserialises");
        assert_eq!(back, id);
        assert!(serde_json::from_str::<SampleId>("7").is_err());
        assert!(serde_json::from_str::<SampleId>("\"07\"").is_err());
        assert_eq!(
            "0".parse::<SampleId>(),
            Err(crate::LedgerError::ShapeInvalid)
        );
    }
}
