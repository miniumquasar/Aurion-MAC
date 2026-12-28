//! The United Arab Emirates pack (S15): read through the same pack path the app uses: a
//! pack signed with the public test key, verified against the compiled cartridges (the
//! `ae` cartridge among them), stored, pinned and looked up by date. AE-G04 is
//! CONSTRUCTED in 06_CARTRIDGE_CONTRACT.md from the date and rate of the VAT law.

use aurion_cart_ae::{
    CHART, CHECKLIST, COVERS_FROM, ID, POLICY, ROLES, RULES, TRACKING, WATCH_LIST,
    configuration_schema,
};
use aurion_cartridge_api::ConfigKind;
use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::LoadedPack;
use crate::rate_tables::{RateError, resolve_rule_versions, store_pack_versions};
use crate::registry::compiled_cartridges;
use crate::verify::verify_pack_with_keys;

fn schema_value() -> Value {
    let keys: Vec<Value> = configuration_schema()
        .keys
        .iter()
        .map(|key| match &key.kind {
            ConfigKind::Bool => json!({"key": key.key, "kind": "bool", "default": key.default}),
            ConfigKind::Text => json!({"key": key.key, "kind": "text", "default": key.default}),
            ConfigKind::Choice(choices) => {
                json!({"key": key.key, "kind": "choice", "choices": choices, "default": key.default})
            }
        })
        .collect();
    json!({ "keys": keys })
}

fn ae_pack() -> PackBuilder {
    PackBuilder::new(ID, "national", 1)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!(["ae.vat"]))
        .field("configuration_schema", schema_value())
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A database with the `ae` pack stored and pinned as pin set 1.
fn ae_database() -> (Connection, LoadedPack) {
    let connection = Connection::open_in_memory().expect("a database");
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("an L3 migration");
    }
    let dir = tempfile::tempdir().expect("a directory");
    let file = ae_pack().write(dir.path(), "ae.aurpack");
    let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
        .expect("the ae pack verifies");
    store_pack_versions(&connection, &loaded).expect("stored");
    connection
        .execute("INSERT INTO l3_pin_set (pin_set_id) VALUES (1)", [])
        .expect("a pin set");
    connection
        .execute(
            "INSERT INTO l3_pin_set_pack (pin_set_id, cartridge_id, pack_version) VALUES (1, ?1, 1)",
            params![ID],
        )
        .expect("pinned");
    (connection, loaded)
}

fn payload_on(connection: &Connection, rule: &str, date: &str) -> Option<Value> {
    match resolve_rule_versions(connection, 1, &[rule], date) {
        Ok(set) => Some(set.versions[0].payload.clone()),
        Err(RateError::NoRuleInForce { .. }) => None,
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn ae_g04_no_rule_before_2018_and_five_percent_from_its_first_day() {
    let (db, _) = ae_database();
    let rate = |date: &str| payload_on(&db, "ae.vat.rate.standard", date);
    assert_eq!(rate("2017-12-31"), None);
    assert_eq!(rate("2018-01-01").expect("in force")["rate"], "0.05");
    assert_eq!(rate("2030-06-30").expect("in force")["rate"], "0.05");
}

#[test]
fn the_other_vat_rules_run_from_covers_from_and_fail_closed_before() {
    let (db, _) = ae_database();
    for rule in ["ae.vat.rate.zero", "ae.vat.exempt", "ae.vat.dz", "ae.vat.period"] {
        assert!(payload_on(&db, rule, "2017-12-31").is_none(), "{rule}");
        assert!(payload_on(&db, rule, "2018-01-01").is_some(), "{rule}");
    }
    let period = payload_on(&db, "ae.vat.period", "2026-01-01").expect("in force");
    assert_eq!(period["months"], 3);
    assert_eq!(period["due_day_after_end"], 28);
    // The free-zone income tag starts with the Tax Periods of 2023-06-01.
    assert!(payload_on(&db, "ae.ct.qfzp_class", "2023-05-31").is_none());
    assert!(payload_on(&db, "ae.ct.qfzp_class", "2023-06-01").is_some());
}

#[test]
fn the_ae_u16_rules_follow_their_instruments() {
    let (db, _) = ae_database();
    let at = |rule: &str, date: &str| payload_on(&db, rule, date).expect("in force");
    assert!(payload_on(&db, "ae.vat.unpaid_window", "2017-12-31").is_none());
    assert_eq!(at("ae.vat.unpaid_window", "2018-01-01")["months"], 6);
    // AE-G05, as corrected by the research session: 20 Business Days on both dates.
    assert_eq!(at("ae.vat.vd.days", "2026-03-31")["business_days"], 20);
    assert_eq!(at("ae.vat.vd.days", "2026-04-01")["business_days"], 20);
    // The error limit keeps AED 10,000; its wording follows each instrument.
    assert_eq!(at("ae.vat.err.limit", "2023-07-31")["corrected_in"], "return_of_discovery_period");
    assert_eq!(at("ae.vat.err.limit", "2023-08-01")["aed"], "10000.00");
    assert_eq!(at("ae.vat.err.limit", "2026-04-01")["covers_refund_overstatement"], true);
}

#[test]
fn the_ae_pack_carries_its_accounts_roles_policy_and_tracking_categories() {
    let (_, loaded) = ae_database();
    let data = crate::book_data::pack_book_data(&loaded.pack).expect("book data");
    let codes: Vec<&str> = data.chart.iter().map(|account| account.code.as_str()).collect();
    assert_eq!(codes, ["1210", "1211", "2210", "2211", "7990"]);
    for (role, account) in [
        ("output_tax", "2210"),
        ("input_tax", "1210"),
        ("reverse_charge_output_tax", "2211"),
        ("reverse_charge_input_tax", "1211"),
        ("rounding_difference", "7990"),
    ] {
        assert_eq!(data.roles.resolve(role, None, None), Some(account), "{role}");
    }
    // UAE has no deferred VAT: the role is not mapped.
    assert_eq!(data.roles.resolve("deferred_output_tax", None, None), None);
    let policy = data.ledger_policy.expect("a policy");
    assert_eq!(policy.max_year_months, 18);
    assert!(policy.year_reopen_allowed && policy.lock_move_back_allowed);
    let ids: Vec<&str> = data
        .tracking
        .iter()
        .map(|category| category.category_id.as_str())
        .collect();
    assert_eq!(ids, ["ae.emirate", "ae.qfzp_class"]);
    assert_eq!(data.tracking[0].values.len(), 7);
}

#[test]
fn an_ae_pack_signed_by_another_key_or_naming_an_unknown_module_is_refused() {
    let refused = |builder: &PackBuilder| {
        let dir = tempfile::tempdir().expect("a directory");
        let file = builder.write(dir.path(), "ae.aurpack");
        verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect_err("a refusal")
            .code()
    };
    let mut other_key = ae_pack();
    other_key.secret = [9; 32];
    assert_eq!(refused(&other_key), "SignatureInvalid");
    assert_eq!(refused(&ae_pack().field("module_version", json!(3))), "UnknownModuleVersion");
}
