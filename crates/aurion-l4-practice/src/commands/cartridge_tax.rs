//! The tax determiner of a vault (S10): the pinned cartridge's when the vault pins one that
//! decides tax, the manual one otherwise, so a vault with no cartridge works as before.
//! The cartridge's configuration values are the vault settings saved under
//! `cartridge.<id>.<key>`, read when the determiner is built (a cartridge never reads a
//! setting itself).

use aurion_cartridge_api::ConfigurationValues;
use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::posting::ObligationPeriod;
use aurion_l1_ledger::{LedgerConnection, LedgerError, UtcTimestamp};
use aurion_l2_subledger::documents::{
    self, DeterminerError, ManualTaxDeterminer, PeriodRequest, ReleaseAccounts, RoundingLevel, RoundingModeName,
    TaxCodeInput, TaxCodeState, TaxDeterminer, TaxRequest, TaxResult,
};
use aurion_l3_jurisdiction::tax_module::PinnedTaxDeterminer;
use rusqlite::Connection;

use super::{Clock, CommandError};
use crate::permissions::Session;

/// The determiner a command uses for the vault it works in.
pub(crate) enum VaultDeterminer {
    /// No cartridge that decides tax is pinned.
    Manual(ManualTaxDeterminer),
    /// The pinned national cartridge decides.
    Pinned(Box<PinnedTaxDeterminer>),
}

impl TaxDeterminer for VaultDeterminer {
    fn release_accounts(&self) -> Result<ReleaseAccounts, DeterminerError> {
        match self {
            VaultDeterminer::Manual(manual) => manual.release_accounts(),
            VaultDeterminer::Pinned(pinned) => pinned.release_accounts(),
        }
    }

    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        match self {
            VaultDeterminer::Manual(manual) => manual.tax_for_document(request),
            VaultDeterminer::Pinned(pinned) => pinned.tax_for_document(request),
        }
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError> {
        match self {
            VaultDeterminer::Manual(manual) => manual.statutory_period_for(request),
            VaultDeterminer::Pinned(pinned) => pinned.statutory_period_for(request),
        }
    }
}

/// The configuration values saved for `cartridge_id`, keyed by the pack's own key names.
pub(crate) fn configuration_of(
    connection: &Connection,
    cartridge_id: &str,
) -> Result<ConfigurationValues, LedgerError> {
    let prefix = format!("cartridge.{cartridge_id}.");
    let mut statement = connection.prepare(
        "SELECT v.setting_key, v.value FROM l4_vault_setting_version AS v \
         WHERE v.setting_key LIKE ?1 ESCAPE '\\' AND v.version = \
         (SELECT MAX(version) FROM l4_vault_setting_version WHERE setting_key = v.setting_key)",
    )?;
    let pattern = format!(
        "{}%",
        prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let rows = statement.query_map([pattern], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut values = ConfigurationValues::default();
    for row in rows {
        let (key, value) = row?;
        if let Some(name) = key.strip_prefix(&prefix) {
            values.0.insert(name.to_owned(), value);
        }
    }
    Ok(values)
}

/// The creation guard of the cartridge of `pack` (S33): its compiled cartridge checks the
/// `answers` before a vault is created with the pack or pins the cartridge for the first time.
pub(crate) fn creation_guard(
    pack: &aurion_cartridge_api::VerifiedPack,
    answers: &ConfigurationValues,
) -> Result<(), CommandError> {
    use aurion_l3_jurisdiction::config::{ConfigError, check_creation_answers};
    check_creation_answers(&aurion_l3_jurisdiction::registry::compiled_cartridges(), pack, answers).map_err(
        |error| match &error {
            ConfigError::ConfigurationInvalid(why) => CommandError::Vault {
                code: error.code().to_owned(),
                detail: why.clone(),
            },
            other => CommandError::Other(other.code().to_owned()),
        },
    )
}

/// The determiner of the vault `session` works in.
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub(crate) fn determiner_for(session: &Session) -> Result<VaultDeterminer, CommandError> {
    let ledger = session.connection();
    let pinned = PinnedTaxDeterminer::load_with(ledger, |cartridge_id| {
        configuration_of(ledger.sqlite(), cartridge_id)
    })?;
    Ok(match pinned {
        Some(pinned) => VaultDeterminer::Pinned(Box::new(pinned)),
        None => VaultDeterminer::Manual(ManualTaxDeterminer),
    })
}

/// Like [`determiner_for`], but first defines the statutory periods of the pinned cartridge's
/// calendar around today and around each of `dates`, so that a document dated in them has a
/// period to belong to (S11). Defining a period is a recorded policy act of the signed-in
/// human; a vault whose pinned module has no calendar changes nothing.
pub(crate) fn determiner_with_calendar(
    session: &mut Session,
    clock: &dyn Clock,
    dates: &[aurion_l1_ledger::Date],
) -> Result<VaultDeterminer, CommandError> {
    let determiner = determiner_for(session)?;
    let VaultDeterminer::Pinned(pinned) = &determiner else {
        return Ok(determiner);
    };
    let utc = clock.now();
    let mut around = vec![clock.today().0];
    around.extend_from_slice(dates);
    let mut defined = 0;
    {
        let (ledger, actor) = session.parts();
        for date in around {
            defined += pinned.define_calendar_periods(ledger, &date.to_string(), actor, utc)?;
        }
    }
    if defined == 0 {
        Ok(determiner)
    } else {
        determiner_for(session)
    }
}

/// Makes sure the vault has a tax code for each code the pinned cartridge offers, each
/// standing for the cartridge's own code (`cartridge_code`). Codes already there are left
/// alone, so the call can run again after every pin-set change. A vault whose pinned pack
/// names no tax accounts gets none.
///
/// # Errors
/// An L1 or L2 error from reading or saving.
pub(crate) fn seed_cartridge_tax_codes(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    let Some(pinned) = PinnedTaxDeterminer::load(ledger, ConfigurationValues::default())? else {
        return Ok(());
    };
    let Some((output, input)) = pinned.tax_accounts() else {
        return Ok(());
    };
    let existing = documents::list_tax_codes(ledger)?;
    for code in pinned.tax_codes() {
        if existing
            .iter()
            .any(|have| have.cartridge_code.as_deref() == Some(code.code.as_str()))
        {
            continue;
        }
        documents::save_tax_code(
            ledger,
            &TaxCodeInput {
                cartridge_code: Some(code.code.clone()),
                tax_code_id: None,
                name: code.name.clone(),
                // The cartridge decides the rate and the rounding; these fields are not used.
                rate: "0".to_owned(),
                output_account: output,
                input_account: input,
                recoverable_percent: "100".to_owned(),
                rounding_mode: RoundingModeName::HalfUp,
                rounding_level: RoundingLevel::Line,
                state: TaxCodeState::Active,
            },
            actor,
            utc,
        )?;
    }
    Ok(())
}

/// Makes sure the book has a tracking category for each one the pinned pack declares, named
/// by the pack's category id, with each of its values (S16). Categories and values already
/// there are left alone, so the call can run again after every pin-set change.
///
/// # Errors
/// An L1 error from reading or saving; `Store` when the pinned rows cannot be read.
pub(crate) fn seed_cartridge_tracking(
    ledger: &mut LedgerConnection,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<(), CommandError> {
    use aurion_l1_ledger::chart::{self, TrackingInput};
    let declared = aurion_l3_jurisdiction::pin::pinned_tracking(&*ledger)
        .map_err(|_| CommandError::Other("Store".to_owned()))?;
    for category in declared {
        let named = |ledger: &LedgerConnection| -> Result<_, LedgerError> {
            Ok(chart::list_tracking(ledger)?
                .into_iter()
                .find(|have| have.name == category.category_id))
        };
        if named(ledger)?.is_none() {
            let input = TrackingInput::Category {
                category_id: None,
                name: category.category_id.clone(),
                active: true,
            };
            chart::save_tracking(ledger, &input, actor, utc)?;
        }
        let have = named(ledger)?.ok_or(LedgerError::NotFound)?;
        for value in &category.values {
            if have.values.iter().any(|existing| &existing.name == value) {
                continue;
            }
            let input = TrackingInput::Value {
                value_id: None,
                category_id: have.category_id,
                name: value.clone(),
                active: true,
            };
            chart::save_tracking(ledger, &input, actor, utc)?;
        }
    }
    Ok(())
}

/// The pinned determiner of the vault `session` works in, for the return commands (S11).
///
/// # Errors
/// `NotFound` (as `Other`) when the vault pins no cartridge that decides tax; an L1 error.
pub(crate) fn pinned_for(session: &Session) -> Result<PinnedTaxDeterminer, CommandError> {
    let ledger = session.connection();
    PinnedTaxDeterminer::load_with(ledger, |cartridge_id| {
        configuration_of(ledger.sqlite(), cartridge_id)
    })?
    .ok_or_else(|| CommandError::Other("NotFound".to_owned()))
}

/// The determiner of the vault a session works in, for a higher layer that posts through L2
/// (S36): the pinned cartridge decides tax when there is one, else the manual determiner. The
/// statutory periods of the cartridge's calendar around today and around `dates` are defined
/// first, as for every posting command.
///
/// # Errors
/// An L1, L2 or L3 error from reading the pin set or defining a period.
pub fn tax_determiner(
    session: &mut Session,
    clock: &dyn Clock,
    dates: &[aurion_l1_ledger::Date],
) -> Result<impl TaxDeterminer + use<>, CommandError> {
    determiner_with_calendar(session, clock, dates)
}
