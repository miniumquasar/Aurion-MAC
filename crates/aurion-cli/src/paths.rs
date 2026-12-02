//! Where the repository is.

use std::path::{Path, PathBuf};

/// `app/`, located from this crate's manifest directory at compile time.
/// `app/SLICE` and the check report are read from it at run time, never at
/// compile time.
pub fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The folder where installed cartridge packs are kept: one per computer and
/// user, shared by every vault (owner's choice of 2026-11-22). `AURION_PACK_DIR`
/// overrides it, which the scripts use to keep a run's packs apart. The folder
/// is created by the first `install_pack`.
pub fn pack_store() -> PathBuf {
    if let Some(dir) = std::env::var_os("AURION_PACK_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("AURION")
            .join("packs")
    } else {
        home.join(".local")
            .join("share")
            .join("aurion")
            .join("packs")
    }
}

/// The application data folder: the library index (`library.json`) and the automatic
/// closing snapshots (`snapshots/`) of every vault live here (S13, D-26), one per computer
/// and user. `AURION_APP_DATA` overrides it, which the scripts and the tests use to keep a
/// run's files apart.
pub fn app_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AURION_APP_DATA") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("AURION")
    } else {
        home.join(".local").join("share").join("aurion")
    }
}
