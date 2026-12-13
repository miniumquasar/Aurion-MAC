//! Tests of S10 at L2: party facts and the cartridge tax code are versioned master
//! data, and credit notes post with the opposite sign, take the original line's tax
//! reference date, carry the proof fields and allocate against an invoice. The
//! determiner here is a stub that answers like a cartridge: it applies 20 percent,
//! returns negative amounts for a credit note and reports a reference date per line.

use aurion_l1_ledger::audit::{AuditFilter, list_events};
use aurion_l1_ledger::posting::{
    CommitReceipt, DocumentDates, DocumentFilter, DocumentType, ProvenanceFacts, list_documents,
};
use aurion_money::{Money, MoneyText};

use super::determiner::{
    DeterminerError, LineComponent, LineTaxResult, ManualTaxDeterminer, PeriodRequest, TaxDeterminer,
    TaxRequest, TaxResult, manual_tax_for_document,
};
use super::*;
use crate::DocumentError;
use crate::ids::{ContactId, DraftId, TaxCodeId};
use crate::open_items::{AllocationInput, OpenItemQuery, OpenItemSide, allocate, list_open_items};
use crate::testing::{Bench, bench, date, key, today};

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

/// A determiner that behaves like a UK cartridge: the reference date of a line is its
/// override, else the original's, else the document date; a credit note's amounts are
/// negative.
struct Stub;

impl TaxDeterminer for Stub {
    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        let credit = request.document_type == DocumentType::SalesCreditNote;
        let mut manual = request.clone();
        for line in &mut manual.lines {
            line.cartridge_code = None;
        }
        if credit {
            manual.document_type = DocumentType::SalesInvoice;
        }
        let mut result = manual_tax_for_document(&manual)?;
        let negate = |money: Money| Money {
            minor: -money.minor,
            currency: money.currency,
        };
        let mut computed = Vec::new();
        let mut applied = Vec::new();
        for (index, line) in request.lines.iter().enumerate() {
            let base = line.original_reference_date.unwrap_or(request.dates.date);
            computed.push(base);
            applied.push(line.reference_date_override.unwrap_or(base));
            if credit {
                let own = &mut result.lines[index];
                *own = LineTaxResult {
                    net: negate(own.net),
                    tax: negate(own.tax),
                    gross: negate(own.gross),
                    components: own
                        .components
                        .iter()
                        .map(|entry| {
                            let mut component = entry.component.clone();
                            component.base_minor = -component.base_minor;
                            component.tax_minor = -component.tax_minor;
                            LineComponent {
                                component,
                                account: entry.account,
                            }
                        })
                        .collect(),
                };
            }
        }
        result.pin_set_id = Some("1".to_owned());
        result.module_versions = vec!["stub:1".to_owned()];
        result.reference_dates = applied;
        result.computed_dates = computed;
        Ok(result)
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<aurion_l1_ledger::posting::ObligationPeriod>, DeterminerError> {
        ManualTaxDeterminer.statutory_period_for(request)
    }
}

fn contact(b: &mut Bench, name: &str) -> ContactId {
    let at = b.tick();
    let input = ContactInput {
        country: Some("GB".to_owned()),
        tax_identifier: Some("GB123456789".to_owned()),
        tax_identifier_state: IdentifierState::SyntaxValid,
        party_kind: PartyKind::Business,
        contact_id: None,
        name: name.to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_contacts(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .contact_id
}

fn code(b: &mut Bench) -> TaxCodeId {
    let at = b.tick();
    let tax = b.account("2200");
    let input = TaxCodeInput {
        cartridge_code: Some("stub.s.std".to_owned()),
        tax_code_id: None,
        name: "Stub standard".to_owned(),
        rate: "0.20".to_owned(),
        output_account: tax,
        input_account: tax,
        recoverable_percent: "100".to_owned(),
        rounding_mode: RoundingModeName::HalfUp,
        rounding_level: RoundingLevel::Line,
        state: TaxCodeState::Active,
    };
    save_tax_code(&mut b.ledger, &input, &b.actor, at).expect("saves");
    list_tax_codes(&b.ledger)
        .expect("lists")
        .last()
        .expect("one")
        .tax_code_id
}

#[allow(clippy::too_many_arguments)]
fn draft(
    b: &mut Bench,
    kind: DocumentType,
    who: ContactId,
    tax: TaxCodeId,
    amount: &str,
    on: &str,
    original: Option<OriginalLineRef>,
    over: Option<ReferenceDateOverrideInput>,
) -> DraftId {
    let input = DocumentDraftInput {
        supplier_reference: None,
        draft_id: None,
        document_type: kind,
        contact_id: Some(who),
        bank_account: None,
        to_bank_account: None,
        dates: DocumentDates::on(date(on)),
        price_mode: PriceMode::Exclusive,
        narrative: "S10".to_owned(),
        lines: vec![DraftLine {
            reference_date_override: over,
            original_line: original,
            tracking: Vec::new(),
            account_id: b.account("4000"),
            description: "Services".to_owned(),
            amount: gbp(amount),
            tax_code_id: Some(tax),
            quantity: None,
        }],
    };
    save_draft(&mut b.ledger, &input, &b.actor).expect("saves")
}

fn post_with(
    b: &mut Bench,
    draft: DraftId,
    k: &str,
    determiner: &dyn TaxDeterminer,
) -> Result<CommitReceipt, DocumentError> {
    let at = b.tick();
    let provenance = ProvenanceFacts::authored(&b.actor, at);
    post(
        &mut b.ledger,
        draft,
        &provenance,
        &b.actor,
        &key(k),
        at,
        today(),
        determiner,
    )
}

fn view(b: &Bench, receipt: &CommitReceipt) -> aurion_l1_ledger::posting::DocumentView {
    list_documents(
        &b.ledger,
        &DocumentFilter {
            book_id: aurion_l1_ledger::chart::book(&b.ledger).expect("book").book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .expect("lists")
    .into_iter()
    .find(|document| document.document_id == receipt.document_id)
    .expect("a posted document")
}

#[test]
fn party_facts_and_the_cartridge_code_are_versioned_and_insert_only() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let listed = list_contacts(&b.ledger).expect("lists");
    assert_eq!(listed[0].country.as_deref(), Some("GB"));
    assert_eq!(listed[0].tax_identifier_state, IdentifierState::SyntaxValid);
    assert_eq!(listed[0].party_kind, PartyKind::Business);
    // A second version changes the facts; the first stays.
    let at = b.tick();
    let changed = ContactInput {
        country: Some("GB".to_owned()),
        tax_identifier: Some("GB123456789".to_owned()),
        tax_identifier_state: IdentifierState::Validated {
            on: "2030-03-01".to_owned(),
        },
        party_kind: PartyKind::Consumer,
        contact_id: Some(who),
        name: "Acme Ltd".to_owned(),
        state: ContactState::Active,
    };
    save_contact(&mut b.ledger, &changed, &b.actor, at).expect("saves");
    let listed = list_contacts(&b.ledger).expect("lists");
    assert_eq!(listed[0].version, 2);
    assert_eq!(listed[0].party_kind, PartyKind::Consumer);
    let events = list_events(&b.ledger, &AuditFilter::default()).expect("events");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.object_ref.starts_with("contact:"))
            .count(),
        2
    );
    for sql in [
        "UPDATE l2_contact_version SET country = 'FR'",
        "DELETE FROM l2_contact_version",
    ] {
        assert!(b.ledger.sqlite().execute(sql, []).is_err(), "{sql}");
    }
    let tax = code(&mut b);
    let codes = list_tax_codes(&b.ledger).expect("lists");
    assert_eq!(codes[0].tax_code_id, tax);
    assert_eq!(codes[0].cartridge_code.as_deref(), Some("stub.s.std"));
}

#[test]
fn a_manual_determiner_refuses_a_cartridge_code_instead_of_taxing_it_at_nothing() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let tax = code(&mut b);
    let made = draft(
        &mut b,
        DocumentType::SalesInvoice,
        who,
        tax,
        "100.00",
        "2030-02-01",
        None,
        None,
    );
    let refused = post_with(&mut b, made, "inv-manual", &ManualTaxDeterminer);
    assert!(
        matches!(refused, Err(DocumentError::Determiner(DeterminerError::UnsupportedTreatment))),
        "{refused:?}"
    );
}

#[test]
fn a_credit_note_posts_with_the_opposite_sign_and_the_proof_fields_and_allocates() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let tax = code(&mut b);
    let invoice = draft(&mut b, DocumentType::SalesInvoice, who, tax, "100.00", "2030-06-30", None, None);
    let posted = post_with(&mut b, invoice, "inv-1", &Stub).expect("the invoice posts");
    let stored = view(&b, &posted);
    assert_eq!(stored.intent.header.pin_set_id.as_deref(), Some("1"));
    assert_eq!(stored.intent.header.module_versions, ["stub:1"]);
    assert!(
        stored
            .intent
            .header
            .reference_date_overrides
            .as_deref()
            .is_some_and(|text| text.contains("2030-06-30"))
    );

    // The credit note names the invoice's line 0: it takes 2030-06-30, not its own date.
    let original = OriginalLineRef {
        document_id: posted.document_id,
        line_index: 0,
    };
    let note = draft(
        &mut b,
        DocumentType::SalesCreditNote,
        who,
        tax,
        "10.00",
        "2030-08-01",
        Some(original),
        None,
    );
    let credited = post_with(&mut b, note, "scn-1", &Stub).expect("the credit note posts");
    let credit = view(&b, &credited);
    assert_eq!(credited.journal_code, "SJ");
    let record = credit
        .intent
        .header
        .reference_date_overrides
        .clone()
        .expect("a record");
    assert!(record.contains("2030-06-30") && !record.contains("no_original"), "{record}");
    // Dr sales 10.00, Dr tax 2.00, Cr receivables 12.00.
    let amounts: Vec<i64> = credit.intent.postings.iter().map(|p| p.amount_minor).collect();
    assert_eq!(amounts.iter().sum::<i64>(), 0);
    assert_eq!(amounts[0], -1_200, "the control account is credited");
    assert!(amounts.contains(&1_000) && amounts.contains(&200));
    assert_eq!(credit.intent.tax_components[0].component.tax_minor, -200);

    // Allocated against the invoice, the credit note leaves 108.00 open.
    let at = b.tick();
    allocate(
        &mut b.ledger,
        &AllocationInput {
            from_line: None,
            to_line: None,
            from: credited.document_id,
            to: posted.document_id,
            amount: gbp("12.00"),
            date: date("2030-08-02"),
        },
        &b.actor,
        &key("alloc-1"),
        at,
    )
    .expect("allocates");
    let open = list_open_items(
        &b.ledger,
        &OpenItemQuery {
            side: OpenItemSide::Receivable,
            contact_id: None,
            as_of: None,
        },
    )
    .expect("lists");
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].open.text, "108.00");
}

#[test]
fn a_credit_note_with_no_original_takes_its_own_date_and_is_marked() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let tax = code(&mut b);
    let note = draft(&mut b, DocumentType::SalesCreditNote, who, tax, "10.00", "2030-08-01", None, None);
    let posted = post_with(&mut b, note, "scn-goodwill", &Stub).expect("posts");
    let record = view(&b, &posted)
        .intent
        .header
        .reference_date_overrides
        .expect("a record");
    assert!(record.contains("2030-08-01") && record.contains("\"no_original\":true"), "{record}");
}

#[test]
fn an_override_needs_a_reason_and_is_stored_with_the_computed_date() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let tax = code(&mut b);
    let blank = ReferenceDateOverrideInput {
        date: date("2030-06-30"),
        reason: "  ".to_owned(),
    };
    let refused = draft(&mut b, DocumentType::SalesInvoice, who, tax, "100.00", "2030-07-02", None, Some(blank));
    let before = b.count("l1_document");
    let result = post_with(&mut b, refused, "inv-no-reason", &Stub);
    assert!(
        matches!(result, Err(DocumentError::Ledger(aurion_l1_ledger::LedgerError::ReasonRequired))),
        "{result:?}"
    );
    assert_eq!(b.count("l1_document"), before, "nothing was written");

    let given = ReferenceDateOverrideInput {
        date: date("2030-06-30"),
        reason: "supply completed 2030-06-30".to_owned(),
    };
    let made = draft(&mut b, DocumentType::SalesInvoice, who, tax, "100.00", "2030-07-02", None, Some(given));
    let posted = post_with(&mut b, made, "inv-reason", &Stub).expect("posts");
    let record = view(&b, &posted)
        .intent
        .header
        .reference_date_overrides
        .expect("a record");
    for part in ["2030-06-30", "2030-07-02", "supply completed 2030-06-30"] {
        assert!(record.contains(part), "{part} in {record}");
    }
}

#[test]
fn an_original_line_on_an_invoice_is_refused() {
    let mut b = bench();
    let who = contact(&mut b, "Acme Ltd");
    let tax = code(&mut b);
    let first = draft(&mut b, DocumentType::SalesInvoice, who, tax, "100.00", "2030-06-30", None, None);
    let posted = post_with(&mut b, first, "inv-1", &Stub).expect("posts");
    let wrong = draft(
        &mut b,
        DocumentType::SalesInvoice,
        who,
        tax,
        "50.00",
        "2030-07-01",
        Some(OriginalLineRef {
            document_id: posted.document_id,
            line_index: 0,
        }),
        None,
    );
    assert!(post_with(&mut b, wrong, "inv-2", &Stub).is_err());
}
