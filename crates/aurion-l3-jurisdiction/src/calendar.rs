//! The statutory calendar of the vault's pinned national cartridge, each period with the day
//! its return is due (S18).
//!
//! The periods come from the cartridge's `statutory_calendar`. The deadline rules it names
//! are resolved on the last day of each period from the vault's own copy of the pinned pack,
//! so a period that ends before a deadline rule's first version has no due day: it fails
//! closed (INV-C08). Nothing is stored here; the periods of L1 are defined when a document
//! needs them (S11).

use aurion_cartridge_api::{CartDueDate, CartPeriod, ConfigurationValues, ResolvedRule};
use rusqlite::{Connection, OptionalExtension};

use crate::rate_tables::{RateError, resolve_rule_versions};
use crate::registry::compiled_cartridges;
use crate::tax_module::version_id;

/// One statutory period of an obligation with its due day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarPeriod {
    pub obligation: String,
    pub period: CartPeriod,
    /// `None`: the cartridge ships no deadline, or none is in force at the period's end.
    pub due: Option<CartDueDate>,
}

/// The statutory periods around `date` of every obligation of the national cartridge that
/// the pin set `pin_set_id` holds, in the cartridge's order. `configuration` is given the
/// cartridge id and returns its saved settings. Empty when the pin set holds no national
/// pack of a compiled cartridge, and for an obligation whose calendar the cartridge cannot
/// give for those settings.
///
/// # Errors
/// `Store` when the vault cannot be read, or the error `configuration` returns.
pub fn pinned_calendar(
    connection: &Connection,
    pin_set_id: i64,
    configuration: impl FnOnce(&str) -> Result<ConfigurationValues, RateError>,
    date: &str,
) -> Result<Vec<CalendarPeriod>, RateError> {
    let pinned: Option<(String, i64)> = connection
        .query_row(
            "SELECT p.cartridge_id, v.module_version FROM l3_pin_set_pack p \
             JOIN l3_pack_version v ON v.cartridge_id = p.cartridge_id AND v.pack_version = p.pack_version \
             WHERE p.pin_set_id = ?1 AND v.kind = 'national'",
            [pin_set_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|error| RateError::Store(format!("an l3_ table: {error}")))?;
    let Some((cartridge_id, module_version)) = pinned else {
        return Ok(Vec::new());
    };
    let Some(cartridge) = compiled_cartridges()
        .into_iter()
        .find(|candidate| candidate.id() == cartridge_id)
    else {
        return Ok(Vec::new());
    };
    let module_version = u64::try_from(module_version).unwrap_or(0);
    let obligations = cartridge.obligations();
    // A cartridge with no obligation has no calendar: its settings are not read.
    if obligations.is_empty() {
        return Ok(Vec::new());
    }
    let configuration = configuration(&cartridge_id)?;
    let mut calendar = Vec::new();
    for obligation in obligations {
        let Ok(periods) = cartridge.statutory_calendar(module_version, &obligation, &configuration, date)
        else {
            continue;
        };
        let needs = cartridge.deadline_needs(module_version, &obligation);
        for period in periods {
            let mut rules = Vec::new();
            for rule_id in &needs {
                match resolve_rule_versions(connection, pin_set_id, &[rule_id.as_str()], &period.end) {
                    Ok(set) => rules.extend(set.versions.into_iter().map(|record| ResolvedRule {
                        version_id: version_id(
                            &record.cartridge_id,
                            record.pack_version,
                            &record.rule_id,
                            record.version,
                        ),
                        rule_id: record.rule_id,
                        payload: record.payload.to_string(),
                    })),
                    Err(RateError::NoRuleInForce { .. }) => {}
                    Err(error) => return Err(error),
                }
            }
            let due = cartridge.due_date(module_version, &obligation, &configuration, &period, &rules);
            calendar.push(CalendarPeriod {
                obligation: obligation.0.clone(),
                period,
                due,
            });
        }
    }
    Ok(calendar)
}
