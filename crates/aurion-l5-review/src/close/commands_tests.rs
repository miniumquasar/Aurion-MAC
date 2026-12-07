//! `build_checklist` and `close_month` as commands, run on a session over the test ledger.

use aurion_l1_ledger::audit::{AuditFilter, list_events};
use aurion_l1_ledger::period::{LockChange, list_fiscal_years, set_lock_date};
use aurion_l1_ledger::posting::CurrentDate;
use aurion_l1_ledger::{Date, UtcTimestamp};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session, roles_of};

use super::commands::{build, close};
use super::testing::{Bench, bench, date, utc};
use super::*;

struct FixedClock;

impl Clock for FixedClock {
    fn today(&self) -> CurrentDate {
        CurrentDate(date("2030-03-05"))
    }
    fn now(&self) -> UtcTimestamp {
        utc("2030-03-05T09:00:00Z")
    }
}

fn month() -> CloseMonth {
    "2030-02".parse().expect("a month")
}

/// A session over a ledger whose only open question is what a test changes.
fn session_of(b: Bench) -> Session {
    b.into_session()
}

fn quiet() -> Bench {
    let mut b = bench();
    b.backup_made("2030-02-20T09:00:00Z");
    b
}

fn lock_of(session: &Session) -> Option<Date> {
    list_fiscal_years(session.connection(), session.book_id())
        .expect("reads")
        .lock_date
}

fn rows(session: &Session) -> usize {
    list_events(session.connection(), &AuditFilter::default())
        .expect("lists")
        .len()
}

fn code(error: CommandError) -> (String, String) {
    match error {
        CommandError::Vault { code, detail } => (code, detail),
        other => (other.code().to_owned(), String::new()),
    }
}

#[test]
fn a_clear_month_is_closed_by_moving_the_lock_to_its_end_once() {
    let mut session = session_of(quiet());
    let checklist = build(
        &mut session,
        BuildChecklistArgs { month: month() },
        &FixedClock,
    )
    .expect("builds");
    assert!(checklist.is_clear(), "{:?}", checklist.failing());
    assert_eq!(lock_of(&session), None);
    let before = rows(&session);
    let done = close(
        &mut session,
        CloseMonthArgs {
            month: month(),
            digest: checklist.digest.clone(),
        },
        &FixedClock,
    )
    .expect("closes");
    assert!(done.moved);
    assert_eq!(done.lock_date, date("2030-02-28"));
    assert_eq!(lock_of(&session), Some(date("2030-02-28")));
    assert_eq!(rows(&session), before + 1, "one LOCK_DATE_MOVED row");
    // A second close of the same month moves nothing and writes nothing.
    let again = close(
        &mut session,
        CloseMonthArgs {
            month: month(),
            digest: checklist.digest,
        },
        &FixedClock,
    )
    .expect("closes");
    assert!(!again.moved);
    assert_eq!(rows(&session), before + 1);
}

#[test]
fn a_digest_that_is_not_the_one_shown_refuses_with_checklist_changed_and_writes_nothing() {
    let mut session = session_of(quiet());
    let before = rows(&session);
    let refused = close(
        &mut session,
        CloseMonthArgs {
            month: month(),
            digest: "0".repeat(64),
        },
        &FixedClock,
    )
    .expect_err("refused");
    assert_eq!(code(refused).0, "ChecklistChanged");
    assert_eq!(lock_of(&session), None);
    assert_eq!(rows(&session), before);
}

#[test]
fn a_failing_item_refuses_with_checklist_not_clear_naming_it_and_writes_nothing() {
    // No backup has been made: the backup item fails.
    let mut session = session_of(bench());
    let checklist = build(
        &mut session,
        BuildChecklistArgs { month: month() },
        &FixedClock,
    )
    .expect("builds");
    assert_eq!(checklist.failing(), [item_ids::BACKUP_AGE]);
    let before = rows(&session);
    let refused = close(
        &mut session,
        CloseMonthArgs {
            month: month(),
            digest: checklist.digest,
        },
        &FixedClock,
    )
    .expect_err("refused");
    assert_eq!(
        code(refused),
        ("ChecklistNotClear".to_owned(), "backup_age".to_owned())
    );
    assert_eq!(lock_of(&session), None);
    assert_eq!(rows(&session), before);
}

#[test]
fn a_lock_date_already_after_the_month_end_is_left_where_it_is() {
    let mut session = session_of(quiet());
    let book = session.book_id();
    let (ledger, actor) = session.parts();
    set_lock_date(
        ledger,
        &LockChange {
            book_id: book,
            date: date("2030-04-30"),
            reason: None,
        },
        actor,
        utc("2030-03-01T09:00:00Z"),
    )
    .expect("locks");
    let checklist = build(
        &mut session,
        BuildChecklistArgs { month: month() },
        &FixedClock,
    )
    .expect("builds");
    let done = close(
        &mut session,
        CloseMonthArgs {
            month: month(),
            digest: checklist.digest,
        },
        &FixedClock,
    )
    .expect("closes");
    assert!(!done.moved);
    assert_eq!(lock_of(&session), Some(date("2030-04-30")));
}

#[test]
fn the_two_commands_register_once_and_their_roles_are_the_reviewing_ones() {
    let mut commands = Commands::new();
    register(&mut commands).expect("registers");
    assert!(commands.is_registered(CommandName::BuildChecklist));
    assert!(commands.is_registered(CommandName::CloseMonth));
    assert_eq!(
        register(&mut commands).map_err(|e| e.code().to_owned()),
        Err("DuplicateCommand".to_owned())
    );
    assert_eq!(
        roles_of(CommandName::CloseMonth),
        &[Role::Owner, Role::Reviewer]
    );
    assert!(roles_of(CommandName::BuildChecklist).contains(&Role::Viewer));
}
