//! `l6.treasury.treasury_position`: the cash, the undrawn borrowing facilities and the covenant
//! tests as at a date. The facilities and covenants are the records L5 keeps; cash is the ledger's
//! cash as the cash flow statement places it; the covenants test the ratios of the twelve months to
//! the date. Money is summed in whole minor units and never rounded; nothing is written.

use std::str::FromStr;

use aurion_l1_ledger::{Date, LedgerConnection, LedgerError};
use aurion_l2_subledger::documents::money_text;
use aurion_l4_practice::commands::CommandError;
use aurion_l5_review::matcher::{
    CovenantComparison, CovenantRecord, FacilityRecord, TreasuryRecords, stored_treasury,
};
use aurion_money::{Money, MoneyText, add, sub};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::cash_flow::cash_at;
use crate::ratios::{RatioReport, compute_ratios};

/// `treasury_position`: the date of the position, `YYYY-MM-DD`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TreasuryPositionArgs {
    /// The date.
    pub as_at: String,
}

/// Where a facility stands at the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum FacilityStatus {
    /// It matures more than twelve months after the date.
    Open,
    /// It matures within twelve months of the date.
    Maturing,
    /// It matured before the date.
    Matured,
    /// It is switched off.
    Off,
}

/// The outcome of a covenant test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CovenantVerdict {
    /// The ratio is on the right side of the threshold.
    Pass,
    /// It is not.
    Breach,
    /// The ratio has no value.
    CannotBeTested,
    /// The covenant is switched off.
    Off,
}

/// One facility in the position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FacilityLine {
    /// The facility as recorded.
    pub facility: FacilityRecord,
    /// The limit less what is drawn when open or maturing, else nil.
    pub headroom: String,
    /// Where it stands.
    pub status: FacilityStatus,
}

/// One covenant in the position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CovenantLine {
    /// The covenant as recorded.
    pub covenant: CovenantRecord,
    /// The name of its ratio.
    pub ratio_name: String,
    /// The ratio as the Ratios screen shows it, when it has a value.
    pub value: Option<String>,
    /// How far the value is on the right side of the threshold; below nil when not. Tested only.
    pub headroom: Option<String>,
    /// The outcome.
    pub verdict: CovenantVerdict,
    /// Why it cannot be tested: `UnknownRatio`, `MissingClass` or `ZeroDenominator`.
    pub reason: Option<String>,
}

/// The answer of `treasury_position`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreasuryPosition {
    /// The date.
    pub as_at: String,
    /// The base currency.
    pub currency: String,
    /// Cash at the end of the date.
    pub cash: String,
    /// The undrawn headroom of the open and maturing facilities.
    pub headroom: String,
    /// Cash plus headroom.
    pub liquidity: String,
    /// How many facilities mature within twelve months.
    pub maturing: u32,
    /// How many covenants are in breach.
    pub breaches: u32,
    /// The facilities, in id order.
    pub facilities: Vec<FacilityLine>,
    /// The covenants, in id order.
    pub covenants: Vec<CovenantLine>,
    /// The ratios of the twelve months to the date.
    pub ratios: RatioReport,
}

/// The same day `years` later (or earlier); 29 February becomes 28 February.
pub(crate) fn years_on(date: Date, years: i32) -> Option<Date> {
    let year = date.year().checked_add(years)?;
    Date::from_ymd(year, date.month(), date.day())
        .or_else(|| Date::from_ymd(year, date.month(), date.day().checked_sub(1)?))
}

/// The first day of the twelve months that end on `as_at`: the day after it, a year earlier,
/// with 29 February rolled on to 1 March so the window is never a day too long.
pub(crate) fn start_of_year_to(as_at: Date) -> Option<Date> {
    let next = as_at.add_days(1)?;
    let year = next.year().checked_sub(1)?;
    Date::from_ymd(year, next.month(), next.day()).or_else(|| Date::from_ymd(year, 3, 1))
}

fn shape<T>(_: T) -> LedgerError {
    LedgerError::ShapeInvalid
}

pub(crate) fn status_of(
    facility: &FacilityRecord,
    as_at: Date,
    horizon: Date,
) -> Result<FacilityStatus, LedgerError> {
    let maturity: Date = facility.maturity.parse().map_err(shape)?;
    Ok(if !facility.enabled {
        FacilityStatus::Off
    } else if maturity < as_at {
        FacilityStatus::Matured
    } else if maturity <= horizon {
        FacilityStatus::Maturing
    } else {
        FacilityStatus::Open
    })
}

fn covenant_line(
    covenant: CovenantRecord,
    ratios: &RatioReport,
) -> Result<CovenantLine, LedgerError> {
    let line = ratios
        .ratios
        .iter()
        .find(|line| line.id == covenant.ratio_id);
    let ratio_name = line.map_or_else(|| covenant.ratio_id.clone(), |line| line.name.clone());
    let value = line.and_then(|line| line.display.clone());
    let (verdict, headroom, reason) = match (covenant.enabled, line, &value) {
        (false, _, _) => (CovenantVerdict::Off, None, None),
        (true, None, _) => (
            CovenantVerdict::CannotBeTested,
            None,
            Some("UnknownRatio".to_owned()),
        ),
        (true, Some(line), None) => (CovenantVerdict::CannotBeTested, None, line.error.clone()),
        (true, Some(_), Some(shown)) => {
            let shown = Decimal::from_str(shown).map_err(shape)?;
            let threshold = Decimal::from_str(&covenant.threshold).map_err(shape)?;
            let margin = match covenant.comparison {
                CovenantComparison::AtLeast => shown.checked_sub(threshold),
                CovenantComparison::AtMost => threshold.checked_sub(shown),
            }
            .ok_or(LedgerError::ShapeInvalid)?;
            let verdict = if margin < Decimal::ZERO {
                CovenantVerdict::Breach
            } else {
                CovenantVerdict::Pass
            };
            (verdict, Some(format!("{margin:.2}")), None)
        }
    };
    Ok(CovenantLine {
        covenant,
        ratio_name,
        value,
        headroom,
        verdict,
        reason,
    })
}

fn assemble(
    as_at: Date,
    cash: Money,
    records: TreasuryRecords,
    ratios: RatioReport,
) -> Result<TreasuryPosition, LedgerError> {
    let text = |amount: Money| money_text(amount).text;
    let amount = |typed: &str| {
        aurion_money::parse(&MoneyText {
            text: typed.to_owned(),
            currency: cash.currency.alpha3().to_owned(),
        })
    };
    let zero = Money {
        minor: 0,
        currency: cash.currency,
    };
    let horizon = years_on(as_at, 1).ok_or(LedgerError::ShapeInvalid)?;
    let mut headroom = zero;
    let mut maturing = 0;
    let mut facilities = Vec::with_capacity(records.facilities.len());
    for facility in records.facilities {
        let status = status_of(&facility, as_at, horizon)?;
        let room = match status {
            FacilityStatus::Open | FacilityStatus::Maturing => {
                sub(amount(&facility.limit)?, amount(&facility.drawn)?)?
            }
            FacilityStatus::Matured | FacilityStatus::Off => zero,
        };
        headroom = add(headroom, room)?;
        if status == FacilityStatus::Maturing {
            maturing += 1;
        }
        facilities.push(FacilityLine {
            facility,
            headroom: text(room),
            status,
        });
    }
    let covenants = records
        .covenants
        .into_iter()
        .map(|covenant| covenant_line(covenant, &ratios))
        .collect::<Result<Vec<_>, _>>()?;
    let breaches = covenants
        .iter()
        .filter(|line| line.verdict == CovenantVerdict::Breach)
        .count();
    Ok(TreasuryPosition {
        as_at: as_at.to_string(),
        currency: cash.currency.alpha3().to_owned(),
        cash: text(cash),
        headroom: text(headroom),
        liquidity: text(add(cash, headroom)?),
        maturing,
        breaches: u32::try_from(breaches).map_err(shape)?,
        facilities,
        covenants,
        ratios,
    })
}

/// `l6.treasury.treasury_position` as at `as_at`. Writes nothing.
///
/// # Errors
/// `Other` with the code of the kernel error that refused a query or a sum.
pub fn treasury_position(
    ledger: &LedgerConnection,
    as_at: Date,
) -> Result<TreasuryPosition, CommandError> {
    let other = |code: String| CommandError::Other(code);
    let records = stored_treasury(ledger).map_err(|error| other(error.code()))?;
    let cash = cash_at(ledger, as_at).map_err(|error| other(error.code().to_owned()))?;
    let from = start_of_year_to(as_at).ok_or(CommandError::ShapeInvalid)?;
    let ratios = compute_ratios(ledger, from, as_at).map_err(|error| other(error.code()))?;
    assemble(as_at, cash, records, ratios).map_err(|error| other(error.code().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ratios::RatioLine;

    fn day(text: &str) -> Date {
        text.parse().expect("a date")
    }

    fn facility(limit: &str, drawn: &str, maturity: &str, enabled: bool) -> FacilityRecord {
        FacilityRecord {
            facility_id: "1".to_owned(),
            name: "Loan".to_owned(),
            lender: "Bank".to_owned(),
            limit: limit.to_owned(),
            drawn: drawn.to_owned(),
            drawn_as_at: "2030-06-01".to_owned(),
            interest_rate: "5.00".to_owned(),
            maturity: maturity.to_owned(),
            enabled,
            version: 1,
            saved_at: String::new(),
        }
    }

    fn covenant(
        ratio_id: &str,
        comparison: CovenantComparison,
        threshold: &str,
        enabled: bool,
    ) -> CovenantRecord {
        CovenantRecord {
            covenant_id: "1".to_owned(),
            name: "Test".to_owned(),
            ratio_id: ratio_id.to_owned(),
            comparison,
            threshold: threshold.to_owned(),
            enabled,
            version: 1,
            saved_at: String::new(),
        }
    }

    fn ratio(id: &str, display: Option<&str>, error: Option<&str>) -> RatioLine {
        RatioLine {
            id: id.to_owned(),
            name: id.to_owned(),
            outcome: if display.is_some() {
                "value"
            } else {
                "refused"
            }
            .to_owned(),
            value: display.map(str::to_owned),
            display: display.map(str::to_owned),
            numerator: None,
            denominator: None,
            sentence: None,
            error: error.map(str::to_owned),
            classes: Vec::new(),
            sources: Vec::new(),
        }
    }

    #[test]
    fn treasury_position_figures() {
        use CovenantComparison::{AtLeast, AtMost};
        let records = TreasuryRecords {
            facilities: vec![
                facility("5000.00", "2000.00", "2031-06-30", true),
                facility("1000.00", "0.00", "2032-01-01", true),
                facility("1000.00", "0.00", "2030-06-29", true),
                facility("1000.00", "0.00", "2035-01-01", false),
            ],
            covenants: vec![
                covenant("current_ratio", AtLeast, "1.50", true),
                covenant("current_ratio", AtLeast, "1.60", true),
                covenant("debt_to_equity", AtMost, "2.00", true),
                covenant("quick_ratio", AtLeast, "1.00", true),
                covenant("current_ratio", AtLeast, "9.00", false),
            ],
        };
        let ratios = RatioReport {
            from: "2029-07-01".to_owned(),
            to: "2030-06-30".to_owned(),
            days: 365,
            ratios: vec![
                ratio("current_ratio", Some("1.50"), None),
                ratio("quick_ratio", None, Some("MissingClass")),
                ratio("debt_to_equity", Some("2.25"), None),
            ],
        };
        let cash = aurion_money::parse(&MoneyText {
            text: "1000.00".to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount");
        let position = assemble(day("2030-06-30"), cash, records, ratios).expect("a position");

        let facilities: Vec<_> = position
            .facilities
            .iter()
            .map(|line| (line.status, line.headroom.as_str()))
            .collect();
        assert_eq!(
            facilities,
            [
                (FacilityStatus::Maturing, "3000.00"),
                (FacilityStatus::Open, "1000.00"),
                (FacilityStatus::Matured, "0.00"),
                (FacilityStatus::Off, "0.00"),
            ]
        );
        assert_eq!(position.headroom, "4000.00");
        assert_eq!(position.liquidity, "5000.00");
        assert_eq!(position.maturing, 1);

        let covenants: Vec<_> = position
            .covenants
            .iter()
            .map(|line| {
                (
                    line.verdict,
                    line.headroom.as_deref(),
                    line.reason.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            covenants,
            [
                (CovenantVerdict::Pass, Some("0.00"), None),
                (CovenantVerdict::Breach, Some("-0.10"), None),
                (CovenantVerdict::Breach, Some("-0.25"), None),
                (CovenantVerdict::CannotBeTested, None, Some("MissingClass")),
                (CovenantVerdict::Off, None, None),
            ]
        );
        assert_eq!(position.breaches, 2);
        assert_eq!(years_on(day("2028-02-29"), 1), Some(day("2029-02-28")));
        assert_eq!(start_of_year_to(day("2029-02-28")), Some(day("2028-03-01")));
        assert_eq!(start_of_year_to(day("2028-02-29")), Some(day("2027-03-01")));
        assert_eq!(start_of_year_to(day("2030-06-30")), Some(day("2029-07-01")));
    }
}
