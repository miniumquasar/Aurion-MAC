//! The payment-basis release arithmetic and the statutory-period and return
//! interfaces of S11 (06 sections 5, 7.6 and 7.8). Pure integer arithmetic; no clock
//! and no input or output (INV-C09).

use aurion_money::RoundingMode;

use crate::tax::{CartRole, TaxError, round_ratio};

/// What has been released of one deferred amount when `allocated` of the document's
/// `gross` has been paid: `round(total x allocated / gross)` in the component's own
/// rounding mode (INV-S11). The last allocation (`allocated == gross`) releases
/// exactly `total`; a zero `allocated` releases nothing.
///
/// Errors: `Overflow`; `UnsupportedTreatment` for a zero or negative `gross`.
pub fn released_to_date(
    total: i64,
    allocated: i64,
    gross: i64,
    mode: RoundingMode,
) -> Result<i64, TaxError> {
    if gross <= 0 {
        return Err(TaxError::UnsupportedTreatment);
    }
    if allocated == gross {
        return Ok(total);
    }
    let numerator = i128::from(total)
        .checked_mul(i128::from(allocated))
        .ok_or(TaxError::Overflow)?;
    round_ratio(numerator, i128::from(gross), mode)
}

/// What one allocation (or un-allocation) releases: the difference between the amount
/// released to date after it and before it. An un-allocation gives the exact negative
/// difference (D-58).
pub fn release_step(
    total: i64,
    allocated_before: i64,
    allocated_after: i64,
    gross: i64,
    mode: RoundingMode,
) -> Result<i64, TaxError> {
    let after = released_to_date(total, allocated_after, gross, mode)?;
    let before = released_to_date(total, allocated_before, gross, mode)?;
    after.checked_sub(before).ok_or(TaxError::Overflow)
}

/// The state of a statutory period as the cartridge sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartPeriodState {
    Open,
    Prepared,
    Finalised,
}

/// A statutory period of one obligation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartPeriod {
    pub code: String,
    pub start: String,
    pub end: String,
    pub state: CartPeriodState,
}

/// The last day for the return of a statutory period, as a cartridge works it out from its
/// deadline data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartDueDate {
    /// The due day, `YYYY-MM-DD`.
    pub date: String,
    /// `false` when the cartridge has no public-holiday data: a holiday on `date` moves the
    /// real deadline on, and the reader must be told.
    pub holidays_applied: bool,
}

/// What caused the assignment (06 section 7.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeriodEvent {
    Document,
    Reversal,
    Release,
}

/// The facts `statutory_period_of` decides from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodFacts {
    pub event: PeriodEvent,
    /// The document's accounting `date`.
    pub date: String,
    /// The line's or release's tax reference date.
    pub reference_date: String,
    /// The day a bill was held, when known.
    pub received_date: Option<String>,
    /// The component's role.
    pub role: CartRole,
    /// Every period of the obligation, by start date.
    pub periods: Vec<CartPeriod>,
}

/// A total the month-end checklist watches: the bases of one component over the calendar
/// year, against an amount a dated rule holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnoverWatch {
    /// The checklist item id.
    pub item_id: String,
    /// The component whose bases are added up.
    pub component: String,
    /// The rule that holds the limit.
    pub rule_id: String,
    /// The key of the limit in the rule's payload.
    pub limit_key: String,
    /// The words shown with the figure.
    pub note: String,
}

/// The flag a cartridge puts on net tax routed from one Finalised period when it is above the
/// limit a dated rule holds (S17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutedWatch {
    /// The checklist item id.
    pub item_id: String,
    /// The rule that holds the limit.
    pub rule_id: String,
    /// The key of the limit in the rule's payload.
    pub limit_key: String,
    /// The words shown with the figure.
    pub note: String,
}

/// The period a component belongs to, and the period it came from when it was routed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodAssignment {
    pub period_code: String,
    /// The period of the reference date when it differs (a late document), else `None`.
    pub origin_code: Option<String>,
}

/// One line the cartridge adds to a return draft (a box with the marker `code`, or a
/// note), by `return_lines`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReturnLine {
    pub box_id: String,
    pub text: String,
}

/// One routed amount for the corrections annex: net tax that came from an earlier
/// period, with that period's end date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutedAmount {
    pub origin_end: String,
    pub net_tax_minor: i64,
}

/// One stored component of a statutory period, as a box marked `code` is given it (S29).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReturnComponent {
    /// The cartridge's name of the component, as a box selector reads it.
    pub name: Option<String>,
    pub role: CartRole,
    pub component_id: i64,
    pub base_minor: i64,
    pub tax_minor: i64,
    /// The rate it was computed at, as decimal text.
    pub rate: String,
}

/// One box a cartridge computes itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBox {
    pub box_id: String,
    pub label: String,
    pub value_minor: i64,
    /// Presented in whole units.
    pub whole_units: bool,
    /// The components it is made of, as positions in the slice given.
    pub parts: Vec<usize>,
}

/// A figure of a draft the month-end checklist shows for review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFigure {
    /// The checklist item id.
    pub item_id: String,
    pub note: String,
    pub value_minor: i64,
    /// Nothing to look at.
    pub pass: bool,
}

/// What a box marked `code` may read beside the components: the draft's period and the
/// vault's cartridge settings.
#[derive(Clone, Copy, Debug)]
pub struct DraftFacts<'a> {
    /// The first day of the statutory period.
    pub start: &'a str,
    /// Its last day.
    pub end: &'a str,
    pub configuration: &'a crate::ConfigurationValues,
    /// The positions, in the components given, of those of a credit note or of its reversal.
    pub credit_notes: &'a [usize],
}

/// What a box marked `code` adds to a return draft: arithmetic a selector cannot say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeBoxes {
    pub boxes: Vec<CodeBox>,
    /// Boxes this draft leaves out.
    pub omitted: Vec<String>,
    pub notes: Vec<String>,
    pub review: Option<ReviewFigure>,
}

/// `value` to the nearest whole `unit`, a half away from zero; `unit` is above zero.
#[must_use]
pub fn round_to_unit(value: i64, unit: i64) -> i64 {
    let rest = value % unit;
    let whole = value - rest;
    if rest.saturating_abs() >= unit - rest.saturating_abs() { whole.saturating_add(unit * rest.signum()) } else { whole }
}

/// The facts `return_lines` decides from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReturnFacts {
    /// The end date of the statutory period of the draft.
    pub period_end: String,
    /// Box 6 of this draft before correction, in minor units.
    pub box6_minor: i64,
    pub routed: Vec<RoutedAmount>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF_UP: RoundingMode = RoundingMode::HalfUp;

    /// INV-S11: SI-9 base 10000, tax 2000, gross 12000; receipts of 4000.
    #[test]
    fn inv_s11_the_release_numbers_of_the_invariant() {
        // (1) 4000 allocated: base 3333, tax 667.
        assert_eq!(release_step(10_000, 0, 4_000, 12_000, HALF_UP), Ok(3_333));
        assert_eq!(release_step(2_000, 0, 4_000, 12_000, HALF_UP), Ok(667));
        // (2) 8000 allocated: base 3334, tax 666.
        assert_eq!(
            release_step(10_000, 4_000, 8_000, 12_000, HALF_UP),
            Ok(3_334)
        );
        assert_eq!(release_step(2_000, 4_000, 8_000, 12_000, HALF_UP), Ok(666));
        // (3) un-allocation of the second: base -3334, tax -666.
        assert_eq!(
            release_step(10_000, 8_000, 4_000, 12_000, HALF_UP),
            Ok(-3_334)
        );
        assert_eq!(release_step(2_000, 8_000, 4_000, 12_000, HALF_UP), Ok(-666));
        // (5) 8000 again then (6) the last 4000: base 3333, tax 667.
        assert_eq!(
            release_step(10_000, 8_000, 12_000, 12_000, HALF_UP),
            Ok(3_333)
        );
        assert_eq!(release_step(2_000, 8_000, 12_000, 12_000, HALF_UP), Ok(667));
    }

    /// UK-G19: net 1000.00, VAT 200.00, gross 1200.00; receipt 780.00 then 420.00.
    #[test]
    fn uk_g19_a_part_payment_releases_its_share() {
        assert_eq!(
            release_step(20_000, 0, 78_000, 120_000, HALF_UP),
            Ok(13_000)
        );
        assert_eq!(
            release_step(100_000, 0, 78_000, 120_000, HALF_UP),
            Ok(65_000)
        );
        assert_eq!(
            release_step(20_000, 78_000, 120_000, 120_000, HALF_UP),
            Ok(7_000)
        );
        assert_eq!(
            release_step(100_000, 78_000, 120_000, 120_000, HALF_UP),
            Ok(35_000)
        );
    }

    /// UK-G20: invoice C standard 2000.00 and zero 1000.00, VAT 400.00, gross 3400.00;
    /// 1530.00 allocated (45 percent).
    #[test]
    fn uk_g20_each_component_releases_its_own_share() {
        assert_eq!(
            released_to_date(40_000, 153_000, 340_000, HALF_UP),
            Ok(18_000)
        );
        assert_eq!(
            released_to_date(200_000, 153_000, 340_000, HALF_UP),
            Ok(90_000)
        );
        assert_eq!(
            released_to_date(100_000, 153_000, 340_000, HALF_UP),
            Ok(45_000)
        );
    }

    #[test]
    fn a_half_unit_rounds_away_from_zero() {
        for (value, rounded) in [(0, 0), (149, 100), (150, 200), (-149, -100), (-150, -200), (70_000, 70_000)] {
            assert_eq!(round_to_unit(value, 100), rounded, "{value}");
        }
    }

    #[test]
    fn the_last_allocation_releases_the_exact_remainder_and_a_bad_gross_is_refused() {
        assert_eq!(released_to_date(7, 12, 12, HALF_UP), Ok(7));
        assert_eq!(released_to_date(7, 0, 12, HALF_UP), Ok(0));
        assert_eq!(
            released_to_date(7, 1, 0, HALF_UP),
            Err(TaxError::UnsupportedTreatment)
        );
    }
}
