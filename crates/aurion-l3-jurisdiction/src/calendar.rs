//! The statutory calendar of the vault's pinned cartridge, each period with the day
//! its return is due (S18).
//!
//! The periods come from the cartridge's `statutory_calendar`. The deadline rules it names
//! are resolved on the last day of each period from the vault's own copy of the pinned pack,
//! so a period that ends before a deadline rule's first version has no due day: it fails
//! closed (INV-C08). Nothing is stored here; the periods of L1 are defined when a document
//! needs them (S11).

use aurion_cartridge_api::{CartDueDate, CartPeriod, ConfigurationValues};
use rusqlite::Connection;

use crate::rate_tables::{RateError, RuleVersionRecord, resolve_rule_versions};
use crate::registry::compiled_cartridges;

/// One statutory period of an obligation with its due day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarPeriod {
    pub obligation: String,
    pub period: CartPeriod,
    /// `None`: the cartridge ships no deadline, or none is in force at the period's end.
    pub due: Option<CartDueDate>,
}

/// The statutory periods around `date` of every obligation of the cartridge of the pin set
/// `pin_set_id` that declares some (the national one, else an adapter beside it), in the
/// cartridge's order. `configuration` is given the national cartridge id and returns its
/// saved settings. Empty when the pin set holds no national pack, and for an obligation
/// whose calendar the cartridge cannot give for those settings.
///
/// # Errors
/// `Store` when the vault cannot be read, or the error `configuration` returns.
pub fn pinned_calendar(
    connection: &Connection,
    pin_set_id: i64,
    configuration: impl FnOnce(&str) -> Result<ConfigurationValues, RateError>,
    date: &str,
) -> Result<Vec<CalendarPeriod>, RateError> {
    // The national pack first: the settings are its own, and an adapter pinned beside one
    // that has no obligation declares the calendar (S29).
    let store = |error: rusqlite::Error| RateError::Store(format!("an l3_ table: {error}"));
    let mut statement = connection
        .prepare(
            "SELECT p.cartridge_id, v.module_version, v.kind FROM l3_pin_set_pack p \
             JOIN l3_pack_version v ON v.cartridge_id = p.cartridge_id AND v.pack_version = p.pack_version \
             WHERE p.pin_set_id = ?1 ORDER BY v.kind <> 'national', p.cartridge_id",
        )
        .map_err(store)?;
    let packs = statement
        .query_map([pin_set_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
        })
        .map_err(store)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store)?;
    let Some(national) = packs.iter().find(|pack| pack.2 == "national").map(|pack| pack.0.clone()) else {
        return Ok(Vec::new());
    };
    let compiled = compiled_cartridges();
    let declaring = packs.iter().filter(|pack| pack.2 != "overlay").find_map(|(id, version, _)| {
        let cartridge = *compiled.iter().find(|candidate| candidate.id() == id)?;
        (!cartridge.obligations().is_empty()).then_some((cartridge, *version))
    });
    // A pin set with no obligation has no calendar: its settings are not read.
    let Some((cartridge, module_version)) = declaring else {
        return Ok(Vec::new());
    };
    let module_version = u64::try_from(module_version).unwrap_or(0);
    let configuration = configuration(&national)?;
    let mut calendar = Vec::new();
    for obligation in cartridge.obligations() {
        let Ok(periods) = cartridge.statutory_calendar(module_version, &obligation, &configuration, date)
        else {
            continue;
        };
        let needs = cartridge.deadline_needs(module_version, &obligation);
        for period in periods {
            let mut rules = Vec::new();
            for rule_id in &needs {
                match resolve_rule_versions(connection, pin_set_id, &[rule_id.as_str()], &period.end) {
                    Ok(set) => rules.extend(set.versions.into_iter().map(RuleVersionRecord::resolved)),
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
