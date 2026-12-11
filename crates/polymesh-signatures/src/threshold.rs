//! k-of-n threshold signatures: one account whose transactions need signatures from
//! `threshold` of a fixed set of member keys, each of any supported scheme, carried in one
//! signature.  Covers EC + PQ hybrids (e.g. sr25519 + FN-DSA-512, Polkadot's RFC 165 pairing,
//! or sr25519 + ML-DSA-65) and PQ + PQ hedges.
//!
//! Design: Polymesh `docs/plans/pqc-k-of-n-signatures.md`.
//! - Account id: [`crate::pq_account_id`]`(PqScheme::Threshold, SCALE(ThresholdKey))`, so it
//!   commits to the threshold, the member order and every member key.
//! - Each member signs [`ThresholdKey::leaf_message`]: `LEAF_DOMAIN ++ account_id ++ payload`.
//!   This keeps a member's signature from being replayed as a single-key signature for the
//!   member's own account, or moved into another threshold account that shares the key.
//! - A signature carries exactly `threshold` member signatures, in strictly increasing member
//!   order, so each signer subset has one encoding.

use alloc::{boxed::Box, sync::Arc, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use sp_core::{crypto::AccountId32, ecdsa, ed25519, sr25519, ConstU32};
use sp_runtime::{traits::Verify, BoundedVec};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{
  fn_dsa512, ml_dsa65, ml_dsa87, MultiPublicKey, PqScheme, PqVerifier, PublicKeyLookup, SchemeId,
};

/// The most member keys a threshold key may have.
pub const MAX_MEMBERS: u32 = 4;

/// Domain-separation prefix of the message each member signs.
pub const LEAF_DOMAIN: &[u8] = b"polymesh:threshold-sig";

/// A member key of a threshold key: any single-key scheme (threshold keys don't nest).
///
/// Codec indices match [`MultiPublicKey`].
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum LeafPublicKey {
  /// An Ed25519 public key.
  #[codec(index = 0)]
  Ed25519(ed25519::Public),
  /// An Sr25519 public key.
  #[codec(index = 1)]
  Sr25519(sr25519::Public),
  /// An SECP256k1/ECDSA public key.
  #[codec(index = 2)]
  Ecdsa(ecdsa::Public),
  /// An ML-DSA-65 public key.
  #[codec(index = 200)]
  MlDsa65(Box<ml_dsa65::Public>),
  /// An ML-DSA-87 public key.
  #[codec(index = 201)]
  MlDsa87(Box<ml_dsa87::Public>),
  /// An FN-DSA-512 public key.
  #[codec(index = 202)]
  FnDsa512(Box<fn_dsa512::Public>),
}

/// A member signature (without a key: the keys are in the [`ThresholdKey`]).
///
/// Codec indices match [`LeafPublicKey`].
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum LeafSignature {
  /// An Ed25519 signature.
  #[codec(index = 0)]
  Ed25519(ed25519::Signature),
  /// An Sr25519 signature.
  #[codec(index = 1)]
  Sr25519(sr25519::Signature),
  /// An ECDSA/SECP256k1 signature (over the blake2-256 hash of the message).
  #[codec(index = 2)]
  Ecdsa(ecdsa::Signature),
  /// An ML-DSA-65 signature.
  #[codec(index = 200)]
  MlDsa65(Box<ml_dsa65::Signature>),
  /// An ML-DSA-87 signature.
  #[codec(index = 201)]
  MlDsa87(Box<ml_dsa87::Signature>),
  /// An FN-DSA-512 signature.
  #[codec(index = 202)]
  FnDsa512(Box<fn_dsa512::Signature>),
}

impl LeafPublicKey {
  /// The key's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::Ed25519(_) => SchemeId::Ed25519,
      Self::Sr25519(_) => SchemeId::Sr25519,
      Self::Ecdsa(_) => SchemeId::Ecdsa,
      Self::MlDsa65(_) => SchemeId::MlDsa65,
      Self::MlDsa87(_) => SchemeId::MlDsa87,
      Self::FnDsa512(_) => SchemeId::FnDsa512,
    }
  }

  /// A degenerate post-quantum key (accepted by no verifier).
  pub fn is_degenerate(&self) -> bool {
    match self {
      Self::MlDsa65(k) => k.is_degenerate(),
      Self::MlDsa87(k) => k.is_degenerate(),
      Self::FnDsa512(k) => k.is_degenerate(),
      _ => false,
    }
  }

  /// Verify a member signature over `message` (the leaf message, not the raw payload).
  pub fn verify<V: PqVerifier + ?Sized>(
    &self,
    signature: &LeafSignature,
    message: &[u8],
    verifier: &V,
  ) -> bool {
    match (self, signature) {
      (Self::Ed25519(k), LeafSignature::Ed25519(s)) => s.verify(message, k),
      (Self::Sr25519(k), LeafSignature::Sr25519(s)) => s.verify(message, k),
      (Self::Ecdsa(k), LeafSignature::Ecdsa(s)) => s.verify(message, k),
      (Self::MlDsa65(k), LeafSignature::MlDsa65(s)) => {
        !k.is_degenerate() && verifier.verify(SchemeId::MlDsa65, &k.0, message, &s.0)
      }
      (Self::MlDsa87(k), LeafSignature::MlDsa87(s)) => {
        !k.is_degenerate() && verifier.verify(SchemeId::MlDsa87, &k.0, message, &s.0)
      }
      (Self::FnDsa512(k), LeafSignature::FnDsa512(s)) => {
        !k.is_degenerate() && verifier.verify(SchemeId::FnDsa512, &k.0, message, &s.0)
      }
      _ => false,
    }
  }
}

impl LeafSignature {
  /// The signature's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::Ed25519(_) => SchemeId::Ed25519,
      Self::Sr25519(_) => SchemeId::Sr25519,
      Self::Ecdsa(_) => SchemeId::Ecdsa,
      Self::MlDsa65(_) => SchemeId::MlDsa65,
      Self::MlDsa87(_) => SchemeId::MlDsa87,
      Self::FnDsa512(_) => SchemeId::FnDsa512,
    }
  }
}

impl From<ed25519::Public> for LeafPublicKey {
  fn from(x: ed25519::Public) -> Self {
    Self::Ed25519(x)
  }
}

impl From<sr25519::Public> for LeafPublicKey {
  fn from(x: sr25519::Public) -> Self {
    Self::Sr25519(x)
  }
}

impl From<ecdsa::Public> for LeafPublicKey {
  fn from(x: ecdsa::Public) -> Self {
    Self::Ecdsa(x)
  }
}

impl From<ed25519::Signature> for LeafSignature {
  fn from(x: ed25519::Signature) -> Self {
    Self::Ed25519(x)
  }
}

impl From<sr25519::Signature> for LeafSignature {
  fn from(x: sr25519::Signature) -> Self {
    Self::Sr25519(x)
  }
}

impl From<ecdsa::Signature> for LeafSignature {
  fn from(x: ecdsa::Signature) -> Self {
    Self::Ecdsa(x)
  }
}

/// Why a [`ThresholdKey`] is not well formed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThresholdKeyError {
  /// Fewer than 2 or more than [`MAX_MEMBERS`] members.
  MemberCount,
  /// `threshold` is 0 or above the number of members.
  Threshold,
  /// The same key appears twice.
  DuplicateMember,
  /// A member key is degenerate.
  DegenerateMember,
}

/// The key set of a threshold account.
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ThresholdKey {
  /// How many members must sign.
  pub threshold: u8,
  /// The member keys.  Their order is part of the account id.
  pub members: BoundedVec<LeafPublicKey, ConstU32<MAX_MEMBERS>>,
}

impl ThresholdKey {
  /// A well-formed threshold key.
  pub fn new(threshold: u8, members: Vec<LeafPublicKey>) -> Result<Self, ThresholdKeyError> {
    let members = BoundedVec::try_from(members).map_err(|_| ThresholdKeyError::MemberCount)?;
    let key = Self { threshold, members };
    key.check()?;
    Ok(key)
  }

  /// Check the key is well formed: `2 <= n <= MAX_MEMBERS`, `1 <= threshold <= n`, no
  /// duplicate or degenerate members.
  pub fn check(&self) -> Result<(), ThresholdKeyError> {
    let n = self.members.len();
    if n < 2 || n > MAX_MEMBERS as usize {
      return Err(ThresholdKeyError::MemberCount);
    }
    if self.threshold == 0 || self.threshold as usize > n {
      return Err(ThresholdKeyError::Threshold);
    }
    for (i, member) in self.members.iter().enumerate() {
      if member.is_degenerate() {
        return Err(ThresholdKeyError::DegenerateMember);
      }
      if self.members[..i].contains(member) {
        return Err(ThresholdKeyError::DuplicateMember);
      }
    }
    Ok(())
  }

  /// The account id of this key set.
  pub fn account_id(&self) -> AccountId32 {
    crate::pq_account_id(PqScheme::Threshold, &self.encode())
  }

  /// The message each member signs for `payload` (the transaction's signing payload).
  pub fn leaf_message(&self, payload: &[u8]) -> Vec<u8> {
    leaf_message(&self.account_id(), payload)
  }

  /// Build a signature from member signatures, sorting them by member index.
  pub fn signature(
    &self,
    include_key: bool,
    mut signatures: Vec<(u8, LeafSignature)>,
  ) -> Result<ThresholdSignature, ThresholdKeyError> {
    signatures.sort_by_key(|(i, _)| *i);
    Ok(ThresholdSignature {
      key: include_key.then(|| self.clone()),
      signatures: BoundedVec::try_from(signatures).map_err(|_| ThresholdKeyError::MemberCount)?,
    })
  }
}

/// `LEAF_DOMAIN ++ account_id ++ payload`.
fn leaf_message(account: &AccountId32, payload: &[u8]) -> Vec<u8> {
  let mut msg = Vec::with_capacity(LEAF_DOMAIN.len() + 32 + payload.len());
  msg.extend_from_slice(LEAF_DOMAIN);
  msg.extend_from_slice(account.as_ref());
  msg.extend_from_slice(payload);
  msg
}

/// A threshold signature: `threshold` member signatures, and the key set unless the verifier
/// can look it up (e.g. from an on-chain key registry).
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ThresholdSignature {
  /// The key set, if included.
  pub key: Option<ThresholdKey>,
  /// `(member index, signature)`, exactly `threshold` of them, indices strictly increasing.
  pub signatures: BoundedVec<(u8, LeafSignature), ConstU32<MAX_MEMBERS>>,
}

impl ThresholdSignature {
  /// Verify over `payload` by `signer`, with the default verifier.
  pub fn verify<L: PublicKeyLookup>(&self, payload: &[u8], signer: &AccountId32, keys: L) -> bool {
    self.verify_with(payload, signer, keys, &crate::DefaultPqVerifier)
  }

  /// Like [`Self::verify`], with a chosen post-quantum verifier.
  ///
  /// Checks, in order: the key set (inline, else from `keys`) is well formed and hashes to
  /// `signer`; there are exactly `threshold` signatures with strictly increasing, in-range
  /// member indices; and every member signature verifies over the leaf message.
  pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
    &self,
    payload: &[u8],
    signer: &AccountId32,
    keys: L,
    verifier: &V,
  ) -> bool {
    let looked_up: Box<ThresholdKey>;
    let key = match &self.key {
      Some(key) => key,
      None => match keys.lookup(signer) {
        Some(MultiPublicKey::Threshold(key)) => {
          looked_up = key;
          &*looked_up
        }
        _ => return false,
      },
    };
    if key.check().is_err() || &key.account_id() != signer {
      return false;
    }
    if self.signatures.len() != key.threshold as usize {
      return false;
    }
    let mut last: Option<u8> = None;
    for (index, _) in self.signatures.iter() {
      if last.is_some_and(|l| *index <= l) || *index as usize >= key.members.len() {
        return false;
      }
      last = Some(*index);
    }
    let message = leaf_message(signer, payload);
    self
      .signatures
      .iter()
      .all(|(index, sig)| key.members[*index as usize].verify(sig, &message, verifier))
  }

  /// The schemes of the member signatures (one entry per signature).
  pub fn signature_schemes(&self) -> impl Iterator<Item = SchemeId> + '_ {
    self.signatures.iter().map(|(_, s)| s.scheme())
  }
}

/// Signs as one member of a threshold key.
pub trait LeafSigner {
  /// The member's public key.
  fn leaf_public(&self) -> LeafPublicKey;
  /// Sign a leaf message (see [`ThresholdKey::leaf_message`]).
  fn sign_leaf(&self, message: &[u8]) -> LeafSignature;
}

#[cfg(feature = "full_crypto")]
mod classical_signers {
  use super::*;
  use sp_core::Pair;

  impl LeafSigner for sr25519::Pair {
    fn leaf_public(&self) -> LeafPublicKey {
      self.public().into()
    }
    fn sign_leaf(&self, message: &[u8]) -> LeafSignature {
      self.sign(message).into()
    }
  }

  impl LeafSigner for ed25519::Pair {
    fn leaf_public(&self) -> LeafPublicKey {
      self.public().into()
    }
    fn sign_leaf(&self, message: &[u8]) -> LeafSignature {
      self.sign(message).into()
    }
  }

  impl LeafSigner for ecdsa::Pair {
    fn leaf_public(&self) -> LeafPublicKey {
      self.public().into()
    }
    fn sign_leaf(&self, message: &[u8]) -> LeafSignature {
      self.sign(message).into()
    }
  }
}

/// A threshold key with local signers for (at least `threshold` of) its members.
#[derive(Clone)]
pub struct ThresholdPair {
  key: ThresholdKey,
  signers: Vec<(u8, Arc<dyn LeafSigner + Send + Sync>)>,
}

impl ThresholdPair {
  /// A k-of-n key over all the given signers, in order.
  pub fn new(
    threshold: u8,
    signers: Vec<Arc<dyn LeafSigner + Send + Sync>>,
  ) -> Result<Self, ThresholdKeyError> {
    let key = ThresholdKey::new(threshold, signers.iter().map(|s| s.leaf_public()).collect())?;
    let signers = signers
      .into_iter()
      .enumerate()
      .map(|(i, s)| (i as u8, s))
      .collect();
    Ok(Self { key, signers })
  }

  /// A key with signers for only some members (`(member index, signer)`).  At least
  /// `threshold` signers are needed, and each must match its member key.
  pub fn with_signers(
    key: ThresholdKey,
    mut signers: Vec<(u8, Arc<dyn LeafSigner + Send + Sync>)>,
  ) -> Result<Self, ThresholdKeyError> {
    key.check()?;
    signers.sort_by_key(|(i, _)| *i);
    signers.dedup_by_key(|(i, _)| *i);
    let matches = signers.iter().all(|(i, s)| {
      key
        .members
        .get(*i as usize)
        .is_some_and(|m| *m == s.leaf_public())
    });
    if !matches || signers.len() < key.threshold as usize {
      return Err(ThresholdKeyError::Threshold);
    }
    Ok(Self { key, signers })
  }

  /// The key set.
  pub fn key(&self) -> &ThresholdKey {
    &self.key
  }

  /// The account id.
  pub fn account_id(&self) -> AccountId32 {
    self.key.account_id()
  }

  /// Sign `payload` with the first `threshold` signers.
  pub fn sign(&self, payload: &[u8], include_key: bool) -> ThresholdSignature {
    let message = self.key.leaf_message(payload);
    let signatures = self
      .signers
      .iter()
      .take(self.key.threshold as usize)
      .map(|(i, s)| (*i, s.sign_leaf(&message)))
      .collect();
    self
      .key
      .signature(include_key, signatures)
      .expect("at most MAX_MEMBERS signers")
  }
}

impl From<ThresholdKey> for MultiPublicKey {
  fn from(x: ThresholdKey) -> Self {
    Self::Threshold(Box::new(x))
  }
}

impl From<ThresholdSignature> for crate::MultiSignature {
  fn from(x: ThresholdSignature) -> Self {
    Self::Threshold(Box::new(x))
  }
}

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;
  use crate::MultiSignature;
  use sp_core::Pair;

  fn sr(name: &str) -> sr25519::Pair {
    sr25519::Pair::from_string(name, None).unwrap()
  }

  fn signers() -> Vec<Arc<dyn LeafSigner + Send + Sync>> {
    vec![
      Arc::new(sr("//Alice")),
      Arc::new(fn_dsa512::Pair::from_string("//Alice", None).unwrap()),
      Arc::new(ml_dsa65::Pair::from_string("//Alice", None).unwrap()),
    ]
  }

  #[test]
  fn two_of_two_hybrid_roundtrip() {
    // Polkadot RFC 165's pairing: sr25519 + FN-DSA-512.
    let pair = ThresholdPair::new(2, signers().into_iter().take(2).collect()).unwrap();
    let who = pair.account_id();
    let sig = MultiSignature::from(pair.sign(b"payload", true));
    assert!(sig.verify(b"payload", &who, ()));
    assert!(!sig.verify(b"other", &who, ()));
    assert_eq!(sig.encode()[0], 250);
    assert_eq!(
      sig.signature_schemes(),
      vec![SchemeId::Sr25519, SchemeId::FnDsa512]
    );
    // Without the key it needs a lookup.
    let bare = MultiSignature::from(pair.sign(b"payload", false));
    assert!(bare.needs_public_key());
    assert!(!bare.verify(b"payload", &who, ()));
    assert!(bare.verify(
      b"payload",
      &who,
      Some(MultiPublicKey::from(pair.key().clone()))
    ));
  }

  #[test]
  fn two_of_three() {
    let pair = ThresholdPair::new(2, signers()).unwrap();
    let who = pair.account_id();
    assert!(pair.sign(b"p", true).verify(b"p", &who, ()));
    // Signers for members 0 and 2 only.
    let s = signers();
    let mut it = s.into_iter();
    let (a, _b, c) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    let partial = ThresholdPair::with_signers(pair.key().clone(), vec![(2, c), (0, a)]).unwrap();
    let sig = partial.sign(b"p", true);
    assert_eq!(
      sig.signatures.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
      vec![0, 2]
    );
    assert!(sig.verify(b"p", &who, ()));
  }

  #[test]
  fn malformed_signature_sets_fail() {
    let pair = ThresholdPair::new(2, signers()).unwrap();
    let who = pair.account_id();
    let good = pair.sign(b"p", true);

    // One member signature missing.
    let mut missing = good.clone();
    missing.signatures.pop();
    assert!(!missing.verify(b"p", &who, ()));

    // The same member twice (indices not strictly increasing).
    let mut dup = good.clone();
    dup.signatures[1] = dup.signatures[0].clone();
    assert!(!dup.verify(b"p", &who, ()));

    // Wrong order.
    let mut swapped = good.clone();
    let (a, b) = (good.signatures[0].clone(), good.signatures[1].clone());
    swapped.signatures[0] = b;
    swapped.signatures[1] = a;
    assert!(!swapped.verify(b"p", &who, ()));

    // Index out of range.
    let mut out = good.clone();
    out.signatures[1].0 = 7;
    assert!(!out.verify(b"p", &who, ()));

    // Scheme mismatch: member 1 is FN-DSA, give it member 0's sr25519 signature.
    let mut mismatch = good.clone();
    mismatch.signatures[1].1 = good.signatures[0].1.clone();
    assert!(!mismatch.verify(b"p", &who, ()));

    // Extra signature beyond the threshold.
    let full = ThresholdPair::new(3, signers()).unwrap().sign(b"p", false);
    let mut extra = good.clone();
    extra
      .signatures
      .try_push(full.signatures[2].clone())
      .unwrap();
    assert!(!extra.verify(b"p", &who, ()));
  }

  #[test]
  fn key_set_changes_change_the_account() {
    let a = ThresholdPair::new(2, signers()).unwrap();
    let b = ThresholdPair::new(3, signers()).unwrap();
    let mut reordered = signers();
    reordered.swap(0, 1);
    let c = ThresholdPair::new(2, reordered).unwrap();
    assert_ne!(a.account_id(), b.account_id());
    assert_ne!(a.account_id(), c.account_id());
    // A signature checked against another account fails.
    assert!(!a.sign(b"p", true).verify(b"p", &b.account_id(), ()));
    // Swapping in another key set (with its own valid signatures) for `a`'s account fails.
    assert!(!b.sign(b"p", true).verify(b"p", &a.account_id(), ()));
  }

  #[test]
  fn leaf_signature_is_not_a_single_key_signature() {
    let pair = ThresholdPair::new(2, signers()).unwrap();
    let sig = pair.sign(b"payload", true);
    // Member 0 is sr25519 //Alice: its leaf signature doesn't verify over the raw payload,
    // so it can't be replayed as a transaction from //Alice's own account.
    let LeafSignature::Sr25519(s) = &sig.signatures[0].1 else {
      panic!("sr25519")
    };
    assert!(!s.verify(&b"payload"[..], &sr("//Alice").public()));
    // Nor moved into another threshold account that shares the key.
    let other = ThresholdPair::new(2, signers().into_iter().take(2).collect()).unwrap();
    let moved = ThresholdSignature {
      key: Some(other.key().clone()),
      signatures: sig
        .signatures
        .iter()
        .take(2)
        .cloned()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap(),
    };
    assert!(!moved.verify(b"payload", &other.account_id(), ()));
  }

  #[test]
  fn malformed_keys_are_rejected() {
    let a = sr("//Alice").public();
    let b = sr("//Bob").public();
    assert_eq!(
      ThresholdKey::new(1, vec![a.into()]),
      Err(ThresholdKeyError::MemberCount)
    );
    assert_eq!(
      ThresholdKey::new(0, vec![a.into(), b.into()]),
      Err(ThresholdKeyError::Threshold)
    );
    assert_eq!(
      ThresholdKey::new(3, vec![a.into(), b.into()]),
      Err(ThresholdKeyError::Threshold)
    );
    assert_eq!(
      ThresholdKey::new(2, vec![a.into(), a.into()]),
      Err(ThresholdKeyError::DuplicateMember)
    );
    assert_eq!(
      ThresholdKey::new(2, vec![a.into(); 5]),
      Err(ThresholdKeyError::MemberCount)
    );
    // A duplicate key can't stand in for two signers.
    let dup = ThresholdKey {
      threshold: 2,
      members: vec![LeafPublicKey::from(a), a.into()].try_into().unwrap(),
    };
    let msg = dup.leaf_message(b"p");
    let s = LeafSignature::from(sr("//Alice").sign(&msg));
    let sig = dup.signature(true, vec![(0, s.clone()), (1, s)]).unwrap();
    assert!(!sig.verify(b"p", &dup.account_id(), ()));
  }
}
