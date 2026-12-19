//! L0 `crypto`: the data key, Argon2id key slots and the recovery key
//! (D-29, D-153). Stubs of S03 build step 1.

use crate::L0Error;

/// What a person types to open a vault.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    Passphrase(String),
    RecoveryKey(String),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A credential is never printed.
        f.write_str("Credential(..)")
    }
}

/// Argon2id parameters and the salt of one slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    pub salt: [u8; 16],
}

/// The random 256-bit data key. Never serialised, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct DataKey(pub [u8; 32]);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataKey(..)")
    }
}

/// An opaque L0 id of a key slot. L0 knows no user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeySlotId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySlotKind {
    User,
    Recovery,
}

/// One slot: the data key wrapped by AES-256-GCM under a key derived from a
/// credential, with a random 96-bit nonce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySlot {
    pub id: KeySlotId,
    pub kind: KeySlotKind,
    pub nonce: [u8; 12],
    pub wrapped_key: Vec<u8>,
    pub kdf: KdfParams,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct KeySlotSet {
    pub slots: Vec<KeySlot>,
}

/// A fresh key set: one user slot, one recovery slot and the recovery key,
/// shown once.
#[derive(Clone)]
pub struct KeySet {
    pub data_key: DataKey,
    pub user_slot: KeySlot,
    pub recovery_slot: KeySlot,
    pub recovery_key: String,
}

impl std::fmt::Debug for KeySet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The recovery key is shown once to the person and never printed.
        f.debug_struct("KeySet")
            .field("user_slot", &self.user_slot.id)
            .field("recovery_slot", &self.recovery_slot.id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct UnlockedKey {
    pub data_key: DataKey,
    pub slot_id: KeySlotId,
}

impl KdfParams {
    /// The floor of 05 section 2: m = 19 MiB, t = 2, p = 1.
    pub const FLOOR_MEMORY_KIB: u32 = 19 * 1024;
    pub const FLOOR_ITERATIONS: u32 = 2;
    pub const FLOOR_PARALLELISM: u32 = 1;

    /// The standard parameters of 05 section 2: t = 3, p = 4, m = 64 MiB,
    /// with the given 128-bit salt.
    #[must_use]
    pub fn standard(salt: [u8; 16]) -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 4,
            salt,
        }
    }

    /// The standard parameters with a fresh random salt.
    pub fn standard_random() -> Result<Self, L0Error> {
        Ok(Self::standard(random()?))
    }

    /// The floor parameters with a fresh random salt, for tests and scripts
    /// that must stay fast.
    pub fn floor_random() -> Result<Self, L0Error> {
        Ok(Self::floor(random()?))
    }

    /// The floor parameters, for tests that must stay fast.
    #[must_use]
    pub fn floor(salt: [u8; 16]) -> Self {
        Self {
            memory_kib: Self::FLOOR_MEMORY_KIB,
            iterations: Self::FLOOR_ITERATIONS,
            parallelism: Self::FLOOR_PARALLELISM,
            salt,
        }
    }

    fn check(&self) -> Result<(), L0Error> {
        if self.memory_kib < Self::FLOOR_MEMORY_KIB
            || self.iterations < Self::FLOOR_ITERATIONS
            || self.parallelism < Self::FLOOR_PARALLELISM
        {
            return Err(L0Error::KdfParamsInvalid);
        }
        Ok(())
    }
}

fn random<const N: usize>() -> Result<[u8; N], L0Error> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| L0Error::StorageFailed(format!("no random data: {error}")))?;
    Ok(bytes)
}

/// The bytes a credential derives its key from. A recovery key is read
/// without its dashes, whitespace and check characters and in lowercase, so
/// the grouping a person types does not matter.
fn credential_bytes(credential: &Credential) -> Result<Vec<u8>, L0Error> {
    match credential {
        Credential::Passphrase(text) => Ok(text.as_bytes().to_vec()),
        Credential::RecoveryKey(text) => recovery_digits(text).map(String::into_bytes),
    }
}

/// The check character of one group of four hex digits: the digits weighted
/// 1 to 4, modulo 17, so any one mistyped digit or swapped pair is caught.
fn group_check(digits: &[u8]) -> u8 {
    let sum: usize = digits
        .iter()
        .enumerate()
        .map(|(i, d)| (i + 1) * usize::from(char::from(*d).to_digit(16).map_or(17, |v| v as u8)))
        .sum();
    CHECK_SYMBOLS[sum % 17]
}

const CHECK_SYMBOLS: &[u8; 17] = b"0123456789abcdefg";

/// The 64 hex digits of a recovery key as typed. A group of five carries a
/// check character, and a mismatch names the group (counted from 1); a group
/// of four is the earlier form and is read as it is.
fn recovery_digits(text: &str) -> Result<String, L0Error> {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    let groups: Vec<&str> = if clean.contains('-') {
        clean.split('-').collect()
    } else if clean.len() == 80 && clean.is_ascii() {
        (0..16).map(|n| &clean[n * 5..n * 5 + 5]).collect()
    } else {
        vec![clean.as_str()]
    };
    let mut digits = String::with_capacity(64);
    for (n, group) in groups.iter().enumerate() {
        if group.len() == 5 && group.is_ascii() {
            let (four, check) = group.as_bytes().split_at(4);
            if check[0] != group_check(four) {
                return Err(L0Error::RecoveryKeyMistyped(n + 1));
            }
            digits.push_str(&group[..4]);
        } else {
            digits.push_str(group);
        }
    }
    Ok(digits)
}

/// Argon2id over the credential: a 256-bit key.
fn derive(credential: &Credential, kdf: &KdfParams) -> Result<[u8; 32], L0Error> {
    kdf.check()?;
    let params = argon2::Params::new(kdf.memory_kib, kdf.iterations, kdf.parallelism, Some(32))
        .map_err(|_| L0Error::KdfParamsInvalid)?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0_u8; 32];
    argon
        .hash_password_into(&credential_bytes(credential)?, &kdf.salt, &mut out)
        .map_err(|_| L0Error::KdfParamsInvalid)?;
    Ok(out)
}

/// 32 random bytes as 64 lowercase hex characters in groups of four, each
/// followed by its check character, joined by `-` (D-153).
fn new_recovery_key() -> Result<String, L0Error> {
    let bytes: [u8; 32] = random()?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(hex
        .as_bytes()
        .chunks(4)
        .map(|c| format!("{}{}", String::from_utf8_lossy(c), char::from(group_check(c))))
        .collect::<Vec<_>>()
        .join("-"))
}

/// `l0.crypto.create_key_set`: a random data key, one user slot from the
/// credential with the given parameters and one recovery slot. The recovery
/// key is returned once and stored nowhere.
pub fn create_key_set(credential: &Credential, kdf: &KdfParams) -> Result<KeySet, L0Error> {
    kdf.check()?;
    let data_key = DataKey(random()?);
    let mut user_slot = wrap_key(&data_key, credential, kdf)?;
    user_slot.id = KeySlotId(1);
    let recovery_key = new_recovery_key()?;
    let recovery_kdf = KdfParams {
        salt: random()?,
        ..kdf.clone()
    };
    let mut recovery_slot = wrap_key(
        &data_key,
        &Credential::RecoveryKey(recovery_key.clone()),
        &recovery_kdf,
    )?;
    recovery_slot.id = KeySlotId(2);
    Ok(KeySet {
        data_key,
        user_slot,
        recovery_slot,
        recovery_key,
    })
}

/// `l0.crypto.wrap_key`: AES-256-GCM under the Argon2id key of the
/// credential, with a random 96-bit nonce. A passphrase makes a `user` slot,
/// a recovery key a `recovery` slot. The id is assigned by the slot set.
pub fn wrap_key(
    key: &DataKey,
    credential: &Credential,
    kdf: &KdfParams,
) -> Result<KeySlot, L0Error> {
    use aes_gcm::aead::{Aead, KeyInit};
    let wrapping = derive(credential, kdf)?;
    let nonce_bytes: [u8; 12] = random()?;
    let cipher =
        aes_gcm::Aes256Gcm::new_from_slice(&wrapping).map_err(|_| L0Error::KdfParamsInvalid)?;
    let nonce =
        aes_gcm::Nonce::try_from(&nonce_bytes[..]).map_err(|_| L0Error::KdfParamsInvalid)?;
    let wrapped_key = cipher
        .encrypt(&nonce, key.0.as_slice())
        .map_err(|_| L0Error::KdfParamsInvalid)?;
    let kind = match credential {
        Credential::Passphrase(_) => KeySlotKind::User,
        Credential::RecoveryKey(_) => KeySlotKind::Recovery,
    };
    Ok(KeySlot {
        id: KeySlotId(0),
        kind,
        nonce: nonce_bytes,
        wrapped_key,
        kdf: kdf.clone(),
    })
}

/// `l0.crypto.unwrap_key`: tries every slot of the credential's kind. No slot
/// opens: `WrongKey`, and no key material is returned.
pub fn unwrap_key(slots: &KeySlotSet, credential: &Credential) -> Result<UnlockedKey, L0Error> {
    use aes_gcm::aead::{Aead, KeyInit};
    // A mistyped recovery key is named before any slot is tried.
    credential_bytes(credential)?;
    let wanted = match credential {
        Credential::Passphrase(_) => KeySlotKind::User,
        Credential::RecoveryKey(_) => KeySlotKind::Recovery,
    };
    for slot in slots.slots.iter().filter(|slot| slot.kind == wanted) {
        let Ok(wrapping) = derive(credential, &slot.kdf) else {
            continue;
        };
        let Ok(cipher) = aes_gcm::Aes256Gcm::new_from_slice(&wrapping) else {
            continue;
        };
        let Ok(nonce) = aes_gcm::Nonce::try_from(&slot.nonce[..]) else {
            continue;
        };
        if let Ok(plain) = cipher.decrypt(&nonce, slot.wrapped_key.as_slice())
            && let Ok(bytes) = <[u8; 32]>::try_from(plain.as_slice())
        {
            return Ok(UnlockedKey {
                data_key: DataKey(bytes),
                slot_id: slot.id,
            });
        }
    }
    Err(L0Error::WrongKey)
}

/// One key that may sign a pack: an id and an Ed25519 public key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustedKey {
    pub key_id: &'static str,
    pub public_key: [u8; 32],
}

/// The id of the test pack signing key.
#[cfg(any(test, feature = "test-keys", feature = "test-fixtures"))]
pub const TEST_KEY_ID: &str = "aurion-test-1";

/// The public key of the test pack signing key: RFC 8032 section 7.1,
/// TEST 1. Its secret key is published in that RFC, so a build that trusts
/// this key trusts any forged pack; only the `test-keys` feature compiles
/// it in, and `xtask` fails a release build that enables the feature.
#[cfg(any(test, feature = "test-keys", feature = "test-fixtures"))]
pub const TEST_PUBLIC_KEY: [u8; 32] = [
    0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07, 0x3a,
    0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07, 0x51, 0x1a,
];

/// The compiled-in set of pack-signing public keys (D-75). It is changed only
/// by a new app release: no key is loaded at run time or carried in a pack.
/// The publisher's release key is not yet part of the set (it arrives with
/// the first release); under `test-keys` the test key is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedKeySet {
    keys: Vec<TrustedKey>,
}

impl TrustedKeySet {
    /// The set compiled into this build.
    pub fn compiled() -> TrustedKeySet {
        #[allow(unused_mut)]
        let mut keys: Vec<TrustedKey> = Vec::new();
        #[cfg(feature = "test-keys")]
        keys.push(TrustedKey {
            key_id: TEST_KEY_ID,
            public_key: TEST_PUBLIC_KEY,
        });
        TrustedKeySet { keys }
    }

    /// A set of the given keys, for tests only: the crate's own tests and
    /// builds with `test-fixtures`, which a release build never enables. It is
    /// the one way to build a set other than `compiled`.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn of(keys: Vec<TrustedKey>) -> TrustedKeySet {
        TrustedKeySet { keys }
    }

    /// The key ids of the set.
    pub fn key_ids(&self) -> Vec<&'static str> {
        self.keys.iter().map(|key| key.key_id).collect()
    }

    /// Whether `signature` is a valid Ed25519 signature of `message` by the
    /// key `key_id` of this set. An id outside the set, a signature of the
    /// wrong length and a signature that does not verify are all `false`.
    pub fn verify(&self, key_id: &str, message: &[u8], signature: &[u8]) -> bool {
        let Some(trusted) = self.keys.iter().find(|key| key.key_id == key_id) else {
            return false;
        };
        let Ok(signature) = <[u8; 64]>::try_from(signature) else {
            return false;
        };
        let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(&trusted.public_key) else {
            return false;
        };
        key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(&signature))
            .is_ok()
    }
}

/// Length in characters of a blob name: the hex of a SHA-256 sized tag.
pub const BLOB_NAME_LEN: usize = 64;

fn blob_expand(key: &DataKey, info: &[u8]) -> Result<[u8; 32], L0Error> {
    let hkdf = hkdf::Hkdf::<sha2::Sha256>::new(None, &key.0);
    let mut out = [0_u8; 32];
    hkdf.expand(info, &mut out)
        .map_err(|_| L0Error::StorageFailed("blob key derivation failed".to_owned()))?;
    Ok(out)
}

/// True when `name` is a blob name: 64 lower-case hex characters, so it can
/// never walk out of `blobs/`.
#[must_use]
pub fn is_blob_name(name: &str) -> bool {
    name.len() == BLOB_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `l0.crypto` blob name: HMAC-SHA256 of the plaintext under a name key
/// derived from the data key by HKDF-SHA256 (D-23). The same bytes give the
/// same name; the name tells nothing without the data key.
pub fn blob_name(key: &DataKey, plaintext: &[u8]) -> Result<String, L0Error> {
    use hmac::{Hmac, KeyInit, Mac};
    let name_key = blob_expand(key, b"aurion/blob-name")?;
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&name_key)
        .map_err(|_| L0Error::StorageFailed("blob name key refused".to_owned()))?;
    mac.update(plaintext);
    let tag = mac.finalize().into_bytes();
    Ok(tag.iter().map(|b| format!("{b:02x}")).collect())
}

/// The tag of a backup's hash listing: HMAC-SHA256 under a key derived from the data key, so
/// only a holder of the vault's key can write a listing that a restore accepts (format 2).
pub fn manifest_tag(key: &DataKey, listing: &[u8]) -> Result<String, L0Error> {
    use hmac::{Hmac, KeyInit, Mac};
    let tag_key = blob_expand(key, b"aurion/backup-manifest")?;
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&tag_key)
        .map_err(|_| L0Error::StorageFailed("manifest key refused".to_owned()))?;
    mac.update(listing);
    Ok(mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect())
}

fn blob_cipher(key: &DataKey, name: &str) -> Result<aes_gcm::Aes256Gcm, L0Error> {
    use aes_gcm::aead::KeyInit;
    let mut info = b"aurion/blob-key/".to_vec();
    info.extend_from_slice(name.as_bytes());
    let blob_key = blob_expand(key, &info)?;
    aes_gcm::Aes256Gcm::new_from_slice(&blob_key)
        .map_err(|_| L0Error::StorageFailed("blob key refused".to_owned()))
}

/// AES-256-GCM under the per-blob key (HKDF of the data key and the blob
/// name), with a random 96-bit nonce: the file is the nonce, then the
/// ciphertext and its tag. One key encrypts one blob once.
pub fn seal_blob(key: &DataKey, name: &str, plaintext: &[u8]) -> Result<Vec<u8>, L0Error> {
    use aes_gcm::aead::Aead;
    let cipher = blob_cipher(key, name)?;
    let nonce_bytes: [u8; 12] = random()?;
    let nonce = aes_gcm::Nonce::try_from(&nonce_bytes[..])
        .map_err(|_| L0Error::StorageFailed("blob nonce refused".to_owned()))?;
    let sealed = cipher
        .encrypt(&nonce, plaintext)
        .map_err(|_| L0Error::StorageFailed("blob encryption failed".to_owned()))?;
    let mut file = nonce_bytes.to_vec();
    file.extend_from_slice(&sealed);
    Ok(file)
}

/// The plaintext of a blob file, or `None` when the file does not decrypt
/// under the key of this name (damaged, truncated, or another blob's file).
#[must_use]
pub fn open_sealed_blob(key: &DataKey, name: &str, file: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::Aead;
    if file.len() < 12 + 16 {
        return None;
    }
    let cipher = blob_cipher(key, name).ok()?;
    let nonce = aes_gcm::Nonce::try_from(&file[..12]).ok()?;
    cipher.decrypt(&nonce, &file[12..]).ok()
}


/// The key of `cache/cache.db`: a sub-key of the data key, so the cache is encrypted like the
/// ledger and a cache file cannot be opened without the vault (S40).
pub(crate) fn cache_key(key: &DataKey) -> Result<DataKey, L0Error> {
    blob_expand(key, b"aurion cache.db v1").map(DataKey)
}
#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032 section 7.1, TEST 1: the signature of the empty message.
    const TEST_SIGNATURE_OF_EMPTY: [u8; 64] = [
        0xe5, 0x56, 0x43, 0x00, 0xc3, 0x60, 0xac, 0x72, 0x90, 0x86, 0xe2, 0xcc, 0x80, 0x6e, 0x82,
        0x8a, 0x84, 0x87, 0x7f, 0x1e, 0xb8, 0xe5, 0xd9, 0x74, 0xd8, 0x73, 0xe0, 0x65, 0x22, 0x49,
        0x01, 0x55, 0x5f, 0xb8, 0x82, 0x15, 0x90, 0xa3, 0x3b, 0xac, 0xc6, 0x1e, 0x39, 0x70, 0x1c,
        0xf9, 0xb4, 0x6b, 0xd2, 0x5b, 0xf5, 0xf0, 0x59, 0x5b, 0xbe, 0x24, 0x65, 0x51, 0x41, 0x43,
        0x8e, 0x7a, 0x10, 0x0b,
    ];

    fn test_set() -> TrustedKeySet {
        TrustedKeySet::of(vec![TrustedKey {
            key_id: "k1",
            public_key: TEST_PUBLIC_KEY,
        }])
    }

    #[test]
    fn the_rfc_8032_test_1_signature_verifies_under_its_key() {
        assert!(test_set().verify("k1", b"", &TEST_SIGNATURE_OF_EMPTY));
    }

    #[test]
    fn a_wrong_message_key_id_or_signature_does_not_verify() {
        let set = test_set();
        assert!(!set.verify("k1", b"x", &TEST_SIGNATURE_OF_EMPTY));
        assert!(!set.verify("other", b"", &TEST_SIGNATURE_OF_EMPTY));
        let mut flipped = TEST_SIGNATURE_OF_EMPTY;
        flipped[10] ^= 1;
        assert!(!set.verify("k1", b"", &flipped));
        assert!(!set.verify("k1", b"", &TEST_SIGNATURE_OF_EMPTY[..63]));
    }

    #[test]
    fn the_compiled_set_holds_the_test_key_only_under_the_test_keys_feature() {
        let ids = TrustedKeySet::compiled().key_ids();
        if cfg!(feature = "test-keys") {
            assert_eq!(ids, vec!["aurion-test-1"]);
        } else {
            assert!(ids.is_empty(), "{ids:?}");
        }
    }

    fn floor() -> KdfParams {
        KdfParams::floor([7; 16])
    }

    fn pass(text: &str) -> Credential {
        Credential::Passphrase(text.to_owned())
    }

    fn set_of(keys: &KeySet) -> KeySlotSet {
        KeySlotSet {
            slots: vec![keys.user_slot.clone(), keys.recovery_slot.clone()],
        }
    }

    #[test]
    fn the_passphrase_opens_the_user_slot_and_returns_the_data_key() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        let unlocked = unwrap_key(&set_of(&keys), &pass("correct-pass-1")).unwrap();
        assert_eq!(unlocked.data_key, keys.data_key);
        assert_eq!(unlocked.slot_id, keys.user_slot.id);
        assert_eq!(keys.user_slot.kind, KeySlotKind::User);
    }

    #[test]
    fn a_wrong_passphrase_is_wrong_key() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        assert_eq!(
            unwrap_key(&set_of(&keys), &pass("wrong-pass-1")).unwrap_err(),
            L0Error::WrongKey
        );
    }

    #[test]
    fn the_recovery_key_is_sixty_four_hex_characters_in_checked_groups() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        let groups: Vec<&str> = keys.recovery_key.split('-').collect();
        assert_eq!(groups.len(), 16);
        assert!(groups.iter().all(|g| g.len() == 5
            && g[..4].chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))));
        assert_eq!(keys.recovery_key.len(), 80 + 15);
        let set = set_of(&keys);
        // The earlier form, four digits a group and no check characters, still opens.
        let old_form: Vec<&str> = groups.iter().map(|g| &g[..4]).collect();
        assert!(unwrap_key(&set, &Credential::RecoveryKey(old_form.join("-"))).is_ok());
        assert!(unwrap_key(&set, &Credential::RecoveryKey(keys.recovery_key.replace('-', "").to_uppercase())).is_ok());
        // One digit changed in the third group is named, and no slot is tried.
        let mut typed: Vec<String> = groups.iter().map(|g| (*g).to_owned()).collect();
        let first = typed[2].remove(0);
        typed[2].insert(0, if first == '0' { '1' } else { '0' });
        assert_eq!(
            unwrap_key(&set, &Credential::RecoveryKey(typed.join("-"))).unwrap_err(),
            L0Error::RecoveryKeyMistyped(3)
        );
    }

    #[test]
    fn the_recovery_key_opens_the_recovery_slot_and_not_the_user_slot() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        let unlocked = unwrap_key(
            &set_of(&keys),
            &Credential::RecoveryKey(keys.recovery_key.clone()),
        )
        .unwrap();
        assert_eq!(unlocked.data_key, keys.data_key);
        assert_eq!(unlocked.slot_id, keys.recovery_slot.id);
        assert_eq!(keys.recovery_slot.kind, KeySlotKind::Recovery);
        // The recovery key typed as a passphrase finds no user slot that it opens.
        assert_eq!(
            unwrap_key(&set_of(&keys), &pass(&keys.recovery_key)).unwrap_err(),
            L0Error::WrongKey
        );
    }

    #[test]
    fn a_recovery_key_typed_without_dashes_or_in_capitals_still_opens() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        let typed = keys.recovery_key.replace('-', "").to_uppercase();
        assert!(unwrap_key(&set_of(&keys), &Credential::RecoveryKey(typed)).is_ok());
    }

    #[test]
    fn parameters_below_the_floor_are_refused_and_make_no_slot() {
        let weak = KdfParams {
            memory_kib: 1024,
            ..floor()
        };
        assert_eq!(
            create_key_set(&pass("correct-pass-1"), &weak).unwrap_err(),
            L0Error::KdfParamsInvalid
        );
        let few = KdfParams {
            iterations: 1,
            ..floor()
        };
        assert_eq!(
            wrap_key(&DataKey([1; 32]), &pass("x"), &few).unwrap_err(),
            L0Error::KdfParamsInvalid
        );
    }

    #[test]
    fn two_slots_of_one_key_set_use_different_salts_and_nonces() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        assert_ne!(keys.user_slot.kdf.salt, keys.recovery_slot.kdf.salt);
        assert_ne!(keys.user_slot.nonce, keys.recovery_slot.nonce);
        assert_ne!(keys.user_slot.wrapped_key, keys.recovery_slot.wrapped_key);
    }

    #[test]
    fn a_credential_and_a_data_key_never_print() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        assert!(!format!("{keys:?}").contains("correct-pass-1"));
        assert!(!format!("{keys:?}").contains(&keys.recovery_key));
        assert_eq!(format!("{:?}", pass("secret")), "Credential(..)");
    }
}
