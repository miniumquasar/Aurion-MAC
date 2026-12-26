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
    data_root().join("packs")
}

/// This user's data folder on this computer. On Windows the local profile, not the roaming
/// one: a roaming profile is copied to a server, and the closing snapshots are kept here.
fn data_root() -> PathBuf {
    let folder = |name: &str| std::env::var_os(name).map_or_else(|| PathBuf::from("."), PathBuf::from);
    if cfg!(windows) {
        folder("LOCALAPPDATA").join("AURION")
    } else if cfg!(target_os = "macos") {
        folder("HOME").join("Library").join("Application Support").join("AURION")
    } else {
        folder("HOME").join(".local").join("share").join("aurion")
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
    data_root()
}
