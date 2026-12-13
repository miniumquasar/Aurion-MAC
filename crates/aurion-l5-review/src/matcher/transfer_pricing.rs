//! Transfer pricing (v1): a policy a person writes for the sales to one related party (the
//! transaction, the method, the arm's length range and the evidence for it), versioned; and the
//! tests a person records against it: for a period, the posted net sales to that party and a
//! typed cost base give a markup on cost or a gross margin, placed in the range by exact
//! comparison. It is for review only: nothing here posts, drafts or adjusts. A save adds a
//! version, a test adds a row; none is edited.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::book;
use aurion_l1_ledger::period::list_fiscal_years;
use aurion_l1_ledger::posting::{
    DateRange, DocumentFilter, DocumentType, LayerTag, list_documents, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{ContactState, document_contact, list_contacts, money_text};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session};
use aurion_money::{Money, sub};
use rusqlite::params;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::{amount_of, money};
use super::capital::two_places;
use super::forecast::{Stored, Table, named, save_version, shape, signed_hundredths, stored};
use super::journal_audit::{name_of, user_names};
use super::returns::rounded;
use crate::proposal::{ProposalError, add, digest_of, refused};

/// What is sold to the related party.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TransferPricingTransaction {
    /// Goods.
    Goods,
    /// Services.
    Services,
    /// Royalties for the use of intangibles.
    Royalties,
    /// Financing.
    Financing,
}

/// The transfer pricing method the policy follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TransferPricingMethod {
    /// Comparable uncontrolled price.
    ComparableUncontrolledPrice,
    /// Cost plus.
    CostPlus,
    /// Resale price.
    ResalePrice,
    /// Transactional net margin.
    TransactionalNetMargin,
    /// Profit split.
    ProfitSplit,
}

/// The figure a test works out and places in the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TestedMeasure {
    /// Net sales less the cost base, over the cost base.
    MarkupOnCost,
    /// Net sales less the cost base, over net sales.
    GrossMargin,
}

/// Where a test's result falls against the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RangeOutcome {
    /// Within the range, its ends included.
    Within,
    /// Below the lower end.
    Below,
    /// Above the upper end.
    Above,
    /// No result: a gross margin on net sales that are not above zero.
    NotComputable,
}

/// A policy as written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TransferPricingPolicy {
    /// The related party, an Active contact, decimal text.
    pub contact_id: String,
    /// What is sold to it.
    pub transaction: TransferPricingTransaction,
    /// The method.
    pub method: TransferPricingMethod,
    /// The lower end of the arm's length range, a percentage with up to two decimals.
    pub lower: String,
    /// The upper end of the range, a percentage with up to two decimals.
    pub upper: String,
    /// The first day the policy applies.
    pub effective_from: String,
    /// The last day the policy applies.
    pub effective_to: String,
    /// The evidence the range rests on.
    pub evidence: String,
}

/// `save_transfer_pricing_policy`: a new policy, or a new version of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveTransferPricingPolicyArgs {
    /// The policy to save a new version of, decimal text; absent makes a new one.
    #[serde(default)]
    pub policy_id: Option<String>,
    /// Its name.
    pub name: String,
    /// Its terms.
    pub policy: TransferPricingPolicy,
}

/// `transfer_pricing`: the policies, and the tests of one when it is named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TransferPricingArgs {
    /// The policy whose tests are shown, decimal text.
    #[serde(default)]
    pub policy_id: Option<String>,
}

/// `transfer_pricing_test`: runs a policy's test for a period and records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct TransferPricingTestArgs {
    /// The policy, decimal text.
    pub policy_id: String,
    /// The first day of the period.
    pub from: String,
    /// The last day of the period.
    pub to: String,
    /// The cost of the sales in the period, an amount in the base currency above zero.
    pub cost_base: String,
}

/// The current version of a policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferPricingRecord {
    /// The policy, decimal text.
    pub policy_id: String,
    /// Its name.
    pub name: String,
    /// The related party's name.
    pub contact_name: String,
    /// Its terms, normalised.
    pub policy: TransferPricingPolicy,
    /// What its method tests; absent for a method recorded without a test.
    pub measure: Option<TestedMeasure>,
    /// The version, from 1.
    pub version: u32,
    /// When this version was saved.
    pub saved_at: String,
}

/// A recorded test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferPricingTest {
    /// The test, from 1 for each policy.
    pub test_no: u32,
    /// The version of the policy tested.
    pub policy_version: u32,
    /// The first day of the period.
    pub from: String,
    /// The last day of the period.
    pub to: String,
    /// What was worked out.
    pub measure: TestedMeasure,
    /// The lower end of the range then, a percentage with two decimals.
    pub lower: String,
    /// The upper end of the range then, a percentage with two decimals.
    pub upper: String,
    /// The posted net sales to the related party in the period, without tax.
    pub net_sales: String,
    /// The cost base typed.
    pub cost_base: String,
    /// The result, a percentage with two decimals; absent when not computable.
    pub result: Option<String>,
    /// Where the result falls against the range.
    pub outcome: RangeOutcome,
    /// Who recorded it.
    pub tested_by: String,
    /// When it was recorded.
    pub tested_at: String,
}

/// The policies, and the tests of the one named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TransferPricingView {
    /// The book's base currency.
    pub currency: String,
    /// The current version of every policy, in id order.
    pub policies: Vec<TransferPricingRecord>,
    /// The policy whose tests are shown, decimal text.
    pub policy_id: Option<String>,
    /// Its tests, newest first.
    pub tests: Vec<TransferPricingTest>,
}

const POLICIES: Table = Table {
    latest: "SELECT v.policy_id, v.version, v.name, v.saved_at, v.definition \
             FROM l5_transfer_pricing_version AS v \
             WHERE v.version = (SELECT MAX(version) FROM l5_transfer_pricing_version \
                 WHERE policy_id = v.policy_id) \
             ORDER BY v.policy_id",
    next_id: "SELECT COALESCE(MAX(policy_id), 0) + 1 FROM l5_transfer_pricing_version",
    insert: "INSERT INTO l5_transfer_pricing_version \
             (policy_id, version, name, definition, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    object: "transfer_pricing_policy",
};

/// What a method tests: a markup on cost for cost plus and the transactional net margin method,
/// a gross margin for resale price; the others are recorded without a test.
fn measure_of(method: TransferPricingMethod) -> Option<TestedMeasure> {
    match method {
        TransferPricingMethod::CostPlus | TransferPricingMethod::TransactionalNetMargin => {
            Some(TestedMeasure::MarkupOnCost)
        }
        TransferPricingMethod::ResalePrice => Some(TestedMeasure::GrossMargin),
        TransferPricingMethod::ComparableUncontrolledPrice | TransferPricingMethod::ProfitSplit => {
            None
        }
    }
}

/// The measure in ten-thousandths (hundredths of a percent), the midpoint away from zero, from
/// net sales and the cost base in minor units; `None` when its divisor is not above zero.
fn tested(measure: TestedMeasure, sales: i64, cost: i64) -> Option<i128> {
    let (sales, cost) = (i128::from(sales), i128::from(cost));
    let divisor = match measure {
        TestedMeasure::MarkupOnCost => cost,
        TestedMeasure::GrossMargin => sales,
    };
    (divisor > 0).then(|| rounded((sales - cost) * 10_000, divisor))
}

/// Where a result falls against the range; both ends are inside it.
fn outcome_of(result: Option<i128>, lower: i64, upper: i64) -> RangeOutcome {
    match result {
        None => RangeOutcome::NotComputable,
        Some(result) if result < i128::from(lower) => RangeOutcome::Below,
        Some(result) if result > i128::from(upper) => RangeOutcome::Above,
        Some(_) => RangeOutcome::Within,
    }
}

/// The word an enum is written as on the wire, which is how the test table stores it.
fn word<T: Serialize>(value: T) -> Result<String, ProposalError> {
    match serde_json::to_value(value).map_err(shape)? {
        serde_json::Value::String(text) => Ok(text),
        _ => Err(LedgerError::ShapeInvalid.into()),
    }
}

/// The enum a stored word names.
fn word_at<T: DeserializeOwned>(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(row.get(at)?)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

/// The lower and upper ends in hundredths of a percent, when both read.
fn ends(policy: &TransferPricingPolicy) -> Option<(i64, i64)> {
    Some((
        signed_hundredths(&policy.lower)?,
        signed_hundredths(&policy.upper)?,
    ))
}

/// The policy, checked and normalised: trimmed text, the ends with two decimals, the dates as
/// dates.
fn policy_of(policy: &TransferPricingPolicy) -> Result<TransferPricingPolicy, ProposalError> {
    let evidence = policy.evidence.trim();
    let (lower, upper) = ends(policy).ok_or(LedgerError::ShapeInvalid)?;
    let from = policy
        .effective_from
        .trim()
        .parse::<Date>()
        .map_err(shape)?;
    let to = policy.effective_to.trim().parse::<Date>().map_err(shape)?;
    if evidence.is_empty() || lower > upper || from > to {
        return Err(LedgerError::ShapeInvalid.into());
    }
    Ok(TransferPricingPolicy {
        contact_id: policy.contact_id.trim().to_owned(),
        transaction: policy.transaction,
        method: policy.method,
        lower: two_places(i128::from(lower)),
        upper: two_places(i128::from(upper)),
        effective_from: from.to_string(),
        effective_to: to.to_string(),
        evidence: evidence.to_owned(),
    })
}

/// The tests of a policy, newest first, with the name of who recorded each.
fn tests_of(
    ledger: &LedgerConnection,
    policy_id: i64,
    names: &BTreeMap<String, String>,
) -> Result<Vec<TransferPricingTest>, ProposalError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT test_no, policy_version, from_date, to_date, tested_measure, lower, upper, \
         net_sales, cost_base, result, outcome, tested_by, tested_at \
         FROM l5_transfer_pricing_test WHERE policy_id = ?1 ORDER BY test_no DESC",
    )?;
    let rows = statement
        .query_map([policy_id], |row| {
            Ok(TransferPricingTest {
                test_no: row.get(0)?,
                policy_version: row.get(1)?,
                from: row.get(2)?,
                to: row.get(3)?,
                measure: word_at(row, 4)?,
                lower: row.get(5)?,
                upper: row.get(6)?,
                net_sales: row.get(7)?,
                cost_base: row.get(8)?,
                result: row.get(9)?,
                outcome: word_at(row, 10)?,
                tested_by: name_of(names, &row.get::<_, String>(11)?),
                tested_at: row.get(12)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// `transfer_pricing`: the current version of every policy, and the tests of the one named,
/// newest first. `names` is the name of each user by id. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number or a stored row that does not read; `NotFound`
/// for an unknown policy; kernel errors.
pub fn transfer_pricing(
    ledger: &LedgerConnection,
    input: &TransferPricingArgs,
    names: &BTreeMap<String, String>,
) -> Result<TransferPricingView, ProposalError> {
    let currency = book(ledger)?.base_currency.alpha3().to_owned();
    let contacts: BTreeMap<String, String> = list_contacts(ledger)?
        .into_iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name))
        .collect();
    let all = stored::<TransferPricingPolicy>(ledger, &POLICIES)?;
    let chosen = named(&all, input.policy_id.as_ref())?;
    let tests = match chosen {
        Some(policy) => tests_of(ledger, policy.id, names)?,
        None => Vec::new(),
    };
    let policy_id = chosen.map(|policy| policy.id.to_string());
    let record = |stored: Stored<TransferPricingPolicy>| TransferPricingRecord {
        policy_id: stored.id.to_string(),
        name: stored.name,
        contact_name: contacts
            .get(&stored.definition.contact_id)
            .cloned()
            .unwrap_or_else(|| format!("Contact {}", stored.definition.contact_id)),
        measure: measure_of(stored.definition.method),
        policy: stored.definition,
        version: stored.version,
        saved_at: stored.saved_at,
    };
    Ok(TransferPricingView {
        currency,
        policies: all.into_iter().map(record).collect(),
        policy_id,
        tests,
    })
}

/// `save_transfer_pricing_policy`: a new version of a policy (version 1 of a new one),
/// `MASTER_DATA_CHANGED`, and its id. A save equal to the latest version writes nothing.
///
/// # Errors
/// `ShapeInvalid` for a blank name or evidence, an end that is not a percentage with up to two
/// decimals, a lower end above the upper one, a date that does not read, dates out of order or
/// an id that is not a number; `NotFound` for an unknown policy or a contact that is unknown or
/// not Active. Nothing is written on a refusal.
pub fn save_transfer_pricing_policy(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &SaveTransferPricingPolicyArgs,
    utc: UtcTimestamp,
) -> Result<i64, ProposalError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let policy = policy_of(&input.policy)?;
    if !list_contacts(&*ledger)?.iter().any(|contact| {
        contact.contact_id.to_string() == policy.contact_id && contact.state == ContactState::Active
    }) {
        return Err(ProposalError::NotFound);
    }
    let all = stored::<TransferPricingPolicy>(&*ledger, &POLICIES)?;
    let before = named(&all, input.policy_id.as_ref())?;
    save_version(ledger, actor, utc, &POLICIES, before, name, &policy)
}

/// `transfer_pricing_test`: works out the current version of a policy for a period from the
/// posted net sales to its contact and the cost base typed, and records it as a new row,
/// `MASTER_DATA_CHANGED`. Net sales are the sales invoice and sales credit note lines, without
/// tax, to the contact in the period, credits as sales; a reversal carries the opposite sign.
///
/// # Errors
/// `ShapeInvalid` for an id that is not a number; a policy whose method has no test; a date that
/// does not read; dates out of order, outside the policy's dates or not within one fiscal year;
/// or a cost base that does not read or is not above zero; `NotFound` for an unknown policy.
/// Nothing is written on a refusal.
pub fn transfer_pricing_test(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    input: &TransferPricingTestArgs,
    utc: UtcTimestamp,
) -> Result<(), ProposalError> {
    let all = stored::<TransferPricingPolicy>(&*ledger, &POLICIES)?;
    let saved = named(&all, Some(&input.policy_id))?.ok_or(ProposalError::NotFound)?;
    let (policy_id, version, policy) = (saved.id, saved.version, &saved.definition);
    let measure = measure_of(policy.method).ok_or(LedgerError::ShapeInvalid)?;
    let (lower, upper) = ends(policy).ok_or(LedgerError::ShapeInvalid)?;
    let from = input.from.trim().parse::<Date>().map_err(shape)?;
    let to = input.to.trim().parse::<Date>().map_err(shape)?;
    let effective_from = policy.effective_from.parse::<Date>().map_err(shape)?;
    let effective_to = policy.effective_to.parse::<Date>().map_err(shape)?;
    let book = book(&*ledger)?;
    let one_year = list_fiscal_years(&*ledger, book.book_id)?
        .years
        .iter()
        .any(|year| year.start <= from && to <= year.end);
    if from > to || from < effective_from || to > effective_to || !one_year {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let currency = book.base_currency;
    let cost = amount_of(&input.cost_base, currency).map_err(shape)?;
    if cost.minor <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let mut sales = Money { minor: 0, currency };
    for document_type in [DocumentType::SalesInvoice, DocumentType::SalesCreditNote] {
        let filter = DocumentFilter {
            book_id: book.book_id,
            document_type: Some(document_type),
            journal_code: None,
            range: Some(DateRange {
                start: from,
                end: to,
            }),
        };
        for document in list_documents(&*ledger, &filter)? {
            let contact = document_contact(&*ledger, document.document_id)?;
            if contact.is_none_or(|contact| contact.to_string() != policy.contact_id) {
                continue;
            }
            for line in &document.intent.lines {
                let amount = Money {
                    minor: line.amount_minor,
                    currency,
                };
                sales = sub(sales, amount).map_err(money)?;
            }
        }
    }
    let result = tested(measure, sales.minor, cost.minor);
    let outcome = word(outcome_of(result, lower, upper))?;
    let measure = word(measure)?;
    let result = result.map(two_places);
    let (from, to) = (from.to_string(), to.to_string());
    let (net_sales, cost_base) = (money_text(sales).text, money_text(cost).text);
    let tested_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let test_no: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(test_no), 0) + 1 FROM l5_transfer_pricing_test \
             WHERE policy_id = ?1",
            [policy_id],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_transfer_pricing_test (policy_id, test_no, policy_version, \
             from_date, to_date, tested_measure, lower, upper, cost_base, net_sales, result, \
             outcome, tested_by, tested_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                policy_id,
                test_no,
                version,
                from,
                to,
                measure,
                policy.lower,
                policy.upper,
                cost_base,
                net_sales,
                result,
                outcome,
                actor.user_id().to_string(),
                tested_at
            ],
        )?;
        let payload = json!({
            "policy_version": version,
            "from": from,
            "to": to,
            "tested_measure": measure,
            "lower": policy.lower,
            "upper": policy.upper,
            "cost_base": cost_base,
            "net_sales": net_sales,
            "result": result,
            "outcome": outcome,
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: format!("transfer_pricing_test:{policy_id}:{test_no}"),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(())
    })
}

/// The view of a policy, after a write or for a read.
fn answer(
    session: &Session,
    policy_id: Option<String>,
) -> Result<TransferPricingView, CommandError> {
    let names = user_names(session)?;
    transfer_pricing(
        session.connection(),
        &TransferPricingArgs { policy_id },
        &names,
    )
    .map_err(refused)
}

fn view_command(
    session: &mut Session,
    arguments: TransferPricingArgs,
    _clock: &dyn Clock,
) -> Result<TransferPricingView, CommandError> {
    answer(session, arguments.policy_id)
}

fn save_command(
    session: &mut Session,
    arguments: SaveTransferPricingPolicyArgs,
    clock: &dyn Clock,
) -> Result<TransferPricingView, CommandError> {
    // Ends that read but are out of order are named before any other refusal.
    if ends(&arguments.policy).is_some_and(|(lower, upper)| lower > upper) {
        return Err(CommandError::Vault {
            code: "RangeOutOfOrder".to_owned(),
            detail: String::new(),
        });
    }
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    let id = save_transfer_pricing_policy(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(session, Some(id.to_string()))
}

fn test_command(
    session: &mut Session,
    arguments: TransferPricingTestArgs,
    clock: &dyn Clock,
) -> Result<TransferPricingView, CommandError> {
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    transfer_pricing_test(ledger, actor, &arguments, utc).map_err(refused)?;
    answer(session, Some(arguments.policy_id))
}

/// Registers the three transfer pricing commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_transfer_pricing(commands: &mut Commands) -> Result<(), CommandError> {
    add(
        commands,
        CommandName::TransferPricing,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        view_command,
    )?;
    add(
        commands,
        CommandName::SaveTransferPricingPolicy,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add(
        commands,
        CommandName::TransferPricingTest,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        test_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_and_margin_round_half_up_and_the_range_ends_are_inside() {
        let markup = TestedMeasure::MarkupOnCost;
        assert_eq!(tested(markup, 10_500, 10_000), Some(500));
        assert_eq!(outcome_of(Some(500), 300, 500), RangeOutcome::Within);
        assert_eq!(outcome_of(Some(300), 300, 500), RangeOutcome::Within);
        assert_eq!(outcome_of(Some(501), 300, 500), RangeOutcome::Above);
        assert_eq!(outcome_of(Some(299), 300, 500), RangeOutcome::Below);
        assert_eq!(tested(markup, 2_000_100, 2_000_000), Some(1));
        assert_eq!(tested(markup, 1_999_900, 2_000_000), Some(-1));
        assert_eq!(tested(markup, 0, 2_000_000), Some(-10_000));

        let margin = TestedMeasure::GrossMargin;
        assert_eq!(tested(margin, 20_000, 15_000), Some(2_500));
        for sales in [0, -100] {
            let result = tested(margin, sales, 15_000);
            assert_eq!(result, None);
            assert_eq!(outcome_of(result, 300, 500), RangeOutcome::NotComputable);
        }
        assert_eq!(two_places(525), "5.25");
    }
}
