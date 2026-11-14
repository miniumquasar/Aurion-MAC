//! Where the repository is.

use std::path::PathBuf;

/// `app/`, located from this crate's manifest directory at compile time.
pub fn app_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}
