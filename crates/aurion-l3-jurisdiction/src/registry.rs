//! The cartridges compiled into the app (06 section 2.2: a pack's
//! `cartridge_id`, `kind` and `module_version` must match one of them).
//!
//! A release build compiles the real cartridges. A build with `test-fixtures`
//! adds the test cartridges TP and TP-overlay, whose module is test-only and
//! whose data is test data (07_INVARIANTS.md section 3).

use aurion_cartridge_api::Cartridge;

#[cfg(any(test, feature = "test-fixtures"))]
pub use self::test_cartridge::{TP_ID, TP_OVERLAY_ID};

/// Every cartridge compiled into this build.
pub fn compiled_cartridges() -> Vec<&'static dyn Cartridge> {
    #[allow(unused_mut)]
    let mut cartridges: Vec<&'static dyn Cartridge> = vec![&aurion_cart_uk::UK];
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        cartridges.push(&test_cartridge::TP);
        cartridges.push(&test_cartridge::TP_OVERLAY);
    }
    cartridges
}

#[cfg(any(test, feature = "test-fixtures"))]
mod test_cartridge {
    use aurion_cartridge_api::{
        Cartridge, CartridgeKind, ConfigIssue, ConfigurationSchema, ConfigurationValues,
        check_against_schema,
    };

    /// The id of the national test cartridge.
    pub const TP_ID: &str = "tp";
    /// The id of the test overlay.
    pub const TP_OVERLAY_ID: &str = "tp-overlay";

    /// A test cartridge: identity, one module version and the generic
    /// configuration check.
    pub struct TestCartridge {
        id: &'static str,
        kind: CartridgeKind,
    }

    pub static TP: TestCartridge = TestCartridge {
        id: TP_ID,
        kind: CartridgeKind::National,
    };

    pub static TP_OVERLAY: TestCartridge = TestCartridge {
        id: TP_OVERLAY_ID,
        kind: CartridgeKind::Overlay,
    };

    impl Cartridge for TestCartridge {
        fn id(&self) -> &str {
            self.id
        }

        fn kind(&self) -> CartridgeKind {
            self.kind
        }

        fn module_versions(&self) -> &[u64] {
            &[1]
        }

        fn check_configuration(
            &self,
            schema: &ConfigurationSchema,
            values: &ConfigurationValues,
        ) -> Vec<ConfigIssue> {
            check_against_schema(schema, values)
        }
    }
}
