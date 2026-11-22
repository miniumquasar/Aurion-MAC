//! UK rule module version 2 (S11). It passes every module version 1 golden test by
//! running version 1's own functions for the tax itself, and adds what version 1 left out:
//! the cash accounting scheme (deferred components), the VAT return calendar, the
//! statutory period of a component with the late-document rule, and the error-limit lines
//! of the corrections annex. The module is pure: no clock, no input or output, no float.
//!
//! Cases below are CONSTRUCTED from the UK outline of 06_CARTRIDGE_CONTRACT.md ("Cash
//! accounting", "Calendar", "Backdating") unless they name a UK-G test.

use aurion_cartridge_api::{
    CartDates, CartDocumentKind, CartPeriod, CartPeriodState, CartRole, ComputedComponent,
    ConfigurationValues, LineRules, ObligationId, PeriodAssignment, PeriodEvent, PeriodFacts,
    ReturnFacts, ReturnLine, RuleNeeds, TaxError, TaxFacts, TaxTreatment, tax::days_from_date,
};

use super::v1;

/// The module version this file is.
pub const MODULE_VERSION: u64 = 2;

/// The one obligation of the UK cartridge.
pub const VAT_RETURN: &str = "uk.vat_return";

fn check_module(module_version: u64) -> Result<(), TaxError> {
    if module_version == MODULE_VERSION {
        Ok(())
    } else {
        Err(TaxError::UnsupportedTreatment)
    }
}

fn configured<'a>(configuration: &'a ConfigurationValues, key: &str, default: &'a str) -> &'a str {
    configuration.0.get(key).map_or(default, String::as_str)
}

/// The facts as version 1 understands them: version 1 decides only the standard scheme, and
/// deferral is applied here, after its computation.
fn as_standard(facts: &TaxFacts) -> TaxFacts {
    let mut plain = facts.clone();
    plain
        .configuration
        .0
        .insert("vat.scheme".to_owned(), "standard".to_owned());
    plain
}

/// `rule_needs`: version 1's reference date and rule ids.
pub fn rule_needs(module_version: u64, facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
    check_module(module_version)?;
    v1::rule_needs(crate::MODULE_VERSION, &as_standard(facts))
}

/// `determine_tax`: version 1's treatment of each line, whatever the scheme.
pub fn determine_tax(
    module_version: u64,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<TaxTreatment, TaxError> {
    check_module(module_version)?;
    v1::determine_tax(crate::MODULE_VERSION, &as_standard(facts), rules)
}

/// `compute_tax`: version 1's components; under `vat.scheme` cash, Output components
/// become DeferredOutput and InputRecoverable components DeferredInput, zero-tax ones
/// included, unless the document or the component is not deferred (06 "Cash accounting").
pub fn compute_tax(
    module_version: u64,
    treatment: &TaxTreatment,
    facts: &TaxFacts,
    rules: &[LineRules],
) -> Result<Vec<ComputedComponent>, TaxError> {
    check_module(module_version)?;
    let mut components =
        v1::compute_tax(crate::MODULE_VERSION, treatment, &as_standard(facts), rules)?;
    if configured(&facts.configuration, "vat.scheme", "standard") != "cash"
        || !defers_document(facts.kind, &facts.dates)
    {
        return Ok(components);
    }
    for component in &mut components {
        if component.component == "out.drc" {
            continue;
        }
        match component.role {
            CartRole::Output => {
                component.role = CartRole::DeferredOutput;
                component.account_role = Some("deferred_output_tax".to_owned());
            }
            CartRole::InputRecoverable => {
                component.role = CartRole::DeferredInput;
                component.account_role = Some("deferred_input_tax".to_owned());
            }
            _ => {}
        }
    }
    Ok(components)
}

/// Whether a document of this kind with these dates is deferred under the cash scheme:
/// not a bank document (it is paid when it is entered); not an invoice issued before the
/// supply; not an invoice whose `due_date` is more than six months after its
/// `document_date` (06 "Cash accounting", Not deferred).
#[must_use]
pub fn defers_document(kind: CartDocumentKind, dates: &CartDates) -> bool {
    if matches!(
        kind,
        CartDocumentKind::BankSpend | CartDocumentKind::BankReceive
    ) {
        return false;
    }
    let issued = dates.document_date.as_deref().unwrap_or(&dates.date);
    if let Some(supply) = dates.supply_date.as_deref()
        && issued < supply
    {
        return false;
    }
    if let Some(due) = dates.due_date.as_deref()
        && let Some(limit) = add_months(issued, 6)
        && due > limit.as_str()
    {
        return false;
    }
    true
}

/// `date` plus whole months, the day clamped to the month's last day.
fn add_months(date: &str, months: i64) -> Option<String> {
    days_from_date(date)?;
    let year: i64 = date.get(0..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    let day: i64 = date.get(8..10)?.parse().ok()?;
    let index = year * 12 + (month - 1) + months;
    let (new_year, new_month) = (index.div_euclid(12), index.rem_euclid(12) + 1);
    let last = month_length(new_year, new_month);
    Some(format!("{new_year:04}-{new_month:02}-{:02}", day.min(last)))
}

fn month_length(year: i64, month: i64) -> i64 {
    match month {
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The statutory periods of the VAT return from the year before `date` to the year after
/// it, by start date: quarterly for a stagger group (06 "Calendar"), or monthly. Periods
/// are Open; the host overlays the stored states.
///
/// Errors: `UnsupportedTreatment` for another obligation, module version or period key.
pub fn calendar(
    module_version: u64,
    obligation: &ObligationId,
    configuration: &ConfigurationValues,
    date: &str,
) -> Result<Vec<CartPeriod>, TaxError> {
    check_module(module_version)?;
    if obligation.0 != VAT_RETURN {
        return Err(TaxError::UnsupportedTreatment);
    }
    let year: i64 = date
        .get(0..4)
        .and_then(|text| text.parse().ok())
        .ok_or(TaxError::UnsupportedTreatment)?;
    days_from_date(date).ok_or(TaxError::UnsupportedTreatment)?;
    // The month in which a quarter ends, for the first quarter of a calendar year.
    let quarter_end_month = match configured(configuration, "vat.period", "stagger_1") {
        "stagger_1" => Some(3),
        "stagger_2" => Some(4),
        "stagger_3" => Some(5),
        "monthly" => None,
        _ => return Err(TaxError::UnsupportedTreatment),
    };
    let step = if quarter_end_month.is_some() { 3 } else { 1 };
    // Month indexes (year * 12 + month - 1) of period ends within the window.
    let first = (year - 1) * 12;
    let last = (year + 1) * 12 + 11;
    let mut periods = Vec::new();
    let anchor = quarter_end_month.unwrap_or(1) - 1;
    let mut end_index = first + (anchor - first).rem_euclid(step);
    while end_index <= last {
        let end_year = end_index.div_euclid(12);
        let end_month = end_index.rem_euclid(12) + 1;
        let start_index = end_index - (step - 1);
        let (start_year, start_month) =
            (start_index.div_euclid(12), start_index.rem_euclid(12) + 1);
        periods.push(CartPeriod {
            code: format!("{end_year:04}-{end_month:02}"),
            start: format!("{start_year:04}-{start_month:02}-01"),
            end: format!(
                "{end_year:04}-{end_month:02}-{:02}",
                month_length(end_year, end_month)
            ),
            state: CartPeriodState::Open,
        });
        end_index += step;
    }
    Ok(periods)
}

fn containing(periods: &[CartPeriod], date: &str) -> Option<usize> {
    periods
        .iter()
        .position(|period| period.start.as_str() <= date && date <= period.end.as_str())
}

/// The component name that a UK tax code gives its line (06 "Invoice taxes", "Purchase
/// taxes"): `uk.s.std` is `out.std`, `uk.p.rcs.std` is `rc.srv`, and so on. A reverse-charge
/// code names the same component for its output and its input part. `None` for a code the
/// module does not know.
#[must_use]
pub fn component_name(module_version: u64, tax_code: &str) -> Option<String> {
    if module_version != MODULE_VERSION {
        return None;
    }
    let name = match tax_code {
        "uk.s.std" => "out.std",
        "uk.s.red" => "out.red",
        "uk.s.zero" => "out.zero",
        "uk.s.ex" => "out.ex",
        "uk.s.oos" => "out.oos",
        "uk.s.drc" => "out.drc",
        code if code.starts_with("uk.s.cat.") => "out.cat",
        "uk.p.std" => "in.std",
        "uk.p.red" => "in.red",
        "uk.p.zero" => "in.zero",
        "uk.p.ex" => "in.ex",
        "uk.p.oos" => "in.oos",
        code if code.starts_with("uk.p.irr.") => "in.irr",
        code if code.starts_with("uk.p.rcs.") => "rc.srv",
        code if code.starts_with("uk.p.drc.") => "rc.con",
        code if code.starts_with("uk.p.pva.") => "rc.imp",
        _ => return None,
    };
    Some(name.to_owned())
}

/// `statutory_period_of` (06 section 7.6, "Calendar" and "Backdating"): the period of the
/// obligation `uk.vat_return` that holds a component.
///
/// Output tax and a release belong to the period of their reference date (a release's is
/// the payment's date); a reversal to the period of its own date; input tax to the later
/// of the reference date's period and the period of the date the bill was held
/// (`received_date`, else the document's `date`). A period that is Finalised sends the
/// component to the earliest later period that is not, keeping the origin.
///
/// Errors: `NoStatutoryPeriod` when no period holds the date or no later open period exists.
pub fn statutory_period_of(
    module_version: u64,
    obligation: &ObligationId,
    facts: &PeriodFacts,
) -> Result<PeriodAssignment, TaxError> {
    check_module(module_version)?;
    if obligation.0 != VAT_RETURN {
        return Err(TaxError::UnsupportedTreatment);
    }
    let input_side = matches!(
        facts.role,
        CartRole::InputRecoverable
            | CartRole::InputIrrecoverable
            | CartRole::ReverseChargeInput
            | CartRole::DeferredInput
    );
    let mut chosen = match facts.event {
        PeriodEvent::Reversal => facts.date.clone(),
        PeriodEvent::Release | PeriodEvent::Document => facts.reference_date.clone(),
    };
    if input_side && facts.event == PeriodEvent::Document {
        let held = facts.received_date.as_deref().unwrap_or(&facts.date);
        if held > chosen.as_str() {
            chosen = held.to_owned();
        }
    }
    let home = containing(&facts.periods, &chosen).ok_or(TaxError::NoStatutoryPeriod)?;
    if facts.periods[home].state != CartPeriodState::Finalised {
        return Ok(PeriodAssignment {
            period_code: facts.periods[home].code.clone(),
            origin_code: None,
        });
    }
    let target = facts.periods[home + 1..]
        .iter()
        .find(|period| period.state != CartPeriodState::Finalised)
        .ok_or(TaxError::NoStatutoryPeriod)?;
    Ok(PeriodAssignment {
        period_code: target.code.clone(),
        origin_code: Some(facts.periods[home].code.clone()),
    })
}

/// `return_lines`, the corrections annex `uk.corrections` (box marker `code`): for each
/// routed amount, the error-limit test. An amount is within the limit when it is at most
/// GBP 10,000, or at most the smaller of GBP 50,000 and 1 percent of box 6 before
/// correction (SI 2008/1482 reg 2; the time-limit test is not built: UK-U19).
pub fn return_lines(
    module_version: u64,
    obligation: &ObligationId,
    facts: &ReturnFacts,
) -> Result<Vec<ReturnLine>, TaxError> {
    check_module(module_version)?;
    if obligation.0 != VAT_RETURN {
        return Err(TaxError::UnsupportedTreatment);
    }
    const TEN_THOUSAND: i64 = 1_000_000;
    const FIFTY_THOUSAND: i64 = 5_000_000;
    let one_percent = facts.box6_minor.max(0) / 100;
    let limit = TEN_THOUSAND.max(one_percent.min(FIFTY_THOUSAND));
    let mut lines = Vec::new();
    for routed in &facts.routed {
        let net = routed.net_tax_minor.abs();
        let text = if net <= limit {
            format!(
                "within the error limit (origin period ending {})",
                routed.origin_end
            )
        } else {
            format!(
                "over the error limit: notify HMRC separately, method 2 (origin period ending {})",
                routed.origin_end
            )
        };
        lines.push(ReturnLine {
            box_id: "uk.corrections".to_owned(),
            text,
        });
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurion_cartridge_api::{
        CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind, CartPriceMode, ResolvedRule,
        RoutedAmount,
    };
    use aurion_money::{Money, currency};

    fn gbp(minor: i64) -> Money {
        Money {
            minor,
            currency: currency("GBP").expect("GBP"),
        }
    }

    fn cash_facts(kind: CartDocumentKind, dates: CartDates, code: &str, net: i64) -> TaxFacts {
        let mut configuration = ConfigurationValues::default();
        configuration
            .0
            .insert("vat.scheme".to_owned(), "cash".to_owned());
        TaxFacts {
            kind,
            dates,
            party: CartPartyFacts {
                country: Some("GB".to_owned()),
                tax_identifier: None,
                identifier_state: CartIdentifierState::Unchecked,
                kind: CartPartyKind::Business,
            },
            lines: vec![CartLine {
                amount: gbp(net),
                tax_code: code.to_owned(),
                original_reference_date: None,
            }],
            price_mode: CartPriceMode::Exclusive,
            configuration,
        }
    }

    fn dates(document: &str, supply: Option<&str>, due: Option<&str>) -> CartDates {
        CartDates {
            date: document.to_owned(),
            document_date: Some(document.to_owned()),
            supply_date: supply.map(str::to_owned),
            received_date: None,
            due_date: due.map(str::to_owned),
        }
    }

    /// A version of each rule the module asks for, as the host would resolve them.
    fn rules_for(facts: &TaxFacts) -> Vec<LineRules> {
        rule_needs(2, facts)
            .expect("needs")
            .lines
            .iter()
            .map(|need| LineRules {
                rules: need
                    .rule_ids
                    .iter()
                    .map(|id| ResolvedRule {
                        rule_id: id.clone(),
                        version_id: format!("uk/1/{id}/V1"),
                        payload: match id.as_str() {
                            "uk.vat.rate.standard" => r#"{"rate":"0.20"}"#,
                            "uk.vat.rate.reduced" => r#"{"rate":"0.05"}"#,
                            "uk.vat.rate.zero" => r#"{"rate":"0.00"}"#,
                            _ => r#"{"in_force":true}"#,
                        }
                        .to_owned(),
                    })
                    .collect(),
            })
            .collect()
    }

    fn computed(facts: &TaxFacts) -> Vec<ComputedComponent> {
        let rules = rules_for(facts);
        let treatment = determine_tax(2, facts, &rules).expect("treatment");
        compute_tax(2, &treatment, facts, &rules).expect("components")
    }

    #[test]
    fn module_two_knows_only_its_own_version() {
        let facts = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, None),
            "uk.s.std",
            100_000,
        );
        assert_eq!(rule_needs(1, &facts), Err(TaxError::UnsupportedTreatment));
        assert!(rule_needs(2, &facts).is_ok());
    }

    #[test]
    fn under_the_standard_scheme_version_two_gives_version_ones_components() {
        let mut facts = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, None),
            "uk.s.std",
            100_000,
        );
        facts
            .configuration
            .0
            .insert("vat.scheme".to_owned(), "standard".to_owned());
        let components = computed(&facts);
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].role, CartRole::Output);
        assert_eq!(components[0].tax.minor, 20_000);
        assert_eq!(components[0].account_role.as_deref(), Some("output_tax"));
    }

    #[test]
    fn cash_accounting_defers_output_and_recoverable_input_zero_tax_included() {
        let sale = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, Some("2030-03-02")),
            "uk.s.std",
            100_000,
        );
        let components = computed(&sale);
        assert_eq!(components[0].role, CartRole::DeferredOutput);
        assert_eq!(
            components[0].account_role.as_deref(),
            Some("deferred_output_tax")
        );
        assert_eq!(
            (components[0].base.minor, components[0].tax.minor),
            (100_000, 20_000)
        );
        let zero = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, None),
            "uk.s.zero",
            50_000,
        );
        let zero_components = computed(&zero);
        assert_eq!(zero_components[0].role, CartRole::DeferredOutput);
        assert_eq!(zero_components[0].tax.minor, 0);
        let bill = cash_facts(
            CartDocumentKind::PurchaseBill,
            dates("2030-02-01", None, None),
            "uk.p.std",
            100_000,
        );
        let input = computed(&bill);
        assert_eq!(input[0].role, CartRole::DeferredInput);
        assert_eq!(input[0].account_role.as_deref(), Some("deferred_input_tax"));
    }

    #[test]
    fn nothing_is_deferred_for_reverse_charge_advance_invoices_long_credit_or_bank_documents() {
        // Reverse-charge input and output keep their roles.
        let drc = cash_facts(
            CartDocumentKind::PurchaseBill,
            dates("2030-02-01", None, None),
            "uk.p.drc.std",
            100_000,
        );
        let components = computed(&drc);
        assert!(components.iter().all(|component| !matches!(
            component.role,
            CartRole::DeferredOutput | CartRole::DeferredInput
        )));
        let sale_drc = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, None),
            "uk.s.drc",
            100_000,
        );
        assert_eq!(computed(&sale_drc)[0].role, CartRole::Output);
        // An invoice issued before the supply is not deferred.
        let advance = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", Some("2030-03-01"), None),
            "uk.s.std",
            100_000,
        );
        assert_eq!(computed(&advance)[0].role, CartRole::Output);
        // Due in full more than six months after issue: not deferred; at exactly six months: deferred.
        let long = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, Some("2030-08-02")),
            "uk.s.std",
            100_000,
        );
        assert_eq!(computed(&long)[0].role, CartRole::Output);
        let edge = cash_facts(
            CartDocumentKind::SalesInvoice,
            dates("2030-02-01", None, Some("2030-08-01")),
            "uk.s.std",
            100_000,
        );
        assert_eq!(computed(&edge)[0].role, CartRole::DeferredOutput);
        // Bank documents are paid when entered.
        let bank = cash_facts(
            CartDocumentKind::BankReceive,
            dates("2030-02-01", None, None),
            "uk.s.std",
            100_000,
        );
        assert_eq!(computed(&bank)[0].role, CartRole::Output);
    }

    #[test]
    fn a_credit_note_under_cash_is_deferred_with_negative_amounts() {
        let note = cash_facts(
            CartDocumentKind::SalesCreditNote,
            dates("2030-02-01", None, None),
            "uk.s.std",
            10_000,
        );
        let components = computed(&note);
        assert_eq!(components[0].role, CartRole::DeferredOutput);
        assert_eq!(
            (components[0].base.minor, components[0].tax.minor),
            (-10_000, -2_000)
        );
    }

    fn config(period: &str) -> ConfigurationValues {
        let mut values = ConfigurationValues::default();
        values.0.insert("vat.period".to_owned(), period.to_owned());
        values
    }

    #[test]
    fn the_calendar_follows_the_stagger_groups_and_monthly_periods() {
        let ob = ObligationId(VAT_RETURN.to_owned());
        let ends = |period: &str| -> Vec<String> {
            calendar(2, &ob, &config(period), "2030-06-15")
                .expect("calendar")
                .into_iter()
                .filter(|p| p.code.starts_with("2030"))
                .map(|p| p.end)
                .collect()
        };
        assert_eq!(
            ends("stagger_1"),
            ["2030-03-31", "2030-06-30", "2030-09-30", "2030-12-31"]
        );
        assert_eq!(
            ends("stagger_2"),
            ["2030-01-31", "2030-04-30", "2030-07-31", "2030-10-31"]
        );
        assert_eq!(
            ends("stagger_3"),
            ["2030-02-28", "2030-05-31", "2030-08-31", "2030-11-30"]
        );
        let monthly = calendar(2, &ob, &config("monthly"), "2030-06-15").expect("monthly");
        assert!(
            monthly
                .iter()
                .any(|p| p.start == "2030-02-01" && p.end == "2030-02-28")
        );
        let quarter = calendar(2, &ob, &config("stagger_1"), "2030-06-15").expect("quarterly");
        assert!(
            quarter
                .iter()
                .any(|p| p.start == "2030-04-01" && p.end == "2030-06-30")
        );
        // The windows are contiguous with no gap.
        for pair in quarter.windows(2) {
            assert_eq!(
                days_from_date(&pair[1].start).expect("date")
                    - days_from_date(&pair[0].end).expect("date"),
                1
            );
        }
        assert_eq!(
            calendar(
                2,
                &ObligationId("other".to_owned()),
                &config("monthly"),
                "2030-06-15"
            ),
            Err(TaxError::UnsupportedTreatment)
        );
    }

    fn period(code: &str, start: &str, end: &str, state: CartPeriodState) -> CartPeriod {
        CartPeriod {
            code: code.to_owned(),
            start: start.to_owned(),
            end: end.to_owned(),
            state,
        }
    }

    fn quarters(states: [CartPeriodState; 3]) -> Vec<CartPeriod> {
        vec![
            period("2030-03", "2030-01-01", "2030-03-31", states[0]),
            period("2030-06", "2030-04-01", "2030-06-30", states[1]),
            period("2030-09", "2030-07-01", "2030-09-30", states[2]),
        ]
    }

    fn facts_of(
        event: PeriodEvent,
        role: CartRole,
        reference: &str,
        periods: Vec<CartPeriod>,
    ) -> PeriodFacts {
        PeriodFacts {
            event,
            date: reference.to_owned(),
            reference_date: reference.to_owned(),
            received_date: None,
            role,
            periods,
        }
    }

    #[test]
    fn a_component_belongs_to_the_period_of_its_reference_date() {
        let ob = ObligationId(VAT_RETURN.to_owned());
        let open = quarters([CartPeriodState::Open; 3]);
        let got = statutory_period_of(
            2,
            &ob,
            &facts_of(
                PeriodEvent::Document,
                CartRole::Output,
                "2030-05-10",
                open.clone(),
            ),
        )
        .expect("assigned");
        assert_eq!(got.period_code, "2030-06");
        assert_eq!(got.origin_code, None);
        assert_eq!(
            statutory_period_of(
                2,
                &ob,
                &facts_of(PeriodEvent::Document, CartRole::Output, "2031-05-10", open),
            ),
            Err(TaxError::NoStatutoryPeriod)
        );
    }

    #[test]
    fn inv_s11_a_release_for_a_finalised_period_goes_to_the_next_open_one_keeping_its_origin() {
        let ob = ObligationId(VAT_RETURN.to_owned());
        let periods = quarters([
            CartPeriodState::Finalised,
            CartPeriodState::Open,
            CartPeriodState::Open,
        ]);
        let got = statutory_period_of(
            2,
            &ob,
            &facts_of(
                PeriodEvent::Release,
                CartRole::DeferredOutput,
                "2030-02-20",
                periods.clone(),
            ),
        )
        .expect("late");
        assert_eq!(got.period_code, "2030-06");
        assert_eq!(got.origin_code.as_deref(), Some("2030-03"));
        // Two Finalised periods in a row: the earliest later non-Finalised one.
        let two = quarters([
            CartPeriodState::Finalised,
            CartPeriodState::Finalised,
            CartPeriodState::Open,
        ]);
        let got = statutory_period_of(
            2,
            &ob,
            &facts_of(PeriodEvent::Document, CartRole::Output, "2030-02-20", two),
        )
        .expect("late");
        assert_eq!(got.period_code, "2030-09");
        // Nothing later and open: refused.
        let all = quarters([CartPeriodState::Finalised; 3]);
        assert_eq!(
            statutory_period_of(
                2,
                &ob,
                &facts_of(PeriodEvent::Document, CartRole::Output, "2030-08-01", all),
            ),
            Err(TaxError::NoStatutoryPeriod)
        );
    }

    #[test]
    fn input_tax_takes_the_later_of_the_tax_point_and_the_day_the_bill_was_held() {
        let ob = ObligationId(VAT_RETURN.to_owned());
        let open = quarters([CartPeriodState::Open; 3]);
        let mut facts = facts_of(
            PeriodEvent::Document,
            CartRole::InputRecoverable,
            "2030-03-20",
            open,
        );
        facts.received_date = Some("2030-04-05".to_owned());
        assert_eq!(
            statutory_period_of(2, &ob, &facts)
                .expect("assigned")
                .period_code,
            "2030-06"
        );
        facts.role = CartRole::Output;
        assert_eq!(
            statutory_period_of(2, &ob, &facts)
                .expect("assigned")
                .period_code,
            "2030-03"
        );
    }

    #[test]
    fn uk_g13_the_error_limit_is_the_greater_of_ten_thousand_and_one_percent_up_to_fifty_thousand()
    {
        let ob = ObligationId(VAT_RETURN.to_owned());
        let lines = |box6: i64, amount: i64| {
            return_lines(
                2,
                &ob,
                &ReturnFacts {
                    period_end: "2030-06-30".to_owned(),
                    box6_minor: box6,
                    routed: vec![RoutedAmount {
                        origin_end: "2030-03-31".to_owned(),
                        net_tax_minor: amount,
                    }],
                },
            )
            .expect("lines")
            .remove(0)
            .text
        };
        assert!(lines(100_000, 1_000_000).starts_with("within"));
        assert!(lines(500_000_000, 4_000_000).starts_with("within"));
        assert!(lines(300_000_000, 4_000_000).starts_with("over"));
        // The cap: 1 percent of 20,000,000.00 is 200,000.00 but the limit stays 50,000.00.
        assert!(lines(2_000_000_000, 5_000_000).starts_with("within"));
        assert!(lines(2_000_000_000, 5_000_001).starts_with("over"));
    }

    #[test]
    fn six_months_after_clamps_to_the_month_end() {
        assert_eq!(add_months("2030-08-31", 6).as_deref(), Some("2031-02-28"));
        assert_eq!(add_months("2030-02-01", 6).as_deref(), Some("2030-08-01"));
        assert_eq!(add_months("2030-13-01", 6), None);
    }
}
