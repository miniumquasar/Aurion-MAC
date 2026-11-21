//! The ids of L2 records: opaque, decimal text from 1 upward on the channel.

macro_rules! l2_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i64);

        impl $name {
            /// The id as the integer that is stored.
            #[must_use]
            pub fn raw(self) -> i64 {
                self.0
            }

            /// The id of a stored row.
            #[must_use]
            pub fn from_row(raw: i64) -> Self {
                $name(raw)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = aurion_l1_ledger::LedgerError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
                match text.parse::<i64>() {
                    Ok(value) if digits && value >= 1 && !text.starts_with('0') => Ok($name(value)),
                    _ => Err(aurion_l1_ledger::LedgerError::ShapeInvalid),
                }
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
                text.parse().map_err(|_| serde::de::Error::custom("an id is decimal text from 1 upward"))
            }
        }
    };
}

l2_id!(
    /// A contact.
    ContactId
);
l2_id!(
    /// A manual tax code.
    TaxCodeId
);
l2_id!(
    /// A document draft.
    DraftId
);
l2_id!(
    /// An allocation row (S06).
    AllocationId
);
l2_id!(
    /// A statement line (S07).
    StatementLineId
);
l2_id!(
    /// A match row (S07).
    MatchId
);
l2_id!(
    /// A reconciliation (S07).
    ReconciliationId
);
l2_id!(
    /// An import batch (S07).
    ImportBatchId
);
