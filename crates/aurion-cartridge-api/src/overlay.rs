//! The overlay types of S24 (06 section 11 and "EU VAT overlay"): the closed set of facts an
//! overlay may find on a line, and the offline check of a contact's tax identifier.
//!
//! An overlay returns no component: the national module maps a fact to its own treatments
//! (06 section 11). The identifier check is syntax only; nothing here reaches a network.

/// Which side of a business-to-business service the entity is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceSide {
    Sold,
    Bought,
}

/// What an overlay finds on one line: the closed set of 06, "EU VAT overlay", "Fact set".
/// Anything outside it is refused by the overlay with `UnsupportedTreatment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFact {
    IcSupplyGoods,
    IcAcquisitionGoods,
    B2bServiceReverseCharge(ServiceSide),
    /// The destination state is the contact's country.
    DistanceSaleOss,
    /// No cross-border fact: the national rules apply.
    None,
}

impl OverlayFact {
    /// The name the host hands the national module (`OVERLAY_FACT`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            OverlayFact::IcSupplyGoods => "IcSupplyGoods",
            OverlayFact::IcAcquisitionGoods => "IcAcquisitionGoods",
            OverlayFact::B2bServiceReverseCharge(ServiceSide::Sold) => "B2bServiceReverseCharge(Sold)",
            OverlayFact::B2bServiceReverseCharge(ServiceSide::Bought) => "B2bServiceReverseCharge(Bought)",
            OverlayFact::DistanceSaleOss => "DistanceSaleOss",
            OverlayFact::None => "None",
        }
    }
}

/// The obligation of the recapitulative statement. A component of it carries the period of
/// this obligation beside that of the return (06, "EU VAT overlay", Calendar).
pub const RECAP: &str = "recap";

// What the host and the national module hand each other among the configuration values: the
// first two and `OVERLAY_FACT` per line (`line_fact_key`), the other two once. No setting of
// a cartridge starts with `host.` or `line.`.

/// Where the goods of the line's tax code go: `dispatch`, `arrival`, `chain` or `call_off`;
/// absent is `domestic`.
pub const OVERLAY_MOVEMENT: &str = "host.eu_movement";
/// The place rule of the service of the line's tax code: `general` or `special`; absent is
/// no service of the overlay's concern.
pub const OVERLAY_SERVICE_RULE: &str = "host.eu_service_rule";
/// The fact the overlay found on the line (`OverlayFact::as_str`).
pub const OVERLAY_FACT: &str = "host.overlay_fact";
/// The state of the entity, as the prefix of its tax identifiers.
pub const ENTITY_STATE: &str = "host.entity_state";
/// `true` when the entity holds a tax identifier of its own.
pub const ENTITY_VAT_IDENTIFIED: &str = "host.vat_identified";

/// What `check_party_identifier` is given: the neutral facts of a contact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartyIdentifierFacts {
    pub country: Option<String>,
    pub tax_identifier: Option<String>,
}

/// The answer of `check_party_identifier`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartyIdentifierCheck {
    /// The identifier has the form the pack data asks for. Nothing was validated online.
    SyntaxValid,
    /// The reason the identifier is refused.
    Refused(String),
}
