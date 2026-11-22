//! The pack refusal codes (D-119, 06 section 2.4).

use aurion_l0_platform::updates::PackRefusal;

/// Why a pack is refused. A refused pack is refused whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackError {
    /// Raised by `l0.updates.verify_pack_file`.
    SignatureInvalid,
    UnexpectedMember,
    HashMismatch,
    FormatNewer,
    Unreadable,
    /// Raised by `l3.rate_tables.verify_pack`: a required manifest field is
    /// absent, or `cartridge_id` or `kind` match no compiled cartridge.
    ManifestIncomplete,
    /// `module_version` is not compiled into the app.
    UnknownModuleVersion,
    /// A data file does not parse against its content class, or contradicts
    /// another (the text says how).
    ContentInvalid(String),
}

impl PackError {
    /// The code of the refusal, as named in the blueprint.
    pub fn code(&self) -> &'static str {
        match self {
            PackError::SignatureInvalid => "SignatureInvalid",
            PackError::UnexpectedMember => "UnexpectedMember",
            PackError::HashMismatch => "HashMismatch",
            PackError::FormatNewer => "FormatNewer",
            PackError::Unreadable => "Unreadable",
            PackError::ManifestIncomplete => "ManifestIncomplete",
            PackError::UnknownModuleVersion => "UnknownModuleVersion",
            PackError::ContentInvalid(_) => "ContentInvalid",
        }
    }
}

impl From<PackRefusal> for PackError {
    fn from(refusal: PackRefusal) -> PackError {
        match refusal {
            PackRefusal::SignatureInvalid => PackError::SignatureInvalid,
            PackRefusal::UnexpectedMember => PackError::UnexpectedMember,
            PackRefusal::HashMismatch => PackError::HashMismatch,
            PackRefusal::FormatNewer => PackError::FormatNewer,
            PackRefusal::Unreadable => PackError::Unreadable,
        }
    }
}
