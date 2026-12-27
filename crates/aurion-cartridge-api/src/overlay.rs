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
