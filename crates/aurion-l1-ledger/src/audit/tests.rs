//! Tests of the audit chain.

use super::testing::test_actor;
use super::*;
use crate::connection::testing::empty_ledger;

const ABC_DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

fn draft(action: &str, object_ref: &str, at: &str) -> AuditEventDraft {
    AuditEventDraft {
        action: AuditAction::new(action).expect("a closed-list action"),
        object_ref: object_ref.to_owned(),
        payload_digest: ABC_DIGEST.to_owned(),
        utc: utc(at),
    }
}

fn human() -> ActorRef {
    test_actor().actor_ref()
}

fn count(ledger: &LedgerConnection) -> i64 {
    ledger
        .connection
        .query_row("SELECT COUNT(*) FROM l1_audit_event", [], |row| row.get(0))
        .expect("counts")
}

#[test]
fn the_first_row_hashes_the_canonical_json_of_its_seven_fields() {
    let mut test = empty_ledger();
    let appended = append(
        &mut test.ledger,
        &draft("DOCUMENT_POSTED", "document:1", "2030-01-05T09:00:00Z"),
        &human(),
    )
    .expect("appends");

    // The canonical text, written out by hand from 05 section 6; its
    // SHA-256 was taken with `shasum -a 256`, not with this crate.
    let canonical = concat!(
        r#"{"action":"DOCUMENT_POSTED","actor":{"kind":"human","user_id":"1"},"#,
        r#""object_ref":"document:1","#,
        r#""payload_digest":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","#,
        r#""prev_hash":"0000000000000000000000000000000000000000000000000000000000000000","#,
        r#""seq":1,"utc":"2030-01-05T09:00:00Z"}"#
    );
    assert_eq!(
        crate::canonical::sha256_hex(canonical.as_bytes()),
        appended.hash
    );
    assert_eq!(appended.hash, FIRST_ROW_HASH);
    assert_eq!(appended.seq, 1);

    let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].prev_hash, ZERO_HASH);
    assert_eq!(events[0].hash, appended.hash);
    assert_eq!(events[0].utc, utc("2030-01-05T09:00:00Z"));
    assert_eq!(events[0].actor, human());
    assert_eq!(events[0].action.as_str(), "DOCUMENT_POSTED");
    assert_eq!(events[0].object_ref, "document:1");
    assert_eq!(events[0].payload_digest, ABC_DIGEST);
}

/// SHA-256 of the canonical text in the test above, from `shasum -a 256`.
const FIRST_ROW_HASH: &str = "e18136a13cda720d8dd9b3165804ff6ebcd717e8c28f0723f0bc3f9f1c622e06";

#[test]
fn each_row_holds_the_hash_of_the_row_before_it_and_the_sequence_has_no_gap() {
    let mut test = empty_ledger();
    let mut previous = ZERO_HASH.to_owned();
    for (index, at) in [
        "2030-01-05T09:00:00Z",
        "2030-01-15T09:00:00Z",
        "2030-01-20T09:00:00Z",
    ]
    .into_iter()
    .enumerate()
    {
        let object = format!("document:{}", index + 1);
        let appended = append(
            &mut test.ledger,
            &draft("DOCUMENT_POSTED", &object, at),
            &human(),
        )
        .expect("appends");
        assert_eq!(appended.seq, i64::try_from(index).expect("small") + 1);
        let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
        let last = events.last().expect("a row");
        assert_eq!(last.prev_hash, previous);
        assert_eq!(last.hash, appended.hash);
        assert_ne!(last.hash, previous);
        previous = appended.hash;
    }

    let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
    assert_eq!(
        verified,
        ChainVerification {
            ok: true,
            first_bad_seq: None,
            tail_hash: previous,
        }
    );
}

#[test]
fn an_empty_chain_verifies_with_a_zero_tail() {
    let test = empty_ledger();
    let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
    assert_eq!(
        verified,
        ChainVerification {
            ok: true,
            first_bad_seq: None,
            tail_hash: ZERO_HASH.to_owned(),
        }
    );
}

#[test]
fn a_code_outside_the_closed_vocabulary_is_not_an_action() {
    assert_eq!(
        AuditAction::new("DOCUMENT_EDITED"),
        Err(LedgerError::UnknownAction)
    );
    assert_eq!(AuditAction::new(""), Err(LedgerError::UnknownAction));
    assert_eq!(
        AuditAction::new("document_posted"),
        Err(LedgerError::UnknownAction)
    );
    assert_eq!(CLOSED_ACTIONS.len(), 34);
    for code in OWN_ACTIONS {
        assert!(CLOSED_ACTIONS.contains(code), "{code}");
    }
}

#[test]
fn an_unregistered_code_or_actor_kind_is_refused_and_writes_no_row() {
    let mut test = empty_ledger();

    // VAULT_OPENED is in the closed vocabulary but is not L1's own.
    let refused = append(
        &mut test.ledger,
        &draft("VAULT_OPENED", "vault:1", "2030-01-05T09:00:00Z"),
        &human(),
    );
    assert_eq!(refused, Err(LedgerError::UnknownAction));

    // `system` is a known kind, but nothing registered it.
    let refused = append(
        &mut test.ledger,
        &draft("DOCUMENT_POSTED", "document:1", "2030-01-05T09:00:00Z"),
        &ActorRef::NonHuman("system".to_owned()),
    );
    assert_eq!(refused, Err(LedgerError::UnknownAction));
    assert_eq!(count(&test.ledger), 0);

    register_actions(
        &mut test.ledger,
        &[
            AuditActionSpec::Action {
                code: "VAULT_OPENED".to_owned(),
                declared_by: "aurion-l4-practice".to_owned(),
            },
            AuditActionSpec::ActorKind {
                kind: "system".to_owned(),
                declared_by: "aurion-l5-review".to_owned(),
            },
        ],
    )
    .expect("registers");

    append(
        &mut test.ledger,
        &draft("VAULT_OPENED", "vault:1", "2030-01-05T09:00:00Z"),
        &ActorRef::NonHuman("system".to_owned()),
    )
    .expect("a registered code and kind append");
    let events = list_events(&test.ledger, &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].actor, ActorRef::NonHuman("system".to_owned()));

    // A registered kind does not make another kind known.
    let refused = append(
        &mut test.ledger,
        &draft("VAULT_OPENED", "vault:1", "2030-01-05T09:00:00Z"),
        &ActorRef::NonHuman("proposer_rule".to_owned()),
    );
    assert_eq!(refused, Err(LedgerError::UnknownAction));
    assert_eq!(count(&test.ledger), 1);
}

#[test]
fn registration_refuses_a_repeat_an_own_code_and_an_unknown_name() {
    let action = |code: &str| AuditActionSpec::Action {
        code: code.to_owned(),
        declared_by: "aurion-l4-practice".to_owned(),
    };
    let kind = |kind: &str| AuditActionSpec::ActorKind {
        kind: kind.to_owned(),
        declared_by: "aurion-l5-review".to_owned(),
    };
    let mut test = empty_ledger();

    assert_eq!(
        register_actions(&mut test.ledger, &[action("DOCUMENT_POSTED")]),
        Err(LedgerError::DuplicateAction),
        "a code that L1 owns"
    );
    assert_eq!(
        register_actions(&mut test.ledger, &[action("NOT_A_CODE")]),
        Err(LedgerError::UnknownAction)
    );
    assert_eq!(
        register_actions(&mut test.ledger, &[kind("robot")]),
        Err(LedgerError::UnknownAction)
    );
    assert_eq!(
        register_actions(
            &mut test.ledger,
            &[action("VAULT_OPENED"), action("VAULT_OPENED")]
        ),
        Err(LedgerError::DuplicateAction),
        "a code repeated in one call"
    );
    assert_eq!(
        register_actions(&mut test.ledger, &[kind("system"), kind("system")]),
        Err(LedgerError::DuplicateAction)
    );

    // A refused call registers none of its entries.
    assert_eq!(
        register_actions(
            &mut test.ledger,
            &[action("VAULT_CLOSED"), action("NOT_A_CODE")]
        ),
        Err(LedgerError::UnknownAction)
    );
    assert_eq!(
        append(
            &mut test.ledger,
            &draft("VAULT_CLOSED", "vault:1", "2030-01-05T09:00:00Z"),
            &human(),
        ),
        Err(LedgerError::UnknownAction)
    );

    register_actions(&mut test.ledger, &[action("VAULT_OPENED"), kind("system")])
        .expect("registers");
    assert_eq!(
        register_actions(&mut test.ledger, &[action("VAULT_OPENED")]),
        Err(LedgerError::DuplicateAction),
        "a code registered by an earlier call"
    );
    assert_eq!(
        register_actions(&mut test.ledger, &[kind("system")]),
        Err(LedgerError::DuplicateAction)
    );
    register_actions(&mut test.ledger, &[]).expect("an empty list registers nothing");
}

#[test]
fn a_draft_with_no_object_or_a_malformed_digest_is_refused() {
    let mut test = empty_ledger();
    let mut no_object = draft("DOCUMENT_POSTED", "", "2030-01-05T09:00:00Z");
    assert_eq!(
        append(&mut test.ledger, &no_object, &human()),
        Err(LedgerError::ShapeInvalid)
    );
    no_object.object_ref = "document:1".to_owned();
    for digest in [
        "",
        "abc",
        "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015a",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015adf",
        "ga7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    ] {
        let mut bad = no_object.clone();
        bad.payload_digest = digest.to_owned();
        assert_eq!(
            append(&mut test.ledger, &bad, &human()),
            Err(LedgerError::ShapeInvalid),
            "{digest:?}"
        );
    }
    assert_eq!(count(&test.ledger), 0);
}

fn three_rows() -> (crate::connection::testing::TestLedger, Vec<String>) {
    let mut test = empty_ledger();
    let mut hashes = Vec::new();
    for (index, at) in [
        "2030-01-05T09:00:00Z",
        "2030-01-15T09:00:00Z",
        "2030-01-20T09:00:00Z",
    ]
    .into_iter()
    .enumerate()
    {
        let object = format!("document:{}", index + 1);
        let appended = append(
            &mut test.ledger,
            &draft("DOCUMENT_POSTED", &object, at),
            &human(),
        )
        .expect("appends");
        hashes.push(appended.hash);
    }
    (test, hashes)
}

#[test]
fn audit_rows_cannot_be_updated_or_deleted() {
    let (test, _hashes) = three_rows();
    let raw = test.raw();
    for statement in [
        "UPDATE l1_audit_event SET payload_digest = 'x' WHERE seq = 2",
        "UPDATE l1_audit_event SET utc = '2031-01-01T00:00:00Z' WHERE seq = 1",
        "DELETE FROM l1_audit_event WHERE seq = 3",
        "DELETE FROM l1_audit_event",
    ] {
        let refused = raw.execute(statement, []).expect_err(statement);
        assert!(refused.to_string().contains("insert-only"), "{refused}");
    }
    assert_eq!(count(&test.ledger), 3);
}

#[test]
fn an_altered_row_is_the_first_bad_sequence_number() {
    let (test, hashes) = three_rows();
    let raw = test.raw();
    raw.execute_batch("DROP TRIGGER l1_audit_event_no_update")
        .expect("drops the trigger");
    let other = crate::canonical::sha256_hex(b"other");
    raw.execute(
        "UPDATE l1_audit_event SET payload_digest = ?1 WHERE seq = 2",
        [&other],
    )
    .expect("alters row 2");

    let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
    assert_eq!(
        verified,
        ChainVerification {
            ok: false,
            first_bad_seq: Some(2),
            tail_hash: hashes[0].clone(),
        }
    );

    // Row 1 alone still verifies; a run that starts at row 3 chains to the
    // stored hash of row 2 and verifies row 3 itself.
    let first = verify_chain(
        &test.ledger,
        &AuditRange {
            from_seq: 1,
            to_seq: Some(1),
        },
    )
    .expect("verifies");
    assert!(first.ok);
    let third = verify_chain(
        &test.ledger,
        &AuditRange {
            from_seq: 3,
            to_seq: None,
        },
    )
    .expect("verifies");
    assert!(third.ok);
    assert_eq!(third.tail_hash, hashes[2]);

    // Reading the altered row as an event fails too.
    assert_eq!(
        list_events(&test.ledger, &AuditFilter::default()),
        Err(LedgerError::ChainBroken)
    );
}

#[test]
fn every_altered_field_breaks_the_row() {
    for (column, value) in [
        ("utc", "2030-01-15T09:00:01Z"),
        ("actor", r#"{"kind":"human","user_id":"2"}"#),
        ("actor", r#"{"kind": "human", "user_id": "1"}"#),
        ("actor", r#"{"user_id":"1","kind":"human"}"#),
        ("action", "DOCUMENT_REVERSED"),
        ("object_ref", "document:9"),
        ("prev_hash", ZERO_HASH),
        ("hash", ZERO_HASH),
    ] {
        let (test, hashes) = three_rows();
        let raw = test.raw();
        raw.execute_batch("DROP TRIGGER l1_audit_event_no_update")
            .expect("drops the trigger");
        raw.execute(
            &format!("UPDATE l1_audit_event SET {column} = ?1 WHERE seq = 2"),
            [value],
        )
        .expect("alters row 2");
        let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
        assert_eq!(verified.first_bad_seq, Some(2), "{column} = {value}");
        assert!(!verified.ok, "{column}");
        assert_eq!(verified.tail_hash, hashes[0], "{column}");
    }
}

#[test]
fn a_missing_row_is_the_first_bad_sequence_number() {
    let (test, hashes) = three_rows();
    let raw = test.raw();
    raw.execute_batch("DROP TRIGGER l1_audit_event_no_delete")
        .expect("drops the trigger");
    raw.execute("DELETE FROM l1_audit_event WHERE seq = 2", [])
        .expect("deletes row 2");

    let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
    assert_eq!(
        verified,
        ChainVerification {
            ok: false,
            first_bad_seq: Some(2),
            tail_hash: hashes[0].clone(),
        }
    );

    // A run that starts after the hole has nothing to chain to.
    let third = verify_chain(
        &test.ledger,
        &AuditRange {
            from_seq: 3,
            to_seq: None,
        },
    )
    .expect("verifies");
    assert_eq!(third.first_bad_seq, Some(3));

    // With the first row gone, the chain is bad from sequence number 1.
    raw.execute("DELETE FROM l1_audit_event WHERE seq = 1", [])
        .expect("deletes row 1");
    let verified = verify_chain(&test.ledger, &AuditRange::ALL).expect("verifies");
    assert_eq!(verified.first_bad_seq, Some(1));
    assert_eq!(verified.tail_hash, ZERO_HASH);
}

#[test]
fn appending_to_a_broken_tail_is_refused_and_writes_nothing() {
    let (mut test, _hashes) = three_rows();
    let raw = test.raw();
    raw.execute_batch("DROP TRIGGER l1_audit_event_no_update")
        .expect("drops the trigger");
    raw.execute(
        "UPDATE l1_audit_event SET object_ref = 'document:9' WHERE seq = 3",
        [],
    )
    .expect("alters the tail");
    drop(raw);

    let refused = append(
        &mut test.ledger,
        &draft("DOCUMENT_POSTED", "document:4", "2030-01-21T09:00:00Z"),
        &human(),
    );
    assert_eq!(refused, Err(LedgerError::ChainBroken));
    assert_eq!(count(&test.ledger), 3);
}

#[test]
fn events_are_listed_in_chain_order_and_filtered() {
    let mut test = empty_ledger();
    let rows = [
        ("MASTER_DATA_CHANGED", "account:1"),
        ("DOCUMENT_POSTED", "document:1"),
        ("MASTER_DATA_CHANGED", "account:1"),
        ("DOCUMENT_REVERSED", "document:2"),
    ];
    for (action, object) in rows {
        append(
            &mut test.ledger,
            &draft(action, object, "2030-01-05T09:00:00Z"),
            &human(),
        )
        .expect("appends");
    }
    let seqs = |filter: &AuditFilter| -> Vec<i64> {
        list_events(&test.ledger, filter)
            .expect("lists")
            .iter()
            .map(|event| event.seq)
            .collect()
    };
    let action = |code: &str| AuditAction::new(code).expect("an action");

    assert_eq!(seqs(&AuditFilter::default()), [1, 2, 3, 4]);
    assert_eq!(
        seqs(&AuditFilter {
            actions: Some(vec![action("MASTER_DATA_CHANGED")]),
            object_ref: None,
        }),
        [1, 3]
    );
    assert_eq!(
        seqs(&AuditFilter {
            actions: Some(vec![action("DOCUMENT_POSTED"), action("DOCUMENT_REVERSED")]),
            object_ref: None,
        }),
        [2, 4]
    );
    assert_eq!(
        seqs(&AuditFilter {
            actions: None,
            object_ref: Some("account:1".to_owned()),
        }),
        [1, 3]
    );
    assert_eq!(
        seqs(&AuditFilter {
            actions: Some(vec![action("DOCUMENT_POSTED")]),
            object_ref: Some("account:1".to_owned()),
        }),
        Vec::<i64>::new()
    );
    assert_eq!(
        seqs(&AuditFilter {
            actions: Some(Vec::new()),
            object_ref: None,
        }),
        Vec::<i64>::new()
    );
}

#[test]
fn an_actor_has_the_canonical_form_of_d147() {
    let human = ActorRef::Human(UserId(7));
    assert_eq!(
        human.canonical().to_text(),
        r#"{"kind":"human","user_id":"7"}"#
    );
    let system = ActorRef::NonHuman("system".to_owned());
    assert_eq!(system.canonical().to_text(), r#"{"kind":"system"}"#);

    assert_eq!(
        serde_json::to_string(&human).expect("serialises"),
        r#"{"kind":"human","user_id":"7"}"#
    );
    assert_eq!(
        serde_json::to_string(&system).expect("serialises"),
        r#"{"kind":"system"}"#
    );
    let back: ActorRef =
        serde_json::from_str(r#"{"kind":"human","user_id":"7"}"#).expect("deserialises");
    assert_eq!(back, human);
    let back: ActorRef = serde_json::from_str(r#"{"kind":"system"}"#).expect("deserialises");
    assert_eq!(back, system);

    // A human with no user, a non-human with one, and an extra field name
    // no actor.
    for text in [
        r#"{"kind":"human"}"#,
        r#"{"kind":"system","user_id":"7"}"#,
        r#"{"kind":"human","user_id":"7","role":"owner"}"#,
        r#"{"user_id":"7"}"#,
        r#"{"kind":"human","user_id":7}"#,
    ] {
        assert!(serde_json::from_str::<ActorRef>(text).is_err(), "{text}");
        assert_eq!(ActorRef::from_canonical_text(text), None, "{text}");
    }
}

#[test]
fn a_human_actor_names_its_user_and_session() {
    let actor = test_actor();
    assert_eq!(actor.user_id(), UserId(1));
    assert_eq!(actor.session_ref().as_str(), "test-session");
    assert_eq!(actor.actor_ref(), ActorRef::Human(UserId(1)));
}
