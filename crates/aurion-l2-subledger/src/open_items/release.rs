//! The TaxRelease of an allocation or un-allocation (S11, D-41, D-57, INV-S11).
//!
//! Under payment-basis (cash) accounting a document's output or input tax, and its base,
//! stay in deferred components until money settles it. Inside the unit of every allocation
//! and un-allocation this module posts one TaxRelease per document that has deferred
//! components: per component it moves the difference between what is released to date
//! after the change and what was released before, `round(total x allocated / gross)`
//! with half-up rounding, so the last allocation releases the exact remainder and an
//! un-allocation posts the exact negative difference. A TaxRelease computes no tax: it
//! carries the stored rule version ids of the component it releases.

use aurion_l1_ledger::Date;
use aurion_l1_ledger::chart::{self, AccountId, ChartFilter};
use aurion_l1_ledger::posting::{
    CommitReceipt, CommitRequest, CurrentDate, DocumentDates, DocumentFilter, DocumentIntent,
    DocumentType, DocumentView, IdempotencyKey, IntentHeader, IntentLine, LineTaxComponent,
    PostingLine, ProvenanceFacts, TaxComponent, TaxRole, UnitHandle, list_documents, validate,
};
use aurion_l1_ledger::{LedgerError, UtcTimestamp, period};
use rusqlite::params;

use super::{OpenItemSide, allocation_rows, live_allocations, raw};
use crate::DocumentError;
use crate::documents::{PeriodCause, PeriodRequest, TaxDeterminer};

/// `numerator / denominator` rounded half away from zero; the denominator is positive.
fn round_half_up(numerator: i128, denominator: i128) -> Result<i64, DocumentError> {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let rounded = if remainder != 0 && remainder.abs() * 2 >= denominator {
        quotient + numerator.signum()
    } else {
        quotient
    };
    i64::try_from(rounded).map_err(|_| LedgerError::ShapeInvalid.into())
}

/// What is released of `total` once `allocated` of `gross` is settled: the exact `total`
/// when it is all settled, else the rounded share.
fn released_to_date(total: i64, allocated: i64, gross: i64) -> Result<i64, DocumentError> {
    if gross <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if allocated == gross {
        return Ok(total);
    }
    round_half_up(i128::from(total) * i128::from(allocated), i128::from(gross))
}

/// The release of one allocation change: what moves when `allocated` becomes `after`.
fn release_step(total: i64, before: i64, after: i64, gross: i64) -> Result<i64, DocumentError> {
    Ok(released_to_date(total, after, gross)? - released_to_date(total, before, gross)?)
}

/// What a caller says about the allocation change.
pub(crate) struct Change<'a> {
    /// The allocation row the change wrote.
    pub allocation_id: i64,
    /// The idempotency key of the allocation or un-allocation.
    pub key: &'a IdempotencyKey,
    /// The receipt, payment or credit note.
    pub from: &'a DocumentView,
    /// The invoice or bill.
    pub to: &'a DocumentView,
    /// The amount of the allocation, positive.
    pub amount: i64,
    /// `1` for an allocation, `-1` for an un-allocation.
    pub direction: i64,
    /// The date the allocation is made, used as the accounting date when the payment date
    /// is on or before the lock date.
    pub allocation_date: Date,
    /// The side of the ledger the pair belongs to.
    pub side: OpenItemSide,
}

fn control_gross(
    unit: &UnitHandle<'_, '_>,
    document: &DocumentView,
    side: OpenItemSide,
) -> Result<i64, DocumentError> {
    let control: Vec<AccountId> = chart::list_accounts(unit, &ChartFilter::default())?
        .into_iter()
        .filter(|account| account.flags.contains(&side.flag()))
        .map(|account| account.account_id)
        .collect();
    let gross: i64 = document
        .intent
        .postings
        .iter()
        .filter(|posting| control.contains(&posting.account_id))
        .map(|posting| posting.amount_minor)
        .sum();
    Ok(gross.abs())
}

fn is_deferred(component: &TaxComponent) -> bool {
    matches!(
        component.role,
        TaxRole::DeferredOutput | TaxRole::DeferredInput
    )
}

/// Releases deferred tax for an allocation change: one TaxRelease for the invoice or bill
/// and one for the credit note when it carries deferred components. Returns the first
/// receipt, or `None` when nothing is deferred.
///
/// Errors: `UnsupportedTreatment` (through the determiner) when a deferred document meets a
/// determiner without release accounts; the errors of the L1 commit, which roll the whole
/// unit back (INV-L17).
pub(crate) fn release_for(
    unit: &mut UnitHandle<'_, '_>,
    determiner: &dyn TaxDeterminer,
    change: &Change<'_>,
    utc: UtcTimestamp,
) -> Result<Option<CommitReceipt>, DocumentError> {
    let mut first = None;
    for (number, source) in [change.to, change.from].into_iter().enumerate() {
        let deferred: Vec<&LineTaxComponent> = source
            .intent
            .tax_components
            .iter()
            .filter(|entry| is_deferred(&entry.component))
            .collect();
        if deferred.is_empty() {
            continue;
        }
        let source_id = raw(source.document_id)?;
        // The guided exit from the cash scheme released this one in full already (AC23).
        if exited(unit, source_id)? {
            continue;
        }
        let accounts = determiner.release_accounts()?;
        let gross = control_gross(unit, source, change.side)?;
        // The row of the change is already written: leave it out, so that a live allocation
        // that an un-allocation cancels counts as live and the new row counts for nothing.
        let rows: Vec<_> = allocation_rows(unit)?
            .into_iter()
            .filter(|row| row.id != change.allocation_id)
            .collect();
        let before: i64 = live_allocations(&rows, None)
            .into_iter()
            .filter(|row| row.to == source_id || row.from == source_id)
            .map(|row| row.amount)
            .sum();
        let after = before + change.direction * change.amount;
        let reference = change.from.intent.header.dates.date;
        let book = source.intent.header.book_id;
        let accounting = match period::lock_date(unit, book)? {
            Some(lock) if reference <= lock => change.allocation_date,
            _ => reference,
        };
        let dates = DocumentDates::on(accounting);
        let periods = determiner.statutory_period_for(&PeriodRequest {
            document_type: DocumentType::TaxRelease,
            dates,
            reference_date: Some(reference),
            cause: PeriodCause::Release,
        })?;
        let mut released: Vec<LineTaxComponent> = Vec::new();
        let mut postings: Vec<PostingLine> = Vec::new();
        let mut add_posting = |account: AccountId, amount: i64| {
            if let Some(line) = postings.iter_mut().find(|line| line.account_id == account) {
                line.amount_minor += amount;
            } else {
                postings.push(PostingLine {
                    account_id: account,
                    amount_minor: amount,
                });
            }
        };
        let mut rows_to_write: Vec<(i64, i64, i64, i64)> = Vec::new();
        for (index, entry) in deferred.iter().enumerate() {
            let component = &entry.component;
            let base = release_step(component.base_minor, before, after, gross)?;
            let tax = release_step(component.tax_minor, before, after, gross)?;
            if base == 0 && tax == 0 {
                continue;
            }
            let output = component.role == TaxRole::DeferredOutput;
            if output {
                add_posting(accounts.deferred_output, tax);
                add_posting(accounts.output, -tax);
            } else {
                add_posting(accounts.deferred_input, -tax);
                add_posting(accounts.input, tax);
            }
            released.push(LineTaxComponent {
                line_index: entry.line_index,
                component: TaxComponent {
                    component_id: i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?,
                    role: if output {
                        TaxRole::Output
                    } else {
                        TaxRole::InputRecoverable
                    },
                    base_minor: base,
                    tax_minor: tax,
                    rate: component.rate.clone(),
                    rule_version_ids: component.rule_version_ids.clone(),
                    deferred: false,
                    obligation_periods: periods.clone(),
                },
            });
            rows_to_write.push((
                component.component_id,
                entry.line_index,
                base,
                tax,
            ));
        }
        if released.is_empty() {
            continue;
        }
        postings.retain(|line| line.amount_minor != 0);
        let lines: Vec<IntentLine> = postings
            .iter()
            .map(|posting| IntentLine {
                account_id: posting.account_id,
                amount_minor: posting.amount_minor,
                narrative: Some("Tax release".to_owned()),
                tracking: Vec::new(),
            })
            .collect();
        let intent = DocumentIntent {
            header: IntentHeader {
                pin_set_id: source.intent.header.pin_set_id.clone(),
                module_versions: source.intent.header.module_versions.clone(),
                reference_date_overrides: None,
                document_type: DocumentType::TaxRelease,
                book_id: book,
                dates,
                adjustment: false,
                reversal: false,
                reverses_document_id: None,
                narrative: format!("Tax release for allocation {}", change.allocation_id),
            },
            lines,
            postings,
            tax_components: released,
            fx: None,
        };
        let validated = validate(unit, intent, CurrentDate(utc.date()))?;
        let request = CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(unit.actor(), utc),
        };
        let key = IdempotencyKey::new(format!("{}#release#{number}", change.key.as_str()))?;
        let receipt = unit.commit(&request, &key, utc)?;
        let release_document = raw(receipt.document_id)?;
        for (component_id, line_index, base, tax) in rows_to_write {
            unit.sql().execute(
                "INSERT INTO l2_tax_release (release_document_id, allocation_id, source_document_id, \
                 source_component_id, line_index, base_minor, tax_minor, reference_date) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    release_document,
                    change.allocation_id,
                    source_id,
                    component_id,
                    line_index,
                    base,
                    tax,
                    reference.to_string()
                ],
            )?;
        }
        if first.is_none() {
            first = Some(receipt);
        }
    }
    Ok(first)
}

/// Whether the guided exit from the cash scheme released `source` already (AC23).
fn exited(unit: &UnitHandle<'_, '_>, source: i64) -> Result<bool, DocumentError> {
    let rows: i64 = unit.sql().query_row(
        "SELECT COUNT(*) FROM l2_cash_exit WHERE source_document_id = ?1",
        [source],
        |row| row.get(0),
    )?;
    Ok(rows > 0)
}

/// `l2.open_items.exit_cash_scheme_in` (AC23): leaving the cash accounting scheme at the end
/// of a VAT period brings all outstanding VAT into that period's return (HMRC VAT Notice 731,
/// section 6). Per document with deferred components it posts one TaxRelease dated
/// `exit_date` for what allocations have not released yet, and records it in
/// `l2_cash_exit`, so no later allocation releases it again. Returns how many TaxReleases it
/// posted; a second exit finds nothing outstanding.
///
/// Errors: `ExitNotAtPeriodEnd` when no statutory period ends on `exit_date`; the errors of the
/// determiner and of the L1 commit, which roll the whole unit back.
pub fn exit_cash_scheme_in(
    unit: &mut UnitHandle<'_, '_>,
    determiner: &dyn TaxDeterminer,
    exit_date: Date,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<u64, DocumentError> {
    let book = chart::book(unit)?.book_id;
    let periods = period::list_statutory_periods(
        unit,
        &period::StatutoryPeriodFilter {
            book_id: book,
            obligation: None,
            containing: None,
            state: None,
        },
    )?;
    if !periods.iter().any(|found| found.end == exit_date) {
        return Err(DocumentError::ExitNotAtPeriodEnd);
    }
    let documents = list_documents(
        unit,
        &DocumentFilter {
            book_id: book,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    let dates = DocumentDates::on(exit_date);
    let mut posted = 0_u64;
    for source in &documents {
        let source_id = raw(source.document_id)?;
        let deferred: Vec<&LineTaxComponent> = source
            .intent
            .tax_components
            .iter()
            .filter(|entry| is_deferred(&entry.component))
            .collect();
        if deferred.is_empty() || exited(unit, source_id)? {
            continue;
        }
        let accounts = determiner.release_accounts()?;
        let periods = determiner.statutory_period_for(&PeriodRequest {
            document_type: DocumentType::TaxRelease,
            dates,
            reference_date: Some(exit_date),
            cause: PeriodCause::Release,
        })?;
        let mut released: Vec<LineTaxComponent> = Vec::new();
        let mut postings: Vec<PostingLine> = Vec::new();
        let mut rows_to_write: Vec<(i64, i64, i64, i64)> = Vec::new();
        for (index, entry) in deferred.iter().enumerate() {
            let component = &entry.component;
            let (released_base, released_tax): (i64, i64) = unit.sql().query_row(
                "SELECT COALESCE(SUM(base_minor), 0), COALESCE(SUM(tax_minor), 0) FROM l2_tax_release \
                 WHERE source_document_id = ?1 AND source_component_id = ?2 AND line_index = ?3",
                params![source_id, component.component_id, entry.line_index],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let (base, tax) = (component.base_minor - released_base, component.tax_minor - released_tax);
            if base == 0 && tax == 0 {
                continue;
            }
            let output = component.role == TaxRole::DeferredOutput;
            let moves = if output {
                [(accounts.deferred_output, tax), (accounts.output, -tax)]
            } else {
                [(accounts.deferred_input, -tax), (accounts.input, tax)]
            };
            for (account, amount) in moves {
                match postings.iter_mut().find(|line| line.account_id == account) {
                    Some(line) => line.amount_minor += amount,
                    None => postings.push(PostingLine {
                        account_id: account,
                        amount_minor: amount,
                    }),
                }
            }
            released.push(LineTaxComponent {
                line_index: entry.line_index,
                component: TaxComponent {
                    component_id: i64::try_from(index).map_err(|_| LedgerError::ShapeInvalid)?,
                    role: if output { TaxRole::Output } else { TaxRole::InputRecoverable },
                    base_minor: base,
                    tax_minor: tax,
                    rate: component.rate.clone(),
                    rule_version_ids: component.rule_version_ids.clone(),
                    deferred: false,
                    obligation_periods: periods.clone(),
                },
            });
            rows_to_write.push((component.component_id, entry.line_index, base, tax));
        }
        if released.is_empty() {
            continue;
        }
        postings.retain(|line| line.amount_minor != 0);
        let lines: Vec<IntentLine> = postings
            .iter()
            .map(|posting| IntentLine {
                account_id: posting.account_id,
                amount_minor: posting.amount_minor,
                narrative: Some("Cash scheme exit".to_owned()),
                tracking: Vec::new(),
            })
            .collect();
        let intent = DocumentIntent {
            header: IntentHeader {
                pin_set_id: source.intent.header.pin_set_id.clone(),
                module_versions: source.intent.header.module_versions.clone(),
                reference_date_overrides: None,
                document_type: DocumentType::TaxRelease,
                book_id: book,
                dates,
                adjustment: false,
                reversal: false,
                reverses_document_id: None,
                narrative: format!("Cash scheme exit on {exit_date}: outstanding VAT of document {source_id}"),
            },
            lines,
            postings,
            tax_components: released,
            fx: None,
        };
        let validated = validate(unit, intent, CurrentDate(utc.date()))?;
        let request = CommitRequest {
            intent: validated,
            provenance: ProvenanceFacts::authored(unit.actor(), utc),
        };
        let receipt = unit.commit(&request, &IdempotencyKey::new(format!("{}#exit#{source_id}", key.as_str()))?, utc)?;
        let release_document = raw(receipt.document_id)?;
        for (component_id, line_index, base, tax) in rows_to_write {
            unit.sql().execute(
                "INSERT INTO l2_cash_exit (release_document_id, source_document_id, source_component_id, \
                 line_index, base_minor, tax_minor, exit_date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![release_document, source_id, component_id, line_index, base, tax, exit_date.to_string()],
            )?;
        }
        posted += 1;
    }
    Ok(posted)
}

/// `l2.open_items.exit_cash_scheme`: `exit_cash_scheme_in` in a unit of its own.
pub fn exit_cash_scheme(
    ledger: &mut aurion_l1_ledger::LedgerConnection,
    determiner: &dyn TaxDeterminer,
    exit_date: Date,
    actor: &aurion_l1_ledger::audit::HumanActor,
    key: &IdempotencyKey,
    utc: UtcTimestamp,
) -> Result<u64, DocumentError> {
    aurion_l1_ledger::posting::with_unit(ledger, actor, aurion_l1_ledger::posting::LayerTag::L2, |unit| {
        exit_cash_scheme_in(unit, determiner, exit_date, key, utc)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_numbers_of_inv_s11_in_minor_units() {
        // Base 10000, tax 2000, gross 12000, receipts of 4000.
        assert_eq!(release_step(10_000, 0, 4_000, 12_000), Ok(3_333));
        assert_eq!(release_step(2_000, 0, 4_000, 12_000), Ok(667));
        assert_eq!(release_step(10_000, 4_000, 8_000, 12_000), Ok(3_334));
        assert_eq!(release_step(2_000, 4_000, 8_000, 12_000), Ok(666));
        assert_eq!(release_step(10_000, 8_000, 4_000, 12_000), Ok(-3_334));
        assert_eq!(release_step(2_000, 8_000, 12_000, 12_000), Ok(667));
        assert_eq!(release_step(-2_000, 0, 6_000, 12_000), Ok(-1_000));
    }
}
