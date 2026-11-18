//! The input and view types of L2 `documents` master data.

use aurion_l1_ledger::chart::AccountId;
use aurion_money::RoundingMode;
use serde::{Deserialize, Serialize};

use super::tax::RoundingLevel;
use crate::ids::{ContactId, TaxCodeId};

/// A contact is Active or Archived, never deleted (INV-L16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactState {
    /// May be named on a new document.
    Active,
    /// Kept for the documents that name it; not offered for new ones.
    Archived,
}

impl ContactState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ContactState::Active => "active",
            ContactState::Archived => "archived",
        }
    }

    pub(crate) fn from_stored(text: &str) -> Option<Self> {
        [ContactState::Active, ContactState::Archived]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// What a person types to save a contact: a name and a state. The neutral
/// party facts that only cartridges interpret join in S10.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactInput {
    /// Absent for a new contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<ContactId>,
    /// The name.
    pub name: String,
    /// The state.
    pub state: ContactState,
}

/// A contact as it is now: its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactView {
    /// The contact.
    pub contact_id: ContactId,
    /// The version number.
    pub version: i64,
    /// The name.
    pub name: String,
    /// The state.
    pub state: ContactState,
}

/// A tax code is Active or Retired, never deleted (INV-L16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxCodeState {
    /// May be named on a new document.
    Active,
    /// Kept for the documents that used it; refused on a new one.
    Retired,
}

impl TaxCodeState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            TaxCodeState::Active => "active",
            TaxCodeState::Retired => "retired",
        }
    }

    pub(crate) fn from_stored(text: &str) -> Option<Self> {
        [TaxCodeState::Active, TaxCodeState::Retired]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// The direction of a tax code's rounding, as it is typed and stored. It has
/// no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundingModeName {
    /// Nearest; a midpoint goes away from zero.
    HalfUp,
    /// Nearest; a midpoint goes to the even neighbour.
    HalfEven,
    /// Toward zero.
    Down,
    /// Away from zero.
    Up,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceiling,
}

impl RoundingModeName {
    const ALL: [RoundingModeName; 6] = [
        RoundingModeName::HalfUp,
        RoundingModeName::HalfEven,
        RoundingModeName::Down,
        RoundingModeName::Up,
        RoundingModeName::Floor,
        RoundingModeName::Ceiling,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RoundingModeName::HalfUp => "half_up",
            RoundingModeName::HalfEven => "half_even",
            RoundingModeName::Down => "down",
            RoundingModeName::Up => "up",
            RoundingModeName::Floor => "floor",
            RoundingModeName::Ceiling => "ceiling",
        }
    }

    pub(crate) fn from_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }

    /// The mode as `aurion-money` takes it.
    #[must_use]
    pub fn to_money(self) -> RoundingMode {
        match self {
            RoundingModeName::HalfUp => RoundingMode::HalfUp,
            RoundingModeName::HalfEven => RoundingMode::HalfEven,
            RoundingModeName::Down => RoundingMode::Down,
            RoundingModeName::Up => RoundingMode::Up,
            RoundingModeName::Floor => RoundingMode::Floor,
            RoundingModeName::Ceiling => RoundingMode::Ceiling,
        }
    }
}

pub(crate) fn level_as_str(level: RoundingLevel) -> &'static str {
    match level {
        RoundingLevel::Line => "line",
        RoundingLevel::Document => "document",
    }
}

pub(crate) fn level_from_stored(text: &str) -> Option<RoundingLevel> {
    [RoundingLevel::Line, RoundingLevel::Document]
        .into_iter()
        .find(|l| level_as_str(*l) == text)
}

/// What a person types to save a manual tax code. The rounding mode and level
/// are required: no default exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxCodeInput {
    /// Absent for a new code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax_code_id: Option<TaxCodeId>,
    /// The name, unique among the book's tax codes.
    pub name: String,
    /// The rate as decimal text: 0.20 is twenty percent.
    pub rate: String,
    /// The output tax account; it must carry the Tax control flag.
    pub output_account: AccountId,
    /// The input tax account; it must carry the Tax control flag.
    pub input_account: AccountId,
    /// The recoverable share in percent, 0 to 100 (used from S05).
    pub recoverable_percent: String,
    /// The rounding mode.
    pub rounding_mode: RoundingModeName,
    /// The rounding level.
    pub rounding_level: RoundingLevel,
    /// The state.
    pub state: TaxCodeState,
}

/// A tax code as it is now: its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxCodeView {
    /// The code.
    pub tax_code_id: TaxCodeId,
    /// The version number.
    pub version: i64,
    /// The name.
    pub name: String,
    /// The rate as decimal text.
    pub rate: String,
    /// The output tax account.
    pub output_account: AccountId,
    /// The input tax account.
    pub input_account: AccountId,
    /// The recoverable share in percent.
    pub recoverable_percent: String,
    /// The rounding mode.
    pub rounding_mode: RoundingModeName,
    /// The rounding level.
    pub rounding_level: RoundingLevel,
    /// The state.
    pub state: TaxCodeState,
}
