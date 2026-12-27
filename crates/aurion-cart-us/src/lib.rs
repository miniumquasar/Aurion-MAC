//! The United States cartridge (S27): identity, module version, the Owner's flags and the
//! sales-tax registrations with their check, and the data of the `us` pack.
//!
//! `us` holds the federal books. It declares no tax obligation and decides no tax (06,
//! "United States", Composition): sales tax is a state's, and comes from the adapter of a
//! state the entity is registered in. The crate does no input or output (INV-C09) and does
//! not depend on the adapter's crate.
#![forbid(unsafe_code)]

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    Cartridge, CartridgeKind, ConfigIssue, ConfigKey, ConfigKind, ConfigurationSchema,
    ConfigurationValues, check_against_schema,
};

/// The cartridge id, equal to the manifest `cartridge_id` of its pack.
pub const ID: &str = "us";

/// The one module version.
pub const MODULE_VERSION: u64 = 1;

/// `covers_from` of the pack (06, "United States", Backdating): a pack floor.
pub const COVERS_FROM: &str = "2024-01-01";

/// The dated rules (`rules` content class): the information-return thresholds, keyed to the
/// payment date, and one return deadline. Data only in v1.
pub const RULES: &str = include_str!("../data/rules.json");

/// The tax control accounts of a US vault (`chart_template`), written for this product: no
/// statutory US chart exists. Each account carries an empty `us.taxline` tag (US-U02).
pub const CHART: &str = include_str!("../data/chart.json");

/// The account-role map (`account_roles`). It has no input tax key: tax paid on a purchase
/// is cost.
pub const ROLES: &str = include_str!("../data/roles.json");

/// The ledger policy (`ledger_policy`): the default one (06 section 7.5), which a vault
/// takes from its pack so that its Owner cannot relax it (INV-L15).
pub const POLICY: &str = include_str!("../data/policy.json");

/// The tracking categories of a place (`tracking_categories`): the destination of a sale
/// and the outlet it is made at. Their values are the vault's own.
pub const TRACKING: &str = include_str!("../data/tracking.json");

/// Changes this pack tells the reader about (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/watch.json");

/// The setting that holds the sales-tax registrations.
pub const REGISTRATIONS: &str = "us.sales.registrations";

/// The flags held to a list of values, each with its values. None has a default: each is a
/// fact of the entity that only its Owner can state.
pub const FLAGS: [(&str, &[&str]); 3] = [
    ("us.entity_type", &["sole_proprietor", "partnership", "s_corporation", "c_corporation"]),
    ("us.book_framework", &["gaap", "tax_basis", "cash_basis"]),
    ("us.tax_method", &["cash", "accrual", "hybrid"]),
];

/// How often a registration files its return.
pub const FREQUENCIES: [&str; 3] = ["monthly", "quarterly", "yearly"];

/// How a registration finds its local tax: by the place of each sale, or at the single
/// local rate a remote seller may elect.
pub const LOCAL_RATES: [&str; 2] = ["by_place", "single_local"];

/// The United States cartridge.
pub struct UsCartridge;

/// The one instance the app compiles in.
pub static US: UsCartridge = UsCartridge;

/// The configuration keys of the outline (06, "United States", Books, "Flags" and
/// "Registrations"). Every key is text that `check_configuration` holds to its form.
#[must_use]
pub fn configuration_schema() -> ConfigurationSchema {
    let key = |name: &str| ConfigKey {
        key: name.to_owned(),
        kind: ConfigKind::Text,
        default: String::new(),
    };
    ConfigurationSchema {
        keys: vec![
            key("us.entity_type"),
            key("us.tax_year_end"),
            key("us.book_framework"),
            key("us.tax_method"),
            key(REGISTRATIONS),
        ],
    }
}

/// Whether `text` is a day of the calendar, written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    days_from_date(text).is_some_and(|days| date_from_days(days) == text)
}

/// Whether `text` is the last day of a month, written `MM-DD`. February ends on the 28th
/// here; in a leap year the tax year ends on the 29th.
fn is_month_end(text: &str) -> bool {
    [
        "01-31", "02-28", "03-31", "04-30", "05-31", "06-30", "07-31", "08-31", "09-30", "10-31", "11-30", "12-31",
    ]
    .contains(&text)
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

impl Cartridge for UsCartridge {
    fn id(&self) -> &str {
        ID
    }

    fn kind(&self) -> CartridgeKind {
        CartridgeKind::National
    }

    fn module_versions(&self) -> &[u64] {
        &[MODULE_VERSION]
    }

    /// The generic schema check, plus the form of each key: a flag is one of its values, the
    /// tax year ends at a month end, and the registrations are written as `registrations`
    /// reads them.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue> {
        let mut issues = check_against_schema(schema, values);
        let set = |key: &str| values.0.get(key).map(String::as_str).filter(|value| !value.is_empty());
        let mut issue = |key: &str, reason: String| {
            issues.push(ConfigIssue {
                key: key.to_owned(),
                reason,
            });
        };
        for (key, allowed) in FLAGS {
            if set(key).is_some_and(|value| !allowed.contains(&value)) {
                issue(key, format!("the value is one of: {}", allowed.join(", ")));
            }
        }
        if set("us.tax_year_end").is_some_and(|value| !is_month_end(value)) {
            issue("us.tax_year_end", "the tax year ends at a month end, written MM-DD (February: 02-28)".to_owned());
        }
        if let Some(Err(reason)) = set(REGISTRATIONS).map(registrations) {
            issue(REGISTRATIONS, reason);
        }
        issues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(key: &str, value: &str) -> Vec<String> {
        let values = ConfigurationValues([(key.to_owned(), value.to_owned())].into());
        US.check_configuration(&configuration_schema(), &values)
            .into_iter()
            .map(|issue| format!("{}: {}", issue.key, issue.reason))
            .collect()
    }

    #[test]
    fn the_identity_is_that_of_a_national_cartridge_with_no_obligation() {
        assert_eq!(US.id(), "us");
        assert_eq!(US.kind(), CartridgeKind::National);
        assert_eq!(US.module_versions(), [1]);
        assert!(US.obligations().is_empty());
        assert!(US.tax_codes().is_empty());
    }

    #[test]
    fn the_pack_data_holds_the_rules_of_the_backdating_table() {
        for id in ["us.ir.nec", "us.ir.misc.box10", "us.ir.misc.royalty", "us.ir.k", "us.ir.efile", "us.due.1120.june30"] {
            assert_eq!(RULES.matches(&format!("\"rule_id\": \"{id}\"")).count(), 1, "{id}");
        }
        assert_eq!(RULES.matches("\"rule_id\"").count(), 6);
        assert_eq!(RULES.matches("\"version\":").count(), 7);
        assert_eq!(RULES.matches("\"source\": \"[01 §2.7 #").count(), 7);
        // No input tax key, and every account carries the empty tax-line tag.
        assert!(!ROLES.contains("input_tax"));
        assert_eq!(CHART.matches("\"us.taxline\": \"\"").count(), CHART.matches("\"code\"").count());
        assert_eq!(TRACKING.matches("\"kind\": \"tax_fact\"").count(), 2);
        assert_eq!(WATCH_LIST.matches("\"date\"").count(), 1);
    }

    #[test]
    fn a_flag_is_held_to_its_values_and_the_tax_year_to_a_month_end() {
        for (key, value) in [
            ("us.entity_type", "s_corporation"),
            ("us.book_framework", "tax_basis"),
            ("us.tax_method", "hybrid"),
            ("us.tax_year_end", "06-30"),
            ("us.tax_year_end", "02-28"),
            ("us.tax_year_end", ""),
        ] {
            assert_eq!(issues(key, value), Vec::<String>::new(), "{key} = {value}");
        }
        for (key, value) in [
            ("us.entity_type", "llc"),
            ("us.book_framework", "GAAP"),
            ("us.tax_method", "accruals"),
            ("us.tax_year_end", "06-31"),
            ("us.tax_year_end", "02-29"),
            ("us.tax_year_end", "2026-12-31"),
        ] {
            assert_eq!(issues(key, value).len(), 1, "{key} = {value}");
        }
    }

    #[test]
    fn a_registration_is_read_as_it_is_written() {
        let read = registrations("TX 2026-10-01 open quarterly by_place 00001=2221012+4221005 00002=; OK 2025-01-01 2025-12-31 yearly single_local")
            .expect("two registrations");
        assert_eq!(
            read[0],
            Registration {
                state: "TX".to_owned(),
                valid_from: "2026-10-01".to_owned(),
                valid_to: None,
                frequency: "quarterly".to_owned(),
                single_local_rate: false,
                outlets: vec![
                    ("00001".to_owned(), vec!["2221012".to_owned(), "4221005".to_owned()]),
                    ("00002".to_owned(), Vec::new()),
                ],
            }
        );
        assert_eq!(read[1].valid_to.as_deref(), Some("2025-12-31"));
        assert!(read[1].single_local_rate && read[1].outlets.is_empty());
        assert_eq!(registrations(""), Ok(Vec::new()));
        // One state may be registered again once the earlier registration has ended.
        assert!(registrations("TX 2020-01-01 2023-12-31 monthly by_place; TX 2024-01-01 open quarterly by_place").is_ok());
    }

    #[test]
    fn a_registration_written_otherwise_is_refused_with_its_reason() {
        for (text, part) in [
            ("TX 2026-10-01 open quarterly", "is not written"),
            ("Texas 2026-10-01 open quarterly by_place", "two capital letters"),
            ("tx 2026-10-01 open quarterly by_place", "two capital letters"),
            ("TX 2026-02-30 open quarterly by_place", "not a first day"),
            ("TX 2026-10-01 2026-09-30 quarterly by_place", "not a first day"),
            ("TX 2026-10-01 never quarterly by_place", "not a first day"),
            ("TX 2026-10-01 open weekly by_place", "frequency"),
            ("TX 2026-10-01 open quarterly maybe", "local rate"),
            ("TX 2026-10-01 open quarterly by_place 00001", "id=code+code"),
            ("TX 2026-10-01 open quarterly by_place 00001=Abilene", "not digits"),
            ("TX 2026-10-01 open quarterly by_place 00001=2221012+2221012", "each given once"),
            ("TX 2026-10-01 open quarterly by_place 00001=2221012 00001=4221005", "listed twice"),
            ("TX 2026-10-01 open quarterly by_place =2221012", "letters and digits"),
            ("TX 2026-10-01 open monthly by_place; TX 2027-01-01 open quarterly by_place", "cover the same day"),
            ("TX 2026-10-01 2026-12-31 monthly by_place; TX 2026-12-31 open quarterly by_place", "cover the same day"),
        ] {
            let reason = registrations(text).expect_err(text);
            assert!(reason.contains(part), "{text}: {reason}");
            assert_eq!(issues(REGISTRATIONS, text), [format!("{REGISTRATIONS}: {reason}")], "{text}");
        }
    }
}
