//! L4 `import`: the opening trial balance CSV (S12, D-61).
//!
//! A person names the columns of a trial balance file; this module reads the file under
//! that mapping into an `OpeningBalanceInput` for `l2.documents`. It guesses nothing: the
//! account is the account code, a contact is named by its exact name, and a mapping,
//! a date format or a decimal separator that is not declared is not assumed. Amounts are
//! never computed here: the text of a cell is cleaned of its grouping and handed to the
//! kernel's parser. A row that cannot be read is listed with its reason, and a file with
//! any such row stores nothing.

use std::collections::BTreeSet;

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{self, AccountFlag, ChartFilter};
use aurion_l1_ledger::posting::IdempotencyKey;
use aurion_l2_subledger::documents::{
    self, BalanceSide, ContactState, OpeningBalanceInput, OpeningLineInput,
};
use aurion_l2_subledger::matching::RowError;
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};

use crate::commands::CommandError;
use crate::import::{
    DateFormat, DecimalSeparator, ImportMode, cell, clean_number, magnitude, other, parse_csv,
    read_date,
};
use crate::permissions::Session;

/// Where the amount is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum BalanceColumns {
    /// One column holding a signed number: positive is a debit, negative is a credit.
    Signed {
        /// The column, from 0.
        column: u32,
    },
    /// Two columns, debit and credit, each a number whose magnitude is the amount; at most
    /// one of the two is not zero in a row.
    DebitCredit {
        /// The debit column, from 0.
        debit: u32,
        /// The credit column, from 0.
        credit: u32,
    },
}

/// The columns, date format and decimal separator of a trial balance file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialBalanceMapping {
    /// Whether the first row is a header to skip.
    pub has_header: bool,
    /// The account code column, from 0.
    pub account_column: u32,
    /// The amount column or columns.
    pub amount: BalanceColumns,
    /// The description column, from 0, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_column: Option<u32>,
    /// The contact name column, from 0; needed when the file has receivable or payable lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_column: Option<u32>,
    /// The reference column, from 0, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_column: Option<u32>,
    /// The due date column, from 0, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date_column: Option<u32>,
    /// How due dates are written.
    pub date_format: DateFormat,
    /// How amounts are written.
    pub decimal_separator: DecimalSeparator,
}

/// What a person asks of `import_opening_balances`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialBalanceCsvImport {
    /// The file.
    pub file_path: String,
    /// How to read it.
    pub mapping: TrialBalanceMapping,
    /// The day the book opens: the accounting date of the document.
    pub date: Date,
    /// The narrative of the document; a default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrative: Option<String>,
    /// Preview or Commit.
    pub mode: ImportMode,
    /// On a Commit, the digest its preview returned; refused with `PreviewStale` when the
    /// file or the mapping now give other lines (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_digest: Option<String>,
}

/// The arguments of the command: the request and the key of a Commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportOpeningBalancesArgs {
    /// The file, the mapping, the date and the mode.
    pub import: TrialBalanceCsvImport,
    /// The key of this posting call; a repeated key returns the first receipt.
    pub idempotency_key: IdempotencyKey,
}

/// What an opening balance import reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpeningImportResult {
    /// How many lines the file gives; a row whose amounts are all zero is not a line.
    pub lines: u64,
    /// How many rows were skipped for having no balance.
    pub skipped_zero: u64,
    /// The sum of the debits, written by the kernel; absent while a row has an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debit_total: Option<MoneyText>,
    /// The sum of the credits, written by the kernel; absent while a row has an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_total: Option<MoneyText>,
    /// Whether the debits equal the credits; the file is posted only when they do.
    pub balanced: bool,
    /// Whether the book holds a live opening balance already; Post is then refused with
    /// `OpeningAlreadyPosted` until that one is reversed (AC13).
    #[serde(default)]
    pub opening_exists: bool,
    /// The name of the entity the book belongs to, for the person to confirm before Post.
    #[serde(default)]
    pub entity_name: String,
    /// How many documents of the book are dated before the opening date (AC13).
    #[serde(default)]
    pub earlier_documents: u64,
    /// The rows that could not be read.
    pub errors: Vec<RowError>,
    /// The posted document, after a Commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<aurion_l1_ledger::posting::CommitReceipt>,
    /// The digest of exactly the lines the document would carry (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// The columns a mapping names, which must be distinct.
fn columns(mapping: &TrialBalanceMapping) -> Vec<u32> {
    let mut named = vec![mapping.account_column];
    named.extend(mapping.description_column);
    named.extend(mapping.contact_column);
    named.extend(mapping.reference_column);
    named.extend(mapping.due_date_column);
    match mapping.amount {
        BalanceColumns::Signed { column } => named.push(column),
        BalanceColumns::DebitCredit { debit, credit } => {
            named.push(debit);
            named.push(credit);
        }
    }
    named
}

/// One cell trimmed, `None` when it is missing or empty.
fn filled(row: &[String], column: Option<u32>) -> Option<&str> {
    column
        .and_then(|column| cell(row, column))
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The side and the positive amount text of one row, `None` for a row with no balance, or
/// the error code of the row.
fn read_balance(
    row: &[String],
    mapping: &TrialBalanceMapping,
    currency: &str,
) -> Result<Option<(BalanceSide, MoneyText)>, &'static str> {
    let number = |column: u32| -> Result<Option<(String, bool)>, &'static str> {
        let text = clean_number(cell(row, column).ok_or("ColumnMissing")?, mapping.decimal_separator);
        if text.is_empty() {
            return Ok(None);
        }
        let parsed = aurion_money::parse(&MoneyText {
            text: text.clone(),
            currency: currency.to_owned(),
        })
        .map_err(|_| "AmountUnparseable")?;
        Ok(Some((text, parsed.minor == 0)))
    };
    let (side, text) = match mapping.amount {
        BalanceColumns::Signed { column } => match number(column)? {
            None => return Err("AmountUnparseable"),
            Some((_, true)) => return Ok(None),
            Some((text, false)) if text.starts_with('-') => (BalanceSide::Credit, text),
            Some((text, false)) => (BalanceSide::Debit, text),
        },
        BalanceColumns::DebitCredit { debit, credit } => {
            let (debit, credit) = (number(debit)?, number(credit)?);
            let not_zero = |value: &Option<(String, bool)>| {
                value
                    .as_ref()
                    .filter(|(_, zero)| !zero)
                    .map(|(text, _)| text.clone())
            };
            if debit.is_none() && credit.is_none() {
                return Err("AmountUnparseable");
            }
            match (not_zero(&debit), not_zero(&credit)) {
                (Some(_), Some(_)) => return Err("AmountUnparseable"),
                (Some(text), None) => (BalanceSide::Debit, text),
                (None, Some(text)) => (BalanceSide::Credit, text),
                (None, None) => return Ok(None),
            }
        }
    };
    Ok(Some((
        side,
        MoneyText {
            text: magnitude(&text).to_owned(),
            currency: currency.to_owned(),
        },
    )))
}

/// What reading a file gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningRead {
    /// The lines of the file as an input for L2.
    pub input: OpeningBalanceInput,
    /// The rows that could not be read.
    pub errors: Vec<RowError>,
    /// The rows skipped for having no balance.
    pub skipped_zero: u64,
}

/// Reads the rows of a file under a mapping. Pure reading: nothing is stored.
///
/// Errors: `CsvUnreadable` for a file that cannot be read as text or has an unclosed
/// quote; `MappingInvalid` for columns that are not distinct. Row errors, which do not
/// fail the call: `ColumnMissing`, `UnknownAccount`, `AccountInactive`, `AmountUnparseable`,
/// `ContactMissing`, `ContactUnknown`, `DateUnparseable`, `NotAnOpenItemAccount`.
pub fn read_opening(
    session: &Session,
    request: &TrialBalanceCsvImport,
) -> Result<OpeningRead, CommandError> {
    let mapping = &request.mapping;
    let named = columns(mapping);
    let distinct: BTreeSet<u32> = named.iter().copied().collect();
    if distinct.len() != named.len() {
        return Err(other("MappingInvalid"));
    }
    let bytes = std::fs::read(&request.file_path).map_err(|_| other("CsvUnreadable"))?;
    let text = String::from_utf8(bytes).map_err(|_| other("CsvUnreadable"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut rows = parse_csv(text)?;
    if mapping.has_header && !rows.is_empty() {
        rows.remove(0);
    }
    let currency = chart::book(session.connection())?
        .base_currency
        .alpha3()
        .to_owned();
    let accounts = chart::list_accounts(session.connection(), &ChartFilter::default())?;
    let contacts = documents::list_contacts(session.connection())?;

    let mut lines = Vec::new();
    let mut errors = Vec::new();
    let mut skipped_zero = 0_u64;
    for (index, row) in rows.iter().enumerate() {
        let number = u64::try_from(index + 1).unwrap_or(u64::MAX);
        let mut fail = |code: &str| {
            errors.push(RowError {
                row: number,
                error: code.to_owned(),
            });
        };
        let Some(code) = cell(row, mapping.account_column).map(str::trim) else {
            fail("ColumnMissing");
            continue;
        };
        let Some(account) = accounts.iter().find(|account| account.code == code) else {
            fail("UnknownAccount");
            continue;
        };
        if !account.active {
            fail("AccountInactive");
            continue;
        }
        let (side, amount) = match read_balance(row, mapping, &currency) {
            Ok(Some(balance)) => balance,
            Ok(None) => {
                skipped_zero += 1;
                continue;
            }
            Err(code) => {
                fail(code);
                continue;
            }
        };
        let contact_name = filled(row, mapping.contact_column);
        let reference = filled(row, mapping.reference_column).map(str::to_owned);
        let due_cell = filled(row, mapping.due_date_column);
        let controlled = account.flags.contains(&AccountFlag::ControlAr)
            || account.flags.contains(&AccountFlag::ControlAp);
        let (contact_id, due_date) = if controlled {
            let Some(name) = contact_name else {
                fail("ContactMissing");
                continue;
            };
            let mut named_so = contacts
                .iter()
                .filter(|contact| contact.name == name && contact.state == ContactState::Active);
            let (Some(contact), None) = (named_so.next(), named_so.next()) else {
                fail("ContactUnknown");
                continue;
            };
            let due_date = match due_cell {
                None => None,
                Some(text) => match read_date(text, mapping.date_format) {
                    Some(date) => Some(date),
                    None => {
                        fail("DateUnparseable");
                        continue;
                    }
                },
            };
            (Some(contact.contact_id), due_date)
        } else if contact_name.is_some() || reference.is_some() || due_cell.is_some() {
            fail("NotAnOpenItemAccount");
            continue;
        } else {
            (None, None)
        };
        lines.push(OpeningLineInput {
            account_id: account.account_id,
            side,
            amount,
            description: filled(row, mapping.description_column)
                .unwrap_or_default()
                .to_owned(),
            contact_id,
            reference,
            due_date,
        });
    }
    Ok(OpeningRead {
        input: OpeningBalanceInput {
            date: request.date,
            narrative: request
                .narrative
                .clone()
                .unwrap_or_else(|| "Opening balances".to_owned()),
            lines,
        },
        errors,
        skipped_zero,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping() -> TrialBalanceMapping {
        TrialBalanceMapping {
            has_header: true,
            account_column: 0,
            amount: BalanceColumns::DebitCredit { debit: 2, credit: 3 },
            description_column: Some(1),
            contact_column: Some(4),
            reference_column: Some(5),
            due_date_column: Some(6),
            date_format: DateFormat::Iso,
            decimal_separator: DecimalSeparator::Point,
        }
    }

    fn balance(row: &[&str], mapping: &TrialBalanceMapping) -> Result<Option<(BalanceSide, String)>, &'static str> {
        let cells: Vec<String> = row.iter().map(|text| (*text).to_owned()).collect();
        read_balance(&cells, mapping, "GBP").map(|found| found.map(|(side, money)| (side, money.text)))
    }

    #[test]
    fn debit_and_credit_columns_give_a_side_and_a_magnitude() {
        let mapped = mapping();
        assert_eq!(
            balance(&["1000", "Bank", "1,200.50", "", "", "", ""], &mapped),
            Ok(Some((BalanceSide::Debit, "1200.50".to_owned())))
        );
        assert_eq!(
            balance(&["2000", "Loan", "", "-300.00", "", "", ""], &mapped),
            Ok(Some((BalanceSide::Credit, "300.00".to_owned())))
        );
        assert_eq!(
            balance(&["3000", "Zero", "0.00", "0.00", "", "", ""], &mapped),
            Ok(None),
            "a row with no balance is skipped"
        );
        assert_eq!(
            balance(&["3000", "Both", "5.00", "5.00", "", "", ""], &mapped),
            Err("AmountUnparseable")
        );
        assert_eq!(
            balance(&["3000", "None", "", "", "", "", ""], &mapped),
            Err("AmountUnparseable")
        );
    }

    #[test]
    fn a_signed_column_reads_positive_as_debit() {
        let mut mapped = mapping();
        mapped.amount = BalanceColumns::Signed { column: 2 };
        mapped.decimal_separator = DecimalSeparator::Comma;
        assert_eq!(
            balance(&["1000", "Bank", "1.234,50"], &mapped),
            Ok(Some((BalanceSide::Debit, "1234.50".to_owned())))
        );
        assert_eq!(
            balance(&["2000", "Loan", "-12,00"], &mapped),
            Ok(Some((BalanceSide::Credit, "12.00".to_owned())))
        );
        assert_eq!(balance(&["2000", "Loan", "abc"], &mapped), Err("AmountUnparseable"));
        assert_eq!(balance(&["2000", "Loan"], &mapped), Err("ColumnMissing"));
    }

    #[test]
    fn named_columns_must_be_distinct() {
        let mut mapped = mapping();
        assert_eq!(columns(&mapped).len(), 7);
        mapped.reference_column = Some(1);
        let named = columns(&mapped);
        let distinct: BTreeSet<u32> = named.iter().copied().collect();
        assert_ne!(distinct.len(), named.len());
    }
}
