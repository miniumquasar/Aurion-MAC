//! `l3.report_maps` (S11, 06 section 7.8): the return draft of a statutory period, built from
//! stored tax components.
//!
//! A layout is dated data of the cartridge: boxes defined by selectors over components
//! (a field, roles, component names), or by arithmetic over other boxes. A draft is built
//! for one statutory period, never for a management slice (D-50, INV-L11). Every box keeps
//! the components that sum to it, so it can be drilled to its documents. A box whose layout
//! marks it unchecked is not shown and is listed as omitted. `prepare_return` stores the
//! draft and moves the period Open to Prepared in one unit, or does neither.
//!
//! The component name a box selector uses is not stored with a component: it is worked out
//! from the tax code of the line the component belongs to, through the cartridge.

mod recap;

use std::collections::BTreeMap;

use aurion_cartridge_api::{ReturnComponent, round_to_unit};
use aurion_l1_ledger::audit::{AuditAction, AuditEventDraft, HumanActor};
use aurion_l1_ledger::period::{
    ManagementSliceId, StatutoryPeriodFilter, StatutoryPeriodState, StatutoryPeriodId, StatutoryPeriodView,
    list_statutory_periods,
};
use aurion_l1_ledger::posting::{
    DocumentFilter, DocumentId, DocumentType, LayerTag, TaxComponent, TaxRole, list_documents,
    with_unit,
};
use aurion_l1_ledger::{LedgerConnection, LedgerError, LedgerRead, UtcTimestamp, chart};
use aurion_l2_subledger::documents::posted_draft;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;

use crate::tax_module::{PinnedTaxDeterminer, cart_role_of};

/// What a person (or a caller) names as the period of a return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodSelector {
    /// A statutory period.
    Statutory(StatutoryPeriodId),
    /// A management slice, which is refused (INV-L11).
    Slice(ManagementSliceId),
}

/// Why a return could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReturnError {
    /// A management slice was given where a statutory period is required (D-50).
    ManagementSliceRejected,
    /// No layout is in force for the period's end date.
    NoLayoutInForce,
    /// The period is unknown, or the vault pins no cartridge that has a return.
    NotFound,
    /// The layout text is not a layout.
    LayoutInvalid(String),
    /// The period has no prepared return to hand off (AC24).
    ReturnNotPrepared,
    /// No VAT registration number is set, so no handoff file can name the entity (AC24).
    RegistrationMissing,
    /// An error of L1.
    Ledger(LedgerError),
}

impl ReturnError {
    /// The code of the error.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            ReturnError::ManagementSliceRejected => "ManagementSliceRejected",
            ReturnError::NoLayoutInForce => "NoLayoutInForce",
            ReturnError::NotFound => "NotFound",
            ReturnError::LayoutInvalid(_) => "ContentInvalid",
            ReturnError::ReturnNotPrepared => "ReturnNotPrepared",
            ReturnError::RegistrationMissing => "RegistrationMissing",
            ReturnError::Ledger(error) => error.code(),
        }
    }
}

impl From<LedgerError> for ReturnError {
    fn from(error: LedgerError) -> Self {
        ReturnError::Ledger(error)
    }
}

impl From<rusqlite::Error> for ReturnError {
    fn from(error: rusqlite::Error) -> Self {
        ReturnError::Ledger(LedgerError::from(error))
    }
}

/// One term of a box: the amounts of the components with these roles (and names).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    tax: bool,
    roles: Vec<TaxRole>,
    components: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Definition {
    Terms(Vec<Term>),
    Add(Vec<String>),
    /// The first box less the second, with its sign (06 section 7.4, `sub`).
    Sub(String, String),
    AbsSub(String, String),
    /// The cartridge computes the boxes (06 section 7.4, the marker `code`).
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BoxSpec {
    id: String,
    label: String,
    checked: bool,
    definition: Definition,
    /// The layout presents the box in whole units, the minor units left out (AC22).
    whole_units: bool,
    /// The value is rounded to the nearest whole unit, a half away from zero.
    round: bool,
    /// A tracking category: the box is one line per value the components' lines carry
    /// (06 section 7.4, "Group by").
    group_by: Option<String>,
    /// The lines of a grouped box, `(value, box id, label)`: each is shown, empty or not, and
    /// a value the layout does not name follows them (S17).
    lines: Vec<(String, String, String)>,
    /// The setting whose value groups a component whose line carries none (S17).
    group_default: Option<String>,
    /// Takes only components of credit notes (`true`) or of other documents (`false`);
    /// read by a statement grouped by contact (S26), as are the two fields below.
    credit_notes: Option<bool>,
    /// The sum is shown with its sign changed.
    negate: bool,
    /// Which group values make a line.
    keep: Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    All,
    Positive,
    NonZero,
}

/// A compiled layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    valid_from: String,
    boxes: Vec<BoxSpec>,
    /// The layout's own notes on a draft; with none, the notes on whole units apply.
    notes: Vec<String>,
    /// The national cartridge the layout is for, in a map that serves several (S26).
    cartridge: Option<String>,
    /// The note on a draft of a period that was Finalised before (S26).
    correction: Option<String>,
}

fn role_of(name: &str) -> Option<TaxRole> {
    Some(match name {
        "Output" => TaxRole::Output,
        "InputRecoverable" => TaxRole::InputRecoverable,
        "InputIrrecoverable" => TaxRole::InputIrrecoverable,
        "ReverseChargeOutput" => TaxRole::ReverseChargeOutput,
        "ReverseChargeInput" => TaxRole::ReverseChargeInput,
        "DeferredOutput" => TaxRole::DeferredOutput,
        "DeferredInput" => TaxRole::DeferredInput,
        _ => return None,
    })
}

fn invalid(text: &str) -> ReturnError {
    ReturnError::LayoutInvalid(text.to_owned())
}

/// The two boxes of a difference.
fn pair(parts: &[Value]) -> Result<(String, String), ReturnError> {
    match parts {
        [first, second] => Ok((
            first.as_str().ok_or_else(|| invalid("a difference"))?.to_owned(),
            second.as_str().ok_or_else(|| invalid("a difference"))?.to_owned(),
        )),
        _ => Err(invalid("a difference takes two boxes")),
    }
}

/// `l3.report_maps.compile_map`: the layouts of a cartridge's text, each compiled and
/// checked (a box that names an unknown box, or a cycle among boxes, is refused), by
/// `valid_from`. A management slice is refused before anything else.
///
/// Errors: `ManagementSliceRejected`; `LayoutInvalid`.
pub fn compile_map(period: PeriodSelector, text: &str) -> Result<Vec<Layout>, ReturnError> {
    if matches!(period, PeriodSelector::Slice(_)) {
        return Err(ReturnError::ManagementSliceRejected);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| invalid("not JSON"))?;
    let layouts = value["layouts"].as_array().ok_or_else(|| invalid("no layouts"))?;
    let mut out = Vec::new();
    for layout in layouts {
        let valid_from = layout["valid_from"]
            .as_str()
            .ok_or_else(|| invalid("no valid_from"))?
            .to_owned();
        let mut boxes = Vec::new();
        for entry in layout["boxes"].as_array().ok_or_else(|| invalid("no boxes"))? {
            let id = entry["id"].as_str().ok_or_else(|| invalid("a box has no id"))?;
            let label = entry["label"].as_str().unwrap_or_default();
            let checked = entry["checked"].as_bool().unwrap_or(false);
            let whole_units = match entry["present"].as_str() {
                None => false,
                Some("whole_units") => true,
                Some(_) => return Err(invalid("an unknown presentation")),
            };
            let round = match entry["round"].as_str() {
                None => false,
                Some("half_up_whole") => true,
                Some(_) => return Err(invalid("an unknown rounding")),
            };
            let credit_notes = match entry["documents"].as_str() {
                None => None,
                Some("own") => Some(false),
                Some("credit_notes") => Some(true),
                Some(_) => return Err(invalid("an unknown document filter")),
            };
            let keep = match entry["keep"].as_str() {
                None => Keep::All,
                Some("positive") => Keep::Positive,
                Some("non_zero") => Keep::NonZero,
                Some(_) => return Err(invalid("an unknown line filter")),
            };
            let definition = if entry["code"].as_bool() == Some(true) {
                Definition::Code
            } else if let Some(parts) = entry["add"].as_array() {
                Definition::Add(
                    parts
                        .iter()
                        .filter_map(|part| part.as_str().map(str::to_owned))
                        .collect(),
                )
            } else if let Some(parts) = entry["sub"].as_array() {
                let (first, second) = pair(parts)?;
                Definition::Sub(first, second)
            } else if let Some(parts) = entry["abs_sub"].as_array() {
                let (first, second) = pair(parts)?;
                Definition::AbsSub(first, second)
            } else {
                let mut terms = Vec::new();
                for term in entry["terms"].as_array().ok_or_else(|| invalid("no terms"))? {
                    let tax = match term["field"].as_str() {
                        Some("tax") => true,
                        Some("base") => false,
                        _ => return Err(invalid("a term needs a field")),
                    };
                    let mut roles = Vec::new();
                    for role in term["roles"].as_array().ok_or_else(|| invalid("no roles"))? {
                        roles.push(
                            role.as_str()
                                .and_then(role_of)
                                .ok_or_else(|| invalid("an unknown role"))?,
                        );
                    }
                    let components = term["components"].as_array().map(|names| {
                        names
                            .iter()
                            .filter_map(|name| name.as_str().map(str::to_owned))
                            .collect()
                    });
                    terms.push(Term {
                        tax,
                        roles,
                        components,
                    });
                }
                Definition::Terms(terms)
            };
            boxes.push(BoxSpec {
                id: id.to_owned(),
                label: label.to_owned(),
                checked,
                definition,
                whole_units,
                round,
                group_by: entry["group_by"].as_str().map(str::to_owned),
                lines: entry["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|line| {
                        let text = |key: &str| line[key].as_str().map(str::to_owned).ok_or_else(|| invalid("a group line"));
                        Ok((text("group")?, text("id")?, text("label")?))
                    })
                    .collect::<Result<_, ReturnError>>()?,
                group_default: entry["group_default"].as_str().map(str::to_owned),
                credit_notes,
                negate: entry["negate"].as_bool() == Some(true),
                keep,
            });
        }
        // Every referenced box exists and comes earlier: no cycle is possible.
        for (index, spec) in boxes.iter().enumerate() {
            let named: Vec<&String> = match &spec.definition {
                Definition::Add(parts) => parts.iter().collect(),
                Definition::Sub(a, b) | Definition::AbsSub(a, b) => vec![a, b],
                Definition::Terms(_) | Definition::Code => Vec::new(),
            };
            for name in named {
                if !boxes[..index].iter().any(|earlier| &earlier.id == name) {
                    return Err(invalid("a box names a box that does not come before it"));
                }
            }
        }
        let notes = layout["notes"]
            .as_array()
            .map(|notes| notes.iter().filter_map(|note| note.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let text_of = |key: &str| layout[key].as_str().map(str::to_owned);
        out.push(Layout { valid_from, boxes, notes, cartridge: text_of("cartridge"), correction: text_of("correction") });
    }
    out.sort_by(|a, b| a.valid_from.cmp(&b.valid_from));
    Ok(out)
}

/// One stored component that sums into a box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrillRef {
    /// The document the component belongs to.
    pub document_id: String,
    /// The line of the document.
    pub line_index: i64,
    /// The component.
    pub component_id: i64,
    /// Its base in minor units.
    pub base_minor: i64,
    /// Its tax in minor units.
    pub tax_minor: i64,
}

/// One box of a draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxValue {
    /// The box number.
    pub box_id: String,
    /// The official wording.
    pub label: String,
    /// The amount in minor units, exact; box 5 is never negative.
    pub value_minor: i64,
    /// The cartridge presents this box in whole units, the minor units left out toward zero
    /// (AC22); `value_minor` stays exact.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_units: bool,
    /// For box 5: `pay`, `repayment` or `nil`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// The components that sum to the box.
    pub drill: Vec<DrillRef>,
}

/// The draft of one return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReturnDraft {
    /// The obligation.
    pub obligation: String,
    /// The statutory period.
    pub statutory_period_id: String,
    /// Its code.
    pub period_code: String,
    /// Its first and last day.
    pub start: String,
    /// Its last day.
    pub end: String,
    /// The `valid_from` of the layout that built it.
    pub layout_valid_from: String,
    /// The boxes shown.
    pub boxes: Vec<BoxValue>,
    /// The boxes the layout marks unchecked: listed, never shown.
    pub omitted: Vec<String>,
    /// Notes that apply to the draft as a whole.
    pub notes: Vec<String>,
    /// A figure the cartridge asks the month-end checklist to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

/// A figure of a draft for the month-end checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// The checklist item id.
    pub item_id: String,
    /// The words shown with the figure.
    pub note: String,
    /// The figure in minor units.
    pub value_minor: i64,
    /// Nothing to look at.
    pub pass: bool,
}

struct Fact {
    document_id: DocumentId,
    /// The document whose contact and lines it has: the reversed one for a reversal.
    source: DocumentId,
    line_index: i64,
    component_id: i64,
    role: TaxRole,
    name: Option<String>,
    /// The `(category, value)` tracking of the component's line.
    tracking: Vec<(String, String)>,
    base: i64,
    tax: i64,
    rate: String,
    /// The component is a credit note's, or reverses one.
    credit_note: bool,
    /// The date that placed the component: a release's reference date, else the later of its
    /// document's date and supply date. Before the period's start, the component came late (AC25).
    origin: aurion_l1_ledger::Date,
}

fn tax_code_names(ledger: &(impl LedgerRead + ?Sized)) -> Result<BTreeMap<i64, String>, ReturnError> {
    let mut statement = ledger.read_sql().prepare(
        "SELECT v.tax_code_id, v.cartridge_code FROM l2_tax_code_version AS v \
         WHERE v.cartridge_code IS NOT NULL AND v.version = \
         (SELECT MAX(version) FROM l2_tax_code_version WHERE tax_code_id = v.tax_code_id)",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (id, code) = row?;
        out.insert(id, code);
    }
    Ok(out)
}

pub(crate) fn raw(id: impl std::fmt::Display) -> Result<i64, ReturnError> {
    id.to_string().parse().map_err(|_| ReturnError::Ledger(LedgerError::ShapeInvalid))
}

/// The components of the period, with the component name worked out from the tax code of
/// their line (for a release, of the line of the document it releases).
fn facts_of(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    period: &StatutoryPeriodView,
) -> Result<Vec<Fact>, ReturnError> {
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
    let codes = tax_code_names(ledger)?;
    let values: BTreeMap<_, _> = chart::list_tracking(ledger)?
        .into_iter()
        .flat_map(|category| {
            category.values.into_iter().map(move |value| (value.value_id, (category.name.clone(), value.name)))
        })
        .collect();
    let period_text = raw(period.statutory_period_id)?.to_string();
    // The component's name and its line's tracking, from the draft of the line it came from.
    type Named = (Option<String>, Vec<(String, String)>, Option<aurion_l1_ledger::Date>);
    let name_of = |original: Option<DocumentId>, line: i64, component: &TaxComponent| -> Result<Named, ReturnError> {
        let Some(document) = original else {
            return Ok(Named::default());
        };
        let draft = posted_draft(ledger, document).map_err(|_| ReturnError::NotFound)?;
        let Some(draft) = draft else {
            return Ok(Named::default());
        };
        let Some(line) = usize::try_from(line).ok().and_then(|index| draft.lines.get(index)) else {
            return Ok(Named::default());
        };
        let tracking = line.tracking.iter().filter_map(|id| values.get(id).cloned()).collect();
        let code = line.tax_code_id.and_then(|id| raw(id).ok()).and_then(|id| codes.get(&id));
        let overridden = line.reference_date_override.as_ref().map(|over| over.date);
        Ok((code.and_then(|code| determiner.stored_component_name(code, component)), tracking, overridden))
    };
    let mut facts = Vec::new();
    for document in &documents {
        let own: Vec<_> = document
            .intent
            .tax_components
            .iter()
            .filter(|entry| {
                entry.component.obligation_periods.iter().any(|assigned| {
                    assigned.obligation == period.obligation && assigned.period_id == period_text
                })
            })
            .collect();
        if own.is_empty() {
            continue;
        }
        let id = raw(document.document_id)?;
        // A release names its source document and line in l2_tax_release, in the order it
        // wrote its components; a reversal reads the line of the document it reverses.
        let releases: Vec<(i64, i64, String)> = if document.intent.header.document_type == DocumentType::TaxRelease {
            let mut statement = ledger.read_sql().prepare(
                "SELECT source_document_id, line_index, reference_date FROM l2_tax_release \
                 WHERE release_document_id = ?1 ORDER BY release_row_id",
            )?;
            statement
                .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        let all: Vec<_> = document.intent.tax_components.iter().collect();
        for entry in own {
            let position = all
                .iter()
                .position(|candidate| std::ptr::eq(*candidate, entry))
                .unwrap_or(0);
            let (source_name, tracking, overridden) = if document.intent.header.document_type == DocumentType::TaxRelease {
                match releases.get(position) {
                    Some((source, line, _)) => {
                        let source_document = documents
                            .iter()
                            .find(|candidate| raw(candidate.document_id).ok() == Some(*source))
                            .map(|candidate| candidate.document_id);
                        name_of(source_document, *line, &entry.component)?
                    }
                    None => Named::default(),
                }
            } else {
                let original = document.intent.header.reverses_document_id.or(Some(document.document_id));
                name_of(original, entry.line_index, &entry.component)?
            };
            // A release stores its reference date. A document does not, so it counts as late
            // only when its date and its supply date both fall before the period.
            let dates = &document.intent.header.dates;
            let origin = match releases.get(position) {
                Some((_, _, reference)) => reference.parse().map_err(|_| ReturnError::Ledger(LedgerError::ShapeInvalid))?,
                // A reversal takes the period of its own date. Otherwise the module may name
                // the date that placed the component (a routed one has it before the period).
                None => document
                    .intent
                    .header
                    .reverses_document_id
                    .is_none()
                    .then(|| determiner.routed_from(document.intent.header.document_type, entry.component.role, dates, overridden))
                    .flatten()
                    .unwrap_or_else(|| dates.supply_date.map_or(dates.date, |supply| supply.max(dates.date))),
            };
            let corrected = document.intent.header.reverses_document_id.unwrap_or(document.document_id);
            let credit_note = documents.iter().any(|candidate| {
                candidate.document_id == corrected
                    && matches!(
                        candidate.intent.header.document_type,
                        DocumentType::SalesCreditNote | DocumentType::PurchaseCreditNote
                    )
            });
            facts.push(Fact {
                origin,
                credit_note,
                document_id: document.document_id,
                source: corrected,
                line_index: entry.line_index,
                component_id: entry.component.component_id,
                role: entry.component.role,
                name: source_name,
                tracking,
                base: entry.component.base_minor,
                tax: entry.component.tax_minor,
                rate: entry.component.rate.clone(),
            });
        }
    }
    Ok(facts)
}

/// What a cartridge's turnover watch comes to for the calendar year of a day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchFigure {
    /// The checklist item id the cartridge gives it.
    pub item_id: String,
    /// The words shown with the figure.
    pub note: String,
    /// The bases of the watched component from 1 January to the day, in minor units.
    pub total_minor: i64,
    /// The limit in force on the day, in minor units; `None` when it cannot be read.
    pub limit_minor: Option<i64>,
}

/// The turnover watch of the pinned cartridge for the calendar year of `last`, up to that
/// day: the bases of its component on every document dated in the year (a reversal takes
/// the component of the line it reverses), against the limit in force on `last`. `None`
/// when the cartridge watches nothing in this vault.
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub fn turnover_watch(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    last: aurion_l1_ledger::Date,
) -> Result<Option<WatchFigure>, ReturnError> {
    let Some((watch, limit)) = determiner.turnover_watch(&last.to_string()) else {
        return Ok(None);
    };
    let book = chart::book(ledger)?;
    let start = aurion_l1_ledger::Date::from_ymd(last.year(), 1, 1)
        .ok_or(ReturnError::Ledger(LedgerError::ShapeInvalid))?;
    let documents = list_documents(
        ledger,
        &DocumentFilter {
            book_id: book.book_id,
            document_type: None,
            journal_code: None,
            range: Some(aurion_l1_ledger::posting::DateRange { start, end: last }),
        },
    )?;
    let codes = tax_code_names(ledger)?;
    let mut total = 0_i64;
    for document in &documents {
        if document.intent.tax_components.is_empty() {
            continue;
        }
        let original = document.intent.header.reverses_document_id.unwrap_or(document.document_id);
        let Some(draft) = posted_draft(ledger, original).map_err(|_| ReturnError::NotFound)? else {
            continue;
        };
        for entry in &document.intent.tax_components {
            let name = usize::try_from(entry.line_index)
                .ok()
                .and_then(|index| draft.lines.get(index))
                .and_then(|line| line.tax_code_id)
                .and_then(|id| raw(id).ok())
                .and_then(|id| codes.get(&id))
                .and_then(|code| determiner.component_name(code));
            if name.as_deref() == Some(watch.component.as_str()) {
                total = total
                    .checked_add(entry.component.base_minor)
                    .ok_or(ReturnError::Ledger(LedgerError::ShapeInvalid))?;
            }
        }
    }
    let limit_minor = limit.and_then(|text| {
        let text = aurion_money::MoneyText { text, currency: book.base_currency.alpha3().to_owned() };
        aurion_money::parse(&text).ok().map(|money| money.minor)
    });
    Ok(Some(WatchFigure {
        item_id: watch.item_id,
        note: watch.note,
        total_minor: total,
        limit_minor,
    }))
}

/// The value of a box made from earlier boxes, with the direction of a difference (UK-G21).
/// A box of terms is summed from the period's components by `build_return_draft` instead.
fn derived(definition: &Definition, values: &BTreeMap<String, i64>) -> (i64, Option<String>) {
    let value = |id: &String| values.get(id).copied().unwrap_or(0);
    match definition {
        Definition::Terms(_) | Definition::Code => (0, None),
        Definition::Add(parts) => (parts.iter().map(value).sum(), None),
        Definition::Sub(first, second) => (value(first) - value(second), None),
        Definition::AbsSub(first, second) => {
            let (a, b) = (value(first), value(second));
            // AC20: activity that nets to zero is a nil return, never shown as a payment.
            let direction = match a.cmp(&b) {
                std::cmp::Ordering::Greater => "pay",
                std::cmp::Ordering::Less => "repayment",
                std::cmp::Ordering::Equal => "nil",
            };
            ((a - b).abs(), Some(direction.to_owned()))
        }
    }
}

pub(crate) fn period_view(
    ledger: &(impl LedgerRead + ?Sized),
    id: StatutoryPeriodId,
    obligation: &str,
) -> Result<StatutoryPeriodView, ReturnError> {
    let book = chart::book(ledger)?;
    list_statutory_periods(
        ledger,
        &StatutoryPeriodFilter {
            book_id: book.book_id,
            obligation: Some(obligation.to_owned()),
            containing: None,
            state: None,
        },
    )?
    .into_iter()
    .find(|view| view.statutory_period_id == id)
    .ok_or(ReturnError::NotFound)
}

/// `l3.report_maps.build_return_draft`: the draft of one statutory period of the pinned
/// cartridge's obligation, with the layout whose `valid_from` is the greatest not after the
/// period's end date. Writes nothing.
///
/// Errors: `ManagementSliceRejected`; `NotFound`; `NoLayoutInForce`; `LayoutInvalid`.
pub fn build_return_draft(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    period: PeriodSelector,
) -> Result<ReturnDraft, ReturnError> {
    let PeriodSelector::Statutory(period_id) = period else {
        return Err(ReturnError::ManagementSliceRejected);
    };
    // A period of the recapitulative statement has the overlay's map, not the return's.
    if determiner.obligations().iter().any(|held| held == aurion_cartridge_api::RECAP) {
        match period_view(ledger, period_id, aurion_cartridge_api::RECAP) {
            Ok(view) => return recap::build(ledger, determiner, &view),
            Err(ReturnError::NotFound) => {}
            Err(error) => return Err(error),
        }
    }
    let text = determiner.report_map().ok_or(ReturnError::NotFound)?;
    let layouts = compile_map(period, text)?;
    let obligation = determiner
        .obligations()
        .into_iter()
        .next()
        .ok_or(ReturnError::NotFound)?;
    let view = period_view(ledger, period_id, &obligation)?;
    let end = view.end.to_string();
    let layout = layouts
        .iter()
        .rev()
        .find(|layout| layout.valid_from <= end)
        .ok_or(ReturnError::NoLayoutInForce)?;
    let facts = facts_of(ledger, determiner, &view)?;
    let unit = 10_i64.pow(u32::from(chart::book(ledger)?.base_currency.exponent()));
    let rounded = |spec: &BoxSpec, value: i64| if spec.round { round_to_unit(value, unit) } else { value };
    let drill_of = |fact: &Fact| DrillRef {
        document_id: fact.document_id.to_string(),
        line_index: fact.line_index,
        component_id: fact.component_id,
        base_minor: fact.base,
        tax_minor: fact.tax,
    };
    let mut code_notes = Vec::new();
    let mut review = None;
    let mut values: BTreeMap<String, i64> = BTreeMap::new();
    let mut shown = Vec::new();
    let mut omitted = Vec::new();
    for spec in &layout.boxes {
        let mut drill = Vec::new();
        let mut direction = None;
        // A grouped box keeps the sum and the drill of each value of its category.
        let mut groups: BTreeMap<String, (i64, Vec<DrillRef>)> = BTreeMap::new();
        let value = match &spec.definition {
            Definition::Terms(terms) => {
                let mut sum = 0_i64;
                for term in terms {
                    for fact in &facts {
                        let name_ok = term.components.as_ref().is_none_or(|names| {
                            fact.name.as_ref().is_some_and(|name| names.contains(name))
                        });
                        if term.roles.contains(&fact.role) && name_ok {
                            let amount = if term.tax { fact.tax } else { fact.base };
                            sum += amount;
                            let part = drill_of(fact);
                            if let Some(category) = &spec.group_by {
                                let value = fact.tracking.iter().find(|(name, _)| name == category);
                                let value = value
                                    .map(|(_, value)| value.as_str())
                                    .or_else(|| spec.group_default.as_deref().and_then(|key| determiner.setting(key)));
                                let group = groups.entry(value.unwrap_or("not entered").to_owned()).or_default();
                                group.0 += amount;
                                group.1.push(part.clone());
                            }
                            drill.push(part);
                        }
                    }
                }
                rounded(spec, sum)
            }
            Definition::Code => {
                let components: Vec<ReturnComponent> = facts
                    .iter()
                    .map(|fact| ReturnComponent {
                        name: fact.name.clone(),
                        role: cart_role_of(fact.role),
                        component_id: fact.component_id,
                        base_minor: fact.base,
                        tax_minor: fact.tax,
                        rate: fact.rate.clone(),
                    })
                    .collect();
                let notes: Vec<usize> =
                    facts.iter().enumerate().filter(|(_, fact)| fact.credit_note).map(|(at, _)| at).collect();
                let made = determiner
                    .code_boxes(&spec.id, unit, &values, &components, (&view.start.to_string(), &end), &notes)
                    .map_err(|_| invalid("the cartridge computes no such box"))?;
                for entry in made.boxes {
                    values.insert(entry.box_id.clone(), entry.value_minor);
                    if spec.checked {
                        shown.push(BoxValue {
                            drill: entry.parts.iter().filter_map(|at| facts.get(*at)).map(drill_of).collect(),
                            box_id: entry.box_id,
                            label: entry.label,
                            value_minor: entry.value_minor,
                            whole_units: entry.whole_units,
                            direction: None,
                        });
                    }
                }
                omitted.extend(made.omitted);
                code_notes.extend(made.notes);
                review = made.review.map(|figure| Review {
                    item_id: figure.item_id,
                    note: figure.note,
                    value_minor: figure.value_minor,
                    pass: figure.pass,
                });
                continue;
            }
            made_of_boxes => {
                let (value, way) = derived(made_of_boxes, &values);
                direction = way;
                value
            }
        };
        values.insert(spec.id.clone(), value);
        if spec.checked && spec.group_by.is_some() {
            for (group, id, label) in &spec.lines {
                let (value_minor, drill) = groups.remove(group).unwrap_or_default();
                shown.push(BoxValue {
                    box_id: id.clone(),
                    label: label.clone(),
                    value_minor,
                    whole_units: spec.whole_units,
                    direction: None,
                    drill,
                });
            }
            shown.extend(groups.into_iter().map(|(group, (value_minor, drill))| BoxValue {
                box_id: format!("{}/{group}", spec.id),
                label: format!("{}: {group}", spec.label),
                value_minor,
                whole_units: spec.whole_units,
                direction: None,
                drill,
            }));
        } else if spec.checked {
            shown.push(BoxValue {
                box_id: spec.id.clone(),
                label: spec.label.clone(),
                value_minor: value,
                whole_units: spec.whole_units,
                direction,
                drill,
            });
        } else {
            omitted.push(spec.id.clone());
        }
    }
    // AC20: a period with no VAT component at all is an empty return, not a nil one.
    let mut notes = Vec::new();
    // AC25: tax that reached this period from an earlier one keeps its origin and is marked
    // unresolved for a person. No correction route or threshold is offered: those need a
    // reviewed rule, not a guess.
    let book = chart::book(ledger)?;
    let earlier: Vec<StatutoryPeriodView> = list_statutory_periods(
        ledger,
        &StatutoryPeriodFilter {
            book_id: book.book_id,
            obligation: Some(obligation.clone()),
            containing: None,
            state: None,
        },
    )?
    .into_iter()
    .filter(|earlier| earlier.end < view.start)
    .collect();
    let mut routed: BTreeMap<String, i64> = BTreeMap::new();
    for fact in &facts {
        let sign = match fact.role {
            TaxRole::Output | TaxRole::ReverseChargeOutput => 1,
            TaxRole::InputRecoverable | TaxRole::ReverseChargeInput => -1,
            _ => continue,
        };
        if let Some(origin) = earlier.iter().find(|p| p.start <= fact.origin && fact.origin <= p.end) {
            *routed.entry(origin.end.to_string()).or_default() += sign * fact.tax;
        }
    }
    // The module's flag on routed tax above its limit (S17). A limit that cannot be read
    // flags every routed amount that is owed rather than passing by silence.
    let watch = determiner.routed_watch(&end).map(|(watch, limit)| {
        let limit = limit.and_then(|text| {
            let text = aurion_money::MoneyText { text, currency: book.base_currency.alpha3().to_owned() };
            aurion_money::parse(&text).ok().map(|money| money.minor)
        });
        (watch, limit.unwrap_or(0))
    });
    for (origin_end, net) in routed {
        let amount = aurion_l2_subledger::documents::money_text(aurion_money::Money {
            minor: net,
            currency: book.base_currency,
        })
        .text;
        if let Some((watch, _)) = watch.as_ref().filter(|(_, limit)| net > *limit) {
            notes.push(format!("{} Period ending {origin_end}, net VAT {amount}.", watch.note));
            let flag = review.get_or_insert_with(|| Review {
                item_id: watch.item_id.clone(),
                note: watch.note.clone(),
                value_minor: 0,
                pass: false,
            });
            flag.value_minor = flag.value_minor.saturating_add(net);
        }
        notes.push(format!(
            "Unresolved: net VAT of {amount} from the period ending {origin_end} is in this \
             return. A person decides how it is corrected and records that decision; AURION \
             gives no correction advice (AC25)."
        ));
    }
    if facts.is_empty() {
        notes.push("No VAT component falls in this period: an empty return, not a nil one.".to_owned());
    }
    notes.extend(code_notes);
    if layout.notes.is_empty() {
        notes.push(
            if layout.boxes.iter().any(|spec| spec.whole_units) {
                "Boxes 6 to 9 are shown in whole pounds, the pence left out, as the cartridge's module \
                 presents them; the drill keeps the exact amounts."
            } else {
                "Boxes 6 to 9 are shown to the penny; the whole-pound rule is not confirmed (UK-U16)."
            }
            .to_owned(),
        );
        notes.push("Box 7 holds the recoverable-input bases of the layout only; exempt, irrecoverable and blocked purchases are not added to it (UK-U06).".to_owned());
    } else {
        // The layout's notes lead: they say what the draft is.
        notes.splice(0..0, layout.notes.iter().cloned());
    }
    Ok(ReturnDraft {
        obligation,
        statutory_period_id: view.statutory_period_id.to_string(),
        period_code: view.code,
        start: view.start.to_string(),
        end,
        layout_valid_from: layout.valid_from.clone(),
        boxes: shown,
        omitted,
        notes,
        review,
    })
}

/// The review figures of the drafts whose statutory period ends from `first` to `last`, for
/// the month-end checklist. Only a layout with a box marked `code`, or a module with a flag on
/// routed tax (S17), gives any.
///
/// # Errors
/// Those of `build_return_draft`, but a period before the first layout gives nothing.
pub fn period_reviews(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    first: aurion_l1_ledger::Date,
    last: aurion_l1_ledger::Date,
) -> Result<Vec<Review>, ReturnError> {
    let Some(text) = determiner.report_map() else {
        return Ok(Vec::new());
    };
    // The text is checked here before any period is read.
    let layouts: Value = serde_json::from_str(text).map_err(|_| invalid("not JSON"))?;
    let computed = layouts["layouts"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|layout| layout["boxes"].as_array().into_iter().flatten())
        .any(|entry| entry["code"].as_bool() == Some(true));
    if !computed && determiner.routed_watch(&last.to_string()).is_none() {
        return Ok(Vec::new());
    }
    let book = chart::book(ledger)?;
    let mut reviews = Vec::new();
    // The draft is that of the first obligation, the return.
    for obligation in determiner.obligations().into_iter().take(1) {
        let filter = StatutoryPeriodFilter {
            book_id: book.book_id,
            obligation: Some(obligation),
            containing: None,
            state: None,
        };
        for view in list_statutory_periods(ledger, &filter)? {
            if view.end < first || view.end > last {
                continue;
            }
            match build_return_draft(ledger, determiner, PeriodSelector::Statutory(view.statutory_period_id)) {
                Ok(draft) => reviews.extend(draft.review),
                Err(ReturnError::NoLayoutInForce) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(reviews)
}

/// What the month end has to say about the recapitulative statement (S25): an Open `recap`
/// period that ends in the month and holds a component has no draft, and a quarter's goods
/// above the module's limit cannot be filed by the quarter (decision D2).
///
/// # Errors
/// An L1 error when the vault cannot be read.
pub fn recap_reviews(
    ledger: &(impl LedgerRead + ?Sized),
    determiner: &PinnedTaxDeterminer,
    first: aurion_l1_ledger::Date,
    last: aurion_l1_ledger::Date,
) -> Result<Vec<Review>, ReturnError> {
    let book = chart::book(ledger)?;
    let filter = StatutoryPeriodFilter {
        book_id: book.book_id,
        obligation: Some(aurion_cartridge_api::RECAP.to_owned()),
        containing: None,
        state: None,
    };
    let periods = list_statutory_periods(ledger, &filter)?;
    if periods.is_empty() {
        return Ok(Vec::new());
    }
    let documents = list_documents(
        ledger,
        &DocumentFilter { book_id: book.book_id, document_type: None, journal_code: None, range: None },
    )?;
    let mut reviews = Vec::new();
    for view in periods.iter().filter(|view| view.start <= last && view.end >= first) {
        let id = view.statutory_period_id.to_string();
        let held: Vec<_> = documents
            .iter()
            .flat_map(|document| &document.intent.tax_components)
            .map(|entry| &entry.component)
            .filter(|component| component.obligation_periods.iter().any(|period| period.period_id == id))
            .collect();
        let total = |goods_only: bool| {
            held.iter()
                .filter(|component| !goods_only || component.rule_version_ids.iter().any(|id| id.contains("/eu.fact.ics/")))
                .try_fold(0_i64, |sum, component| sum.checked_add(component.base_minor))
                .ok_or_else(|| invalid("overflow"))
        };
        if !held.is_empty() && view.state == StatutoryPeriodState::Open && view.end <= last {
            reviews.push(Review {
                item_id: "eu.recap_missing_draft".to_owned(),
                note: format!("the recapitulative statement of {} has entries and no draft", view.code),
                value_minor: total(false)?,
                pass: false,
            });
        }
        let goods = total(true)?;
        if determiner.recap_goods_limit().is_some_and(|limit| goods > limit) {
            reviews.push(Review {
                item_id: "eu.recap_goods_limit".to_owned(),
                note: format!("the goods of {} are over the limit of quarterly filing", view.code),
                value_minor: goods,
                pass: false,
            });
        }
    }
    Ok(reviews)
}

/// `l3.report_maps.prepare_return`: in one unit builds the draft, stores it, writes
/// `RETURN_PREPARED` and moves the period Open to Prepared (`STATUTORY_PERIOD_CHANGED`);
/// any failure leaves nothing written.
///
/// Errors: those of `build_return_draft`; `TransitionNotAllowed` unless the period is Open.
pub fn prepare_return(
    ledger: &mut LedgerConnection,
    determiner: &PinnedTaxDeterminer,
    period: PeriodSelector,
    actor: &HumanActor,
    utc: UtcTimestamp,
) -> Result<ReturnDraft, ReturnError> {
    let PeriodSelector::Statutory(period_id) = period else {
        return Err(ReturnError::ManagementSliceRejected);
    };
    with_unit(ledger, actor, LayerTag::L3, |unit| {
        let draft = build_return_draft(unit, determiner, period)?;
        let body = serde_json::to_string(&draft).map_err(|_| LedgerError::ShapeInvalid)?;
        let appended = unit.append_audit(&AuditEventDraft {
            action: AuditAction::new("RETURN_PREPARED")?,
            object_ref: format!("statutory_period:{period_id}"),
            payload_digest: sha2::Sha256::digest(body.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            utc,
        })?;
        unit.sql().execute(
            "INSERT INTO l3_return_draft (statutory_period_id, obligation, body, audit_seq) \
             VALUES (?1, ?2, ?3, ?4)",
            params![raw(period_id)?, draft.obligation, body, appended.seq],
        )?;
        unit.prepare_statutory_period(period_id, utc)?;
        Ok::<ReturnDraft, ReturnError>(draft)
    })
}

/// The newest stored draft of a period, as it was when the period was prepared.
///
/// Errors: `Ledger` for an unreadable row.
pub fn stored_draft(
    ledger: &(impl LedgerRead + ?Sized),
    period_id: StatutoryPeriodId,
) -> Result<Option<ReturnDraft>, ReturnError> {
    let body: Option<String> = ledger
        .read_sql()
        .query_row(
            "SELECT body FROM l3_return_draft WHERE statutory_period_id = ?1 \
             ORDER BY return_draft_id DESC LIMIT 1",
            [raw(period_id)?],
            |row| row.get(0),
        )
        .optional()?;
    body.map(|text| serde_json::from_str(&text).map_err(|_| ReturnError::Ledger(LedgerError::ShapeInvalid)))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statutory() -> PeriodSelector {
        PeriodSelector::Statutory("1".parse().expect("an id"))
    }

    /// INV-L11 from S11: a management slice is refused by `compile_map` before anything is read.
    #[test]
    fn inv_l11_a_management_slice_is_rejected() {
        let slice: ManagementSliceId = "1".parse().expect("an id");
        assert_eq!(
            compile_map(PeriodSelector::Slice(slice), "{}").expect_err("rejected").code(),
            "ManagementSliceRejected"
        );
    }

    #[test]
    fn a_box_may_only_name_a_box_that_comes_before_it() {
        let cycle = r#"{"layouts":[{"valid_from":"2021-01-01","boxes":[
            {"id":"1","label":"","checked":true,"add":["2"]},
            {"id":"2","label":"","checked":true,"terms":[]}]}]}"#;
        assert_eq!(
            compile_map(statutory(), cycle).expect_err("refused").code(),
            "ContentInvalid"
        );
        let own = r#"{"layouts":[{"valid_from":"2021-01-01","boxes":[
            {"id":"1","label":"","checked":true,"abs_sub":["1","1"]}]}]}"#;
        assert!(compile_map(statutory(), own).is_err());
    }

    #[test]
    fn the_uk_layout_has_nine_boxes_valid_from_2021_and_every_one_is_checked() {
        let layouts = compile_map(statutory(), aurion_cart_uk::RETURNS).expect("compiles");
        assert_eq!(layouts.len(), 1);
        assert_eq!(layouts[0].valid_from, "2021-01-01");
        assert_eq!(layouts[0].boxes.len(), 9);
        assert!(layouts[0].boxes.iter().all(|entry| entry.checked));
    }

    /// UK-G21 (06 section 8): with boxes 1, 2 and 4 supplied, the UK layout gives box 3 and
    /// box 5 and its direction.
    #[test]
    fn uk_g21_boxes_3_and_5_follow_from_the_supplied_boxes() {
        let layouts = compile_map(statutory(), aurion_cart_uk::RETURNS).expect("compiles");
        let definition = |id: &str| {
            &layouts[0].boxes.iter().find(|entry| entry.id == id).expect("a box").definition
        };
        let mut values: BTreeMap<String, i64> =
            [("1", 10_550), ("2", -10_045), ("4", 10_515)].map(|(id, minor)| (id.to_owned(), minor)).into();
        let (box_3, _) = derived(definition("3"), &values);
        values.insert("3".to_owned(), box_3);
        let (box_5, direction) = derived(definition("5"), &values);
        assert_eq!((box_3, box_5, direction.as_deref()), (505, 10_010, Some("repayment")));
    }

    #[test]
    fn an_unchecked_box_is_compiled_as_unchecked() {
        let text = r#"{"layouts":[{"valid_from":"2021-01-01","boxes":[
            {"id":"1","label":"x","checked":false,"terms":[]}]}]}"#;
        let layouts = compile_map(statutory(), text).expect("compiles");
        assert!(!layouts[0].boxes[0].checked);
    }

    #[test]
    fn the_vat201_layout_compiles_with_its_difference_and_its_emirate_lines() {
        let layouts = compile_map(statutory(), aurion_cart_ae::modules::v2::RETURNS).expect("compiles");
        assert_eq!(layouts[0].valid_from, "2021-08-01");
        let find = |id: &str| layouts[0].boxes.iter().find(|entry| entry.id == id).expect("a box");
        assert_eq!(find("1").lines.len(), 7);
        let omitted: Vec<&str> = layouts[0].boxes.iter().filter(|entry| !entry.checked).map(|entry| entry.id.as_str()).collect();
        assert_eq!(omitted, ["2", "7", "15"]);
        let values: BTreeMap<String, i64> = [("12", 5), ("13", 8)].map(|(id, minor)| (id.to_owned(), minor)).into();
        assert_eq!(derived(&find("14").definition, &values).0, -3);
    }
}
