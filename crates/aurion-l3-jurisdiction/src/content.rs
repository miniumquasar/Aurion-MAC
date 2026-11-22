//! The content classes of a pack's data files (06 section 3): each is a JSON
//! document, parsed here against its class. A file that does not parse is
//! `ContentInvalid`, and so is a cross-file contradiction: an account-role
//! map or a close plan that names an account absent from the chart template,
//! and a cycle among the boxes of a report map.
//!
//! The JSON layout of each class is a build choice of S09 (06 names the
//! content, not its spelling); it is recorded in the doc comment of its
//! checker.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The seven keys of the account-role map (06 7.3).
pub const ACCOUNT_ROLE_KEYS: [&str; 7] = [
    "output_tax",
    "input_tax",
    "reverse_charge_output_tax",
    "reverse_charge_input_tax",
    "deferred_output_tax",
    "deferred_input_tax",
    "rounding_difference",
];

/// The closed list of checklist rule kinds (06 7.5).
pub const CHECKLIST_KINDS: [&str; 5] = [
    "RequiredTrackingCategory",
    "UnpaidBillWindow",
    "UntaggedLine",
    "UnallocatedPayment",
    "ManualJournalOnTaxAccount",
];

/// The kinds of a tracking category (06 7.5, D-195).
pub const TRACKING_KINDS: [&str; 3] = ["analysis", "tax_fact", "override_provenance"];

/// Why a data file is invalid.
pub type Problem = String;

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, Problem> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("`{key}` is missing or not a list"))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Problem> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("`{key}` is missing or not a non-empty text"))
}

fn flag(value: &Value, key: &str) -> Result<bool, Problem> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("`{key}` is missing or not true or false"))
}

fn number(value: &Value, key: &str) -> Result<u64, Problem> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("`{key}` is missing or not a whole number"))
}

/// Whether `text` is a calendar date `YYYY-MM-DD`.
pub fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digits =
        |range: std::ops::Range<usize>| -> Option<u32> { text.get(range)?.parse::<u32>().ok() };
    let (Some(year), Some(month), Some(day)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last).contains(&day)
}

fn date(value: &Value, key: &str) -> Result<String, Problem> {
    let text = text(value, key)?;
    if is_date(text) {
        Ok(text.to_owned())
    } else {
        Err(format!("`{key}` is not a date YYYY-MM-DD"))
    }
}

fn parse(bytes: &[u8]) -> Result<Value, Problem> {
    serde_json::from_slice(bytes).map_err(|error| format!("not JSON: {error}"))
}

/// What the cross-file checks need from the parsed files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// The account codes of the chart template, when the pack has one.
    pub chart_codes: Option<BTreeSet<String>>,
    /// The account codes the account-role map names.
    pub role_accounts: Vec<String>,
    /// The account codes the close plan names.
    pub close_accounts: Vec<String>,
}

/// `rules`: `{"rules": [{"rule_id", "versions": [{"version", "valid_from",
/// "source", "payload" | "tombstone": true}]}]}`. Versions are numbered from 1
/// without gaps. Their `valid_from` dates need not rise with the number: a
/// later version may be dated earlier (a backdated enactment, as TP pack 2's
/// V3), and a tie on the date goes to the higher version at lookup.
pub fn check_rules(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    let mut seen = BTreeSet::new();
    for rule in array(&value, "rules")? {
        let id = text(rule, "rule_id")?;
        if !seen.insert(id.to_owned()) {
            return Err(format!("the rule {id} is listed twice"));
        }
        let versions = array(rule, "versions")?;
        if versions.is_empty() {
            return Err(format!("the rule {id} has no version"));
        }
        for (index, version) in versions.iter().enumerate() {
            if number(version, "version")? != u64::try_from(index + 1).unwrap_or(0) {
                return Err(format!("the versions of {id} are not numbered from 1"));
            }
            date(version, "valid_from")?;
            text(version, "source")?;
            let tombstone = version.get("tombstone").and_then(Value::as_bool) == Some(true);
            if !tombstone && version.get("payload").is_none() {
                return Err(format!(
                    "a version of {id} has neither a payload nor a tombstone"
                ));
            }
        }
    }
    Ok(())
}

/// `chart_template`: `{"accounts": [{"code", "name", "type"}]}` with `type`
/// one of asset, liability, equity, income, expense and unique codes.
pub fn check_chart(bytes: &[u8]) -> Result<BTreeSet<String>, Problem> {
    let value = parse(bytes)?;
    let mut codes = BTreeSet::new();
    for account in array(&value, "accounts")? {
        let code = text(account, "code")?;
        text(account, "name")?;
        let kind = text(account, "type")?;
        if !["asset", "liability", "equity", "income", "expense"].contains(&kind) {
            return Err(format!("the account {code} has the unknown type {kind}"));
        }
        if !codes.insert(code.to_owned()) {
            return Err(format!("the account code {code} is listed twice"));
        }
    }
    Ok(codes)
}

/// `account_roles`: `{"entries": [{"role", "account", "component"?,
/// "tax_code"?}]}` with `role` one of the seven keys. Returns the account
/// codes named.
pub fn check_account_roles(bytes: &[u8]) -> Result<Vec<String>, Problem> {
    let value = parse(bytes)?;
    let mut accounts = Vec::new();
    for entry in array(&value, "entries")? {
        let role = text(entry, "role")?;
        if !ACCOUNT_ROLE_KEYS.contains(&role) {
            return Err(format!("the role {role} is not one of the seven keys"));
        }
        for optional in ["component", "tax_code"] {
            if let Some(found) = entry.get(optional)
                && !found.is_null()
                && found.as_str().is_none_or(str::is_empty)
            {
                return Err(format!("`{optional}` is not a non-empty text"));
            }
        }
        accounts.push(text(entry, "account")?.to_owned());
    }
    Ok(accounts)
}

/// `report_maps`: `{"maps": [{"return_id", "valid_from", "boxes": [{"id",
/// "selector", "refs"?: [box ids]}]}]}`. A `refs` entry names a box of the
/// same map, and the references form no cycle.
pub fn check_report_maps(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    for map in array(&value, "maps")? {
        let return_id = text(map, "return_id")?;
        date(map, "valid_from")?;
        let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for report_box in array(map, "boxes")? {
            let id = text(report_box, "id")?.to_owned();
            text(report_box, "selector")?;
            let mut refs = Vec::new();
            if let Some(list) = report_box.get("refs") {
                for reference in list.as_array().ok_or("`refs` is not a list")? {
                    refs.push(
                        reference
                            .as_str()
                            .ok_or("a `refs` entry is not a text")?
                            .to_owned(),
                    );
                }
            }
            if graph.insert(id.clone(), refs).is_some() {
                return Err(format!("{return_id}: the box {id} is listed twice"));
            }
        }
        for (id, refs) in &graph {
            for reference in refs {
                if !graph.contains_key(reference) {
                    return Err(format!(
                        "{return_id}: box {id} refers to the unknown box {reference}"
                    ));
                }
            }
        }
        if let Some(on_cycle) = find_cycle(&graph) {
            return Err(format!(
                "{return_id}: the boxes refer to each other in a cycle at box {on_cycle}"
            ));
        }
    }
    Ok(())
}

/// A box on a cycle of the reference graph, if there is one.
fn find_cycle(graph: &BTreeMap<String, Vec<String>>) -> Option<String> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    fn visit(
        node: &str,
        graph: &BTreeMap<String, Vec<String>>,
        marks: &mut BTreeMap<String, Mark>,
    ) -> Option<String> {
        match marks.get(node) {
            Some(Mark::Done) => return None,
            Some(Mark::Open) => return Some(node.to_owned()),
            None => {}
        }
        marks.insert(node.to_owned(), Mark::Open);
        for next in graph.get(node).into_iter().flatten() {
            if let Some(found) = visit(next, graph, marks) {
                return Some(found);
            }
        }
        marks.insert(node.to_owned(), Mark::Done);
        None
    }
    let mut marks = BTreeMap::new();
    graph.keys().find_map(|node| visit(node, graph, &mut marks))
}

/// `ledger_policy`: `{"year_reopen_allowed", "adjustment_period_allowed",
/// "lock_move_back_allowed", "back_posting_limit": "none" |
/// "refused_after_following_period_ends", "max_year_months",
/// "long_year_exceptions": [{"kind": "first_year" | "cessation",
/// "max_months"}]}` with every exception longer than `max_year_months`.
pub fn check_ledger_policy(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    flag(&value, "year_reopen_allowed")?;
    flag(&value, "adjustment_period_allowed")?;
    flag(&value, "lock_move_back_allowed")?;
    let limit = text(&value, "back_posting_limit")?;
    if !["none", "refused_after_following_period_ends"].contains(&limit) {
        return Err(format!("the back-posting limit {limit} is unknown"));
    }
    let longest = number(&value, "max_year_months")?;
    if !(1..=60).contains(&longest) {
        return Err("`max_year_months` is not between 1 and 60".to_owned());
    }
    let mut kinds = BTreeSet::new();
    for exception in array(&value, "long_year_exceptions")? {
        let kind = text(exception, "kind")?;
        if !["first_year", "cessation"].contains(&kind) {
            return Err(format!("the long-year kind {kind} is unknown"));
        }
        if !kinds.insert(kind.to_owned()) {
            return Err(format!("the long-year kind {kind} is listed twice"));
        }
        if number(exception, "max_months")? <= longest {
            return Err(format!(
                "the {kind} exception is not longer than a plain year"
            ));
        }
    }
    Ok(())
}

/// `close_plan`: `{"entries": [{"class": "income" | "expense", "account"}]}`.
/// Returns the account codes named.
pub fn check_close_plan(bytes: &[u8]) -> Result<Vec<String>, Problem> {
    let value = parse(bytes)?;
    let mut accounts = Vec::new();
    for entry in array(&value, "entries")? {
        let class = text(entry, "class")?;
        if !["income", "expense"].contains(&class) {
            return Err(format!("the class {class} cannot be closed"));
        }
        accounts.push(text(entry, "account")?.to_owned());
    }
    Ok(accounts)
}

/// `numbering`: `{"scheme": "continuous" | "per_fiscal_year"}`.
pub fn check_numbering(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    let scheme = text(&value, "scheme")?;
    if ["continuous", "per_fiscal_year"].contains(&scheme) {
        Ok(())
    } else {
        Err(format!("the numbering scheme {scheme} is unknown"))
    }
}

/// `checklist_rules`: `{"items": [{"item_id", "kind", "label_key",
/// "parameters"?}]}` with `kind` from the closed list.
pub fn check_checklist_rules(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    for item in array(&value, "items")? {
        text(item, "item_id")?;
        text(item, "label_key")?;
        let kind = text(item, "kind")?;
        if !CHECKLIST_KINDS.contains(&kind) {
            return Err(format!(
                "the checklist kind {kind} is not in the closed list"
            ));
        }
    }
    Ok(())
}

/// `tracking_categories`: `{"categories": [{"category_id", "kind",
/// "values": [text]}]}`. A category with no `kind`, or one outside
/// `analysis`, `tax_fact`, `override_provenance`, is invalid (D-195).
pub fn check_tracking_categories(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    for category in array(&value, "categories")? {
        let id = text(category, "category_id")?;
        let kind = category
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("the category {id} has no kind"))?;
        if !TRACKING_KINDS.contains(&kind) {
            return Err(format!("the category {id} has the unknown kind {kind}"));
        }
        for value in array(category, "values")? {
            if value.as_str().is_none_or(str::is_empty) {
                return Err(format!(
                    "a value of the category {id} is not a non-empty text"
                ));
            }
        }
    }
    Ok(())
}

/// `watch_list`: `{"entries": [{"date", "description", "source"}]}`. Announced
/// changes that are not enacted: they change no computed value (06 section 3).
pub fn check_watch_list(bytes: &[u8]) -> Result<(), Problem> {
    let value = parse(bytes)?;
    for entry in array(&value, "entries")? {
        date(entry, "date")?;
        text(entry, "description")?;
        text(entry, "source")?;
    }
    Ok(())
}

/// The cross-file checks: the accounts the role map and the close plan name
/// must be in the chart template.
pub fn check_facts(facts: &Facts) -> Result<(), Problem> {
    let named = facts.role_accounts.iter().chain(&facts.close_accounts);
    match &facts.chart_codes {
        None => {
            if let Some(first) = named.into_iter().next() {
                return Err(format!(
                    "the account {first} is named but the pack has no chart template"
                ));
            }
        }
        Some(codes) => {
            for account in named {
                if !codes.contains(account) {
                    return Err(format!(
                        "the account {account} is not in the chart template"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_real_calendar_dates() {
        for good in ["2030-01-01", "2028-02-29", "2026-12-31"] {
            assert!(is_date(good), "{good}");
        }
        for bad in [
            "2030-13-01",
            "2029-02-29",
            "2030-1-01",
            "20300101",
            "2030-00-10",
            "",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }

    #[test]
    fn a_report_map_cycle_and_an_unknown_reference_are_refused() {
        let cycle = br#"{"maps":[{"return_id":"r","valid_from":"2030-01-01","boxes":[
            {"id":"1","selector":"a","refs":["2"]},{"id":"2","selector":"b","refs":["1"]}]}]}"#;
        assert!(check_report_maps(cycle).unwrap_err().contains("cycle"));
        let unknown = br#"{"maps":[{"return_id":"r","valid_from":"2030-01-01","boxes":[
            {"id":"1","selector":"a","refs":["9"]}]}]}"#;
        assert!(
            check_report_maps(unknown)
                .unwrap_err()
                .contains("unknown box")
        );
        let fine = br#"{"maps":[{"return_id":"r","valid_from":"2030-01-01","boxes":[
            {"id":"1","selector":"a"},{"id":"3","selector":"b","refs":["1"]}]}]}"#;
        assert_eq!(check_report_maps(fine), Ok(()));
    }

    #[test]
    fn a_tracking_category_needs_one_of_the_three_kinds() {
        let none = br#"{"categories":[{"category_id":"c","values":["a"]}]}"#;
        assert!(
            check_tracking_categories(none)
                .unwrap_err()
                .contains("no kind")
        );
        let odd = br#"{"categories":[{"category_id":"c","kind":"other","values":["a"]}]}"#;
        assert!(check_tracking_categories(odd).is_err());
        let fine = br#"{"categories":[{"category_id":"c","kind":"tax_fact","values":["a"]}]}"#;
        assert_eq!(check_tracking_categories(fine), Ok(()));
    }

    #[test]
    fn a_checklist_kind_outside_the_closed_list_is_refused() {
        let odd = br#"{"items":[{"item_id":"i","kind":"Invented","label_key":"k"}]}"#;
        assert!(check_checklist_rules(odd).is_err());
        let fine = br#"{"items":[{"item_id":"i","kind":"UntaggedLine","label_key":"k"}]}"#;
        assert_eq!(check_checklist_rules(fine), Ok(()));
    }

    #[test]
    fn rule_versions_are_numbered_dated_and_sourced() {
        let fine = br#"{"rules":[{"rule_id":"rate.standard","versions":[
            {"version":1,"valid_from":"2030-01-01","payload":{"rate":"0.20"},"source":"S1"},
            {"version":2,"valid_from":"2030-07-01","payload":{"rate":"0.05"},"source":"S1"}]}]}"#;
        assert_eq!(check_rules(fine), Ok(()));
        let gap = br#"{"rules":[{"rule_id":"r","versions":[
            {"version":2,"valid_from":"2030-01-01","payload":1,"source":"S"}]}]}"#;
        assert!(check_rules(gap).is_err());
        // TP pack 2: V3 is dated before V2.
        let backdated = br#"{"rules":[{"rule_id":"r","versions":[
            {"version":1,"valid_from":"2030-01-01","payload":1,"source":"S"},
            {"version":2,"valid_from":"2030-07-01","payload":1,"source":"S"},
            {"version":3,"valid_from":"2030-04-01","payload":1,"source":"S"}]}]}"#;
        assert_eq!(check_rules(backdated), Ok(()));
        let no_source = br#"{"rules":[{"rule_id":"r","versions":[
            {"version":1,"valid_from":"2030-01-01","payload":1}]}]}"#;
        assert!(check_rules(no_source).is_err());
    }

    #[test]
    fn the_role_map_and_close_plan_must_name_accounts_of_the_chart() {
        let chart: BTreeSet<String> = ["1000".to_owned(), "2200".to_owned()].into();
        let facts = Facts {
            chart_codes: Some(chart),
            role_accounts: vec!["2200".to_owned()],
            close_accounts: vec![],
        };
        assert_eq!(check_facts(&facts), Ok(()));
        let missing = Facts {
            role_accounts: vec!["9999".to_owned()],
            ..facts.clone()
        };
        assert!(check_facts(&missing).unwrap_err().contains("9999"));
        let no_chart = Facts {
            chart_codes: None,
            role_accounts: vec!["2200".to_owned()],
            close_accounts: vec![],
        };
        assert!(check_facts(&no_chart).is_err());
    }

    #[test]
    fn a_long_year_exception_must_be_longer_than_a_plain_year() {
        let ok = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
            "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
            "long_year_exceptions":[{"kind":"first_year","max_months":18}]}"#;
        assert_eq!(check_ledger_policy(ok), Ok(()));
        let short = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
            "lock_move_back_allowed":true,"back_posting_limit":"none","max_year_months":12,
            "long_year_exceptions":[{"kind":"first_year","max_months":12}]}"#;
        assert!(check_ledger_policy(short).is_err());
    }
}
