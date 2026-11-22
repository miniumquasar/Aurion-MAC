//! Tests of the chart: the book, account saves, version history, flags.

use std::collections::BTreeSet;

use super::*;
use crate::audit::testing::test_actor;
use crate::audit::{AuditFilter, AuditRange, list_events, verify_chain};
use crate::canonical::sha256_hex;
use crate::connection::testing::{TestLedger, empty_ledger};

fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

fn gbp_book() -> BookSpec {
    BookSpec {
        entity_name: "AURION development".to_owned(),
        base_currency: aurion_money::currency("GBP").expect("GBP"),
    }
}

fn ledger_with_book() -> TestLedger {
    let mut test = empty_ledger();
    create_book(&mut test.ledger, &gbp_book(), &test_actor()).expect("creates the book");
    test
}

fn account(code: &str, name: &str, account_type: AccountType) -> AccountInput {
    AccountInput {
        account_id: None,
        code: code.to_owned(),
        name: name.to_owned(),
        alt_name: None,
        account_type,
        flags: BTreeSet::new(),
        analysis_class: None,
        active: true,
    }
}

fn with_flags(mut input: AccountInput, flags: &[AccountFlag]) -> AccountInput {
    input.flags = flags.iter().copied().collect();
    input
}

fn save(test: &mut TestLedger, input: &AccountInput) -> Result<MasterDataReceipt, LedgerError> {
    save_account(
        &mut test.ledger,
        input,
        &test_actor(),
        utc("2030-01-01T09:00:00Z"),
    )
}

fn id_of(receipt: &MasterDataReceipt) -> AccountId {
    receipt
        .object_ref
        .strip_prefix("account:")
        .expect("an account ref")
        .parse()
        .expect("an id")
}

fn count(test: &TestLedger, table: &str) -> i64 {
    test.ledger
        .connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("counts")
}

#[test]
fn create_book_makes_one_entity_one_book_and_the_journals_gj_sj_pj_cl_and_ob_and_no_audit_row() {
    let mut test = empty_ledger();
    assert_eq!(book(&test.ledger), Err(LedgerError::NotFound));

    let book_id = create_book(&mut test.ledger, &gbp_book(), &test_actor()).expect("creates");
    assert_eq!(book_id.to_string(), "1");

    let found = book(&test.ledger).expect("the book");
    assert_eq!(found.book_id, book_id);
    assert_eq!(found.entity_name, "AURION development");
    assert_eq!(found.base_currency.alpha3(), "GBP");

    assert_eq!(count(&test, "l1_entity"), 1);
    assert_eq!(count(&test, "l1_book"), 1);
    let journals: Vec<(String, String)> = test
        .ledger
        .connection
        .prepare("SELECT code, name FROM l1_journal ORDER BY journal_id")
        .expect("prepares")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("queries")
        .collect::<Result<_, _>>()
        .expect("reads");
    assert_eq!(
        journals,
        [
            ("GJ".to_owned(), "General".to_owned()),
            ("SJ".to_owned(), "Sales".to_owned()),
            ("PJ".to_owned(), "Purchases".to_owned()),
            ("CL".to_owned(), "Closing".to_owned()),
            ("OB".to_owned(), "Opening balances".to_owned()),
        ]
    );
    assert_eq!(count(&test, "l1_audit_event"), 0, "no audit row (D-151)");
}

#[test]
fn a_second_book_is_refused_and_creates_nothing() {
    let mut test = ledger_with_book();
    let other = BookSpec {
        entity_name: "Another".to_owned(),
        base_currency: aurion_money::currency("USD").expect("USD"),
    };
    assert_eq!(
        create_book(&mut test.ledger, &other, &test_actor()),
        Err(LedgerError::BookExists)
    );
    assert_eq!(count(&test, "l1_entity"), 1);
    assert_eq!(count(&test, "l1_book"), 1);
    assert_eq!(count(&test, "l1_journal"), 5);
    assert_eq!(
        book(&test.ledger).expect("the book").base_currency.alpha3(),
        "GBP"
    );
}

#[test]
fn a_book_needs_an_entity_name() {
    let mut test = empty_ledger();
    for name in ["", "   "] {
        let spec = BookSpec {
            entity_name: name.to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        };
        assert_eq!(
            create_book(&mut test.ledger, &spec, &test_actor()),
            Err(LedgerError::ShapeInvalid)
        );
    }
    assert_eq!(count(&test, "l1_book"), 0);
}

#[test]
fn the_base_currency_of_a_book_cannot_change() {
    let test = ledger_with_book();
    let raw = test.raw();
    for statement in [
        "UPDATE l1_book SET base_currency = 'USD'",
        "DELETE FROM l1_book",
        "UPDATE l1_entity SET name = 'x'",
        "DELETE FROM l1_journal",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("insert-only"), "{refused}");
    }
}

/// The canonical JSON of the first saved version in the test below, written
/// out by hand; its SHA-256 and the SHA-256 of the audit payload were taken
/// with Python's `hashlib`, not with this crate.
const VERSION_1_TEXT: &str = concat!(
    r#"{"account_id":"1","active":true,"code":"6000","name":"Rent","#,
    r#""restricted_equity":false,"retained_earnings":false,"suspense":false,"#,
    r#""type":"expense","version":1}"#
);
const VERSION_1_DIGEST: &str = "f2d4d4574c9438425f0736010ab754e8a48789472f7c506679a2fb6f0292a783";
const VERSION_1_PAYLOAD_DIGEST: &str =
    "baa11201ef61ceea9a95f93f0ef2e53945a4b115e7d8c57e45e80c3897fc49b5";
const VERSION_2_TEXT: &str = concat!(
    r#"{"account_id":"1","active":true,"alt_name":"Loyer","#,
    r#""analysis_class":"operating_expenses","code":"6000","control_kind":"tax","#,
    r#""name":"Rent and rates","restricted_equity":false,"retained_earnings":false,"#,
    r#""suspense":true,"type":"expense","version":2}"#
);
const VERSION_2_DIGEST: &str = "85a21f86b222d6f62ad122622b8134719b1de3a71681c6208bbcd5e877510f44";
const VERSION_2_PAYLOAD_DIGEST: &str =
    "07438d2efe4e2ba406a595e1fc2bb701a6df72e953acca8b562b48fff8177d3b";

#[test]
fn a_new_account_is_version_1_with_one_audit_row() {
    let mut test = ledger_with_book();
    let receipt = save(&mut test, &account("6000", "Rent", AccountType::Expense)).expect("saves");

    assert_eq!(sha256_hex(VERSION_1_TEXT.as_bytes()), VERSION_1_DIGEST);
    assert_eq!(
        receipt,
        MasterDataReceipt {
            object_ref: "account:1".to_owned(),
            version: 1,
            before_digest: None,
            after_digest: VERSION_1_DIGEST.to_owned(),
            audit_seq: 1,
        }
    );

    let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].seq, 1);
    assert_eq!(events[0].action.as_str(), "MASTER_DATA_CHANGED");
    assert_eq!(events[0].object_ref, "account:1");
    assert_eq!(events[0].utc, utc("2030-01-01T09:00:00Z"));
    assert_eq!(events[0].actor, test_actor().actor_ref());
    assert_eq!(events[0].payload_digest, VERSION_1_PAYLOAD_DIGEST);

    let accounts = list_accounts(&test.ledger, &ChartFilter::default()).expect("lists");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].account_id, id_of(&receipt));
    assert_eq!(accounts[0].code, "6000");
    assert_eq!(accounts[0].name, "Rent");
    assert_eq!(accounts[0].account_type, AccountType::Expense);
    assert!(accounts[0].flags.is_empty());
    assert!(accounts[0].active);
}

#[test]
fn a_change_adds_a_version_beside_the_unchanged_one_and_binds_both_digests() {
    let mut test = ledger_with_book();
    let created = save(&mut test, &account("6000", "Rent", AccountType::Expense)).expect("saves");
    let id = id_of(&created);

    let mut changed = with_flags(
        account("6000", "Rent and rates", AccountType::Expense),
        &[AccountFlag::ControlTax, AccountFlag::Suspense],
    );
    changed.account_id = Some(id);
    changed.alt_name = Some("Loyer".to_owned());
    changed.analysis_class = Some(AnalysisClass::OperatingExpenses);
    let receipt = save_account(
        &mut test.ledger,
        &changed,
        &test_actor(),
        utc("2030-01-26T09:00:00Z"),
    )
    .expect("saves");

    assert_eq!(sha256_hex(VERSION_2_TEXT.as_bytes()), VERSION_2_DIGEST);
    assert_eq!(
        receipt,
        MasterDataReceipt {
            object_ref: "account:1".to_owned(),
            version: 2,
            before_digest: Some(VERSION_1_DIGEST.to_owned()),
            after_digest: VERSION_2_DIGEST.to_owned(),
            audit_seq: 2,
        }
    );

    // Version 1 is still there, unchanged, beside version 2.
    let versions: Vec<(i64, String, Option<String>, i64)> = test
        .ledger
        .connection
        .prepare(
            "SELECT version, name, control_kind, suspense FROM l1_account_version \
             WHERE account_id = 1 ORDER BY version",
        )
        .expect("prepares")
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("queries")
        .collect::<Result<_, _>>()
        .expect("reads");
    assert_eq!(
        versions,
        [
            (1, "Rent".to_owned(), None, 0),
            (2, "Rent and rates".to_owned(), Some("tax".to_owned()), 1),
        ]
    );
    assert_eq!(count(&test, "l1_account"), 1);

    let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 2, "exactly one audit row per save");
    assert_eq!(events[1].action.as_str(), "MASTER_DATA_CHANGED");
    assert_eq!(events[1].object_ref, "account:1");
    assert_eq!(events[1].utc, utc("2030-01-26T09:00:00Z"));
    assert_eq!(events[1].payload_digest, VERSION_2_PAYLOAD_DIGEST);
    assert!(
        verify_chain(&test.ledger, &AuditRange::ALL)
            .expect("verifies")
            .ok
    );

    let accounts = list_accounts(&test.ledger, &ChartFilter::default()).expect("lists");
    assert_eq!(
        accounts.len(),
        1,
        "one account, shown as its newest version"
    );
    assert_eq!(accounts[0].name, "Rent and rates");
    assert_eq!(accounts[0].alt_name.as_deref(), Some("Loyer"));
    assert_eq!(
        accounts[0].analysis_class,
        Some(AnalysisClass::OperatingExpenses)
    );
    assert_eq!(
        accounts[0].flags,
        [AccountFlag::ControlTax, AccountFlag::Suspense]
            .into_iter()
            .collect()
    );
}

#[test]
fn saving_an_account_unchanged_still_adds_a_version() {
    let mut test = ledger_with_book();
    let created = save(&mut test, &account("6000", "Rent", AccountType::Expense)).expect("saves");
    let mut same = account("6000", "Rent", AccountType::Expense);
    same.account_id = Some(id_of(&created));
    let receipt = save(&mut test, &same).expect("saves");
    assert_eq!(receipt.version, 2);
    assert_eq!(count(&test, "l1_account_version"), 2);
    assert_eq!(count(&test, "l1_audit_event"), 2);
    assert_ne!(Some(receipt.after_digest), receipt.before_digest);
}

#[test]
fn version_rows_and_accounts_cannot_be_updated_or_deleted() {
    let mut test = ledger_with_book();
    let created = save(&mut test, &account("6000", "Rent", AccountType::Expense)).expect("saves");
    let mut renamed = account("6000", "Rent and rates", AccountType::Expense);
    renamed.account_id = Some(id_of(&created));
    save(&mut test, &renamed).expect("saves");

    let raw = test.raw();
    for statement in [
        "UPDATE l1_account_version SET name = 'x' WHERE version = 1",
        "UPDATE l1_account_version SET active = 0 WHERE version = 2",
        "DELETE FROM l1_account_version WHERE version = 1",
        "DELETE FROM l1_account_version WHERE version = 2",
        "DELETE FROM l1_account WHERE account_id = 1",
        "UPDATE l1_account SET book_id = 2 WHERE account_id = 1",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("insert-only"), "{refused}");
    }
    assert_eq!(count(&test, "l1_account_version"), 2);
    assert_eq!(count(&test, "l1_account"), 1);
}

#[test]
fn a_code_belongs_to_one_account_of_the_book() {
    let mut test = ledger_with_book();
    let rent = save(&mut test, &account("6000", "Rent", AccountType::Expense)).expect("saves");
    let cash = save(&mut test, &account("1010", "Cash", AccountType::Asset)).expect("saves");

    assert_eq!(
        save(&mut test, &account("6000", "Other", AccountType::Expense)),
        Err(LedgerError::CodeTaken),
        "a new account with a used code"
    );
    let mut onto_other = account("6000", "Cash", AccountType::Asset);
    onto_other.account_id = Some(id_of(&cash));
    assert_eq!(
        save(&mut test, &onto_other),
        Err(LedgerError::CodeTaken),
        "an account moved onto another account's code"
    );
    assert_eq!(count(&test, "l1_account"), 2, "nothing saved");
    assert_eq!(count(&test, "l1_account_version"), 2, "no version row");
    assert_eq!(count(&test, "l1_audit_event"), 2, "no audit row");

    // An account keeps its own code, and may move to a free one. Its old
    // code is then free again.
    let mut same_code = account("6000", "Rent and rates", AccountType::Expense);
    same_code.account_id = Some(id_of(&rent));
    save(&mut test, &same_code).expect("keeps its own code");
    let mut moved = account("6100", "Rent and rates", AccountType::Expense);
    moved.account_id = Some(id_of(&rent));
    save(&mut test, &moved).expect("moves to a free code");
    save(&mut test, &account("6000", "Light", AccountType::Expense)).expect("the old code is free");

    // A deactivated account still holds its code.
    let mut inactive = account("1010", "Cash", AccountType::Asset);
    inactive.account_id = Some(id_of(&cash));
    inactive.active = false;
    save(&mut test, &inactive).expect("deactivates");
    assert_eq!(
        save(
            &mut test,
            &account("1010", "Petty cash", AccountType::Asset)
        ),
        Err(LedgerError::CodeTaken)
    );
}

#[test]
fn flag_combinations_that_the_chart_refuses() {
    let mut test = ledger_with_book();

    // Two control kinds on one account.
    for pair in [
        [AccountFlag::ControlAr, AccountFlag::ControlAp],
        [AccountFlag::ControlTax, AccountFlag::ControlBank],
        [AccountFlag::ControlAr, AccountFlag::ControlBank],
    ] {
        assert_eq!(
            save(
                &mut test,
                &with_flags(account("1000", "Mixed", AccountType::Asset), &pair)
            ),
            Err(LedgerError::InvalidFlags),
            "{pair:?}"
        );
    }

    // Retained earnings or restricted equity on an account that is not
    // Equity.
    for account_type in [
        AccountType::Asset,
        AccountType::Liability,
        AccountType::Income,
        AccountType::Expense,
    ] {
        for flag in [AccountFlag::RetainedEarnings, AccountFlag::RestrictedEquity] {
            assert_eq!(
                save(
                    &mut test,
                    &with_flags(account("3100", "Wrong type", account_type), &[flag])
                ),
                Err(LedgerError::InvalidFlags),
                "{account_type:?} {flag:?}"
            );
        }
    }
    assert_eq!(count(&test, "l1_account"), 0, "nothing saved");
    assert_eq!(count(&test, "l1_audit_event"), 0);

    // On Equity both are accepted, even together.
    save(
        &mut test,
        &with_flags(
            account("3000", "Capital", AccountType::Equity),
            &[AccountFlag::RestrictedEquity],
        ),
    )
    .expect("restricted equity on Equity");
    save(
        &mut test,
        &with_flags(
            account("3100", "Retained earnings", AccountType::Equity),
            &[AccountFlag::RetainedEarnings],
        ),
    )
    .expect("retained earnings on Equity");
}

#[test]
fn a_book_has_one_active_receivables_and_one_active_payables_control() {
    let mut test = ledger_with_book();
    let ar = save(
        &mut test,
        &with_flags(
            account("1100", "Receivables", AccountType::Asset),
            &[AccountFlag::ControlAr],
        ),
    )
    .expect("the first AR control");
    save(
        &mut test,
        &with_flags(
            account("2000", "Payables", AccountType::Liability),
            &[AccountFlag::ControlAp],
        ),
    )
    .expect("the first AP control");

    let second_ar = with_flags(
        account("1101", "More receivables", AccountType::Asset),
        &[AccountFlag::ControlAr],
    );
    assert_eq!(save(&mut test, &second_ar), Err(LedgerError::InvalidFlags));
    assert_eq!(
        save(
            &mut test,
            &with_flags(
                account("2001", "More payables", AccountType::Liability),
                &[AccountFlag::ControlAp],
            )
        ),
        Err(LedgerError::InvalidFlags)
    );

    // The one AR control can be saved again: it is not a second one.
    let mut renamed = with_flags(
        account("1100", "Trade receivables", AccountType::Asset),
        &[AccountFlag::ControlAr],
    );
    renamed.account_id = Some(id_of(&ar));
    save(&mut test, &renamed).expect("the same AR control");

    // An inactive second AR control is not a second active one...
    let mut inactive = second_ar.clone();
    inactive.active = false;
    let parked = save(&mut test, &inactive).expect("an inactive AR control");
    // ...but it cannot become active while the first is.
    let mut activated = second_ar.clone();
    activated.account_id = Some(id_of(&parked));
    assert_eq!(save(&mut test, &activated), Err(LedgerError::InvalidFlags));
    // Once the first is inactive, it can.
    let mut retired = renamed.clone();
    retired.active = false;
    save(&mut test, &retired).expect("deactivates the first");
    save(&mut test, &activated).expect("the second becomes the one active AR control");

    // Tax and Bank control are not limited to one.
    for (code, flag) in [
        ("2200", AccountFlag::ControlTax),
        ("2210", AccountFlag::ControlTax),
        ("1000", AccountFlag::ControlBank),
        ("1001", AccountFlag::ControlBank),
    ] {
        save(
            &mut test,
            &with_flags(account(code, "Control", AccountType::Liability), &[flag]),
        )
        .expect("several Tax and Bank controls");
    }
}

#[test]
fn an_account_needs_a_code_and_a_name() {
    let mut test = ledger_with_book();
    // White space around a code or a name is a typing slip that would
    // make two accounts look alike: it is refused, not trimmed.
    for (code, name) in [
        ("", "Rent"),
        ("6000", ""),
        ("  ", "Rent"),
        ("6000", " "),
        (" 6000", "Rent"),
        ("6000 ", "Rent"),
        ("6000\t", "Rent"),
        ("6000", " Rent"),
        ("6000", "Rent "),
    ] {
        assert_eq!(
            save(&mut test, &account(code, name, AccountType::Expense)),
            Err(LedgerError::ShapeInvalid),
            "{code:?} {name:?}"
        );
    }
    assert_eq!(count(&test, "l1_account"), 0);
}

#[test]
fn an_unknown_account_or_a_missing_book_is_not_found() {
    let mut test = ledger_with_book();
    let mut unknown = account("6000", "Rent", AccountType::Expense);
    unknown.account_id = Some("42".parse().expect("an id"));
    assert_eq!(save(&mut test, &unknown), Err(LedgerError::NotFound));
    assert_eq!(count(&test, "l1_account"), 0);

    let mut no_book = empty_ledger();
    assert_eq!(
        save(&mut no_book, &account("6000", "Rent", AccountType::Expense)),
        Err(LedgerError::NotFound)
    );
    assert_eq!(
        list_accounts(&no_book.ledger, &ChartFilter::default()),
        Ok(Vec::new())
    );
}

#[test]
fn accounts_are_listed_in_code_order_and_filtered() {
    let mut test = ledger_with_book();
    for input in [
        with_flags(
            account("3000", "Capital", AccountType::Equity),
            &[AccountFlag::RestrictedEquity],
        ),
        with_flags(
            account("1000", "Bank", AccountType::Asset),
            &[AccountFlag::ControlBank],
        ),
        account("6000", "Rent", AccountType::Expense),
        with_flags(
            account("2200", "Tax", AccountType::Liability),
            &[AccountFlag::ControlTax, AccountFlag::Suspense],
        ),
        account("1010", "Cash", AccountType::Asset),
    ] {
        save(&mut test, &input).expect("saves");
    }
    let mut inactive = account("5000", "Purchases", AccountType::Expense);
    inactive.active = false;
    save(&mut test, &inactive).expect("saves");

    let codes = |filter: &ChartFilter| -> Vec<String> {
        list_accounts(&test.ledger, filter)
            .expect("lists")
            .into_iter()
            .map(|account| account.code)
            .collect()
    };
    assert_eq!(
        codes(&ChartFilter::default()),
        ["1000", "1010", "2200", "3000", "5000", "6000"]
    );
    assert_eq!(
        codes(&ChartFilter {
            account_type: Some(AccountType::Asset),
            ..ChartFilter::default()
        }),
        ["1000", "1010"]
    );
    assert_eq!(
        codes(&ChartFilter {
            active: Some(true),
            ..ChartFilter::default()
        }),
        ["1000", "1010", "2200", "3000", "6000"]
    );
    assert_eq!(
        codes(&ChartFilter {
            active: Some(false),
            ..ChartFilter::default()
        }),
        ["5000"]
    );
    assert_eq!(
        codes(&ChartFilter {
            flags: Some([AccountFlag::ControlTax].into_iter().collect()),
            ..ChartFilter::default()
        }),
        ["2200"]
    );
    assert_eq!(
        codes(&ChartFilter {
            flags: Some(
                [AccountFlag::ControlTax, AccountFlag::Suspense]
                    .into_iter()
                    .collect()
            ),
            ..ChartFilter::default()
        }),
        ["2200"]
    );
    assert_eq!(
        codes(&ChartFilter {
            flags: Some(
                [AccountFlag::ControlTax, AccountFlag::RestrictedEquity]
                    .into_iter()
                    .collect()
            ),
            ..ChartFilter::default()
        }),
        Vec::<String>::new(),
        "an account must carry every listed flag"
    );
    assert_eq!(
        codes(&ChartFilter {
            flags: Some(BTreeSet::new()),
            ..ChartFilter::default()
        }),
        ["1000", "1010", "2200", "3000", "5000", "6000"]
    );
    assert_eq!(
        codes(&ChartFilter {
            account_type: Some(AccountType::Expense),
            flags: None,
            active: Some(true),
        }),
        ["6000"]
    );
}

#[test]
fn an_account_input_has_the_wire_names_of_the_contract() {
    let input = with_flags(
        account("2200", "Tax", AccountType::Liability),
        &[AccountFlag::ControlTax],
    );
    assert_eq!(
        serde_json::to_string(&input).expect("serialises"),
        r#"{"code":"2200","name":"Tax","type":"liability","flags":["control_tax"],"active":true}"#
    );
    let back: AccountInput = serde_json::from_str(
        r#"{"account_id":"7","code":"2200","name":"Tax","type":"liability","flags":["control_tax"],"analysis_class":"other_current_liabilities","active":false}"#,
    )
    .expect("deserialises");
    assert_eq!(
        back.account_id.map(|id| id.to_string()).as_deref(),
        Some("7")
    );
    assert_eq!(
        back.analysis_class,
        Some(AnalysisClass::OtherCurrentLiabilities)
    );
    assert!(!back.active);
    assert!(
        serde_json::from_str::<AccountInput>(
            r#"{"code":"1","name":"x","type":"asset","active":true,"balance":"5"}"#
        )
        .is_err(),
        "an unknown field is refused"
    );
}
