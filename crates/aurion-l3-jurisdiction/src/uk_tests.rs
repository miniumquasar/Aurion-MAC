//! The United Kingdom pack (S09): every dated rate the blueprint sources, read
//! through the same pack path the app uses: a pack signed with the public test
//! key, verified against the compiled cartridges (the UK among them), stored,
//! pinned and looked up by date. The golden cases UK-G07 to UK-G09 are
//! CONSTRUCTED in 06_CARTRIDGE_CONTRACT.md: they have no worked example in the
//! research, only the dates and rates of the enacted measures.

use aurion_cart_uk::{CHART, COVERS_FROM, ID, ROLES, RULES, WATCH_LIST, configuration_schema};
use aurion_cartridge_api::{ConfigKind, ContentClass};
use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::LoadedPack;
use crate::rate_tables::{RateError, resolve_rule_versions, store_pack_versions};
use crate::registry::compiled_cartridges;
use crate::verify::verify_pack_with_keys;

/// The schema in its manifest form.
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

/// A database with the UK pack stored and pinned as pin set 1.
fn uk_database() -> (Connection, LoadedPack) {
    let connection = Connection::open_in_memory().expect("a database");
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("an L3 migration");
    }
    let dir = tempfile::tempdir().expect("a directory");
    let file = PackBuilder::new(ID, "national", 1)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!(["uk.vat_return"]))
        .field("configuration_schema", schema_value())
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
        .write(dir.path(), "uk.aurpack");
    let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
        .expect("the UK pack verifies");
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

/// The rate on `date`, or `None` when no rule is in force.
fn rate_on(connection: &Connection, rule: &str, date: &str) -> Option<String> {
    match resolve_rule_versions(connection, 1, &[rule], date) {
        Ok(set) => Some(
            set.versions[0].payload["rate"]
                .as_str()
                .expect("a rate")
                .to_owned(),
        ),
        Err(RateError::NoRuleInForce { .. }) => None,
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn the_standard_rate_follows_the_three_dated_changes() {
    let (db, _) = uk_database();
    let rate = |date: &str| rate_on(&db, "uk.vat.rate.standard", date);
    assert_eq!(rate("2008-12-01").as_deref(), Some("0.15"));
    assert_eq!(rate("2009-12-31").as_deref(), Some("0.15"));
    assert_eq!(rate("2010-01-01").as_deref(), Some("0.175"));
    // UK-G08, standard rate half.
    assert_eq!(rate("2011-01-03").as_deref(), Some("0.175"));
    assert_eq!(rate("2011-01-04").as_deref(), Some("0.20"));
    assert_eq!(rate("2030-06-30").as_deref(), Some("0.20"));
}

#[test]
fn the_reduced_and_zero_rates_run_from_covers_from() {
    let (db, _) = uk_database();
    assert_eq!(
        rate_on(&db, "uk.vat.rate.reduced", "2008-12-01").as_deref(),
        Some("0.05")
    );
    assert_eq!(
        rate_on(&db, "uk.vat.rate.zero", "2030-01-01").as_deref(),
        Some("0.00")
    );
    // Before covers_from the pack says nothing: no rule is in force.
    assert_eq!(rate_on(&db, "uk.vat.rate.reduced", "2008-11-30"), None);
}

#[test]
fn hospitality_follows_uk_g08() {
    let (db, _) = uk_database();
    let rate = |date: &str| rate_on(&db, "uk.vat.rate.hospitality", date);
    assert_eq!(rate("2020-07-14"), None);
    assert_eq!(rate("2020-07-15").as_deref(), Some("0.05"));
    assert_eq!(rate("2021-09-30").as_deref(), Some("0.05"));
    assert_eq!(rate("2021-10-01").as_deref(), Some("0.125"));
    assert_eq!(rate("2022-03-31").as_deref(), Some("0.125"));
    assert_eq!(rate("2022-04-01").as_deref(), Some("0.20"));
}

#[test]
fn children_and_family_items_follow_uk_g07() {
    let (db, _) = uk_database();
    let rate = |date: &str| rate_on(&db, "uk.vat.rate.children_family", date);
    assert_eq!(rate("2026-06-24"), None);
    assert_eq!(rate("2026-06-25").as_deref(), Some("0.05"));
    assert_eq!(rate("2026-09-01").as_deref(), Some("0.05"));
    assert_eq!(rate("2026-09-02").as_deref(), Some("0.20"));
}

#[test]
fn domestic_electricity_and_construction_follow_uk_g09() {
    let (db, _) = uk_database();
    let elec = |date: &str| rate_on(&db, "uk.vat.rate.dom_elec_gb", date);
    // The version before 2026-10-01 waits on UK-U19: it is not shipped.
    assert_eq!(elec("2026-09-30"), None);
    assert_eq!(elec("2026-10-01").as_deref(), Some("0.00"));
    assert_eq!(elec("2027-03-31").as_deref(), Some("0.00"));
    // The tombstone: nothing is substituted for the rate after the zero rate.
    assert_eq!(elec("2027-04-01"), None);
    // The domestic reverse charge for construction starts on 2021-03-01.
    let in_force = |rule: &str, date: &str| resolve_rule_versions(&db, 1, &[rule], date).is_ok();
    assert!(!in_force("uk.vat.drc_construction", "2021-02-28"));
    assert!(in_force("uk.vat.drc_construction", "2021-03-01"));
    assert!(!in_force("uk.vat.pva", "2020-12-31"));
    assert!(in_force("uk.vat.pva", "2021-01-01"));
}

#[test]
fn the_watch_list_is_in_the_pack_and_changes_no_rule() {
    let (db, loaded) = uk_database();
    let file = loaded
        .pack
        .data
        .iter()
        .find(|file| file.class == ContentClass::WatchList)
        .expect("a watch list");
    let value: Value = serde_json::from_slice(&file.bytes).expect("JSON");
    let entries = value["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|entry| entry["date"] == "2026-11-01"));
    // The announced EV and medicine measures appear in no rule table.
    let rows: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM l3_rule_version WHERE rule_id LIKE '%ev%' OR rule_id LIKE '%medicine%'",
            [],
            |row| row.get(0),
        )
        .expect("a count");
    assert_eq!(rows, 0);
}

#[test]
fn every_version_starts_on_or_after_covers_from_and_none_is_dated_by_an_open_item() {
    let (db, _) = uk_database();
    let earliest: String = db
        .query_row("SELECT MIN(valid_from) FROM l3_rule_version", [], |row| {
            row.get(0)
        })
        .expect("a date");
    assert!(earliest.as_str() >= COVERS_FROM, "{earliest}");
    let open: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM l3_rule_version WHERE rule_id IN ('uk.err.limit','uk.err.time','uk.vat.car_lease_block')",
            [],
            |row| row.get(0),
        )
        .expect("a count");
    assert_eq!(open, 0, "the UK-U19 rules are not shipped");
}

#[test]
fn the_uk_pack_carries_the_vat_accounts_and_the_role_map_that_names_them() {
    let (_, loaded) = uk_database();
    let data = crate::book_data::pack_book_data(&loaded.pack).expect("book data");
    let codes: Vec<&str> = data
        .chart
        .iter()
        .map(|account| account.code.as_str())
        .collect();
    assert_eq!(
        codes,
        ["1210", "1211", "1220", "2210", "2211", "2220", "7990"]
    );
    // Every one of the seven role keys resolves to an account of the template.
    for (role, account) in [
        ("output_tax", "2210"),
        ("input_tax", "1210"),
        ("reverse_charge_output_tax", "2211"),
        ("reverse_charge_input_tax", "1211"),
        ("deferred_output_tax", "2220"),
        ("deferred_input_tax", "1220"),
        ("rounding_difference", "7990"),
    ] {
        assert_eq!(
            data.roles.resolve(role, None, None),
            Some(account),
            "{role}"
        );
    }
}
