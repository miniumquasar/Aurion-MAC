//! L4 `licensing` (H2, plan section 35): the licence of this installation.
//!
//! One file, `licence.json`, in the application data folder beside the library index. It holds
//! the installation code, the key texts entered, the serials revoked by revocation files entered,
//! and the sealed latest day seen. No client figure is written to it, and a licence grants no
//! accounting role. A file that cannot be read is moved aside and a fresh one started.
//!
//! Without a licence in its term or grace, a vault is writable for `TRIAL_DAYS` from the day of
//! its first audit row, `VAULT_CREATED` (owner decisions, 2026-12-13 and 2026-12-25); that row is in the hash
//! chain, so its date is not edited quietly. When the trial, or a term and its grace, have
//! passed, the books are read-only: reading, export, backup, restore and licence entry stay open.

use std::fs;
use std::path::Path;

use aurion_l0_platform::licence::{self, Entered, Licence, LicenceRefusal, LicenceState};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::commands::CommandError;

#[derive(Debug, Default, Serialize, Deserialize)]
struct LicenceFile {
    installation: String,
    keys: Vec<String>,
    revoked: Vec<u32>,
    seen: Option<Seen>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Seen {
    day: String,
    seal: String,
}

/// The licence of this installation, as the licence card and the title bar show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LicenceView {
    /// `unlicensed`, `not_started`, `active`, `grace` or `read_only`.
    pub state: String,
    /// The holder named in the licence; printed in the title bar.
    pub holder: Option<String>,
    pub serial: Option<u32>,
    pub term_start: Option<String>,
    pub term_end: Option<String>,
    /// The last day the books stay writable after the term.
    pub grace_until: Option<String>,
    /// The code a licence bound to this installation is issued for, `XXXX-XXXX`.
    pub installation_code: String,
    /// The computer's clock reads earlier than a day this installation has already seen; the
    /// later day counts.
    pub clock_behind: bool,
}

/// `enter_licence`: the text of a licence key or a revocation, typed or read from its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EnterLicenceArgs {
    pub text: String,
}

/// `licence_status` takes no arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LicenceStatusArgs {}

/// Days a vault is writable with no licence in its term or grace, counting its creation day
/// (owner decision, 2026-12-25).
pub const TRIAL_DAYS: u16 = 60;

fn refused(code: &str, detail: &str) -> CommandError {
    CommandError::Vault { code: code.to_owned(), detail: detail.to_owned() }
}

fn load(file: &Path) -> Result<(LicenceFile, [u8; 5]), CommandError> {
    let parsed = fs::read_to_string(file).ok().map(|text| serde_json::from_str::<LicenceFile>(&text));
    let data = match parsed {
        Some(Ok(data)) => data,
        Some(Err(_)) => {
            let _ = fs::rename(file, file.with_extension("json.unreadable"));
            LicenceFile::default()
        }
        None => LicenceFile::default(),
    };
    if let Some(code) = licence::installation_of(&data.installation) {
        return Ok((data, code));
    }
    // A new installation takes the machine's code (owner decision, 2026-12-25); an existing one
    // keeps the code its licences were issued for.
    let code = match licence::machine_installation() {
        Some(code) => code,
        None => licence::new_installation().map_err(|_| refused("LicenceStoreFailed", "No random source for the installation code."))?,
    };
    let data = LicenceFile { installation: licence::installation_text(&code), ..data };
    save(file, &data)?;
    Ok((data, code))
}

fn save(file: &Path, data: &LicenceFile) -> Result<(), CommandError> {
    let failed = |e: String| refused("LicenceStoreFailed", &e);
    let text = serde_json::to_string_pretty(data).map_err(|e| failed(e.to_string()))?;
    if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| failed(format!("{}: {e}", parent.display())))?;
    }
    let partial = file.with_extension("json.partial");
    fs::write(&partial, text).map_err(|e| failed(format!("{}: {e}", partial.display())))?;
    fs::rename(&partial, file).map_err(|e| {
        let _ = fs::remove_file(&partial);
        failed(format!("{}: {e}", file.display()))
    })
}

fn licences(data: &LicenceFile) -> Vec<Licence> {
    data.keys
        .iter()
        .filter_map(|text| match licence::read(text) {
            Ok(Entered::Licence(l)) => Some(l),
            _ => None,
        })
        .collect()
}

/// The standing today, after moving the sealed latest-day-seen mark forward, and the day that
/// counts as today (the later of the clock and the mark). A mark whose seal does not match is
/// ignored (a deterrent only).
fn standing(file: &Path, today: &str) -> Result<(licence::Standing, String, u16), CommandError> {
    let (mut data, code) = load(file)?;
    let today = licence::day_of(today).ok_or_else(|| refused("LicenceStoreFailed", "Today is outside the licence calendar."))?;
    let seen = data
        .seen
        .as_ref()
        .and_then(|s| licence::day_of(&s.day).filter(|day| licence::seal(&code, *day) == s.seal));
    if seen.is_none_or(|seen| today > seen) {
        data.seen = Some(Seen { day: licence::iso_of(today), seal: licence::seal(&code, today) });
        save(file, &data)?;
    }
    let standing = licence::standing(&licences(&data), &data.revoked, &code, today, seen);
    Ok((standing, data.installation, seen.map_or(today, |seen| seen.max(today))))
}

/// `licence_status`: the licence of this installation today.
pub fn status(file: &Path, today: &str) -> Result<LicenceView, CommandError> {
    let (standing, installation_code, _) = standing(file, today)?;
    let state = match standing.state {
        LicenceState::Unlicensed => "unlicensed",
        LicenceState::NotStarted => "not_started",
        LicenceState::Active => "active",
        LicenceState::Grace => "grace",
        LicenceState::ReadOnly => "read_only",
    };
    let licence = standing.licence.as_ref();
    Ok(LicenceView {
        state: state.to_owned(),
        holder: licence.map(|l| l.holder.clone()),
        serial: licence.map(|l| l.serial),
        term_start: licence.map(|l| licence::iso_of(l.start)),
        term_end: licence.map(|l| licence::iso_of(l.end())),
        grace_until: licence.map(|l| licence::iso_of(l.end().saturating_add(licence::GRACE_DAYS))),
        installation_code,
        clock_behind: standing.clock_behind,
    })
}

/// Where the licence leaves writing today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writing {
    /// A licence is in its term or grace.
    Open,
    /// The term and grace of the latest licence have passed.
    ReadOnly,
    /// No licence is in its term or grace: each vault has its trial. Holds the day that counts.
    Trial(u16),
}

/// Where the licence leaves writing today. An installation that never had a licence file is
/// unlicensed, and none is made for it here.
pub fn writing(file: &Path, today: &str) -> Result<Writing, CommandError> {
    if !file.exists() {
        return licence::day_of(today)
            .map(Writing::Trial)
            .ok_or_else(|| refused("LicenceStoreFailed", "Today is outside the licence calendar."));
    }
    let (standing, _, day) = standing(file, today)?;
    Ok(match standing.state {
        LicenceState::Active | LicenceState::Grace => Writing::Open,
        LicenceState::ReadOnly => Writing::ReadOnly,
        LicenceState::Unlicensed | LicenceState::NotStarted => Writing::Trial(day),
    })
}

/// Whether the trial of a vault whose first audit row is dated `created_utc` is over on `day`.
pub fn trial_over(created_utc: &str, day: u16) -> bool {
    created_utc
        .get(..10)
        .and_then(licence::day_of)
        .is_some_and(|created| day >= created.saturating_add(TRIAL_DAYS))
}

/// `enter_licence`: keeps a licence key, or the serials of a revocation, after checking it.
/// A key already entered is kept once; a revoked key or one bound to another installation is
/// refused.
pub fn enter(file: &Path, text: &str, today: &str) -> Result<LicenceView, CommandError> {
    let entered = licence::read(text).map_err(|refusal| match refusal {
        LicenceRefusal::NotAKey => refused("LicenceNotAKey", "This is not an AURION licence key."),
        LicenceRefusal::Mistyped(group) => refused("LicenceMistyped", &format!("Group {group} of the key is mistyped.")),
        LicenceRefusal::Malformed => refused("LicenceNotAKey", "The key does not read as a licence of this version."),
        LicenceRefusal::UnknownSigner | LicenceRefusal::BadSignature => {
            refused("LicenceSignature", "The key is not signed by a licence key this version trusts.")
        }
        LicenceRefusal::WrongProduct => refused("LicenceWrongProduct", "The key is for another product."),
    })?;
    let (mut data, code) = load(file)?;
    match entered {
        Entered::Licence(l) => {
            if licence::is_revoked(l.serial, &data.revoked) {
                return Err(refused("LicenceRevoked", &format!("Licence {} has been revoked.", l.serial)));
            }
            if !l.fits(&code) {
                return Err(refused("LicenceOtherInstallation", "The key is bound to another installation."));
            }
            if !licences(&data).contains(&l) {
                data.keys.push(text.split_whitespace().collect());
            }
        }
        Entered::Revocation(serials) => {
            for serial in serials {
                if !data.revoked.contains(&serial) {
                    data.revoked.push(serial);
                }
            }
        }
    }
    save(file, &data)?;
    status(file, today)
}

/// Why the licence closes writing today, if it does (H2): `LicenceReadOnly` once the latest
/// licence's term and grace have passed; `LicenceTrialEnded` once no licence is in its term or
/// grace and `vault` is past its trial. With no vault (creating one) only the first applies. A
/// host with no application data folder holds no licence. The licence is worked out once a day,
/// and again after a licence is entered.
pub(crate) fn licence_refusal(
    app_data: Option<&std::path::Path>,
    cache: &mut Option<(String, crate::licensing::Writing)>,
    today: &str,
    vault: Option<&aurion_l1_ledger::LedgerConnection>,
) -> Result<Option<&'static str>, CommandError> {
    use crate::licensing::Writing;
    let Some(dir) = app_data else {
        return Ok(None);
    };
    let writing = match cache.as_ref() {
        Some((day, writing)) if day == today => *writing,
        _ => {
            let writing = crate::licensing::writing(&dir.join("licence.json"), today)?;
            *cache = Some((today.to_owned(), writing));
            writing
        }
    };
    match (writing, vault) {
        (Writing::ReadOnly, _) => Ok(Some("LicenceReadOnly")),
        (Writing::Trial(day), Some(vault)) => {
            let created: String = vault
                .sqlite()
                .query_row("SELECT utc FROM l1_audit_event WHERE seq = 1", [], |row| row.get(0))
                .map_err(|e| CommandError::from(aurion_l1_ledger::LedgerError::from(e)))?;
            Ok(crate::licensing::trial_over(&created, day).then_some("LicenceTrialEnded"))
        }
        _ => Ok(None),
    }
}
