//! The handlers of second books (INV-X03): the Owner adds a second book with its policy set to
//! a multi-country vault while the multi-book later feature is on, and anyone reads what each
//! second book recognised. Every posting of the vault is recognised in every second book by
//! the recogniser the vault's connection carries. No arithmetic on money here.

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::{LedgerError, Recogniser, books, chart};
use aurion_l3_jurisdiction::unified_overlay::{self, OverlayError, OverlaySwitches, PolicySet};
use aurion_l2_subledger::open_items::minor_text;
use aurion_money::MoneyText;
use serde::{Deserialize, Serialize};

use super::args::{EnableSecondBookArgs, SecondBooksArgs};
use super::handlers::{READERS, WRITERS, add};
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::{Session, later_feature_on, vault_setting};

/// The recogniser every vault connection carries: L3's second pipeline. A second book that
/// exists is always recognised, whatever the switch says now, so no document misses a book.
pub(crate) fn recogniser() -> Recogniser {
    Box::new(|intent, book| {
        let switches = OverlaySwitches {
            multi_book: true,
            ..OverlaySwitches::default()
        };
        unified_overlay::recognise(switches, intent, &book.policy_set).map_err(|error| match error {
            OverlayError::Ledger(error) => error,
            _ => LedgerError::SecondBookUnrecognised,
        })
    })
}

/// A second book and its balances, for the screens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondBookView {
    /// Its id.
    pub second_book_id: i64,
    /// Its name.
    pub name: String,
    /// Its policy set, as stored.
    pub policy_set: String,
    /// Per account, what the book recognised, in the base currency; zero sums left out.
    pub balances: Vec<(chart::AccountId, MoneyText)>,
}

fn enable_second_book(
    session: &mut Session,
    arguments: EnableSecondBookArgs,
    clock: &dyn Clock,
) -> Result<MasterDataReceipt, CommandError> {
    if !later_feature_on(session, "multi_book")? {
        return Err(CommandError::Other("OverlayOff".to_owned()));
    }
    let multi_country = vault_setting(session, "setup_answers")?
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|answers| answers.get("multi_country").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    let policy = serde_json::to_string(&PolicySet { remap: arguments.remap }).map_err(|_| CommandError::ShapeInvalid)?;
    let utc = clock.now();
    let (ledger, actor) = session.parts();
    Ok(books::enable_second_book(ledger, &arguments.name, &policy, multi_country, actor, utc)?)
}

fn second_books(
    session: &mut Session,
    _arguments: SecondBooksArgs,
    _clock: &dyn Clock,
) -> Result<Vec<SecondBookView>, CommandError> {
    let ledger = session.connection();
    let base = chart::book(ledger)?.base_currency;
    books::second_books(ledger)?
        .into_iter()
        .map(|book| {
            let balances = books::second_trial_balance(ledger, book.second_book_id)?
                .into_iter()
                .map(|line| (line.account_id, minor_text(line.amount_minor, base)))
                .collect();
            Ok(SecondBookView {
                second_book_id: book.second_book_id,
                name: book.name,
                policy_set: book.policy_set,
                balances,
            })
        })
        .collect()
}

/// Registers the second-book handlers.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::EnableSecondBook, WRITERS, enable_second_book)?;
    add(commands, CommandName::SecondBooks, READERS, second_books)
}
