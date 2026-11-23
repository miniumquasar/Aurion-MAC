//! Tests of the S12 stage B additions of `chart`: tracking categories and
//! values, each with a version history, never deleted (INV-L16 extended).

use super::*;
use crate::audit::testing::test_actor;
use crate::audit::{AuditFilter, AuditRange, list_events, verify_chain};
use crate::connection::testing::{TestLedger, empty_ledger};

fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

fn ledger_with_book() -> TestLedger {
    let mut test = empty_ledger();
    create_book(
        &mut test.ledger,
        &BookSpec {
            entity_name: "AURION development".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        },
        &test_actor(),
    )
    .expect("creates the book");
    test
}

fn category(id: Option<TrackingCategoryId>, name: &str, active: bool) -> TrackingInput {
    TrackingInput::Category {
        category_id: id,
        name: name.to_owned(),
        active,
    }
}

fn value(
    id: Option<TrackingValueId>,
    category_id: TrackingCategoryId,
    name: &str,
    active: bool,
) -> TrackingInput {
    TrackingInput::Value {
        value_id: id,
        category_id,
        name: name.to_owned(),
        active,
    }
}

fn save(test: &mut TestLedger, input: &TrackingInput) -> Result<MasterDataReceipt, LedgerError> {
    save_tracking(
        &mut test.ledger,
        input,
        &test_actor(),
        utc("2030-01-05T09:00:00Z"),
    )
}

fn category_id(receipt: &MasterDataReceipt) -> TrackingCategoryId {
    receipt
        .object_ref
        .strip_prefix("tracking_category:")
        .expect("a category ref")
        .parse()
        .expect("an id")
}

fn value_id(receipt: &MasterDataReceipt) -> TrackingValueId {
    receipt
        .object_ref
        .strip_prefix("tracking_value:")
        .expect("a value ref")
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

fn audit_rows(test: &TestLedger) -> usize {
    list_events(&test.ledger, &AuditFilter::default())
        .expect("lists")
        .len()
}

#[test]
fn a_new_category_and_a_new_value_are_version_1_with_one_audit_row_each() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Department", true)).expect("saves");
    assert_eq!(made.object_ref, "tracking_category:1");
    assert_eq!((made.version, made.before_digest.is_none()), (1, true));
    let id = category_id(&made);
    let sales = save(&mut test, &value(None, id, "Sales", true)).expect("saves");
    assert_eq!(sales.object_ref, "tracking_value:1");
    assert_eq!((sales.version, sales.before_digest.is_none()), (1, true));
    assert_ne!(made.after_digest, sales.after_digest);

    let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 2);
    for event in &events {
        assert_eq!(event.action.as_str(), "MASTER_DATA_CHANGED");
        assert_eq!(event.utc, utc("2030-01-05T09:00:00Z"));
    }
    assert_eq!(events[0].object_ref, "tracking_category:1");
    assert_eq!(events[1].object_ref, "tracking_value:1");
    verify_chain(&test.ledger, &AuditRange::ALL).expect("the chain verifies");
}

#[test]
fn renaming_a_value_adds_version_2_beside_version_1_and_binds_both_digests() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Department", true)).expect("saves");
    let id = category_id(&made);
    let created = save(&mut test, &value(None, id, "Sales", true)).expect("saves");
    let value_ref = value_id(&created);

    let renamed = save(&mut test, &value(Some(value_ref), id, "Field sales", true)).expect("saves");
    assert_eq!(renamed.object_ref, "tracking_value:1");
    assert_eq!(renamed.version, 2);
    assert_eq!(
        renamed.before_digest.as_deref(),
        Some(created.after_digest.as_str())
    );
    assert_ne!(renamed.after_digest, created.after_digest);
    assert_eq!(audit_rows(&test), 3);

    let versions: Vec<(i64, String)> = test
        .ledger
        .connection
        .prepare("SELECT version, name FROM l1_tracking_value_version ORDER BY version")
        .expect("prepares")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("queries")
        .map(|row| row.expect("a row"))
        .collect();
    assert_eq!(
        versions,
        vec![(1, "Sales".to_owned()), (2, "Field sales".to_owned())]
    );
    let listed = list_tracking(&test.ledger).expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].values.len(), 1);
    assert_eq!(listed[0].values[0].name, "Field sales");
}

#[test]
fn archiving_a_value_keeps_it_and_a_category_can_be_archived_too() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Project", true)).expect("saves");
    let id = category_id(&made);
    let created = save(&mut test, &value(None, id, "Alpha", true)).expect("saves");
    save(
        &mut test,
        &value(Some(value_id(&created)), id, "Alpha", false),
    )
    .expect("archives");
    save(&mut test, &category(Some(id), "Project", false)).expect("archives");
    let listed = list_tracking(&test.ledger).expect("lists");
    assert!(!listed[0].active);
    assert!(!listed[0].values[0].active);
    assert_eq!(count(&test, "l1_tracking_value"), 1);
    assert_eq!(count(&test, "l1_tracking_value_version"), 2);
    assert_eq!(count(&test, "l1_tracking_category_version"), 2);
}

#[test]
fn version_rows_and_identities_cannot_be_updated_or_deleted() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Department", true)).expect("saves");
    let id = category_id(&made);
    let created = save(&mut test, &value(None, id, "Sales", true)).expect("saves");
    save(&mut test, &value(Some(value_id(&created)), id, "Field", true)).expect("saves");
    save(&mut test, &category(Some(id), "Dept", true)).expect("saves");

    let raw = test.raw();
    for statement in [
        "UPDATE l1_tracking_value_version SET name = 'x' WHERE version = 1",
        "UPDATE l1_tracking_value_version SET active = 0 WHERE version = 2",
        "DELETE FROM l1_tracking_value_version WHERE version = 1",
        "DELETE FROM l1_tracking_value_version WHERE version = 2",
        "DELETE FROM l1_tracking_value WHERE value_id = 1",
        "UPDATE l1_tracking_value SET category_id = 2 WHERE value_id = 1",
        "UPDATE l1_tracking_category_version SET name = 'x' WHERE version = 1",
        "DELETE FROM l1_tracking_category_version WHERE version = 2",
        "DELETE FROM l1_tracking_category WHERE category_id = 1",
        "UPDATE l1_tracking_category SET book_id = 2 WHERE category_id = 1",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("insert-only"), "{refused}");
    }
    assert_eq!(count(&test, "l1_tracking_value_version"), 2);
    assert_eq!(count(&test, "l1_tracking_category_version"), 2);
}

#[test]
fn a_category_name_is_unique_in_the_book_and_a_value_name_in_its_category() {
    let mut test = ledger_with_book();
    let first = save(&mut test, &category(None, "Department", true)).expect("saves");
    let first_id = category_id(&first);
    let other = save(&mut test, &category(None, "Project", true)).expect("saves");
    let other_id = category_id(&other);
    save(&mut test, &value(None, first_id, "Sales", true)).expect("saves");
    let before = audit_rows(&test);

    assert_eq!(
        save(&mut test, &category(None, "Department", true)),
        Err(LedgerError::NameTaken)
    );
    assert_eq!(
        save(&mut test, &category(Some(other_id), "Department", true)),
        Err(LedgerError::NameTaken)
    );
    assert_eq!(
        save(&mut test, &value(None, first_id, "Sales", true)),
        Err(LedgerError::NameTaken)
    );
    // The same value name in another category is fine.
    save(&mut test, &value(None, other_id, "Sales", true)).expect("saves");
    assert_eq!(audit_rows(&test), before + 1);
    assert_eq!(count(&test, "l1_tracking_category_version"), 2);
}

#[test]
fn a_name_needs_text_and_an_unknown_or_foreign_id_is_refused_with_nothing_written() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Department", true)).expect("saves");
    let id = category_id(&made);
    let created = save(&mut test, &value(None, id, "Sales", true)).expect("saves");
    let other = save(&mut test, &category(None, "Project", true)).expect("saves");
    let before = audit_rows(&test);

    for input in [
        category(None, "", true),
        category(None, " Padded", true),
        value(None, id, "", true),
        value(None, id, "Trailing ", true),
    ] {
        assert_eq!(save(&mut test, &input), Err(LedgerError::ShapeInvalid));
    }
    // A value cannot move to another category.
    assert_eq!(
        save(
            &mut test,
            &value(Some(value_id(&created)), category_id(&other), "Sales", true)
        ),
        Err(LedgerError::ShapeInvalid)
    );
    // An unknown category or value.
    assert_eq!(
        save(&mut test, &category(Some("99".parse().expect("id")), "X", true)),
        Err(LedgerError::NotFound)
    );
    assert_eq!(
        save(&mut test, &value(Some("99".parse().expect("id")), id, "X", true)),
        Err(LedgerError::NotFound)
    );
    assert_eq!(
        save(&mut test, &value(None, "99".parse().expect("id"), "X", true)),
        Err(LedgerError::NotFound)
    );
    assert_eq!(audit_rows(&test), before);
    assert_eq!(count(&test, "l1_tracking_value_version"), 1);
}

#[test]
fn a_new_active_value_under_an_archived_category_is_refused() {
    let mut test = ledger_with_book();
    let made = save(&mut test, &category(None, "Department", true)).expect("saves");
    let id = category_id(&made);
    save(&mut test, &category(Some(id), "Department", false)).expect("archives");
    assert_eq!(
        save(&mut test, &value(None, id, "Sales", true)),
        Err(LedgerError::ShapeInvalid)
    );
    // An archived value under the archived category is allowed.
    save(&mut test, &value(None, id, "Old", false)).expect("saves");
}

#[test]
fn a_tracking_input_has_a_tagged_wire_shape() {
    let input = category(None, "Department", true);
    let text = serde_json::to_string(&input).expect("serializes");
    assert_eq!(
        text,
        r#"{"kind":"category","name":"Department","active":true}"#
    );
    let parsed: TrackingInput = serde_json::from_str(
        r#"{"kind":"value","category_id":"3","name":"Sales","active":true}"#,
    )
    .expect("parses");
    assert_eq!(
        parsed,
        value(None, "3".parse().expect("id"), "Sales", true)
    );
    assert!(
        serde_json::from_str::<TrackingInput>(
            r#"{"kind":"category","name":"A","active":true,"extra":1}"#
        )
        .is_err()
    );
}
