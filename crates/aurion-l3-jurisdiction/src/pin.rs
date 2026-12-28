//! `l3.rate_tables.pin_pack_set` and `drift_report` (06 section 4.2, D-78,
//! D-194).
//!
//! A vault pins one pack version per loaded cartridge. The pin set is
//! replaced only as a whole, in one unit, and only by the Owner (the role
//! check is L4's). The unit stores the rule versions of every pinned pack,
//! applies the national pack's ledger policy as a dated version, sets the
//! numbering scheme and writes `PACK_PINNED`. A refusal anywhere, a
//! `RelaxationRefused` included, rolls the whole upgrade back.

use aurion_cartridge_api::CartridgeKind;
use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::period::{PolicySource, ledger_policy};
use aurion_l1_ledger::posting::{BookId, LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::book_data::pack_book_data;
use crate::rate_tables::{RateError, store_pack_versions};
use crate::verify::LoadedPack;

/// Why a pin set is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinError {
    /// The set is empty, has no single national pack, or names a cartridge
    /// twice.
    PackNotVerified,
    /// An overlay whose `requires` list lacks the vault's national cartridge.
    OverlayNotAllowed,
    /// The vault is pinned to another national cartridge. Its books were set up for that one,
    /// so a pin set upgrades it and never replaces it.
    NationalCartridgeFixed,
    /// A rule version could not be stored.
    Rate(RateError),
    /// An L1 refusal, such as `RelaxationRefused`.
    Ledger(LedgerError),
}

impl PinError {
    /// The code named in the blueprint, or that of the underlying refusal.
    pub fn code(&self) -> &'static str {
        match self {
            PinError::PackNotVerified => "PackNotVerified",
            PinError::OverlayNotAllowed => "OverlayNotAllowed",
            PinError::NationalCartridgeFixed => "NationalCartridgeFixed",
            PinError::Rate(error) => error.code(),
            PinError::Ledger(error) => error.code(),
        }
    }
}

impl From<LedgerError> for PinError {
    fn from(error: LedgerError) -> PinError {
        PinError::Ledger(error)
    }
}

impl From<RateError> for PinError {
    fn from(error: RateError) -> PinError {
        PinError::Rate(error)
    }
}

/// What a pin leaves behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinReceipt {
    pub pin_set_id: i64,
    pub audit_seq: i64,
}

/// The documents whose stored rule versions would resolve differently under
/// another pin set. Empty until S10 posts cartridge components.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DriftReport {
    pub documents: Vec<String>,
}

/// `l3.rate_tables.drift_report`: empty in S09 (nothing posted carries a
/// cartridge component before S10).
#[must_use]
pub fn drift_report(_previous_pin_set: i64, _current_pin_set: i64) -> DriftReport {
    DriftReport::default()
}

/// `l3.rate_tables.pin_pack_set`: replaces the vault's pin set by `packs`.
///
/// # Errors
/// `PackNotVerified`, `OverlayNotAllowed`, `NationalCartridgeFixed`, `RelaxationRefused` and the other
/// refusals of the units it runs; nothing is written on an error.
pub fn pin_pack_set(
    ledger: &mut LedgerConnection,
    book: BookId,
    packs: &[LoadedPack],
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<PinReceipt, PinError> {
    let national = single_national(packs)?;
    for pack in packs {
        if pack.pack.kind != CartridgeKind::National
            && !pack.pack.requires.contains(&national.pack.cartridge_id)
        {
            return Err(PinError::OverlayNotAllowed);
        }
    }
    // Every pin set holds the national cartridge of the one before it (its overlays require it).
    let held = pinned_packs(&*ledger)?;
    if !held.is_empty() && !held.iter().any(|(id, _)| *id == national.pack.cartridge_id) {
        return Err(PinError::NationalCartridgeFixed);
    }
    let data = pack_book_data(&national.pack).map_err(|_| PinError::PackNotVerified)?;

    with_unit(ledger, actor, LayerTag::L3, |unit| {
        for pack in packs {
            store_pack_versions(unit.sql(), pack)?;
        }
        unit.step_done()?;
        if let Some(policy) = data.ledger_policy {
            let current = ledger_policy(&*unit, book, utc.date())?;
            if current != policy {
                unit.apply_ledger_policy(book, &policy, &PolicySource::Pack(policy), utc)?;
            }
        }
        unit.set_numbering_scheme(book, data.numbering, utc.date())?;
        let next: i64 = unit
            .sql()
            .query_row(
                "SELECT COALESCE(MAX(pin_set_id), 0) + 1 FROM l3_pin_set",
                [],
                |row| row.get(0),
            )
            .map_err(|error| RateError::Store(error.to_string()))?;
        let audit_seq = unit
            .append_audit(&AuditEventDraft {
                action: AuditAction::new("PACK_PINNED")?,
                object_ref: format!("pin_set:{next}"),
                payload_digest: digest_of(packs),
                utc,
            })?
            .seq;
        let store = |error: rusqlite::Error| RateError::Store(error.to_string());
        unit.sql()
            .execute(
                "INSERT INTO l3_pin_set (pin_set_id, audit_seq) VALUES (?1, ?2)",
                params![next, audit_seq],
            )
            .map_err(store)?;
        for rule in &data.checklist {
            let stored = rule.params.as_ref().map(|value| value.to_string());
            unit.sql()
                .execute(
                    "INSERT INTO l3_checklist_rule (pin_set_id, item_id, kind, label_key, params) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![next, rule.item_id, rule.kind, rule.label_key, stored],
                )
                .map_err(store)?;
        }
        for category in &data.tracking {
            let values = serde_json::to_string(&category.values)
                .map_err(|error| RateError::Store(error.to_string()))?;
            unit.sql()
                .execute(
                    "INSERT INTO l3_tracking_category (pin_set_id, category_id, kind, value_names) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![next, category.category_id, category.kind, values],
                )
                .map_err(store)?;
        }
        for pack in packs {
            unit.sql()
                .execute(
                    "INSERT INTO l3_pin_set_pack (pin_set_id, cartridge_id, pack_version) VALUES (?1, ?2, ?3)",
                    params![
                        next,
                        pack.pack.cartridge_id,
                        i64::try_from(pack.pack.pack_version).unwrap_or(i64::MAX)
                    ],
                )
                .map_err(store)?;
        }
        Ok::<PinReceipt, PinError>(PinReceipt {
            pin_set_id: next,
            audit_seq,
        })
    })
}

/// `l3.rate_tables.pinned_checklist_rules` (S14): the checklist rules copied into the vault by the
/// newest pin set, in the order the pack lists them. Empty for a vault with no pin set. Writes
/// nothing.
///
/// # Errors
/// `Store` when the vault cannot be read.
pub fn pinned_checklist_rules(
    ledger: &(impl aurion_l1_ledger::LedgerRead + ?Sized),
) -> Result<Vec<crate::book_data::ChecklistItem>, RateError> {
    let store = |error: rusqlite::Error| RateError::Store(error.to_string());
    let mut statement = ledger
        .read_sql()
        .prepare(
            "SELECT item_id, kind, label_key, params FROM l3_checklist_rule \
             WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set) ORDER BY rowid",
        )
        .map_err(store)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(store)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store)?;
    rows.into_iter()
        .map(|(item_id, kind, label_key, params)| {
            let params = match params {
                None => None,
                Some(text) => Some(
                    serde_json::from_str(&text)
                        .map_err(|error| RateError::Store(error.to_string()))?,
                ),
            };
            Ok(crate::book_data::ChecklistItem {
                item_id,
                kind,
                label_key,
                params,
            })
        })
        .collect()
}

/// `l3.rate_tables.pinned_tracking` (S16): the tracking categories copied into the vault by the
/// newest pin set, in the order the pack lists them, each with its kind (D-195). Empty for a
/// vault with no pin set. Writes nothing.
///
/// # Errors
/// `Store` when the vault cannot be read.
pub fn pinned_tracking(
    ledger: &(impl aurion_l1_ledger::LedgerRead + ?Sized),
) -> Result<Vec<crate::book_data::TrackingCategory>, RateError> {
    let store = |error: rusqlite::Error| RateError::Store(error.to_string());
    let mut statement = ledger
        .read_sql()
        .prepare(
            "SELECT category_id, kind, value_names FROM l3_tracking_category \
             WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set) ORDER BY rowid",
        )
        .map_err(store)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(store)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store)?;
    rows.into_iter()
        .map(|(category_id, kind, values)| {
            Ok(crate::book_data::TrackingCategory {
                category_id,
                kind,
                values: serde_json::from_str(&values)
                    .map_err(|error| RateError::Store(error.to_string()))?,
            })
        })
        .collect()
}

/// `l3.rate_tables.pinned_packs` (S27): the packs of the vault's newest pin set, as
/// (cartridge, pack version), in cartridge order. Empty for a vault with no pin set. Writes
/// nothing.
///
/// # Errors
/// `Store` when the vault cannot be read.
pub fn pinned_packs(
    ledger: &(impl aurion_l1_ledger::LedgerRead + ?Sized),
) -> Result<Vec<(String, u64)>, RateError> {
    let store = |error: rusqlite::Error| RateError::Store(error.to_string());
    let mut statement = ledger
        .read_sql()
        .prepare(
            "SELECT cartridge_id, pack_version FROM l3_pin_set_pack \
             WHERE pin_set_id = (SELECT MAX(pin_set_id) FROM l3_pin_set) ORDER BY cartridge_id",
        )
        .map_err(store)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))
        .map_err(store)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store)?;
    rows.into_iter()
        .map(|(cartridge, version)| {
            let version = u64::try_from(version).map_err(|_| RateError::Store("a pack version below zero".to_owned()))?;
            Ok((cartridge, version))
        })
        .collect()
}

/// The one national pack of a set; a set with none, several, or a cartridge
/// named twice is not a valid pin set.
fn single_national(packs: &[LoadedPack]) -> Result<&LoadedPack, PinError> {
    let mut ids: Vec<&str> = packs.iter().map(|p| p.pack.cartridge_id.as_str()).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(PinError::PackNotVerified);
    }
    let mut national = packs
        .iter()
        .filter(|p| p.pack.kind == CartridgeKind::National);
    match (national.next(), national.next()) {
        (Some(only), None) => Ok(only),
        _ => Err(PinError::PackNotVerified),
    }
}

/// SHA-256 (lowercase hex) of the pinned packs: cartridge, version and
/// manifest digest, in cartridge order.
fn digest_of(packs: &[LoadedPack]) -> String {
    let mut lines: Vec<String> = packs
        .iter()
        .map(|p| {
            format!(
                "{}@{}:{}",
                p.pack.cartridge_id, p.pack.pack_version, p.pack.manifest_digest
            )
        })
        .collect();
    lines.sort();
    Sha256::digest(lines.join(";").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rate_tables::resolve_rule_versions;
    use crate::registry::{TP_ID, TP_OVERLAY_ID, compiled_cartridges};
    use crate::verify::verify_pack_with_keys;
    use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};
    use aurion_l1_ledger::audit::testing::test_actor;
    use aurion_l1_ledger::chart::{BookSpec, create_book};
    use aurion_l1_ledger::journal::{NumberingScheme, numbering_scheme};
    use aurion_l1_ledger::period::LedgerPolicy;
    use aurion_l1_ledger::{Date, MIGRATIONS};
    use rusqlite::Connection;
    use serde_json::json;

    const CHART: &[u8] =
        br#"{"accounts":[{"code":"2200","name":"Output tax","type":"liability"}]}"#;
    const RULES_1: &[u8] = br#"{"rules":[{"rule_id":"rate.standard","versions":[
        {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
        {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"}]}]}"#;
    const RULES_2: &[u8] = br#"{"rules":[{"rule_id":"rate.standard","versions":[
        {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"TP"},
        {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"TP"},
        {"version":3,"valid_from":"2030-04-01","payload":{"rate":"0.05"},"source":"TP"}]}]}"#;
    /// The Default policy, spelled as a pack ships it.
    const POLICY_SAME: &[u8] = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
        "long_year_exceptions":[]}"#;
    /// Tighter: a back-posting limit.
    const POLICY_TIGHTER: &[u8] = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"refused_after_following_period_ends",
        "max_year_months":12,"long_year_exceptions":[]}"#;
    /// Relaxing: a first-year exception the vault's policy does not list.
    const POLICY_RELAXES: &[u8] = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
        "long_year_exceptions":[{"kind":"first_year","max_months":18}]}"#;

    fn loaded(
        cartridge: &str,
        kind: &str,
        version: u64,
        rules: &[u8],
        policy: &[u8],
    ) -> LoadedPack {
        let dir = tempfile::tempdir().expect("a directory");
        let mut builder = PackBuilder::new(cartridge, kind, version)
            .file("data/chart.json", "chart_template", CHART)
            .file("data/rules.json", "rules", rules)
            .file("data/policy.json", "ledger_policy", policy);
        if kind == "overlay" {
            builder = builder.field("requires", json!([TP_ID]));
        }
        let file = builder.write(dir.path(), "pack.aurpack");
        verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges()).expect("valid")
    }

    struct Bench {
        ledger: LedgerConnection,
        book: BookId,
        actor: HumanActor,
    }

    fn bench() -> Bench {
        let connection = Connection::open_in_memory().expect("opens");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("fk");
        for migration in MIGRATIONS {
            connection
                .execute_batch(migration.sql)
                .expect("an L1 migration");
        }
        for (_, _, sql) in crate::MIGRATIONS {
            connection.execute_batch(sql).expect("an L3 migration");
        }
        let mut ledger = LedgerConnection::new(connection).expect("a ledger");
        aurion_l1_ledger::audit::register_actions(&mut ledger, &crate::audit_action_specs())
            .expect("registers");
        let actor = test_actor();
        let spec = BookSpec {
            entity_name: "Pin".to_owned(),
            base_currency: aurion_money::currency("GBP").expect("GBP"),
        };
        let book = create_book(&mut ledger, &spec, &actor).expect("a book");
        Bench {
            ledger,
            book,
            actor,
        }
    }

    fn at(text: &str) -> UtcTimestamp {
        text.parse().expect("a timestamp")
    }

    fn count(bench: &Bench, table: &str) -> i64 {
        bench
            .ledger
            .sqlite()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("a count")
    }

    fn policy_rows(bench: &Bench) -> i64 {
        count(bench, "l1_ledger_policy_version")
    }

    fn audit_rows(bench: &Bench, code: &str) -> i64 {
        bench
            .ledger
            .sqlite()
            .query_row(
                "SELECT COUNT(*) FROM l1_audit_event WHERE action = ?1",
                [code],
                |row| row.get(0),
            )
            .expect("a count")
    }

    const CHECKLIST: &[u8] = br#"{"items":[
        {"item_id":"uk.unallocated","kind":"UnallocatedPayment","label_key":"uk.note.unallocated"},
        {"item_id":"uk.bills","kind":"UnpaidBillWindow","label_key":"uk.bills","parameters":{"days":60}}]}"#;

    const TRACKING: &[u8] =
        br#"{"categories":[{"category_id":"tp.place","kind":"tax_fact","values":["north","south"]}]}"#;

    #[test]
    fn a_pin_copies_the_checklist_rules_and_a_vault_with_no_pin_has_none() {
        let mut b = bench();
        assert_eq!(
            pinned_checklist_rules(&b.ledger).expect("reads"),
            Vec::new()
        );
        assert_eq!(pinned_tracking(&b.ledger).expect("reads"), Vec::new());
        let dir = tempfile::tempdir().expect("a directory");
        let file = PackBuilder::new(TP_ID, "national", 1)
            .file("data/chart.json", "chart_template", CHART)
            .file("data/rules.json", "rules", RULES_1)
            .file("data/policy.json", "ledger_policy", POLICY_SAME)
            .file("data/checklist.json", "checklist_rules", CHECKLIST)
            .file("data/tracking.json", "tracking_categories", TRACKING)
            .write(dir.path(), "pack.aurpack");
        let pack = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect("valid");
        pin_pack_set(
            &mut b.ledger,
            b.book,
            &[pack],
            &b.actor,
            at("2030-01-02T09:00:00Z"),
        )
        .expect("pinned");
        let rules = pinned_checklist_rules(&b.ledger).expect("reads");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].kind, "UnallocatedPayment");
        assert_eq!(rules[0].params, None);
        assert_eq!(rules[1].params, Some(json!({"days": 60})));
        assert!(
            b.ledger
                .sqlite()
                .execute("UPDATE l3_checklist_rule SET kind = 'x'", [])
                .is_err(),
            "the rule rows are insert-only"
        );
        // The pack's tracking categories are copied with their kind (D-195).
        let tracking = pinned_tracking(&b.ledger).expect("reads");
        assert_eq!(tracking.len(), 1);
        assert_eq!(
            (tracking[0].category_id.as_str(), tracking[0].kind.as_str()),
            ("tp.place", "tax_fact")
        );
        assert_eq!(tracking[0].values, ["north", "south"]);
        assert!(
            b.ledger
                .sqlite()
                .execute("DELETE FROM l3_tracking_category", [])
                .is_err(),
            "the tracking rows are insert-only"
        );
    }

    #[test]
    fn the_first_pin_stores_the_pack_sets_numbering_and_writes_pack_pinned() {
        let mut b = bench();
        let pack = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        let receipt = pin_pack_set(
            &mut b.ledger,
            b.book,
            &[pack],
            &b.actor,
            at("2030-01-02T09:00:00Z"),
        )
        .expect("pinned");
        assert_eq!(receipt.pin_set_id, 1);
        assert_eq!(audit_rows(&b, "PACK_PINNED"), 1);
        assert_eq!(count(&b, "l3_rule_version"), 2);
        // A policy equal to the one in force writes no new version.
        assert_eq!(policy_rows(&b), 1);
        assert_eq!(audit_rows(&b, "POLICY_CHANGED"), 0);
        assert_eq!(
            numbering_scheme(b.ledger.sqlite(), b.book).expect("a scheme"),
            NumberingScheme::Continuous
        );
        let set = resolve_rule_versions(b.ledger.sqlite(), 1, &["rate.standard"], "2030-06-30")
            .expect("in force");
        assert_eq!(set.versions[0].version, 1);
    }

    #[test]
    fn an_upgrade_replaces_the_set_keeps_the_old_copy_and_adds_a_dated_policy_version() {
        let mut b = bench();
        let one = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        pin_pack_set(
            &mut b.ledger,
            b.book,
            &[one],
            &b.actor,
            at("2030-01-02T09:00:00Z"),
        )
        .expect("pinned");
        let two = loaded(TP_ID, "national", 2, RULES_2, POLICY_TIGHTER);
        let receipt = pin_pack_set(
            &mut b.ledger,
            b.book,
            &[two],
            &b.actor,
            at("2030-02-01T09:00:00Z"),
        )
        .expect("upgraded");
        assert_eq!(receipt.pin_set_id, 2);
        assert_eq!(audit_rows(&b, "PACK_PINNED"), 2);
        assert_eq!(audit_rows(&b, "POLICY_CHANGED"), 1);
        assert_eq!(policy_rows(&b), 2);
        let old = resolve_rule_versions(b.ledger.sqlite(), 1, &["rate.standard"], "2030-05-10")
            .expect("old");
        let new = resolve_rule_versions(b.ledger.sqlite(), 2, &["rate.standard"], "2030-05-10")
            .expect("new");
        assert_eq!((old.versions[0].version, new.versions[0].version), (1, 3));
        let current = ledger_policy(
            &b.ledger,
            b.book,
            "2030-02-01".parse::<Date>().expect("a date"),
        )
        .expect("policy");
        assert_eq!(current, {
            let mut tighter = LedgerPolicy::default_policy();
            tighter.back_posting_limit =
                aurion_l1_ledger::period::BackPostingLimit::RefusedAfterFollowingPeriodEnds;
            tighter
        });
    }

    #[test]
    fn a_relaxing_pack_is_refused_whole_and_writes_nothing() {
        let mut b = bench();
        let one = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        pin_pack_set(
            &mut b.ledger,
            b.book,
            &[one],
            &b.actor,
            at("2030-01-02T09:00:00Z"),
        )
        .expect("pinned");
        let before = (
            count(&b, "l3_pin_set"),
            count(&b, "l3_pack_version"),
            count(&b, "l3_rule_version"),
            policy_rows(&b),
            audit_rows(&b, "PACK_PINNED"),
        );
        let relaxing = loaded(TP_ID, "national", 2, RULES_2, POLICY_RELAXES);
        let error = pin_pack_set(
            &mut b.ledger,
            b.book,
            &[relaxing],
            &b.actor,
            at("2030-02-01T09:00:00Z"),
        )
        .expect_err("a relaxation");
        assert_eq!(error.code(), "RelaxationRefused");
        let after = (
            count(&b, "l3_pin_set"),
            count(&b, "l3_pack_version"),
            count(&b, "l3_rule_version"),
            policy_rows(&b),
            audit_rows(&b, "PACK_PINNED"),
        );
        assert_eq!(before, after);
    }

    #[test]
    fn a_pinned_national_cartridge_is_upgraded_and_never_replaced() {
        let mut b = bench();
        let when = at("2030-01-02T09:00:00Z");
        let first = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        pin_pack_set(&mut b.ledger, b.book, &[first], &b.actor, when).expect("pinned");
        let other = loaded("uk", "national", 1, RULES_1, POLICY_SAME);
        let error = pin_pack_set(&mut b.ledger, b.book, &[other], &b.actor, when).expect_err("refused");
        assert_eq!(error.code(), "NationalCartridgeFixed");
        assert_eq!(pinned_packs(&b.ledger).expect("reads"), [(TP_ID.to_owned(), 1)]);
        let upgrade = loaded(TP_ID, "national", 2, RULES_2, POLICY_SAME);
        pin_pack_set(&mut b.ledger, b.book, &[upgrade], &b.actor, when).expect("upgraded");
    }

    #[test]
    fn an_overlay_pins_only_with_the_national_cartridge_it_requires() {
        let mut b = bench();
        let national = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        let overlay = loaded(TP_OVERLAY_ID, "overlay", 1, RULES_1, POLICY_SAME);
        pin_pack_set(
            &mut b.ledger,
            b.book,
            &[national.clone(), overlay],
            &b.actor,
            at("2030-01-02T09:00:00Z"),
        )
        .expect("national and its overlay");

        // An overlay that requires another national cartridge is refused.
        let mut stranger = loaded(TP_OVERLAY_ID, "overlay", 2, RULES_1, POLICY_SAME);
        stranger.pack.requires = vec!["other".to_owned()];
        let error = pin_pack_set(
            &mut b.ledger,
            b.book,
            &[national, stranger],
            &b.actor,
            at("2030-02-01T09:00:00Z"),
        )
        .expect_err("not allowed");
        assert_eq!(error.code(), "OverlayNotAllowed");
        assert_eq!(count(&b, "l3_pin_set"), 1);
    }

    #[test]
    fn an_empty_set_a_set_without_one_national_and_a_cartridge_named_twice_are_not_verified() {
        let mut b = bench();
        let national = loaded(TP_ID, "national", 1, RULES_1, POLICY_SAME);
        let overlay = loaded(TP_OVERLAY_ID, "overlay", 1, RULES_1, POLICY_SAME);
        let at_ = at("2030-01-02T09:00:00Z");
        let empty = pin_pack_set(&mut b.ledger, b.book, &[], &b.actor, at_).expect_err("empty");
        assert_eq!(empty.code(), "PackNotVerified");
        let no_national = pin_pack_set(&mut b.ledger, b.book, &[overlay], &b.actor, at_)
            .expect_err("no national");
        assert_eq!(no_national.code(), "PackNotVerified");
        let twice = pin_pack_set(
            &mut b.ledger,
            b.book,
            &[national.clone(), national],
            &b.actor,
            at_,
        )
        .expect_err("twice");
        assert_eq!(twice.code(), "PackNotVerified");
        assert_eq!(count(&b, "l3_pin_set"), 0);
    }

    #[test]
    fn the_drift_report_is_empty_until_documents_carry_cartridge_components() {
        assert!(drift_report(1, 2).documents.is_empty());
    }
}
