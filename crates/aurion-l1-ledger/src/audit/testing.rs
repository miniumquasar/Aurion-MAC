//! The actor that the unit tests of this crate act as.
//!
//! It lives in the defining module of `HumanActor`, the one place in this
//! crate where `cargo xtask check-human-actor` accepts the constructor.

use super::{HumanActor, SessionRef, UserId};

/// A human actor for tests: user 1 in a session named `test-session`.
pub(crate) fn test_actor() -> HumanActor {
    HumanActor::from_session(UserId(1), SessionRef::new("test-session"))
}
