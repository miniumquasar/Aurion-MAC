//! The Germany pack (S18): read through the same pack path the app uses: a pack signed with
//! the public test key, verified against the compiled cartridges (the `de` cartridge among
//! them), stored, pinned and looked up by date. DE-G06 is from 06_CARTRIDGE_CONTRACT.md;
//! DE-G07 is as corrected in docs/research/DE.md. The due days are worked from the statutes
//! the pack cites and the 2027 calendar (1 January 2027 is a Friday).

use aurion_cart_de::{CHART, COVERS_FROM, ID, POLICY, ROLES, RULES, USTVA, WATCH_LIST, configuration_schema};
use aurion_cartridge_api::{ConfigKind, ConfigurationValues};
use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::LoadedPack;
use crate::calendar::pinned_calendar;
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

fn de_pack() -> PackBuilder {
    PackBuilder::new(ID, "national", 1)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([USTVA]))
        .field("configuration_schema", schema_value())
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A database with the `de` pack stored and pinned as pin set 1.
fn de_database() -> (Connection, LoadedPack) {
    let connection = Connection::open_in_memory().expect("a database");
    for (_, _, sql) in crate::MIGRATIONS {
        connection.execute_batch(sql).expect("an L3 migration");
    }
    let dir = tempfile::tempdir().expect("a directory");
    let file = de_pack().write(dir.path(), "de.aurpack");
    let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
        .expect("the de pack verifies");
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

/// The rate of `rule` on `date`, or `None` when no version is in force.
fn rate_on(connection: &Connection, rule: &str, date: &str) -> Option<String> {
    payload_on(connection, rule, date).map(|payload| payload["rate"].as_str().expect("a rate").to_owned())
}

#[test]
fn de_g06_the_standard_rate_follows_its_three_versions_and_fails_closed_before_2007() {
    let (db, _) = de_database();
    let rate = |date: &str| rate_on(&db, "de.vat.rate.standard", date);
    assert_eq!(rate("2006-12-31"), None);
    assert_eq!(rate("2020-06-30").as_deref(), Some("0.19"));
    assert_eq!(rate("2020-07-01").as_deref(), Some("0.16"));
    assert_eq!(rate("2020-12-31").as_deref(), Some("0.16"));
    assert_eq!(rate("2021-01-01").as_deref(), Some("0.19"));
}

#[test]
fn de_g07_the_reduced_catering_and_gas_rates_follow_their_dates() {
    let (db, _) = de_database();
    let reduced = |date: &str| rate_on(&db, "de.vat.rate.reduced", date);
    assert_eq!(reduced("2006-12-31"), None);
    assert_eq!(reduced("2020-06-30").as_deref(), Some("0.07"));
    assert_eq!(reduced("2020-07-01").as_deref(), Some("0.05"));
    assert_eq!(reduced("2021-01-01").as_deref(), Some("0.07"));
    let catering = |date: &str| rate_on(&db, "de.vat.rate.catering", date);
    assert_eq!(catering("2020-06-30"), None);
    assert_eq!(catering("2020-07-01").as_deref(), Some("0.05"));
    assert_eq!(catering("2021-01-01").as_deref(), Some("0.07"));
    assert_eq!(catering("2023-12-31").as_deref(), Some("0.07"));
    // The standard rate applied in 2024 and 2025: a tombstone, not a rate.
    assert_eq!(catering("2024-01-01"), None);
    assert_eq!(catering("2025-12-31"), None);
    assert_eq!(catering("2026-01-01").as_deref(), Some("0.07"));
    let gas = |date: &str| payload_on(&db, "de.vat.rate.gasheat", date);
    assert_eq!(gas("2022-09-30"), None);
    assert_eq!(gas("2024-03-31").expect("in force")["rate_rule"], "de.vat.rate.reduced");
    assert_eq!(gas("2024-04-01"), None);
}

#[test]
fn the_limits_start_where_the_research_found_their_first_day_and_fail_closed_before() {
    let (db, _) = de_database();
    let at = |rule: &str, date: &str| payload_on(&db, rule, date);
    assert_eq!(at("de.vat.ku.limits", "2019-12-31"), None);
    let earlier = at("de.vat.ku.limits", "2024-12-31").expect("in force");
    assert_eq!((earlier["prior_year"].as_str(), earlier["effect"].as_str()), (Some("22000.00"), Some("not_levied")));
    let current = at("de.vat.ku.limits", "2025-01-01").expect("in force");
    assert_eq!((current["prior_year"].as_str(), current["current_year"].as_str()), (Some("25000.00"), Some("100000.00")));
    assert_eq!((current["effect"].as_str(), current["waiver_years"].as_i64()), (Some("exempt"), Some(5)));
    assert_eq!(at("de.vat.receipts.limit", "2019-12-31"), None);
    assert_eq!(at("de.vat.receipts.limit", "2023-12-31").expect("in force")["prior_year_total_turnover"], "600000.00");
    assert_eq!(at("de.vat.receipts.limit", "2024-01-01").expect("in force")["prior_year_total_turnover"], "800000.00");
    assert_eq!(at("de.ustva.freq.limits", "2024-12-31"), None);
    let frequency = at("de.ustva.freq.limits", "2025-01-01").expect("in force");
    assert_eq!((frequency["monthly_above"].as_str(), frequency["exempt_up_to"].as_str()), (Some("9000.00"), Some("2000.00")));
    assert_eq!(at("de.vat.rc13b.min", "2014-12-31"), None);
    assert_eq!(at("de.vat.rc13b.min", "2015-01-01").expect("in force")["min_net"], "5000.00");
    // The deadlines were read in the text in force on 2026-12-27; no earlier day is claimed.
    for rule in ["de.ustva.due", "de.zm.due"] {
        assert_eq!(at(rule, "2026-12-26"), None, "{rule}");
        assert!(at(rule, "2026-12-27").is_some(), "{rule}");
    }
    assert_eq!(at("de.ustva.due", "2027-01-31").expect("in force")["day_after_period_end"], 10);
    assert_eq!(at("de.zm.due", "2027-01-31").expect("in force")["goods_day_after_month"], 25);
}

#[test]
fn the_de_pack_carries_its_accounts_roles_policy_and_watch_list() {
    let (_, loaded) = de_database();
    let data = crate::book_data::pack_book_data(&loaded.pack).expect("book data");
    let codes: Vec<&str> = data.chart.iter().map(|account| account.code.as_str()).collect();
    assert_eq!(codes, ["1210", "1211", "2210", "2211", "2215", "2220", "7990"]);
    for (role, account) in [
        ("output_tax", "2210"),
        ("input_tax", "1210"),
        ("reverse_charge_output_tax", "2211"),
        ("reverse_charge_input_tax", "1211"),
        ("deferred_output_tax", "2220"),
        ("rounding_difference", "7990"),
    ] {
        assert_eq!(data.roles.resolve(role, None, None), Some(account), "{role}");
    }
    // The receipts basis defers no input tax (research DE-U08): the role is not mapped.
    assert_eq!(data.roles.resolve("deferred_input_tax", None, None), None);
    let policy = data.ledger_policy.expect("a policy");
    assert_eq!(policy.max_year_months, 12);
    // No longer first or last year: the law knows only shorter ones (research DE-U25).
    assert_eq!((policy.first_year_max_months, policy.cessation_max_months), (None, None));
    assert!(policy.year_reopen_allowed && policy.adjustment_period_allowed && policy.lock_move_back_allowed);
    assert_eq!(WATCH_LIST.matches("\"date\"").count(), 3);
}

/// The periods of `date`'s calendar under `settings`, as `(code, start, end, due day)`.
fn calendar(db: &Connection, settings: &[(&str, &str)], date: &str) -> Vec<(String, String, String, Option<String>)> {
    let values = ConfigurationValues(
        settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    );
    pinned_calendar(
        db,
        1,
        |cartridge| {
            assert_eq!(cartridge, ID);
            Ok(values)
        },
        date,
    )
    .expect("a calendar")
    .into_iter()
    .map(|entry| {
        assert_eq!(entry.obligation, USTVA);
        assert!(entry.due.as_ref().is_none_or(|due| !due.holidays_applied));
        (entry.period.code, entry.period.start, entry.period.end, entry.due.map(|due| due.date))
    })
    .collect()
}

#[test]
fn the_monthly_calendar_carries_the_tenth_day_or_the_next_working_day() {
    let (db, _) = de_database();
    let periods = calendar(&db, &[("de.ustva_frequency", "monthly")], "2027-06-15");
    assert_eq!(periods.len(), 36);
    let of = |code: &str| periods.iter().find(|period| period.0 == code).expect("the period").clone();
    assert_eq!(of("2027-01"), ("2027-01".into(), "2027-01-01".into(), "2027-01-31".into(), Some("2027-02-10".into())));
    // 10 April 2027 is a Saturday.
    assert_eq!(of("2027-03").3.as_deref(), Some("2027-04-12"));
    // 10 October 2027 is a Sunday.
    assert_eq!(of("2027-09").3.as_deref(), Some("2027-10-11"));
    assert_eq!(of("2027-12").3.as_deref(), Some("2028-01-10"));
    // December 2026 ends after the deadline rule's first day; November 2026 before it.
    assert_eq!(of("2026-12").3.as_deref(), Some("2027-01-11"));
    assert_eq!(of("2026-11").3, None);
}

#[test]
fn the_quarterly_calendar_with_the_standing_extension_is_a_month_later() {
    let (db, _) = de_database();
    let settings = [("de.ustva_frequency", "quarterly"), ("de.standing_extension", "true")];
    let periods = calendar(&db, &settings, "2027-06-15");
    let year: Vec<_> = periods.iter().filter(|period| period.2.starts_with("2027")).cloned().collect();
    assert_eq!(
        year,
        [
            ("2027-03".into(), "2027-01-01".into(), "2027-03-31".into(), Some("2027-05-10".into())),
            ("2027-06".into(), "2027-04-01".into(), "2027-06-30".into(), Some("2027-08-10".into())),
            ("2027-09".into(), "2027-07-01".into(), "2027-09-30".into(), Some("2027-11-10".into())),
            ("2027-12".into(), "2027-10-01".into(), "2027-12-31".into(), Some("2028-02-10".into())),
        ]
    );
}

#[test]
fn exempt_and_an_unset_frequency_have_no_period_and_another_pin_set_no_calendar() {
    let (db, _) = de_database();
    assert!(calendar(&db, &[("de.ustva_frequency", "exempt")], "2027-06-15").is_empty());
    assert!(calendar(&db, &[], "2027-06-15").is_empty());
    let none = pinned_calendar(&db, 2, |_| Ok(ConfigurationValues::default()), "2027-06-15").expect("read");
    assert!(none.is_empty());
}

#[test]
fn a_de_pack_signed_by_another_key_or_naming_an_unknown_module_is_refused() {
    let refused = |builder: &PackBuilder| {
        let dir = tempfile::tempdir().expect("a directory");
        let file = builder.write(dir.path(), "de.aurpack");
        verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect_err("a refusal")
            .code()
    };
    let mut other_key = de_pack();
    other_key.secret = [9; 32];
    assert_eq!(refused(&other_key), "SignatureInvalid");
    assert_eq!(refused(&de_pack().field("module_version", json!(4))), "UnknownModuleVersion");
}
