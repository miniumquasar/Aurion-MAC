//! The cartridge API: the types and functions a cartridge crate implements
//! and the L3 host calls (S09, 06_CARTRIDGE_CONTRACT.md section 7).
//!
//! The crate does no input or output: no file, no network, no clock, no
//! random source and no float (INV-C09). It depends only on `aurion-money`.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

pub mod overlay;
pub mod release;
pub mod tax;

pub use crate::overlay::{
    ENTITY_STATE, ENTITY_VAT_IDENTIFIED, OVERLAY_FACT, OVERLAY_MOVEMENT, OVERLAY_SERVICE_RULE,
    OverlayFact, PartyIdentifierCheck, PartyIdentifierFacts, RECAP, ServiceSide,
};
pub use crate::release::{
    CartDueDate, CartPeriod, CartPeriodState, PeriodAssignment, PeriodEvent, PeriodFacts, ReturnFacts,
    CodeBox, CodeBoxes, DraftFacts, ReturnComponent, ReturnLine, ReviewFigure, RoutedAmount, RoutedWatch, TurnoverWatch,
    release_step, released_to_date, round_to_unit,
};
pub use crate::tax::{
    CartDates, CartDocumentKind, CartIdentifierState, CartLevel, CartLine, CartPartyFacts,
    CartPartyKind, CartPriceMode, CartRole, CartTaxCode, ComputedComponent, LineNeed, LineRules,
    LineTreatment, ResolvedRule, RoundingSpec, RuleNeeds, TaxError, TaxFacts, TaxTreatment,
    TreatmentPart,
    line_fact_key,
    REFERENCE_OVERRIDE_FACT,
};

/// The kind of a cartridge (06 section 2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartridgeKind {
    National,
    Overlay,
    Adapter,
}

impl CartridgeKind {
    /// The manifest spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            CartridgeKind::National => "national",
            CartridgeKind::Overlay => "overlay",
            CartridgeKind::Adapter => "adapter",
        }
    }

    /// The kind written in a manifest, or `None`.
    pub fn parse(text: &str) -> Option<CartridgeKind> {
        match text {
            "national" => Some(CartridgeKind::National),
            "overlay" => Some(CartridgeKind::Overlay),
            "adapter" => Some(CartridgeKind::Adapter),
            _ => None,
        }
    }
}

/// An obligation a cartridge declares, for example a VAT return (06 7.6).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObligationId(pub String);

/// The value kind of a configuration key (06 7.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigKind {
    /// `true` or `false`.
    Bool,
    /// One of the listed values.
    Choice(Vec<String>),
    /// Any text.
    Text,
}

/// One configuration key a pack declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigKey {
    pub key: String,
    pub kind: ConfigKind,
    pub default: String,
}

/// The configuration keys a pack declares, in its manifest.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ConfigurationSchema {
    pub keys: Vec<ConfigKey>,
}

/// The values of a cartridge's configuration, by key.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ConfigurationValues(pub BTreeMap<String, String>);

/// A reason `check_configuration` refuses a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    pub key: String,
    pub reason: String,
}

/// The issues with `values` against the keys of `schema`: a key the schema
/// does not declare, and a value its kind does not allow. A pure helper that
/// a cartridge's `check_configuration` starts from.
pub fn check_against_schema(
    schema: &ConfigurationSchema,
    values: &ConfigurationValues,
) -> Vec<ConfigIssue> {
    let mut issues = Vec::new();
    for (key, value) in &values.0 {
        let Some(declared) = schema.keys.iter().find(|declared| &declared.key == key) else {
            issues.push(ConfigIssue {
                key: key.clone(),
                reason: "the pack declares no such key".to_owned(),
            });
            continue;
        };
        let allowed = match &declared.kind {
            ConfigKind::Bool => value == "true" || value == "false",
            ConfigKind::Choice(choices) => choices.contains(value),
            ConfigKind::Text => true,
        };
        if !allowed {
            issues.push(ConfigIssue {
                key: key.clone(),
                reason: format!("{value} is not an allowed value"),
            });
        }
    }
    issues
}

/// A compiled-in cartridge: its identity and its pure checks. A cartridge
/// reads no setting, file or database itself (INV-C09).
pub trait Cartridge {
    /// The id of the cartridge, equal to the manifest `cartridge_id`.
    fn id(&self) -> &str;
    fn kind(&self) -> CartridgeKind;
    /// The module versions compiled into this cartridge.
    fn module_versions(&self) -> &[u64];
    /// `l3.cartridge_api.check_configuration`: the issues with `values`
    /// against the keys the pinned pack declares; empty when all are valid.
    fn check_configuration(
        &self,
        schema: &ConfigurationSchema,
        values: &ConfigurationValues,
    ) -> Vec<ConfigIssue>;

    /// `l3.cartridge_api.guided_change`: why moving `key` from `from` to `to` must go through
    /// a guided step of the cartridge instead of a plain setting change; `None` when it need
    /// not. The law of the change stays in the cartridge (owner decision of 13 December 2026).
    fn guided_change(&self, _key: &str, _from: &str, _to: &str) -> Option<String> {
        None
    }

    /// What the cartridge refuses in the rules of a pack of its own, beyond their form: each
    /// version that is not a tombstone is given with its payload. The reason refuses the
    /// whole pack (`ContentInvalid`).
    fn check_pack_rules(&self, _module_version: u64, _rules: &[ResolvedRule]) -> Result<(), String> {
        Ok(())
    }

    /// `l3.cartridge_api.determine_overlay_fact` (06 section 11): the fact an overlay finds
    /// on each line. The host asks the overlay first; only the national module returns
    /// components.
    fn determine_overlay_fact(
        &self,
        _module_version: u64,
        _facts: &TaxFacts,
        _rules: &[LineRules],
    ) -> Result<Vec<OverlayFact>, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// What a national module tells the overlay about a document: the line and entity
    /// values named in `overlay`. `None`, the default, is a module version that maps no
    /// fact: the overlay is then not asked.
    fn overlay_inputs(&self, _module_version: u64, _facts: &TaxFacts) -> Option<ConfigurationValues> {
        None
    }

    /// The fact an overlay found on a posted line, read back from the rule version ids the
    /// line's components stored (INV-C04): no setting and no contact is consulted.
    fn stored_fact(&self, _module_version: u64, _rule_version_ids: &[String], _kind: CartDocumentKind) -> OverlayFact {
        OverlayFact::None
    }

    /// The date that picks the `recap` period of line `line`, given its tax reference date;
    /// `None` for a line that is not on the recapitulative statement.
    fn recap_date(&self, _module_version: u64, _facts: &TaxFacts, _line: usize, _reference: &str) -> Option<String> {
        None
    }

    /// The goods total of a quarter above which a quarterly filer of the recapitulative
    /// statement must file monthly, in minor units; `None` when the question does not arise.
    fn recap_goods_limit(&self, _module_version: u64, _configuration: &ConfigurationValues) -> Option<i64> {
        None
    }

    /// The rule ids `check_party_identifier` reads; none for a cartridge that checks no
    /// identifier.
    fn identifier_needs(&self, _module_version: u64) -> Vec<String> {
        Vec::new()
    }

    /// `l3.cartridge_api.check_party_identifier` (06 section 7.1): the form of a contact's
    /// tax identifier against pack data the host resolved (`rules`, in the order of
    /// `identifier_needs`). Pure and offline.
    fn check_party_identifier(
        &self,
        _module_version: u64,
        _facts: &PartyIdentifierFacts,
        _rules: &[ResolvedRule],
    ) -> PartyIdentifierCheck {
        PartyIdentifierCheck::Refused("this cartridge checks no tax identifier".to_owned())
    }

    /// The tax codes the cartridge offers (S10); none for a cartridge that
    /// does not decide tax.
    fn tax_codes(&self) -> Vec<CartTaxCode> {
        Vec::new()
    }

    /// `l3.cartridge_api.rule_needs` (06 section 7.1): the tax reference date of
    /// each line and the rule ids it needs, at `module_version`.
    fn rule_needs(&self, _module_version: u64, _facts: &TaxFacts) -> Result<RuleNeeds, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// Whether a line is refused, unless a human overrides its reference date, when a rule
    /// it needs resolves another version on another of its dates (supply, invoice, the
    /// original of a credit note): a rate change the module does not decide (S31).
    fn refuses_straddle(&self, _module_version: u64) -> bool {
        false
    }

    /// `l3.cartridge_api.determine_tax`: the treatment of each line, given the
    /// versions the host resolved for each line.
    fn determine_tax(
        &self,
        _module_version: u64,
        _facts: &TaxFacts,
        _rules: &[LineRules],
    ) -> Result<TaxTreatment, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// The name of the component a tax code of this cartridge gives a line (`out.std`,
    /// `rc.srv`, ...), which the box selectors of a return draft use (06 section 7.8).
    fn component_name(&self, _module_version: u64, _tax_code: &str) -> Option<String> {
        None
    }

    /// The name of one stored component of a line, for a tax code that gives its line more
    /// than one (S32): the default is the name of the code.
    fn stored_component_name(
        &self,
        module_version: u64,
        tax_code: &str,
        _role: CartRole,
        _rule_version_ids: &[String],
    ) -> Option<String> {
        self.component_name(module_version, tax_code)
    }

    /// The text of the dated return layouts of the cartridge at `module_version` (06 section
    /// 7.8); none for a cartridge that has no return.
    fn report_map(&self, _module_version: u64) -> Option<&'static str> {
        None
    }

    /// The obligations the cartridge declares (06 section 7.6); none for a cartridge that
    /// has no statutory periods.
    fn obligations(&self) -> Vec<ObligationId> {
        Vec::new()
    }

    /// The statutory periods of `obligation` around `date`, in the cartridge's calendar
    /// (06 section 7.6, "Calendar"); the host defines any that are missing.
    fn statutory_calendar(
        &self,
        _module_version: u64,
        _obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        _date: &str,
    ) -> Result<Vec<CartPeriod>, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// The rule ids that hold the deadline of `obligation` (06, "Deadlines (data)"); the host
    /// resolves each on the last day of a period. None for a cartridge without deadline data.
    fn deadline_needs(&self, _module_version: u64, _obligation: &ObligationId) -> Vec<String> {
        Vec::new()
    }

    /// The last day for the return of `period`, from the deadline rules the host resolved
    /// (`rules` holds those in force at the period's end); `None` when the cartridge cannot
    /// tell.
    fn due_date(
        &self,
        _module_version: u64,
        _obligation: &ObligationId,
        _configuration: &ConfigurationValues,
        _period: &CartPeriod,
        _rules: &[ResolvedRule],
    ) -> Option<CartDueDate> {
        None
    }

    /// Whether a vault with `configuration` has periods of `obligation` at all. `false`
    /// (a business released from the return) gives its components no period of the
    /// obligation; `true` with no period for a date refuses the document.
    fn period_applies(
        &self,
        _module_version: u64,
        _obligation: &ObligationId,
        _configuration: &ConfigurationValues,
    ) -> bool {
        true
    }

    /// A total of the calendar year the month-end checklist shows against a limit, for a
    /// vault with `configuration`; none by default.
    fn turnover_watch(
        &self,
        _module_version: u64,
        _configuration: &ConfigurationValues,
    ) -> Option<TurnoverWatch> {
        None
    }

    /// The date that decides the period of a document's components when it is not the
    /// line's tax reference date (a credit note whose rate follows the original supply and
    /// whose period follows its own date). `None` keeps the reference date.
    fn period_date(
        &self,
        _module_version: u64,
        _kind: CartDocumentKind,
        _dates: &CartDates,
    ) -> Option<String> {
        None
    }

    /// `l3.cartridge_api.statutory_period_of` (06 section 7.6): the period of
    /// `obligation` that a component belongs to, with the late-document rule.
    fn statutory_period_of(
        &self,
        _module_version: u64,
        _obligation: &ObligationId,
        _facts: &PeriodFacts,
    ) -> Result<PeriodAssignment, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// The date that chose the period of a stored component, so that a draft can tell one
    /// routed from a Finalised period (S17). `None` leaves the host's rule, the later of the
    /// document's date and supply date.
    fn routed_from(
        &self,
        _module_version: u64,
        _kind: CartDocumentKind,
        _role: CartRole,
        _dates: &CartDates,
        _reference_override: Option<&str>,
    ) -> Option<String> {
        None
    }

    /// The flag on routed tax above a limit, when the module has one (S17).
    fn routed_watch(&self, _module_version: u64) -> Option<RoutedWatch> {
        None
    }

    /// `l3.cartridge_api.return_lines` (06 section 7.8): the lines a box marked
    /// `code` (the corrections annex) adds to a return draft.
    fn return_lines(
        &self,
        _module_version: u64,
        _obligation: &ObligationId,
        _facts: &ReturnFacts,
    ) -> Result<Vec<ReturnLine>, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// The boxes a layout box marked `code` adds to a draft (S29), from the stored components
    /// of the period and the values of the boxes before it. `unit_minor` is one whole unit of
    /// the book's currency.
    fn code_boxes(
        &self,
        _module_version: u64,
        _box_id: &str,
        _unit_minor: i64,
        _earlier: &BTreeMap<String, i64>,
        _components: &[ReturnComponent],
        _draft: &DraftFacts<'_>,
    ) -> Result<CodeBoxes, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }

    /// `l3.cartridge_api.compute_tax`: the components of every line.
    fn compute_tax(
        &self,
        _module_version: u64,
        _treatment: &TaxTreatment,
        _facts: &TaxFacts,
        _rules: &[LineRules],
    ) -> Result<Vec<ComputedComponent>, TaxError> {
        Err(TaxError::UnsupportedTreatment)
    }
}

/// What a data file of a pack is (06 section 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentClass {
    Rules,
    ChartTemplate,
    AccountRoles,
    ReportMaps,
    LedgerPolicy,
    ClosePlan,
    Numbering,
    ChecklistRules,
    TrackingCategories,
    WatchList,
}

impl ContentClass {
    /// The manifest spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ContentClass::Rules => "rules",
            ContentClass::ChartTemplate => "chart_template",
            ContentClass::AccountRoles => "account_roles",
            ContentClass::ReportMaps => "report_maps",
            ContentClass::LedgerPolicy => "ledger_policy",
            ContentClass::ClosePlan => "close_plan",
            ContentClass::Numbering => "numbering",
            ContentClass::ChecklistRules => "checklist_rules",
            ContentClass::TrackingCategories => "tracking_categories",
            ContentClass::WatchList => "watch_list",
        }
    }

    /// The class written in a manifest, or `None`.
    pub fn parse(text: &str) -> Option<ContentClass> {
        [
            ContentClass::Rules,
            ContentClass::ChartTemplate,
            ContentClass::AccountRoles,
            ContentClass::ReportMaps,
            ContentClass::LedgerPolicy,
            ContentClass::ClosePlan,
            ContentClass::Numbering,
            ContentClass::ChecklistRules,
            ContentClass::TrackingCategories,
            ContentClass::WatchList,
        ]
        .into_iter()
        .find(|class| class.as_str() == text)
    }
}

/// One verified data file of a pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataFile {
    pub path: String,
    pub class: ContentClass,
    pub bytes: Vec<u8>,
}

/// A pack whose manifest and data files were checked (06 section 2.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedPack {
    pub cartridge_id: String,
    pub kind: CartridgeKind,
    pub pack_version: u64,
    pub module_version: u64,
    /// `YYYY-MM-DD`.
    pub covers_from: String,
    /// The national cartridge ids an overlay or adapter loads with.
    pub requires: Vec<String>,
    pub obligations: Vec<ObligationId>,
    pub configuration_schema: ConfigurationSchema,
    /// SHA-256 (lowercase hex) of the manifest bytes.
    pub manifest_digest: String,
    pub data: Vec<DataFile>,
}
