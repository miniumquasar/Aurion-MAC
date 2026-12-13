//! Tests of the L1 `period` of S08 at the L1 level: INV-L07, INV-L10 and INV-L12 without
//! their role cases, INV-L15 under the default and a strict policy, the lock
//! date, statutory periods, management slices and the insert-only records of
//! INV-L16. The data are the set JS of 07_INVARIANTS.md section 3; the expected
//! figures are worked by hand.

use super::*;
use crate::audit::testing::test_actor;
use crate::chart::{BookSpec, create_book_with_policy};
use crate::connection::testing::empty_ledger;
use crate::journal::reverse_manual_journal;
use crate::posting::{
    DateRange, PeriodSelector, StatementKind, balance_sheet, commit_reversal, profit_and_loss,
};
use crate::testing::{ChartLedger, chart_ledger, date, key, today, utc};

fn strict() -> LedgerPolicy {
    LedgerPolicy {
        year_reopen_allowed: false,
        adjustment_period_allowed: false,
        lock_move_back_allowed: false,
        back_posting_limit: BackPostingLimit::RefusedAfterFollowingPeriodEnds,
        max_year_months: 12,
        first_year_max_months: None,
        cessation_max_months: None,
    }
}

fn open_year(c: &mut ChartLedger, adjustment: bool) -> FiscalYearId {
    let spec = FiscalYearSpec {
        book_id: c.book_id,
        start: date("2030-01-01"),
        end: date("2030-12-31"),
        adjustment_period: adjustment,
        long_year: None,
    };
    create_fiscal_year(
        &mut c.test.ledger,
        &spec,
        &test_actor(),
        utc("2030-01-01T09:00:00Z"),
    )
    .expect("a fiscal year")
}

fn lock(c: &mut ChartLedger, on: &str, reason: Option<&str>, at: &str) -> Result<LockReceipt, LedgerError> {
    let change = LockChange {
        book_id: c.book_id,
        date: date(on),
        reason: reason.map(|text| Reason::new(text).expect("a reason")),
    };
    set_lock_date(&mut c.test.ledger, &change, &test_actor(), utc(at))
}

/// A manual journal Dr 6000, Cr 1010 of `amount` on `on`, posted with `current` as the date.
fn rent(
    c: &mut ChartLedger,
    on: &str,
    amount: &str,
    key_text: &str,
    current: &str,
) -> Result<crate::posting::CommitReceipt, LedgerError> {
    use crate::journal::{post_manual_journal_draft, save_manual_journal_draft};
    let input = c.journal(on, &[("6000", amount), ("1010", &format!("-{amount}"))], "rent");
    let draft = save_manual_journal_draft(&mut c.test.ledger, &input, None, &test_actor())?;
    post_manual_journal_draft(
        &mut c.test.ledger,
        draft,
        CurrentDate(date(current)),
        &test_actor(),
        &key(key_text),
        utc(&format!("{current}T09:00:00Z")),
    )
}

fn actions(c: &ChartLedger) -> Vec<(i64, String)> {
    let mut statement = c
        .test
        .ledger
        .connection
        .prepare("SELECT seq, action FROM l1_audit_event ORDER BY seq")
        .expect("prepares");
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("queries")
        .collect::<Result<_, _>>()
        .expect("reads")
}

fn posting_of(c: &ChartLedger, document: crate::posting::DocumentId, code: &str) -> i64 {
    let account = c.account(code);
    c.test
        .ledger
        .connection
        .query_row(
            "SELECT COALESCE(SUM(amount_minor), 0) FROM l1_posting WHERE document_id = ?1 AND account_id = ?2",
            [document.0, account.0],
            |row| row.get(0),
        )
        .expect("sums")
}

fn range(from: &str, to: &str) -> PeriodSelector {
    PeriodSelector::Range(DateRange {
        start: date(from),
        end: date(to),
    })
}

#[test]
fn inv_l07_the_close_zeroes_profit_and_loss_into_retained_earnings() {
    let mut c = chart_ledger();
    c.post_js();
    let year = open_year(&mut c, false);
    let first = build_year_end_close(&c.test.ledger, year, None).expect("builds");
    let again = build_year_end_close(&c.test.ledger, year, None).expect("builds again");
    assert_eq!(first, again, "the second build is identical");
    assert_eq!(first.header.dates.date, date("2030-12-31"));
    assert!(!first.header.adjustment);
    let before = actions(&c).len();
    let receipt = close_year(
        &mut c.test.ledger,
        year,
        None,
        &test_actor(),
        &key("close-2030"),
        utc("2030-12-31T09:00:00Z"),
        today(),
    )
    .expect("closes");
    assert_eq!(receipt.journal_code, "CL");
    assert_eq!(receipt.number, 1);
    // Dr 4000 300000, Cr 6000 120000, Cr 3100 180000.
    assert_eq!(posting_of(&c, receipt.document_id, "4000"), 300_000);
    assert_eq!(posting_of(&c, receipt.document_id, "6000"), -120_000);
    assert_eq!(posting_of(&c, receipt.document_id, "3100"), -180_000);
    // The lock date is the year end; the audit rows are contiguous.
    assert_eq!(
        list_fiscal_years(&c.test.ledger, c.book_id).expect("lists").lock_date,
        Some(date("2030-12-31"))
    );
    let rows = actions(&c);
    let tail: Vec<&str> = rows[before..].iter().map(|row| row.1.as_str()).collect();
    assert_eq!(tail, ["DOCUMENT_POSTED", "LOCK_DATE_MOVED", "YEAR_CLOSED"]);
    assert_eq!(rows[before + 2].0 - rows[before].0, 2, "one contiguous range");
    // Profit and loss excludes the close; the balance sheet has no current earnings.
    let pl = profit_and_loss(&c.test.ledger, c.book_id, &range("2030-01-01", "2030-12-31"))
        .expect("p and l");
    assert_eq!(pl.kind, StatementKind::ProfitAndLoss);
    let result = pl
        .lines
        .iter()
        .find(|line| line.cell.row_key == "result")
        .expect("a result");
    assert_eq!(result.amount.minor, -180_000);
    assert_eq!(result.display.text, "1800.00");
    let sheet = balance_sheet(&c.test.ledger, c.book_id, date("2030-12-31")).expect("sheet");
    assert_eq!(sheet.current_earnings, None, "no current earnings line (D-176)");
    let total = |key: &str| {
        sheet
            .lines
            .iter()
            .find(|line| line.cell.row_key == key)
            .map(|line| line.amount.minor)
            .expect("a total")
    };
    assert_eq!(total("total.asset"), 680_000);
    assert_eq!(total("total.equity"), -680_000);
    assert_eq!(
        close_year(
            &mut c.test.ledger,
            year,
            None,
            &test_actor(),
            &key("close-again"),
            utc("2030-12-31T09:05:00Z"),
            today(),
        )
        .expect_err("closed already")
        .code(),
        "YearAlreadyClosed"
    );
}

#[test]
fn inv_l10_the_lock_date_refuses_postings_and_a_dated_reversal() {
    let mut c = chart_ledger();
    let [_, j2, _] = c.post_js();
    open_year(&mut c, false);
    lock(&mut c, "2030-01-31", None, "2030-02-01T09:00:00Z").expect("a forward move");
    assert_eq!(
        rent(&mut c, "2030-01-31", "50.00", "k1", "2030-02-03")
            .expect_err("locked")
            .code(),
        "DateLocked"
    );
    rent(&mut c, "2030-02-01", "50.00", "k2", "2030-02-03").expect("after the lock date");
    let before = c.written();
    assert_eq!(
        reverse_manual_journal(
            &mut c.test.ledger,
            j2.document_id,
            Some(date("2030-01-20")),
            &test_actor(),
            &key("r1"),
            utc("2030-02-03T09:00:00Z"),
        )
        .expect_err("a dated reversal on the lock")
        .code(),
        "DateLocked"
    );
    assert_eq!(c.written(), before, "nothing was written");
    let reversal = reverse_manual_journal(
        &mut c.test.ledger,
        j2.document_id,
        None,
        &test_actor(),
        &key("r2"),
        utc("2030-02-03T09:00:00Z"),
    )
    .expect("an undated reversal");
    let dated: String = c
        .test
        .ledger
        .connection
        .query_row(
            "SELECT date FROM l1_document WHERE document_id = ?1",
            [reversal.document_id.0],
            |row| row.get(0),
        )
        .expect("a date");
    assert_eq!(dated, "2030-02-03", "the original date is on or before the lock date");
    // A move back needs a reason and the person's own passphrase, re-entered.
    assert_eq!(
        lock(&mut c, "2029-12-31", None, "2030-02-04T09:00:00Z")
            .expect_err("no reason")
            .code(),
        "ReasonRequired"
    );
    assert_eq!(
        lock(&mut c, "2029-12-31", Some("opened in error"), "2030-02-04T09:00:00Z")
            .expect_err("no passphrase")
            .code(),
        "PassphraseRequired"
    );
    use aurion_l0_platform::crypto::{Credential, DataKey, KdfParams, KeySlotSet, wrap_key};
    let slot = wrap_key(&DataKey([7; 32]), &Credential::Passphrase("right".to_owned()), &KdfParams::floor([1; 16]))
        .expect("a slot");
    let own = KeySlotSet { slots: vec![slot] };
    assert_eq!(PassphraseChecked::verify(&own, "wrong").expect_err("wrong").code(), "PassphraseWrong");
    let checked = PassphraseChecked::verify(&own, "right").expect("the right passphrase");
    let change = LockChange {
        book_id: c.book_id,
        date: date("2029-12-31"),
        reason: Some(Reason::new("opened in error").expect("a reason")),
    };
    let moved = move_lock_date_back(&mut c.test.ledger, &change, &test_actor(), utc("2030-02-04T09:00:00Z"), &checked)
        .expect("with a reason and the passphrase");
    assert_eq!((moved.previous, moved.new), (Some(date("2030-01-31")), date("2029-12-31")));
    let payload: String = c
        .test
        .ledger
        .connection
        .query_row(
            "SELECT reason FROM l1_lock_date_version ORDER BY lock_version_id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("a reason");
    assert_eq!(payload, "opened in error");
}

#[test]
fn inv_l12_a_closed_year_reopens_only_by_reopen_year() {
    let mut c = chart_ledger();
    c.post_js();
    let year = open_year(&mut c, false);
    lock(&mut c, "2030-11-30", None, "2030-11-30T09:00:00Z").expect("a lock");
    let closed = close_year(
        &mut c.test.ledger,
        year,
        None,
        &test_actor(),
        &key("close-2030"),
        utc("2030-12-31T09:00:00Z"),
        today(),
    )
    .expect("closes");
    assert_eq!(
        list_fiscal_years(&c.test.ledger, c.book_id).expect("lists").lock_date,
        Some(date("2030-12-31"))
    );
    // An ordinary reversal of the close is refused.
    let before = c.written();
    let refused = commit_reversal(
        &mut c.test.ledger,
        crate::posting::ReversalRequest {
            document_id: closed.document_id,
            date: None,
            provenance: crate::posting::ProvenanceFacts::authored(&test_actor(), utc("2031-01-02T09:00:00Z")),
        },
        &test_actor(),
        &key("rev-close"),
        utc("2031-01-02T09:00:00Z"),
    );
    assert_eq!(refused.expect_err("refused").code(), "CloseReversalRefused");
    assert_eq!(
        lock(&mut c, "2030-06-30", Some("why"), "2031-01-02T09:00:00Z")
            .expect_err("before the close")
            .code(),
        "BeforeUnreversedClose"
    );
    assert_eq!(
        rent(&mut c, "2030-12-31", "10.00", "k1", "2031-01-02")
            .expect_err("locked")
            .code(),
        "DateLocked"
    );
    assert_eq!(c.written(), before, "nothing was written by the refusals");
    let mark = actions(&c).len();
    let reason = Reason::new("a late invoice").expect("a reason");
    let reopened = reopen_year(
        &mut c.test.ledger,
        year,
        &reason,
        &test_actor(),
        &key("reopen-2030"),
        utc("2031-01-03T09:00:00Z"),
    )
    .expect("reopens");
    assert_eq!(
        list_fiscal_years(&c.test.ledger, c.book_id).expect("lists").lock_date,
        Some(date("2030-12-30"))
    );
    for code in ["4000", "6000", "3100"] {
        assert_eq!(
            posting_of(&c, reopened.document_id, code),
            -posting_of(&c, closed.document_id, code),
            "the reversal negates the close on {code}"
        );
    }
    let rows = actions(&c);
    let tail: Vec<&str> = rows[mark..].iter().map(|row| row.1.as_str()).collect();
    assert_eq!(tail, ["DOCUMENT_REVERSED", "LOCK_DATE_MOVED", "YEAR_REOPENED"]);
    assert!(!list_fiscal_years(&c.test.ledger, c.book_id).expect("lists").years[0].closed);
    rent(&mut c, "2030-12-31", "10.00", "k2", "2031-01-03").expect("the year end is open again");
    assert_eq!(
        rent(&mut c, "2030-12-15", "10.00", "k3", "2031-01-03")
            .expect_err("still locked")
            .code(),
        "DateLocked"
    );
    // The year can be closed again.
    close_year(
        &mut c.test.ledger,
        year,
        None,
        &test_actor(),
        &key("close-again"),
        utc("2031-01-04T09:00:00Z"),
        today(),
    )
    .expect("closes again");
    let list = list_fiscal_years(&c.test.ledger, c.book_id).expect("lists");
    assert!(list.years[0].closed);
    assert_eq!(list.lock_date, Some(date("2030-12-31")));
}

#[test]
fn inv_l15_the_default_policy_allows_everything_it_lists() {
    let mut c = chart_ledger();
    c.post_js();
    let year = open_year(&mut c, true);
    // An adjustment-flagged journal at the year end sits in the adjustment period.
    let mut input = c.journal("2030-12-31", &[("6000", "10.00"), ("1010", "-10.00")], "adj");
    input.adjustment = true;
    let draft = crate::journal::save_manual_journal_draft(&mut c.test.ledger, &input, None, &test_actor())
        .expect("a draft");
    crate::journal::post_manual_journal_draft(
        &mut c.test.ledger,
        draft,
        today(),
        &test_actor(),
        &key("adj"),
        utc("2030-12-31T09:00:00Z"),
    )
    .expect("an adjustment journal");
    let closed = close_year(
        &mut c.test.ledger,
        year,
        None,
        &test_actor(),
        &key("close"),
        utc("2030-12-31T09:30:00Z"),
        today(),
    )
    .expect("closes");
    let header: bool = c
        .test
        .ledger
        .connection
        .query_row(
            "SELECT adjustment FROM l1_document WHERE document_id = ?1",
            [closed.document_id.0],
            |row| row.get(0),
        )
        .expect("a flag");
    assert!(header, "the close of a year with an adjustment period carries the flag");
    reopen_year(
        &mut c.test.ledger,
        year,
        &Reason::new("again").expect("a reason"),
        &test_actor(),
        &key("reopen"),
        utc("2031-01-02T09:00:00Z"),
    )
    .expect("reopens");
    use aurion_l0_platform::crypto::{Credential, DataKey, KdfParams, KeySlotSet, wrap_key};
    let slot = wrap_key(&DataKey([7; 32]), &Credential::Passphrase("pass".to_owned()), &KdfParams::floor([1; 16]))
        .expect("a slot");
    let checked = PassphraseChecked::verify(&KeySlotSet { slots: vec![slot] }, "pass").expect("the passphrase");
    let change = LockChange {
        book_id: c.book_id,
        date: date("2030-11-30"),
        reason: Some(Reason::new("earlier").expect("a reason")),
    };
    move_lock_date_back(&mut c.test.ledger, &change, &test_actor(), utc("2031-01-02T10:00:00Z"), &checked)
        .expect("a move back");
    rent(&mut c, "2030-12-05", "10.00", "late", "2031-03-05").expect("no back-posting limit");
}

#[test]
fn inv_l15_a_strict_policy_refuses_what_it_lists() {
    let mut c = chart_ledger_with(strict());
    c.post_js();
    // A fiscal year with an adjustment period, and a year over twelve months.
    let with_adjustment = FiscalYearSpec {
        book_id: c.book_id,
        start: date("2031-01-01"),
        end: date("2031-12-31"),
        adjustment_period: true,
        long_year: None,
    };
    assert_eq!(
        create_fiscal_year(&mut c.test.ledger, &with_adjustment, &test_actor(), utc("2030-01-01T09:00:00Z"))
            .expect_err("no adjustment period")
            .code(),
        "AdjustmentPeriodNotAllowed"
    );
    let long = FiscalYearSpec {
        book_id: c.book_id,
        start: date("2031-01-01"),
        end: date("2032-06-30"),
        adjustment_period: false,
        long_year: None,
    };
    assert_eq!(
        create_fiscal_year(&mut c.test.ledger, &long, &test_actor(), utc("2030-01-01T09:00:00Z"))
            .expect_err("eighteen months")
            .code(),
        "YearTooLong"
    );
    let year = open_year(&mut c, false);
    // An adjustment-flagged journal needs a year with an adjustment period.
    let mut input = c.journal("2030-12-31", &[("6000", "10.00"), ("1010", "-10.00")], "adj");
    input.adjustment = true;
    let draft = crate::journal::save_manual_journal_draft(&mut c.test.ledger, &input, None, &test_actor())
        .expect("a draft");
    assert_eq!(
        crate::journal::post_manual_journal_draft(
            &mut c.test.ledger,
            draft,
            today(),
            &test_actor(),
            &key("adj"),
            utc("2030-12-31T09:00:00Z"),
        )
        .expect_err("no adjustment period")
        .code(),
        "NoAdjustmentPeriod"
    );
    // Back-posting: with the current date 2030-03-05 the February period has ended.
    assert_eq!(
        rent(&mut c, "2030-01-15", "10.00", "jan", "2030-03-05")
            .expect_err("back-posting")
            .code(),
        "BackPostingRefused"
    );
    rent(&mut c, "2030-02-15", "10.00", "feb", "2030-03-05").expect("February still takes a posting");
    lock(&mut c, "2030-02-28", None, "2030-03-05T09:00:00Z").expect("a lock");
    assert_eq!(
        lock(&mut c, "2030-01-31", Some("why"), "2030-03-06T09:00:00Z")
            .expect_err("no move back")
            .code(),
        "MoveBackNotAllowed"
    );
    close_year(
        &mut c.test.ledger,
        year,
        None,
        &test_actor(),
        &key("close"),
        utc("2031-01-10T09:00:00Z"),
        CurrentDate(date("2031-01-10")),
    )
    .expect("closes");
    assert_eq!(
        reopen_year(
            &mut c.test.ledger,
            year,
            &Reason::new("why").expect("a reason"),
            &test_actor(),
            &key("reopen"),
            utc("2031-01-11T09:00:00Z"),
        )
        .expect_err("no reopen")
        .code(),
        "ReopenNotAllowed"
    );
    let before = ledger_policy(&c.test.ledger, c.book_id, date("2031-01-11")).expect("a policy");
    let relaxed = LedgerPolicy {
        year_reopen_allowed: true,
        ..before
    };
    assert_eq!(
        apply_ledger_policy(
            &mut c.test.ledger,
            c.book_id,
            &relaxed,
            &PolicySource::Default,
            &test_actor(),
            utc("2031-01-11T09:00:00Z"),
        )
        .expect_err("a relaxation")
        .code(),
        "RelaxationRefused"
    );
    assert_eq!(
        ledger_policy(&c.test.ledger, c.book_id, date("2031-01-12")).expect("a policy"),
        before,
        "the policy is unchanged"
    );
}

/// A chart ledger whose first policy version is `policy`.
fn chart_ledger_with(policy: LedgerPolicy) -> ChartLedger {
    use crate::chart::{AccountFlag, AccountInput, AccountType, save_account};
    use std::collections::BTreeSet;
    let mut test = empty_ledger();
    let book_id = create_book_with_policy(
        &mut test.ledger,
        &BookSpec {
            entity_name: "Policy".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        },
        &test_actor(),
        &policy,
        "fixture",
    )
    .expect("a book");
    let chart: &[(&str, AccountType, &[AccountFlag])] = &[
        ("1010", AccountType::Asset, &[]),
        ("3000", AccountType::Equity, &[AccountFlag::RestrictedEquity]),
        ("3100", AccountType::Equity, &[AccountFlag::RetainedEarnings]),
        ("4000", AccountType::Income, &[]),
        ("6000", AccountType::Expense, &[]),
    ];
    for (code, account_type, flags) in chart {
        save_account(
            &mut test.ledger,
            &AccountInput {
                account_id: None,
                code: (*code).to_owned(),
                name: (*code).to_owned(),
                alt_name: None,
                account_type: *account_type,
                flags: flags.iter().copied().collect::<BTreeSet<_>>(),
                analysis_class: None,
                active: true,
            },
            &test_actor(),
            utc("2030-01-01T09:00:00Z"),
        )
        .expect("an account");
    }
    ChartLedger { test, book_id }
}

#[test]
fn a_tightening_is_accepted_and_a_relaxation_is_refused_whatever_the_source() {
    let mut c = chart_ledger();
    let current = ledger_policy(&c.test.ledger, c.book_id, date("2030-01-01")).expect("a policy");
    assert_eq!(current, LedgerPolicy::default_policy());
    let tighter = LedgerPolicy {
        back_posting_limit: BackPostingLimit::RefusedAfterFollowingPeriodEnds,
        ..current
    };
    let receipt = apply_ledger_policy(
        &mut c.test.ledger,
        c.book_id,
        &tighter,
        &PolicySource::Default,
        &test_actor(),
        utc("2030-02-01T09:00:00Z"),
    )
    .expect("a tightening");
    assert_eq!(receipt.version, 2);
    assert_eq!(
        apply_ledger_policy(
            &mut c.test.ledger,
            c.book_id,
            &current,
            &PolicySource::Default,
            &test_actor(),
            utc("2030-02-02T09:00:00Z"),
        )
        .expect_err("back to no limit")
        .code(),
        "RelaxationRefused"
    );
    let rows = actions(&c);
    assert_eq!(rows.last().map(|row| row.1.as_str()), Some("POLICY_CHANGED"));
}

#[test]
fn statutory_periods_move_between_open_and_finalised() {
    let mut c = chart_ledger();
    let spec = StatutoryPeriodSpec {
        book_id: c.book_id,
        obligation: MANUAL_OBLIGATION.to_owned(),
        code: "2030-Q1".to_owned(),
        start: date("2030-01-01"),
        end: date("2030-03-31"),
    };
    let id = define_statutory_period(&mut c.test.ledger, &spec, &test_actor(), utc("2030-01-01T09:00:00Z"))
        .expect("defines");
    assert_eq!(
        define_statutory_period(
            &mut c.test.ledger,
            &StatutoryPeriodSpec {
                start: date("2030-03-31"),
                end: date("2030-06-30"),
                code: "overlap".to_owned(),
                ..spec.clone()
            },
            &test_actor(),
            utc("2030-01-01T09:01:00Z"),
        )
        .expect_err("overlaps")
        .code(),
        "OverlapsPeriod"
    );
    assert_eq!(
        define_statutory_period(
            &mut c.test.ledger,
            &StatutoryPeriodSpec {
                start: date("2030-07-01"),
                end: date("2030-06-30"),
                code: "backwards".to_owned(),
                ..spec.clone()
            },
            &test_actor(),
            utc("2030-01-01T09:02:00Z"),
        )
        .expect_err("a backwards range")
        .code(),
        "InvalidRange"
    );
    let filter = StatutoryPeriodFilter {
        book_id: c.book_id,
        obligation: None,
        containing: Some(date("2030-02-15")),
        state: None,
    };
    assert_eq!(
        list_statutory_periods(&c.test.ledger, &filter).expect("lists")[0].state,
        StatutoryPeriodState::Open
    );
    let to = |state, reason: Option<&str>| StatutoryTransition {
        statutory_period_id: id,
        to: state,
        reason: reason.map(|text| Reason::new(text).expect("a reason")),
    };
    assert_eq!(
        transition_statutory_period(
            &mut c.test.ledger,
            &to(StatutoryPeriodState::Open, None),
            &test_actor(),
            utc("2030-04-01T09:00:00Z"),
        )
        .expect_err("already open")
        .code(),
        "TransitionNotAllowed"
    );
    transition_statutory_period(
        &mut c.test.ledger,
        &to(StatutoryPeriodState::Finalised, None),
        &test_actor(),
        utc("2030-04-01T09:00:00Z"),
    )
    .expect("finalises");
    assert_eq!(
        transition_statutory_period(
            &mut c.test.ledger,
            &to(StatutoryPeriodState::Open, None),
            &test_actor(),
            utc("2030-04-02T09:00:00Z"),
        )
        .expect_err("no reason")
        .code(),
        "ReasonRequired"
    );
    transition_statutory_period(
        &mut c.test.ledger,
        &to(StatutoryPeriodState::Open, Some("a correction")),
        &test_actor(),
        utc("2030-04-02T09:00:00Z"),
    )
    .expect("reopens with a reason");
    let rows = actions(&c);
    let changes = rows
        .iter()
        .filter(|row| row.1 == "STATUTORY_PERIOD_CHANGED")
        .count();
    assert_eq!(changes, 2);
}

#[test]
fn a_management_slice_is_a_selector_for_management_queries() {
    let mut c = chart_ledger();
    c.post_js();
    let slice = define_management_slice(
        &mut c.test.ledger,
        &ManagementSliceSpec {
            book_id: c.book_id,
            name: "Jan 10 to Feb 20".to_owned(),
            start: date("2030-01-10"),
            end: date("2030-02-20"),
        },
        &test_actor(),
        utc("2030-02-21T09:00:00Z"),
    )
    .expect("defines");
    let by_slice = profit_and_loss(&c.test.ledger, c.book_id, &PeriodSelector::Slice(slice))
        .expect("a slice is a management selector");
    let by_range = profit_and_loss(&c.test.ledger, c.book_id, &range("2030-01-10", "2030-02-20"))
        .expect("the same dates");
    assert_eq!(
        by_slice.lines.iter().map(|line| line.amount.minor).collect::<Vec<_>>(),
        by_range.lines.iter().map(|line| line.amount.minor).collect::<Vec<_>>()
    );
    assert_eq!(
        define_management_slice(
            &mut c.test.ledger,
            &ManagementSliceSpec {
                book_id: c.book_id,
                name: "backwards".to_owned(),
                start: date("2030-02-20"),
                end: date("2030-01-10"),
            },
            &test_actor(),
            utc("2030-02-21T09:01:00Z"),
        )
        .expect_err("invalid")
        .code(),
        "InvalidRange"
    );
    assert_eq!(list_management_slices(&c.test.ledger, c.book_id).expect("lists").len(), 1);
}

#[test]
fn fiscal_years_may_not_overlap_and_the_period_records_are_insert_only() {
    let mut c = chart_ledger();
    open_year(&mut c, false);
    let overlapping = FiscalYearSpec {
        book_id: c.book_id,
        start: date("2030-12-31"),
        end: date("2031-11-30"),
        adjustment_period: false,
        long_year: None,
    };
    assert_eq!(
        create_fiscal_year(&mut c.test.ledger, &overlapping, &test_actor(), utc("2030-01-02T09:00:00Z"))
            .expect_err("overlaps")
            .code(),
        "OverlapsYear"
    );
    lock(&mut c, "2030-01-31", None, "2030-02-01T09:00:00Z").expect("a lock");
    let connection = &c.test.ledger.connection;
    for sql in [
        "UPDATE l1_fiscal_year SET end_date = '2030-06-30'",
        "DELETE FROM l1_fiscal_year",
        "UPDATE l1_ledger_policy_version SET max_year_months = 99",
        "DELETE FROM l1_ledger_policy_version",
        "UPDATE l1_lock_date_version SET lock_date = '2031-01-01'",
        "DELETE FROM l1_lock_date_version",
    ] {
        let error = connection.execute(sql, []).expect_err(sql);
        assert!(error.to_string().contains("insert-only"), "{sql}: {error}");
    }
}

// ---- S09: the long-year exceptions of the policy and the numbering scheme ----

/// A policy that lists a first-year exception of 18 months, as a pack may.
fn lists_first_year() -> LedgerPolicy {
    LedgerPolicy {
        first_year_max_months: Some(18),
        ..LedgerPolicy::default_policy()
    }
}

fn long_year_spec(c: &ChartLedger, start: &str, end: &str, kind: Option<LongYearKind>) -> FiscalYearSpec {
    FiscalYearSpec {
        book_id: c.book_id,
        start: date(start),
        end: date(end),
        adjustment_period: false,
        long_year: kind,
    }
}

fn create_year(c: &mut ChartLedger, spec: &FiscalYearSpec) -> Result<FiscalYearId, LedgerError> {
    create_fiscal_year(&mut c.test.ledger, spec, &test_actor(), utc("2030-01-01T09:00:00Z"))
}

#[test]
fn inv_l15_an_eighteen_month_year_needs_an_exception_the_policy_lists() {
    // Vault B: the default policy lists no exception.
    let mut b = chart_ledger_with(LedgerPolicy::default_policy());
    let plain = long_year_spec(&b, "2030-01-01", "2031-06-30", None);
    assert_eq!(create_year(&mut b, &plain).expect_err("too long").code(), "YearTooLong");
    let first = long_year_spec(&b, "2030-01-01", "2031-06-30", Some(LongYearKind::FirstYear));
    assert_eq!(
        create_year(&mut b, &first).expect_err("not listed").code(),
        "LongYearExceptionNotAllowed"
    );
    // Vault C: a policy that lists FirstYear at 18 months accepts it.
    let mut c = chart_ledger_with(lists_first_year());
    let accepted = long_year_spec(&c, "2030-01-01", "2031-06-30", Some(LongYearKind::FirstYear));
    create_year(&mut c, &accepted).expect("a first year of eighteen months");
}

#[test]
fn a_listed_exception_has_its_own_limit_and_other_kinds_stay_unlisted() {
    let mut c = chart_ledger_with(lists_first_year());
    let nineteen = long_year_spec(&c, "2030-01-01", "2031-07-31", Some(LongYearKind::FirstYear));
    assert_eq!(create_year(&mut c, &nineteen).expect_err("over 18").code(), "YearTooLong");
    let cessation = long_year_spec(&c, "2030-01-01", "2031-06-30", Some(LongYearKind::Cessation));
    assert_eq!(
        create_year(&mut c, &cessation).expect_err("not listed").code(),
        "LongYearExceptionNotAllowed"
    );
    let thirteen_plain = long_year_spec(&c, "2030-01-01", "2031-01-31", None);
    assert_eq!(create_year(&mut c, &thirteen_plain).expect_err("plain").code(), "YearTooLong");
    // A plain year still passes, with or without the exception named.
    let plain_ok = long_year_spec(&c, "2030-01-01", "2030-12-31", None);
    create_year(&mut c, &plain_ok).expect("a plain year");
}

#[test]
fn the_long_year_limits_persist_with_the_policy_version() {
    let c = chart_ledger_with(LedgerPolicy {
        first_year_max_months: Some(18),
        cessation_max_months: Some(15),
        ..LedgerPolicy::default_policy()
    });
    let read = ledger_policy(&c.test.ledger, c.book_id, date("2030-01-01")).expect("a policy");
    assert_eq!(read.first_year_max_months, Some(18));
    assert_eq!(read.cessation_max_months, Some(15));
    assert_eq!(
        read.long_year_max(LongYearKind::FirstYear),
        Some(18),
    );
}

#[test]
fn adding_or_lengthening_an_exception_relaxes_the_policy_and_removing_one_does_not() {
    let none = LedgerPolicy::default_policy();
    let eighteen = lists_first_year();
    let twenty = LedgerPolicy {
        first_year_max_months: Some(20),
        ..LedgerPolicy::default_policy()
    };
    assert!(none.relaxed_by(&eighteen));
    assert!(eighteen.relaxed_by(&twenty));
    assert!(!eighteen.relaxed_by(&none));
    assert!(!eighteen.relaxed_by(&eighteen));
    let cessation = LedgerPolicy {
        cessation_max_months: Some(15),
        ..LedgerPolicy::default_policy()
    };
    assert!(none.relaxed_by(&cessation));
}

#[test]
fn applying_a_policy_that_adds_an_exception_is_refused_as_a_relaxation() {
    let mut c = chart_ledger();
    let error = apply_ledger_policy(
        &mut c.test.ledger,
        c.book_id,
        &lists_first_year(),
        &PolicySource::Pack(lists_first_year()),
        &test_actor(),
        utc("2030-02-01T09:00:00Z"),
    )
    .expect_err("a relaxation");
    assert_eq!(error.code(), "RelaxationRefused");
    // Nothing was written: the policy in force is still the default.
    let current = ledger_policy(&c.test.ledger, c.book_id, date("2030-02-01")).expect("a policy");
    assert_eq!(current, LedgerPolicy::default_policy());
}

#[test]
fn the_numbering_scheme_is_continuous_until_per_fiscal_year_is_set_and_each_choice_is_kept() {
    use crate::journal::{NumberingScheme, numbering_scheme, set_numbering_scheme};
    let c = chart_ledger();
    let connection = c.test.ledger.sqlite();
    assert_eq!(numbering_scheme(connection, c.book_id).expect("a scheme"), NumberingScheme::Continuous);
    set_numbering_scheme(connection, c.book_id, NumberingScheme::Continuous, date("2030-01-01"))
        .expect("continuous is accepted");
    set_numbering_scheme(connection, c.book_id, NumberingScheme::PerFiscalYear, date("2030-01-01"))
        .expect("per fiscal year is accepted from S12");
    assert_eq!(numbering_scheme(connection, c.book_id).expect("a scheme"), NumberingScheme::PerFiscalYear);
    let update = connection.execute("UPDATE l1_numbering_scheme_version SET scheme = 'continuous'", []);
    assert!(update.expect_err("insert-only").to_string().contains("insert-only"));
}

fn year(c: &mut ChartLedger, start: &str, end: &str) {
    let spec = FiscalYearSpec {
        book_id: c.book_id,
        start: date(start),
        end: date(end),
        adjustment_period: false,
        long_year: None,
    };
    create_fiscal_year(&mut c.test.ledger, &spec, &test_actor(), utc("2030-01-01T09:00:00Z"))
        .expect("a fiscal year");
}

fn per_fiscal_year(c: &mut ChartLedger) {
    use crate::journal::{NumberingScheme, set_numbering_scheme};
    let book = c.book_id;
    set_numbering_scheme(c.test.ledger.sqlite(), book, NumberingScheme::PerFiscalYear, date("2030-01-01"))
        .expect("per fiscal year");
}

/// (internal number, prefix, per-year number) of every GJ document, in posting order.
fn stored_numbers(c: &ChartLedger) -> Vec<(i64, Option<String>, Option<i64>)> {
    c.test
        .ledger
        .connection
        .prepare("SELECT number, number_prefix, fiscal_number FROM l1_document ORDER BY document_id")
        .expect("prepares")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("queries")
        .map(|row| row.expect("a row"))
        .collect()
}

#[test]
fn per_fiscal_year_numbers_restart_in_each_year_with_the_year_as_prefix() {
    let mut c = chart_ledger();
    year(&mut c, "2030-01-01", "2030-12-31");
    year(&mut c, "2031-01-01", "2031-12-31");
    per_fiscal_year(&mut c);
    let current = "2031-06-01";
    let first = rent(&mut c, "2030-03-01", "10.00", "a", current).expect("posts");
    let second = rent(&mut c, "2031-03-01", "10.00", "b", current).expect("posts");
    let third = rent(&mut c, "2030-04-01", "10.00", "c", current).expect("posts");
    let fourth = rent(&mut c, "2031-04-01", "10.00", "d", current).expect("posts");
    let seen: Vec<(i64, Option<&str>)> = [&first, &second, &third, &fourth]
        .iter()
        .map(|receipt| (receipt.number, receipt.number_prefix.as_deref()))
        .collect();
    assert_eq!(
        seen,
        vec![(1, Some("2030")), (1, Some("2031")), (2, Some("2030")), (2, Some("2031"))]
    );
    // The journal keeps its own gapless running number beside the per-year one.
    assert_eq!(
        stored_numbers(&c),
        vec![
            (1, Some("2030".to_owned()), Some(1)),
            (2, Some("2031".to_owned()), Some(1)),
            (3, Some("2030".to_owned()), Some(2)),
            (4, Some("2031".to_owned()), Some(2)),
        ]
    );
    // A replay of the same key returns the same displayed number.
    let again = rent(&mut c, "2030-03-01", "10.00", "a", current).expect("replays");
    assert!(again.replayed);
    assert_eq!((again.number, again.number_prefix.as_deref()), (1, Some("2030")));
}

#[test]
fn a_refused_post_takes_no_number_and_a_date_outside_every_year_is_no_fiscal_year() {
    let mut c = chart_ledger();
    year(&mut c, "2030-01-01", "2030-12-31");
    per_fiscal_year(&mut c);
    let current = "2030-06-01";
    rent(&mut c, "2030-02-01", "10.00", "a", current).expect("posts");
    let refused = rent(&mut c, "2032-02-01", "10.00", "b", current).expect_err("no year");
    assert_eq!(refused.code(), "NoFiscalYear");
    let next = rent(&mut c, "2030-03-01", "10.00", "c", current).expect("posts");
    assert_eq!((next.number, next.number_prefix.as_deref()), (2, Some("2030")));
    assert_eq!(stored_numbers(&c).len(), 2);
    assert_eq!(stored_numbers(&c)[1].0, 2, "the journal number has no gap");
}

#[test]
fn a_book_with_no_fiscal_year_cannot_post_under_per_fiscal_year() {
    let mut c = chart_ledger();
    per_fiscal_year(&mut c);
    let refused = rent(&mut c, "2030-02-01", "10.00", "a", "2030-06-01").expect_err("no year");
    assert_eq!(refused.code(), "NoFiscalYear");
    assert!(stored_numbers(&c).is_empty());
}

#[test]
fn a_continuous_book_leaves_the_prefix_and_the_per_year_number_empty() {
    let mut c = chart_ledger();
    year(&mut c, "2030-01-01", "2030-12-31");
    let receipt = rent(&mut c, "2030-02-01", "10.00", "a", "2030-06-01").expect("posts");
    assert_eq!((receipt.number, receipt.number_prefix), (1, None));
    assert_eq!(stored_numbers(&c), vec![(1, None, None)]);
}

#[test]
fn a_statutory_period_is_prepared_only_through_the_prepare_step() {
    use crate::posting::{LayerTag, with_unit};
    let mut c = chart_ledger();
    let spec = StatutoryPeriodSpec {
        book_id: c.book_id,
        obligation: MANUAL_OBLIGATION.to_owned(),
        code: "2030-Q1".to_owned(),
        start: date("2030-01-01"),
        end: date("2030-03-31"),
    };
    let id = define_statutory_period(&mut c.test.ledger, &spec, &test_actor(), utc("2030-01-01T09:00:00Z"))
        .expect("defines");
    let to = |state, reason: Option<&str>| StatutoryTransition {
        statutory_period_id: id,
        to: state,
        reason: reason.map(|text| Reason::new(text).expect("a reason")),
    };
    // A person cannot move a period to Prepared directly.
    assert_eq!(
        transition_statutory_period(
            &mut c.test.ledger,
            &to(StatutoryPeriodState::Prepared, None),
            &test_actor(),
            utc("2030-04-01T09:00:00Z"),
        )
        .expect_err("not directly")
        .code(),
        "TransitionNotAllowed"
    );
    let state_of = |c: &ChartLedger| {
        let filter = StatutoryPeriodFilter {
            book_id: c.book_id,
            obligation: None,
            containing: Some(date("2030-02-15")),
            state: None,
        };
        list_statutory_periods(&c.test.ledger, &filter).expect("lists")[0].state
    };
    with_unit(&mut c.test.ledger, &test_actor(), LayerTag::L3, |unit| {
        unit.prepare_statutory_period(id, utc("2030-04-01T09:01:00Z"))
    })
    .expect("prepares");
    assert_eq!(state_of(&c), StatutoryPeriodState::Prepared);
    // Preparing twice is refused.
    assert_eq!(
        with_unit(&mut c.test.ledger, &test_actor(), LayerTag::L3, |unit| {
            unit.prepare_statutory_period(id, utc("2030-04-01T09:02:00Z"))
        })
        .expect_err("already prepared")
        .code(),
        "TransitionNotAllowed"
    );
    // Prepared goes to Finalised without a reason, and back to Open only with one.
    transition_statutory_period(
        &mut c.test.ledger,
        &to(StatutoryPeriodState::Finalised, None),
        &test_actor(),
        utc("2030-04-02T09:00:00Z"),
    )
    .expect("finalises a prepared period");
    assert_eq!(state_of(&c), StatutoryPeriodState::Finalised);
    // Open goes to Finalised directly too (INV-S11 step 4).
    let other = define_statutory_period(
        &mut c.test.ledger,
        &StatutoryPeriodSpec {
            code: "2030-Q2".to_owned(),
            start: date("2030-04-01"),
            end: date("2030-06-30"),
            ..spec
        },
        &test_actor(),
        utc("2030-04-03T09:00:00Z"),
    )
    .expect("defines Q2");
    transition_statutory_period(
        &mut c.test.ledger,
        &StatutoryTransition { statutory_period_id: other, to: StatutoryPeriodState::Finalised, reason: None },
        &test_actor(),
        utc("2030-04-03T09:01:00Z"),
    )
    .expect("open finalises");
}
