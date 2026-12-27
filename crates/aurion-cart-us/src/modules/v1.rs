//! `us` module version 1 (S28): the sales-tax registrations as they are written, which decide
//! where the adapter of a state charges tax. The module computes no tax and declares no
//! obligation.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};

/// The module version this file is.
pub const MODULE_VERSION: u64 = 1;

/// How often a registration files its return.
pub const FREQUENCIES: [&str; 3] = ["monthly", "quarterly", "yearly"];

/// How a registration finds its local tax: by the place of each sale, or at the single
/// local rate a remote seller may elect.
pub const LOCAL_RATES: [&str; 2] = ["by_place", "single_local"];

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

/// One sales-tax registration (06, "United States", Books, "Registrations"). Tax is due only
/// where a registration covers the reference date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    /// The state's postal code.
    pub state: String,
    pub valid_from: String,
    /// `None` while the registration is open.
    pub valid_to: Option<String>,
    /// One of `FREQUENCIES`.
    pub frequency: String,
    /// Whether the single local rate is elected.
    pub single_local_rate: bool,
    /// Each outlet with the codes of the local authorities it lies in.
    pub outlets: Vec<(String, Vec<String>)>,
}

fn all_of(text: &str, allowed: fn(u8) -> bool) -> bool {
    !text.is_empty() && text.bytes().all(allowed)
}

fn outlet(text: &str) -> Result<(String, Vec<String>), String> {
    let (id, codes) = text
        .split_once('=')
        .ok_or_else(|| format!("the outlet {text:?} is not written id=code+code"))?;
    if !all_of(id, |byte| byte.is_ascii_alphanumeric()) {
        return Err(format!("the outlet id {id:?} is not letters and digits"));
    }
    // An outlet under no local authority is written with nothing after the sign.
    let codes: Vec<String> = if codes.is_empty() { Vec::new() } else { codes.split('+').map(str::to_owned).collect() };
    if codes.len() != codes.iter().collect::<std::collections::BTreeSet<_>>().len()
        || codes.iter().any(|code| !all_of(code, |byte| byte.is_ascii_digit()))
    {
        return Err(format!("the authority codes of outlet {id} are not digits, each given once"));
    }
    Ok((id.to_owned(), codes))
}

fn registration(row: &str) -> Result<Registration, String> {
    let fields: Vec<&str> = row.split(' ').collect();
    let [state, from, to, frequency, local, outlets @ ..] = fields.as_slice() else {
        return Err(format!(
            "the registration {row:?} is not written: state first-day last-day-or-open frequency by_place-or-single_local outlets"
        ));
    };
    if state.len() != 2 || !all_of(state, |byte| byte.is_ascii_uppercase()) {
        return Err(format!("the state {state:?} is not two capital letters"));
    }
    if !is_date(from) || !(*to == "open" || is_date(to) && from <= to) {
        return Err(format!("the days {from} to {to} of {state} are not a first day and a later day or open"));
    }
    if !FREQUENCIES.contains(frequency) {
        return Err(format!("the frequency {frequency:?} of {state} is not monthly, quarterly or yearly"));
    }
    if !LOCAL_RATES.contains(local) {
        return Err(format!("the local rate {local:?} of {state} is not by_place or single_local"));
    }
    let outlets = outlets.iter().map(|text| outlet(text)).collect::<Result<Vec<_>, _>>()?;
    if outlets.len() != outlets.iter().map(|(id, _)| id).collect::<std::collections::BTreeSet<_>>().len() {
        return Err(format!("an outlet of {state} is listed twice"));
    }
    Ok(Registration {
        state: (*state).to_owned(),
        valid_from: (*from).to_owned(),
        valid_to: (*to != "open").then(|| (*to).to_owned()),
        frequency: (*frequency).to_owned(),
        single_local_rate: *local == "single_local",
        outlets,
    })
}

/// The registrations `text` holds: rows parted by `;`, each written
/// `TX 2026-10-01 open quarterly by_place 00001=2221012+4221005 00002=2057217`: the state,
/// the first day, the last day or `open`, the frequency, `by_place` or `single_local`, then
/// each outlet with the codes of the local authorities it lies in. An empty text holds
/// none. Whether a code is an authority of the state's pinned pack is settled when its rate
/// is looked up: this crate knows no state's data.
///
/// # Errors
/// A row that is not written so, or two rows of one state that cover the same day.
pub fn registrations(text: &str) -> Result<Vec<Registration>, String> {
    let rows: Vec<Registration> = text
        .split(';')
        .map(str::trim)
        .filter(|row| !row.is_empty())
        .map(registration)
        .collect::<Result<_, _>>()?;
    for (index, row) in rows.iter().enumerate() {
        let ends_before = |one: &Registration, other: &Registration| {
            one.valid_to.as_ref().is_some_and(|last| *last < other.valid_from)
        };
        if let Some(other) = rows[..index]
            .iter()
            .find(|other| other.state == row.state && !ends_before(row, other) && !ends_before(other, row))
        {
            return Err(format!(
                "two registrations of {} cover the same day: from {} and from {}",
                row.state, other.valid_from, row.valid_from
            ));
        }
    }
    Ok(rows)
}
