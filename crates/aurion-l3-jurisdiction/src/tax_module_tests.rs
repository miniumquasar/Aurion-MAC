//! Tests of `l3.tax_module` (S10) over a real ledger: the test cartridge TP pinned through
//! the same path the app uses, invoices posted through the L2 pipeline with the pinned
//! determiner, then the backdated, withdrawn, overridden, upgraded and reproduced cases of
//! INV-C01, C03, C04, C08 and C12 on posted documents. TP is test data (07 section 3).

use std::collections::BTreeSet;

use aurion_cartridge_api::ConfigurationValues;
use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::audit::testing::test_actor;
use aurion_l1_ledger::chart::{
    AccountFlag, AccountInput, AccountType, BookSpec, ChartFilter, create_book, list_accounts,
    save_account,
};
use aurion_l1_ledger::posting::{
    CommitReceipt, CurrentDate, DocumentDates, DocumentType, IdempotencyKey, ProvenanceFacts,
};
use aurion_l1_ledger::{Date, LedgerConnection, MIGRATIONS, UtcTimestamp};
use aurion_l2_subledger::DocumentError;
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, DocumentDraftInput, DraftLine, PriceMode,
    ReferenceDateOverrideInput, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState,
    list_contacts, list_tax_codes, post, save_contact, save_draft, save_tax_code,
};
use aurion_money::MoneyText;
use rusqlite::{Connection, params};

use crate::rate_tables::store_pack_versions;
use crate::registry::{TP_ID, compiled_cartridges};
use crate::tax_module::{PinnedTaxDeterminer, drift_report, reproduce};
use crate::verify::verify_pack_with_keys;

const RULES_1: &[u8] = br#"{"rules":[
    {"rule_id":"rate.standard","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
      {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]},
    {"rule_id":"rate.reduced","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":2,"valid_from":"2030-10-01","tombstone":true,"source":"TP"}]}]}"#;
const RULES_2: &[u8] = br#"{"rules":[
    {"rule_id":"rate.standard","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
      {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":3,"valid_from":"2030-04-01","payload":{"rate":"0.05"},"source":"TP"}]},
    {"rule_id":"rate.reduced","versions":[
      {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.05"},"source":"TP"},
      {"version":2,"valid_from":"2030-10-01","tombstone":true,"source":"TP"}]}]}"#;
const CHART: &[u8] = br#"{"accounts":[{"code":"2200","name":"Tax","type":"liability"}]}"#;
const ROLES: &[u8] = br#"{"entries":[{"role":"output_tax","account":"2200"}]}"#;

fn utc(text: &str) -> UtcTimestamp {
    text.parse().expect("a UTC time")
}

fn day(text: &str) -> Date {
    text.parse().expect("a date")
}

fn gbp(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: "GBP".to_owned(),
    }
}

struct Bench {
    ledger: LedgerConnection,
    actor: HumanActor,
    ticks: i64,
    keys: u32,
    contact: aurion_l2_subledger::ids::ContactId,
    standard: aurion_l2_subledger::ids::TaxCodeId,
    reduced: aurion_l2_subledger::ids::TaxCodeId,
}

fn pack_loaded(version: u64, rules: &[u8]) -> crate::verify::LoadedPack {
    let dir = tempfile::tempdir().expect("a directory");
    let file = PackBuilder::new(TP_ID, "national", version)
        .file("data/chart.json", "chart_template", CHART)
        .file("data/roles.json", "account_roles", ROLES)
        .file("data/rules.json", "rules", rules)
        .write(dir.path(), "tp.aurpack");
    verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
        .expect("a valid pack")
}

fn bench() -> Bench {
    let connection = Connection::open_in_memory().expect("opens");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys");
    for migration in MIGRATIONS {
        connection.execute_batch(migration.sql).expect("L1");
    }
    for (_, _, sql) in aurion_l2_subledger::MIGRATIONS {
        connection.execute_batch(sql).expect("L2");
    }
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("L3");
    }
    let mut ledger = LedgerConnection::new(connection).expect("a ledger");
    aurion_l1_ledger::audit::register_actions(
        &mut ledger,
        &aurion_l2_subledger::audit_action_specs(),
    )
    .expect("registers");
    let actor = test_actor();
    create_book(
        &mut ledger,
        &BookSpec {
            entity_name: "TP Books".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        },
        &actor,
    )
    .expect("a book");
    for (code, name, account_type, flags) in [
        (
            "1100",
            "Receivables",
            AccountType::Asset,
            vec![AccountFlag::ControlAr],
        ),
        (
            "2200",
            "Tax",
            AccountType::Liability,
            vec![AccountFlag::ControlTax],
        ),
        ("4000", "Sales", AccountType::Income, vec![]),
    ] {
        let input = AccountInput {
            account_id: None,
            code: code.to_owned(),
            name: name.to_owned(),
            alt_name: None,
            account_type,
            flags: flags.into_iter().collect::<BTreeSet<_>>(),
            analysis_class: None,
            active: true,
        };
        save_account(&mut ledger, &input, &actor, utc("2030-01-01T09:00:00Z")).expect("saves");
    }
    let connection = ledger.sqlite();
    store_pack_versions(connection, &pack_loaded(1, RULES_1)).expect("stores pack 1");
    store_pack_versions(connection, &pack_loaded(2, RULES_2)).expect("stores pack 2");
    connection
        .execute("INSERT INTO l3_pin_set (pin_set_id) VALUES (1)", [])
        .expect("a pin set");
    connection
        .execute(
            "INSERT INTO l3_pin_set_pack (pin_set_id, cartridge_id, pack_version) VALUES (1, ?1, 1)",
            params![TP_ID],
        )
        .expect("pinned");

    let mut bench = Bench {
        ledger,
        actor,
        ticks: 0,
        keys: 0,
        contact: aurion_l2_subledger::ids::ContactId::from_row(0),
        standard: aurion_l2_subledger::ids::TaxCodeId::from_row(0),
        reduced: aurion_l2_subledger::ids::TaxCodeId::from_row(0),
    };
    let at = bench.tick();
    save_contact(
        &mut bench.ledger,
        &ContactInput {
            country: Some("GB".to_owned()),
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: "C1".to_owned(),
            state: ContactState::Active,
        },
        &bench.actor,
        at,
    )
    .expect("a contact");
    bench.contact = list_contacts(&bench.ledger).expect("lists")[0].contact_id;
    let tax_account = bench.account("2200");
    for (name, code) in [("TP standard", "TP-S"), ("TP reduced", "TP-R")] {
        let at = bench.tick();
        save_tax_code(
            &mut bench.ledger,
            &TaxCodeInput {
                cartridge_code: Some(code.to_owned()),
                tax_code_id: None,
                name: name.to_owned(),
                rate: "0".to_owned(),
                output_account: tax_account,
                input_account: tax_account,
                recoverable_percent: "100".to_owned(),
                rounding_mode: RoundingModeName::HalfUp,
                rounding_level: RoundingLevel::Line,
                state: TaxCodeState::Active,
            },
            &bench.actor,
            at,
        )
        .expect("a tax code");
    }
    let codes = list_tax_codes(&bench.ledger).expect("lists");
    bench.standard = codes[0].tax_code_id;
    bench.reduced = codes[1].tax_code_id;
    bench
}

impl Bench {
    fn tick(&mut self) -> UtcTimestamp {
        self.ticks += 1;
        let seconds = 9 * 3600 + self.ticks;
        utc(&format!(
            "2030-02-01T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ))
    }

    fn account(&self, code: &str) -> aurion_l1_ledger::chart::AccountId {
        list_accounts(&self.ledger, &ChartFilter::default())
            .expect("lists")
            .into_iter()
            .find(|account| account.code == code)
            .expect("an account")
            .account_id
    }

    fn pin(&mut self, set: i64, pack: i64) {
        let connection = self.ledger.sqlite();
        connection
            .execute("INSERT INTO l3_pin_set (pin_set_id) VALUES (?1)", [set])
            .expect("a pin set");
        connection
            .execute(
                "INSERT INTO l3_pin_set_pack (pin_set_id, cartridge_id, pack_version) VALUES (?1, ?2, ?3)",
                params![set, TP_ID, pack],
            )
            .expect("pinned");
    }

    /// Drafts and posts a TP invoice dated `on` with the given supply date and code.
    fn invoice(
        &mut self,
        on: &str,
        supply: Option<&str>,
        net: &str,
        reduced: bool,
        over: Option<ReferenceDateOverrideInput>,
    ) -> Result<CommitReceipt, DocumentError> {
        let tax = if reduced { self.reduced } else { self.standard };
        let sales = self.account("4000");
        let mut dates = DocumentDates::on(day(on));
        dates.supply_date = supply.map(day);
        let draft = save_draft(
            &mut self.ledger,
            &DocumentDraftInput {
                supplier_reference: None,
                draft_id: None,
                document_type: DocumentType::SalesInvoice,
                contact_id: Some(self.contact),
                bank_account: None,
                to_bank_account: None,
                dates,
                price_mode: PriceMode::Exclusive,
                narrative: "TP".to_owned(),
                lines: vec![DraftLine {
                    reference_date_override: over,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: sales,
                    description: "Services".to_owned(),
                    amount: gbp(net),
                    tax_code_id: Some(tax),
                    quantity: None,
                }],
            },
            &self.actor,
        )
        .expect("a draft");
        let determiner = PinnedTaxDeterminer::load(&self.ledger, ConfigurationValues::default())
            .expect("loads")
            .expect("a pinned cartridge");
        self.keys += 1;
        let at = self.tick();
        post(
            &mut self.ledger,
            draft,
            &ProvenanceFacts::authored(&self.actor, at),
            &self.actor,
            &IdempotencyKey::new(format!("tp-{}", self.keys)).expect("a key"),
            at,
            CurrentDate(day("2030-12-31")),
            &determiner,
        )
    }

    fn view(&self, receipt: &CommitReceipt) -> aurion_l1_ledger::posting::DocumentView {
        let book = aurion_l1_ledger::chart::book(&self.ledger).expect("book");
        aurion_l1_ledger::posting::list_documents(
            &self.ledger,
            &aurion_l1_ledger::posting::DocumentFilter {
                book_id: book.book_id,
                document_type: None,
                journal_code: None,
                range: None,
            },
        )
        .expect("lists")
        .into_iter()
        .find(|document| document.document_id == receipt.document_id)
        .expect("a document")
    }
}

#[test]
fn there_is_no_determiner_before_a_pin_and_one_after() {
    let b = bench();
    assert!(
        PinnedTaxDeterminer::load(&b.ledger, ConfigurationValues::default())
            .expect("loads")
            .is_some()
    );
    let connection = Connection::open_in_memory().expect("opens");
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("L3");
    }
    let empty = LedgerConnection::new(connection);
    // A vault with no L1 schema cannot be read at all; a vault with no pin set has none.
    assert!(
        empty.is_err()
            || PinnedTaxDeterminer::load(&empty.expect("a ledger"), ConfigurationValues::default())
                .expect("loads")
                .is_none()
    );
}

#[test]
fn a_backdated_invoice_uses_the_old_rule_version_and_stores_its_proof() {
    // INV-C01 on posted documents.
    let mut b = bench();
    b.invoice("2030-08-01", None, "100.00", false, None)
        .expect("the later invoice");
    let back = b
        .invoice("2030-06-30", None, "100.00", false, None)
        .expect("the backdated one");
    let stored = b.view(&back);
    assert_eq!(stored.intent.tax_components[0].component.tax_minor, 2_000);
    assert_eq!(
        stored.intent.tax_components[0].component.rule_version_ids,
        ["tp/1/rate.standard/V1"]
    );
    assert_eq!(stored.intent.header.pin_set_id.as_deref(), Some("1"));
    assert_eq!(stored.intent.header.module_versions, ["tp:1"]);
    // The invoice dated after the change takes V2: tax 500.
    let later = b
        .invoice("2030-07-02", None, "100.00", false, None)
        .expect("posts");
    assert_eq!(
        b.view(&later).intent.tax_components[0].component.tax_minor,
        500
    );
}

#[test]
fn no_rule_in_force_posts_nothing() {
    // INV-C08 on a posted document: the tombstone and the gap before the first version.
    let mut b = bench();
    let before = b
        .ledger
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l1_document", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("counts");
    for on in ["2029-12-31", "2030-10-01"] {
        let refused = b.invoice(on, None, "100.00", true, None);
        assert!(
            matches!(
                refused,
                Err(DocumentError::Determiner(
                    aurion_l2_subledger::documents::DeterminerError::NoRuleInForce
                ))
            ),
            "{on}: {refused:?}"
        );
    }
    let after = b
        .ledger
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l1_document", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("counts");
    assert_eq!(before, after);
}

#[test]
fn an_override_with_a_reason_selects_the_old_version_and_is_recorded() {
    // INV-C12 at L3: computed 2030-07-02 (V2, 500), override 2030-06-30 (V1, 2000).
    let mut b = bench();
    let over = ReferenceDateOverrideInput {
        date: day("2030-06-30"),
        reason: "supply completed 2030-06-30".to_owned(),
    };
    let posted = b
        .invoice("2030-07-02", None, "100.00", false, Some(over))
        .expect("posts");
    let stored = b.view(&posted);
    assert_eq!(stored.intent.tax_components[0].component.tax_minor, 2_000);
    let record = stored
        .intent
        .header
        .reference_date_overrides
        .expect("a record");
    for part in ["2030-06-30", "2030-07-02", "supply completed 2030-06-30"] {
        assert!(record.contains(part), "{part} in {record}");
    }
    let blank = ReferenceDateOverrideInput {
        date: day("2030-06-30"),
        reason: String::new(),
    };
    assert!(
        b.invoice("2030-07-02", None, "100.00", false, Some(blank))
            .is_err()
    );
}

#[test]
fn a_posted_document_reproduces_from_its_stored_versions_after_an_upgrade_and_the_drift_report_lists_it()
 {
    // INV-C03 and INV-C04 on a posted document.
    let mut b = bench();
    let posted = b
        .invoice("2030-05-10", None, "100.00", false, None)
        .expect("posts");
    assert_eq!(
        b.view(&posted).intent.tax_components[0].component.tax_minor,
        2_000
    );
    // The Owner upgrades to pack 2, whose backdated V3 is 5 percent from 2030-04-01.
    b.pin(2, 2);
    let digest = aurion_l1_ledger::fixtures::ledger_digest(&b.ledger).expect("a digest");
    let reproduced = reproduce(&b.ledger, posted.document_id).expect("reproduces");
    assert!(reproduced.equals_stored, "{reproduced:?}");
    assert_eq!(reproduced.components[0].1.tax_minor, 2_000, "not 500");
    assert_eq!(
        aurion_l1_ledger::fixtures::ledger_digest(&b.ledger).expect("a digest"),
        digest,
        "reproduce writes nothing"
    );
    let drift = drift_report(&b.ledger, 2).expect("a report");
    assert_eq!(drift.len(), 1);
    assert_eq!(drift[0].document_id, posted.document_id);
    assert_eq!(drift[0].stored, ["tp/1/rate.standard/V1"]);
    assert_eq!(drift[0].now_resolves, ["tp/2/rate.standard/V3"]);
    // Under the pin set the document was posted in, nothing drifts.
    assert!(drift_report(&b.ledger, 1).expect("a report").is_empty());
}

#[test]
fn a_reversal_negates_the_stored_components_and_recomputes_nothing() {
    let mut b = bench();
    let posted = b
        .invoice("2030-05-10", None, "100.00", false, None)
        .expect("posts");
    b.pin(2, 2);
    let at = b.tick();
    let determiner = PinnedTaxDeterminer::load(&b.ledger, ConfigurationValues::default())
        .expect("loads")
        .expect("a pinned cartridge");
    let reversal = aurion_l2_subledger::documents::reverse(
        &mut b.ledger,
        posted.document_id,
        Some(day("2030-05-20")),
        &b.actor,
        &IdempotencyKey::new("tp-reverse").expect("a key"),
        at,
        &determiner,
    )
    .expect("reverses");
    let stored = b.view(&reversal);
    // The reversal negates the stored component with the stored id: 2000 and V1, not 500.
    assert_eq!(stored.intent.tax_components[0].component.tax_minor, -2_000);
    assert_eq!(
        stored.intent.tax_components[0].component.rule_version_ids,
        ["tp/1/rate.standard/V1"]
    );
}
