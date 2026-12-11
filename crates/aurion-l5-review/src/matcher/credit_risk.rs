//! Credit risk (v1): the expected credit loss on the open receivables by a provision matrix, one
//! loss rate per bucket of the aged list. The rates are a person's estimate, versioned. Preparing
//! the provision makes one ordinary manual-journal draft for the difference between the expected
//! loss and the allowance in the ledger; a person posts it. Nothing here posts. A save adds a
//! version; no version is edited.

use std::collections::BTreeMap;
use std::str::FromStr;

use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::chart::{AccountId, AccountType, ChartFilter, book, list_accounts};
use aurion_l1_ledger::journal::{self, LineInput, ManualJournalInput};
use aurion_l1_ledger::posting::{
    DateRange, DocumentDates, LayerTag, PeriodSelector, trial_balance, with_unit,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{list_contacts, money_text};
use aurion_l2_subledger::open_items::{AgedBuckets, AgedListQuery, OpenItemSide, aged_list};
use aurion_l4_practice::commands::{Clock, CommandError, CommandName, Commands};
use aurion_l4_practice::permissions::{Role, Session, vault_setting};
use aurion_money::{
    Decimal, Money, MoneyError, MoneyText, RoundingMode, RoundingUnit, add, allocate, mul, round,
    sub,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use super::budgets::money;
use super::flux::hundredths;
use super::recurring::past_today;
use crate::proposal::{ProposalError, add as add_command, digest_of, refused};

/// The highest loss rate: 100.00 percent, in hundredths of a percent.
const MAX_RATE: u64 = 10_000;

/// `save_loss_rates`: the loss rates of the aged buckets, as a new version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SaveLossRatesArgs {
    /// One percent per bucket of the aged list, in its order, each from 0 to 100 with up to two
    /// decimals; blank means nothing.
    pub rates: Vec<String>,
}

/// The answer of `save_loss_rates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LossRatesSavedView {
    /// The current version; 0 when no rates are saved.
    pub version: u32,
    /// When that version was saved.
    pub saved_at: String,
}

/// `expected_credit_loss`: the expected loss on the open receivables as at a date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct ExpectedCreditLossArgs {
    /// The date the receivables are aged as at, `YYYY-MM-DD`.
    pub as_at: String,
    /// The account that holds the allowance, decimal text; absent leaves the ledger out.
    #[serde(default)]
    pub provision_account_id: Option<String>,
}

/// One bucket of the aged list with its loss rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LossBucket {
    /// The label of the bucket.
    pub label: String,
    /// What is open in the bucket.
    pub gross: String,
    /// The loss rate, a percent with two decimals.
    pub rate: String,
    /// The gross at the rate, rounded half-up to the minor unit; nothing for a bucket in credit.
    pub expected_loss: String,
}

/// One customer's share of the expected loss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LossCustomer {
    /// The contact, decimal text.
    pub contact_id: String,
    /// Its name.
    pub name: String,
    /// What it owes.
    pub gross: String,
    /// Its share of the loss of each bucket.
    pub expected_loss: String,
}

/// The answer of `expected_credit_loss`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExpectedCreditLossView {
    /// The date the receivables are aged as at.
    pub as_at: String,
    /// The version of the loss rates; 0 when there are none for the vault's buckets.
    pub version: u32,
    /// Every bucket of the aged list, in its order.
    pub buckets: Vec<LossBucket>,
    /// Every customer with an open item, in the aged list's order.
    pub customers: Vec<LossCustomer>,
    /// The open receivables.
    pub gross: String,
    /// The sum of the buckets' expected losses.
    pub expected_loss: String,
    /// The allowance the ledger holds as at the date; absent without a provision account.
    pub ledger_allowance: Option<String>,
    /// `expected_loss` less `ledger_allowance`; absent without a provision account.
    pub difference: Option<String>,
}

/// `prepare_credit_provision`: report the provision, or report it and make its draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PrepareCreditProvisionArgs {
    /// The date the receivables are aged as at, and the date of the draft, `YYYY-MM-DD`.
    pub as_at: String,
    /// The Asset or Liability account that holds the allowance, decimal text.
    pub provision_account_id: String,
    /// The Expense account the change is charged to, decimal text.
    pub expense_account_id: String,
    /// `true` reports the provision and writes nothing.
    pub dry_run: bool,
}

/// What a run found, and what it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreditProvisionRunView {
    /// Whether nothing was written.
    pub dry_run: bool,
    /// The date the run was as at.
    pub as_at: String,
    /// The expected loss.
    pub expected_loss: String,
    /// The allowance the ledger holds as at the date.
    pub ledger_allowance: String,
    /// `expected_loss` less `ledger_allowance`: the amount of the draft.
    pub difference: String,
    /// The draft of the date, decimal text; absent when none exists.
    pub draft_id: Option<String>,
    /// Whether the draft was made by an earlier run.
    pub already_prepared: bool,
}

fn shape<T>(_: T) -> ProposalError {
    ProposalError::Ledger(LedgerError::ShapeInvalid)
}

/// The expected loss of one bucket: its total at the rate, rounded half-up to the minor unit.
/// The rounding is done once a bucket, on the bucket's total, and the allowance is the sum of
/// the buckets. A bucket in net credit bears no loss.
fn expected_loss(gross: Money, rate_hundredths: u64) -> Result<Money, MoneyError> {
    if gross.minor <= 0 {
        return Ok(Money {
            minor: 0,
            currency: gross.currency,
        });
    }
    let rate = i64::try_from(rate_hundredths).map_err(|_| MoneyError::InvalidAmount)?;
    round(
        mul(gross, Decimal::new(rate, 4))?,
        RoundingMode::HalfUp,
        RoundingUnit::MinorUnit,
    )
}

/// A bucket's loss shared over what each customer owes in it, a customer in credit taking none,
/// so the customers' shares sum to the loss.
fn share(loss: Money, amounts: &[Money]) -> Result<Vec<Money>, MoneyError> {
    let weights: Vec<Decimal> = amounts
        .iter()
        .map(|amount| Decimal::from(amount.minor.max(0)))
        .collect();
    allocate(loss, &weights)
}

fn rate_text(rate: u64) -> String {
    format!("{}.{:02}", rate / 100, rate % 100)
}

/// The current loss rates: the version, when it was saved, and a rate per bucket in hundredths
/// of a percent. The highest version is current only while its buckets are the vault's;
/// otherwise there are none: version 0 and every rate nothing.
fn current(
    ledger: &(impl LedgerRead + ?Sized),
    buckets: &AgedBuckets,
) -> Result<(u32, String, Vec<u64>), ProposalError> {
    let count = buckets.labels().len();
    let row = ledger
        .read_sql()
        .query_row(
            "SELECT version, buckets, rates, saved_at FROM l5_loss_rate_version \
             ORDER BY version DESC LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get::<_, u32>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    match row {
        Some((version, stored, rates, saved_at)) if stored == buckets.stored() => {
            let texts: Vec<String> = serde_json::from_str(&rates).map_err(shape)?;
            let rates = texts
                .iter()
                .map(|text| hundredths(text))
                .collect::<Option<Vec<u64>>>()
                .filter(|rates| rates.len() == count)
                .ok_or(LedgerError::ShapeInvalid)?;
            Ok((version, saved_at, rates))
        }
        _ => Ok((0, String::new(), vec![0; count])),
    }
}

/// `save_loss_rates`: the loss rates of the vault's aged buckets as a new version,
/// `MASTER_DATA_CHANGED`. A save equal to the current rates writes nothing and returns the
/// current version.
///
/// # Errors
/// `ShapeInvalid` unless there is one rate per bucket, each a percent from 0 to 100 with up to
/// two decimals; kernel errors. Nothing is written on a refusal.
pub fn save_loss_rates(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    buckets: &AgedBuckets,
    input: &SaveLossRatesArgs,
    utc: UtcTimestamp,
) -> Result<LossRatesSavedView, ProposalError> {
    let (version, saved_at, before) = current(&*ledger, buckets)?;
    let after = input
        .rates
        .iter()
        .map(|text| hundredths(text).filter(|rate| *rate <= MAX_RATE))
        .collect::<Option<Vec<u64>>>()
        .filter(|rates| rates.len() == before.len())
        .ok_or(LedgerError::ShapeInvalid)?;
    if after == before {
        return Ok(LossRatesSavedView { version, saved_at });
    }
    let texts = |rates: &[u64]| rates.iter().copied().map(rate_text).collect::<Vec<_>>();
    let before = texts(&before);
    let after = texts(&after);
    let text = serde_json::to_string(&after).map_err(shape)?;
    let saved_at = utc.to_string();
    with_unit(ledger, actor, LayerTag::L5, |unit| {
        let version: u32 = unit.sql().query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM l5_loss_rate_version",
            [],
            |row| row.get(0),
        )?;
        unit.sql().execute(
            "INSERT INTO l5_loss_rate_version (version, buckets, rates, saved_by, saved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                version,
                buckets.stored(),
                text,
                actor.user_id().to_string(),
                saved_at
            ],
        )?;
        let payload = json!({
            "before": digest_of(&json!(before)),
            "after": digest_of(&json!(after)),
        });
        unit.append_audit(&AuditEventDraft {
            action: AuditAction::new(AuditAction::MASTER_DATA_CHANGED)?,
            object_ref: "loss_rates".to_owned(),
            payload_digest: digest_of(&payload),
            utc,
        })?;
        Ok::<_, ProposalError>(LossRatesSavedView {
            version,
            saved_at: saved_at.clone(),
        })
    })
}

/// What `compute` worked out, as amounts beside the view.
struct Computed {
    as_at: Date,
    view: ExpectedCreditLossView,
    expected: Money,
    /// The allowance in the ledger and the difference, with a provision account.
    ledger: Option<(Money, Money)>,
}

/// The expected loss as at a date: per bucket, then shared over the customers of each bucket;
/// with a provision account, the allowance the ledger holds and the difference. Writes nothing.
fn compute(
    ledger: &LedgerConnection,
    buckets: &AgedBuckets,
    as_at: &str,
    provision_account: Option<&str>,
) -> Result<Computed, ProposalError> {
    let as_at = Date::from_str(as_at).map_err(shape)?;
    let book = book(ledger)?;
    let zero = Money {
        minor: 0,
        currency: book.base_currency,
    };
    let (version, _, rates) = current(ledger, buckets)?;
    let list = aged_list(
        ledger,
        &AgedListQuery {
            side: OpenItemSide::Receivable,
            as_of: as_at,
            buckets: buckets.clone(),
            contact_id: None,
        },
    )?;
    let amount = |text: &MoneyText| aurion_money::parse(text).map_err(money);

    let mut expected = zero;
    let mut customer_losses = vec![zero; list.rows.len()];
    let mut bucket_views = Vec::with_capacity(rates.len());
    for (index, ((label, total), rate)) in list
        .bucket_labels
        .iter()
        .zip(&list.bucket_totals)
        .zip(&rates)
        .enumerate()
    {
        let loss = expected_loss(amount(total)?, *rate).map_err(money)?;
        expected = add(expected, loss).map_err(money)?;
        if loss.minor > 0 {
            let mut column = Vec::with_capacity(list.rows.len());
            for row in &list.rows {
                column.push(amount(
                    row.buckets.get(index).ok_or(LedgerError::ShapeInvalid)?,
                )?);
            }
            let shares = share(loss, &column).map_err(money)?;
            for (sum, part) in customer_losses.iter_mut().zip(shares) {
                *sum = add(*sum, part).map_err(money)?;
            }
        }
        bucket_views.push(LossBucket {
            label: label.clone(),
            gross: total.text.clone(),
            rate: rate_text(*rate),
            expected_loss: money_text(loss).text,
        });
    }

    let names: BTreeMap<String, String> = list_contacts(ledger)?
        .into_iter()
        .map(|contact| (contact.contact_id.to_string(), contact.name))
        .collect();
    let customers = list
        .rows
        .iter()
        .zip(&customer_losses)
        .map(|(row, loss)| {
            let contact_id = row.contact_id.to_string();
            LossCustomer {
                name: names.get(&contact_id).cloned().unwrap_or_default(),
                contact_id,
                gross: row.total.text.clone(),
                expected_loss: money_text(*loss).text,
            }
        })
        .collect();

    let ledger_figures = match provision_account {
        Some(text) => {
            let account = text.parse::<AccountId>().map_err(shape)?;
            let range = PeriodSelector::Range(DateRange {
                start: Date::from_str("0001-01-01").map_err(shape)?,
                end: as_at,
            });
            let balance = trial_balance(ledger, book.book_id, &range)?
                .rows
                .iter()
                .find(|row| row.account_id == account)
                .map_or(zero, |row| row.balance);
            // An allowance is a credit balance.
            let allowance = sub(zero, balance).map_err(money)?;
            Some((allowance, sub(expected, allowance).map_err(money)?))
        }
        None => None,
    };
    Ok(Computed {
        as_at,
        view: ExpectedCreditLossView {
            as_at: as_at.to_string(),
            version,
            buckets: bucket_views,
            customers,
            gross: list.total.text,
            expected_loss: money_text(expected).text,
            ledger_allowance: ledger_figures.map(|(allowance, _)| money_text(allowance).text),
            difference: ledger_figures.map(|(_, difference)| money_text(difference).text),
        },
        expected,
        ledger: ledger_figures,
    })
}

/// `expected_credit_loss`: the open receivables as at a date in the vault's aged buckets, each
/// bucket at its loss rate, and each customer's share. Writes nothing.
///
/// # Errors
/// `ShapeInvalid` for an `as_at` that is not a date or an account id that is not a number;
/// kernel errors.
pub fn expected_credit_loss(
    ledger: &LedgerConnection,
    buckets: &AgedBuckets,
    input: &ExpectedCreditLossArgs,
) -> Result<ExpectedCreditLossView, ProposalError> {
    Ok(compute(
        ledger,
        buckets,
        &input.as_at,
        input.provision_account_id.as_deref(),
    )?
    .view)
}

/// `prepare_credit_provision`: the expected loss less the allowance in the ledger as at a date.
/// With `dry_run` nothing is written; otherwise a difference gets one manual-journal draft and
/// one occurrence row, in one unit, and a date that has a draft gets no second one. The run
/// writes no audit row, as a draft save writes none: the insert-only occurrence row is the
/// record, and posting the draft is audited when a person posts it.
///
/// # Errors
/// `ShapeInvalid` when `as_at` is not a date, an account id is not a number, or a real run
/// reaches past today or is for a date before one already prepared; `NotFound` for a provision
/// account that is not an active Asset or Liability account without a flag, an expense account
/// that is not an active Expense account, or a real run with no loss rates; kernel errors.
/// Nothing is written on an error.
// shortcut: an unposted earlier provision draft is not in the ledger balance, so a later date
// repeats its amount; read open drafts when a draft can be discarded.
pub fn prepare_credit_provision(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    buckets: &AgedBuckets,
    input: &PrepareCreditProvisionArgs,
    utc: UtcTimestamp,
) -> Result<CreditProvisionRunView, ProposalError> {
    let computed = compute(
        &*ledger,
        buckets,
        &input.as_at,
        Some(&input.provision_account_id),
    )?;
    let (allowance, difference) = computed.ledger.ok_or(LedgerError::ShapeInvalid)?;
    let as_at = computed.as_at;
    let provision = input
        .provision_account_id
        .parse::<AccountId>()
        .map_err(shape)?;
    let expense = input
        .expense_account_id
        .parse::<AccountId>()
        .map_err(shape)?;
    let active = ChartFilter {
        active: Some(true),
        ..ChartFilter::default()
    };
    let accounts = list_accounts(&*ledger, &active)?;
    let provision_known = accounts.iter().any(|account| {
        account.account_id == provision
            && matches!(
                account.account_type,
                AccountType::Asset | AccountType::Liability
            )
            && account.flags.is_empty()
    });
    let expense_known = accounts.iter().any(|account| {
        account.account_id == expense && account.account_type == AccountType::Expense
    });
    if !provision_known || !expense_known {
        return Err(ProposalError::NotFound);
    }

    let run = |draft_id: Option<String>, already_prepared: bool| CreditProvisionRunView {
        dry_run: input.dry_run,
        as_at: as_at.to_string(),
        expected_loss: money_text(computed.expected).text,
        ledger_allowance: money_text(allowance).text,
        difference: money_text(difference).text,
        draft_id,
        already_prepared,
    };
    let prepared = ledger
        .read_sql()
        .query_row(
            "SELECT draft_id FROM l5_provision_occurrence WHERE as_at = ?1",
            [as_at.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if let Some(draft_id) = prepared {
        return Ok(run(Some(draft_id.to_string()), true));
    }
    if input.dry_run {
        return Ok(run(None, false));
    }
    if past_today(as_at, utc) {
        return Err(LedgerError::ShapeInvalid.into());
    }
    // The allowance as at this date leaves out a later provision, so its draft would repeat it.
    let later = ledger
        .read_sql()
        .query_row(
            "SELECT 1 FROM l5_provision_occurrence WHERE as_at > ?1 LIMIT 1",
            [as_at.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if later.is_some() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let version = computed.view.version;
    if version == 0 {
        return Err(ProposalError::NotFound);
    }
    if difference.minor == 0 {
        return Ok(run(None, false));
    }

    let zero = Money {
        minor: 0,
        currency: difference.currency,
    };
    let draft = ManualJournalInput {
        book_id: book(&*ledger)?.book_id,
        dates: DocumentDates::on(as_at),
        adjustment: false,
        lines: vec![
            LineInput {
                account_id: expense,
                amount: money_text(difference),
                narrative: None,
            },
            LineInput {
                account_id: provision,
                amount: money_text(sub(zero, difference).map_err(money)?),
                narrative: None,
            },
        ],
        narrative: format!(
            "Expected credit loss provision as at {as_at}, loss rates version {version}"
        ),
    };
    let created_at = utc.to_string();
    let draft_id = with_unit(ledger, actor, LayerTag::L5, |unit| {
        let draft_id = unit
            .with_layer(LayerTag::L1, |unit| {
                journal::insert_manual_journal_draft_in(unit, &draft)
            })?
            .to_string();
        unit.sql().execute(
            "INSERT INTO l5_provision_occurrence \
             (as_at, rates_version, expected_minor, ledger_minor, draft_id, created_by, \
              created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                as_at.to_string(),
                version,
                computed.expected.minor,
                allowance.minor,
                draft_id.parse::<i64>().map_err(shape)?,
                actor.user_id().to_string(),
                created_at
            ],
        )?;
        Ok::<_, ProposalError>(draft_id)
    })?;
    Ok(run(Some(draft_id), false))
}

/// The vault's aged buckets, read as the `aged_list` handler reads them.
fn buckets_of(session: &Session) -> Result<AgedBuckets, CommandError> {
    let stored = vault_setting(session, "aged_buckets")?;
    Ok(AgedBuckets::parse(
        stored.as_deref().unwrap_or(AgedBuckets::DEFAULT),
    )?)
}

fn save_command(
    session: &mut Session,
    arguments: SaveLossRatesArgs,
    clock: &dyn Clock,
) -> Result<LossRatesSavedView, CommandError> {
    let utc = clock.now();
    let buckets = buckets_of(session)?;
    let (ledger, actor) = session.parts();
    save_loss_rates(ledger, actor, &buckets, &arguments, utc).map_err(refused)
}

fn loss_command(
    session: &mut Session,
    arguments: ExpectedCreditLossArgs,
    _clock: &dyn Clock,
) -> Result<ExpectedCreditLossView, CommandError> {
    let buckets = buckets_of(session)?;
    expected_credit_loss(session.connection(), &buckets, &arguments).map_err(refused)
}

fn prepare_command(
    session: &mut Session,
    arguments: PrepareCreditProvisionArgs,
    clock: &dyn Clock,
) -> Result<CreditProvisionRunView, CommandError> {
    let utc = clock.now();
    let buckets = buckets_of(session)?;
    let (ledger, actor) = session.parts();
    prepare_credit_provision(ledger, actor, &buckets, &arguments, utc).map_err(refused)
}

/// Registers the three credit-risk commands on the L4 registry.
///
/// # Errors
/// `DuplicateCommand` when one of them is already registered.
pub fn register_credit_risk(commands: &mut Commands) -> Result<(), CommandError> {
    add_command(
        commands,
        CommandName::SaveLossRates,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        save_command,
    )?;
    add_command(
        commands,
        CommandName::ExpectedCreditLoss,
        &[Role::Owner, Role::Reviewer, Role::Preparer, Role::Viewer],
        loss_command,
    )?;
    add_command(
        commands,
        CommandName::PrepareCreditProvision,
        &[Role::Owner, Role::Reviewer, Role::Preparer],
        prepare_command,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gbp(text: &str) -> Money {
        aurion_money::parse(&MoneyText {
            text: text.to_owned(),
            currency: "GBP".to_owned(),
        })
        .expect("an amount")
    }

    #[test]
    fn expected_loss_rounds_half_up_per_bucket_and_shares_exactly() {
        let text = |amount: Money| money_text(amount).text;
        // 100.20 at 2.50% is 2.505: the midpoint goes up.
        assert_eq!(
            text(expected_loss(gbp("100.20"), 250).expect("a loss")),
            "2.51"
        );
        assert_eq!(
            text(expected_loss(gbp("-50.00"), 1000).expect("a loss")),
            "0.00"
        );
        let shares = share(
            gbp("0.05"),
            &[gbp("10.00"), gbp("10.00"), gbp("10.00"), gbp("-4.00")],
        )
        .expect("shares");
        assert_eq!(
            shares.into_iter().map(text).collect::<Vec<_>>(),
            ["0.02", "0.02", "0.01", "0.00"]
        );
    }
}
