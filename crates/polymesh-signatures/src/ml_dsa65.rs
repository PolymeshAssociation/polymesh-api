//! ML-DSA-65 (FIPS 204) post-quantum signatures.
//!
//! - The account id is [`crate::pq_account_id`]`(PqScheme::MlDsa65, public_key)`.
//! - A signature may carry the signer's public key ([`SignatureWithKey::public`] is `Some`), or
//!   leave it out when the verifier can look it up (e.g. from an on-chain key registry).
//! - Signing is deterministic (FIPS 204 "deterministic variant"); verification accepts both
//!   deterministic and hedged signatures.
//! - Key derivation is hard-only (hash-based, like ed25519).

use alloc::{boxed::Box, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, MlDsa65, VerifyingKey};
use sp_core::crypto::{
  AccountId32, ByteArray, CryptoType, CryptoTypeId, Derive, DeriveError, DeriveJunction,
  Pair as TraitPair, SecretStringError,
};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{MultiPublicKey, PqScheme, PqVerifier, PublicKeyLookup};

/// An identifier used to match public keys against ML-DSA-65 keys.
pub const CRYPTO_ID: CryptoTypeId = CryptoTypeId(*b"md65");

/// The byte length of an encoded public key (FIPS 204, ML-DSA-65).
pub const PUBLIC_KEY_SERIALIZED_SIZE: usize = 1952;

/// The byte length of an encoded signature (FIPS 204, ML-DSA-65).
pub const SIGNATURE_SERIALIZED_SIZE: usize = 3309;

/// Length of `rho` at the start of an encoded public key; the rest is `t1`.
const RHO_SIZE: usize = 32;

/// FIPS 204 context string used for every signature.
pub const CONTEXT: &[u8] = b"";

/// The 32-byte seed `ξ` of FIPS 204 `ML-DSA.KeyGen_internal`.
type Seed = [u8; 32];

/// Fixed-size byte newtype.  The SCALE encoding is the raw bytes, with no length prefix (the
/// same as `sp_core`'s `PublicBytes` / `SignatureBytes`).
macro_rules! crypto_bytes {
  ($(#[$attr:meta])* $name:ident, $len:expr) => {
    $(#[$attr])*
    #[derive(
      Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Encode, Decode, DecodeWithMemTracking,
      MaxEncodedLen,
    )]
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

impl Public {
  /// The account id for this key.
  pub fn account_id(&self) -> AccountId32 {
    account_id(self)
  }

  /// A key whose `t1` part is all zeros.  Such a key needs no secret to produce
  /// signatures that verify, so it is never accepted.
  pub fn is_degenerate(&self) -> bool {
    self.0[RHO_SIZE..].iter().all(|b| *b == 0)
  }
}

/// An ML-DSA-65 signature, with or without the signer's public key.
///
/// Without the key it is 1,952 bytes smaller; the verifier must then get the key some other way
/// (see [`PublicKeyLookup`]).
#[derive(Clone, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SignatureWithKey {
  /// The signer's public key, if included.
  pub public: Option<Public>,
  /// The signature.
  pub signature: Signature,
}

impl SignatureWithKey {
  /// Verify the signature over `message` by `signer`, with the default verifier.
  ///
  /// `keys` is only asked for the public key when the signature doesn't include one.
  pub fn verify<L: PublicKeyLookup>(&self, message: &[u8], signer: &AccountId32, keys: L) -> bool {
    self.verify_with(message, signer, keys, &crate::DefaultPqVerifier)
  }

  /// Like [`Self::verify`], with a chosen verifier.
  ///
  /// Checks, in order: the key (inline, else from `keys`) is an ML-DSA-65 key, it isn't
  /// degenerate, it hashes to `signer`, and the signature verifies.
  pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
    &self,
    message: &[u8],
    signer: &AccountId32,
    keys: L,
    verifier: &V,
  ) -> bool {
    let looked_up: Box<Public>;
    let public = match &self.public {
      Some(public) => public,
      None => match keys.lookup(signer) {
        Some(MultiPublicKey::MlDsa65(public)) => {
          looked_up = public;
          &*looked_up
        }
        _ => return false,
      },
    };
    !public.is_degenerate()
      && &account_id(public) == signer
      && verifier.verify_ml_dsa65(public, message, &self.signature)
  }
}

/// The 32-byte account id for an ML-DSA-65 public key.
pub fn account_id(public: &Public) -> AccountId32 {
  crate::pq_account_id(PqScheme::MlDsa65, public.as_ref())
}

/// Verify an ML-DSA-65 signature (pure Rust).  Never panics: malformed or degenerate keys and
/// malformed signatures return `false`.
pub fn verify(sig: &Signature, message: &[u8], public: &Public) -> bool {
  if public.is_degenerate() {
    return false;
  }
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

  #[cfg(feature = "full_crypto")]
  fn sign(&self, message: &[u8]) -> Signature {
    self.sign_raw(message)
  }

  fn verify<M: AsRef<[u8]>>(sig: &Signature, message: M, public: &Public) -> bool {
    verify(sig, message.as_ref(), public)
  }

  fn to_raw_vec(&self) -> Vec<u8> {
    self.seed.to_vec()
  }
}

impl Pair {
  /// Sign `message` (deterministic FIPS 204 signing).
  pub fn sign_raw(&self, message: &[u8]) -> Signature {
    let sig = self
      .secret
      .sign_deterministic(message, CONTEXT)
      .expect("context is shorter than 255 bytes; rejection sampling failure is negligible");
    let encoded = sig.encode();
    let mut raw = [0u8; SIGNATURE_SERIALIZED_SIZE];
    raw.copy_from_slice(encoded.as_slice());
    Signature::from_raw(raw)
  }

  /// Get the seed for this key.
  pub fn seed(&self) -> Seed {
    self.seed
  }

  /// The account id for this key pair.
  pub fn account_id(&self) -> AccountId32 {
    account_id(&self.public)
  }

  /// Sign, including the public key in the signature.
  pub fn sign_with_key(&self, message: &[u8]) -> SignatureWithKey {
    SignatureWithKey {
      public: Some(self.public),
      signature: self.sign_raw(message),
    }
  }

  /// Sign without the public key: the verifier must already know it.
  pub fn sign_without_key(&self, message: &[u8]) -> SignatureWithKey {
    SignatureWithKey {
      public: None,
      signature: self.sign_raw(message),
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
    let who = pair.account_id();
    let s = pair.sign_with_key(b"polymesh pq poc");
    assert!(s.verify(b"polymesh pq poc", &who, ()));
    assert!(!s.verify(b"other message", &who, ()));
    assert!(!s.verify(b"polymesh pq poc", &AccountId32::new([1; 32]), ()));
    // 1 byte for `Some`.
    assert_eq!(
      s.encode().len(),
      1 + PUBLIC_KEY_SERIALIZED_SIZE + SIGNATURE_SERIALIZED_SIZE
    );
  }

  #[test]
  fn hard_derivation_only() {
    let root = Pair::from_string(DEV_PHRASE, None).unwrap();
    let alice = Pair::from_string("//Alice", None).unwrap();
    assert_ne!(root.public(), alice.public());
    assert!(Pair::from_string("//Alice/soft", None).is_err());
  }

  #[test]
  fn degenerate_key_is_rejected() {
    // rho random-looking, t1 = 0.
    let mut raw = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
    raw[..RHO_SIZE].copy_from_slice(&[0xAB; RHO_SIZE]);
    let public = Public::from_raw(raw);
    assert!(public.is_degenerate());
    let s = SignatureWithKey {
      public: Some(public),
      signature: Signature::from_raw([0u8; SIGNATURE_SERIALIZED_SIZE]),
    };
    assert!(!s.verify(b"m", &public.account_id(), ()));
    assert!(!Pair::from_seed(&[7u8; 32]).public().is_degenerate());
  }
}
