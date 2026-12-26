//! `l3.unified_overlay`: what the later-horizon switches add on top of one entity's
//! statutory book. Each function builds a document intent and posts nothing: a person
//! validates and commits it through L1 like any other document.
//!
//! The multi-currency gate (INV-X01): `fx_realisation` builds the realised exchange
//! difference of a settlement between two documents in the same foreign currency.
//!
//! The unified gate (INV-X02): `build_elimination` builds a group elimination for the
//! group book of a group workspace, a vault of its own that reads authorised snapshots
//! of the entity vaults. It never targets an entity's statutory book.
//!
//! The multi-book gate (INV-X03): `recognise` is the second recognition pipeline. It
//! reads a document intent under a second book's policy set and returns that book's
//! own postings; it never copies a journal.

use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentIntent, DocumentType, DocumentView, IntentHeader, IntentLine,
    PostingLine,
};
use aurion_l1_ledger::{Date, LedgerError, LedgerRead, chart, group};
use serde::{Deserialize, Serialize};

mod revaluation;
pub use self::revaluation::revaluation;

/// The later-horizon switches of a vault, read by the L4 handler from its settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlaySwitches {
    /// Multi-currency is on (owner and accounting lead approval, G04).
    pub multi_currency: bool,
    /// Group workspaces are on (G04).
    pub unified: bool,
    /// Second books are on (G04); only a multi-country vault can have one.
    pub multi_book: bool,
    /// Period-end revaluation of monetary open items is on (provisional policy, needs
    /// multi-currency too).
    #[serde(default)]
    pub revaluation: bool,
}

/// Why an overlay builds nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    /// The switch the function needs is off.
    OverlayOff,
    /// A document of the settlement is in the base currency: it has no rate.
    NoRate,
    /// The settlement leaves no difference to post.
    NothingToPost,
    /// An error of L1 passed through.
    Ledger(LedgerError),
}

impl OverlayError {
    /// The code as written in the blueprint.
    pub fn code(&self) -> &'static str {
        match self {
            OverlayError::OverlayOff => "OverlayOff",
            OverlayError::NoRate => "NoRate",
            OverlayError::NothingToPost => "NothingToPost",
            OverlayError::Ledger(error) => error.code(),
        }
    }
}

impl From<LedgerError> for OverlayError {
    fn from(error: LedgerError) -> Self {
        OverlayError::Ledger(error)
    }
}

/// A settlement: part of a foreign-currency invoice or bill settled by part of a
/// receipt or payment in the same currency, as an allocation recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementFacts {
    /// The invoice or bill.
    pub settled: DocumentView,
    /// The receipt or payment.
    pub paying: DocumentView,
    /// The control account both documents post to.
    pub control_account: AccountId,
    /// The account the person chose for exchange differences.
    pub difference_account: AccountId,
    /// The allocated amount, positive, in minor units of the documents' currency.
    pub allocated_minor: i64,
    /// The date of the allocation, which the difference is dated.
    pub date: Date,
}

/// The base amount `document` moved on `control` for `part` of its own-currency
/// amount there: pro rata, half up, exact for the whole document.
fn base_share(document: &DocumentView, control: AccountId, part: i64) -> Result<i64, OverlayError> {
    let fx = document.intent.fx.as_ref().ok_or(OverlayError::NoRate)?;
    let (mut base, mut own) = (0_i128, 0_i128);
    for (posting, txn) in document.intent.postings.iter().zip(&fx.txn) {
        if posting.account_id == control {
            base += i128::from(posting.amount_minor);
            own += i128::from(txn.amount_minor);
        }
    }
    if own == 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let part = i128::from(part) * own.signum();
    let scaled = base * part;
    let rounded = (2 * scaled + scaled.signum() * own.abs()) / (2 * own);
    Ok(i64::try_from(rounded).map_err(|_| LedgerError::ShapeInvalid)?)
}

/// `l3.unified_overlay.fx_realisation`: the FxRealisation intent that clears what the
/// settlement left on the control account in the base currency. The control account
/// takes the residual back to zero; the difference account takes the other side (a
/// debit is a loss, a credit a gain). Builds nothing; posts nothing.
///
/// Errors: `OverlayOff` when multi-currency is off; `NoRate` when either document is
/// in the base currency; `ShapeInvalid` for two currencies or a non-positive amount;
/// `NothingToPost` when the two rates agree.
/// The narrative tag naming the settled document and the one that pays it, by journal and
/// number; L4 reads it to refuse a second live realisation of the same pair.
#[must_use]
pub fn realisation_tag(settled: &DocumentView, paying: &DocumentView) -> String {
    let label = |view: &DocumentView| {
        format!("{} {}{}", view.journal_code, view.number_prefix.as_deref().unwrap_or(""), view.number)
    };
    format!("{} settled by {}", label(settled), label(paying))
}

pub fn fx_realisation(
    switches: OverlaySwitches,
    facts: &SettlementFacts,
) -> Result<DocumentIntent, OverlayError> {
    if !switches.multi_currency {
        return Err(OverlayError::OverlayOff);
    }
    let currency = |document: &DocumentView| document.intent.fx.as_ref().map(|fx| fx.currency.clone());
    let (Some(settled), Some(paying)) = (currency(&facts.settled), currency(&facts.paying)) else {
        return Err(OverlayError::NoRate);
    };
    if settled != paying || facts.allocated_minor <= 0 {
        return Err(LedgerError::ShapeInvalid.into());
    }
    let residual = base_share(&facts.settled, facts.control_account, facts.allocated_minor)?
        + base_share(&facts.paying, facts.control_account, facts.allocated_minor)?;
    if residual == 0 {
        return Err(OverlayError::NothingToPost);
    }
    let postings = vec![
        PostingLine {
            account_id: facts.difference_account,
            amount_minor: residual,
        },
        PostingLine {
            account_id: facts.control_account,
            amount_minor: -residual,
        },
    ];
    Ok(DocumentIntent {
        header: IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::FxRealisation,
            book_id: facts.settled.intent.header.book_id,
            dates: DocumentDates::on(facts.date),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: format!("Realised exchange difference, {settled}, {}", realisation_tag(&facts.settled, &facts.paying)),
        },
        lines: postings
            .iter()
            .map(|posting| IntentLine {
                account_id: posting.account_id,
                amount_minor: posting.amount_minor,
                narrative: None,
                tracking: Vec::new(),
            })
            .collect(),
        postings,
        tax_components: Vec::new(),
        fx: None,
    })
}

/// `l3.unified_overlay.build_elimination`: the Elimination intent of a group book on
/// `date`, with `postings` (balanced, in the group book's accounts). Builds nothing
/// for any other book; posts nothing.
///
/// Errors: `OverlayOff` when the unified gate is off; `StatutoryBookTarget` when the
/// connection's book is not a group book; `Unbalanced` for postings that do not sum to
/// zero; `ShapeInvalid` for none.
pub fn build_elimination(
    switches: OverlaySwitches,
    ledger: &(impl LedgerRead + ?Sized),
    date: Date,
    narrative: &str,
    postings: Vec<PostingLine>,
) -> Result<DocumentIntent, OverlayError> {
    if !switches.unified {
        return Err(OverlayError::OverlayOff);
    }
    let book = chart::book(ledger)?;
    if !group::is_group_book(ledger, book.book_id)? {
        return Err(LedgerError::StatutoryBookTarget.into());
    }
    if postings.is_empty() {
        return Err(LedgerError::ShapeInvalid.into());
    }
    if postings.iter().map(|posting| i128::from(posting.amount_minor)).sum::<i128>() != 0 {
        return Err(LedgerError::Unbalanced.into());
    }
    let lines = postings
        .iter()
        .map(|posting| IntentLine {
            account_id: posting.account_id,
            amount_minor: posting.amount_minor,
            narrative: None,
            tracking: Vec::new(),
        })
        .collect();
    Ok(DocumentIntent::new(
        IntentHeader {
            pin_set_id: None,
            module_versions: Vec::new(),
            reference_date_overrides: None,
            document_type: DocumentType::Elimination,
            book_id: book.book_id,
            dates: DocumentDates::on(date),
            adjustment: false,
            reversal: false,
            reverses_document_id: None,
            narrative: narrative.to_owned(),
        },
        lines,
        postings,
    ))
}

/// The policy set of a second book: how its recognition differs from the statutory
/// book's. Stored by `l1.books` as this JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySet {
    /// Statutory account id to the account this book recognises the amount on.
    pub remap: Vec<(AccountId, AccountId)>,
}

/// `l3.unified_overlay.recognise`: the postings a second book with `policy_set`
/// recognises for `intent`, from the intent's own postings. Builds nothing; posts
/// nothing.
///
/// Errors: `OverlayOff` when the multi-book gate is off; `ShapeInvalid` for a policy
/// set that does not read.
pub fn recognise(
    switches: OverlaySwitches,
    intent: &DocumentIntent,
    policy_set: &str,
) -> Result<Vec<PostingLine>, OverlayError> {
    if !switches.multi_book {
        return Err(OverlayError::OverlayOff);
    }
    let policy: PolicySet =
        serde_json::from_str(policy_set).map_err(|_| LedgerError::ShapeInvalid)?;
    Ok(intent
        .postings
        .iter()
        .map(|posting| {
            let account = policy
                .remap
                .iter()
                .find(|(from, _)| *from == posting.account_id)
                .map_or(posting.account_id, |(_, to)| *to);
            PostingLine {
                account_id: account,
                amount_minor: posting.amount_minor,
            }
        })
        .collect())
}
