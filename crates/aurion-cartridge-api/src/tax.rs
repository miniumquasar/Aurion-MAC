//! The tax half of the cartridge API (S10, 06_CARTRIDGE_CONTRACT.md section 7):
//! the facts a cartridge is given, the rule versions the host resolved, the
//! treatment it decides and the components it computes. Every function is pure:
//! no input or output, clock, random source, float or rule lookup (INV-C09). The
//! host (`l3.tax_module`) resolves rule versions between the calls.

use aurion_money::{Decimal, Money, MoneyError, RoundingMode, allocate};

use crate::ConfigurationValues;

/// The document kinds that run tax determination (06 section 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartDocumentKind {
    SalesInvoice,
    SalesCreditNote,
    PurchaseBill,
    PurchaseCreditNote,
    BankSpend,
    BankReceive,
}

impl CartDocumentKind {
    /// Whether the document is on the sales side (output tax).
    pub fn is_sales(self) -> bool {
        matches!(
            self,
            CartDocumentKind::SalesInvoice
                | CartDocumentKind::SalesCreditNote
                | CartDocumentKind::BankReceive
        )
    }

    /// Whether the document is a credit note.
    pub fn is_credit_note(self) -> bool {
        matches!(
            self,
            CartDocumentKind::SalesCreditNote | CartDocumentKind::PurchaseCreditNote
        )
    }
}

/// Whether line amounts include tax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartPriceMode {
    Exclusive,
    Inclusive,
}

/// The neutral dates of a document, each `YYYY-MM-DD` (D-100).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartDates {
    pub date: String,
    pub document_date: Option<String>,
    pub supply_date: Option<String>,
    pub received_date: Option<String>,
    pub due_date: Option<String>,
}

/// The state of a contact's tax identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CartIdentifierState {
    Unchecked,
    SyntaxValid,
    Validated(String),
}

/// Whether a contact is a business or a consumer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartPartyKind {
    Business,
    Consumer,
}

/// The neutral facts about the contact; only a cartridge interprets them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartPartyFacts {
    pub country: Option<String>,
    pub tax_identifier: Option<String>,
    pub identifier_state: CartIdentifierState,
    pub kind: CartPartyKind,
}

/// One line of the document as the cartridge sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartLine {
    /// Net of tax for an exclusive document, gross for an inclusive one.
    pub amount: Money,
    /// The cartridge's own tax code (`CartTaxCode`), never the vault's id.
    pub tax_code: String,
    /// For a credit note, the tax reference date of the original line.
    pub original_reference_date: Option<String>,
}

/// What `rule_needs`, `determine_tax` and `compute_tax` are given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaxFacts {
    pub kind: CartDocumentKind,
    pub dates: CartDates,
    pub party: CartPartyFacts,
    pub lines: Vec<CartLine>,
    pub price_mode: CartPriceMode,
    /// The configuration values of the pinned cartridge; the cartridge never
    /// reads a setting itself.
    pub configuration: ConfigurationValues,
}

impl TaxFacts {
    /// The value of the line tracking category `category` on line `line`, if the line
    /// carries one (S31).
    #[must_use]
    pub fn line_fact(&self, line: usize, category: &str) -> Option<&str> {
        self.configuration.0.get(&line_fact_key(line, category)).map(String::as_str)
    }
}

/// The key under which the host hands a line's tracking value to the cartridge, among the
/// configuration values: a line is not part of the vault's configuration, so no setting
/// of a cartridge starts with `line.`.
#[must_use]
pub fn line_fact_key(line: usize, category: &str) -> String {
    format!("line.{line}.{category}")
}

/// The line fact under which the host hands a cartridge the date a human put in place of a
/// line's computed tax reference date (S28): a cartridge whose answer depends on the date
/// beyond the rules it looks up (a registration that starts) reads it in `rule_needs`.
pub const REFERENCE_OVERRIDE_FACT: &str = "host.reference_date_override";

/// The rules one line needs and the date they are looked up on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineNeed {
    /// The line's tax reference date, computed from the neutral dates.
    pub reference_date: String,
    /// The rule ids whose version in force on that date the line needs.
    pub rule_ids: Vec<String>,
}

/// `rule_needs`: one entry per line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleNeeds {
    pub lines: Vec<LineNeed>,
}

/// One rule version the host resolved for a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedRule {
    pub rule_id: String,
    /// The stored id of the version, copied onto each component it produces.
    pub version_id: String,
    /// The payload as JSON text.
    pub payload: String,
}

/// The versions resolved for one line, in the order of its needed rule ids.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LineRules {
    pub rules: Vec<ResolvedRule>,
}

/// The posting role of a computed component (06 section 7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartRole {
    Output,
    InputRecoverable,
    InputIrrecoverable,
    ReverseChargeOutput,
    ReverseChargeInput,
    DeferredOutput,
    DeferredInput,
}

/// The rounding level of an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartLevel {
    Line,
    Document,
}

/// The declared rounding of the tax operation (06 section 5), at the minor unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundingSpec {
    pub level: CartLevel,
    pub mode: RoundingMode,
}

/// What `determine_tax` decides about one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineTreatment {
    /// The treatment id, for example `uk.s.std`.
    pub treatment: String,
    /// The components the line gets, each with its share of the tax in percent.
    pub parts: Vec<TreatmentPart>,
    /// The rate rule id the line's tax is taken from; `None` for no tax.
    pub rate_rule: Option<String>,
    /// Whether the tax is the customer's to account for.
    pub reverse_charge: bool,
}

/// One component of a treatment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreatmentPart {
    pub component: String,
    pub role: CartRole,
    /// The account role key of 06 section 7.3 the component posts to; `None`
    /// posts to the line's own account.
    pub account_role: Option<String>,
    /// The share of the tax in percent.
    pub percent: u32,
}

/// `determine_tax`: the treatment of every line and the rounding declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaxTreatment {
    pub lines: Vec<LineTreatment>,
    pub rounding: RoundingSpec,
}

/// One computed component of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputedComponent {
    pub line: usize,
    pub component_id: i64,
    pub role: CartRole,
    pub base: Money,
    pub tax: Money,
    /// The rate as decimal text, for example `0.20`.
    pub rate: String,
    pub rule_version_ids: Vec<String>,
    pub account_role: Option<String>,
    pub component: String,
}

/// A tax code the cartridge offers (06 section 7.1; KTD5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartTaxCode {
    pub code: String,
    pub name: String,
    /// Whether the code is for sales documents (otherwise purchase).
    pub sales: bool,
}

/// Why a tax function could not decide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaxError {
    /// The cartridge does not decide tax, or not this case.
    UnsupportedTreatment,
    /// A rule the cartridge needs was not passed to it.
    RuleMissing(String),
    /// An amount or product was too large.
    Overflow,
    /// The cartridge has no statutory period for the date (06 section 7.6).
    NoStatutoryPeriod,
    /// An error of the money type.
    Money(MoneyError),
}

impl From<MoneyError> for TaxError {
    fn from(error: MoneyError) -> Self {
        match error {
            MoneyError::Overflow => TaxError::Overflow,
            other => TaxError::Money(other),
        }
    }
}

// ---- dates: whole-number arithmetic, no clock ----

/// The days since 1970-01-01 of `YYYY-MM-DD`, or `None` for a text that is not
/// a date. Integer arithmetic only.
pub fn days_from_date(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// The number of days from `earlier` to `later`, or `None` for a bad date.
pub fn days_between(earlier: &str, later: &str) -> Option<i64> {
    Some(days_from_date(later)? - days_from_date(earlier)?)
}

/// The date `days` after 1970-01-01, as `YYYY-MM-DD`: the inverse of [`days_from_date`].
/// Integer arithmetic only.
pub fn date_from_days(days: i64) -> String {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let doe = shifted - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

// ---- tax arithmetic, shared by every cartridge ----

/// `numerator / denominator` rounded to a whole number in the direction of
/// `mode`; the denominator is positive and the arithmetic exact.
pub(crate) fn round_ratio(
    numerator: i128,
    denominator: i128,
    mode: RoundingMode,
) -> Result<i64, TaxError> {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let away = if numerator < 0 {
        quotient - 1
    } else {
        quotient + 1
    };
    let rounded = if remainder == 0 {
        quotient
    } else {
        match mode {
            RoundingMode::Down => quotient,
            RoundingMode::Up => away,
            RoundingMode::Floor => {
                if numerator < 0 {
                    away
                } else {
                    quotient
                }
            }
            RoundingMode::Ceiling => {
                if numerator > 0 {
                    away
                } else {
                    quotient
                }
            }
            RoundingMode::HalfUp | RoundingMode::HalfEven => {
                let twice = remainder.checked_mul(2).ok_or(TaxError::Overflow)?.abs();
                match twice.cmp(&denominator) {
                    std::cmp::Ordering::Less => quotient,
                    std::cmp::Ordering::Greater => away,
                    std::cmp::Ordering::Equal => {
                        if mode == RoundingMode::HalfUp || quotient % 2 != 0 {
                            away
                        } else {
                            quotient
                        }
                    }
                }
            }
        }
    };
    i64::try_from(rounded).map_err(|_| TaxError::Overflow)
}

/// The tax of `base` minor units at `rate`: `base x r` for an exclusive amount,
/// `base x r / (1 + r)` for an inclusive one, rounded once (D-56).
pub fn tax_of(
    base: i64,
    rate: Decimal,
    mode: RoundingMode,
    price: CartPriceMode,
) -> Result<i64, TaxError> {
    let mantissa = rate.mantissa();
    let one = 10_i128
        .checked_pow(rate.scale())
        .ok_or(TaxError::Overflow)?;
    let numerator = i128::from(base)
        .checked_mul(mantissa)
        .ok_or(TaxError::Overflow)?;
    let denominator = match price {
        CartPriceMode::Exclusive => one,
        CartPriceMode::Inclusive => one.checked_add(mantissa).ok_or(TaxError::Overflow)?,
    };
    round_ratio(numerator, denominator, mode)
}

/// The tax of each line, in order: each line rounded on its own at line level;
/// at document level the lines that share a rate are totalled, rounded once and
/// split back to the lines by largest remainder (`allocate`, D-37).
///
/// `rates[i]` is the rate of line `i`; lines with the same rate form one group
/// at document level.
pub fn tax_for_lines(
    amounts: &[Money],
    rates: &[Decimal],
    spec: RoundingSpec,
    price: CartPriceMode,
) -> Result<Vec<Money>, TaxError> {
    let money = |minor: i64, like: Money| Money {
        minor,
        currency: like.currency,
    };
    let mut taxes: Vec<Option<Money>> = vec![None; amounts.len()];
    match spec.level {
        CartLevel::Line => {
            for (index, amount) in amounts.iter().enumerate() {
                let tax = tax_of(amount.minor, rates[index], spec.mode, price)?;
                taxes[index] = Some(money(tax, *amount));
            }
        }
        CartLevel::Document => {
            let mut done = vec![false; amounts.len()];
            for start in 0..amounts.len() {
                if done[start] {
                    continue;
                }
                let members: Vec<usize> = (start..amounts.len())
                    .filter(|line| !done[*line] && rates[*line] == rates[start])
                    .collect();
                let mut total = amounts[members[0]];
                for line in &members[1..] {
                    total = aurion_money::add(total, amounts[*line])?;
                }
                let document_tax =
                    money(tax_of(total.minor, rates[start], spec.mode, price)?, total);
                let parts = if document_tax.minor == 0 {
                    vec![money(0, total); members.len()]
                } else {
                    let weights: Vec<Decimal> = members
                        .iter()
                        .map(|line| Decimal::from(amounts[*line].minor))
                        .collect();
                    allocate(document_tax, &weights)?
                };
                for (line, part) in members.iter().zip(parts) {
                    taxes[*line] = Some(part);
                    done[*line] = true;
                }
            }
        }
    }
    taxes
        .into_iter()
        .map(|tax| tax.ok_or(TaxError::UnsupportedTreatment))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_money::currency;

    fn gbp(minor: i64) -> Money {
        Money {
            minor,
            currency: currency("GBP").expect("GBP"),
        }
    }

    fn rate(text: &str) -> Decimal {
        text.parse().expect("a decimal")
    }

    #[test]
    fn dates_count_days_and_reject_bad_text() {
        assert_eq!(days_between("2030-06-30", "2030-07-01"), Some(1));
        assert_eq!(days_between("2030-02-28", "2030-03-01"), Some(1));
        assert_eq!(days_between("2032-02-28", "2032-03-01"), Some(2));
        assert_eq!(days_between("2030-01-01", "2030-01-15"), Some(14));
        assert_eq!(days_from_date("2030-13-01"), None);
        assert_eq!(days_from_date("30-06-2030"), None);
    }

    #[test]
    fn a_day_number_gives_its_date_back() {
        assert_eq!(date_from_days(0), "1970-01-01");
        assert_eq!(date_from_days(-1), "1969-12-31");
        for date in ["2007-01-01", "2024-02-29", "2026-12-31", "2027-01-01", "2028-02-29", "2100-03-01"] {
            assert_eq!(date_from_days(days_from_date(date).expect("a date")), date);
        }
        // Every day of forty years, leap days included, comes back as the next day.
        let start = days_from_date("2000-01-01").expect("a date");
        for day in start..start + 14_610 {
            assert_eq!(days_from_date(&date_from_days(day)), Some(day));
        }
        // A day that no month has is read as the day it runs over into.
        assert_eq!(date_from_days(days_from_date("2027-02-30").expect("counted")), "2027-03-02");
    }

    #[test]
    fn exclusive_and_inclusive_tax_round_once() {
        let down = |price| tax_of(10_000, rate("0.20"), RoundingMode::HalfUp, price);
        assert_eq!(down(CartPriceMode::Exclusive), Ok(2_000));
        assert_eq!(down(CartPriceMode::Inclusive), Ok(1_667));
        // The half-penny tie rounds up (VATREC12030): 0.5p of tax is 1p.
        assert_eq!(
            tax_of(
                10,
                rate("0.05"),
                RoundingMode::HalfUp,
                CartPriceMode::Exclusive
            ),
            Ok(1)
        );
        assert_eq!(
            tax_of(
                9,
                rate("0.05"),
                RoundingMode::HalfUp,
                CartPriceMode::Exclusive
            ),
            Ok(0)
        );
    }

    #[test]
    fn document_level_rounds_the_total_once_and_splits_it_to_the_lines() {
        let amounts = [gbp(1_010), gbp(1_010), gbp(1_010)];
        let rates = [rate("0.20"); 3];
        let line = RoundingSpec {
            level: CartLevel::Line,
            mode: RoundingMode::HalfUp,
        };
        let document = RoundingSpec {
            level: CartLevel::Document,
            mode: RoundingMode::Down,
        };
        let per_line = tax_for_lines(&amounts, &rates, line, CartPriceMode::Exclusive).expect("ok");
        assert_eq!(per_line.iter().map(|tax| tax.minor).sum::<i64>(), 606);
        let total =
            tax_for_lines(&amounts, &rates, document, CartPriceMode::Exclusive).expect("ok");
        assert_eq!(total.iter().map(|tax| tax.minor).sum::<i64>(), 606);
        let amounts = [gbp(1_005), gbp(1_005)];
        let total = tax_for_lines(
            &amounts,
            &[rate("0.20"); 2],
            document,
            CartPriceMode::Exclusive,
        )
        .expect("ok");
        // 2010 x 20% = 402.0 exactly; the parts sum to the rounded total.
        assert_eq!(total.iter().map(|tax| tax.minor).sum::<i64>(), 402);
    }
}
