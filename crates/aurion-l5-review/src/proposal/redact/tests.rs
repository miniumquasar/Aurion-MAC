use std::collections::BTreeSet;

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::chart::{AccountInput, AccountType, save_account};
use aurion_l4_practice::permissions::{
    EgressPrecondition, Session, UsConsent, VaultSettingChange, save_vault_setting,
};

use super::*;
use crate::close::testing::{bench, utc};
use crate::matcher::tests::save_named_contact;
use crate::signoff::tests::zero_tax_code;

const NAME: &str = "Northgate Supplies Ltd";
const SEEDS: [&str; 8] = [
    "XX00TEST0000000001",
    "pay@northgate.example",
    "+441234567890",
    "4929123456789012",
    "TAXID-TEST-1",
    "GB29NWBK60161331926819",
    "a@b.example",
    "TAXID-TEST-2",
];

struct Rig {
    session: Session,
    contact: String,
    tax: String,
    tick: i64,
}

fn rig() -> Rig {
    let mut b = bench();
    let contact = save_named_contact(&mut b, NAME).to_string();
    let other = save_named_contact(&mut b, "Vendor Two").to_string();
    assert_ne!(contact, other);
    let tax = zero_tax_code(&mut b).to_string();
    let at = utc("2030-01-02T09:00:00Z");
    let actor = aurion_l1_ledger::audit::testing::test_actor();
    save_account(
        &mut b.ledger,
        &AccountInput {
            account_id: None,
            code: "9900".to_owned(),
            name: "Bank XX00TEST0000000001".to_owned(),
            alt_name: None,
            account_type: AccountType::Asset,
            flags: BTreeSet::new(),
            analysis_class: None,
            active: true,
        },
        &actor,
        at,
    )
    .expect("saves");
    Rig {
        session: b.into_session(),
        contact,
        tax,
        tick: 1_900_100_000,
    }
}

impl Rig {
    fn at(&mut self) -> UtcTimestamp {
        self.tick += 1;
        UtcTimestamp::from_unix_seconds(self.tick).expect("a time")
    }

    fn save(&mut self, change: VaultSettingChange) {
        let at = self.at();
        save_vault_setting(&mut self.session, &change, at).expect("saved");
    }

    fn uk_cloud(&mut self) {
        self.save(VaultSettingChange::RegimeSet {
            regimes: vec!["UK".to_owned()],
        });
        self.save(VaultSettingChange::EgressPrecondition {
            record: EgressPrecondition {
                processor_contract: "DPA-TEST-1".to_owned(),
                recipient: "mock-a.test".to_owned(),
                transfer_basis: [("UK".to_owned(), "IDTA".to_owned())].into(),
                consent: None,
            },
        });
    }

    fn record(&self, narrative: &str) -> ClassifyRecord {
        ClassifyRecord {
            source_ref: "7".to_owned(),
            account_code: Some("9900".to_owned()),
            tax_code_id: Some(self.tax.clone()),
            document_type: "BankSpend".to_owned(),
            amount_minor: 12_345,
            currency: "GBP".to_owned(),
            date: "2030-03-04".to_owned(),
            contact_id: Some(self.contact.clone()),
            narrative: narrative.to_owned(),
            other_fields: BTreeMap::new(),
        }
    }

    fn request(&self, narrative: &str) -> ClassificationRequest {
        ClassificationRequest {
            classify: vec!["7".to_owned()],
            records: vec![self.record(narrative)],
        }
    }

    fn redact(
        &mut self,
        request: &ClassificationRequest,
        mode: RedactionMode,
    ) -> Result<RedactedPayload, RedactError> {
        redact(&mut self.session, request, mode, "2030-03-10")
    }
}

fn text(payload: &RedactedPayload) -> String {
    String::from_utf8(payload.body().to_vec()).expect("UTF-8")
}

#[test]
fn cloud_mode_refuses_an_empty_regime_set_and_a_missing_precondition() {
    let mut rig = rig();
    let request = rig.request("Northgate Supplies Ltd inv 77");
    assert_eq!(
        rig.redact(&request, RedactionMode::Cloud),
        Err(RedactError::NoRegimeSet)
    );
    rig.save(VaultSettingChange::RegimeSet {
        regimes: vec!["UK".to_owned()],
    });
    assert_eq!(
        rig.redact(&request, RedactionMode::Cloud),
        Err(RedactError::PreconditionMissing)
    );
    rig.save(VaultSettingChange::EgressPrecondition {
        record: EgressPrecondition {
            processor_contract: "DPA-TEST-1".to_owned(),
            recipient: "mock-a.test".to_owned(),
            transfer_basis: std::collections::BTreeMap::new(),
            consent: None,
        },
    });
    assert_eq!(
        rig.redact(&request, RedactionMode::Cloud),
        Err(RedactError::PreconditionMissing),
        "the transfer basis of UK is missing"
    );
}

#[test]
fn a_cloud_payload_holds_the_allowed_classes_and_no_free_text() {
    let mut rig = rig();
    rig.uk_cloud();
    let request = rig.request("Northgate Supplies Ltd inv 77");
    let payload = rig.redact(&request, RedactionMode::Cloud).expect("redacts");
    let body = text(&payload);
    for class in [
        "account_code",
        "amount",
        "counterparty_token",
        "currency",
        "document_type",
        "month",
        "tax_code_id",
    ] {
        assert!(
            payload.field_classes().contains(&class.to_owned()),
            "{class}"
        );
    }
    assert!(body.contains("\"2030-03\""));
    assert!(body.contains("\"12345\""));
    assert!(!body.contains("narrative"));
    assert!(!body.contains("account_name"));
    assert!(!body.contains("Northgate"));
    assert!(!body.contains("Bank XX") && !body.contains("Bank #"));
    assert!(!body.contains("2030-03-04"));
    assert_eq!(payload.record_count(), 1);
    assert_eq!(payload.regime_set(), ["UK"]);
    assert_eq!(payload.recipient(), Some("mock-a.test"));
    assert_eq!(payload.basis(), Some("UK=IDTA"));
}

#[test]
fn a_local_payload_needs_no_regime_set_and_masks_the_free_text() {
    let mut rig = rig();
    let request = rig.request(&format!("{NAME} inv 77"));
    let payload = rig.redact(&request, RedactionMode::Local).expect("redacts");
    let value: Value = serde_json::from_slice(payload.body()).expect("JSON");
    let record = &value["records"][0];
    let token = record["counterparty_token"]
        .as_str()
        .expect("a token")
        .to_owned();
    assert_eq!(record["narrative"], format!("{token} inv #"));
    assert_eq!(record["account_name"], "Bank #");
    assert!(record["tax_code_label"].is_string());
    let body = text(&payload);
    assert!(!body.contains("Northgate"));
    assert!(!body.contains("XX00TEST0000000001"));
    assert!(payload.regime_set().is_empty());
    assert!(payload.field_classes().contains(&"narrative".to_owned()));
}

#[test]
fn a_local_narrative_with_numbers_and_addresses_holds_only_hash_marks() {
    let mut rig = rig();
    let narrative =
        "PAY GB29NWBK60161331926819 4929123456789012 a@b.example +441234567890 TAXID-TEST-2";
    let request = rig.request(narrative);
    let payload = rig.redact(&request, RedactionMode::Local).expect("redacts");
    let body = text(&payload);
    for seed in SEEDS {
        assert!(!body.contains(seed), "{seed}");
    }
    let value: Value = serde_json::from_slice(payload.body()).expect("JSON");
    assert_eq!(value["records"][0]["narrative"], "PAY # # # # #");
}

#[test]
fn more_records_than_classified_a_forbidden_field_and_an_unknown_code_refuse() {
    let mut rig = rig();
    rig.uk_cloud();
    let mut two = rig.request("x");
    let mut extra = rig.record("y");
    extra.source_ref = "8".to_owned();
    two.records.push(extra);
    assert_eq!(
        rig.redact(&two, RedactionMode::Cloud),
        Err(RedactError::TooManyRecords)
    );
    let mut forbidden = rig.request("x");
    forbidden.records[0]
        .other_fields
        .insert("iban".to_owned(), "XX00TEST0000000001".to_owned());
    assert_eq!(
        rig.redact(&forbidden, RedactionMode::Local),
        Err(RedactError::ForbiddenFieldPresent)
    );
    let mut unknown = rig.request("x");
    unknown.records[0].account_code = Some("XX00TEST0000000001".to_owned());
    assert_eq!(
        rig.redact(&unknown, RedactionMode::Local),
        Err(RedactError::ForbiddenFieldPresent)
    );
}

#[test]
fn a_us_tax_preparer_vault_sends_no_amount_unless_the_consent_covers_it() {
    let mut rig = rig();
    let consent = |covers: bool| UsConsent {
        signed_by: "Owner".to_owned(),
        dated: "2030-01-01".to_owned(),
        expires: "2030-12-31".to_owned(),
        recipient: "mock-a.test".to_owned(),
        purpose: "classification".to_owned(),
        covers_amount: covers,
    };
    rig.save(VaultSettingChange::RegimeSet {
        regimes: vec!["US_TAX_PREPARER".to_owned()],
    });
    let save = |rig: &mut Rig, consent: Option<UsConsent>| {
        rig.save(VaultSettingChange::EgressPrecondition {
            record: EgressPrecondition {
                processor_contract: "DPA-TEST-1".to_owned(),
                recipient: "mock-a.test".to_owned(),
                transfer_basis: [("US_TAX_PREPARER".to_owned(), "consent".to_owned())].into(),
                consent,
            },
        });
    };
    let request = rig.request("x");
    save(&mut rig, None);
    assert_eq!(
        rig.redact(&request, RedactionMode::Cloud),
        Err(RedactError::PreconditionMissing)
    );
    save(&mut rig, Some(consent(false)));
    let payload = rig.redact(&request, RedactionMode::Cloud).expect("redacts");
    assert!(!payload.field_classes().contains(&"amount".to_owned()));
    assert!(!text(&payload).contains("12345"));
    save(&mut rig, Some(consent(true)));
    let payload = rig.redact(&request, RedactionMode::Cloud).expect("redacts");
    assert!(text(&payload).contains("12345"));
    let mut expired = consent(true);
    expired.expires = "2030-03-09".to_owned();
    save(&mut rig, Some(expired));
    assert_eq!(
        rig.redact(&request, RedactionMode::Cloud),
        Err(RedactError::PreconditionMissing)
    );
    // In Local mode the amount is included whatever the consent.
    let payload = rig.redact(&request, RedactionMode::Local).expect("redacts");
    assert!(text(&payload).contains("12345"));
}

#[test]
fn seeded_forbidden_values_reach_no_payload_of_either_mode() {
    let mut rig = rig();
    rig.uk_cloud();
    // Every seed in the narrative; the masked free text of Local mode is the one place the
    // property does not cover for a name, but these seeds are all caught by the masking.
    let narrative = SEEDS.join(" ");
    let request = rig.request(&narrative);
    for mode in [RedactionMode::Cloud, RedactionMode::Local] {
        let payload = rig.redact(&request, mode).expect("redacts");
        let body = text(&payload);
        for seed in SEEDS {
            assert!(!body.contains(seed), "{mode:?} {seed}");
        }
        for name in [NAME, "Vendor Two"] {
            assert!(!body.contains(name), "{mode:?} {name}");
        }
    }
}

#[test]
fn the_token_map_is_stable_and_never_in_the_payload() {
    let mut rig = rig();
    rig.uk_cloud();
    let request = rig.request("x");
    let first = rig.redact(&request, RedactionMode::Local).expect("first");
    let second = rig.redact(&request, RedactionMode::Local).expect("second");
    assert_eq!(first.body(), second.body());
    let rows: i64 = rig
        .session
        .connection()
        .sqlite()
        .query_row("SELECT COUNT(*) FROM l5_token_map", [], |row| row.get(0))
        .expect("counts");
    assert_eq!(rows, 2);
    assert!(!text(&first).contains("l5_token_map"));
}

#[test]
fn letters_count_like_spreadsheet_columns() {
    assert_eq!(letters(0), "A");
    assert_eq!(letters(25), "Z");
    assert_eq!(letters(26), "AA");
    assert_eq!(letters(27), "AB");
    assert_eq!(letters(701), "ZZ");
    assert_eq!(letters(702), "AAA");
}
