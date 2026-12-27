//! The calendar of the GSTR-3B return and the day it is due.
//!
//! The return is furnished for each month, or part of one (CGST Rules r.61(1)); the periods
//! run from the day the registration starts, the Owner's key `in.gst.reg_from`.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDueDate, CartPeriod, CartPeriodState, ConfigurationValues, ObligationId, ResolvedRule,
    TaxError,
};

use crate::{GSTR3B, GSTR3B_DUE, MODULE_VERSION};

/// The first day of the month `index` (`year * 12 + month - 1`).
fn first_day(index: i64) -> String {
    format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1)
}

/// `statutory_calendar` for `in.gstr3b`: the months of the year of `date` and of the years
/// either side, each named by its month, from the day the registration starts. The month
/// that day falls in is a part month; earlier months have no period. No start day set
/// refuses (`NoStatutoryPeriod`): the Owner enters it first.
pub fn periods(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    if module_version != MODULE_VERSION || obligation.0 != GSTR3B {
        return Err(TaxError::UnsupportedTreatment);
    }
    days_from_date(date).ok_or(TaxError::UnsupportedTreatment)?;
    let year: i64 = date
        .get(0..4)
        .and_then(|text| text.parse().ok())
        .ok_or(TaxError::UnsupportedTreatment)?;
    let from = configuration
        .0
        .get("in.gst.reg_from")
        .filter(|day| crate::is_date(day))
        .ok_or(TaxError::NoStatutoryPeriod)?;
    let mut periods = Vec::new();
    for month in (year - 1) * 12..(year + 2) * 12 {
        // The last day of a month is the day before the first of the next.
        let last = days_from_date(&first_day(month + 1)).ok_or(TaxError::UnsupportedTreatment)? - 1;
        let end = date_from_days(last);
        if end < *from {
            continue;
        }
        let start = first_day(month);
        periods.push(CartPeriod {
            code: start[..7].to_owned(),
            start: if start < *from { from.clone() } else { start },
            end,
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

/// The last day for the GSTR-3B of `period`: the day of the following month that
/// `in.gst.3b.due` gives, the twentieth unless a notification extended that one period
/// (CGST Rules r.61(1)(i)). The host resolves the rule on the period's last day; with no
/// version in force there is no day. No text read moves the day off a Saturday, Sunday or
/// public holiday, so none is applied and the reader is told.
pub fn due_date(
    module_version: u64,
    obligation: &ObligationId,
    period: &CartPeriod,
    rules: &[ResolvedRule],
) -> Option<CartDueDate> {
    if module_version != MODULE_VERSION || obligation.0 != GSTR3B {
        return None;
    }
    let payload = &rules.iter().find(|rule| rule.rule_id == GSTR3B_DUE)?.payload;
    let year: i64 = period.end.get(0..4)?.parse().ok()?;
    let month: i64 = period.end.get(5..7)?.parse().ok()?;
    // `year * 12 + month` is the index of the month after the period's month.
    let days = days_from_date(&first_day(year * 12 + month))? + number(payload, "day_of_next_month")? - 1;
    Some(CartDueDate {
        date: date_from_days(days),
        holidays_applied: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gstr3b() -> ObligationId {
        ObligationId(GSTR3B.to_owned())
    }

    fn registered(from: &str) -> ConfigurationValues {
        ConfigurationValues([("in.gst.reg_from".to_owned(), from.to_owned())].into_iter().collect())
    }

    fn period(code: &str, start: &str, end: &str) -> CartPeriod {
        CartPeriod {
            code: code.to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            state: CartPeriodState::Open,
        }
    }

    fn due(end: &str, day: i64) -> Option<String> {
        let rules = [ResolvedRule {
            rule_id: GSTR3B_DUE.to_owned(),
            version_id: "in/1/in.gst.3b.due/V1".to_owned(),
            payload: format!(r#"{{"day_of_next_month": {day}}}"#),
        }];
        due_date(1, &gstr3b(), &period(&end[..7], &format!("{}-01", &end[..7]), end), &rules).map(|due| due.date)
    }

    #[test]
    fn the_periods_are_months_from_the_day_the_registration_starts() {
        let periods = periods(1, &gstr3b(), &registered("2017-07-01"), "2026-06-15").expect("periods");
        assert_eq!(periods.len(), 36);
        assert_eq!(periods[0], period("2025-01", "2025-01-01", "2025-01-31"));
        assert_eq!(periods[15], period("2026-04", "2026-04-01", "2026-04-30"));
        assert_eq!(periods[35], period("2027-12", "2027-12-01", "2027-12-31"));
        // A registration that starts inside a month: that month is a part month, and the
        // months before it have no period. February 2028 has 29 days.
        let late = super::periods(1, &gstr3b(), &registered("2026-11-10"), "2027-03-31").expect("periods");
        assert_eq!(late.len(), 26);
        assert_eq!(late[0], period("2026-11", "2026-11-10", "2026-11-30"));
        assert_eq!(late[15], period("2028-02", "2028-02-01", "2028-02-29"));
        let none = super::periods(1, &gstr3b(), &registered("2029-01-01"), "2027-03-31").expect("periods");
        assert!(none.is_empty());
    }

    #[test]
    fn no_start_day_another_obligation_and_another_module_are_refused() {
        let unset = ConfigurationValues(Default::default());
        assert_eq!(periods(1, &gstr3b(), &unset, "2026-06-15"), Err(TaxError::NoStatutoryPeriod));
        assert_eq!(periods(1, &gstr3b(), &registered("soon"), "2026-06-15"), Err(TaxError::NoStatutoryPeriod));
        let other = ObligationId("in.gstr1".to_owned());
        assert_eq!(periods(1, &other, &registered("2017-07-01"), "2026-06-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(2, &gstr3b(), &registered("2017-07-01"), "2026-06-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(1, &gstr3b(), &registered("2026-02-30"), "2026-06-15"), Err(TaxError::NoStatutoryPeriod));
    }

    #[test]
    fn the_due_day_is_the_day_of_the_next_month_the_rule_gives() {
        // IN-G04: the April 2026 period is due on 2026-05-20.
        assert_eq!(due("2026-04-30", 20).as_deref(), Some("2026-05-20"));
        // The two notified extensions: 25 October 2025 and 21 April 2026.
        assert_eq!(due("2025-09-30", 25).as_deref(), Some("2025-10-25"));
        assert_eq!(due("2026-03-31", 21).as_deref(), Some("2026-04-21"));
        // December runs into the next year; a Sunday (2026-09-20) is not moved.
        assert_eq!(due("2026-12-31", 20).as_deref(), Some("2027-01-20"));
        assert_eq!(due("2026-08-31", 20).as_deref(), Some("2026-09-20"));
        let april = period("2026-04", "2026-04-01", "2026-04-30");
        assert_eq!(due_date(1, &gstr3b(), &april, &[]), None);
        assert_eq!(due_date(2, &gstr3b(), &april, &[]), None);
    }
}
