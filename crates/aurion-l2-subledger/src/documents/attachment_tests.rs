//! Attachment links (S13): insert-only rows beside a draft or a posted document.

use aurion_l1_ledger::LedgerError;
use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType, ProvenanceFacts};
use aurion_money::MoneyText;

use super::*;
use crate::DocumentError;
use crate::ids::{ContactId, DraftId};
use crate::testing::{Bench, bench, date, key, today};

const BLOB_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BLOB_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

fn a_contact(b: &mut Bench) -> ContactId {
    let at = b.tick();
    let input = ContactInput {
        country: None,
        tax_identifier: None,
        tax_identifier_state: Default::default(),
        party_kind: Default::default(),
        contact_id: None,
        name: "A".to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

fn a_draft(b: &mut Bench) -> DraftId {
    let who = a_contact(b);
    let (bank, receivables) = (b.account("1000"), b.account("1100"));
    save_draft(
        &mut b.ledger,
        &DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: DocumentType::CustomerReceipt,
            contact_id: Some(who),
            bank_account: Some(bank),
            to_bank_account: None,
            dates: DocumentDates::on(date("2030-02-01")),
            price_mode: PriceMode::Exclusive,
            narrative: "Receipt".to_owned(),
            lines: vec![DraftLine {
                account_id: receivables,
                description: String::new(),
                amount: gbp("100.00"),
                tax_code_id: None,
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                quantity: None,
            }],
        },
        &b.actor,
    )
    .expect("saves")
}

fn post_draft(b: &mut Bench, draft: DraftId, k: &str) -> DocumentId {
    let at = b.tick();
    post(
        &mut b.ledger,
        draft,
        &ProvenanceFacts::authored(&b.actor, at),
        &b.actor,
        &key(k),
        at,
        today(),
        &ManualTaxDeterminer,
    )
    .expect("posts")
    .document_id
}

fn link(
    b: &mut Bench,
    target: AttachmentTarget,
    blob: &str,
    name: &str,
) -> Result<AttachmentId, DocumentError> {
    let at = b.tick();
    link_attachment(
        &mut b.ledger,
        target,
        &BlobKey::new(blob).expect("a blob key"),
        name,
        1234,
        &b.actor,
        at,
    )
}

#[test]
fn a_file_is_attached_to_a_draft_and_to_a_posted_document() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    let first = link(
        &mut b,
        AttachmentTarget::Draft(draft),
        BLOB_A,
        "invoice.pdf",
    )
    .expect("links");
    let posted = post_draft(&mut b, draft, "rcpt-1");
    let second = link(
        &mut b,
        AttachmentTarget::Document(posted),
        BLOB_B,
        "remittance.pdf",
    )
    .expect("links to a posted document");
    assert_ne!(first, second);
    assert_eq!(b.count("l2_attachment"), 2);
    let listed = list_attachments(&b.ledger, AttachmentTarget::Document(posted)).expect("lists");
    assert_eq!(
        listed
            .iter()
            .map(|l| l.file_name.as_str())
            .collect::<Vec<_>>(),
        ["invoice.pdf", "remittance.pdf"],
        "the draft's file follows the draft into the document"
    );
    assert_eq!(listed[0].byte_size, 1234);
    assert_eq!(listed[0].draft_id, Some(draft));
    assert_eq!(listed[1].document_id, Some(posted));
    // The draft answers with the same two once it has posted.
    assert_eq!(
        list_attachments(&b.ledger, AttachmentTarget::Draft(draft))
            .expect("lists")
            .len(),
        2
    );
}

#[test]
fn a_link_writes_one_audit_row_and_changes_no_posted_row() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    let posted = post_draft(&mut b, draft, "rcpt-1");
    let before = (
        b.raw_dump("SELECT * FROM l1_document ORDER BY document_id"),
        b.raw_dump("SELECT * FROM l1_line ORDER BY 1, 2"),
        b.raw_dump("SELECT * FROM l2_document_draft ORDER BY draft_id"),
    );
    let audit_before = b.count("l1_audit_event");
    link(
        &mut b,
        AttachmentTarget::Document(posted),
        BLOB_A,
        "scan.pdf",
    )
    .expect("links");
    assert_eq!(b.count("l1_audit_event"), audit_before + 1);
    assert_eq!(
        before,
        (
            b.raw_dump("SELECT * FROM l1_document ORDER BY document_id"),
            b.raw_dump("SELECT * FROM l1_line ORDER BY 1, 2"),
            b.raw_dump("SELECT * FROM l2_document_draft ORDER BY draft_id"),
        ),
        "a link is a new row beside the document"
    );
}

#[test]
fn an_unknown_target_or_a_bad_name_writes_nothing() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    let audit = b.count("l1_audit_event");
    assert!(matches!(
        link(
            &mut b,
            AttachmentTarget::Draft(DraftId::from_row(9)),
            BLOB_A,
            "a.pdf"
        ),
        Err(DocumentError::Ledger(LedgerError::NotFound))
    ));
    assert!(matches!(
        link(
            &mut b,
            AttachmentTarget::Document("9".parse::<DocumentId>().expect("an id")),
            BLOB_A,
            "a.pdf"
        ),
        Err(DocumentError::Ledger(LedgerError::NotFound))
    ));
    assert!(matches!(
        link(&mut b, AttachmentTarget::Draft(draft), BLOB_A, "  "),
        Err(DocumentError::Ledger(LedgerError::ShapeInvalid))
    ));
    assert!(BlobKey::new("not-a-blob-key").is_err());
    assert!(BlobKey::new(&BLOB_A.to_uppercase()).is_err());
    assert_eq!(b.count("l2_attachment"), 0);
    assert_eq!(b.count("l1_audit_event"), audit);
}

#[test]
fn a_link_row_is_never_updated_or_deleted() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    link(&mut b, AttachmentTarget::Draft(draft), BLOB_A, "a.pdf").expect("links");
    assert!(
        b.ledger
            .sqlite()
            .execute("UPDATE l2_attachment SET file_name = 'x'", [])
            .is_err()
    );
    assert!(
        b.ledger
            .sqlite()
            .execute("DELETE FROM l2_attachment", [])
            .is_err()
    );
    assert_eq!(b.count("l2_attachment"), 1);
}

#[test]
fn the_referenced_list_names_each_blob_once() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    link(&mut b, AttachmentTarget::Draft(draft), BLOB_B, "one.pdf").expect("links");
    link(&mut b, AttachmentTarget::Draft(draft), BLOB_A, "two.pdf").expect("links");
    link(&mut b, AttachmentTarget::Draft(draft), BLOB_A, "again.pdf").expect("links");
    let keys = referenced_blob_keys(&b.ledger).expect("lists");
    assert_eq!(
        keys.iter().map(BlobKey::as_str).collect::<Vec<_>>(),
        [BLOB_A, BLOB_B]
    );
}

#[test]
fn a_link_is_read_back_by_its_id_and_an_unknown_id_is_not_found() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    let id = link(&mut b, AttachmentTarget::Draft(draft), BLOB_A, "a.pdf").expect("links");
    let got = get_attachment(&b.ledger, id).expect("reads");
    assert_eq!((got.file_name.as_str(), got.blob_key.as_str()), ("a.pdf", BLOB_A));
    assert!(matches!(
        get_attachment(&b.ledger, AttachmentId::from_row(99)),
        Err(DocumentError::Ledger(LedgerError::NotFound))
    ));
    assert_eq!(all_attachments(&b.ledger).expect("lists").len(), 1);
}

// ---- S14: reads the month-end checklist needs ----

#[test]
fn an_unposted_draft_is_listed_and_a_posted_one_is_not() {
    let mut b = bench();
    let draft = a_draft(&mut b);
    let listed = list_document_drafts(&b.ledger).expect("lists");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].draft_id, draft);
    assert_eq!(listed[0].input.dates.date, date("2030-02-01"));
    post_draft(&mut b, draft, "k-list");
    assert!(list_document_drafts(&b.ledger).expect("lists").is_empty());
}
