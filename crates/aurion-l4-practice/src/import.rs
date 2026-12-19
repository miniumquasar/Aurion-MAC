//! L4 `import`: the bank CSV (S07, D-59, D-157).
//!
//! A person names the columns of a bank file and its date format; this module
//! reads the file under that mapping and hands the rows to `l2.matching`. It
//! guesses nothing: a mapping, a date format or a sign convention that is not
//! declared is not assumed. Amounts are never computed here: the text of a cell
//! is cleaned of its grouping and handed to the kernel's parser, and a cell the
//! kernel refuses is a row error. Preview lists every row error and stores
//! nothing; Commit with any row error stores nothing.

use std::collections::BTreeSet;
use std::path::Path;

use aurion_l1_ledger::chart::{self, AccountId};
use aurion_l1_ledger::{Date, UtcTimestamp};
use aurion_l2_subledger::matching::{
    self, ImportBatchResult, RowError, StatementLineBatch, StatementLineInput,
};
use aurion_money::{CurrencyCode, Money, MoneyText};
use serde::{Deserialize, Serialize};

use crate::commands::CommandError;
use crate::permissions::Session;

/// How the date column is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `2030-02-07`.
    Iso,
    /// `07/02/2030`, also with `-` or `.` between the parts.
    DayMonthYear,
    /// `02/07/2030`, also with `-` or `.` between the parts.
    MonthDayYear,
}

/// The mark between the whole and the fractional part of an amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecimalSeparator {
    /// `1,234.50`.
    Point,
    /// `1.234,50`.
    Comma,
}

/// What a positive number in a single amount column means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignConvention {
    /// A positive number is money in; a negative one is money out.
    PositiveIsMoneyIn,
    /// A positive number is money out; a negative one is money in.
    PositiveIsMoneyOut,
}

/// Where the amount is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum AmountColumns {
    /// One column holding a signed number.
    Signed {
        /// The column, from 0.
        column: u32,
        /// What its sign means.
        sign: SignConvention,
    },
    /// Two columns, money in and money out, each a number of either sign whose
    /// magnitude is the amount; exactly one of the two is filled in a row.
    InOut {
        /// The money-in column, from 0.
        money_in: u32,
        /// The money-out column, from 0.
        money_out: u32,
    },
}

/// The columns, date format and decimal separator of a bank file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CsvMapping {
    /// Whether the first row is a header to skip.
    pub has_header: bool,
    /// The date column, from 0.
    pub date_column: u32,
    /// How dates are written.
    pub date_format: DateFormat,
    /// The amount column or columns.
    pub amount: AmountColumns,
    /// The description column, from 0.
    pub description_column: u32,
    /// The reference column, from 0, when the file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_column: Option<u32>,
    /// How amounts are written.
    pub decimal_separator: DecimalSeparator,
    /// The running-balance column, from 0, when the file has one. Each row's balance is
    /// checked against the row before and its amount, and a break is reported, never
    /// repaired (C5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_column: Option<u32>,
}

/// The kind of file a person names (C5). It is declared, never guessed from the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    /// Columns read under the mapping.
    #[default]
    Csv,
    /// An OFX or QFX statement, read by its own tags; the mapping is not used.
    Ofx,
    /// A QIF file, read by its field letters; only the mapping's date format and decimal
    /// separator are used, because QIF does not say how its dates and amounts are written.
    Qif,
    /// An ISO 20022 CAMT.053 statement, read by its own tags; the mapping is not used.
    Camt053,
}

/// Whether an import reads or stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Read the file and report; store nothing.
    Preview,
    /// Store the new lines.
    Commit,
}

/// What a person asks of `import_bank_csv`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BankCsvImport {
    /// The file.
    pub file_path: String,
    /// How to read it.
    pub mapping: CsvMapping,
    /// The bank account the lines belong to.
    pub bank_account: AccountId,
    /// Preview or Commit.
    pub mode: ImportMode,
    /// CSV under the mapping, or OFX (C5).
    #[serde(default)]
    pub format: FileFormat,
    /// Control totals from a source independent of the file; absent, completeness is
    /// reported as unverified (AC15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<DeclaredControls>,
    /// On a Commit, the digest its preview returned; the commit is refused with `PreviewStale`
    /// when the file, the mapping or the stored lines now give another (C3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_digest: Option<String>,
}

/// The SHA-256 of a value's JSON, as lowercase hex: the digest a preview returns (C3).
pub(crate) fn digest_of(value: &impl Serialize) -> Result<String, CommandError> {
    use sha2::Digest;
    let text = serde_json::to_vec(value).map_err(|_| other("ShapeInvalid"))?;
    Ok(sha2::Sha256::digest(&text).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Refuses a Commit whose preview's digest differs from the one worked out now (C3).
/// shortcut: a Commit that names no digest is not refused; the screens always send it.
pub(crate) fn check_preview(previewed: Option<&str>, now: &str) -> Result<(), CommandError> {
    match previewed {
        Some(seen) if seen != now => Err(other("PreviewStale")),
        _ => Ok(()),
    }
}

/// Control totals from a source independent of the file, such as the statement page (AC15):
/// the row count, and the money in and the money out as positive decimal texts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredControls {
    /// How many rows the source lists.
    pub rows: u64,
    /// The total of money in.
    pub money_in: String,
    /// The total of money out.
    pub money_out: String,
}

/// What the read lines are checked against (AC15): each difference from the declared
/// controls, or a note that completeness is unverified when none were declared. The flag says
/// whether a declared control differs.
fn controls(
    lines: &[StatementLineInput],
    declared: Option<&DeclaredControls>,
    currency: CurrencyCode,
) -> Result<(Vec<String>, bool), CommandError> {
    let Some(declared) = declared else {
        return Ok((
            vec!["Completeness unverified: no row count or totals from an independent source were declared.".to_owned()],
            false,
        ));
    };
    let minor = |text: &str| {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: currency.alpha3().to_owned(),
        })
        .map(|money| money.minor)
        .map_err(|_| other("AmountUnparseable"))
    };
    let text = |minor: i64| aurion_l2_subledger::documents::money_text(Money { minor, currency }).text;
    let (mut money_in, mut money_out) = (0_i64, 0_i64);
    for line in lines {
        let amount = minor(&line.amount.text)?;
        if amount > 0 {
            money_in += amount;
        } else {
            money_out -= amount;
        }
    }
    let rows = u64::try_from(lines.len()).unwrap_or(u64::MAX);
    let mut findings = Vec::new();
    if rows != declared.rows {
        findings.push(format!("Declared {} rows; the file has {rows}.", declared.rows));
    }
    for (way, declared_text, found) in [("in", &declared.money_in, money_in), ("out", &declared.money_out, money_out)] {
        let expected = minor(declared_text)?;
        if expected != found {
            findings.push(format!("Declared {} money {way}; the file has {}.", text(expected), text(found)));
        }
    }
    let differs = !findings.is_empty();
    if !differs {
        findings.push(format!(
            "Complete against the declared controls: {rows} rows, {} in, {} out.",
            text(money_in),
            text(money_out)
        ));
    }
    Ok((findings, differs))
}

/// C5: each row whose running balance does not follow from the row before and its own amount,
/// as a finding for the person; nothing is repaired. A bank may list its rows newest first,
/// so both orders are tried and the one with fewer breaks is reported.
fn balance_breaks(
    text: &str,
    mapping: &CsvMapping,
    currency: CurrencyCode,
) -> Result<Vec<String>, CommandError> {
    let Some(column) = mapping.balance_column else {
        return Ok(Vec::new());
    };
    let mut rows = parse_csv(text)?;
    if mapping.has_header && !rows.is_empty() {
        rows.remove(0);
    }
    let minor = |text: String| {
        aurion_money::parse(&MoneyText {
            text,
            currency: currency.alpha3().to_owned(),
        })
        .ok()
        .map(|money| money.minor)
    };
    let shown = |minor: i64| aurion_l2_subledger::documents::money_text(Money { minor, currency }).text;
    let read: Vec<(usize, Option<i64>, Option<i64>)> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let balance = cell(row, column)
                .map(|value| clean_number(value, mapping.decimal_separator))
                .and_then(minor);
            (index + 1, balance, read_amount(row, mapping).ok().and_then(minor))
        })
        .collect();
    let check = |order: Vec<&(usize, Option<i64>, Option<i64>)>| {
        let mut findings = Vec::new();
        let mut before: Option<i64> = None;
        for (number, balance, amount) in order {
            let (Some(balance), Some(amount)) = (*balance, *amount) else {
                findings.push(format!("Row {number}: no running balance could be read."));
                before = None;
                continue;
            };
            if let Some(previous) = before
                && previous + amount != balance
            {
                findings.push(format!(
                    "Row {number}: the running balance {} does not follow from {} and the \
                     amount {}; a row may be missing or out of order.",
                    shown(balance),
                    shown(previous),
                    shown(amount)
                ));
            }
            before = Some(balance);
        }
        findings
    };
    let oldest_first = check(read.iter().collect());
    let newest_first = check(read.iter().rev().collect());
    Ok(if newest_first.len() < oldest_first.len() { newest_first } else { oldest_first })
}

pub(crate) fn other(code: &str) -> CommandError {
    CommandError::Other(code.to_owned())
}

/// Splits CSV text into rows of cells: commas separate cells, a cell may be
/// quoted, a doubled quote inside a quoted cell is one quote, and a quoted cell
/// may hold commas and line breaks. Blank rows are dropped.
pub(crate) fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, CommandError> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        if quoted {
            if character == '"' {
                if characters.peek() == Some(&'"') {
                    cell.push('"');
                    characters.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(character);
            }
            continue;
        }
        match character {
            '"' if cell.is_empty() && !was_quoted => {
                quoted = true;
                was_quoted = true;
            }
            ',' => {
                row.push(std::mem::take(&mut cell));
                was_quoted = false;
            }
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                was_quoted = false;
                if row.iter().any(|value| !value.trim().is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            plain => cell.push(plain),
        }
    }
    if quoted {
        return Err(other("CsvUnreadable"));
    }
    row.push(cell);
    if row.iter().any(|value| !value.trim().is_empty()) {
        rows.push(row);
    }
    Ok(rows)
}

/// Reads a date cell under the declared format.
pub(crate) fn read_date(cell: &str, format: DateFormat) -> Option<Date> {
    let text = cell.trim();
    let iso = match format {
        DateFormat::Iso => text.to_owned(),
        DateFormat::DayMonthYear | DateFormat::MonthDayYear => {
            let parts: Vec<&str> = text.split(['/', '-', '.']).collect();
            let [first, second, year] = parts.as_slice() else {
                return None;
            };
            let (day, month) = if format == DateFormat::DayMonthYear {
                (*first, *second)
            } else {
                (*second, *first)
            };
            if year.len() != 4 || day.is_empty() || day.len() > 2 || month.is_empty() || month.len() > 2
            {
                return None;
            }
            format!("{year}-{month:0>2}-{day:0>2}")
        }
    };
    iso.parse::<Date>().ok()
}

/// Cleans the grouping out of a number cell, leaving the text the kernel's parser
/// reads: digits, an optional leading minus and a point.
pub(crate) fn clean_number(cell: &str, separator: DecimalSeparator) -> String {
    let compact: String = cell.chars().filter(|c| !c.is_whitespace()).collect();
    let compact = compact.strip_prefix('+').unwrap_or(&compact).to_owned();
    match separator {
        DecimalSeparator::Point => compact.replace(',', ""),
        DecimalSeparator::Comma => compact.replace('.', "").replace(',', "."),
    }
}

fn flip(text: &str) -> String {
    match text.strip_prefix('-') {
        Some(rest) => rest.to_owned(),
        None => format!("-{text}"),
    }
}

pub(crate) fn magnitude(text: &str) -> &str {
    text.strip_prefix('-').unwrap_or(text)
}

pub(crate) fn cell(row: &[String], column: u32) -> Option<&str> {
    row.get(usize::try_from(column).ok()?).map(String::as_str)
}

/// The signed amount text of one row, or the error code of the row.
fn read_amount(row: &[String], mapping: &CsvMapping) -> Result<String, &'static str> {
    match mapping.amount {
        AmountColumns::Signed { column, sign } => {
            let text = clean_number(
                cell(row, column).ok_or("ColumnMissing")?,
                mapping.decimal_separator,
            );
            if text.is_empty() {
                return Err("AmountUnparseable");
            }
            Ok(match sign {
                SignConvention::PositiveIsMoneyIn => text,
                SignConvention::PositiveIsMoneyOut => flip(&text),
            })
        }
        AmountColumns::InOut {
            money_in,
            money_out,
        } => {
            let incoming = clean_number(
                cell(row, money_in).ok_or("ColumnMissing")?,
                mapping.decimal_separator,
            );
            let outgoing = clean_number(
                cell(row, money_out).ok_or("ColumnMissing")?,
                mapping.decimal_separator,
            );
            match (incoming.is_empty(), outgoing.is_empty()) {
                (false, true) => Ok(magnitude(&incoming).to_owned()),
                (true, false) => Ok(format!("-{}", magnitude(&outgoing))),
                _ => Err("AmountUnparseable"),
            }
        }
    }
}

/// The columns a mapping names, which must be distinct.
fn columns(mapping: &CsvMapping) -> Vec<u32> {
    let mut named = vec![mapping.date_column, mapping.description_column];
    named.extend(mapping.reference_column);
    named.extend(mapping.balance_column);
    match mapping.amount {
        AmountColumns::Signed { column, .. } => named.push(column),
        AmountColumns::InOut {
            money_in,
            money_out,
        } => {
            named.push(money_in);
            named.push(money_out);
        }
    }
    named
}

/// Reads the rows of a file under a mapping: the lines, and the errors of the
/// rows that could not be read.
fn read_rows(
    text: &str,
    mapping: &CsvMapping,
    currency: &str,
) -> Result<(Vec<StatementLineInput>, Vec<RowError>), CommandError> {
    let named = columns(mapping);
    let distinct: BTreeSet<u32> = named.iter().copied().collect();
    if distinct.len() != named.len() {
        return Err(other("MappingInvalid"));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = parse_csv(text)?;
    if mapping.has_header && !rows.is_empty() {
        rows.remove(0);
    }
    let mut lines = Vec::new();
    let mut errors = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let number = u64::try_from(index + 1).unwrap_or(u64::MAX);
        let mut fail = |code: &str| {
            errors.push(RowError {
                row: number,
                error: code.to_owned(),
            });
        };
        let Some(date_cell) = cell(row, mapping.date_column) else {
            fail("ColumnMissing");
            continue;
        };
        let Some(date) = read_date(date_cell, mapping.date_format) else {
            fail("DateUnparseable");
            continue;
        };
        let Some(description) = cell(row, mapping.description_column) else {
            fail("ColumnMissing");
            continue;
        };
        let amount = match read_amount(row, mapping) {
            Ok(text) => MoneyText {
                text,
                currency: currency.to_owned(),
            },
            Err(code) => {
                fail(code);
                continue;
            }
        };
        if aurion_money::parse(&amount).is_err() {
            fail("AmountUnparseable");
            continue;
        }
        let reference = mapping
            .reference_column
            .and_then(|column| cell(row, column))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        lines.push(StatementLineInput {
            date,
            amount,
            description: description.trim().to_owned(),
            reference,
        });
    }
    Ok((lines, errors))
}

/// Reads the transactions of an OFX or QFX statement (C5). Each `<STMTTRN>` gives its date
/// (the first eight digits of `DTPOSTED`), its signed amount (`TRNAMT`, handed to the kernel's
/// parser like a CSV cell), its description (`NAME`, else `MEMO`) and the bank's own id
/// (`FITID`) as the reference. The SGML form, whose tags are not closed, and the XML form read
/// the same way; nothing else in the file is used.
/// shortcut: a file that is not UTF-8 (OFX 1 may declare CHARSET 1252) is refused as
/// unreadable; decode 1252 when a bank's file needs it.
fn read_ofx(text: &str, currency: &str) -> Result<(Vec<StatementLineInput>, Vec<RowError>), CommandError> {
    if !text.contains("<OFX>") {
        return Err(other("OfxUnreadable"));
    }
    let (mut lines, mut errors) = (Vec::new(), Vec::new());
    for (index, block) in text.split("<STMTTRN>").skip(1).enumerate() {
        let block = block.split("</STMTTRN>").next().unwrap_or(block);
        let block = block.split("</BANKTRANLIST>").next().unwrap_or(block);
        let row = u64::try_from(index + 1).unwrap_or(u64::MAX);
        let mut fail = |code: &str| errors.push(RowError { row, error: code.to_owned() });
        let date = ofx_field(block, "DTPOSTED")
            .filter(|posted| posted.len() >= 8 && posted[..8].bytes().all(|b| b.is_ascii_digit()))
            .and_then(|posted| format!("{}-{}-{}", &posted[..4], &posted[4..6], &posted[6..8]).parse::<Date>().ok());
        let Some(date) = date else {
            fail("DateUnparseable");
            continue;
        };
        let Some(amount) = ofx_field(block, "TRNAMT") else {
            fail("ColumnMissing");
            continue;
        };
        let separator = if amount.contains(',') && !amount.contains('.') { DecimalSeparator::Comma } else { DecimalSeparator::Point };
        let amount = MoneyText {
            text: clean_number(amount.trim_start_matches('+'), separator),
            currency: currency.to_owned(),
        };
        if aurion_money::parse(&amount).is_err() {
            fail("AmountUnparseable");
            continue;
        }
        let Some(description) = ofx_field(block, "NAME").or_else(|| ofx_field(block, "MEMO")) else {
            fail("ColumnMissing");
            continue;
        };
        lines.push(StatementLineInput {
            date,
            amount,
            description: description.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"),
            reference: ofx_field(block, "FITID").map(str::to_owned),
        });
    }
    Ok((lines, errors))
}

/// Reads the transactions of a QIF file (C5). Each record ends with `^` and gives its date
/// (`D`, read in the declared date format, with QIF's `'` before the year taken as a separator),
/// its signed amount (`T`, else `U`), its description (`P`, else `M`) and its check number
/// (`N`) as the reference. Header lines (`!`) and other fields are not used.
/// shortcut: a two-digit year is refused as `DateUnparseable`, like a CSV date; read one when a
/// bank's file needs it, with a declared century.
fn read_qif(text: &str, mapping: &CsvMapping, currency: &str) -> Result<(Vec<StatementLineInput>, Vec<RowError>), CommandError> {
    if !text.trim_start().starts_with("!Type:") {
        return Err(other("QifUnreadable"));
    }
    let (mut lines, mut errors) = (Vec::new(), Vec::new());
    let records = text.split('^').filter(|record| record.lines().any(|line| !line.trim().is_empty() && !line.starts_with('!')));
    for (index, record) in records.enumerate() {
        let row = u64::try_from(index + 1).unwrap_or(u64::MAX);
        let mut fail = |code: &str| errors.push(RowError { row, error: code.to_owned() });
        let field = |letter: char| {
            record
                .lines()
                .map(str::trim)
                .find_map(|line| line.strip_prefix(letter))
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let Some(date) = field('D').and_then(|text| read_date(&text.replace('\'', "/").replace(' ', ""), mapping.date_format)) else {
            fail("DateUnparseable");
            continue;
        };
        let Some(amount) = field('T').or_else(|| field('U')) else {
            fail("ColumnMissing");
            continue;
        };
        let amount = MoneyText { text: clean_number(amount, mapping.decimal_separator), currency: currency.to_owned() };
        if aurion_money::parse(&amount).is_err() {
            fail("AmountUnparseable");
            continue;
        }
        let Some(description) = field('P').or_else(|| field('M')) else {
            fail("ColumnMissing");
            continue;
        };
        lines.push(StatementLineInput { date, amount, description: description.to_owned(), reference: field('N').map(str::to_owned) });
    }
    Ok((lines, errors))
}

/// Reads the entries of a CAMT.053 statement (C5). Each `<Ntry>` gives its booking date
/// (`BookgDt`, the date of `Dt` or the first ten characters of `DtTm`), its amount (`Amt`, made
/// negative when `CdtDbtInd` is `DBIT`), its description (the first `Ustrd`, else
/// `AddtlNtryInf`) and the bank's reference (`AcctSvcrRef`, else `NtryRef`). An amount whose
/// `Ccy` is not the book's currency is a row error, never converted.
/// shortcut: tags with a namespace prefix (`<camt:Ntry>`) are not read; strip prefixes when a
/// bank's file uses them.
fn read_camt053(text: &str, currency: &str) -> Result<(Vec<StatementLineInput>, Vec<RowError>), CommandError> {
    if !text.contains("<BkToCstmrStmt>") {
        return Err(other("Camt053Unreadable"));
    }
    let (mut lines, mut errors) = (Vec::new(), Vec::new());
    for (index, entry) in text.split("<Ntry>").skip(1).enumerate() {
        let entry = entry.split("</Ntry>").next().unwrap_or(entry);
        let row = u64::try_from(index + 1).unwrap_or(u64::MAX);
        let mut fail = |code: &str| errors.push(RowError { row, error: code.to_owned() });
        let booked = xml_inner(entry, "BookgDt").unwrap_or_default();
        let date = xml_text(booked, "Dt")
            .or_else(|| xml_text(booked, "DtTm").and_then(|stamp| stamp.get(..10)))
            .and_then(|day| day.parse::<Date>().ok());
        let Some(date) = date else {
            fail("DateUnparseable");
            continue;
        };
        let Some(open) = entry.find("<Amt") else {
            fail("ColumnMissing");
            continue;
        };
        let amount_tag = &entry[open..entry[open..].find('>').map_or(entry.len(), |end| open + end)];
        if !amount_tag.contains(&format!("Ccy=\"{currency}\"")) {
            fail("CurrencyMismatch");
            continue;
        }
        let Some(value) = xml_text(entry, "Amt") else {
            fail("ColumnMissing");
            continue;
        };
        let sign = match xml_text(entry, "CdtDbtInd") {
            Some("CRDT") => "",
            Some("DBIT") => "-",
            _ => {
                fail("ColumnMissing");
                continue;
            }
        };
        let amount = MoneyText { text: format!("{sign}{value}"), currency: currency.to_owned() };
        if aurion_money::parse(&amount).is_err() {
            fail("AmountUnparseable");
            continue;
        }
        let Some(description) = xml_text(entry, "Ustrd").or_else(|| xml_text(entry, "AddtlNtryInf")) else {
            fail("ColumnMissing");
            continue;
        };
        lines.push(StatementLineInput {
            date,
            amount,
            description: description.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"),
            reference: xml_text(entry, "AcctSvcrRef").or_else(|| xml_text(entry, "NtryRef")).map(str::to_owned),
        });
    }
    Ok((lines, errors))
}

/// What lies between `<tag ...>` and `</tag>`, the first time the tag appears.
fn xml_inner<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let start = [format!("<{tag}>"), format!("<{tag} ")].iter().filter_map(|open| block.find(open.as_str())).min()?;
    let body = start + block[start..].find('>')? + 1;
    let end = body + block[body..].find(&format!("</{tag}>"))?;
    Some(&block[body..end])
}

/// The trimmed text of the first `<tag>`; none when it is missing or empty.
fn xml_text<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    xml_inner(block, tag).map(str::trim).filter(|text| !text.is_empty() && !text.contains('<'))
}

/// The text after `<tag>` up to the next tag, trimmed; none when it is empty.
fn ofx_field<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let rest = &block[block.find(&open)? + open.len()..];
    Some(rest[..rest.find('<').unwrap_or(rest.len())].trim()).filter(|value| !value.is_empty())
}

/// `l4.import.import_bank_csv`: reads the file under the mapping. Preview counts
/// what would be new and stores nothing; Commit stores the new lines through
/// `l2.matching.store_statement_lines`, which writes `IMPORT_COMMITTED`. A file
/// with any row error stores nothing and returns its errors.
///
/// Errors: `CsvUnreadable` for a file that cannot be read as text or has an
/// unclosed quote; `MappingInvalid` for columns that are not distinct; `AccountNotBank`.
pub fn import_bank_csv(
    session: &mut Session,
    request: &BankCsvImport,
    utc: UtcTimestamp,
) -> Result<ImportBatchResult, CommandError> {
    let bytes = std::fs::read(&request.file_path).map_err(|_| other("CsvUnreadable"))?;
    let text = String::from_utf8(bytes).map_err(|_| other("CsvUnreadable"))?;
    let base = chart::book(session.connection())?.base_currency;
    let (lines, errors) = match request.format {
        FileFormat::Csv => read_rows(&text, &request.mapping, base.alpha3())?,
        FileFormat::Ofx => read_ofx(&text, base.alpha3())?,
        FileFormat::Qif => read_qif(&text, &request.mapping, base.alpha3())?,
        FileFormat::Camt053 => read_camt053(&text, base.alpha3())?,
    };
    if !errors.is_empty() {
        return Ok(ImportBatchResult {
            digest: None,
            batch_id: None,
            new: 0,
            duplicates: 0,
            errors,
            controls: Vec::new(),
        });
    }
    let (mut findings, differs) = controls(&lines, request.declared.as_ref(), base)?;
    if request.format == FileFormat::Csv {
        findings.extend(balance_breaks(&text, &request.mapping, base)?);
    }
    if differs && request.mode == ImportMode::Commit {
        return Err(other("ControlTotalsDiffer"));
    }
    let source = Path::new(&request.file_path)
        .file_name()
        .map_or_else(|| request.file_path.clone(), |name| name.to_string_lossy().into_owned());
    let batch = StatementLineBatch {
        bank_account: request.bank_account,
        source,
        lines,
    };
    // C3: the digest covers the lines, their account and source, and how many are new.
    let previewed = matching::preview_statement_lines(session.connection(), &batch)?;
    let digest = digest_of(&(&batch, previewed.new))?;
    let mut result = match request.mode {
        ImportMode::Preview => previewed,
        ImportMode::Commit => {
            check_preview(request.preview_digest.as_deref(), &digest)?;
            let (ledger, actor) = session.parts();
            matching::store_statement_lines(ledger, &batch, actor, utc)?
        }
    };
    result.controls = findings;
    result.digest = Some(digest);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping() -> CsvMapping {
        CsvMapping {
            balance_column: None,
            has_header: true,
            date_column: 0,
            date_format: DateFormat::Iso,
            amount: AmountColumns::Signed {
                column: 2,
                sign: SignConvention::PositiveIsMoneyIn,
            },
            description_column: 1,
            reference_column: Some(3),
            decimal_separator: DecimalSeparator::Point,
        }
    }

    #[test]
    fn quoted_cells_may_hold_commas_quotes_and_line_breaks() {
        let rows = parse_csv("a,\"b,c\",\"d\"\"e\"\n\n\"x\ny\",1,2\r\n").expect("parses");
        assert_eq!(rows[0], vec!["a", "b,c", "d\"e"]);
        assert_eq!(rows[1], vec!["x\ny", "1", "2"]);
        assert_eq!(rows.len(), 2);
        assert!(parse_csv("a,\"b").is_err());
    }

    #[test]
    fn a_file_is_read_under_the_declared_mapping_only() {
        let text = "Date,Description,Amount,Ref\n2030-02-07,CARD COFFEE,-25.00,\n2030-02-09,\"CLIENT, PAID\",\"1,300.50\",INV-9\n";
        let (lines, errors) = read_rows(text, &mapping(), "GBP").expect("reads");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].amount.text, "-25.00");
        assert_eq!(lines[0].reference, None);
        assert_eq!(lines[1].amount.text, "1300.50", "grouping is dropped");
        assert_eq!(lines[1].reference.as_deref(), Some("INV-9"));
    }

    #[test]
    fn row_errors_are_listed_and_a_bad_mapping_is_refused() {
        let text = "Date,Description,Amount,Ref\n07/02/2030,X,-1.00,\n2030-02-31,Y,-1.00,\n2030-02-08,Z,abc,\n2030-02-09\n";
        let (lines, errors) = read_rows(text, &mapping(), "GBP").expect("reads");
        assert!(lines.is_empty());
        let found: Vec<(u64, &str)> = errors
            .iter()
            .map(|error| (error.row, error.error.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (1, "DateUnparseable"),
                (2, "DateUnparseable"),
                (3, "AmountUnparseable"),
                (4, "ColumnMissing"),
            ]
        );
        let mut same = mapping();
        same.description_column = 0;
        assert_eq!(
            read_rows(text, &same, "GBP").expect_err("clash").code(),
            "MappingInvalid"
        );
    }

    /// C5: a running balance that skips a row is reported at that row, in either order.
    #[test]
    fn c5_a_running_balance_break_is_reported_and_newest_first_is_read() {
        let mut mapped = mapping();
        mapped.balance_column = Some(4);
        let gbp = aurion_money::currency("GBP").expect("GBP");
        let oldest = "Date,Description,Amount,Ref,Balance\n2030-07-01,A,100.00,,100.00\n\
                      2030-07-02,B,-30.00,,70.00\n2030-07-04,D,5.00,,85.00\n";
        assert_eq!(
            balance_breaks(oldest, &mapped, gbp).expect("checks"),
            vec!["Row 3: the running balance 85.00 does not follow from 70.00 and the amount 5.00; a row may be missing or out of order."]
        );
        let newest = "Date,Description,Amount,Ref,Balance\n2030-07-02,B,-30.00,,70.00\n2030-07-01,A,100.00,,100.00\n";
        assert!(balance_breaks(newest, &mapped, gbp).expect("checks").is_empty());
    }

    /// AC15: five rows that keep the closing balance cannot prove a seven-row statement complete.
    #[test]
    fn ac15_declared_controls_are_compared_or_completeness_is_unverified() {
        let five = "Date,Description,Amount,Ref\n2030-07-05,B1,1080.00,\n2030-07-10,B2,300.00,\n\
                    2030-07-11,B3,300.00,\n2030-07-20,B4,-480.00,\n2030-07-25,B5,-24.00,\n";
        let (lines, _) = read_rows(five, &mapping(), "GBP").expect("reads");
        let gbp = aurion_money::currency("GBP").expect("GBP");
        let declared = DeclaredControls {
            rows: 7,
            money_in: "1770.00".to_owned(),
            money_out: "594.00".to_owned(),
        };
        let (findings, differs) = controls(&lines, Some(&declared), gbp).expect("checks");
        assert!(differs);
        assert_eq!(
            findings,
            vec![
                "Declared 7 rows; the file has 5.",
                "Declared 1770.00 money in; the file has 1680.00.",
                "Declared 594.00 money out; the file has 504.00.",
            ]
        );
        let (unverified, differs) = controls(&lines, None, gbp).expect("checks");
        assert!(!differs && unverified[0].starts_with("Completeness unverified"));
    }

    #[test]
    fn c5_a_qif_file_is_read_by_its_letters_in_the_declared_date_format() {
        let qif = "!Type:Bank\nD07/02'2030\nT-12.50\nPCoffee & Co\nN1001\n^\nD08/02/2030\nU1,200.00\nMSalary\n^\nD31/02/2030\nT1.00\nPBad\n^\n";
        let mut mapped = mapping();
        mapped.date_format = DateFormat::DayMonthYear;
        let (lines, errors) = read_qif(qif, &mapped, "GBP").unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].date, "2030-02-07".parse::<Date>().unwrap());
        assert_eq!(lines[0].amount.text, "-12.50");
        assert_eq!((lines[0].description.as_str(), lines[0].reference.as_deref()), ("Coffee & Co", Some("1001")));
        assert_eq!((lines[1].amount.text.as_str(), lines[1].description.as_str(), lines[1].reference.as_deref()), ("1200.00", "Salary", None));
        assert_eq!(errors, [RowError { row: 3, error: "DateUnparseable".to_owned() }]);
        // Read month first, the same file gives other dates, so the format is declared, never guessed.
        mapped.date_format = DateFormat::MonthDayYear;
        assert_eq!(read_qif(qif, &mapped, "GBP").unwrap().0[0].date, "2030-07-02".parse::<Date>().unwrap());
        assert_eq!(read_qif("date,amount", &mapped, "GBP").map(|_| ()).unwrap_err().code(), "QifUnreadable");
    }

    #[test]
    fn c5_a_camt053_statement_is_read_by_its_tags_and_another_currency_is_a_row_error() {
        let entry = |amount: &str, currency: &str, side: &str, date: &str, text: &str| {
            format!("<Ntry><NtryRef>R1</NtryRef><Amt Ccy=\"{currency}\">{amount}</Amt><CdtDbtInd>{side}</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts><BookgDt>{date}</BookgDt><AcctSvcrRef>BANK-9</AcctSvcrRef><NtryDtls><TxDtls><RmtInf>{text}</RmtInf></TxDtls></NtryDtls></Ntry>")
        };
        let camt = format!(
            "<?xml version=\"1.0\"?><Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.08\"><BkToCstmrStmt><Stmt>{}{}{}</Stmt></BkToCstmrStmt></Document>",
            entry("12.50", "GBP", "DBIT", "<Dt>2030-02-07</Dt>", "<Ustrd>Coffee &amp; Co</Ustrd>"),
            entry("1200.00", "GBP", "CRDT", "<DtTm>2030-02-08T09:30:00</DtTm>", "<Ustrd>Salary</Ustrd>"),
            entry("5.00", "EUR", "CRDT", "<Dt>2030-02-09</Dt>", "<Ustrd>Refund</Ustrd>"),
        );
        let (lines, errors) = read_camt053(&camt, "GBP").unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].date, lines[0].amount.text.as_str()), ("2030-02-07".parse::<Date>().unwrap(), "-12.50"));
        assert_eq!((lines[0].description.as_str(), lines[0].reference.as_deref()), ("Coffee & Co", Some("BANK-9")));
        assert_eq!((lines[1].date, lines[1].amount.text.as_str()), ("2030-02-08".parse::<Date>().unwrap(), "1200.00"));
        assert_eq!(errors, [RowError { row: 3, error: "CurrencyMismatch".to_owned() }]);
        assert_eq!(read_camt053("<OFX>", "GBP").map(|_| ()).unwrap_err().code(), "Camt053Unreadable");
    }

    #[test]
    fn c5_an_ofx_statement_is_read_by_its_tags_and_a_bad_row_is_listed() {
        let sgml = "OFXHEADER:100\nDATA:OFXSGML\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><BANKTRANLIST>\n\
            <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20300115120000[-5:EST]<TRNAMT>-12.34<FITID>A1<NAME>Coffee &amp; Co\n\
            <STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20300116<TRNAMT>+1050,00<FITID>A2<MEMO>Invoice 77\n\
            <STMTTRN><DTPOSTED>2030-01<TRNAMT>1.00<NAME>Bad date\n\
            </BANKTRANLIST><LEDGERBAL><BALAMT>99.00</LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";
        let (lines, errors) = read_ofx(sgml, "GBP").unwrap();
        let read: Vec<(String, &str, &str, Option<&str>)> = lines
            .iter()
            .map(|l| (l.date.to_string(), l.amount.text.as_str(), l.description.as_str(), l.reference.as_deref()))
            .collect();
        assert_eq!(
            read,
            [
                ("2030-01-15".to_owned(), "-12.34", "Coffee & Co", Some("A1")),
                ("2030-01-16".to_owned(), "1050.00", "Invoice 77", Some("A2")),
            ]
        );
        assert_eq!(errors, [RowError { row: 3, error: "DateUnparseable".to_owned() }]);
        assert_eq!(read_ofx("date,amount", "GBP").map(|_| ()).unwrap_err().code(), "OfxUnreadable");
    }

    #[test]
    fn day_first_dates_comma_decimals_and_two_amount_columns() {
        let mut mapped = mapping();
        mapped.has_header = false;
        mapped.date_format = DateFormat::DayMonthYear;
        mapped.decimal_separator = DecimalSeparator::Comma;
        mapped.amount = AmountColumns::InOut {
            money_in: 2,
            money_out: 4,
        };
        mapped.reference_column = None;
        let text = "7/2/2030,A,\"1.234,50\",,\n08-02-2030,B,,,\"12,00\"\n";
        let (lines, errors) = read_rows(text, &mapped, "GBP").expect("reads");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(lines[0].date.to_string(), "2030-02-07");
        assert_eq!(lines[0].amount.text, "1234.50");
        assert_eq!(lines[1].amount.text, "-12.00");
        mapped.amount = AmountColumns::Signed {
            column: 2,
            sign: SignConvention::PositiveIsMoneyOut,
        };
        let (flipped, _) = read_rows("7/2/2030,A,\"12,00\",,\n", &mapped, "GBP").expect("reads");
        assert_eq!(flipped[0].amount.text, "-12.00");
    }
}
