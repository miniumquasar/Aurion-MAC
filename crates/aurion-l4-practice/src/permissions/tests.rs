//! Tests of authentication, the built-in user and authorization.

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::audit::{ActorRef, AuditActionSpec, AuditFilter, list_events};
use aurion_l1_ledger::chart;

use super::*;
use crate::testing::{TestFile, development_book};

#[test]
fn a_ledger_without_a_book_has_no_session() {
    let file = TestFile::new();
    let refused = authenticate(file.empty_ledger()).expect_err("no book, no session");
    assert_eq!(refused.code(), "NotFound");
}

#[test]
fn the_development_book_is_created_once_and_writes_no_audit_row() {
    let file = TestFile::new();
    let mut ledger = file.empty_ledger();
    let book_id =
        create_development_book(&mut ledger, &development_book()).expect("creates the book");
    assert_eq!(book_id.to_string(), "1");
    let book = chart::book(&ledger).expect("the book");
    assert_eq!(book.entity_name, "AURION development");
    assert_eq!(book.base_currency.alpha3(), "GBP");
    assert_eq!(
        list_events(&ledger, &AuditFilter::default()).expect("lists"),
        Vec::new(),
        "no audit row of its own (D-151)"
    );

    assert_eq!(
        create_development_book(&mut ledger, &development_book()),
        Err(LedgerError::BookExists)
    );
}

#[test]
fn authenticate_returns_the_built_in_user_with_the_book_of_the_connection() {
    let file = TestFile::new();
    let session = file.session();

    assert_eq!(session.user_id().to_string(), "1");
    assert_eq!(session.role(), Role::Owner);
    assert_eq!(session.book_id().to_string(), "1");
    assert!(session.session_id().starts_with("session-"));

    // The actor is the session's user, in this session.
    assert_eq!(session.actor().user_id(), session.user_id());
    assert_eq!(session.actor().session_ref().as_str(), session.session_id());
    assert_eq!(
        session.actor().actor_ref(),
        ActorRef::Human(session.user_id())
    );

    let view = session.view();
    assert_eq!(view.session_id, session.session_id());
    assert_eq!(view.user_id, session.user_id());
    assert_eq!(view.role, Role::Owner);
    assert_eq!(view.book_id, session.book_id());
    assert_eq!(
        chart::book(session.connection()).expect("the book").book_id,
        session.book_id()
    );
}

#[test]
fn every_session_has_its_own_id() {
    let (first_file, second_file) = (TestFile::new(), TestFile::new());
    let first = first_file.session();
    let second = second_file.session();
    assert_ne!(first.session_id(), second.session_id());
    assert_ne!(
        first.actor().session_ref().as_str(),
        second.actor().session_ref().as_str()
    );
}

#[test]
fn the_session_hands_out_the_ledger_and_the_actor_together() {
    let file = TestFile::new();
    let mut session = file.session();
    let user_id = session.user_id();
    let (ledger, actor) = session.parts();
    assert_eq!(actor.user_id(), user_id);
    // The pair is what a kernel write function takes.
    assert_eq!(
        chart::create_book(ledger, &development_book(), actor),
        Err(LedgerError::BookExists)
    );
}

#[test]
fn before_roles_authorize_allows_every_command_to_the_active_user() {
    let file = TestFile::new();
    let session = file.session();
    for command in CommandName::ALL {
        let authorization = authorize(&session, *command).expect("allowed");
        assert_eq!(
            authorization,
            Authorization {
                command: *command,
                user_id: session.user_id(),
                role: Role::Owner,
            }
        );
    }
}

#[test]
fn l4_declares_the_audit_codes_of_the_vault_lifecycle_from_s03() {
    let codes: Vec<String> = audit_action_specs()
        .into_iter()
        .map(|spec| match spec {
            AuditActionSpec::Action { code, declared_by } => {
                assert_eq!(declared_by, "aurion-l4-practice");
                code
            }
            AuditActionSpec::ActorKind { kind, .. } => panic!("L4 declares no actor kind: {kind}"),
        })
        .collect();
    assert_eq!(
        codes,
        [
            "VAULT_CREATED",
            "VAULT_OPENED",
            "VAULT_CLOSED",
            "BACKUP_MADE",
            "RESTORE_ACCEPTED",
            "SCHEMA_MIGRATED",
            "USER_CHANGED",
            "BLOBS_CLEANED",
            "AUDIT_EXPORTED",
            "AIR_GAP_CHANGED",
            "EGRESS_SENT",
            "EGRESS_REFUSED",
        ]
    );
}

#[test]
fn the_session_view_and_the_roles_have_their_wire_names() {
    let file = TestFile::new();
    let view = file.session().view();
    let json = serde_json::to_string(&view).expect("serialises");
    assert_eq!(
        json,
        format!(
            r#"{{"session_id":"{}","user_id":"1","role":"owner","book_id":"1"}}"#,
            view.session_id
        )
    );
    let back: SessionView = serde_json::from_str(&json).expect("deserialises");
    assert_eq!(back, view);

    let names: Vec<String> = [Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer]
        .iter()
        .map(|role| serde_json::to_string(role).expect("serialises"))
        .collect();
    assert_eq!(
        names,
        [
            r#""owner""#,
            r#""reviewer""#,
            r#""preparer""#,
            r#""viewer""#
        ]
    );
}

/// The role-by-command matrix is a ratchet (WP02 item 5): every command's roles are written to
/// `role_matrix.txt`, and a change to who may run a command fails here until a person reviews
/// the file. A mismatch writes the matrix as it now is to `role_matrix.txt.new` beside it.
#[test]
fn the_roles_of_every_command_match_the_reviewed_matrix() {
    let now: String = CommandName::ALL
        .iter()
        .map(|command| {
            let roles: Vec<String> = roles_of(*command).iter().map(|role| format!("{role:?}")).collect();
            format!("{command}: {}\n", roles.join(" "))
        })
        .collect();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("role_matrix.txt");
    let reviewed = std::fs::read_to_string(&file).unwrap_or_default();
    if reviewed != now {
        let _ = std::fs::write(file.with_extension("txt.new"), &now);
        panic!("the roles of a command changed: compare role_matrix.txt.new with role_matrix.txt");
    }
}
