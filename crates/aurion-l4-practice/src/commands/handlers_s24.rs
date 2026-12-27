//! The handler of `check_party_identifier` (S24): the form of a contact's tax identifier,
//! checked offline by the pinned cartridge whose pack data holds a prefix list. The handler
//! holds no list (D-129): it reads the contact, asks the L3 host with the pinned pack's rule
//! versions in force today, and stores the state the answer gives through
//! `l2.documents.save_contact`. Nothing here reaches a network, and nothing writes
//! `Validated`: that state is a person's own statement and the check leaves it alone.

use aurion_cartridge_api::{PartyIdentifierCheck, PartyIdentifierFacts};
use aurion_l1_ledger::LedgerError;
use aurion_l2_subledger::documents::{self, ContactInput, IdentifierState};
use aurion_l2_subledger::ids::ContactId;
use aurion_l3_jurisdiction::identifier::check_pinned_identifier;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::handlers::{WRITERS, add};
use super::handlers_s09::current_pin_set;
use super::{Clock, CommandError, CommandName, Commands};
use crate::permissions::Session;

/// The arguments of `check_party_identifier`: the contact whose tax identifier is checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct CheckPartyIdentifierArgs {
    /// The contact, as id text.
    pub contact_id: String,
}

/// The answer of `check_party_identifier`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PartyIdentifierView {
    /// `syntax_valid` or `refused`. The form alone was checked, offline.
    pub check: String,
    /// Why the identifier was refused; absent when it was not.
    pub reason: Option<String>,
    /// The contact's tax-identifier state after the check: `unchecked`, `syntax_valid` or
    /// `validated:YYYY-MM-DD`.
    pub tax_identifier_state: String,
    /// Whether the check saved a new version of the contact.
    pub saved: bool,
}

fn state_text(state: &IdentifierState) -> String {
    match state {
        IdentifierState::Unchecked => "unchecked".to_owned(),
        IdentifierState::SyntaxValid => "syntax_valid".to_owned(),
        IdentifierState::Validated { on } => format!("validated:{on}"),
    }
}

/// The state the contact holds after the check. An accepted form lifts `Unchecked` to
/// `SyntaxValid`; a refused one withdraws `SyntaxValid`, which claims no more than the form.
/// `Validated` is never changed: v1 validates nothing online and writes no such state.
fn state_after(stored: &IdentifierState, check: &PartyIdentifierCheck) -> IdentifierState {
    match (stored, check) {
        (IdentifierState::Unchecked, PartyIdentifierCheck::SyntaxValid) => IdentifierState::SyntaxValid,
        (IdentifierState::SyntaxValid, PartyIdentifierCheck::Refused(_)) => IdentifierState::Unchecked,
        (stored, _) => stored.clone(),
    }
}

fn check_party_identifier(
    session: &mut Session,
    arguments: CheckPartyIdentifierArgs,
    clock: &dyn Clock,
) -> Result<PartyIdentifierView, CommandError> {
    let contact_id: ContactId = arguments.contact_id.parse().map_err(|_| CommandError::ShapeInvalid)?;
    let pin_set = current_pin_set(session)?.ok_or_else(|| CommandError::Other("NoPinSet".to_owned()))?;
    let contact = documents::list_contacts(session.connection())?
        .into_iter()
        .find(|contact| contact.contact_id == contact_id)
        .ok_or(CommandError::Ledger(LedgerError::NotFound))?;
    let facts = PartyIdentifierFacts {
        country: contact.country.clone(),
        tax_identifier: contact.tax_identifier.clone(),
    };
    let today = clock.today().0.to_string();
    let check = check_pinned_identifier(session.connection().sqlite(), pin_set, &facts, &today)
        .map_err(|error| CommandError::Other(error.code().to_owned()))?
        .ok_or_else(|| CommandError::Vault {
            code: "NoIdentifierCheck".to_owned(),
            detail: "no pinned pack checks tax identifiers".to_owned(),
        })?;
    let after = state_after(&contact.tax_identifier_state, &check);
    let saved = after != contact.tax_identifier_state;
    if saved {
        let input = ContactInput {
            contact_id: Some(contact.contact_id),
            name: contact.name,
            state: contact.state,
            country: contact.country,
            tax_identifier: contact.tax_identifier,
            tax_identifier_state: after.clone(),
            party_kind: contact.party_kind,
        };
        let utc = clock.now();
        let (ledger, actor) = session.parts();
        documents::save_contact(ledger, &input, actor, utc)?;
    }
    let (check, reason) = match check {
        PartyIdentifierCheck::SyntaxValid => ("syntax_valid", None),
        PartyIdentifierCheck::Refused(reason) => ("refused", Some(reason)),
    };
    Ok(PartyIdentifierView {
        check: check.to_owned(),
        reason,
        tax_identifier_state: state_text(&after),
        saved,
    })
}

/// Registers the S24 handler.
pub(super) fn register(commands: &mut Commands) -> Result<(), CommandError> {
    add(commands, CommandName::CheckPartyIdentifier, WRITERS, check_party_identifier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_lifts_unchecked_withdraws_syntax_valid_and_leaves_validated() {
        let valid = PartyIdentifierCheck::SyntaxValid;
        let refused = PartyIdentifierCheck::Refused("no".to_owned());
        let validated = IdentifierState::Validated { on: "2026-01-05".to_owned() };
        assert_eq!(state_after(&IdentifierState::Unchecked, &valid), IdentifierState::SyntaxValid);
        assert_eq!(state_after(&IdentifierState::Unchecked, &refused), IdentifierState::Unchecked);
        assert_eq!(state_after(&IdentifierState::SyntaxValid, &valid), IdentifierState::SyntaxValid);
        assert_eq!(state_after(&IdentifierState::SyntaxValid, &refused), IdentifierState::Unchecked);
        assert_eq!(state_after(&validated, &valid), validated);
        assert_eq!(state_after(&validated, &refused), validated);
        assert_eq!(state_text(&validated), "validated:2026-01-05");
    }
}
