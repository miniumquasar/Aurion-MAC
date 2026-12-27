//! The calendar of the VAT return (Mushak-9.1) and the day it is due.
//!
//! A tax period is one calendar month. One return covers the three tax periods July to
//! September 2026 (Finance Act, 2026, s.11); from 1 October 2026 each tax period has its own
//! return (Act 113 of 2026). No return period is generated before 1 July 2026: this is a
//! choice of the product, not the law (research decision D8).

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDueDate, CartPeriod, CartPeriodState, ConfigurationValues, ObligationId, ResolvedRule,
    TaxError,
};

use crate::{MODULE_VERSION, VAT, VAT_RETURN_DUE};

/// July 2026, the first month a return period covers (`year * 12 + month - 1`).
const FIRST_MONTH: i64 = 2026 * 12 + 6;
/// October 2026, the first month that has a return of its own.
const MONTHLY_FROM: i64 = 2026 * 12 + 9;

/// The first day of the month `index` (`year * 12 + month - 1`).
fn first_day(index: i64) -> String {
    format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1)
}

/// `statutory_calendar` for `bd.vat`: the return periods that end in the year of `date` or
/// in the years either side, each named by the month it ends in. The first is
/// 2026-07-01..2026-09-30; the months from October 2026 follow. Earlier years have none.
pub fn periods(module_version: u64, obligation: &ObligationId, date: &str) -> Result<Vec<CartPeriod>, TaxError> {
    if module_version != MODULE_VERSION || obligation.0 != VAT {
        return Err(TaxError::UnsupportedTreatment);
    }
    days_from_date(date).ok_or(TaxError::UnsupportedTreatment)?;
    let year: i64 = date
        .get(0..4)
        .and_then(|text| text.parse().ok())
        .ok_or(TaxError::UnsupportedTreatment)?;
    let mut periods = Vec::new();
    for month in (year - 1) * 12..(year + 2) * 12 {
        // July and August 2026 belong to the return that ends in September 2026.
        if month < MONTHLY_FROM - 1 {
            continue;
        }
        let first = if month < MONTHLY_FROM { FIRST_MONTH } else { month };
        // The last day of a month is the day before the first of the next.
        let last = days_from_date(&first_day(month + 1)).ok_or(TaxError::UnsupportedTreatment)? - 1;
        periods.push(CartPeriod {
            code: first_day(month)[..7].to_owned(),
            start: first_day(first),
            end: date_from_days(last),
            state: CartPeriodState::Open,
        });
    }
    Ok(periods)
}

/// A whole number of a payload, written `"key":20` or `"key": 20`.
pub(crate) fn number(payload: &str, key: &str) -> Option<i64> {
    let rest = payload.split(&format!("\"{key}\"")).nth(1)?;
    let digits: String = rest
        .trim_start_matches([':', ' '])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The last day for the return of `period`: the number of days after its end that
/// `bd.vat.return.due` gives, 15, or 20 when the Owner's key `bd.return_20_day_class` is
/// `true`. The host resolves the rule on the period's last day; with no version in force
/// there is no day. The law moves a 15th day that is a government holiday to the next
/// working day; no holiday table is held (BD-U11), so the day is not moved.
pub fn due_date(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    period: &CartPeriod,
    rules: &[ResolvedRule],
) -> Option<CartDueDate> {
    if module_version != MODULE_VERSION || obligation.0 != VAT {
        return None;
    }
    let rule = rules.iter().find(|rule| rule.rule_id == VAT_RETURN_DUE)?;
    let named_class = configuration
        .0
        .get("bd.return_20_day_class")
        .is_some_and(|value| value == "true");
    let days = number(&rule.payload, if named_class { "days_named_class" } else { "days" })?;
    let end = days_from_date(&period.end)?;
    Some(CartDueDate {
        date: date_from_days(end + days),
        holidays_applied: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vat() -> ObligationId {
        ObligationId(VAT.to_owned())
    }

    fn class(named: Option<&str>) -> ConfigurationValues {
        ConfigurationValues(
            named
                .map(|value| ("bd.return_20_day_class".to_owned(), value.to_owned()))
                .into_iter()
                .collect(),
        )
    }

    fn rule(payload: &str) -> Vec<ResolvedRule> {
        vec![ResolvedRule {
            rule_id: VAT_RETURN_DUE.to_owned(),
            version_id: "bd:1:bd.vat.return.due:1".to_owned(),
            payload: payload.to_owned(),
        }]
    }

    #[test]
    fn the_first_return_covers_three_months_and_the_months_follow() {
        // Asked for 2026: the years 2025 to 2027. One return to September 2026, then the
        // three months to December 2026 and the twelve of 2027.
        let periods = periods(MODULE_VERSION, &vat(), "2026-08-15").expect("periods");
        assert_eq!(periods.len(), 16);
        let first = &periods[0];
        assert_eq!((first.code.as_str(), first.start.as_str(), first.end.as_str()), ("2026-09", "2026-07-01", "2026-09-30"));
        let second = &periods[1];
        assert_eq!((second.code.as_str(), second.start.as_str(), second.end.as_str()), ("2026-10", "2026-10-01", "2026-10-31"));
        // 2028 is a leap year.
        let later = super::periods(MODULE_VERSION, &vat(), "2028-01-10").expect("periods");
        assert_eq!(later.len(), 36);
        assert_eq!(later[13].end, "2028-02-29");
    }

    #[test]
    fn no_period_is_generated_before_july_2026() {
        assert_eq!(periods(MODULE_VERSION, &vat(), "2024-06-30"), Ok(Vec::new()));
        // Asked for 2025: of the years 2024 to 2026 only the periods from July 2026 exist.
        let periods = periods(MODULE_VERSION, &vat(), "2025-03-01").expect("periods");
        assert_eq!(periods.len(), 4);
        assert!(periods.iter().all(|period| period.start.as_str() >= "2026-07-01"));
    }

    #[test]
    fn another_obligation_another_module_and_a_bad_date_are_refused() {
        let other = ObligationId("bd.other".to_owned());
        assert_eq!(periods(MODULE_VERSION, &other, "2026-08-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(2, &vat(), "2026-08-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(MODULE_VERSION, &vat(), "August 2026"), Err(TaxError::UnsupportedTreatment));
    }

    #[test]
    fn the_return_is_due_fifteen_days_after_the_period_or_twenty_for_the_named_class() {
        // BD-G05, worked by hand: 30 September + 15 days = 15 October; + 20 = 20 October.
        // 31 October + 15 = 15 November (a Sunday, a working day in Bangladesh); + 20 = 20
        // November.
        let payload = r#"{"days":15,"days_named_class":20,"roll":"not applied","tax_periods":3}"#;
        let periods = periods(MODULE_VERSION, &vat(), "2026-08-15").expect("periods");
        let due = |period: &CartPeriod, named: Option<&str>| {
            due_date(MODULE_VERSION, &vat(), &class(named), period, &rule(payload)).map(|due| (due.date, due.holidays_applied))
        };
        assert_eq!(due(&periods[0], None), Some(("2026-10-15".to_owned(), false)));
        assert_eq!(due(&periods[0], Some("false")), Some(("2026-10-15".to_owned(), false)));
        assert_eq!(due(&periods[0], Some("true")), Some(("2026-10-20".to_owned(), false)));
        assert_eq!(due(&periods[1], None), Some(("2026-11-15".to_owned(), false)));
        assert_eq!(due(&periods[1], Some("true")), Some(("2026-11-20".to_owned(), false)));
        // December 2026: 31 December + 15 days = 15 January 2027.
        assert_eq!(due(&periods[3], None), Some(("2027-01-15".to_owned(), false)));
        // No rule in force, or another obligation: no day.
        assert_eq!(due_date(MODULE_VERSION, &vat(), &class(None), &periods[0], &[]), None);
        let other = ObligationId("bd.other".to_owned());
        assert_eq!(due_date(MODULE_VERSION, &other, &class(None), &periods[0], &rule(payload)), None);
    }
}
