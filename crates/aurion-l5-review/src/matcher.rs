//! L5 `matcher` (S37): the deterministic coder.
//!
//! A rule is what prior human approvals agree on: for one contact and one narrative key, the
//! account and the tax code the bank lines were coded to. The rule index is derived from the
//! approvals each time it is asked for (D-66): it is a function of the ledger, so it cannot drift
//! from it, and `rebuild_rule_index` only reports what it holds. A proposal from a rule is made
//! as `proposer:rule`; nothing here approves or posts. `check_guardrail` decides whether an
//! unchanged approval may be Blue (D-64).

use std::collections::BTreeMap;

use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::{Date, LedgerError, LedgerRead};
use aurion_l2_subledger::documents::DocumentDraftInput;
use aurion_l2_subledger::ids::{ContactId, StatementLineId, TaxCodeId};
use aurion_l2_subledger::matching;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::proposal::{Proposal, ProposalError, ProposalPayload};

mod assets;
mod benchmarks;
mod board_pack;
mod budgets;
mod capital;
mod classify;
mod consolidation;
mod controls;
mod corporate_tax;
mod credit_risk;
mod earnings;
mod fair_value;
mod flux;
mod forecast;
mod journal_audit;
mod market_risk;
mod match_commands;
mod matches;
mod mergers;
mod recurring;
mod register_of_models;
mod returns;
mod revenue;
mod risk_lab;
mod scenarios;
mod sealed_ledger;
mod shareholder_returns;
mod skills;
mod treasury;
mod transfer_pricing;
mod valuation;

pub use self::assets::{
    AssetRegisterView, AssetScheduleRow, AssetView, DepreciationDue, DepreciationRunView,
    ListAssetsArgs, PrepareDepreciationArgs, SaveAssetArgs, list_assets, prepare_depreciation,
    register_assets, save_asset,
};
pub use self::benchmarks::{
    BenchmarkRecord, BenchmarkRow, BenchmarkSet, SaveBenchmarkArgs, benchmark_version,
    register_benchmarks, save_benchmark, stored_benchmarks,
};
pub use self::board_pack::{
    BoardCommentary, BoardPackArgs, BoardPackMonth, BoardPackStatus, BoardPackView, BoardSections,
    MarkBoardPackFinalArgs, SaveBoardCommentaryArgs, board_pack, mark_board_pack_final,
    register_board_pack, save_board_commentary,
};
pub use self::budgets::{
    BudgetAgainstActualArgs, BudgetFigures, BudgetReportView, BudgetRow, BudgetSavedView,
    BudgetVerdict, SaveBudgetArgs, budget_against_actual, register_budgets, save_budget,
};
pub use self::capital::{
    CapitalFlowRow, CapitalProjectView, CapitalProjectsView, CapitalRankRow, CapitalResult,
    ListCapitalProjectsArgs, SaveCapitalProjectArgs, factors, list_capital_projects,
    register_capital, save_capital_project, two_places,
};
pub use self::consolidation::{
    AccountMapping, ConsolidationArgs, ConsolidationDefinition, ConsolidationMember,
    ConsolidationRecord, ConsolidationView, EliminationFigures, EliminationPair, EntityReturn,
    ExportEntityReturnArgs, ImportEntityReturnArgs, MemberFigures, ReturnAccount, ReturnRecord,
    SaveConsolidationArgs, UnmappedAccount, Worksheet, WorksheetRow, register_consolidation,
};
pub use self::controls::{
    CertifyControlsArgs, ControlCertification, ControlDefinition, ControlEntry, ControlFrequency,
    ControlStatus, ControlTest, ControlsArgs, ControlsView, RecordControlTestArgs,
    SaveControlArgs, TestOutcome, controls, record_control_test, register_controls,
    save_control,
};
pub use self::corporate_tax::{
    PrepareTaxJournalArgs, SaveTaxComputationArgs, TaxAdjustment, TaxComputationArgs,
    TaxComputationView, TaxDirection, TaxJournalRunView, prepare_tax_journal,
    register_corporate_tax, save_tax_computation, tax_computation,
};
pub use self::credit_risk::{
    CreditProvisionRunView, ExpectedCreditLossArgs, ExpectedCreditLossView, LossBucket,
    LossCustomer, LossRatesSavedView, PrepareCreditProvisionArgs, SaveLossRatesArgs,
    expected_credit_loss, prepare_credit_provision, register_credit_risk, save_loss_rates,
};
pub use self::earnings::{
    EarningsMapRecord, SaveEarningsMapArgs, register_earnings, save_earnings_map,
    stored_earnings_map,
};
pub use self::fair_value::{
    FairValueInput, FairValueLevel, FairValueView, FairValuesView, Level3Reconciliation,
    ListFairValuesArgs, PrepareRemeasurementArgs, RemeasurementRunView, SaveFairValueArgs,
    register_fair_value,
};
pub use self::flux::{
    FluxExplanation, FluxExplanationSavedView, FluxPeriod, FluxReviewArgs, FluxReviewView, FluxRow,
    FluxStatus, SaveFluxExplanationArgs, flux_review, register_flux, save_flux_explanation,
};
pub use self::forecast::{
    DriverKind, DriverView, ForecastAccount, ForecastLine, ForecastMethod, ForecastProjection,
    ForecastRow, ForecastTotals, ForecastView, ForecastsView, ListForecastsArgs, SaveDriverArgs,
    SaveForecastArgs, list_forecasts, register_forecast, save_driver, save_forecast,
    signed_hundredths,
};
pub use self::journal_audit::{
    AuditEntryReviewedView, AuditReview, AuditTestView, HeldEntry, JournalAuditArgs,
    JournalAuditView, ReviewAuditEntryArgs, journal_audit, register_journal_audit,
    review_audit_entry,
};
pub use self::market_risk::{
    MarketRiskArgs, MarketRiskView, RateBasis, RateBasisSavedView, RateLine, SaveRateBasisArgs,
    register_market_risk,
};
pub use self::match_commands::{
    ApproveMatchArgs, ListMatchProposalsArgs, MatchApprovedView, MatchProposalList,
    MatchesProposedView, ProposeFromMatchesArgs, register_matches,
};
pub use self::matches::{
    MatchProposal, MatchProposalView, approve_match, approve_match_in, list_match_proposals,
    match_proposal, propose_from_matches, propose_from_matches_in,
};
pub use self::mergers::{
    DealRecord, DealTerms, SaveDealArgs, register_mergers, save_deal, stored_deals,
};
pub use self::recurring::{
    ListRecurringJournalsArgs, MAX_DUE_PER_RUN, RecurringDefinition, RecurringDue,
    RecurringJournalView, RecurringRunView, RecurringSchedule, RunRecurringJournalsArgs,
    SaveRecurringJournalArgs, list_recurring_journals, register_recurring, run_recurring_journals,
    save_recurring_journal,
};
pub use self::returns::{
    CapitalStructureArgs, CapitalStructureRecord, CapitalStructureView, ReturnsArgs, ReturnsView,
    SaveCapitalStructureArgs, capital_structure, register_returns, returns_and_eva, rounded,
    save_capital_structure,
};
pub use self::register_of_models::{
    ModelEntry, ModelKind, ModelRegisterArgs, ModelRegisterView, ModelReview, ModelReviewedView,
    ModelStanding, ReviewModelArgs, ReviewOutcome, model_register, register_model_reviews,
    review_model,
};
pub use self::revenue::{
    ListRevenueContractsArgs, ObligationArgs, PrepareRecognitionArgs, RecognitionDue,
    RecognitionMethod, RecognitionRunView, RevenueContractView, RevenueContractsView,
    RevenueScheduleRow, SaveRevenueContractArgs, list_revenue_contracts, prepare_recognition,
    register_revenue, save_revenue_contract,
};
pub use self::risk_lab::{
    ListSimulationsArgs, RiskFigures, RunSimulationArgs, SaveSimulationArgs, SimulatedDriver,
    SimulationRunView, SimulationView, SimulationsView, list_simulations, register_risk_lab,
    run_simulation, save_simulation,
};
pub use self::scenarios::{
    AccuracyFigures, AccuracyRow, AccuracyView, CompareScenariosArgs, ForecastAccuracyArgs,
    ForecastVersionRef, ListScenariosArgs, SaveScenarioArgs, ScenarioColumn, ScenarioComparison,
    ScenarioFigures, ScenarioOverride, ScenarioView, ScenariosView, compare_scenarios,
    forecast_accuracy, list_scenarios, register_scenarios, save_scenario,
};
pub use self::sealed_ledger::{
    AcknowledgeSealedArgs, ExportSealedArgs, ReceiveSealedArgs, ReceiptRecord,
    SealAcknowledgement, SealRecord, SealableDocument, SealedDocument, SealedFile, SealedKind,
    SealedLedgerArgs, SealedLedgerView, SealedLine, register_sealed_ledger,
};
pub use self::shareholder_returns::{
    DistributableMapRecord, DividendRunView, PrepareDividendArgs, SaveDistributableMapArgs,
    SaveShareholderReturnArgs, ShareholderReturnKind, ShareholderReturnView, ShareholderReturnsArgs,
    ShareholderReturnsView, register_shareholder_returns,
};
pub use self::skills::{
    ListSkillsArgs, ProposeFromSkillsArgs, SaveSkillArgs, SkillContradiction, SkillCoverage,
    SkillDirection, SkillListView, SkillRule, SkillRunView, SkillView, list_skills,
    propose_from_skills, register_skills, save_skill,
};
pub use self::treasury::{
    CovenantComparison, CovenantRecord, FacilityRecord, SaveCovenantArgs, SaveFacilityArgs,
    TreasuryRecords, register_treasury, save_covenant, save_facility, stored_treasury,
};
pub use self::transfer_pricing::{
    RangeOutcome, SaveTransferPricingPolicyArgs, TestedMeasure, TransferPricingArgs,
    TransferPricingMethod, TransferPricingPolicy, TransferPricingRecord, TransferPricingTest,
    TransferPricingTestArgs, TransferPricingTransaction, TransferPricingView,
    register_transfer_pricing,
};
pub use self::valuation::{
    DcfInput, FlowSource, ListValuationsArgs, MultipleInput, NetDebtSource, RateSource,
    SaveValuationArgs, ValuationMetric, ValuationRecord, ValuationsView, forecast_years,
    list_valuations, register_valuation, save_valuation, stored_valuation,
};
pub use self::classify::{
    ClassifiedView, ClassifyWithModelArgs, ModelError, classify_with_model, register,
};

/// The narrative key of a bank-line description (the default of the setting `coder_narrative_key`):
/// upper-cased, digits replaced by `#`, punctuation removed, white space collapsed, the first 40
/// characters.
#[must_use]
pub fn narrative_key(description: &str) -> String {
    let mapped: String = description
        .to_uppercase()
        .chars()
        .filter_map(|character| {
            if character.is_ascii_digit() {
                Some('#')
            } else if character.is_whitespace() {
                Some(' ')
            } else if character.is_alphanumeric() {
                Some(character)
            } else {
                None
            }
        })
        .collect();
    let collapsed = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(40).collect()
}

/// One earlier human approval of a bank line coding: a posted, unreversed BankSpend or BankReceive
/// that a live match ties to a statement line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorApproval {
    /// The posted document.
    pub document_id: i64,
    /// When a person approved it.
    pub approved_at: String,
    /// The contact of the document.
    pub contact_id: Option<ContactId>,
    /// The narrative key of the statement line.
    pub key: String,
    /// The account the line was coded to.
    pub account_id: AccountId,
    /// The tax code of the line.
    pub tax_code_id: Option<TaxCodeId>,
    /// The size of the statement line, in minor units.
    pub amount_minor: i64,
    /// The date of the document.
    pub date: String,
    /// Whether the document was a spend (money out).
    pub spend: bool,
    /// The pin set the document was taxed under.
    pub pin_set_id: Option<String>,
    /// The narrative the person wrote.
    pub narrative: String,
}

/// Every earlier human approval of a bank line coding, oldest first.
///
/// # Errors
/// Kernel errors.
pub fn prior_approvals(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<PriorApproval>, ProposalError> {
    let connection = ledger.read_sql();
    let mut statement = connection.prepare(
        "SELECT d.document_id, d.approved_at, d.date, d.document_type, d.pin_set_id, \
                dc.contact_id, sl.description, sl.amount_minor, dr.input \
         FROM l1_document d \
         JOIN l2_match_posting mp ON mp.document_id = d.document_id \
         JOIN l2_match m ON m.match_id = mp.match_id AND m.cancels_match_id IS NULL \
         JOIN l2_match_line ml ON ml.match_id = m.match_id \
         JOIN l2_statement_line sl ON sl.line_id = ml.line_id \
         LEFT JOIN l2_document_contact dc ON dc.document_id = d.document_id \
         JOIN l2_document_draft dr ON dr.posted_document_id = d.document_id \
         WHERE d.document_type IN ('bank_spend', 'bank_receive') AND d.reversal = 0 \
           AND NOT EXISTS (SELECT 1 FROM l1_document r WHERE r.reverses_document_id = d.document_id) \
           AND NOT EXISTS (SELECT 1 FROM l2_match c WHERE c.cancels_match_id = m.match_id) \
         GROUP BY d.document_id \
         ORDER BY d.approved_at, d.document_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut approvals = Vec::new();
    for (document_id, approved_at, date, kind, pin, contact, description, amount, input) in rows {
        let draft: DocumentDraftInput =
            serde_json::from_str(&input).map_err(|_| LedgerError::ShapeInvalid)?;
        let Some(line) = draft.lines.first() else {
            continue;
        };
        approvals.push(PriorApproval {
            document_id,
            approved_at,
            contact_id: contact.map(ContactId::from_row),
            key: narrative_key(&description),
            account_id: line.account_id,
            tax_code_id: line.tax_code_id,
            amount_minor: amount.checked_abs().ok_or(LedgerError::ShapeInvalid)?,
            date,
            spend: kind == "bank_spend",
            pin_set_id: pin,
            narrative: draft.narrative,
        });
    }
    Ok(approvals)
}

/// A rule: what the approvals of one contact and narrative key agree on, most often.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The rule's id: the contact (or `none`) and the narrative key.
    pub rule_id: String,
    /// The contact.
    pub contact_id: Option<ContactId>,
    /// The narrative key.
    pub key: String,
    /// The account of the coding.
    pub account_id: AccountId,
    /// The tax code of the coding.
    pub tax_code_id: Option<TaxCodeId>,
    /// The narrative of the latest approval.
    pub narrative: String,
    /// Whether the coding is for money out.
    pub spend: bool,
    /// How many approvals back this coding.
    pub approvals: usize,
}

fn rule_id(contact: Option<ContactId>, key: &str) -> String {
    let who = contact.map_or_else(|| "none".to_owned(), |id| id.to_string());
    format!("coder:{who}:{key}")
}

/// `l5.matcher.rebuild_rule_index`: the rules the approvals support, one per contact, narrative
/// key and direction (the coding with the most approvals, the latest on a tie).
///
/// # Errors
/// Kernel errors.
pub fn rule_index(ledger: &(impl LedgerRead + ?Sized)) -> Result<Vec<Rule>, ProposalError> {
    type Group = (Option<i64>, String, bool);
    type Coding = (i64, Option<i64>);
    let approvals = prior_approvals(ledger)?;
    let mut groups: BTreeMap<Group, BTreeMap<Coding, (usize, usize, &PriorApproval)>> =
        BTreeMap::new();
    for (position, approval) in approvals.iter().enumerate() {
        let group = (
            approval.contact_id.map(ContactId::raw),
            approval.key.clone(),
            approval.spend,
        );
        let coding = (
            account_raw(approval.account_id)?,
            approval.tax_code_id.map(TaxCodeId::raw),
        );
        let entry = groups
            .entry(group)
            .or_default()
            .entry(coding)
            .or_insert((0, position, approval));
        entry.0 += 1;
        entry.1 = position;
        entry.2 = approval;
    }
    let mut rules = Vec::new();
    for ((contact, key, spend), codings) in groups {
        let Some((_, (count, _, latest))) = codings
            .iter()
            .max_by_key(|(_, (count, position, _))| (*count, *position))
        else {
            continue;
        };
        let contact = contact.map(ContactId::from_row);
        rules.push(Rule {
            rule_id: rule_id(contact, &key),
            contact_id: contact,
            key,
            account_id: latest.account_id,
            tax_code_id: latest.tax_code_id,
            narrative: latest.narrative.clone(),
            spend,
            approvals: *count,
        });
    }
    Ok(rules)
}

fn account_raw(account: AccountId) -> Result<i64, LedgerError> {
    account
        .to_string()
        .parse()
        .map_err(|_| LedgerError::ShapeInvalid)
}

/// What `rebuild_rule_index` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RuleIndexStats {
    /// How many rules the approvals support.
    pub rules: u32,
    /// How many of them stand on at least two approvals (the least a Blue rule needs).
    pub rules_with_history: u32,
    /// How many earlier approvals they were built from.
    pub approvals: u32,
}

/// `l5.matcher.rebuild_rule_index`: derives the index from the approvals and reports it. The index
/// is never stored, so a rebuild writes nothing and no posting can change (INV-R10).
///
/// # Errors
/// Kernel errors.
pub fn rebuild_rule_index(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<RuleIndexStats, ProposalError> {
    let rules = rule_index(ledger)?;
    let count = |predicate: &dyn Fn(&Rule) -> bool| {
        u32::try_from(rules.iter().filter(|rule| predicate(rule)).count()).unwrap_or(u32::MAX)
    };
    Ok(RuleIndexStats {
        rules: count(&|_| true),
        rules_with_history: count(&|rule| rule.approvals >= 2),
        approvals: u32::try_from(prior_approvals(ledger)?.len()).unwrap_or(u32::MAX),
    })
}

/// The proposal the rules make for one statement line, or none.
///
/// # Errors
/// Kernel errors.
pub fn payload_from_rules(
    ledger: &(impl LedgerRead + ?Sized),
    line: StatementLineId,
) -> Result<Option<ProposalPayload>, ProposalError> {
    let view = matching::statement_line(ledger, line)?;
    if view.matched {
        return Ok(None);
    }
    let key = narrative_key(&view.description);
    let spend = view.amount.text.starts_with('-');
    let rule = rule_index(ledger)?
        .into_iter()
        .filter(|rule| rule.key == key && rule.spend == spend)
        .max_by_key(|rule| rule.approvals);
    Ok(rule.map(|rule| ProposalPayload {
        account_id: rule.account_id,
        tax_code_id: rule.tax_code_id,
        contact_id: rule.contact_id,
        narrative: rule.narrative,
        tracking: Vec::new(),
        rule_id: Some(rule.rule_id),
    }))
}

/// The conditions of the Blue guardrail (D-64).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Condition {
    /// The rule stands on at least two matching human approvals and none later contradicts it.
    RuleHistory,
    /// The contact existed before the earliest approval of the rule.
    KnownContact,
    /// The tax code, its resolved rule version and the contact's party facts are unchanged.
    TaxTreatment,
    /// The source amount lies inside the amount band.
    Amount,
    /// The target date is in an open period: after the lock date and outside every Finalised
    /// statutory period (AC14).
    Period,
    /// No posted document duplicates the source record.
    NoDuplicate,
    /// The document is a BankSpend or a BankReceive.
    DocumentType,
}

/// The result of `check_guardrail`: clear, or the conditions that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GuardrailResult {
    /// Whether every condition held.
    pub clear: bool,
    /// The conditions that failed, in order.
    pub failed: Vec<Condition>,
}

/// The vault settings the guardrail reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoderSettings {
    /// `coder_amount_band`: a percentage widening the band of prior amounts on each side; absent
    /// means the default band (half the smallest to one and a half times the largest).
    pub amount_band_percent: Option<u32>,
}

/// `l5.matcher.check_guardrail`: whether an unchanged approval of `proposal` may be Blue. Reads the
/// ledger as it is now; a result computed earlier is never reused.
///
/// # Errors
/// Kernel errors.
pub fn check_guardrail(
    ledger: &(impl LedgerRead + ?Sized),
    proposal: &Proposal,
    settings: &CoderSettings,
) -> Result<GuardrailResult, ProposalError> {
    let connection = ledger.read_sql();
    let payload = &proposal.payload;
    let line = matching::statement_line(ledger, proposal.line)?;
    let key = narrative_key(&line.description);
    let spend = line.amount.text.starts_with('-');
    let approvals = prior_approvals(ledger)?;
    let of_rule: Vec<&PriorApproval> = approvals
        .iter()
        .filter(|a| a.key == key && a.contact_id == payload.contact_id && a.spend == spend)
        .collect();
    let matching_coding: Vec<&PriorApproval> = of_rule
        .iter()
        .copied()
        .filter(|a| a.account_id == payload.account_id && a.tax_code_id == payload.tax_code_id)
        .collect();
    let mut failed = Vec::new();

    // Rule history: two matching human approvals, and no later approval that codes it otherwise.
    let earliest = matching_coding.first().map(|a| a.approved_at.clone());
    let contradicted = earliest.as_ref().is_some_and(|first| {
        of_rule.iter().any(|a| {
            (a.account_id != payload.account_id || a.tax_code_id != payload.tax_code_id)
                && a.approved_at > *first
        })
    });
    if payload.contact_id.is_none() || matching_coding.len() < 2 || contradicted {
        failed.push(Condition::RuleHistory);
    }

    // Known contact: it was saved before the earliest approval of the rule.
    let contact_events: Vec<String> = match payload.contact_id {
        Some(contact) => {
            let mut statement = connection
                .prepare("SELECT utc FROM l1_audit_event WHERE object_ref = ?1 ORDER BY seq")?;
            statement
                .query_map([format!("contact:{contact}")], |row| row.get(0))?
                .collect::<Result<_, _>>()?
        }
        None => Vec::new(),
    };
    let known = match (contact_events.first(), earliest.as_ref()) {
        (Some(saved), Some(first)) => saved < first,
        _ => false,
    };
    if !known {
        failed.push(Condition::KnownContact);
    }

    // Tax treatment: one tax code on every approval (matching_coding), the pin set in force is the
    // one they were taxed under, and the contact has not changed since the last approval.
    let current_pin: Option<String> = connection
        .query_row("SELECT MAX(pin_set_id) FROM l3_pin_set", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten()
        .map(|id| id.to_string());
    let same_pin = matching_coding.iter().all(|a| a.pin_set_id == current_pin);
    let last_approved = matching_coding.last().map(|a| a.approved_at.clone());
    let party_changed = match (contact_events.last(), last_approved.as_ref()) {
        (Some(saved), Some(last)) => saved > last,
        _ => true,
    };
    if !same_pin || party_changed || payload.tax_code_id.is_none() {
        failed.push(Condition::TaxTreatment);
    }

    // Amount: inside the band of the amounts of the matching approvals.
    let amount_minor = aurion_money::parse(&line.amount)
        .map_err(|_| LedgerError::ShapeInvalid)?
        .minor
        .checked_abs()
        .ok_or(LedgerError::ShapeInvalid)?;
    let smallest = matching_coding.iter().map(|a| a.amount_minor).min();
    let largest = matching_coding.iter().map(|a| a.amount_minor).max();
    let inside = match (smallest, largest) {
        (Some(smallest), Some(largest)) => {
            let (low, high) = match settings.amount_band_percent {
                None => (smallest / 2, largest.saturating_mul(3) / 2),
                Some(percent) => {
                    let percent = i64::from(percent);
                    (
                        smallest.saturating_mul(100_i64.saturating_sub(percent).max(0)) / 100,
                        largest.saturating_mul(100_i64.saturating_add(percent)) / 100,
                    )
                }
            };
            low <= amount_minor && amount_minor <= high
        }
        _ => false,
    };
    if !inside {
        failed.push(Condition::Amount);
    }

    // Period: the target date lies after the lock date.
    let book = aurion_l1_ledger::chart::book(ledger)?.book_id;
    let lock: Option<Date> = aurion_l1_ledger::period::lock_date(ledger, book)?;
    let finalised = aurion_l1_ledger::period::list_statutory_periods(
        ledger,
        &aurion_l1_ledger::period::StatutoryPeriodFilter {
            book_id: book,
            obligation: None,
            containing: Some(proposal.target_date),
            state: Some(aurion_l1_ledger::period::StatutoryPeriodState::Finalised),
        },
    )?;
    if lock.is_some_and(|locked| proposal.target_date <= locked) || !finalised.is_empty() {
        failed.push(Condition::Period);
    }

    // No duplicate: no earlier approval has the same date, contact and size, and the line is free.
    let target = proposal.target_date.to_string();
    let duplicate = line.matched
        || approvals.iter().any(|a| {
            a.date == target
                && a.contact_id == payload.contact_id
                && a.amount_minor == amount_minor
                && a.spend == spend
        });
    if duplicate {
        failed.push(Condition::NoDuplicate);
    }

    // Document type: a bank line is a BankSpend or a BankReceive, never another type.
    if line.amount.text.trim_start_matches('-').trim() == "0.00" {
        failed.push(Condition::DocumentType);
    }

    failed.sort();
    Ok(GuardrailResult {
        clear: failed.is_empty(),
        failed,
    })
}

#[cfg(test)]
mod match_tests;
#[cfg(test)]
pub(crate) mod tests;
