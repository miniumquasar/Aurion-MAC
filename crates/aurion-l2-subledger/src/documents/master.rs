//! Contacts and manual tax codes: versioned master data (INV-L16).
//!
//! A save inserts a version row in the caller's L2 unit and appends one
//! `MASTER_DATA_CHANGED` audit row that binds the digests of the version
//! before and the version after, in the same transaction. Version rows are
//! insert-only at storage level.

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor, MasterDataReceipt};
use aurion_l1_ledger::chart::{self, AccountFlag, AccountId, ChartFilter};
use aurion_l1_ledger::posting::{LayerTag, with_unit};
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use aurion_money::Decimal;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::tax::RoundingLevel;
use super::types::{
    ContactInput, ContactState, ContactView, IdentifierState, PartyKind, RoundingModeName,
    TaxCodeInput, TaxCodeState, TaxCodeView, level_as_str, level_from_stored,
};
use crate::DocumentError;
use crate::ids::{ContactId, TaxCodeId};

/// SHA-256 of the canonical JSON of `value`: `serde_json` keeps its keys sorted
/// and writes no whitespace.
pub(crate) fn digest_of(value: &Value) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn account_raw(account: AccountId) -> Result<i64, LedgerError> {
    account
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

fn account_from(raw: i64) -> Result<AccountId, LedgerError> {
    raw.to_string().parse()
}

fn corrupt(what: &str) -> LedgerError {
    LedgerError::StorageFailed(format!("an l2_ table holds an unreadable {what}"))
}

/// The neutral party facts of one contact version (S10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Party {
    country: Option<String>,
    tax_identifier: Option<String>,
    state: IdentifierState,
    kind: PartyKind,
}

impl Party {
    fn of(input: &ContactInput) -> Party {
        Party {
            country: input.country.clone().filter(|text| !text.trim().is_empty()),
            tax_identifier: input
                .tax_identifier
                .clone()
                .filter(|text| !text.trim().is_empty()),
            state: input.tax_identifier_state.clone(),
            kind: input.party_kind,
        }
    }
}

/// The record a contact version is digested from. The party facts appear only
/// when a fact is not the default, so the digest of a contact with none is the
/// digest it always had.
fn contact_record(
    contact_id: i64,
    version: i64,
    name: &str,
    state: ContactState,
    party: &Party,
) -> Value {
    let mut record = json!({"contact_id": contact_id.to_string(), "version": version, "name": name, "state": state.as_str()});
    if *party != Party::default() {
        record["party"] = json!({
            "country": party.country,
            "tax_identifier": party.tax_identifier,
            "tax_identifier_state": party.state.to_stored(),
            "party_kind": party.kind.as_str(),
        });
    }
    record
}

/// `l2.documents.save_contact`: a new version row and `MASTER_DATA_CHANGED`.
///
/// Errors: `ShapeInvalid` for an empty name; `NotFound` for a contact that
/// does not exist. Nothing is saved on an error.
pub fn save_contact(
    ledger: &mut LedgerConnection,
    input: &ContactInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, DocumentError> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let book_id: i64 = chart::book(ledger)?
        .book_id
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    let receipt = with_unit(ledger, actor, LayerTag::L2, |unit| {
        let (contact_id, version, before) = match input.contact_id {
            Some(id) => {
                #[allow(clippy::type_complexity)]
                let latest: Option<(i64, String, String, Option<String>, Option<String>, String, String)> = unit
                    .sql()
                    .query_row(
                        "SELECT version, name, state, country, tax_identifier, tax_identifier_state, \
                         party_kind FROM l2_contact_version WHERE contact_id = ?1 \
                         ORDER BY version DESC LIMIT 1",
                        [id.raw()],
                        |row| {
                            Ok((
                                row.get(0)?,
                                row.get(1)?,
                                row.get(2)?,
                                row.get(3)?,
                                row.get(4)?,
                                row.get(5)?,
                                row.get(6)?,
                            ))
                        },
                    )
                    .optional()?;
                let (version, old_name, old_state, country, identifier, identifier_state, kind) =
                    latest.ok_or(LedgerError::NotFound)?;
                let state = ContactState::from_stored(&old_state)
                    .ok_or_else(|| corrupt("contact state"))?;
                let old_party = Party {
                    country,
                    tax_identifier: identifier,
                    state: IdentifierState::from_stored(&identifier_state)
                        .ok_or_else(|| corrupt("identifier state"))?,
                    kind: PartyKind::from_stored(&kind).ok_or_else(|| corrupt("party kind"))?,
                };
                (
                    id.raw(),
                    version + 1,
                    Some(digest_of(&contact_record(
                        id.raw(),
                        version,
                        &old_name,
                        state,
                        &old_party,
                    ))),
                )
            }
            None => {
                unit.sql()
                    .execute("INSERT INTO l2_contact (book_id) VALUES (?1)", [book_id])?;
                (unit.sql().last_insert_rowid(), 1, None)
            }
        };
        let party = Party::of(input);
        unit.sql().execute(
            "INSERT INTO l2_contact_version (contact_id, version, name, state, country, \
             tax_identifier, tax_identifier_state, party_kind) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                contact_id,
                version,
                name,
                input.state.as_str(),
                party.country,
                party.tax_identifier,
                party.state.to_stored(),
                party.kind.as_str()
            ],
        )?;
        let after = digest_of(&contact_record(
            contact_id, version, &name, input.state, &party,
        ));
        let payload = match &before {
            Some(before) => json!({"before": before, "after": after}),
            None => json!({"after": after}),
        };
        let object_ref = format!("contact:{contact_id}");
        let appended = unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, LedgerError>(MasterDataReceipt {
            object_ref,
            version,
            before_digest: before,
            after_digest: after,
            audit_seq: appended.seq,
        })
    })?;
    Ok(receipt)
}

/// `l2.documents.list_contacts`: the current version of each contact, in id
/// order.
pub fn list_contacts(ledger: &LedgerConnection) -> Result<Vec<ContactView>, DocumentError> {
    let mut statement = ledger.sqlite().prepare(
        "SELECT v.contact_id, v.version, v.name, v.state, v.country, v.tax_identifier, \
         v.tax_identifier_state, v.party_kind FROM l2_contact_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l2_contact_version WHERE contact_id = v.contact_id) \
         ORDER BY v.contact_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
        ))
    })?;
    let mut views = Vec::new();
    for row in rows {
        let (id, version, name, state, country, identifier, identifier_state, kind) = row?;
        views.push(ContactView {
            contact_id: ContactId::from_row(id),
            version,
            name,
            state: ContactState::from_stored(&state).ok_or_else(|| corrupt("contact state"))?,
            country,
            tax_identifier: identifier,
            tax_identifier_state: IdentifierState::from_stored(&identifier_state)
                .ok_or_else(|| corrupt("identifier state"))?,
            party_kind: PartyKind::from_stored(&kind).ok_or_else(|| corrupt("party kind"))?,
        });
    }
    Ok(views)
}

#[allow(clippy::too_many_arguments)]
fn tax_code_record(
    id: i64,
    version: i64,
    input_name: &str,
    rate: &str,
    output: i64,
    input: i64,
    recoverable: &str,
    mode: RoundingModeName,
    level: RoundingLevel,
    state: TaxCodeState,
    cartridge_code: Option<&str>,
) -> Value {
    let mut record = json!({
        "tax_code_id": id.to_string(), "version": version, "name": input_name, "rate": rate,
        "output_account": output.to_string(), "input_account": input.to_string(),
        "recoverable_percent": recoverable, "rounding_mode": mode.as_str(),
        "rounding_level": level_as_str(level), "state": state.as_str(),
    });
    if let Some(code) = cartridge_code {
        record["cartridge_code"] = json!(code);
    }
    record
}

/// A decimal in the stated range, as the text the person typed.
fn decimal_in(text: &str, low: &str, high: &str) -> Result<String, LedgerError> {
    let trimmed = text.trim();
    let value: Decimal = trimmed.parse().map_err(|_| LedgerError::ShapeInvalid)?;
    let (low, high): (Decimal, Decimal) = (
        low.parse().map_err(|_| LedgerError::ShapeInvalid)?,
        high.parse().map_err(|_| LedgerError::ShapeInvalid)?,
    );
    if value < low || value > high {
        return Err(LedgerError::ShapeInvalid);
    }
    Ok(trimmed.to_owned())
}

/// The columns of a stored tax code version after its id: version, name, rate, output account,
/// input account, recoverable percent, rounding mode, rounding level, state.
type StoredTaxCode = (
    i64,
    String,
    String,
    i64,
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
);

/// `l2.documents.save_tax_code`: a new version row and `MASTER_DATA_CHANGED`.
///
/// Errors: `ShapeInvalid` for an empty name, a rate below zero or a
/// recoverable percent outside 0 to 100; `AccountNotTaxControl` when the
/// output or input account does not carry the Tax control flag; `CodeTaken`
/// when another code has the name; `NotFound` for an unknown code or account.
/// There is no default rounding mode: the input has one. Nothing is saved on
/// an error.
pub fn save_tax_code(
    ledger: &mut LedgerConnection,
    input: &TaxCodeInput,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<MasterDataReceipt, DocumentError> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let rate = decimal_in(&input.rate, "0", "1000")?;
    let recoverable = decimal_in(&input.recoverable_percent, "0", "100")?;
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?;
    for account in [input.output_account, input.input_account] {
        let found = accounts
            .iter()
            .find(|a| a.account_id == account)
            .ok_or(LedgerError::NotFound)?;
        if !found.flags.contains(&AccountFlag::ControlTax) {
            return Err(DocumentError::AccountNotTaxControl);
        }
    }
    let (output, input_account) = (
        account_raw(input.output_account)?,
        account_raw(input.input_account)?,
    );
    let book_id: i64 = chart::book(ledger)?
        .book_id
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)?;
    let receipt = with_unit(ledger, actor, LayerTag::L2, |unit| {
        let taken: Option<i64> = unit
            .sql()
            .query_row(
                "SELECT v.tax_code_id FROM l2_tax_code_version AS v WHERE v.name = ?1 AND v.version = \
                 (SELECT MAX(version) FROM l2_tax_code_version WHERE tax_code_id = v.tax_code_id) \
                 AND (?2 IS NULL OR v.tax_code_id <> ?2)",
                params![name, input.tax_code_id.map(TaxCodeId::raw)],
                |row| row.get(0),
            )
            .optional()?;
        if taken.is_some() {
            return Err(LedgerError::CodeTaken);
        }
        let (tax_code_id, version, before) = match input.tax_code_id {
            Some(id) => {
                let latest: Option<StoredTaxCode> = unit
                    .sql()
                    .query_row(
                        "SELECT version, name, rate, output_account_id, input_account_id, recoverable_percent, \
                         rounding_mode, rounding_level, state, cartridge_code FROM l2_tax_code_version \
                         WHERE tax_code_id = ?1 ORDER BY version DESC LIMIT 1",
                        [id.raw()],
                        |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?))
                        },
                    )
                    .optional()?;
                let (
                    version,
                    old_name,
                    old_rate,
                    old_out,
                    old_in,
                    old_rec,
                    old_mode,
                    old_level,
                    old_state,
                    old_cartridge,
                ) = latest.ok_or(LedgerError::NotFound)?;
                let record = tax_code_record(
                    id.raw(),
                    version,
                    &old_name,
                    &old_rate,
                    old_out,
                    old_in,
                    &old_rec,
                    RoundingModeName::from_stored(&old_mode)
                        .ok_or_else(|| corrupt("rounding mode"))?,
                    level_from_stored(&old_level).ok_or_else(|| corrupt("rounding level"))?,
                    TaxCodeState::from_stored(&old_state)
                        .ok_or_else(|| corrupt("tax code state"))?,
                    old_cartridge.as_deref(),
                );
                (id.raw(), version + 1, Some(digest_of(&record)))
            }
            None => {
                unit.sql()
                    .execute("INSERT INTO l2_tax_code (book_id) VALUES (?1)", [book_id])?;
                (unit.sql().last_insert_rowid(), 1, None)
            }
        };
        unit.sql().execute(
            "INSERT INTO l2_tax_code_version (tax_code_id, version, name, rate, output_account_id, \
             input_account_id, recoverable_percent, rounding_mode, rounding_level, state, \
             cartridge_code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                tax_code_id,
                version,
                name,
                rate,
                output,
                input_account,
                recoverable,
                input.rounding_mode.as_str(),
                level_as_str(input.rounding_level),
                input.state.as_str(),
                input.cartridge_code,
            ],
        )?;
        let after = digest_of(&tax_code_record(
            tax_code_id,
            version,
            &name,
            &rate,
            output,
            input_account,
            &recoverable,
            input.rounding_mode,
            input.rounding_level,
            input.state,
            input.cartridge_code.as_deref(),
        ));
        let payload = match &before {
            Some(before) => json!({"before": before, "after": after}),
            None => json!({"after": after}),
        };
        let object_ref = format!("tax_code:{tax_code_id}");
        let appended = unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: object_ref.clone(),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, LedgerError>(MasterDataReceipt {
            object_ref,
            version,
            before_digest: before,
            after_digest: after,
            audit_seq: appended.seq,
        })
    })?;
    Ok(receipt)
}

/// `l2.documents.list_tax_codes`: the current version of each tax code, in id
/// order.
pub fn list_tax_codes(ledger: &LedgerConnection) -> Result<Vec<TaxCodeView>, DocumentError> {
    let mut statement = ledger.sqlite().prepare(
        "SELECT v.tax_code_id, v.version, v.name, v.rate, v.output_account_id, v.input_account_id, \
         v.recoverable_percent, v.rounding_mode, v.rounding_level, v.state, v.cartridge_code \
         FROM l2_tax_code_version AS v \
         WHERE v.version = (SELECT MAX(version) FROM l2_tax_code_version WHERE tax_code_id = v.tax_code_id) \
         ORDER BY v.tax_code_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, Option<String>>(10)?,
        ))
    })?;
    let mut views = Vec::new();
    for row in rows {
        let (id, version, name, rate, output, input, recoverable, mode, level, state, cartridge) =
            row?;
        views.push(TaxCodeView {
            tax_code_id: TaxCodeId::from_row(id),
            version,
            name,
            rate,
            output_account: account_from(output)?,
            input_account: account_from(input)?,
            recoverable_percent: recoverable,
            rounding_mode: RoundingModeName::from_stored(&mode)
                .ok_or_else(|| corrupt("rounding mode"))?,
            rounding_level: level_from_stored(&level).ok_or_else(|| corrupt("rounding level"))?,
            state: TaxCodeState::from_stored(&state).ok_or_else(|| corrupt("tax code state"))?,
            cartridge_code: cartridge,
        });
    }
    Ok(views)
}

#[cfg(test)]
mod tests {
    use aurion_l1_ledger::audit::{AuditFilter, list_events};

    use super::*;
    use crate::documents::tax::RoundingLevel;
    use crate::testing::{Bench, bench};

    fn contact(name: &str, state: ContactState) -> ContactInput {
        ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: name.to_owned(),
            state,
        }
    }

    fn tax_code(b: &Bench, name: &str, rate: &str) -> TaxCodeInput {
        TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: b.account("2200"),
            input_account: b.account("2200"),
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        }
    }

    #[test]
    fn saving_a_contact_inserts_a_version_and_one_master_data_audit_row() {
        let mut b = bench();
        let at = b.tick();
        let first = save_contact(
            &mut b.ledger,
            &contact("C1", ContactState::Active),
            &b.actor,
            at,
        )
        .expect("saves");
        assert_eq!(
            (
                first.object_ref.as_str(),
                first.version,
                first.before_digest.is_none()
            ),
            ("contact:1", 1, true)
        );
        let id = list_contacts(&b.ledger).expect("lists")[0].contact_id;
        let at = b.tick();
        let renamed = save_contact(
            &mut b.ledger,
            &ContactInput {
                country: None,
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: Some(id),
                name: "C1 Ltd".to_owned(),
                state: ContactState::Active,
            },
            &b.actor,
            at,
        )
        .expect("saves");
        assert_eq!(
            (renamed.version, renamed.before_digest.as_ref()),
            (2, Some(&first.after_digest))
        );
        let views = list_contacts(&b.ledger).expect("lists");
        assert_eq!(views.len(), 1);
        assert_eq!((views[0].name.as_str(), views[0].version), ("C1 Ltd", 2));
        // One audit row per save, no prior version row changed.
        let events = list_events(&b.ledger, &AuditFilter::default()).expect("lists");
        let rows: Vec<&str> = events
            .iter()
            .filter(|e| e.object_ref.starts_with("contact:"))
            .map(|e| e.action.as_str())
            .collect();
        assert_eq!(rows, ["MASTER_DATA_CHANGED", "MASTER_DATA_CHANGED"]);
        assert_eq!(b.count("l2_contact_version"), 2);
    }

    #[test]
    fn a_contact_is_archived_never_deleted_and_version_rows_are_insert_only() {
        let mut b = bench();
        let at = b.tick();
        save_contact(
            &mut b.ledger,
            &contact("C1", ContactState::Active),
            &b.actor,
            at,
        )
        .expect("saves");
        let id = list_contacts(&b.ledger).expect("lists")[0].contact_id;
        let at = b.tick();
        save_contact(
            &mut b.ledger,
            &ContactInput {
                country: None,
                tax_identifier: None,
                tax_identifier_state: Default::default(),
                party_kind: Default::default(),
                contact_id: Some(id),
                name: "C1".to_owned(),
                state: ContactState::Archived,
            },
            &b.actor,
            at,
        )
        .expect("archives");
        assert_eq!(
            list_contacts(&b.ledger).expect("lists")[0].state,
            ContactState::Archived
        );
        let sql = b.ledger.sqlite();
        for statement in [
            "UPDATE l2_contact_version SET name = 'x'",
            "DELETE FROM l2_contact_version",
            "DELETE FROM l2_contact",
            "UPDATE l2_contact SET book_id = 9",
        ] {
            assert!(sql.execute(statement, []).is_err(), "{statement}");
        }
    }

    #[test]
    fn an_empty_name_or_an_unknown_contact_is_refused_and_writes_nothing() {
        let mut b = bench();
        let before = b.count("l1_audit_event");
        let at = b.tick();
        let empty = save_contact(
            &mut b.ledger,
            &contact("  ", ContactState::Active),
            &b.actor,
            at,
        );
        assert_eq!(empty.expect_err("refused").code(), "ShapeInvalid");
        let missing = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: Some(ContactId::from_row(9)),
            name: "x".to_owned(),
            state: ContactState::Active,
        };
        assert_eq!(
            save_contact(&mut b.ledger, &missing, &b.actor, at)
                .expect_err("refused")
                .code(),
            "NotFound"
        );
        assert_eq!(
            (
                b.count("l2_contact"),
                b.count("l2_contact_version"),
                b.count("l1_audit_event")
            ),
            (0, 0, before)
        );
    }

    #[test]
    fn a_tax_code_needs_tax_control_accounts_and_a_free_name_and_has_versions() {
        let mut b = bench();
        let at = b.tick();
        let t20 = tax_code(&b, "T20", "0.20");
        let receipt = save_tax_code(&mut b.ledger, &t20, &b.actor, at).expect("saves");
        assert_eq!(
            (receipt.object_ref.as_str(), receipt.version),
            ("tax_code:1", 1)
        );
        // The output account must carry the Tax control flag.
        let mut bad = tax_code(&b, "T5", "0.05");
        bad.output_account = b.account("4000");
        assert_eq!(
            save_tax_code(&mut b.ledger, &bad, &b.actor, at)
                .expect_err("refused")
                .code(),
            "AccountNotTaxControl"
        );
        let mut bad_input = tax_code(&b, "T5", "0.05");
        bad_input.input_account = b.account("1100");
        assert_eq!(
            save_tax_code(&mut b.ledger, &bad_input, &b.actor, at)
                .expect_err("refused")
                .code(),
            "AccountNotTaxControl"
        );
        // A name already taken by another code.
        let same_name = tax_code(&b, "T20", "0.05");
        assert_eq!(
            save_tax_code(&mut b.ledger, &same_name, &b.actor, at)
                .expect_err("refused")
                .code(),
            "CodeTaken"
        );
        assert_eq!(b.count("l2_tax_code_version"), 1);
        // Retire T20: a second version; the first row is unchanged.
        let id = list_tax_codes(&b.ledger).expect("lists")[0].tax_code_id;
        let mut retired = tax_code(&b, "T20", "0.20");
        retired.tax_code_id = Some(id);
        retired.state = TaxCodeState::Retired;
        let at = b.tick();
        let second = save_tax_code(&mut b.ledger, &retired, &b.actor, at).expect("retires");
        assert_eq!(
            (second.version, second.before_digest.as_ref()),
            (2, Some(&receipt.after_digest))
        );
        let views = list_tax_codes(&b.ledger).expect("lists");
        assert_eq!((views.len(), views[0].state), (1, TaxCodeState::Retired));
        assert!(
            b.ledger
                .sqlite()
                .execute("DELETE FROM l2_tax_code_version", [])
                .is_err()
        );
    }

    #[test]
    fn a_rate_or_a_recoverable_percent_outside_its_range_is_refused() {
        let mut b = bench();
        let at = b.tick();
        for rate in ["-0.20", "abc", ""] {
            let code = tax_code(&b, "X", rate);
            let refused = save_tax_code(&mut b.ledger, &code, &b.actor, at);
            assert_eq!(
                refused.expect_err("refused").code(),
                "ShapeInvalid",
                "{rate:?}"
            );
        }
        for recoverable in ["101", "-1", "most"] {
            let mut code = tax_code(&b, "X", "0.20");
            code.recoverable_percent = recoverable.to_owned();
            assert_eq!(
                save_tax_code(&mut b.ledger, &code, &b.actor, at)
                    .expect_err("refused")
                    .code(),
                "ShapeInvalid",
                "{recoverable:?}"
            );
        }
        assert_eq!(b.count("l2_tax_code"), 0);
    }

    #[test]
    fn the_wire_form_of_a_tax_code_has_no_default_rounding_mode() {
        let missing = r#"{"name":"T20","rate":"0.20","output_account":"5","input_account":"5","recoverable_percent":"100","rounding_level":"line","state":"active"}"#;
        assert!(
            serde_json::from_str::<TaxCodeInput>(missing).is_err(),
            "a code without a mode is not a tax code"
        );
    }
}
