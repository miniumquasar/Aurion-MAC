//! The command-channel types of the S00 harness (D-161).
//!
//! Their TypeScript forms in `ui/src/generated/` are written by the `ts-rs`
//! export tests that `cargo test` runs; they are never written by hand.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The request of the `selfcheck` command: a struct with no fields, `{}` on
/// the wire (D-169).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SelfcheckRequest {}

/// The reply of the `selfcheck` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SelfcheckReport {
    /// The value of `app/SLICE`.
    pub slice: String,
    /// One row per invariant, in registry order.
    pub rows: Vec<SelfcheckRow>,
}

/// One row of the report: a registry row plus its status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SelfcheckRow {
    /// The invariant id, `INV-xnn`.
    pub id: String,
    /// The invariant name.
    pub name: String,
    /// The first slice of the invariant, or its gate.
    pub first: String,
    /// Where the result comes from.
    pub kind: InvariantKind,
    /// The result.
    pub status: SelfcheckStatus,
}

/// Where the result of an invariant comes from (D-145).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum InvariantKind {
    /// Selfcheck runs the check function bound to the id.
    Runtime,
    /// Selfcheck reads the result from the report of `cargo xtask check-all`.
    Static,
}

/// The status of one invariant in a selfcheck run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "UPPERCASE")]
#[ts(export)]
pub enum SelfcheckStatus {
    /// Due and passing.
    Pass,
    /// Due and failing, or due with no check bound.
    Fail,
    /// Not due before a later slice or gate.
    Pending,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json<T: serde::Serialize>(value: &T) -> String {
        serde_json::to_string(value).expect("serialises")
    }

    #[test]
    fn the_request_is_an_empty_object_on_the_wire() {
        assert_eq!(json(&SelfcheckRequest {}), "{}");
        let request: SelfcheckRequest = serde_json::from_str("{}").expect("deserialises");
        assert_eq!(request, SelfcheckRequest {});
    }

    #[test]
    fn the_report_has_the_wire_form_of_the_contract_index() {
        let report = SelfcheckReport {
            slice: "S00".to_owned(),
            rows: vec![SelfcheckRow {
                id: "INV-M01".to_owned(),
                name: "money_has_no_float_path".to_owned(),
                first: "S00".to_owned(),
                kind: InvariantKind::Static,
                status: SelfcheckStatus::Pass,
            }],
        };
        let wire = r#"{"slice":"S00","rows":[{"id":"INV-M01","name":"money_has_no_float_path","first":"S00","kind":"static","status":"PASS"}]}"#;
        assert_eq!(json(&report), wire);
        let back: SelfcheckReport = serde_json::from_str(wire).expect("deserialises");
        assert_eq!(back, report);
    }

    #[test]
    fn kinds_and_statuses_have_their_serialised_names() {
        assert_eq!(json(&InvariantKind::Runtime), r#""runtime""#);
        assert_eq!(json(&InvariantKind::Static), r#""static""#);
        assert_eq!(json(&SelfcheckStatus::Pass), r#""PASS""#);
        assert_eq!(json(&SelfcheckStatus::Fail), r#""FAIL""#);
        assert_eq!(json(&SelfcheckStatus::Pending), r#""PENDING""#);
    }
}
