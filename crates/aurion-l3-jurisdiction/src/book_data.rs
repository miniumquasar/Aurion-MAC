//! `l3.rate_tables.pack_book_data`: the book data a pack supplies at vault
//! creation, as typed values (06 section 7.5). No cartridge function is
//! involved. The account-role map and the tax-account lookup stay here, in
//! L3: L1 and L2 never see the map (D-189).

use aurion_cartridge_api::{ConfigurationSchema, ContentClass, VerifiedPack};
use aurion_l1_ledger::journal::NumberingScheme;
use aurion_l1_ledger::period::{BackPostingLimit, LedgerPolicy};
use serde_json::Value;

use crate::error::PackError;

/// One account of the chart template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateAccount {
    pub code: String,
    pub name: String,
    /// asset, liability, equity, income or expense.
    pub account_type: String,
}

/// One entry of the account-role map: a role, optionally narrowed by a
/// component id and a cartridge tax code, naming an account code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleEntry {
    pub role: String,
    pub component: Option<String>,
    pub tax_code: Option<String>,
    pub account: String,
}

/// The account-role map (06 7.3).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AccountRoleMap {
    pub entries: Vec<RoleEntry>,
}

impl AccountRoleMap {
    /// The account for `role` given the component and the cartridge tax code
    /// of the line. The most specific matching entry wins, in this order:
    /// role + component + tax code; role + tax code; role + component; role.
    #[must_use]
    pub fn resolve(
        &self,
        role: &str,
        component: Option<&str>,
        tax_code: Option<&str>,
    ) -> Option<&str> {
        let matching = |entry: &&RoleEntry| entry.role == role;
        let candidates = self.entries.iter().filter(matching);
        let rank = |entry: &RoleEntry| -> Option<u8> {
            let component_ok = match (&entry.component, component) {
                (None, _) => None,
                (Some(wanted), Some(given)) if wanted == given => Some(true),
                (Some(_), _) => return None,
            };
            let tax_ok = match (&entry.tax_code, tax_code) {
                (None, _) => None,
                (Some(wanted), Some(given)) if wanted == given => Some(true),
                (Some(_), _) => return None,
            };
            Some(match (component_ok, tax_ok) {
                (Some(_), Some(_)) => 3,
                (None, Some(_)) => 2,
                (Some(_), None) => 1,
                (None, None) => 0,
            })
        };
        candidates
            .filter_map(|entry| rank(entry).map(|rank| (rank, entry)))
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, entry)| entry.account.as_str())
    }
}

/// A checklist rule (06 7.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChecklistItem {
    pub item_id: String,
    pub kind: String,
    pub label_key: String,
    /// The rule's `parameters` object, when the pack gives one (S14).
    pub params: Option<Value>,
}

/// A tracking category a pack declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackingCategory {
    pub category_id: String,
    /// analysis, tax_fact or override_provenance.
    pub kind: String,
    pub values: Vec<String>,
}

/// Everything a pack supplies for a new book.
#[derive(Clone, Debug, PartialEq)]
pub struct PackBookData {
    pub chart: Vec<TemplateAccount>,
    pub roles: AccountRoleMap,
    /// `None` when the pack ships no policy: the Default policy applies.
    pub ledger_policy: Option<LedgerPolicy>,
    /// `(class, account code)`; empty means the default close plan.
    pub close_plan: Vec<(String, String)>,
    pub numbering: NumberingScheme,
    pub configuration_schema: ConfigurationSchema,
    pub checklist: Vec<ChecklistItem>,
    pub tracking: Vec<TrackingCategory>,
}

fn bad(why: &str) -> PackError {
    PackError::ContentInvalid(format!("book data: {why}"))
}

fn json_of(pack: &VerifiedPack, class: ContentClass) -> Result<Option<Value>, PackError> {
    let Some(file) = pack.data.iter().find(|file| file.class == class) else {
        return Ok(None);
    };
    serde_json::from_slice(&file.bytes)
        .map(Some)
        .map_err(|_| bad("a verified data file is not JSON"))
}

fn text(value: &Value, key: &str) -> Result<String, PackError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| bad(key))
}

fn optional_text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, PackError> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| bad(key))
}

/// `l3.rate_tables.pack_book_data`: the typed book data of a verified pack.
///
/// # Errors
/// `ContentInvalid` when a verified file no longer reads as its class, which
/// `verify_pack` already rules out for a pack it returned.
pub fn pack_book_data(pack: &VerifiedPack) -> Result<PackBookData, PackError> {
    let mut chart = Vec::new();
    if let Some(value) = json_of(pack, ContentClass::ChartTemplate)? {
        for account in list(&value, "accounts")? {
            chart.push(TemplateAccount {
                code: text(account, "code")?,
                name: text(account, "name")?,
                account_type: text(account, "type")?,
            });
        }
    }
    let mut roles = AccountRoleMap::default();
    if let Some(value) = json_of(pack, ContentClass::AccountRoles)? {
        for entry in list(&value, "entries")? {
            roles.entries.push(RoleEntry {
                role: text(entry, "role")?,
                component: optional_text(entry, "component"),
                tax_code: optional_text(entry, "tax_code"),
                account: text(entry, "account")?,
            });
        }
    }
    let ledger_policy = match json_of(pack, ContentClass::LedgerPolicy)? {
        None => None,
        Some(value) => Some(policy_of(&value)?),
    };
    let mut close_plan = Vec::new();
    if let Some(value) = json_of(pack, ContentClass::ClosePlan)? {
        for entry in list(&value, "entries")? {
            close_plan.push((text(entry, "class")?, text(entry, "account")?));
        }
    }
    let numbering = match json_of(pack, ContentClass::Numbering)? {
        None => NumberingScheme::Continuous,
        Some(value) => match text(&value, "scheme")?.as_str() {
            "continuous" => NumberingScheme::Continuous,
            "per_fiscal_year" => NumberingScheme::PerFiscalYear,
            _ => return Err(bad("numbering scheme")),
        },
    };
    let mut checklist = Vec::new();
    if let Some(value) = json_of(pack, ContentClass::ChecklistRules)? {
        for item in list(&value, "items")? {
            checklist.push(ChecklistItem {
                item_id: text(item, "item_id")?,
                kind: text(item, "kind")?,
                label_key: text(item, "label_key")?,
                params: item.get("parameters").filter(|p| !p.is_null()).cloned(),
            });
        }
    }
    let mut tracking = Vec::new();
    if let Some(value) = json_of(pack, ContentClass::TrackingCategories)? {
        for category in list(&value, "categories")? {
            tracking.push(TrackingCategory {
                category_id: text(category, "category_id")?,
                kind: text(category, "kind")?,
                values: list(category, "values")?
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect(),
            });
        }
    }
    Ok(PackBookData {
        chart,
        roles,
        ledger_policy,
        close_plan,
        numbering,
        configuration_schema: pack.configuration_schema.clone(),
        checklist,
        tracking,
    })
}

/// The L1 policy of a `ledger_policy` file; its exception list becomes the
/// two optional maxima of `LedgerPolicy`.
fn policy_of(value: &Value) -> Result<LedgerPolicy, PackError> {
    let flag = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_bool)
            .ok_or_else(|| bad(key))
    };
    let months = |value: &Value, key: &str| -> Result<u32, PackError> {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|months| u32::try_from(months).ok())
            .ok_or_else(|| bad(key))
    };
    let mut policy = LedgerPolicy {
        year_reopen_allowed: flag("year_reopen_allowed")?,
        adjustment_period_allowed: flag("adjustment_period_allowed")?,
        lock_move_back_allowed: flag("lock_move_back_allowed")?,
        back_posting_limit: match text(value, "back_posting_limit")?.as_str() {
            "none" => BackPostingLimit::None,
            "refused_after_following_period_ends" => {
                BackPostingLimit::RefusedAfterFollowingPeriodEnds
            }
            _ => return Err(bad("back_posting_limit")),
        },
        max_year_months: months(value, "max_year_months")?,
        first_year_max_months: None,
        cessation_max_months: None,
    };
    for exception in list(value, "long_year_exceptions")? {
        let maximum = months(exception, "max_months")?;
        match text(exception, "kind")?.as_str() {
            "first_year" => policy.first_year_max_months = Some(maximum),
            "cessation" => policy.cessation_max_months = Some(maximum),
            _ => return Err(bad("long_year_exceptions kind")),
        }
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{TP_ID, compiled_cartridges};
    use crate::verify::verify_pack_with_keys;
    use aurion_l0_platform::updates::testing::{PackBuilder, trusted_for_tests};

    fn entry(
        role: &str,
        component: Option<&str>,
        tax_code: Option<&str>,
        account: &str,
    ) -> RoleEntry {
        RoleEntry {
            role: role.to_owned(),
            component: component.map(str::to_owned),
            tax_code: tax_code.map(str::to_owned),
            account: account.to_owned(),
        }
    }

    #[test]
    fn the_most_specific_role_entry_wins_in_the_fixed_order() {
        let map = AccountRoleMap {
            entries: vec![
                entry("output_tax", None, None, "2200"),
                entry("output_tax", Some("vat"), None, "2201"),
                entry("output_tax", None, Some("S"), "2202"),
                entry("output_tax", Some("vat"), Some("S"), "2203"),
            ],
        };
        // role + component + tax code
        assert_eq!(
            map.resolve("output_tax", Some("vat"), Some("S")),
            Some("2203")
        );
        // role + tax code beats role + component
        assert_eq!(
            map.resolve("output_tax", Some("other"), Some("S")),
            Some("2202")
        );
        // role + component
        assert_eq!(
            map.resolve("output_tax", Some("vat"), Some("Z")),
            Some("2201")
        );
        // role alone
        assert_eq!(
            map.resolve("output_tax", Some("other"), Some("Z")),
            Some("2200")
        );
        assert_eq!(map.resolve("output_tax", None, None), Some("2200"));
        // another role has no entry
        assert_eq!(map.resolve("input_tax", None, None), None);
    }

    #[test]
    fn a_narrower_entry_does_not_match_a_line_that_lacks_its_key() {
        let map = AccountRoleMap {
            entries: vec![entry("output_tax", None, Some("S"), "2202")],
        };
        assert_eq!(map.resolve("output_tax", None, None), None);
        assert_eq!(map.resolve("output_tax", None, Some("Z")), None);
        assert_eq!(map.resolve("output_tax", None, Some("S")), Some("2202"));
    }

    #[test]
    fn a_pack_becomes_typed_book_data_with_its_policy_and_exceptions() {
        let chart = br#"{"accounts":[{"code":"2200","name":"Output tax","type":"liability"},
            {"code":"3000","name":"Retained earnings","type":"equity"}]}"#;
        let roles = br#"{"entries":[{"role":"output_tax","account":"2200"}]}"#;
        let policy = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
            "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":18,
            "long_year_exceptions":[{"kind":"first_year","max_months":24}]}"#;
        let numbering = br#"{"scheme":"continuous"}"#;
        let tracking =
            br#"{"categories":[{"category_id":"c","kind":"tax_fact","values":["a","b"]}]}"#;
        let dir = tempfile::tempdir().expect("a directory");
        let file = PackBuilder::new(TP_ID, "national", 1)
            .file("data/chart.json", "chart_template", chart)
            .file("data/roles.json", "account_roles", roles)
            .file("data/policy.json", "ledger_policy", policy)
            .file("data/numbering.json", "numbering", numbering)
            .file("data/tracking.json", "tracking_categories", tracking)
            .write(dir.path(), "tp.aurpack");
        let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect("valid");
        let data = pack_book_data(&loaded.pack).expect("book data");
        assert_eq!(data.chart.len(), 2);
        assert_eq!(data.roles.resolve("output_tax", None, None), Some("2200"));
        let policy = data.ledger_policy.expect("a policy");
        assert_eq!(policy.max_year_months, 18);
        assert_eq!(policy.first_year_max_months, Some(24));
        assert_eq!(policy.cessation_max_months, None);
        assert_eq!(data.numbering, NumberingScheme::Continuous);
        assert_eq!(data.tracking[0].kind, "tax_fact");
        assert_eq!(
            data.tracking[0].values,
            vec!["a".to_owned(), "b".to_owned()]
        );
    }

    #[test]
    fn a_pack_with_no_policy_or_numbering_gets_the_defaults() {
        let dir = tempfile::tempdir().expect("a directory");
        let file = PackBuilder::new(TP_ID, "national", 1).write(dir.path(), "tp.aurpack");
        let loaded = verify_pack_with_keys(&file, &trusted_for_tests(), &compiled_cartridges())
            .expect("valid");
        let data = pack_book_data(&loaded.pack).expect("book data");
        assert!(data.ledger_policy.is_none());
        assert!(data.chart.is_empty());
        assert_eq!(data.numbering, NumberingScheme::Continuous);
    }
}
