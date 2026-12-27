//! The calendar of the CA3 return and the day shown as its due day.
//!
//! The return period is the calendar month, or the calendar quarter (CGI art. 287-2; CIBS
//! art. D161-27; research FR-U05). Which of the two applies is the Owner's flag
//! `fr.ca3_periodicity`: the law's tests on prior-year tax and turnover are attested, not
//! computed.

use aurion_cartridge_api::tax::{date_from_days, days_from_date};
use aurion_cartridge_api::{
    CartDueDate, CartPeriod, CartPeriodState, ConfigurationValues, ObligationId, ResolvedRule,
    TaxError,
};

use super::MODULE_VERSION;
use crate::{CA3, CA3_DUE};

/// The first day of the month `index` (`year * 12 + month - 1`).
fn first_day(index: i64) -> String {
    format!("{:04}-{:02}-01", index.div_euclid(12), index.rem_euclid(12) + 1)
}

/// `statutory_calendar` for `fr.ca3`: the periods that end in the year of `date` and in the
/// years either side, each named by the month it ends in. No periodicity set refuses
/// (`NoStatutoryPeriod`): the Owner chooses first.
pub fn periods(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    if module_version != MODULE_VERSION || obligation.0 != CA3 {
        return Err(TaxError::UnsupportedTreatment);
    }
    days_from_date(date).ok_or(TaxError::UnsupportedTreatment)?;
    let year: i64 = date
        .get(0..4)
        .and_then(|text| text.parse().ok())
        .ok_or(TaxError::UnsupportedTreatment)?;
    let months = match configuration.0.get("fr.ca3_periodicity").map(String::as_str) {
        Some("monthly") => 1,
        Some("quarterly") => 3,
        _ => return Err(TaxError::NoStatutoryPeriod),
    };
    let first = (year - 1) * 12;
    (0..36 / months)
        .map(|step| {
            let end = first + step * months + months - 1;
            // The last day of a month is the day before the first of the next.
            let last = days_from_date(&first_day(end + 1)).ok_or(TaxError::UnsupportedTreatment)? - 1;
            Ok(CartPeriod {
                code: format!("{:04}-{:02}", end.div_euclid(12), end.rem_euclid(12) + 1),
                start: first_day(end - (months - 1)),
                end: date_from_days(last),
                state: CartPeriodState::Open,
            })
        })
        .collect()
}

/// A whole number of a payload, written `"key":15` or `"key": 15`.
fn number(payload: &str, key: &str) -> Option<i64> {
    let rest = payload.split(&format!("\"{key}\"")).nth(1)?;
    let digits: String = rest
        .trim_start_matches([':', ' '])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The day shown for the CA3 of `period`: the earliest day of the range of the month after
/// the period (CIBS art. A161-28, A161-29), moved off a Saturday or Sunday to the next
/// working day (art. A161-7). The numbers are data of `fr.ca3.due`; with no version of it in
/// force there is no day. The pack holds no public holidays, so `holidays_applied` is false
/// and the reader is told.
///
/// shortcut: the legal day runs from the 15th to the 24th by place of filing, legal form and
/// surname or SIREN, and is the 24th with import VAT; the vault holds none of these, so the
/// earliest day is shown (never later than the legal day). Upgrade when the Owner decides
/// whether the vault collects them (research FR-U05, decision D5).
pub fn due_date(
    module_version: u64,
    obligation: &ObligationId,
    period: &CartPeriod,
    rules: &[ResolvedRule],
) -> Option<CartDueDate> {
    if module_version != MODULE_VERSION || obligation.0 != CA3 {
        return None;
    }
    let payload = &rules.iter().find(|rule| rule.rule_id == CA3_DUE)?.payload;
    let year: i64 = period.end.get(0..4)?.parse().ok()?;
    let month: i64 = period.end.get(5..7)?.parse().ok()?;
    // `year * 12 + month` is the index of the month after the period's last month.
    let days = days_from_date(&first_day(year * 12 + month))? + number(payload, "earliest_day")? - 1;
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

    fn ca3() -> ObligationId {
        ObligationId(CA3.to_owned())
    }

    fn configured(periodicity: &str) -> ConfigurationValues {
        ConfigurationValues(
            [("fr.ca3_periodicity".to_owned(), periodicity.to_owned())]
                .into_iter()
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

    /// The due-day rule as the pack file writes it.
    fn rule() -> Vec<ResolvedRule> {
        vec![ResolvedRule {
            rule_id: CA3_DUE.to_owned(),
            version_id: "fr/1/fr.ca3.due/V1".to_owned(),
            payload: r#"{"earliest_day": 15, "latest_day": 24, "import_day": 24}"#.to_owned(),
        }]
    }

    fn due(end: &str) -> Option<String> {
        due_date(1, &ca3(), &period("2027-01-01", end), &rule()).map(|due| due.date)
    }

    #[test]
    fn months_are_calendar_months_and_quarters_calendar_quarters() {
        let months = periods(1, &ca3(), &configured("monthly"), "2027-06-15").expect("periods");
        assert_eq!(months.len(), 36);
        assert_eq!(months[0], period("2026-01-01", "2026-01-31"));
        assert_eq!(months[13], period("2027-02-01", "2027-02-28"));
        assert_eq!(months[25], period("2028-02-01", "2028-02-29"));
        assert_eq!(months[35], period("2028-12-01", "2028-12-31"));
        let quarters = periods(1, &ca3(), &configured("quarterly"), "2027-06-15").expect("periods");
        assert_eq!(quarters.len(), 12);
        assert_eq!(quarters[4], period("2027-01-01", "2027-03-31"));
        assert_eq!(quarters[7], period("2027-10-01", "2027-12-31"));
    }

    #[test]
    fn no_periodicity_refuses_and_other_obligations_are_not_served() {
        let none = ConfigurationValues(Default::default());
        assert_eq!(periods(1, &ca3(), &none, "2027-06-15"), Err(TaxError::NoStatutoryPeriod));
        assert_eq!(periods(1, &ca3(), &configured("yearly"), "2027-06-15"), Err(TaxError::NoStatutoryPeriod));
        assert_eq!(
            periods(1, &ObligationId("recap".to_owned()), &configured("monthly"), "2027-06-15"),
            Err(TaxError::UnsupportedTreatment)
        );
        assert_eq!(periods(2, &ca3(), &configured("monthly"), "2027-06-15"), Err(TaxError::UnsupportedTreatment));
        assert_eq!(periods(1, &ca3(), &configured("monthly"), "2027-6-15"), Err(TaxError::UnsupportedTreatment));
    }

    /// Worked from the 2027 calendar: 1 January 2027 is a Friday.
    #[test]
    fn the_day_shown_is_the_fifteenth_of_the_next_month_or_the_next_working_day() {
        // 15 February 2027 is a Monday.
        assert_eq!(due("2027-01-31").as_deref(), Some("2027-02-15"));
        // 15 May 2027 is a Saturday: Monday the 17th.
        assert_eq!(due("2027-04-30").as_deref(), Some("2027-05-17"));
        // 15 August 2027 is a Sunday: Monday the 16th.
        assert_eq!(due("2027-07-31").as_deref(), Some("2027-08-16"));
        // 15 January 2028 is a Saturday: Monday the 17th.
        assert_eq!(due("2027-12-31").as_deref(), Some("2028-01-17"));
        // A quarter that ends in March is shown in April: 15 April 2027 is a Thursday.
        assert_eq!(due("2027-03-31").as_deref(), Some("2027-04-15"));
    }

    #[test]
    fn no_due_rule_in_force_gives_no_day_and_holidays_are_not_applied() {
        let january = period("2027-01-01", "2027-01-31");
        assert_eq!(due_date(1, &ca3(), &january, &[]), None);
        assert_eq!(due_date(1, &ObligationId("recap".to_owned()), &january, &rule()), None);
        assert_eq!(due_date(2, &ca3(), &january, &rule()), None);
        let due = due_date(1, &ca3(), &january, &rule()).expect("a day");
        assert!(!due.holidays_applied);
    }
}
