//! The calendar of the advance return (UStVA) and the day it is due.
//!
//! The return period is the calendar quarter, or the calendar month
//! [01 §7.7 #50 s.18(2) S.1-2]; a fiscal year that is not the calendar year does not move it
//! (research DE-U02). Which of the two applies is the Owner's flag `de.ustva_frequency`: the
//! law's tests on prior-year tax are attested, not computed.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDueDate, CartPeriod, CartPeriodState, ConfigurationValues, ObligationId, ResolvedRule,
    TaxError,
};

use super::MODULE_VERSION;
use crate::{USTVA, USTVA_DUE};

/// The first day of the month `index` (`year * 12 + month - 1`).
fn first_day(index: i64) -> String {
    format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1)
}

/// The last day of the month `index`: the day before the first of the next month.
fn last_day(index: i64) -> Option<String> {
    Some(date_from_days(days_from_date(&first_day(index + 1))? - 1))
}

/// `statutory_calendar` for `de.ustva`: the periods that end in the year of `date` and in
/// the years either side, as the other cartridges give them, each named by the month it ends
/// in. `exempt` has no period. No frequency set refuses (`NoStatutoryPeriod`): the Owner
/// chooses first.
pub fn periods(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    if module_version != MODULE_VERSION || obligation.0 != USTVA {
        return Err(TaxError::UnsupportedTreatment);
    }
    days_from_date(date).ok_or(TaxError::UnsupportedTreatment)?;
    let year: i64 = date
        .get(0..4)
        .and_then(|text| text.parse().ok())
        .ok_or(TaxError::UnsupportedTreatment)?;
    let months = match configuration.0.get("de.ustva_frequency").map(String::as_str) {
        Some("monthly") => 1,
        Some("quarterly") => 3,
        Some("exempt") => return Ok(Vec::new()),
        _ => return Err(TaxError::NoStatutoryPeriod),
    };
    let first = (year - 1) * 12;
    (0..36 / months)
        .map(|step| {
            let end = first + step * months + months - 1;
            Ok(CartPeriod {
                code: format!("{:04}-{:02}", end.div_euclid(12), end.rem_euclid(12) + 1),
                start: first_day(end - (months - 1)),
                end: last_day(end).ok_or(TaxError::UnsupportedTreatment)?,
                state: CartPeriodState::Open,
            })
        })
        .collect()
}

/// A whole number of a payload, written `"key":10` or `"key": 10`.
fn number(payload: &str, key: &str) -> Option<i64> {
    let rest = payload.split(&format!("\"{key}\"")).nth(1)?;
    let digits: String = rest
        .trim_start_matches([':', ' '])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The same day `months` months on, or the last day of a shorter month.
fn months_later(date: &str, months: i64) -> Option<String> {
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    let day: i64 = date.get(8..10)?.parse().ok()?;
    let index = year * 12 + month - 1 + months;
    let last: i64 = last_day(index)?.get(8..10)?.parse().ok()?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        index.div_euclid(12),
        index.rem_euclid(12) + 1,
        day.min(last)
    ))
}

/// The last day for the advance return of `period`: the 10th day after its end
/// [01 §7.7 #50 s.18(1) S.1], one month later with the standing extension
/// [01 §7.7 #60 s.46 S.1], and off a Saturday or Sunday to the next working day (AO
/// s.108(3), research DE-U03). The two numbers are data of `de.ustva.due`; with no version of
/// it in force there is no day. The pack holds no public holidays (they differ by Land), so
/// `holidays_applied` is false and the reader is told.
pub fn due_date(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    period: &CartPeriod,
    rules: &[ResolvedRule],
) -> Option<CartDueDate> {
    if module_version != MODULE_VERSION || obligation.0 != USTVA {
        return None;
    }
    let payload = &rules.iter().find(|rule| rule.rule_id == USTVA_DUE)?.payload;
    let end = days_from_date(&period.end)?;
    let mut due = date_from_days(end + number(payload, "day_after_period_end")?);
    if configuration.0.get("de.standing_extension").map(String::as_str) == Some("true") {
        due = months_later(&due, number(payload, "standing_extension_months")?)?;
    }
    let days = days_from_date(&due)?;
    // 1970-01-01 was a Thursday, so 0 is a Monday, 5 a Saturday and 6 a Sunday.
    let working_day = match (days + 3).rem_euclid(7) {
        5 => days + 2,
        6 => days + 1,
        _ => days,
    };
    Some(CartDueDate {
        date: date_from_days(working_day),
        holidays_applied: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ustva() -> ObligationId {
        ObligationId(USTVA.to_owned())
    }

    fn configured(pairs: &[(&str, &str)]) -> ConfigurationValues {
        ConfigurationValues(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    fn period(start: &str, end: &str) -> CartPeriod {
        CartPeriod {
            code: end[..7].to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            state: CartPeriodState::Open,
        }
    }

    /// The deadline rule as the vault stores it.
    fn rule() -> Vec<ResolvedRule> {
        vec![ResolvedRule {
            rule_id: USTVA_DUE.to_owned(),
            version_id: "de/1/de.ustva.due/V1".to_owned(),
            payload: r#"{"day_after_period_end":10,"standing_extension_months":1}"#.to_owned(),
        }]
    }

    fn due(end: &str, extension: bool) -> Option<String> {
        let configuration = configured(&[("de.standing_extension", if extension { "true" } else { "false" })]);
        due_date(1, &ustva(), &configuration, &period("2027-01-01", end), &rule()).map(|due| due.date)
    }

    #[test]
    fn months_are_calendar_months_and_february_follows_the_leap_year() {
        let periods = periods(1, &ustva(), &configured(&[("de.ustva_frequency", "monthly")]), "2027-06-15").expect("periods");
        assert_eq!(periods.len(), 36);
        assert_eq!(periods[0], period("2026-01-01", "2026-01-31"));
        assert_eq!(periods[13], period("2027-02-01", "2027-02-28"));
        assert_eq!(periods[25], period("2028-02-01", "2028-02-29"));
        assert_eq!(periods[35], period("2028-12-01", "2028-12-31"));
    }

    #[test]
    fn quarters_are_calendar_quarters_named_by_their_last_month() {
        let periods = periods(1, &ustva(), &configured(&[("de.ustva_frequency", "quarterly")]), "2027-06-15").expect("periods");
        assert_eq!(periods.len(), 12);
        assert_eq!(periods[4], period("2027-01-01", "2027-03-31"));
        assert_eq!(periods[5], period("2027-04-01", "2027-06-30"));
        assert_eq!(periods[6], period("2027-07-01", "2027-09-30"));
        assert_eq!(periods[7], period("2027-10-01", "2027-12-31"));
    }

    #[test]
    fn exempt_has_no_period_and_no_frequency_refuses() {
        assert_eq!(periods(1, &ustva(), &configured(&[("de.ustva_frequency", "exempt")]), "2027-06-15"), Ok(Vec::new()));
        assert_eq!(periods(1, &ustva(), &configured(&[]), "2027-06-15"), Err(TaxError::NoStatutoryPeriod));
        assert_eq!(
            periods(1, &ObligationId("recap".to_owned()), &configured(&[("de.ustva_frequency", "monthly")]), "2027-06-15"),
            Err(TaxError::UnsupportedTreatment)
        );
        assert_eq!(periods(2, &ustva(), &configured(&[("de.ustva_frequency", "monthly")]), "2027-06-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(1, &ustva(), &configured(&[("de.ustva_frequency", "monthly")]), "2027-6-15"), Err(TaxError::UnsupportedTreatment));
    }

    /// Worked from the 2027 calendar: 1 January 2027 is a Friday.
    #[test]
    fn the_return_is_due_on_the_tenth_day_after_the_period_or_the_next_working_day() {
        // 10 February 2027 is a Wednesday.
        assert_eq!(due("2027-01-31", false).as_deref(), Some("2027-02-10"));
        // 10 January 2027 is a Sunday: Monday the 11th.
        assert_eq!(due("2026-12-31", false).as_deref(), Some("2027-01-11"));
        // 10 April 2027 is a Saturday: Monday the 12th.
        assert_eq!(due("2027-03-31", false).as_deref(), Some("2027-04-12"));
        // 10 October 2027 is a Sunday: Monday the 11th.
        assert_eq!(due("2027-09-30", false).as_deref(), Some("2027-10-11"));
        // 10 January 2028 is a Monday.
        assert_eq!(due("2027-12-31", false).as_deref(), Some("2028-01-10"));
    }

    #[test]
    fn the_standing_extension_gives_one_month_more_before_the_weekend_rule() {
        // 10 March 2027 is a Wednesday.
        assert_eq!(due("2027-01-31", true).as_deref(), Some("2027-03-10"));
        // The 10th of January is a Sunday, but the extended day is 10 February, a Wednesday:
        // the month is counted from the 10th, not from the moved day.
        assert_eq!(due("2026-12-31", true).as_deref(), Some("2027-02-10"));
        // 10 May 2027 is a Monday (10 April was a Saturday).
        assert_eq!(due("2027-03-31", true).as_deref(), Some("2027-05-10"));
        // 10 July 2027 is a Saturday: Monday the 12th.
        assert_eq!(due("2027-05-31", true).as_deref(), Some("2027-07-12"));
    }

    #[test]
    fn no_deadline_rule_in_force_gives_no_day_and_holidays_are_not_applied() {
        let configuration = configured(&[]);
        let january = period("2027-01-01", "2027-01-31");
        assert_eq!(due_date(1, &ustva(), &configuration, &january, &[]), None);
        assert_eq!(due_date(1, &ObligationId("recap".to_owned()), &configuration, &january, &rule()), None);
        let due = due_date(1, &ustva(), &configuration, &january, &rule()).expect("a day");
        assert!(!due.holidays_applied);
        // The payload as the pack file writes it, with a space after the colon.
        let spaced = vec![ResolvedRule {
            payload: r#"{"day_after_period_end": 10, "standing_extension_months": 1}"#.to_owned(),
            ..rule().remove(0)
        }];
        assert_eq!(due_date(1, &ustva(), &configuration, &january, &spaced), Some(due));
    }

    #[test]
    fn a_month_later_ends_on_the_last_day_of_a_shorter_month() {
        assert_eq!(months_later("2027-01-31", 1).as_deref(), Some("2027-02-28"));
        assert_eq!(months_later("2027-12-10", 1).as_deref(), Some("2028-01-10"));
        assert_eq!(months_later("2028-01-31", 1).as_deref(), Some("2028-02-29"));
    }
}
