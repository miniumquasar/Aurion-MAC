//! `l3.tax_module` (S10): the host side of tax determination.
//!
//! The host asks the pinned cartridge what a line needs (`rule_needs`), replaces
//! the computed tax reference date by a human's override, resolves the rule
//! version in force on that date from the vault's copy, asks the cartridge to
//! decide and compute, resolves each component's account from the pack's
//! account-role map, and hands L2 a `TaxResult` that carries the rule version ids,
//! the pin set and the module versions to store. It also recomputes a posted
//! document from what that document stored (`reproduce`) and reports which posted
//! documents would price differently under another pin set (`drift_report`).
//!
//! The rule versions, the role map and the vault's accounts are read once, when
//! the determiner is built, so a determiner holds no borrow of the ledger it will
//! post into.

mod overlay;

use std::collections::BTreeMap;

use overlay::Overlay;

use aurion_cartridge_api::{
    OVERLAY_FACT, RECAP,
    CartDates, CartDocumentKind, CartIdentifierState, CartLine, CartPartyFacts, CartPartyKind,
    CartPeriod, CartPeriodState, CartPriceMode, CartRole, Cartridge, ComputedComponent,
    ConfigurationValues, LineRules, PeriodEvent, PeriodFacts, ResolvedRule,
    TaxError as CartTaxError, TaxFacts, line_fact_key, CartridgeKind, REFERENCE_OVERRIDE_FACT,
};
use aurion_l1_ledger::audit::HumanActor;
use aurion_l1_ledger::period::{
    StatutoryPeriodFilter, StatutoryPeriodSpec, StatutoryPeriodState, StatutoryPeriodView,
    define_statutory_period, list_statutory_periods,
};
use aurion_l1_ledger::chart::{self, AccountId, ChartFilter, TrackingValueId};
use aurion_l1_ledger::posting::{
    DocumentDates, DocumentFilter, DocumentId, DocumentType, ObligationPeriod, TaxComponent, TaxRole,
    list_documents,
};
use aurion_l1_ledger::{Date, LedgerConnection, LedgerError, LedgerRead, UtcTimestamp};
use aurion_l2_subledger::documents::{
    DeterminerError, IdentifierState, LineComponent, LineTaxResult, ManualTaxDeterminer,
    PartyFacts, PartyKind, PeriodRequest, PriceMode, ReleaseAccounts, TaxDeterminer, TaxError as L2TaxError,
    TaxRequest, TaxResult, document_contact, party_facts, posted_draft,
};
use aurion_money::Money;
use serde_json::Value;

use crate::book_data::{AccountRoleMap, RoleEntry};
use crate::registry::compiled_cartridges;

/// The stored id of a rule version, as it is written on each tax component:
/// `<cartridge>/<pack version>/<rule id>/V<version>`.
#[must_use]
pub fn version_id(cartridge: &str, pack_version: u64, rule_id: &str, version: u64) -> String {
    format!("{cartridge}/{pack_version}/{rule_id}/V{version}")
}

/// The rule id inside a stored version id, or `None` for a text that is not one.
#[must_use]
pub fn rule_of_version_id(id: &str) -> Option<&str> {
    let mut parts = id.splitn(3, '/');
    let (_cartridge, _pack) = (parts.next()?, parts.next()?);
    let rest = parts.next()?;
    rest.rsplit_once("/V").map(|(rule, _)| rule)
}

/// One stored rule version of the pinned pack, tombstones included.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StoredVersion {
    rule_id: String,
    version: u64,
    valid_from: String,
    tombstone: bool,
    payload: String,
}

/// Everything about a pin set that tax needs, read from the vault.
#[derive(Clone)]
struct Pinned {
    pin_set_id: i64,
    cartridge: &'static dyn Cartridge,
    cartridge_id: String,
    pack_version: u64,
    module_version: u64,
    /// The pinned national cartridge and its module version: the settings are its own, and
    /// it differs from the deciding cartridge when an adapter decides (S28).
    national: (String, u64),
    versions: Vec<StoredVersion>,
    roles: AccountRoleMap,
    accounts: BTreeMap<String, AccountId>,
    /// The overlay pinned beside the national pack (S25).
    overlay: Option<Overlay>,
}

/// The version in force for `rule_id` on `date`: the greatest `valid_from` not
/// after it, a tie going to the higher version; none, or a tombstone, is `None`.
/// The same rule as `resolve_rule_versions`, read from memory.
fn resolve_in(
    versions: &[StoredVersion],
    cartridge_id: &str,
    pack_version: u64,
    rule_id: &str,
    date: &str,
) -> Option<ResolvedRule> {
    let found = versions
        .iter()
        .filter(|stored| stored.rule_id == rule_id && stored.valid_from.as_str() <= date)
        .max_by(|a, b| (&a.valid_from, a.version).cmp(&(&b.valid_from, b.version)))?;
    if found.tombstone {
        return None;
    }
    Some(ResolvedRule {
        rule_id: found.rule_id.clone(),
        version_id: version_id(cartridge_id, pack_version, &found.rule_id, found.version),
        payload: found.payload.clone(),
    })
}

impl Pinned {
    fn resolve(&self, rule_id: &str, date: &str) -> Option<ResolvedRule> {
        resolve_in(&self.versions, &self.cartridge_id, self.pack_version, rule_id, date)
    }

    /// The stored version with the id a component carries, of the deciding pack or the
    /// overlay's.
    fn stored(&self, id: &str) -> Option<&StoredVersion> {
        let own = std::iter::once((&self.cartridge_id, self.pack_version, &self.versions));
        let beside = self.overlay.iter().map(|overlay| (&overlay.id, overlay.pack_version, &overlay.versions));
        own.chain(beside).find_map(|(cartridge, pack, versions)| {
            versions
                .iter()
                .find(|stored| version_id(cartridge, pack, &stored.rule_id, stored.version) == id)
        })
    }
}

fn store(error: rusqlite::Error) -> LedgerError {
    LedgerError::StorageFailed(format!("an l3_ table: {error}"))
}

/// The id of the newest pin set, if any.
fn current_pin_set(ledger: &(impl LedgerRead + ?Sized)) -> Result<Option<i64>, LedgerError> {
    ledger
        .read_sql()
        .query_row("SELECT MAX(pin_set_id) FROM l3_pin_set", [], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .map_err(store)
}

/// The rule versions of one pack, as the vault holds them.
fn rule_versions(
    connection: &rusqlite::Connection,
    cartridge_id: &str,
    pack_version: i64,
) -> Result<Vec<StoredVersion>, LedgerError> {
    let mut statement = connection
        .prepare(
            "SELECT rule_id, version, valid_from, tombstone, payload FROM l3_rule_version \
             WHERE cartridge_id = ?1 AND pack_version = ?2",
        )
        .map_err(store)?;
    let rows = statement
        .query_map(rusqlite::params![cartridge_id, pack_version], |row| {
            Ok(StoredVersion {
                rule_id: row.get(0)?,
                version: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                valid_from: row.get(2)?,
                tombstone: row.get::<_, i64>(3)? == 1,
                payload: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            })
        })
        .map_err(store)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(store)
}

/// Reads the pack of `pin_set_id` that decides tax, its rule versions, and the role map and
/// the vault's accounts: the national pack when its cartridge offers tax codes, else an
/// adapter pinned beside it that does (the role map and chart stay the national pack's).
/// `None` when the pin set has no pack whose cartridge decides tax.
fn load_pinned(
    ledger: &(impl LedgerRead + ?Sized),
    pin_set_id: i64,
) -> Result<Option<Pinned>, LedgerError> {
    let connection = ledger.read_sql();
    let mut statement = connection
        .prepare(
            "SELECT p.cartridge_id, p.pack_version, v.module_version, v.kind FROM l3_pin_set_pack p \
             JOIN l3_pack_version v ON v.cartridge_id = p.cartridge_id AND v.pack_version = p.pack_version \
             WHERE p.pin_set_id = ?1 ORDER BY v.kind <> 'national', p.cartridge_id",
        )
        .map_err(store)?;
    let packs = statement
        .query_map([pin_set_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?))
        })
        .map_err(store)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(store)?;
    let Some((national_id, national_pack, national_module, _)) =
        packs.iter().find(|pack| pack.3 == CartridgeKind::National.as_str()).cloned()
    else {
        return Ok(None);
    };
    let compiled = compiled_cartridges();
    let deciding = packs.iter().find_map(|(id, pack_version, module_version, kind)| {
        if kind == CartridgeKind::Overlay.as_str() {
            return None;
        }
        let cartridge = *compiled.iter().find(|candidate| candidate.id() == id)?;
        (!cartridge.tax_codes().is_empty()).then(|| (cartridge, id.clone(), *pack_version, *module_version))
    });
    let Some((cartridge, cartridge_id, pack_version, module_version)) = deciding else {
        return Ok(None);
    };
    let versions = rule_versions(connection, &cartridge_id, pack_version)?;
    let overlay = packs
        .iter()
        .filter(|pack| pack.3 == CartridgeKind::Overlay.as_str())
        .find_map(|(id, pack_version, module_version, _)| {
            let cartridge = *compiled.iter().find(|candidate| candidate.id() == id)?;
            Some((cartridge, id.clone(), *pack_version, *module_version))
        })
        .map(|(cartridge, id, pack_version, module_version)| {
            Ok::<_, LedgerError>(Overlay {
                cartridge,
                versions: rule_versions(connection, &id, pack_version)?,
                id,
                pack_version: u64::try_from(pack_version).unwrap_or(0),
                module_version: u64::try_from(module_version).unwrap_or(0),
                configuration: ConfigurationValues::default(),
            })
        })
        .transpose()?;
    let roles_text: Option<String> = connection
        .query_row(
            "SELECT roles_json FROM l3_pack_roles WHERE cartridge_id = ?1 AND pack_version = ?2",
            rusqlite::params![national_id, national_pack],
            |row| row.get(0),
        )
        .ok();
    let mut roles = AccountRoleMap::default();
    if let Some(text) = roles_text {
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| LedgerError::StorageFailed("an unreadable role map".to_owned()))?;
        for entry in value
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
            if let (Some(role), Some(account)) = (text("role"), text("account")) {
                roles.entries.push(RoleEntry {
                    role,
                    component: text("component"),
                    tax_code: text("tax_code"),
                    account,
                });
            }
        }
    }
    let accounts = chart::list_accounts(ledger, &ChartFilter::default())?
        .into_iter()
        .map(|account| (account.code, account.account_id))
        .collect();
    Ok(Some(Pinned {
        pin_set_id,
        cartridge,
        cartridge_id,
        pack_version: u64::try_from(pack_version).unwrap_or(0),
        module_version: u64::try_from(module_version).unwrap_or(0),
        national: (national_id, u64::try_from(national_module).unwrap_or(0)),
        versions,
        roles,
        accounts,
        overlay,
    }))
}

fn kind_of(document_type: DocumentType) -> Option<CartDocumentKind> {
    Some(match document_type {
        DocumentType::SalesInvoice => CartDocumentKind::SalesInvoice,
        DocumentType::SalesCreditNote => CartDocumentKind::SalesCreditNote,
        DocumentType::PurchaseBill => CartDocumentKind::PurchaseBill,
        DocumentType::PurchaseCreditNote => CartDocumentKind::PurchaseCreditNote,
        DocumentType::BankSpend => CartDocumentKind::BankSpend,
        DocumentType::BankReceive => CartDocumentKind::BankReceive,
        _ => return None,
    })
}

fn tax_role_of(role: CartRole) -> TaxRole {
    match role {
        CartRole::Output => TaxRole::Output,
        CartRole::InputRecoverable => TaxRole::InputRecoverable,
        CartRole::InputIrrecoverable => TaxRole::InputIrrecoverable,
        CartRole::ReverseChargeOutput => TaxRole::ReverseChargeOutput,
        CartRole::ReverseChargeInput => TaxRole::ReverseChargeInput,
        CartRole::DeferredOutput => TaxRole::DeferredOutput,
        CartRole::DeferredInput => TaxRole::DeferredInput,
    }
}

pub(crate) fn cart_role_of(role: TaxRole) -> CartRole {
    match role {
        TaxRole::Output => CartRole::Output,
        TaxRole::InputRecoverable => CartRole::InputRecoverable,
        TaxRole::InputIrrecoverable => CartRole::InputIrrecoverable,
        TaxRole::ReverseChargeOutput => CartRole::ReverseChargeOutput,
        TaxRole::ReverseChargeInput => CartRole::ReverseChargeInput,
        TaxRole::DeferredOutput => CartRole::DeferredOutput,
        TaxRole::DeferredInput => CartRole::DeferredInput,
    }
}

fn error_of(error: CartTaxError) -> DeterminerError {
    match error {
        CartTaxError::UnsupportedTreatment => DeterminerError::UnsupportedTreatment,
        CartTaxError::RuleMissing(_) => DeterminerError::NoRuleInForce,
        CartTaxError::NoStatutoryPeriod => DeterminerError::NoStatutoryPeriod,
        CartTaxError::Overflow => DeterminerError::Tax(L2TaxError::Overflow),
        CartTaxError::Money(error) => DeterminerError::Tax(L2TaxError::Money(error)),
    }
}

fn party_of(party: Option<&PartyFacts>) -> CartPartyFacts {
    match party {
        Some(party) => CartPartyFacts {
            country: party.country.clone(),
            tax_identifier: party.tax_identifier.clone(),
            identifier_state: match &party.identifier_state {
                IdentifierState::Unchecked => CartIdentifierState::Unchecked,
                IdentifierState::SyntaxValid => CartIdentifierState::SyntaxValid,
                IdentifierState::Validated { on } => CartIdentifierState::Validated(on.clone()),
            },
            kind: match party.kind {
                PartyKind::Business => CartPartyKind::Business,
                PartyKind::Consumer => CartPartyKind::Consumer,
            },
        },
        None => CartPartyFacts {
            country: None,
            tax_identifier: None,
            identifier_state: CartIdentifierState::Unchecked,
            kind: CartPartyKind::Business,
        },
    }
}

fn dates_of(dates: &aurion_l1_ledger::posting::DocumentDates) -> CartDates {
    CartDates {
        date: dates.date.to_string(),
        document_date: dates.document_date.map(|date| date.to_string()),
        supply_date: dates.supply_date.map(|date| date.to_string()),
        received_date: dates.received_date.map(|date| date.to_string()),
        due_date: dates.due_date.map(|date| date.to_string()),
    }
}

/// The determiner of a vault whose pinned national cartridge decides tax.
pub struct PinnedTaxDeterminer {
    pinned: Pinned,
    configuration: ConfigurationValues,
    /// The statutory periods of every obligation of the cartridge, as stored when the
    /// determiner was built (S11).
    periods: Vec<StatutoryPeriodView>,
    /// Per line of the last document computed that holds a component: its reference date,
    /// whether every component is a reverse-charge one, and the date of its place on the
    /// recapitulative statement. The recipient's tax follows its own date, so
    /// `statutory_period_for` asks the module with that role.
    line_sides: std::cell::RefCell<Vec<(Date, bool, Option<String>)>>,
    /// The category and name of each tracking value of the book: the line facts a
    /// cartridge is handed (S31).
    tracking: std::collections::HashMap<TrackingValueId, (String, String)>,
}

impl PinnedTaxDeterminer {
    /// Builds the determiner for the vault's newest pin set, or `None` when the vault
    /// pins no cartridge that decides tax (the manual determiner then serves).
    ///
    /// # Errors
    /// An L1 error when the vault cannot be read.
    pub fn load(
        ledger: &(impl LedgerRead + ?Sized),
        configuration: ConfigurationValues,
    ) -> Result<Option<PinnedTaxDeterminer>, LedgerError> {
        Self::load_with(ledger, |_| Ok(configuration.clone()))
    }

    /// Like [`PinnedTaxDeterminer::load`], taking the configuration values from
    /// `configuration`, which is given the id of the pinned national cartridge, and again
    /// that of the overlay when one is pinned.
    ///
    /// # Errors
    /// An L1 error when the vault cannot be read, or the one `configuration` returns.
    pub fn load_with(
        ledger: &(impl LedgerRead + ?Sized),
        configuration: impl Fn(&str) -> Result<ConfigurationValues, LedgerError>,
    ) -> Result<Option<PinnedTaxDeterminer>, LedgerError> {
        let Some(pin_set_id) = current_pin_set(ledger)? else {
            return Ok(None);
        };
        let Some(mut pinned) = load_pinned(ledger, pin_set_id)? else {
            return Ok(None);
        };
        if let Some(overlay) = &mut pinned.overlay {
            overlay.configuration = configuration(&overlay.id)?;
        }
        let configuration = configuration(&pinned.national.0)?;
        let mut periods = Vec::new();
        if let Some(book) = chart::book(ledger).ok().map(|book| book.book_id) {
            for obligation in pinned.cartridge.obligations() {
                periods.extend(list_statutory_periods(
                    ledger,
                    &StatutoryPeriodFilter {
                        book_id: book,
                        obligation: Some(obligation.0),
                        containing: None,
                        state: None,
                    },
                )?);
            }
        }
        Ok(Some(PinnedTaxDeterminer {
            pinned,
            configuration,
            periods,
            line_sides: std::cell::RefCell::new(Vec::new()),
            tracking: tracking_names(ledger)?,
        }))
    }

    /// Defines the statutory periods of the cartridge's calendar around `date` that the
    /// vault does not have yet (S11): the periods a component can belong to. Each one is a
    /// `POLICY_CHANGED` row of L1 `period`. Does nothing for a cartridge with no
    /// obligations or a module that has no calendar.
    ///
    /// # Errors
    /// An L1 error from defining a period; `UnsupportedTreatment` is not an error here.
    pub fn define_calendar_periods(
        &self,
        ledger: &mut LedgerConnection,
        date: &str,
        actor: &HumanActor,
        utc: UtcTimestamp,
    ) -> Result<usize, LedgerError> {
        let book = chart::book(ledger)?.book_id;
        let mut defined = 0;
        for obligation in self.pinned.cartridge.obligations() {
            let Ok(calendar) = self.pinned.cartridge.statutory_calendar(
                self.pinned.module_version,
                &obligation,
                &self.configuration,
                date,
            ) else {
                continue;
            };
            for period in calendar {
                let (Ok(start), Ok(end)) = (period.start.parse::<Date>(), period.end.parse::<Date>())
                else {
                    continue;
                };
                let known = list_statutory_periods(
                    ledger,
                    &StatutoryPeriodFilter {
                        book_id: book,
                        obligation: Some(obligation.0.clone()),
                        containing: None,
                        state: None,
                    },
                )?;
                if known.iter().any(|view| view.start == start && view.end == end) {
                    continue;
                }
                // A period that overlaps one the vault already holds (another stagger
                // group chosen earlier) is skipped: the owner's earlier choice stands.
                if known.iter().any(|view| view.start <= end && start <= view.end) {
                    continue;
                }
                define_statutory_period(
                    ledger,
                    &StatutoryPeriodSpec {
                        book_id: book,
                        obligation: obligation.0.clone(),
                        code: period.code,
                        start,
                        end,
                    },
                    actor,
                    utc,
                )?;
                defined += 1;
            }
        }
        Ok(defined)
    }

    /// The vault accounts of the output-tax and input-tax roles of the pinned pack: where
    /// the vault tax codes that stand for the cartridge's codes keep their accounts. The
    /// input role falls back to the output one when the pack names none.
    #[must_use]
    pub fn tax_accounts(&self) -> Option<(AccountId, AccountId)> {
        let find = |role: &str| {
            self.pinned
                .roles
                .resolve(role, None, None)
                .and_then(|code| self.pinned.accounts.get(code).copied())
        };
        let output = find("output_tax")?;
        Some((output, find("input_tax").unwrap_or(output)))
    }

    /// The name of the component a tax code of the pinned cartridge gives its line (S11).
    #[must_use]
    pub fn component_name(&self, tax_code: &str) -> Option<String> {
        self.pinned
            .cartridge
            .component_name(self.pinned.module_version, tax_code)
    }

    /// The boxes of a layout box marked `code` (S29).
    ///
    /// # Errors
    /// The cartridge's refusal.
    pub fn code_boxes(
        &self,
        box_id: &str,
        unit_minor: i64,
        earlier: &BTreeMap<String, i64>,
        components: &[aurion_cartridge_api::ReturnComponent],
        (start, end): (&str, &str),
        credit_notes: &[usize],
    ) -> Result<aurion_cartridge_api::CodeBoxes, CartTaxError> {
        let draft = aurion_cartridge_api::DraftFacts { start, end, configuration: &self.configuration, credit_notes };
        self.pinned.cartridge.code_boxes(self.pinned.module_version, box_id, unit_minor, earlier, components, &draft)
    }

    /// The goods total of a quarter above which the recapitulative statement of this vault
    /// is monthly, when it files by the quarter (S25).
    #[must_use]
    pub fn recap_goods_limit(&self) -> Option<i64> {
        self.pinned.cartridge.recap_goods_limit(self.pinned.module_version, &self.configuration)
    }

    /// The name of one stored component of a line with that code (S32).
    #[must_use]
    pub fn stored_component_name(&self, tax_code: &str, component: &TaxComponent) -> Option<String> {
        self.pinned.cartridge.stored_component_name(
            self.pinned.module_version,
            tax_code,
            cart_role_of(component.role),
            &component.rule_version_ids,
        )
    }

    /// The pinned cartridge's turnover watch for this vault, with the limit its rule holds
    /// on `date` as the rule writes it (`None` when no version is in force or the key is
    /// missing).
    #[must_use]
    pub fn turnover_watch(&self, date: &str) -> Option<(aurion_cartridge_api::TurnoverWatch, Option<String>)> {
        let pinned = &self.pinned;
        let watch = pinned.cartridge.turnover_watch(pinned.module_version, &self.configuration)?;
        let limit = self.rule_text(&watch.rule_id, date, &watch.limit_key);
        Some((watch, limit))
    }

    /// The text under `key` of the rule version in force on `date`.
    fn rule_text(&self, rule_id: &str, date: &str, key: &str) -> Option<String> {
        self.pinned
            .resolve(rule_id, date)
            .and_then(|rule| serde_json::from_str::<serde_json::Value>(&rule.payload).ok())
            .and_then(|payload| payload.get(key)?.as_str().map(str::to_owned))
    }

    /// The pinned cartridge's flag on routed tax, with the limit its rule holds on `date`
    /// (`None` when it cannot be read) (S17).
    #[must_use]
    pub fn routed_watch(&self, date: &str) -> Option<(aurion_cartridge_api::RoutedWatch, Option<String>)> {
        let watch = self.pinned.cartridge.routed_watch(self.pinned.module_version)?;
        let limit = self.rule_text(&watch.rule_id, date, &watch.limit_key);
        Some((watch, limit))
    }

    /// The date that chose the period of a stored component, when the cartridge names it (S17).
    #[must_use]
    pub fn routed_from(
        &self,
        document_type: DocumentType,
        role: TaxRole,
        dates: &DocumentDates,
        reference_override: Option<Date>,
    ) -> Option<Date> {
        self.pinned
            .cartridge
            .routed_from(
                self.pinned.module_version,
                kind_of(document_type)?,
                cart_role_of(role),
                &dates_of(dates),
                reference_override.map(|date| date.to_string()).as_deref(),
            )?
            .parse()
            .ok()
    }

    /// The vault's value of one cartridge setting, when the Owner has set it.
    #[must_use]
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.configuration.0.get(key).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// The dated return layouts of the pinned cartridge at its module version (S11).
    #[must_use]
    pub fn report_map(&self) -> Option<&'static str> {
        self.pinned.cartridge.report_map(self.pinned.module_version)
    }

    /// The dated statement layouts of the overlay pinned beside (S26).
    #[must_use]
    pub fn overlay_report_map(&self) -> Option<&'static str> {
        let overlay = self.pinned.overlay.as_ref()?;
        overlay.cartridge.report_map(overlay.module_version)
    }

    /// The id of the pinned national cartridge.
    #[must_use]
    pub fn national_id(&self) -> &str {
        &self.pinned.national.0
    }

    /// The obligation codes of the pinned cartridge (S11).
    #[must_use]
    pub fn obligations(&self) -> Vec<String> {
        self.pinned
            .cartridge
            .obligations()
            .into_iter()
            .map(|obligation| obligation.0)
            .collect()
    }

    /// The tax codes the pinned cartridge offers.
    #[must_use]
    pub fn tax_codes(&self) -> Vec<aurion_cartridge_api::CartTaxCode> {
        self.pinned.cartridge.tax_codes()
    }

    /// The id of the pinned cartridge.
    #[must_use]
    pub fn cartridge_id(&self) -> &str {
        &self.pinned.cartridge_id
    }

    /// The pin set this determiner computes under.
    #[must_use]
    pub fn pin_set_id(&self) -> i64 {
        self.pinned.pin_set_id
    }

    fn account_for(
        &self,
        component: &ComputedComponent,
        tax_code: &str,
    ) -> Result<Option<AccountId>, DeterminerError> {
        let Some(role) = component.account_role.as_deref() else {
            return Ok(None);
        };
        let code = self
            .pinned
            .roles
            .resolve(role, Some(&component.component), Some(tax_code))
            .ok_or(DeterminerError::UnsupportedTreatment)?;
        self.pinned
            .accounts
            .get(code)
            .copied()
            .map(Some)
            .ok_or(DeterminerError::UnsupportedTreatment)
    }
}

impl PinnedTaxDeterminer {
    fn release_account(&self, role: &str) -> Result<AccountId, DeterminerError> {
        let code = self
            .pinned
            .roles
            .resolve(role, None, None)
            .ok_or(DeterminerError::UnsupportedTreatment)?;
        self.pinned
            .accounts
            .get(code)
            .copied()
            .ok_or(DeterminerError::UnsupportedTreatment)
    }
}

impl TaxDeterminer for PinnedTaxDeterminer {
    fn release_accounts(&self) -> Result<ReleaseAccounts, DeterminerError> {
        Ok(ReleaseAccounts {
            deferred_output: self.release_account("deferred_output_tax")?,
            output: self.release_account("output_tax")?,
            // A pack that defers no input tax (Germany's receipts basis) names no account
            // for it; no component ever posts there, so the input account stands in.
            deferred_input: self
                .release_account("deferred_input_tax")
                .or_else(|_| self.release_account("input_tax"))?,
            input: self.release_account("input_tax")?,
        })
    }

    fn tax_for_document(&self, request: &TaxRequest) -> Result<TaxResult, DeterminerError> {
        let pinned = &self.pinned;
        let kind = kind_of(request.document_type).ok_or(DeterminerError::UnsupportedTreatment)?;
        let mut lines = Vec::with_capacity(request.lines.len());
        for line in &request.lines {
            if line.code.retired {
                return Err(DeterminerError::TaxCodeRetired);
            }
            lines.push(CartLine {
                amount: line.amount,
                tax_code: line
                    .cartridge_code
                    .clone()
                    .ok_or(DeterminerError::UnsupportedTreatment)?,
                original_reference_date: line.original_reference_date.map(|date| date.to_string()),
            });
        }
        let mut configuration = self.configuration.clone();
        for (index, line) in request.lines.iter().enumerate() {
            if let Some(date) = line.reference_date_override {
                configuration.0.insert(line_fact_key(index, REFERENCE_OVERRIDE_FACT), date.to_string());
            }
            for (category, value) in line.tracking.iter().filter_map(|id| self.tracking.get(id)) {
                configuration.0.insert(line_fact_key(index, category), value.clone());
            }
        }
        let mut facts = TaxFacts {
            kind,
            dates: dates_of(&request.dates),
            party: party_of(request.party.as_ref()),
            lines,
            price_mode: match request.price_mode {
                PriceMode::Exclusive => CartPriceMode::Exclusive,
                PriceMode::Inclusive => CartPriceMode::Inclusive,
            },
            configuration,
        };
        // A module that maps the overlay's facts gets them first (S25).
        let asked = pinned
            .overlay
            .as_ref()
            .zip(pinned.cartridge.overlay_inputs(pinned.module_version, &facts));
        let found = match &asked {
            Some((overlay, inputs)) => overlay.ask(&facts, inputs.clone())?,
            None => Vec::new(),
        };
        for (index, (fact, _)) in found.iter().enumerate() {
            facts.configuration.0.insert(line_fact_key(index, OVERLAY_FACT), fact.as_str().to_owned());
        }
        let needs = pinned
            .cartridge
            .rule_needs(pinned.module_version, &facts)
            .map_err(error_of)?;
        let mut computed_dates: Vec<Date> = Vec::new();
        let mut applied_dates: Vec<Date> = Vec::new();
        let mut rules = Vec::with_capacity(needs.lines.len());
        for (index, (need, line)) in needs.lines.iter().zip(&request.lines).enumerate() {
            let computed: Date = need.reference_date.parse().map_err(|_| {
                DeterminerError::Tax(L2TaxError::Money(aurion_money::MoneyError::InvalidAmount))
            })?;
            // A human's override replaces the computed date (06 section 4.3).
            let applied = line.reference_date_override.unwrap_or(computed);
            let mut resolved = Vec::new();
            for rule_id in &need.rule_ids {
                resolved.push(
                    pinned
                        .resolve(rule_id, &applied.to_string())
                        .ok_or(DeterminerError::NoRuleInForce)?,
                );
            }
            let cartridge = &pinned.cartridge;
            if line.reference_date_override.is_none() && cartridge.refuses_straddle(pinned.module_version) {
                let others = [request.dates.document_date, request.dates.supply_date, line.original_reference_date];
                let straddles = others.into_iter().flatten().any(|other| {
                    need.rule_ids.iter().zip(&resolved).any(|(rule_id, applied_rule)| {
                        pinned.resolve(rule_id, &other.to_string()).is_none_or(|there| there.version_id != applied_rule.version_id)
                    })
                });
                if straddles {
                    return Err(DeterminerError::UnsupportedTreatment);
                }
            }
            if let Some((_, own)) = found.get(index) {
                resolved.extend(own.iter().cloned());
            }
            computed_dates.push(computed);
            applied_dates.push(applied);
            rules.push(LineRules { rules: resolved });
        }
        let treatment = pinned
            .cartridge
            .determine_tax(pinned.module_version, &facts, &rules)
            .map_err(error_of)?;
        let components = pinned
            .cartridge
            .compute_tax(pinned.module_version, &treatment, &facts, &rules)
            .map_err(error_of)?;

        let mut results = Vec::with_capacity(request.lines.len());
        let mut sides = Vec::new();
        for (index, line) in facts.lines.iter().enumerate() {
            let own: Vec<&ComputedComponent> = components
                .iter()
                .filter(|component| component.line == index)
                .collect();
            if let (Some(date), false) = (applied_dates.get(index), own.is_empty()) {
                let reverse = own.iter().all(|component| {
                    matches!(component.role, CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput)
                });
                let recap = pinned
                    .cartridge
                    .recap_date(pinned.module_version, &facts, index, &date.to_string());
                sides.push((*date, reverse, recap));
            }
            // A line the cartridge gives no component (outside the scope of the tax) keeps its
            // amount as its net, with the sign a credit note's components carry.
            let net = match own.first() {
                Some(first) => first.base,
                None if kind.is_credit_note() => Money {
                    minor: line.amount.minor.checked_neg().ok_or(DeterminerError::Tax(L2TaxError::Overflow))?,
                    currency: line.amount.currency,
                },
                None => line.amount,
            };
            let mut tax = 0_i64;
            let mut entries = Vec::new();
            for component in &own {
                // Reverse-charge components change no amount owed.
                if !matches!(
                    component.role,
                    CartRole::ReverseChargeOutput | CartRole::ReverseChargeInput
                ) {
                    tax = tax
                        .checked_add(component.tax.minor)
                        .ok_or(DeterminerError::Tax(L2TaxError::Overflow))?;
                }
                entries.push(LineComponent {
                    component: TaxComponent {
                        component_id: component.component_id,
                        role: tax_role_of(component.role),
                        base_minor: component.base.minor,
                        tax_minor: component.tax.minor,
                        rate: component.rate.clone(),
                        rule_version_ids: component.rule_version_ids.clone(),
                        deferred: matches!(
                            component.role,
                            CartRole::DeferredOutput | CartRole::DeferredInput
                        ),
                        obligation_periods: Vec::<ObligationPeriod>::new(),
                    },
                    account: self.account_for(component, &line.tax_code)?,
                });
            }
            let money = |minor: i64| Money {
                minor,
                currency: net.currency,
            };
            let gross = net
                .minor
                .checked_add(tax)
                .ok_or(DeterminerError::Tax(L2TaxError::Overflow))?;
            results.push(LineTaxResult {
                net,
                tax: money(tax),
                gross: money(gross),
                components: entries,
            });
        }
        *self.line_sides.borrow_mut() = sides;
        Ok(TaxResult {
            lines: results,
            pin_set_id: Some(pinned.pin_set_id.to_string()),
            // The deciding module first: it is the one a recomputation runs.
            module_versions: std::iter::once((&pinned.cartridge_id, pinned.module_version))
                .chain((pinned.national.0 != pinned.cartridge_id).then_some((&pinned.national.0, pinned.national.1)))
                .chain(asked.as_ref().map(|(overlay, _)| (&overlay.id, overlay.module_version)))
                .map(|(id, version)| format!("{id}:{version}"))
                .collect(),
            reference_dates: applied_dates,
            computed_dates,
        })
    }

    fn statutory_period_for(
        &self,
        request: &PeriodRequest,
    ) -> Result<Vec<ObligationPeriod>, DeterminerError> {
        // A module with no statutory periods of its own (UK module version 1) refuses with
        // `UnsupportedTreatment` below, and the manual rule applies.
        let pinned = &self.pinned;
        let obligations = pinned.cartridge.obligations();
        if obligations.is_empty() {
            return ManualTaxDeterminer.statutory_period_for(request);
        }
        let event = match request.cause {
            aurion_l2_subledger::documents::PeriodCause::Document => PeriodEvent::Document,
            aurion_l2_subledger::documents::PeriodCause::Reversal => PeriodEvent::Reversal,
            aurion_l2_subledger::documents::PeriodCause::Release => PeriodEvent::Release,
        };
        let input_side = matches!(
            request.document_type,
            DocumentType::PurchaseBill
                | DocumentType::PurchaseCreditNote
                | DocumentType::BankSpend
        );
        let reference = request.reference_date.unwrap_or(request.dates.date);
        // A purchase document is asked about once per kind of line on this date: ordinary
        // input tax, and tax the recipient owes. Two answers that differ refuse the commit.
        let mut roles = Vec::new();
        if input_side && event == PeriodEvent::Document {
            for (date, reverse, _) in self.line_sides.borrow().iter() {
                let role = if *reverse { CartRole::ReverseChargeInput } else { CartRole::InputRecoverable };
                if *date == reference && !roles.contains(&role) {
                    roles.push(role);
                }
            }
        }
        if roles.is_empty() {
            roles.push(if input_side { CartRole::InputRecoverable } else { CartRole::Output });
        }
        // A document whose period follows a date of its own (a German credit note).
        let own_date = (event == PeriodEvent::Document)
            .then(|| kind_of(request.document_type))
            .flatten()
            .and_then(|kind| {
                pinned
                    .cartridge
                    .period_date(pinned.module_version, kind, &dates_of(&request.dates))
            });
        let mut assigned = Vec::new();
        for obligation in obligations {
            // A vault released from the return has no period of it to give.
            if !pinned
                .cartridge
                .period_applies(pinned.module_version, &obligation, &self.configuration)
            {
                continue;
            }
            // The statement holds only the lines the module flags; a document with other
            // lines on the same date belongs on two documents. Reversals and releases keep
            // the periods their components were posted with.
            let mut asked: Vec<(CartRole, String)> = roles
                .iter()
                .map(|role| (*role, own_date.clone().unwrap_or_else(|| reference.to_string())))
                .collect();
            if obligation.0 == RECAP {
                let sides = self.line_sides.borrow();
                let here = sides.iter().filter(|side| side.0 == reference);
                let flagged: Vec<&String> = here.clone().filter_map(|side| side.2.as_ref()).collect();
                if event != PeriodEvent::Document || flagged.is_empty() {
                    continue;
                }
                if flagged.len() != here.count() {
                    return Err(DeterminerError::UnsupportedTreatment);
                }
                asked = flagged.into_iter().map(|date| (roles[0], date.clone())).collect();
            }
            let candidates: Vec<&StatutoryPeriodView> = self
                .periods
                .iter()
                .filter(|view| view.obligation == obligation.0)
                .collect();
            let mut ordered = candidates.clone();
            ordered.sort_by_key(|view| view.start);
            let mut facts = PeriodFacts {
                event,
                date: request.dates.date.to_string(),
                reference_date: asked[0].1.clone(),
                received_date: request.dates.received_date.map(|date| date.to_string()),
                role: roles[0],
                periods: ordered
                    .iter()
                    .map(|view| CartPeriod {
                        code: view.code.clone(),
                        start: view.start.to_string(),
                        end: view.end.to_string(),
                        state: match view.state {
                            StatutoryPeriodState::Open => CartPeriodState::Open,
                            StatutoryPeriodState::Prepared => CartPeriodState::Prepared,
                            StatutoryPeriodState::Finalised => CartPeriodState::Finalised,
                        },
                    })
                    .collect(),
            };
            let mut assignment = None;
            for (role, date) in &asked {
                facts.role = *role;
                facts.reference_date.clone_from(date);
                let next = match pinned.cartridge.statutory_period_of(
                    pinned.module_version,
                    &obligation,
                    &facts,
                ) {
                    Ok(next) => next,
                    Err(CartTaxError::UnsupportedTreatment) => {
                        return ManualTaxDeterminer.statutory_period_for(request);
                    }
                    Err(CartTaxError::NoStatutoryPeriod) => {
                        return Err(DeterminerError::NoStatutoryPeriod);
                    }
                    Err(other) => return Err(error_of(other)),
                };
                // One date, two periods: the lines belong on two documents.
                if assignment.as_ref().is_some_and(|first| *first != next) {
                    return Err(DeterminerError::NoStatutoryPeriod);
                }
                assignment = Some(next);
            }
            let assignment = assignment.ok_or(DeterminerError::NoStatutoryPeriod)?;
            let period = ordered
                .iter()
                .find(|view| view.code == assignment.period_code)
                .ok_or(DeterminerError::NoStatutoryPeriod)?;
            assigned.push(ObligationPeriod {
                obligation: obligation.0.clone(),
                period_id: period.statutory_period_id.to_string(),
            });
        }
        Ok(assigned)
    }
}

/// The category and name of every tracking value of the book, by id.
fn tracking_names(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<std::collections::HashMap<TrackingValueId, (String, String)>, LedgerError> {
    Ok(chart::list_tracking(ledger)?
        .into_iter()
        .flat_map(|category| {
            category
                .values
                .into_iter()
                .map(move |value| (value.value_id, (category.name.clone(), value.name)))
        })
        .collect())
}

/// What `reproduce` recomputed for one document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reproduced {
    /// The recomputed components, line by line, with the stored shape.
    pub components: Vec<(i64, TaxComponent)>,
    /// Whether they equal the components the document stored.
    pub equals_stored: bool,
}

/// Why a document could not be reproduced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReproduceError {
    /// The document is unknown, or carries no cartridge tax.
    NotTaxed,
    /// The stored module version is not compiled into this build.
    ModuleVersionUnknown(String),
    /// A stored rule version is no longer in the vault.
    VersionMissing(String),
    /// The cartridge refused.
    Determiner(DeterminerError),
    /// An L1 or L2 read failed.
    Ledger(String),
}

/// `l3.tax_module.reproduce`: recomputes a posted document for audit with the module
/// version it stored, the rule versions it stored and the vault's copy of them: never
/// the current pin set (INV-C04).
///
/// # Errors
/// See [`ReproduceError`].
pub fn reproduce(
    ledger: &(impl LedgerRead + ?Sized),
    document: DocumentId,
) -> Result<Reproduced, ReproduceError> {
    let ledger_error = |error: &dyn std::fmt::Debug| ReproduceError::Ledger(format!("{error:?}"));
    let book = chart::book(ledger).map_err(|error| ledger_error(&error))?;
    let view = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )
    .map_err(|error| ledger_error(&error))?
    .into_iter()
    .find(|candidate| candidate.document_id == document)
    .ok_or(ReproduceError::NotTaxed)?;
    let header = &view.intent.header;
    let (Some(pin_set_text), Some(module_text)) = (
        header.pin_set_id.as_deref(),
        header.module_versions.first().cloned(),
    ) else {
        return Err(ReproduceError::NotTaxed);
    };
    let kind = kind_of(header.document_type).ok_or(ReproduceError::NotTaxed)?;
    let pin_set_id: i64 = pin_set_text.parse().map_err(|_| ReproduceError::NotTaxed)?;
    let (cartridge_id, module_version) = module_text
        .split_once(':')
        .and_then(|(id, number)| Some((id.to_owned(), number.parse::<u64>().ok()?)))
        .ok_or_else(|| ReproduceError::ModuleVersionUnknown(module_text.clone()))?;
    let cartridge = compiled_cartridges()
        .into_iter()
        .find(|candidate| candidate.id() == cartridge_id)
        .filter(|candidate| candidate.module_versions().contains(&module_version))
        .ok_or_else(|| ReproduceError::ModuleVersionUnknown(module_text.clone()))?;
    let pinned = load_pinned(ledger, pin_set_id)
        .map_err(|error| ledger_error(&error))?
        .ok_or(ReproduceError::NotTaxed)?;

    let draft = posted_draft(ledger, document)
        .map_err(|error| ledger_error(&error))?
        .ok_or(ReproduceError::NotTaxed)?;
    let contact = document_contact(ledger, document).map_err(|error| ledger_error(&error))?;
    let party = match contact {
        Some(contact) => Some(party_facts(ledger, contact).map_err(|error| ledger_error(&error))?),
        None => None,
    };
    // The reference date each line applied, as the document stored it.
    let records: Value =
        serde_json::from_str(header.reference_date_overrides.as_deref().unwrap_or("[]"))
            .map_err(|_| ReproduceError::NotTaxed)?;
    let stored_date = |index: usize| -> Option<String> {
        records
            .as_array()?
            .iter()
            .find(|record| record["line"].as_u64() == usize_u64(index))
            .and_then(|record| record["reference_date"].as_str())
            .map(str::to_owned)
    };
    let mut lines = Vec::new();
    for line in &draft.lines {
        let amount = aurion_money::parse(&line.amount).map_err(|error| ledger_error(&error))?;
        let tax_code_id = line.tax_code_id.ok_or(ReproduceError::NotTaxed)?;
        let code = cartridge_code_of(ledger, tax_code_id).ok_or(ReproduceError::NotTaxed)?;
        lines.push(CartLine {
            amount,
            tax_code: code,
            original_reference_date: None,
        });
    }
    let mut facts = TaxFacts {
        kind,
        dates: dates_of(&header.dates),
        party: party_of(party.as_ref()),
        lines,
        price_mode: match draft.price_mode {
            PriceMode::Exclusive => CartPriceMode::Exclusive,
            PriceMode::Inclusive => CartPriceMode::Inclusive,
        },
        // The configuration the document was computed under is not stored in S10: the
        // defaults of the schema apply, and the setting that matters (rounding) is
        // recoverable from the stored amounts.
        configuration: ConfigurationValues::default(),
    };
    // The overlay's facts, from the module that found them.
    let beside = pinned.overlay.as_ref().and_then(|overlay| {
        let stored = header.module_versions.iter().filter_map(|text| text.split_once(':'));
        let number = stored.into_iter().find(|(id, _)| *id == overlay.id)?.1;
        Some((overlay, number.parse::<u64>().ok()))
    });
    if let Some((overlay, number)) = beside {
        let number = number
            .filter(|number| overlay.cartridge.module_versions().contains(number))
            .ok_or_else(|| ReproduceError::ModuleVersionUnknown(format!("{}:?", overlay.id)))?;
        let ids = (0..facts.lines.len()).map(|index| {
            view.intent
                .tax_components
                .iter()
                .filter(|entry| usize_u64(index) == u64::try_from(entry.line_index).ok())
                .flat_map(|entry| &entry.component.rule_version_ids)
                .collect()
        });
        let found = overlay.stored_facts(number, kind, ids);
        facts.configuration.0.extend(found.0);
    }
    // The stored version ids of each line come from its stored components.
    let mut rules = Vec::new();
    for (index, _) in facts.lines.iter().enumerate() {
        let index_i64 = i64::try_from(index).unwrap_or(0);
        let mut resolved: Vec<ResolvedRule> = Vec::new();
        for entry in view
            .intent
            .tax_components
            .iter()
            .filter(|entry| entry.line_index == index_i64)
        {
            for id in &entry.component.rule_version_ids {
                if resolved.iter().any(|rule| &rule.version_id == id) {
                    continue;
                }
                let rule_id = rule_of_version_id(id)
                    .ok_or_else(|| ReproduceError::VersionMissing(id.clone()))?;
                let stored = pinned
                    .stored(id)
                    .filter(|stored| stored.rule_id == rule_id)
                    .ok_or_else(|| ReproduceError::VersionMissing(id.clone()))?;
                resolved.push(ResolvedRule {
                    rule_id: rule_id.to_owned(),
                    version_id: id.clone(),
                    payload: stored.payload.clone(),
                });
            }
        }
        rules.push(LineRules { rules: resolved });
    }
    let _ = stored_date;
    let treatment = cartridge
        .determine_tax(module_version, &facts, &rules)
        .map_err(|error| ReproduceError::Determiner(error_of(error)))?;
    let computed = cartridge
        .compute_tax(module_version, &treatment, &facts, &rules)
        .map_err(|error| ReproduceError::Determiner(error_of(error)))?;
    let components: Vec<(i64, TaxComponent)> = computed
        .iter()
        .map(|component| {
            (
                i64::try_from(component.line).unwrap_or(0),
                TaxComponent {
                    component_id: component.component_id,
                    role: tax_role_of(component.role),
                    base_minor: component.base.minor,
                    tax_minor: component.tax.minor,
                    rate: component.rate.clone(),
                    rule_version_ids: component.rule_version_ids.clone(),
                    deferred: matches!(
                        component.role,
                        CartRole::DeferredOutput | CartRole::DeferredInput
                    ),
                    obligation_periods: Vec::new(),
                },
            )
        })
        .collect();
    let stored: Vec<(i64, TaxComponent)> = view
        .intent
        .tax_components
        .iter()
        .map(|entry| (entry.line_index, entry.component.clone()))
        .collect();
    let same = |a: &TaxComponent, b: &TaxComponent| {
        (
            a.component_id,
            a.role,
            a.base_minor,
            a.tax_minor,
            &a.rule_version_ids,
        ) == (
            b.component_id,
            b.role,
            b.base_minor,
            b.tax_minor,
            &b.rule_version_ids,
        )
    };
    let equals_stored = components.len() == stored.len()
        && components
            .iter()
            .zip(&stored)
            .all(|(a, b)| a.0 == b.0 && same(&a.1, &b.1));
    Ok(Reproduced {
        components,
        equals_stored,
    })
}

fn usize_u64(index: usize) -> Option<u64> {
    u64::try_from(index).ok()
}

fn cartridge_code_of(
    ledger: &(impl LedgerRead + ?Sized),
    id: aurion_l2_subledger::ids::TaxCodeId,
) -> Option<String> {
    ledger
        .read_sql()
        .query_row(
            "SELECT cartridge_code FROM l2_tax_code_version WHERE tax_code_id = ?1 \
             ORDER BY version DESC LIMIT 1",
            [id.raw()],
            |row| row.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
}

/// One posted document that would price differently after a pin-set change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriftEntry {
    /// The document.
    pub document_id: DocumentId,
    /// The rule version ids it stored.
    pub stored: Vec<String>,
    /// The ids the new pin set resolves for the same reference dates.
    pub now_resolves: Vec<String>,
    /// The module version it stored and the latest one the build has.
    pub stored_module: String,
    /// The latest module version of its cartridge.
    pub latest_module: u64,
}

/// `l3.tax_module.drift_report`: the posted cartridge documents whose stored rule
/// versions differ from what `current_pin_set` resolves for the same tax reference
/// dates, and those whose module version is not the latest. Read-only: nothing is
/// reposted or recomputed.
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub fn drift_report(
    ledger: &(impl LedgerRead + ?Sized),
    current_pin_set: i64,
) -> Result<Vec<DriftEntry>, LedgerError> {
    let book = chart::book(ledger)?;
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: None,
        },
    )?;
    let Some(now) = load_pinned(ledger, current_pin_set)? else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    for document in documents {
        let header = &document.intent.header;
        let Some(module) = header.module_versions.first().cloned() else {
            continue;
        };
        let Some(records) = header
            .reference_date_overrides
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
        else {
            continue;
        };
        let mut stored = Vec::new();
        let mut resolved = Vec::new();
        for entry in &document.intent.tax_components {
            let date = records
                .as_array()
                .and_then(|list| {
                    list.iter()
                        .find(|record| record["line"].as_i64() == Some(entry.line_index))
                })
                .and_then(|record| record["reference_date"].as_str())
                .map(str::to_owned);
            for id in &entry.component.rule_version_ids {
                stored.push(id.clone());
                let again = match (&date, rule_of_version_id(id)) {
                    // shortcut: an overlay rule is resolved on the line's date, not the
                    // overlay's own; give it its own date when a dated overlay rule drifts.
                    (Some(date), Some(rule)) => now
                        .resolve(rule, date)
                        .or_else(|| now.overlay.as_ref()?.resolve(rule, date))
                        .map(|rule| rule.version_id),
                    _ => None,
                };
                resolved.push(again.unwrap_or_else(|| "none".to_owned()));
            }
        }
        let latest = now
            .cartridge
            .module_versions()
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        let stored_number = module
            .split_once(':')
            .and_then(|(_, number)| number.parse::<u64>().ok())
            .unwrap_or(0);
        if stored != resolved || stored_number != latest {
            entries.push(DriftEntry {
                document_id: document.document_id,
                stored,
                now_resolves: resolved,
                stored_module: module,
                latest_module: latest,
            });
        }
    }
    Ok(entries)
}

/// Whether the vault's current pin set has a cartridge that decides tax.
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub fn pinned_cartridge_decides_tax(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<bool, LedgerError> {
    let Some(pin_set_id) = current_pin_set(ledger)? else {
        return Ok(false);
    };
    Ok(load_pinned(ledger, pin_set_id)?.is_some())
}

/// A cartridge's tax codes with their sales or purchase side, for the vault's current
/// pin set; empty when no cartridge that decides tax is pinned.
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub fn pinned_tax_codes(
    ledger: &(impl LedgerRead + ?Sized),
) -> Result<Vec<aurion_cartridge_api::CartTaxCode>, LedgerError> {
    let Some(pin_set_id) = current_pin_set(ledger)? else {
        return Ok(Vec::new());
    };
    Ok(load_pinned(ledger, pin_set_id)?
        .map(|pinned| pinned.cartridge.tax_codes())
        .unwrap_or_default())
}
