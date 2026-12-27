//! `l3.cartridge_api.check_party_identifier` through the host (S24, 06 section 7.1): the
//! pinned cartridge that checks tax identifiers is given the facts of a contact and the pack
//! data it names, resolved on `date` from the vault's own copy of the pinned packs. Nothing
//! is stored here and nothing leaves the computer: the check is of the form only.

use aurion_cartridge_api::{PartyIdentifierCheck, PartyIdentifierFacts};
use rusqlite::Connection;

use crate::rate_tables::{RateError, RuleVersionRecord, resolve_rule_versions};
use crate::registry::compiled_cartridges;

/// The answer of the pinned cartridge that checks tax identifiers, the first by id; `None`
/// when the pin set `pin_set_id` holds none. Pack data the cartridge needs that has no
/// version in force on `date` refuses the identifier: the check fails closed (INV-C08).
///
/// # Errors
/// `Store` when the vault cannot be read.
pub fn check_pinned_identifier(
    connection: &Connection,
    pin_set_id: i64,
    facts: &PartyIdentifierFacts,
    date: &str,
) -> Result<Option<PartyIdentifierCheck>, RateError> {
    let store = |error: rusqlite::Error| RateError::Store(format!("an l3_ table: {error}"));
    let mut statement = connection
        .prepare(
            "SELECT p.cartridge_id, v.module_version FROM l3_pin_set_pack p \
             JOIN l3_pack_version v ON v.cartridge_id = p.cartridge_id AND v.pack_version = p.pack_version \
             WHERE p.pin_set_id = ?1 ORDER BY p.cartridge_id",
        )
        .map_err(store)?;
    let pinned: Vec<(String, i64)> = statement
        .query_map([pin_set_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(store)?
        .collect::<Result<_, _>>()
        .map_err(store)?;
    let compiled = compiled_cartridges();
    for (cartridge_id, module_version) in pinned {
        let Some(cartridge) = compiled.iter().find(|candidate| candidate.id() == cartridge_id) else {
            continue;
        };
        let module_version = u64::try_from(module_version).unwrap_or(0);
        let needs = cartridge.identifier_needs(module_version);
        if needs.is_empty() {
            continue;
        }
        let ids: Vec<&str> = needs.iter().map(String::as_str).collect();
        let rules: Vec<_> = match resolve_rule_versions(connection, pin_set_id, &ids, date) {
            Ok(set) => set.versions.into_iter().map(RuleVersionRecord::resolved).collect(),
            Err(RateError::NoRuleInForce { rule_id, date }) => {
                return Ok(Some(PartyIdentifierCheck::Refused(format!(
                    "no version of {rule_id} is in force on {date}"
                ))));
            }
            Err(error) => return Err(error),
        };
        return Ok(Some(cartridge.check_party_identifier(module_version, facts, &rules)));
    }
    Ok(None)
}
