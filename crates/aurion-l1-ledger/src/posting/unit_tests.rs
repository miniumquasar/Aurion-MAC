//! Tests of `l1.posting.with_unit`: the table-prefix authorizer (INV-A05),
//! the scoped re-binding for L1 calls, and all-or-nothing (INV-L17). The
//! cases that run L2 code sit in the `aurion-cli` harness (D-196); here a
//! scratch table `l2_probe` plays the part of an L2 table.

use super::*;
use crate::Blocker;
use crate::audit::testing::test_actor;
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

const AT: &str = "2030-02-01T09:00:00Z";

fn with_probe() -> ChartLedger {
    let chart = chart_ledger();
    chart
        .test
        .ledger
        .connection
        .execute_batch(
            "CREATE TABLE l2_probe (x INTEGER) STRICT; CREATE TABLE l1_probe (x INTEGER) STRICT;",
        )
        .expect("scratch tables");
    chart
}

fn probe_rows(chart: &ChartLedger, table: &str) -> i64 {
    chart
        .test
        .ledger
        .connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .expect("counts")
}

fn invoice_request(chart: &ChartLedger) -> CommitRequest {
    let line = |account: &str, amount: i64| IntentLine {
        account_id: chart.account(account),
        amount_minor: amount,
        narrative: None,
        tracking: Vec::new(),
    };
    let posting = |account: &str, amount: i64| PostingLine {
        account_id: chart.account(account),
        amount_minor: amount,
    };
    let intent = DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::SalesInvoice,
            book_id: chart.book_id,
            dates: DocumentDates::on(date("2030-02-01")),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: "SI".to_owned(),
        },
        lines: vec![line("4000", -100_000)],
        postings: vec![posting("1100", 100_000), posting("4000", -100_000)],
        tax_components: Vec::new(),
        fx: None,
    };
    CommitRequest {
        intent: validate(&chart.test.ledger, intent, today()).expect("validates"),
        provenance: ProvenanceFacts::authored(&test_actor(), utc(AT)),
    }
}

#[test]
fn a_unit_of_one_layer_cannot_write_another_layers_table() {
    let mut chart = with_probe();
    let before = chart.written();
    // An L2 unit writes to an l1_ table directly.
    let refused = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L2,
        |unit| {
            unit.sql()
                .execute("INSERT INTO l1_probe (x) VALUES (1)", [])?;
            Ok(())
        },
    );
    assert_eq!(
        refused,
        Err(LedgerError::UnitRefused(vec![Blocker {
            object_ref: "l1_probe".to_owned(),
            code: "ForeignTablePrefix".to_owned()
        }]))
    );
    assert_eq!(probe_rows(&chart, "l1_probe"), 0);
    assert_eq!(chart.written(), before);
    // An L1 unit writes to an l2_ table directly.
    let refused = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L1,
        |unit| {
            unit.sql()
                .execute("INSERT INTO l2_probe (x) VALUES (1)", [])?;
            Ok(())
        },
    );
    assert!(matches!(refused, Err(LedgerError::UnitRefused(_))));
    assert_eq!(probe_rows(&chart, "l2_probe"), 0);
}

#[test]
fn the_own_prefix_write_and_an_l1_commit_inside_an_l2_unit_commit_together() {
    let mut chart = with_probe();
    let request = invoice_request(&chart);
    let receipt = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L2,
        |unit| {
            // The L1 function re-binds the authorizer to l1_ for its call.
            let receipt = unit.commit(&request, &key("si"), utc(AT))?;
            unit.sql()
                .execute("INSERT INTO l2_probe (x) VALUES (?1)", [receipt.number])?;
            Ok::<_, LedgerError>(receipt)
        },
    )
    .expect("the unit commits");
    assert_eq!((receipt.journal_code.as_str(), receipt.number), ("SJ", 1));
    assert_eq!(probe_rows(&chart, "l2_probe"), 1);
    assert_eq!(chart.count("l1_document"), 1);
}

#[test]
fn after_the_l1_call_the_callers_tag_is_back_in_force() {
    let mut chart = with_probe();
    let request = invoice_request(&chart);
    let refused = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L2,
        |unit| {
            unit.commit(&request, &key("si"), utc(AT))?;
            // L2 code may not write an l1_ table, not even right after an L1 call.
            unit.sql()
                .execute("INSERT INTO l1_probe (x) VALUES (1)", [])?;
            Ok(())
        },
    );
    assert!(matches!(refused, Err(LedgerError::UnitRefused(_))));
    // Everything rolled back, the commit included.
    assert_eq!(chart.count("l1_document"), 0);
    assert_eq!(probe_rows(&chart, "l1_probe"), 0);
}

#[test]
fn an_error_from_the_body_rolls_back_every_step_and_the_next_run_reuses_the_numbers() {
    let mut chart = with_probe();
    let first = invoice_request(&chart);
    let failed: Result<(), LedgerError> = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L2,
        |unit| {
            unit.commit(&first, &key("si-a"), utc(AT))?;
            unit.sql()
                .execute("INSERT INTO l2_probe (x) VALUES (1)", [])?;
            Err(LedgerError::ShapeInvalid)
        },
    );
    assert_eq!(failed, Err(LedgerError::ShapeInvalid));
    assert_eq!(
        (
            chart.count("l1_document"),
            probe_rows(&chart, "l2_probe"),
            chart.count("l1_audit_event")
        ),
        (0, 0, 11)
    );
    let again = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L2,
        |unit| unit.commit(&first, &key("si-a"), utc(AT)),
    )
    .expect("commits");
    assert_eq!(again.number, 1, "the failed run took no number");
}

#[test]
fn the_authorizer_belongs_to_the_unit_only() {
    let mut chart = with_probe();
    with_unit(&mut chart.test.ledger, &test_actor(), LayerTag::L2, |_| {
        Ok::<_, LedgerError>(())
    })
    .expect("an empty unit");
    // Outside a unit nothing restricts the connection: this write succeeds.
    chart
        .test
        .ledger
        .connection
        .execute("INSERT INTO l1_probe (x) VALUES (1)", [])
        .expect("unrestricted");
}

#[cfg(feature = "test-fixtures")]
mod faults {
    use super::*;
    use crate::fixtures::FaultPoint;

    /// Two commits and a probe write, with a step mark after each.
    fn two_steps(
        chart: &mut ChartLedger,
        first: &CommitRequest,
        second: &CommitRequest,
    ) -> Result<(), LedgerError> {
        with_unit(
            &mut chart.test.ledger,
            &test_actor(),
            LayerTag::L2,
            |unit| {
                unit.commit(first, &key("one"), utc(AT))?;
                unit.step_done()?;
                unit.commit(second, &key("two"), utc(AT))?;
                unit.step_done()?;
                unit.sql()
                    .execute("INSERT INTO l2_probe (x) VALUES (1)", [])?;
                Ok(())
            },
        )
    }

    #[test]
    fn a_failure_after_step_one_after_step_two_or_at_the_end_leaves_nothing_and_the_clean_run_commits_both()
     {
        for point in [
            FaultPoint::UnitAfterStep(1),
            FaultPoint::UnitAfterStep(2),
            FaultPoint::UnitFinal,
        ] {
            let mut chart = with_probe();
            let first = invoice_request(&chart);
            let second = invoice_request(&chart);
            chart.test.ledger.arm(point);
            let failed = two_steps(&mut chart, &first, &second);
            assert!(
                matches!(failed, Err(LedgerError::UnitRefused(_))),
                "{point:?}: {failed:?}"
            );
            assert_eq!(chart.count("l1_document"), 0, "{point:?}");
            assert_eq!(probe_rows(&chart, "l2_probe"), 0, "{point:?}");
            assert_eq!(chart.count("l1_audit_event"), 11, "{point:?}: no audit row");
            // The fault fired once: the clean run commits both, numbered 1 and 2.
            two_steps(&mut chart, &first, &second).expect("the clean run");
            let numbers: Vec<i64> = chart
                .test
                .ledger
                .connection
                .prepare("SELECT number FROM l1_document ORDER BY number")
                .expect("prepares")
                .query_map([], |r| r.get(0))
                .expect("queries")
                .map(Result::unwrap)
                .collect();
            assert_eq!(numbers, [1, 2], "{point:?}");
        }
    }
}

#[test]
fn with_layer_lets_a_higher_unit_call_a_lower_layer_under_that_layers_prefix_only() {
    let mut chart = with_probe();
    // An L5 unit calls L2 code that writes its own l2_ table, then writes nothing foreign itself.
    let wrote = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L5,
        |unit| {
            unit.with_layer(LayerTag::L2, |inner| {
                inner
                    .sql()
                    .execute("INSERT INTO l2_probe (x) VALUES (1)", [])
            })?;
            assert_eq!(unit.tag(), LayerTag::L5, "the caller's tag is back");
            Ok::<_, LedgerError>(())
        },
    );
    assert_eq!(wrote, Ok(()));
    assert_eq!(probe_rows(&chart, "l2_probe"), 1);
    // Inside the switched layer a foreign prefix is still refused, and nothing stays.
    let refused = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L5,
        |unit| {
            unit.with_layer(LayerTag::L2, |inner| {
                inner
                    .sql()
                    .execute("INSERT INTO l1_probe (x) VALUES (1)", [])
            })?;
            Ok::<_, LedgerError>(())
        },
    );
    assert!(matches!(refused, Err(LedgerError::UnitRefused(_))), "{refused:?}");
    assert_eq!(probe_rows(&chart, "l1_probe"), 0);
    // After the call the unit's own tag applies again: an l2_ write directly in the L5 body fails.
    let refused = with_unit(
        &mut chart.test.ledger,
        &test_actor(),
        LayerTag::L5,
        |unit| {
            unit.with_layer(LayerTag::L2, |_| ());
            unit.sql().execute("INSERT INTO l2_probe (x) VALUES (2)", [])?;
            Ok::<_, LedgerError>(())
        },
    );
    assert!(matches!(refused, Err(LedgerError::UnitRefused(_))), "{refused:?}");
    assert_eq!(probe_rows(&chart, "l2_probe"), 1);
}
