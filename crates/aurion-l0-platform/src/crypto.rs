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
/// without its dashes and in lowercase, so the grouping a person types does
/// not matter.
fn credential_bytes(credential: &Credential) -> Vec<u8> {
    match credential {
        Credential::Passphrase(text) => text.as_bytes().to_vec(),
        Credential::RecoveryKey(text) => text
            .chars()
            .filter(|c| *c != '-' && !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect::<String>()
            .into_bytes(),
    }
}

/// Argon2id over the credential: a 256-bit key.
fn derive(credential: &Credential, kdf: &KdfParams) -> Result<[u8; 32], L0Error> {
    kdf.check()?;
    let params = argon2::Params::new(kdf.memory_kib, kdf.iterations, kdf.parallelism, Some(32))
        .map_err(|_| L0Error::KdfParamsInvalid)?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0_u8; 32];
    argon
        .hash_password_into(&credential_bytes(credential), &kdf.salt, &mut out)
        .map_err(|_| L0Error::KdfParamsInvalid)?;
    Ok(out)
}

/// 32 random bytes as 64 lowercase hex characters in groups of four joined
/// by `-` (D-153).
fn new_recovery_key() -> Result<String, L0Error> {
    let bytes: [u8; 32] = random()?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(hex
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_recovery_key_is_sixty_four_hex_characters_in_groups_of_four() {
        let keys = create_key_set(&pass("correct-pass-1"), &floor()).unwrap();
        let groups: Vec<&str> = keys.recovery_key.split('-').collect();
        assert_eq!(groups.len(), 16);
        assert!(
            groups
                .iter()
                .all(|g| g.len() == 4 && g.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
        );
        assert_eq!(keys.recovery_key.len(), 64 + 15);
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
