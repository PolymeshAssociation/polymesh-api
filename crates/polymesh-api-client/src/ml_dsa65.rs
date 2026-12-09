//! ML-DSA-65 (FIPS 204) post-quantum signatures.
//!
//! **Proof of concept.** Mirrors `sp_core::ml_dsa65` from the Polymesh `polkadot-sdk` fork
//! (branch `pqc-multisignature-poc`): the types encode identically, and the same SURI
//! (e.g. `//Alice`) derives the same key pair and account id.
//!
//! - The account id is `blake2_256(ACCOUNT_ID_PREFIX ++ public_key)`.
//! - The public key travels with every signature (ML-DSA has no key recovery).
//! - Signing is deterministic (FIPS 204 "deterministic variant"); verification accepts both
//!   deterministic and hedged signatures.
//! - Key derivation is hard-only (hash-based, like ed25519).

use codec::{Decode, Encode};
use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, MlDsa65, VerifyingKey};
use sp_core::crypto::{
  ByteArray, CryptoType, CryptoTypeId, Derive, DeriveError, DeriveJunction, Pair as TraitPair,
  SecretStringError,
};
use sp_std::prelude::*;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::AccountId;

/// An identifier used to match public keys against ML-DSA-65 keys.
pub const CRYPTO_ID: CryptoTypeId = CryptoTypeId(*b"md65");

/// The byte length of an encoded public key (FIPS 204, ML-DSA-65).
pub const PUBLIC_KEY_SERIALIZED_SIZE: usize = 1952;

/// The byte length of an encoded signature (FIPS 204, ML-DSA-65).
pub const SIGNATURE_SERIALIZED_SIZE: usize = 3309;

/// FIPS 204 context string used for every signature.
pub const CONTEXT: &[u8] = b"";

/// Domain-separation prefix for ML-DSA-65 account ids.
pub const ACCOUNT_ID_PREFIX: &[u8] = b"polymesh:pq:ml-dsa-65:v1";

/// The 32-byte seed `ξ` of FIPS 204 `ML-DSA.KeyGen_internal`.
type Seed = [u8; 32];

/// Fixed-size byte newtype.  Local copies of `sp_core`'s `PublicBytes` / `SignatureBytes`
/// (the orphan rule stops us implementing `CryptoType` for those); the SCALE encoding is the
/// same: the raw bytes, with no length prefix.
macro_rules! crypto_bytes {
  ($(#[$attr:meta])* $name:ident, $len:expr) => {
    $(#[$attr])*
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Encode, Decode)]
    #[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
    pub struct $name(pub [u8; $len]);

    impl $name {
      /// Build from raw bytes.
      pub fn from_raw(raw: [u8; $len]) -> Self {
        Self(raw)
      }
    }

    impl core::fmt::Debug for $name {
      fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        // Only show a prefix: these values are kilobytes long.
        write!(f, "{}(0x{}..)", stringify!($name), hex::encode(&self.0[..8]))
      }
    }

    impl AsRef<[u8]> for $name {
      fn as_ref(&self) -> &[u8] {
        &self.0[..]
      }
    }

    impl AsMut<[u8]> for $name {
      fn as_mut(&mut self) -> &mut [u8] {
        &mut self.0[..]
      }
    }

    impl<'a> TryFrom<&'a [u8]> for $name {
      type Error = ();

      fn try_from(data: &'a [u8]) -> Result<Self, ()> {
        Ok(Self(data.try_into().map_err(|_| ())?))
      }
    }

    impl ByteArray for $name {
      const LEN: usize = $len;
    }

    impl CryptoType for $name {
      type Pair = Pair;
    }

    #[cfg(feature = "serde")]
    impl Serialize for $name {
      fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        impl_serde::serialize::serialize(&self.0[..], s)
      }
    }

    #[cfg(feature = "serde")]
    impl<'de> Deserialize<'de> for $name {
      fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut raw = [0u8; $len];
        impl_serde::serialize::deserialize_check_len(
          d,
          impl_serde::serialize::ExpectedLen::Exact(&mut raw[..]),
        )?;
        Ok(Self(raw))
      }
    }
  };
}

crypto_bytes!(
  /// An ML-DSA-65 public key.
  Public,
  PUBLIC_KEY_SERIALIZED_SIZE
);

crypto_bytes!(
  /// An ML-DSA-65 signature.
  Signature,
  SIGNATURE_SERIALIZED_SIZE
);

impl Derive for Public {}
impl sp_core::crypto::Public for Public {}
impl sp_core::crypto::Signature for Signature {}

/// An ML-DSA-65 signature together with the public key that produced it.
#[derive(Clone, PartialEq, Eq, Encode, Decode, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SignatureWithPublic {
  /// The signer's public key.
  pub public: Public,
  /// The signature.
  pub signature: Signature,
}

impl SignatureWithPublic {
  /// The account id of the signer.
  pub fn account(&self) -> AccountId {
    account_id(&self.public)
  }

  /// Verify the signature over `message`.
  pub fn verify(&self, message: &[u8]) -> bool {
    verify(&self.signature, message, &self.public)
  }
}

/// The 32-byte account id for an ML-DSA-65 public key.
pub fn account_id(public: &Public) -> AccountId {
  let mut data = Vec::with_capacity(ACCOUNT_ID_PREFIX.len() + PUBLIC_KEY_SERIALIZED_SIZE);
  data.extend_from_slice(ACCOUNT_ID_PREFIX);
  data.extend_from_slice(public.as_ref());
  AccountId(sp_core::hashing::blake2_256(&data))
}

/// Verify an ML-DSA-65 signature. Never panics: malformed keys or signatures return `false`.
pub fn verify(sig: &Signature, message: &[u8], public: &Public) -> bool {
  let Ok(encoded_pk) = EncodedVerifyingKey::<MlDsa65>::try_from(AsRef::<[u8]>::as_ref(public))
  else {
    return false;
  };
  let vk = VerifyingKey::<MlDsa65>::decode(&encoded_pk);
  let Ok(sig) = ml_dsa::Signature::<MlDsa65>::try_from(AsRef::<[u8]>::as_ref(sig)) else {
    return false;
  };
  vk.verify_with_context(message, CONTEXT, &sig)
}

/// An ML-DSA-65 key pair.
#[derive(Clone)]
pub struct Pair {
  seed: Seed,
  public: Public,
  secret: ExpandedSigningKey<MlDsa65>,
}

/// Derive a single hard junction (hash-only, as for ed25519).
fn derive_hard_junction(secret_seed: &Seed, cc: &[u8; 32]) -> Seed {
  ("MlDsa65HDKD", secret_seed, cc).using_encoded(sp_core::hashing::blake2_256)
}

impl TraitPair for Pair {
  type Public = Public;
  type Seed = Seed;
  type Signature = Signature;
  type ProofOfPossession = Signature;

  fn from_seed_slice(seed_slice: &[u8]) -> Result<Pair, SecretStringError> {
    let seed: Seed = seed_slice
      .try_into()
      .map_err(|_| SecretStringError::InvalidSeedLength)?;
    let secret = ExpandedSigningKey::<MlDsa65>::from_seed(&seed.into());
    let encoded = secret.verifying_key().encode();
    let mut public = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
    public.copy_from_slice(encoded.as_slice());
    Ok(Pair {
      seed,
      public: Public::from_raw(public),
      secret,
    })
  }

  fn derive<Iter: Iterator<Item = DeriveJunction>>(
    &self,
    path: Iter,
    _seed: Option<Seed>,
  ) -> Result<(Pair, Option<Seed>), DeriveError> {
    let mut acc = self.seed;
    for j in path {
      match j {
        DeriveJunction::Soft(_cc) => return Err(DeriveError::SoftKeyInPath),
        DeriveJunction::Hard(cc) => acc = derive_hard_junction(&acc, &cc),
      }
    }
    Ok((Self::from_seed(&acc), Some(acc)))
  }

  fn public(&self) -> Public {
    self.public
  }

  fn sign(&self, message: &[u8]) -> Signature {
    let sig = self
      .secret
      .sign_deterministic(message, CONTEXT)
      .expect("context is shorter than 255 bytes; rejection sampling failure is negligible");
    let encoded = sig.encode();
    let mut raw = [0u8; SIGNATURE_SERIALIZED_SIZE];
    raw.copy_from_slice(encoded.as_slice());
    Signature::from_raw(raw)
  }

  fn verify<M: AsRef<[u8]>>(sig: &Signature, message: M, public: &Public) -> bool {
    verify(sig, message.as_ref(), public)
  }

  fn to_raw_vec(&self) -> Vec<u8> {
    self.seed.to_vec()
  }
}

impl Pair {
  /// Get the seed for this key.
  pub fn seed(&self) -> Seed {
    self.seed
  }

  /// Sign and bundle the public key, ready for `MultiSignature`.
  pub fn sign_with_public(&self, message: &[u8]) -> SignatureWithPublic {
    SignatureWithPublic {
      public: self.public,
      signature: TraitPair::sign(self, message),
    }
  }
}

impl CryptoType for Pair {
  type Pair = Pair;
}

impl sp_core::proof_of_possession::NonAggregatable for Pair {}

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;
  use sp_core::crypto::DEV_PHRASE;

  #[test]
  fn sign_verify_roundtrip() {
    let pair = Pair::from_seed(&[7u8; 32]);
    let s = pair.sign_with_public(b"polymesh pq poc");
    assert!(s.verify(b"polymesh pq poc"));
    assert!(!s.verify(b"other message"));
    assert_eq!(
      s.encode().len(),
      PUBLIC_KEY_SERIALIZED_SIZE + SIGNATURE_SERIALIZED_SIZE
    );
  }

  #[test]
  fn hard_derivation_only() {
    let root = Pair::from_string(DEV_PHRASE, None).unwrap();
    let alice = Pair::from_string("//Alice", None).unwrap();
    assert_ne!(root.public(), alice.public());
    assert!(Pair::from_string("//Alice/soft", None).is_err());
  }

  /// Known-answer checks: must match `sp_core::ml_dsa65` / `sp_runtime::MultiSignature` in the
  /// Polymesh polkadot-sdk fork (branch `pqc-multisignature-poc`).
  #[test]
  fn matches_fork_known_answers() {
    let alice = Pair::from_string("//Alice", None).unwrap();
    assert_eq!(
      hex::encode(account_id(&alice.public()).0),
      "74c8c5e941fef6646815bcf67d7075b0994975f0fada322b5ef6a4ca606708e6",
      "account id for ML-DSA-65 //Alice"
    );
    let sig: crate::MultiSignature = alice.sign_with_public(b"kat").into();
    assert_eq!(sig.encode()[0], 200);
    assert_eq!(
      hex::encode(sp_core::hashing::blake2_256(&sig.encode())),
      "bcd50d3c9126b5e6486dad7945f0b1d48f17376050991d0c3f55e6b707241e9f",
      "encoded MultiSignature::MlDsa65"
    );
  }
}
