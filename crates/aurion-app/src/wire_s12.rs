//! The wire forms of the S12 commands: tracking categories and values, and the opening
//! trial balance import.
//!
//! Every id, date and amount is text and every figure the UI shows is written by the
//! kernel, so the UI does no arithmetic on money (INV-A04). Column numbers are counted
//! from 1 as in a spreadsheet, as text.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{
    TrackingCategory, TrackingCategoryId, TrackingInput, TrackingValueId,
};
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l4_practice::commands::args::{ListTrackingArgs, SaveTrackingArgs};
use aurion_l4_practice::import::{DateFormat, DecimalSeparator, ImportMode};
use aurion_l4_practice::import_opening::{
    BalanceColumns, ImportOpeningBalancesArgs, OpeningImportResult, TrialBalanceCsvImport,
    TrialBalanceMapping,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::{CommandFailure, CommitReceiptRecord};
use crate::wire_bank::{
    DateFormatKind, DecimalSeparatorKind, ImportModeKind, RowErrorRecord, by_name, column,
    counter, optional_column, parse,
};

fn failure() -> CommandFailure {
    CommandFailure::shape_invalid()
}

fn optional_id<T: std::str::FromStr>(text: &Option<String>) -> Result<Option<T>, CommandFailure> {
    text.as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(parse)
        .transpose()
}

/// A tracking category or one of its values, created or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum SaveTrackingRequest {
    /// A tracking category.
    Category {
        /// The category to change; absent to create one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        category_id: Option<String>,
        /// The category name.
        name: String,
        /// Whether the category accepts new values and codings.
        active: bool,
    },
    /// A value of a tracking category.
    Value {
        /// The value to change; absent to create one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        value_id: Option<String>,
        /// The category the value belongs to.
        category_id: String,
        /// The value name.
        name: String,
        /// Whether the value can be put on a line.
        active: bool,
    },
}

impl SaveTrackingRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<SaveTrackingArgs, CommandFailure> {
        let tracking = match self {
            SaveTrackingRequest::Category {
                category_id,
                name,
                active,
            } => TrackingInput::Category {
                category_id: optional_id::<TrackingCategoryId>(&category_id)?,
                name,
                active,
            },
            SaveTrackingRequest::Value {
                value_id,
                category_id,
                name,
                active,
            } => TrackingInput::Value {
                value_id: optional_id::<TrackingValueId>(&value_id)?,
                category_id: parse::<TrackingCategoryId>(&category_id)?,
                name,
                active,
            },
        };
        Ok(SaveTrackingArgs { tracking })
    }
}

/// The arguments of `list_tracking`: none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ListTrackingRequest {}

impl ListTrackingRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> ListTrackingArgs {
        ListTrackingArgs {}
    }
}

/// A tracking value as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackingValueRecord {
    /// The value's id.
    pub value_id: String,
    /// The value name.
    pub name: String,
    /// Whether the value can be put on a line.
    pub active: bool,
}

/// A tracking category as it is now, with its values in name order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TrackingCategoryRecord {
    /// The category's id.
    pub category_id: String,
    /// The category name.
    pub name: String,
    /// Whether the category accepts new values and codings.
    pub active: bool,
    /// The values.
    pub values: Vec<TrackingValueRecord>,
}

impl From<TrackingCategory> for TrackingCategoryRecord {
    fn from(category: TrackingCategory) -> Self {
        TrackingCategoryRecord {
            category_id: category.category_id.to_string(),
            name: category.name,
            active: category.active,
            values: category
                .values
                .into_iter()
                .map(|value| TrackingValueRecord {
                    value_id: value.value_id.to_string(),
                    name: value.name,
                    active: value.active,
                })
                .collect(),
        }
    }
}

/// One signed amount column, or a debit and a credit column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BalanceKind {
    /// One signed column: positive is a debit, negative a credit.
    Signed,
    /// Two columns, debit and credit.
    DebitCredit,
}

/// The columns, date format and decimal separator of a trial balance file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TrialBalanceMappingRequest {
    /// Whether the first row is a header.
    pub has_header: bool,
    /// The account code column, from 1, as text.
    pub account_column: String,
    /// The description column, from 1, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub description_column: Option<String>,
    /// The contact name column, from 1, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub contact_column: Option<String>,
    /// The reference column, from 1, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_column: Option<String>,
    /// The due date column, from 1, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub due_date_column: Option<String>,
    /// How due dates are written.
    pub date_format: DateFormatKind,
    /// How amounts are written.
    pub decimal_separator: DecimalSeparatorKind,
    /// One signed column, or two.
    pub amount_kind: BalanceKind,
    /// The signed amount column, from 1 (`signed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub signed_column: Option<String>,
    /// The debit column, from 1 (`debit_credit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub debit_column: Option<String>,
    /// The credit column, from 1 (`debit_credit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub credit_column: Option<String>,
}

impl TrialBalanceMappingRequest {
    fn into_mapping(self) -> Result<TrialBalanceMapping, CommandFailure> {
        let amount = match self.amount_kind {
            BalanceKind::Signed => BalanceColumns::Signed {
                column: optional_column(&self.signed_column)?.ok_or_else(failure)?,
            },
            BalanceKind::DebitCredit => BalanceColumns::DebitCredit {
                debit: optional_column(&self.debit_column)?.ok_or_else(failure)?,
                credit: optional_column(&self.credit_column)?.ok_or_else(failure)?,
            },
        };
        Ok(TrialBalanceMapping {
            has_header: self.has_header,
            account_column: column(&self.account_column)?,
            amount,
            description_column: optional_column(&self.description_column)?,
            contact_column: optional_column(&self.contact_column)?,
            reference_column: optional_column(&self.reference_column)?,
            due_date_column: optional_column(&self.due_date_column)?,
            date_format: by_name::<_, DateFormat>(&self.date_format)?,
            decimal_separator: by_name::<_, DecimalSeparator>(&self.decimal_separator)?,
        })
    }
}

/// The arguments of `import_opening_balances`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ImportOpeningBalancesRequest {
    /// The file.
    pub file_path: String,
    /// How to read it.
    pub mapping: TrialBalanceMappingRequest,
    /// The day the book opens, as `YYYY-MM-DD`.
    pub date: String,
    /// The narrative of the document; a default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub narrative: Option<String>,
    /// Preview or Commit.
    pub mode: ImportModeKind,
    /// The key of a Commit; a repeated key returns the first receipt.
    pub idempotency_key: String,
    /// On a Commit, the digest its preview returned (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview_digest: Option<String>,
}

impl ImportOpeningBalancesRequest {
    /// The L4 argument struct.
    pub fn into_args(self) -> Result<ImportOpeningBalancesArgs, CommandFailure> {
        Ok(ImportOpeningBalancesArgs {
            import: TrialBalanceCsvImport {
                file_path: self.file_path,
                mapping: self.mapping.into_mapping()?,
                date: parse::<Date>(&self.date)?,
                narrative: self.narrative,
                mode: by_name::<_, ImportMode>(&self.mode)?,
                preview_digest: self.preview_digest,
            },
            idempotency_key: IdempotencyKey::new(self.idempotency_key).map_err(|_| failure())?,
        })
    }
}

/// What an opening balance import reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpeningImportRecord {
    /// How many lines the file gives.
    pub lines: u32,
    /// How many rows were skipped for having no balance.
    pub skipped_zero: u32,
    /// The sum of the debits, written by the kernel; absent while a row has an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub debit_total: Option<String>,
    /// The sum of the credits, written by the kernel; absent while a row has an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub credit_total: Option<String>,
    /// Whether the debits equal the credits.
    pub balanced: bool,
    /// Whether the book holds a live opening balance already; Post is then refused.
    pub opening_exists: bool,
    /// The name of the entity the book belongs to, for the person to confirm.
    pub entity_name: String,
    /// How many documents of the book are dated before the opening date.
    pub earlier_documents: u32,
    /// The rows that could not be read.
    pub errors: Vec<RowErrorRecord>,
    /// The posted document, after a Commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub document: Option<CommitReceiptRecord>,
    /// The digest of exactly the lines the document would carry, for the Commit to name (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub digest: Option<String>,
}

impl TryFrom<OpeningImportResult> for OpeningImportRecord {
    type Error = CommandFailure;

    fn try_from(result: OpeningImportResult) -> Result<Self, CommandFailure> {
        Ok(OpeningImportRecord {
            lines: counter(result.lines)?,
            skipped_zero: counter(result.skipped_zero)?,
            debit_total: result.debit_total.map(|amount| amount.text),
            credit_total: result.credit_total.map(|amount| amount.text),
            balanced: result.balanced,
            opening_exists: result.opening_exists,
            entity_name: result.entity_name,
            earlier_documents: counter(result.earlier_documents)?,
            errors: result
                .errors
                .into_iter()
                .map(|error| {
                    Ok(RowErrorRecord {
                        row: counter(error.row)?,
                        error: error.error,
                    })
                })
                .collect::<Result<Vec<_>, CommandFailure>>()?,
            document: result.document.map(TryInto::try_into).transpose()?,
            digest: result.digest,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn mapping() -> TrialBalanceMappingRequest {
        TrialBalanceMappingRequest {
            has_header: true,
            account_column: "1".to_owned(),
            description_column: Some("2".to_owned()),
            contact_column: Some("5".to_owned()),
            reference_column: None,
            due_date_column: None,
            date_format: DateFormatKind::Iso,
            decimal_separator: DecimalSeparatorKind::Point,
            amount_kind: BalanceKind::DebitCredit,
            signed_column: None,
            debit_column: Some("3".to_owned()),
            credit_column: Some("4".to_owned()),
        }
    }

    fn coding_request(tracking: serde_json::Value) -> crate::wire_bank::CodeStatementLineRequest {
        serde_json::from_value(json!({
            "line_id": "1",
            "account_id": "7",
            "tax_code_id": "2",
            "narrative": "office",
            "tracking": tracking,
            "idempotency_key": "k-1",
        }))
        .expect("a coding request")
    }

    #[test]
    fn a_coding_request_carries_its_tracking_values_and_a_bad_id_is_shape_invalid() {
        let args = coding_request(json!(["3", "5"])).into_args().expect("converts");
        let coding = serde_json::to_value(&args.coding).expect("serialises");
        assert_eq!(coding["tracking"], json!(["3", "5"]));
        let none = coding_request(json!([])).into_args().expect("converts");
        assert!(
            serde_json::to_value(&none.coding)
                .expect("serialises")
                .get("tracking")
                .is_none()
        );
        assert!(coding_request(json!(["x"])).into_args().is_err());
        // A request that omits the field reads as no tracking.
        let omitted: crate::wire_bank::CodeStatementLineRequest = serde_json::from_value(json!({
            "line_id": "1",
            "account_id": "7",
            "tax_code_id": "2",
            "narrative": "",
            "idempotency_key": "k-2",
        }))
        .expect("a request without tracking");
        assert!(omitted.tracking.is_empty());
    }

    #[test]
    fn a_tracking_request_is_the_l4_struct_and_a_bad_id_is_shape_invalid() {
        let args = SaveTrackingRequest::Value {
            value_id: None,
            category_id: "2".to_owned(),
            name: "North".to_owned(),
            active: true,
        }
        .into_args()
        .expect("converts");
        assert_eq!(
            serde_json::to_value(&args).expect("serialises"),
            json!({"tracking": {"kind": "value", "category_id": "2", "name": "North", "active": true}})
        );
        let bad = SaveTrackingRequest::Category {
            category_id: Some("x".to_owned()),
            name: "Region".to_owned(),
            active: true,
        }
        .into_args()
        .expect_err("refused");
        assert_eq!(bad.code, "ShapeInvalid");
    }

    #[test]
    fn an_import_request_counts_columns_from_one_and_needs_the_columns_of_its_kind() {
        let request = ImportOpeningBalancesRequest {
            preview_digest: None,
            file_path: "tb.csv".to_owned(),
            mapping: mapping(),
            date: "2030-01-01".to_owned(),
            narrative: None,
            mode: ImportModeKind::Preview,
            idempotency_key: "k-1".to_owned(),
        };
        let args = request.clone().into_args().expect("converts");
        assert_eq!(args.import.mapping.account_column, 0);
        assert_eq!(
            args.import.mapping.amount,
            BalanceColumns::DebitCredit { debit: 2, credit: 3 }
        );
        let mut without = request.clone();
        without.mapping.credit_column = None;
        assert_eq!(without.into_args().expect_err("refused").code, "ShapeInvalid");
        let mut late = request;
        late.date = "2030-13-01".to_owned();
        assert_eq!(late.into_args().expect_err("refused").code, "ShapeInvalid");
    }
}
