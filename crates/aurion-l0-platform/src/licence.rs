//! L0 `licence` (H2, plan section 35, WP04): the offline signed licence.
//!
//! A licence key is a binary payload signed with Ed25519 behind a domain prefix, written in
//! Crockford base32 in groups of up to four symbols, each group followed by a check symbol (its
//! value modulo 37), so a mistyped group is named. The licence public keys and the revoked
//! serials are compiled in and change only with a release; revocations issued later travel as
//! files of the same form. The design follows Aeterna's signed licence, made fully offline; no
//! code is taken from it. Nothing here reads the network or the clock: the caller passes today.
//!
//! A licence grants no accounting role. When a term and its grace have passed, the caller keeps
//! reading, export, backup, restore and licence entry open; only writing to the books stops.

use hmac::{Hmac, KeyInit, Mac};

const DOMAIN: &[u8] = b"AURION-LICENCE-1\0";
const PREFIX: &str = "AUR1";
const VERSION: u8 = 1;
const KIND_LICENCE: u8 = 1;
const KIND_REVOCATION: u8 = 2;
const SYMBOLS: &[u8; 37] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ*~$=U";
const SIGNATURE_LEN: usize = 64;

/// The product number of AURION in a licence key.
pub const PRODUCT_AURION: u8 = 1;
/// Days after a term ends during which the books stay writable (owner decision, 2026-12-25).
pub const GRACE_DAYS: u16 = 3;
/// The longest holder name a key carries, in bytes.
pub const HOLDER_MAX: usize = 64;

/// The licence-signing public keys of this release, by key number. The publisher's keys arrive
/// with the first release; no private key is ever in a repository.
const RELEASE_KEYS: &[(u8, [u8; 32])] = &[];
/// Serials this release refuses whatever their signature.
const REVOKED: &[u32] = &[];

/// The number of the development licence key. Its secret is public (RFC 8032 TEST 1), so only
/// this crate's tests and `test-keys` trust it, and `xtask check-test-keys` (INV-C02) fails a
/// release build that enables the feature.
#[cfg(any(test, feature = "test-keys", feature = "test-fixtures"))]
pub const TEST_LICENCE_KEY: u8 = 255;

#[cfg(feature = "test-fixtures")]
static TRUSTED_FOR_TESTS: std::sync::Mutex<Vec<(u8, [u8; 32])>> = std::sync::Mutex::new(Vec::new());

/// Test builds only: trusts one more licence key in this process. A release build has no way
/// to add a key at run time.
#[cfg(feature = "test-fixtures")]
pub fn trust_for_tests(number: u8, key: [u8; 32]) {
    if let Ok(mut keys) = TRUSTED_FOR_TESTS.lock() {
        keys.push((number, key));
    }
}

fn public_key(number: u8) -> Option<[u8; 32]> {
    #[cfg(any(test, feature = "test-keys"))]
    if number == TEST_LICENCE_KEY {
        return Some(crate::crypto::TEST_PUBLIC_KEY);
    }
    #[cfg(feature = "test-fixtures")]
    if let Some(key) = TRUSTED_FOR_TESTS
        .lock()
        .ok()
        .and_then(|keys| keys.iter().find(|(n, _)| *n == number).map(|(_, key)| *key))
    {
        return Some(key);
    }
    RELEASE_KEYS.iter().find(|(n, _)| *n == number).map(|(_, key)| *key)
}

/// Why a key text was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LicenceRefusal {
    /// Not a licence key: no `AUR1` prefix, a symbol outside the alphabet or a group too long.
    NotAKey,
    /// The check symbol of this group (counted from 1) does not match: a symbol was mistyped.
    Mistyped(usize),
    /// The symbols decode, but not to a payload of this version.
    Malformed,
    /// Signed by a key this build does not hold.
    UnknownSigner,
    /// The signature does not verify.
    BadSignature,
    /// A key for another product.
    WrongProduct,
}

/// One licence: who holds it, for how long, and on which installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Licence {
    pub serial: u32,
    pub term_months: u8,
    /// Day numbers (see `day_of`).
    pub issued: u16,
    pub start: u16,
    /// The installation code it is bound to; all zero for any installation.
    pub machine: [u8; 5],
    pub holder: String,
}

impl Licence {
    /// The last day of the term: the start moved on by the term's months, less one day. A
    /// renewal starts the day after.
    pub fn end(&self) -> u16 {
        let (y, m, d) = civil_from_days(i64::from(self.start) + EPOCH);
        let months = m - 1 + i64::from(self.term_months);
        let (y, m) = (y + months.div_euclid(12), months.rem_euclid(12) + 1);
        let day = d.min(month_len(y, m));
        u16::try_from(days_from_civil(y, m, day) - EPOCH - 1).unwrap_or(u16::MAX)
    }

    /// Whether the licence may be used on the installation with this code.
    pub fn fits(&self, installation: &[u8; 5]) -> bool {
        self.machine == [0; 5] || self.machine == *installation
    }

    /// The unsigned payload, for the issuing tool and tests.
    pub fn payload(&self, key: u8) -> Vec<u8> {
        let mut payload = vec![VERSION, key, KIND_LICENCE, PRODUCT_AURION, self.term_months];
        payload.extend_from_slice(&self.serial.to_be_bytes());
        payload.extend_from_slice(&self.issued.to_be_bytes());
        payload.extend_from_slice(&self.start.to_be_bytes());
        payload.extend_from_slice(&self.machine);
        payload.push(u8::try_from(self.holder.len()).unwrap_or(u8::MAX));
        payload.extend_from_slice(self.holder.as_bytes());
        payload
    }
}

/// The unsigned payload of a revocation of these serials.
pub fn revocation_payload(key: u8, serials: &[u32]) -> Vec<u8> {
    let mut payload = vec![VERSION, key, KIND_REVOCATION];
    payload.extend_from_slice(&u16::try_from(serials.len()).unwrap_or(u16::MAX).to_be_bytes());
    for serial in serials {
        payload.extend_from_slice(&serial.to_be_bytes());
    }
    payload
}

/// What a verified key text carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entered {
    Licence(Licence),
    Revocation(Vec<u32>),
}

/// Signs a payload and writes it as key text. The issuing tool holds the secret; tests use the
/// public RFC 8032 test secret.
pub fn write_key(payload: &[u8], secret: &[u8; 32]) -> String {
    use ed25519_dalek::Signer;
    let signature = ed25519_dalek::SigningKey::from_bytes(secret).sign(&signed(payload));
    let mut bytes = payload.to_vec();
    bytes.extend_from_slice(&signature.to_bytes());
    encode(&bytes)
}

/// Reads a key text: its check symbols, its signature by a compiled-in key, and its payload.
pub fn read(text: &str) -> Result<Entered, LicenceRefusal> {
    let bytes = decode(text)?;
    if bytes.len() < 3 + SIGNATURE_LEN {
        return Err(LicenceRefusal::Malformed);
    }
    let (payload, signature) = bytes.split_at(bytes.len() - SIGNATURE_LEN);
    if payload[0] != VERSION {
        return Err(LicenceRefusal::Malformed);
    }
    let key = public_key(payload[1]).ok_or(LicenceRefusal::UnknownSigner)?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|_| LicenceRefusal::UnknownSigner)?;
    let signature = <[u8; SIGNATURE_LEN]>::try_from(signature).map_err(|_| LicenceRefusal::Malformed)?;
    key.verify_strict(&signed(payload), &ed25519_dalek::Signature::from_bytes(&signature))
        .map_err(|_| LicenceRefusal::BadSignature)?;
    match payload[2] {
        KIND_LICENCE => read_licence(payload).map(Entered::Licence),
        KIND_REVOCATION => read_revocation(payload).map(Entered::Revocation),
        _ => Err(LicenceRefusal::Malformed),
    }
}

fn signed(payload: &[u8]) -> Vec<u8> {
    let mut message = DOMAIN.to_vec();
    message.extend_from_slice(payload);
    message
}

fn read_licence(p: &[u8]) -> Result<Licence, LicenceRefusal> {
    if p.len() < 19 {
        return Err(LicenceRefusal::Malformed);
    }
    if p[3] != PRODUCT_AURION {
        return Err(LicenceRefusal::WrongProduct);
    }
    let holder_len = usize::from(p[18]);
    if p[4] == 0 || holder_len == 0 || holder_len > HOLDER_MAX || p.len() != 19 + holder_len {
        return Err(LicenceRefusal::Malformed);
    }
    let holder = std::str::from_utf8(&p[19..]).map_err(|_| LicenceRefusal::Malformed)?;
    Ok(Licence {
        term_months: p[4],
        serial: u32::from_be_bytes([p[5], p[6], p[7], p[8]]),
        issued: u16::from_be_bytes([p[9], p[10]]),
        start: u16::from_be_bytes([p[11], p[12]]),
        machine: [p[13], p[14], p[15], p[16], p[17]],
        holder: holder.to_owned(),
    })
}

fn read_revocation(p: &[u8]) -> Result<Vec<u32>, LicenceRefusal> {
    if p.len() < 5 {
        return Err(LicenceRefusal::Malformed);
    }
    let count = usize::from(u16::from_be_bytes([p[3], p[4]]));
    if p.len() != 5 + 4 * count {
        return Err(LicenceRefusal::Malformed);
    }
    Ok(p[5..].chunks(4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])).collect())
}

/// Whether this release, or a revocation entered since, refuses the serial.
pub fn is_revoked(serial: u32, entered: &[u32]) -> bool {
    REVOKED.contains(&serial) || entered.contains(&serial)
}

/// Where a set of licences leaves this installation today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenceState {
    /// No usable licence entered.
    Unlicensed,
    /// The only usable licence starts later.
    NotStarted,
    Active,
    /// The term has ended; the books stay writable until the grace ends.
    Grace,
    /// Term and grace have passed: reading, export, backup, restore and licence entry only.
    ReadOnly,
}

/// The state, the licence it comes from, and whether the clock reads earlier than a day this
/// installation has already seen (shown as a warning; the later day counts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub state: LicenceState,
    pub licence: Option<Licence>,
    pub clock_behind: bool,
}

/// The standing of the licences on this installation. `seen` is the sealed latest day seen;
/// the later of it and `today` counts, a deterrent only against a clock set back.
pub fn standing(licences: &[Licence], revoked: &[u32], installation: &[u8; 5], today: u16, seen: Option<u16>) -> Standing {
    let effective = seen.map_or(today, |seen| seen.max(today));
    let clock_behind = seen.is_some_and(|seen| seen > today.saturating_add(1));
    let usable: Vec<&Licence> = licences
        .iter()
        .filter(|l| !is_revoked(l.serial, revoked) && l.fits(installation))
        .collect();
    let of = |state, licence: Option<&Licence>| Standing { state, licence: licence.cloned(), clock_behind };
    if let Some(l) = usable.iter().filter(|l| l.start <= effective && effective <= l.end()).max_by_key(|l| l.end()) {
        return of(LicenceState::Active, Some(l));
    }
    if let Some(l) = usable.iter().filter(|l| l.end() < effective).max_by_key(|l| l.end()) {
        let state = if effective <= l.end().saturating_add(GRACE_DAYS) { LicenceState::Grace } else { LicenceState::ReadOnly };
        return of(state, Some(l));
    }
    match usable.iter().min_by_key(|l| l.start) {
        Some(l) => of(LicenceState::NotStarted, Some(l)),
        None => of(LicenceState::Unlicensed, None),
    }
}

/// A new random installation code.
pub fn new_installation() -> Result<[u8; 5], crate::L0Error> {
    let mut code = [0_u8; 5];
    getrandom::fill(&mut code).map_err(|_| crate::L0Error::StorageFailed("no random source".to_owned()))?;
    Ok(code)
}

/// The installation code of this computer, from the operating system's machine identifier
/// (owner decision, 2026-12-25): the first five bytes of its SHA-256 behind a domain, so the
/// identifier itself is never stored or shown. `None` when the system gives none.
pub fn machine_installation() -> Option<[u8; 5]> {
    machine_installation_of(&os_machine_id()?)
}

fn machine_installation_of(id: &str) -> Option<[u8; 5]> {
    use sha2::Digest;
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    let digest = sha2::Sha256::new().chain_update(b"AURION-INSTALLATION-1\0").chain_update(id.as_bytes()).finalize();
    <[u8; 5]>::try_from(&digest[..5]).ok()
}

/// The machine identifier the operating system keeps: IOPlatformUUID on macOS, MachineGuid on
/// Windows, /etc/machine-id elsewhere. Read locally; nothing is sent anywhere.
fn os_machine_id() -> Option<String> {
    let run = |program: &str, args: &[&str]| {
        let output = std::process::Command::new(program).args(args).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    if cfg!(target_os = "macos") {
        let text = run("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"])?;
        let line = text.lines().find(|line| line.contains("\"IOPlatformUUID\""))?;
        line.rsplit('"').nth(1).map(str::to_owned)
    } else if cfg!(windows) {
        let text = run("reg", &["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"])?;
        let line = text.lines().find(|line| line.contains("MachineGuid"))?;
        line.split_whitespace().last().map(str::to_owned)
    } else {
        std::fs::read_to_string("/etc/machine-id").ok()
    }
}

/// The installation code as shown to a person: eight symbols, `XXXX-XXXX`.
pub fn installation_text(code: &[u8; 5]) -> String {
    let symbols: String = to_symbols(code).iter().map(|s| char::from(SYMBOLS[usize::from(*s)])).collect();
    format!("{}-{}", &symbols[..4], &symbols[4..])
}

/// Reads an installation code written by `installation_text`.
pub fn installation_of(text: &str) -> Option<[u8; 5]> {
    let values: Option<Vec<u8>> = text.chars().filter(|c| *c != '-').map(value).collect();
    <[u8; 5]>::try_from(from_symbols(&values?)?).ok()
}

/// The seal of the latest day seen: a keyed hash, so an edited mark is noticed. A deterrent
/// only; the installation code is the key.
pub fn seal(installation: &[u8; 5], day: u16) -> String {
    let Ok(mut mac) = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(installation) else {
        return String::new();
    };
    mac.update(b"aurion.licence.seen");
    mac.update(&day.to_be_bytes());
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

// ---- dates: day numbers from 2000-01-01 ------------------------------------

const EPOCH: i64 = 10_957; // 2000-01-01, in days from 1970-01-01

/// The day number of an ISO date `YYYY-MM-DD` from 2000-01-01 to 2179.
pub fn day_of(iso: &str) -> Option<u16> {
    let mut parts = iso.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    let days = days_from_civil(y, m, d);
    if civil_from_days(days) != (y, m, d) {
        return None;
    }
    u16::try_from(days - EPOCH).ok()
}

/// The ISO date of a day number.
pub fn iso_of(day: u16) -> String {
    let (y, m, d) = civil_from_days(i64::from(day) + EPOCH);
    format!("{y:04}-{m:02}-{d:02}")
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn month_len(y: i64, m: i64) -> i64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1)
}

// ---- Crockford base32 with a check symbol per group -------------------------

fn value(c: char) -> Option<u8> {
    let c = match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        other => other,
    };
    SYMBOLS[..32].iter().position(|s| char::from(*s) == c).and_then(|p| u8::try_from(p).ok())
}

fn to_symbols(bytes: &[u8]) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0_u32, 0_u32);
    for byte in bytes {
        acc = (acc << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(((acc >> bits) & 31) as u8);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(((acc << (5 - bits)) & 31) as u8);
    }
    out
}

fn from_symbols(values: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0_u32, 0_u32);
    for v in values {
        acc = (acc << 5) | u32::from(*v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Only the zero padding of the last symbol may be left over.
    (bits < 5 && acc == 0).then_some(out)
}

fn encode(bytes: &[u8]) -> String {
    let mut text = String::from(PREFIX);
    for group in to_symbols(bytes).chunks(4) {
        text.push('-');
        let mut total = 0_u32;
        for symbol in group {
            text.push(char::from(SYMBOLS[usize::from(*symbol)]));
            total = total * 32 + u32::from(*symbol);
        }
        text.push(char::from(SYMBOLS[(total % 37) as usize]));
    }
    text
}

fn decode(text: &str) -> Result<Vec<u8>, LicenceRefusal> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    let mut groups = cleaned.split('-');
    if groups.next() != Some(PREFIX) {
        return Err(LicenceRefusal::NotAKey);
    }
    let mut values = Vec::new();
    for (index, group) in groups.enumerate() {
        let chars: Vec<char> = group.chars().collect();
        let Some((check, data)) = chars.split_last() else {
            return Err(LicenceRefusal::NotAKey);
        };
        if data.is_empty() || data.len() > 4 {
            return Err(LicenceRefusal::NotAKey);
        }
        let mut total = 0_u32;
        for c in data {
            let symbol = value(*c).ok_or(LicenceRefusal::NotAKey)?;
            values.push(symbol);
            total = total * 32 + u32::from(symbol);
        }
        let check = value(*check).map(usize::from).or_else(|| SYMBOLS.iter().position(|s| char::from(*s) == *check));
        if check != Some((total % 37) as usize) {
            return Err(LicenceRefusal::Mistyped(index + 1));
        }
    }
    from_symbols(&values).ok_or(LicenceRefusal::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032 section 7.1, TEST 1: the public secret of the development key.
    const TEST_SECRET: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];

    #[test]
    fn a_signed_key_reads_back_and_its_term_runs_into_grace_then_read_only() {
        let start = day_of("2027-01-01").unwrap();
        let licence = Licence { serial: 42, term_months: 12, issued: start, start, machine: [0; 5], holder: "Ledger & Co".to_owned() };
        let text = write_key(&licence.payload(TEST_LICENCE_KEY), &TEST_SECRET);
        assert_eq!(read(&text.to_lowercase()), Ok(Entered::Licence(licence.clone())));
        assert_eq!(iso_of(licence.end()), "2027-12-31");

        // One symbol changed in the third group is named; a forged payload fails its signature.
        let mut chars: Vec<char> = text.chars().collect();
        let at = text.match_indices('-').nth(2).unwrap().0 + 1;
        chars[at] = if chars[at] == '7' { '8' } else { '7' };
        assert_eq!(read(&chars.into_iter().collect::<String>()), Err(LicenceRefusal::Mistyped(3)));
        let mut forged = licence.payload(TEST_LICENCE_KEY);
        forged[4] = 99;
        let mut bytes = forged;
        bytes.extend_from_slice(&decode(&text).unwrap()[licence.payload(TEST_LICENCE_KEY).len()..]);
        assert_eq!(read(&encode(&bytes)), Err(LicenceRefusal::BadSignature));

        // The machine code is a stable digest of the identifier, never the identifier itself.
        let a = machine_installation_of("4C4C4544-0042-3510-8051-B4C04F395A31");
        assert_eq!(a, machine_installation_of(" 4C4C4544-0042-3510-8051-B4C04F395A31\n"));
        assert!(a.is_some() && a != machine_installation_of("another") && machine_installation_of(" ").is_none());

        let here = [1, 2, 3, 4, 5];
        let state = |day: &str, seen: Option<&str>| standing(std::slice::from_ref(&licence), &[], &here, day_of(day).unwrap(), seen.and_then(day_of)).state;
        assert_eq!(state("2026-12-31", None), LicenceState::NotStarted);
        assert_eq!(state("2027-06-30", None), LicenceState::Active);
        assert_eq!(state("2028-01-03", None), LicenceState::Grace);
        assert_eq!(state("2028-01-04", None), LicenceState::ReadOnly);
        // A clock set back does not reopen the books.
        assert_eq!(state("2027-06-30", Some("2028-02-01")), LicenceState::ReadOnly);
        assert_eq!(standing(std::slice::from_ref(&licence), &[42], &here, start, None).state, LicenceState::Unlicensed);
        let bound = Licence { machine: [9; 5], ..licence.clone() };
        assert_eq!(standing(&[bound], &[], &here, start, None).state, LicenceState::Unlicensed);

        let revocation = write_key(&revocation_payload(TEST_LICENCE_KEY, &[42, 7]), &TEST_SECRET);
        assert_eq!(read(&revocation), Ok(Entered::Revocation(vec![42, 7])));
        assert_eq!(installation_of(&installation_text(&here)), Some(here));
        assert_ne!(seal(&here, 1), seal(&here, 2));
    }
}
