//! The S12 cases of rows that began in earlier slices (07_INVARIANTS.md): INV-L09 on
//! `NumberingScheme` `PerFiscalYear`, and INV-L16 on tracking values. The expected values are the
//! ones the invariants file gives, never the program's output. INV-S02's S12 case needs the sales
//! bench and sits beside it in `sales_checks`.

use aurion_l1_ledger::audit::AuditAction;
use aurion_l1_ledger::chart::{self, TrackingInput};
use aurion_l1_ledger::posting::DocumentType;
use aurion_l2_subledger::documents::PriceMode;

use crate::compose::FreshLedger;
use crate::harness::Slice;
use crate::ledger_checks::{Bench, INSERT_ONLY, dump, must_abort};
use crate::pack_checks::Incoming;
use crate::pack_tool;
use crate::uk_checks::{UkLab, on};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// Whether the S12 cases run for `slice`.
pub fn from_s12(slice: Slice) -> bool {
    Slice::parse("S12").is_some_and(|first| slice >= first)
}

fn utc(text: &str) -> Result<aurion_l1_ledger::UtcTimestamp, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a UTC time: {error}"))
}

/// INV-L09 from S12: a second vault from TP pack 1 with its `NumberingScheme` changed to
/// `PerFiscalYear` (test data), fiscal years 2030 and 2031, current date 2031-01-10. SalesInvoices
/// dated 2030-12-20, 2031-01-03 and 2030-12-28 are posted, a post dated 2031-01-05 with no
/// contact is rejected (`ShapeInvalid`), one dated 2031-01-06 is posted. SJ numbers are 2030
/// prefix 1, 2031 prefix 1, 2030 prefix 2, 2031 prefix 2; the rejected post takes no number; each
/// fiscal year runs 1..n with no gap; no number repeats across years and none is reused.
pub fn l09_per_fiscal_year(slice: Slice) -> Result<(), String> {
    if !from_s12(slice) {
        return Ok(());
    }
    let incoming = Incoming::new()?;
    let mut builder = pack_tool::tp_pack_1();
    let mut changed = false;
    for file in &mut builder.files {
        if file.0 == "data/numbering.json" {
            file.2 = br#"{"scheme":"per_fiscal_year"}"#.to_vec();
            changed = true;
        }
    }
    ensure!(changed, "TP pack 1 has no numbering file to vary");
    let path = incoming.write("tp-per-year.aurpack", &builder.build())?;
    let fresh = FreshLedger::new_with_cartridge(utc("2030-01-01T09:00:00Z")?, &[&path], "tp")?;
    let mut uk = UkLab::from_fresh(fresh, Box::new(()), "2031-01-10T09:00:00Z")?;
    for (start, end) in [("2030-01-01", "2030-12-31"), ("2031-01-01", "2031-12-31")] {
        let outcome = uk.lab.create_year(start, end, false)?;
        ensure!(outcome == "ok", "creating fiscal year {start} gave {outcome}");
    }

    let invoice = |uk: &mut UkLab, day: &str, with_contact: bool| {
        let mut args = uk.draft(
            DocumentType::SalesInvoice,
            PriceMode::Exclusive,
            on(day)?,
            &[("4000", "100.00", "TP-S")],
        )?;
        if !with_contact {
            args.draft.contact_id = None;
        }
        uk.try_post(&args)
    };
    let mut numbers = Vec::new();
    for day in ["2030-12-20", "2031-01-03", "2030-12-28"] {
        let receipt = invoice(&mut uk, day, true)?
            .map_err(|code| format!("the invoice dated {day} was refused with {code}"))?;
        numbers.push((
            receipt.journal_code.clone(),
            receipt.number_prefix.clone().unwrap_or_default(),
            receipt.number,
        ));
    }
    let before = uk.lab.count("SELECT COUNT(*) FROM l1_document")?;
    let refused = invoice(&mut uk, "2031-01-05", false)?;
    ensure!(
        refused.as_ref().err().map(String::as_str) == Some("ShapeInvalid"),
        "the invoice with no contact returns {refused:?}, not ShapeInvalid"
    );
    ensure!(
        uk.lab.count("SELECT COUNT(*) FROM l1_document")? == before,
        "the refused invoice wrote a document"
    );
    let receipt = invoice(&mut uk, "2031-01-06", true)?
        .map_err(|code| format!("the invoice dated 2031-01-06 was refused with {code}"))?;
    numbers.push((
        receipt.journal_code.clone(),
        receipt.number_prefix.clone().unwrap_or_default(),
        receipt.number,
    ));
    let expected: Vec<(String, String, i64)> = [("2030", 1), ("2031", 1), ("2030", 2), ("2031", 2)]
        .iter()
        .map(|(prefix, number)| ("SJ".to_owned(), (*prefix).to_owned(), *number))
        .collect();
    ensure!(
        numbers == expected,
        "the SJ numbers are {numbers:?}, not 2030/1, 2031/1, 2030/2, 2031/2"
    );

    // Stored: each year's own sequence runs 1..n, the journal's running number has no gap,
    // and no (prefix, number) pair repeats.
    let raw = uk.lab.fresh.raw()?;
    let mut statement = raw
        .prepare(
            "SELECT document.number_prefix, document.fiscal_number, document.number \
             FROM l1_document AS document JOIN l1_journal AS journal \
             ON journal.journal_id = document.journal_id \
             WHERE journal.code = 'SJ' ORDER BY document.document_id",
        )
        .map_err(|error| format!("the SJ documents: {error}"))?;
    let stored: Vec<(String, i64, i64)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|error| format!("the SJ documents: {error}"))?
        .collect::<Result<_, _>>()
        .map_err(|error| format!("an SJ document: {error}"))?;
    ensure!(
        stored
            == [
                ("2030".to_owned(), 1, 1),
                ("2031".to_owned(), 1, 2),
                ("2030".to_owned(), 2, 3),
                ("2031".to_owned(), 2, 4),
            ],
        "the stored SJ rows are {stored:?}"
    );
    // From S21: the journals of a French vault under `Continuous`.
    crate::fr_checks::l09_fr()
}

/// INV-L16 from S12: a tracking value is renamed through `l1.chart.save_tracking`: a new version
/// row (version 2) beside the unchanged version 1, one audit row with before and after digests
/// whose action is `MASTER_DATA_CHANGED`; raw UPDATE and DELETE on version rows abort, and so
/// does a raw DELETE of the value; archiving it is another version and another audit row.
pub fn l16_tracking(slice: Slice) -> Result<(), String> {
    if !from_s12(slice) {
        return Ok(());
    }
    let mut bench = Bench::with_ch()?;
    let utc_now = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let category = chart::save_tracking(
        ledger,
        &TrackingInput::Category {
            category_id: None,
            name: "Region".to_owned(),
            active: true,
        },
        actor,
        utc_now,
    )
    .map_err(|error| format!("saving the category: {error}"))?;
    let category_id = chart::list_tracking(ledger)
        .map_err(|error| format!("list_tracking: {error}"))?
        .first()
        .map(|found| found.category_id)
        .ok_or_else(|| "the category was not saved".to_owned())?;
    ensure!(category.version == 1, "a new category is version {}", category.version);
    let utc_now = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let created = chart::save_tracking(
        ledger,
        &TrackingInput::Value {
            value_id: None,
            category_id,
            name: "North".to_owned(),
            active: true,
        },
        actor,
        utc_now,
    )
    .map_err(|error| format!("saving the value: {error}"))?;
    let value_id = chart::list_tracking(bench.ledger()?)
        .map_err(|error| format!("list_tracking: {error}"))?
        .into_iter()
        .flat_map(|found| found.values)
        .next()
        .map(|found| found.value_id)
        .ok_or_else(|| "the value was not saved".to_owned())?;
    let raw_value = created
        .object_ref
        .strip_prefix("tracking_value:")
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| format!("the value was saved as {}", created.object_ref))?
        .to_owned();
    let digest = bench.digest()?;
    let events = bench.events()?;
    let version_1_sql =
        format!("SELECT * FROM l1_tracking_value_version WHERE value_id = {raw_value} AND version = 1");
    let version_1 = dump(&bench.raw()?, &version_1_sql)?;
    ensure!(!version_1.is_empty(), "the value has no version 1 row");

    let utc_now = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let renamed = chart::save_tracking(
        ledger,
        &TrackingInput::Value {
            value_id: Some(value_id),
            category_id,
            name: "Northern".to_owned(),
            active: true,
        },
        actor,
        utc_now,
    )
    .map_err(|error| format!("renaming the value: {error}"))?;
    ensure!(
        renamed.version == 2 && renamed.object_ref == created.object_ref,
        "the rename returns version {} of {}, not version 2 of {}",
        renamed.version,
        renamed.object_ref,
        created.object_ref
    );
    ensure!(
        renamed.before_digest.as_deref() == Some(created.after_digest.as_str()),
        "the rename's before digest is not the after digest of the creation receipt"
    );
    ensure!(
        renamed.after_digest != created.after_digest,
        "the rename's after digest is version 1's"
    );
    let after = bench.events()?;
    ensure!(
        after.len() == events.len() + 1 && after[..events.len()] == events[..],
        "the rename wrote {} audit rows or changed an earlier one, not exactly one new row",
        after.len() - events.len()
    );
    let row = &after[events.len()];
    ensure!(
        row.action.as_str() == AuditAction::MASTER_DATA_CHANGED
            && row.object_ref == created.object_ref
            && row.seq == renamed.audit_seq,
        "the rename's audit row is {} on {} (seq {}), not MASTER_DATA_CHANGED on {} (seq {})",
        row.action.as_str(),
        row.object_ref,
        row.seq,
        created.object_ref,
        renamed.audit_seq
    );

    let raw = bench.raw()?;
    ensure!(
        dump(&raw, &version_1_sql)? == version_1,
        "the rename changed the value's version 1 row"
    );
    for version in [1, 2] {
        let row = format!("value_id = {raw_value} AND version = {version}");
        let found: i64 = raw
            .query_row(
                &format!("SELECT COUNT(*) FROM l1_tracking_value_version WHERE {row}"),
                [],
                |found| found.get(0),
            )
            .map_err(|error| format!("the value's version {version}: {error}"))?;
        ensure!(found == 1, "the value has {found} version {version} rows, not 1");
        must_abort(
            &raw,
            &format!("UPDATE l1_tracking_value_version SET name = 'changed' WHERE {row}"),
            INSERT_ONLY,
        )?;
        must_abort(
            &raw,
            &format!("DELETE FROM l1_tracking_value_version WHERE {row}"),
            INSERT_ONLY,
        )?;
    }
    must_abort(
        &raw,
        &format!("DELETE FROM l1_tracking_value WHERE value_id = {raw_value}"),
        INSERT_ONLY,
    )?;
    drop(raw);
    ensure!(
        bench.events()? == after,
        "the audit rows changed under raw SQL"
    );

    // Archiving is one more version and one more audit row; the value is never deleted.
    let utc_now = bench.tick()?;
    let (ledger, actor) = bench.session()?.parts();
    let archived = chart::save_tracking(
        ledger,
        &TrackingInput::Value {
            value_id: Some(value_id),
            category_id,
            name: "Northern".to_owned(),
            active: false,
        },
        actor,
        utc_now,
    )
    .map_err(|error| format!("archiving the value: {error}"))?;
    ensure!(archived.version == 3, "archiving returns version {}, not 3", archived.version);
    ensure!(
        bench.events()?.len() == after.len() + 1,
        "archiving did not write exactly one audit row"
    );
    ensure!(bench.digest()? == digest, "D changed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s12() -> Slice {
        Slice::parse("S12").expect("a slice")
    }

    #[test]
    fn inv_l09_runs_on_per_fiscal_year_numbering_from_s12() {
        assert_eq!(l09_per_fiscal_year(s12()), Ok(()));
    }

    #[test]
    fn inv_l16_covers_tracking_values_from_s12() {
        assert_eq!(l16_tracking(s12()), Ok(()));
    }

    #[test]
    fn the_rows_that_s12_extends_pass_at_s12() {
        assert_eq!(crate::sales_checks::inv_l09(s12()), Ok(()));
        assert_eq!(crate::sales_checks::inv_s02(s12()), Ok(()));
        assert_eq!(crate::ledger_checks::inv_l16(s12()), Ok(()));
    }

    #[test]
    fn the_s12_cases_do_nothing_before_s12() {
        let s11 = Slice::parse("S11").expect("a slice");
        assert_eq!(l09_per_fiscal_year(s11), Ok(()));
        assert_eq!(l16_tracking(s11), Ok(()));
    }
}
