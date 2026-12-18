//! 2-of-2 hybrid signatures: one classical (EC) signature and one post-quantum signature, both
//! required.
//!
//! A hybrid key belongs to an **upgraded** classical account: its EC half is the account's own
//! key, and the account registers the [`HybridKey`] on chain (proof of possession:
//! [`crate::MultiPublicKey::verify_upgrade_proof`]).  The account keeps its id; once the key is
//! registered, classical signatures for it are rejected.  There are no native hybrid accounts,
//! and a hybrid signature never carries its key: the verifier always takes it from the
//! [`PublicKeyLookup`].
//!
//! # Message
//!
//! ```text
//! EC half: EC.Sign(sk, payload)
//! PQ half: PQ.Sign(sk, pq_signed_message(HYBRID_TX_DOMAIN, account, 0, key_hash(HybridKey), payload))
//! ```
//!
//! - The EC half signs the plain payload, exactly as a classical signature for the account
//!   does, so existing hardware wallets can produce it.  It is bound to the account because the
//!   account is the EC key's own.
//! - The PQ half signs [`crate::pq_signed_message`]: the domain, the account id and a hash of
//!   the whole hybrid key (so it also commits to the EC key).  Its domain keeps it from
//!   verifying as a single-key signature, and the account id from verifying for the PQ key's
//!   own native account.
//!
//! A hybrid key is meant to be owned by one party: shared control belongs in a multisig.

use alloc::{boxed::Box, sync::Arc, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use sp_core::{crypto::AccountId32, ecdsa, ed25519, sr25519};
use sp_runtime::traits::{IdentifyAccount, Verify};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{
  fn_dsa512, ml_dsa65, ml_dsa87, MultiPublicKey, PqScheme, PqVerifier, PublicKeyLookup, SchemeId,
};

/// A classical public key (the EC half of a [`HybridKey`]).  Codec indices match
/// [`MultiPublicKey`].
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum EcPublicKey {
  /// An Ed25519 public key.
  #[codec(index = 0)]
  Ed25519(ed25519::Public),
  /// An Sr25519 public key.
  #[codec(index = 1)]
  Sr25519(sr25519::Public),
  /// An SECP256k1/ECDSA public key (blake2-256 of the message).
  #[codec(index = 2)]
  Ecdsa(ecdsa::Public),
  /// An SECP256k1/ECDSA public key with Ethereum hashing (keccak-256 of the message).
  #[codec(index = 3)]
  Eth(ecdsa::KeccakPublic),
}

/// A classical signature (the EC half of a [`HybridSignature`]).  Codec indices match
/// [`EcPublicKey`].
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum EcSignature {
  /// An Ed25519 signature.
  #[codec(index = 0)]
  Ed25519(ed25519::Signature),
  /// An Sr25519 signature.
  #[codec(index = 1)]
  Sr25519(sr25519::Signature),
  /// An ECDSA/SECP256k1 signature.
  #[codec(index = 2)]
  Ecdsa(ecdsa::Signature),
  /// An ECDSA/SECP256k1 signature with Ethereum hashing.
  #[codec(index = 3)]
  Eth(ecdsa::KeccakSignature),
}

/// A post-quantum public key (the PQ half of a [`HybridKey`]).  Codec indices match
/// [`MultiPublicKey`].
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PqPublicKey {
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

/// A post-quantum signature (the PQ half of a [`HybridSignature`]).  Codec indices match
/// [`PqPublicKey`].
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PqSignature {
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

impl EcPublicKey {
  /// The key's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::Ed25519(_) => SchemeId::Ed25519,
      Self::Sr25519(_) => SchemeId::Sr25519,
      Self::Ecdsa(_) => SchemeId::Ecdsa,
      Self::Eth(_) => SchemeId::Eth,
    }
  }

  /// The key as an `sp_runtime::MultiSigner`.
  pub fn to_multi_signer(&self) -> sp_runtime::MultiSigner {
    match self {
      Self::Ed25519(k) => sp_runtime::MultiSigner::Ed25519(*k),
      Self::Sr25519(k) => sp_runtime::MultiSigner::Sr25519(*k),
      Self::Ecdsa(k) => sp_runtime::MultiSigner::Ecdsa(*k),
      Self::Eth(k) => sp_runtime::MultiSigner::Eth(*k),
    }
  }

  /// The classical account id of this key (as `sp_runtime::MultiSigner` derives it).
  pub fn account_id(&self) -> AccountId32 {
    self.to_multi_signer().into_account()
  }

  /// Verify an EC signature over `message`, with `sp_runtime`'s checks (host functions in
  /// the runtime).  The recovery-based schemes (Ecdsa, Eth) compare the key recovered from the
  /// signature with this key's account id.
  pub fn verify(&self, signature: &EcSignature, message: &[u8]) -> bool {
    let sig = match (self, signature) {
      (Self::Ed25519(_), EcSignature::Ed25519(s)) => sp_runtime::MultiSignature::Ed25519(*s),
      (Self::Sr25519(_), EcSignature::Sr25519(s)) => sp_runtime::MultiSignature::Sr25519(*s),
      (Self::Ecdsa(_), EcSignature::Ecdsa(s)) => sp_runtime::MultiSignature::Ecdsa(*s),
      (Self::Eth(_), EcSignature::Eth(s)) => sp_runtime::MultiSignature::Eth(*s),
      _ => return false,
    };
    sig.verify(message, &self.account_id())
  }
}

impl EcSignature {
  /// The signature's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::Ed25519(_) => SchemeId::Ed25519,
      Self::Sr25519(_) => SchemeId::Sr25519,
      Self::Ecdsa(_) => SchemeId::Ecdsa,
      Self::Eth(_) => SchemeId::Eth,
    }
  }
}

impl PqPublicKey {
  /// The key's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::MlDsa65(_) => SchemeId::MlDsa65,
      Self::MlDsa87(_) => SchemeId::MlDsa87,
      Self::FnDsa512(_) => SchemeId::FnDsa512,
    }
  }

  /// The raw key bytes.
  pub fn as_bytes(&self) -> &[u8] {
    match self {
      Self::MlDsa65(k) => &k.0[..],
      Self::MlDsa87(k) => &k.0[..],
      Self::FnDsa512(k) => &k.0[..],
    }
  }

  /// Does this key belong to a known family of keys anyone can sign for?  For key generation
  /// and key import only: verification doesn't call it.
  pub fn is_degenerate(&self) -> bool {
    match self {
      Self::MlDsa65(k) => k.is_degenerate(),
      Self::MlDsa87(k) => k.is_degenerate(),
      Self::FnDsa512(k) => k.is_degenerate(),
    }
  }

  /// Verify a PQ signature over `message` with context `ctx`.
  pub fn verify<V: PqVerifier + ?Sized>(
    &self,
    signature: &PqSignature,
    message: &[u8],
    ctx: &[u8],
    verifier: &V,
  ) -> bool {
    signature.scheme() == self.scheme()
      && verifier.verify(
        self.scheme(),
        self.as_bytes(),
        message,
        ctx,
        signature.as_bytes(),
      )
  }
}

impl PqSignature {
  /// The signature's scheme.
  pub fn scheme(&self) -> SchemeId {
    match self {
      Self::MlDsa65(_) => SchemeId::MlDsa65,
      Self::MlDsa87(_) => SchemeId::MlDsa87,
      Self::FnDsa512(_) => SchemeId::FnDsa512,
    }
  }

  /// The raw signature bytes.
  pub fn as_bytes(&self) -> &[u8] {
    match self {
      Self::MlDsa65(s) => &s.0[..],
      Self::MlDsa87(s) => &s.0[..],
      Self::FnDsa512(s) => &s.0[..],
    }
  }
}

/// A hybrid key: the account's classical key and one post-quantum key.
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct HybridKey {
  /// The classical key (the upgraded account's own key).
  pub ec: EcPublicKey,
  /// The post-quantum key.
  pub pq: PqPublicKey,
}

impl HybridKey {
  /// The account this key belongs to: the classical account of its EC key.
  pub fn account_id(&self) -> AccountId32 {
    self.ec.account_id()
  }

  /// The hash the PQ half commits to ([`crate::key_hash`] of the key as a
  /// [`MultiPublicKey`]).
  pub fn key_hash(&self) -> [u8; 32] {
    crate::key_hash(PqScheme::Hybrid.tag(), &self.encode())
  }

  /// The message the PQ half signs for `payload` by `account`.  An external PQ signer (an HSM
  /// or KMS) signs this, with an empty context.
  pub fn pq_message(&self, account: &AccountId32, payload: &[u8]) -> Vec<u8> {
    crate::pq_signed_message(
      crate::HYBRID_TX_DOMAIN,
      account,
      false,
      &self.key_hash(),
      payload,
    )
  }
}

/// A hybrid signature: both halves, for an account whose [`HybridKey`] is registered.
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct HybridSignature {
  /// The classical half, over the plain payload.
  pub ec: EcSignature,
  /// The post-quantum half, over [`HybridKey::pq_message`].
  pub pq: PqSignature,
}

impl HybridSignature {
  /// Verify a hybrid signature over `payload` by `signer`, with the default PQ verifier.
  pub fn verify<L: PublicKeyLookup>(&self, payload: &[u8], signer: &AccountId32, keys: L) -> bool {
    self.verify_with(payload, signer, keys, &crate::DefaultPqVerifier)
  }

  /// Like [`Self::verify`], with a chosen PQ verifier.
  ///
  /// Checks, in order: `signer` is an unmarked (classical) id, its registered key is a hybrid
  /// key whose EC half is `signer`'s key, the signature schemes match the key's, the EC half
  /// verifies over `payload`, and the PQ half over [`HybridKey::pq_message`].
  pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
    &self,
    payload: &[u8],
    signer: &AccountId32,
    keys: L,
    verifier: &V,
  ) -> bool {
    if crate::is_pq_account_id(signer) {
      return false;
    }
    let Some(MultiPublicKey::Hybrid(key)) = keys.lookup(signer) else {
      return false;
    };
    &key.account_id() == signer
      && key.ec.scheme() == self.ec.scheme()
      && key.pq.scheme() == self.pq.scheme()
      // The cheap classical half first.
      && key.ec.verify(&self.ec, payload)
      && key
        .pq
        .verify(&self.pq, &key.pq_message(signer, payload), b"", verifier)
  }

  /// The signature checks verifying this signature runs (EC, then PQ).  Used to weigh it.
  pub fn signature_schemes(&self) -> [SchemeId; 2] {
    [self.ec.scheme(), self.pq.scheme()]
  }
}

/// Signs the PQ half of a hybrid signature.  Implemented by the PQ key pairs.
pub trait PqSigner {
  /// The public key.
  fn pq_public(&self) -> PqPublicKey;
  /// Sign `message` with context `ctx` (fresh randomness).
  fn pq_sign(&self, message: &[u8], ctx: &[u8]) -> PqSignature;
  /// Sign with fixed randomness (known-answer tests only).
  #[cfg(any(test, feature = "kat"))]
  fn pq_sign_with_rnd(&self, message: &[u8], ctx: &[u8], rnd: [u8; 32]) -> PqSignature;
}

/// Signs the EC half of a hybrid signature.  Implemented by the classical `sp_core` pairs.
pub trait EcSigner {
  /// The public key.
  fn ec_public(&self) -> EcPublicKey;
  /// Sign `message`.
  fn ec_sign(&self, message: &[u8]) -> EcSignature;
}

#[cfg(feature = "full_crypto")]
mod ec_signers {
  use super::*;
  use sp_core::Pair as _;

  impl EcSigner for ed25519::Pair {
    fn ec_public(&self) -> EcPublicKey {
      EcPublicKey::Ed25519(self.public())
    }
    fn ec_sign(&self, message: &[u8]) -> EcSignature {
      EcSignature::Ed25519(self.sign(message))
    }
  }

  impl EcSigner for sr25519::Pair {
    fn ec_public(&self) -> EcPublicKey {
      EcPublicKey::Sr25519(self.public())
    }
    fn ec_sign(&self, message: &[u8]) -> EcSignature {
      EcSignature::Sr25519(self.sign(message))
    }
  }

  impl EcSigner for ecdsa::Pair {
    fn ec_public(&self) -> EcPublicKey {
      EcPublicKey::Ecdsa(self.public())
    }
    fn ec_sign(&self, message: &[u8]) -> EcSignature {
      EcSignature::Ecdsa(self.sign(message))
    }
  }

  impl EcSigner for ecdsa::KeccakPair {
    fn ec_public(&self) -> EcPublicKey {
      EcPublicKey::Eth(self.public())
    }
    fn ec_sign(&self, message: &[u8]) -> EcSignature {
      EcSignature::Eth(self.sign(message))
    }
  }
}

/// A hybrid key pair with local EC and PQ signers, for the classical account of its EC key.
///
/// A hardware wallet holding the EC key signs the plain payload itself; combine its signature
/// with a PQ signature over [`HybridKey::pq_message`] into a [`HybridSignature`].
#[derive(Clone)]
pub struct HybridPair {
  ec: Arc<dyn EcSigner + Send + Sync>,
  pq: Arc<dyn PqSigner + Send + Sync>,
  key: HybridKey,
}

impl HybridPair {
  /// A hybrid key pair from an EC signer and a PQ signer.
  pub fn new(ec: Arc<dyn EcSigner + Send + Sync>, pq: Arc<dyn PqSigner + Send + Sync>) -> Self {
    let key = HybridKey {
      ec: ec.ec_public(),
      pq: pq.pq_public(),
    };
    Self { ec, pq, key }
  }

  /// The hybrid key.
  pub fn key(&self) -> &HybridKey {
    &self.key
  }

  /// The account: the classical account of the EC key.
  pub fn account_id(&self) -> AccountId32 {
    self.key.account_id()
  }

  /// The proof of possession for registering this key for [`Self::account_id`].
  pub fn upgrade_proof(&self) -> PqSignature {
    let m = crate::upgrade_message(&self.account_id(), &self.key.clone().into());
    self.pq.pq_sign(&m, b"")
  }

  /// Sign `payload`.
  pub fn sign(&self, payload: &[u8]) -> HybridSignature {
    let account = self.account_id();
    HybridSignature {
      ec: self.ec.ec_sign(payload),
      pq: self
        .pq
        .pq_sign(&self.key.pq_message(&account, payload), b""),
    }
  }

  /// [`Self::sign`] with fixed PQ randomness (known-answer tests only).
  #[cfg(any(test, feature = "kat"))]
  pub fn sign_with_rnd(&self, payload: &[u8], rnd: [u8; 32]) -> HybridSignature {
    let account = self.account_id();
    HybridSignature {
      ec: self.ec.ec_sign(payload),
      pq: self
        .pq
        .pq_sign_with_rnd(&self.key.pq_message(&account, payload), b"", rnd),
    }
  }
}

impl crate::TxSigner for HybridPair {
  fn signing_key(&self) -> MultiPublicKey {
    self.key.clone().into()
  }

  /// Signs for the EC key's account; any other `account` gets a signature that won't verify.
  /// A hybrid signature never carries its key, so `include_key` is ignored.
  fn sign_for(
    &self,
    account: &AccountId32,
    payload: &[u8],
    _include_key: bool,
  ) -> crate::MultiSignature {
    HybridSignature {
      ec: self.ec.ec_sign(payload),
      pq: self.pq.pq_sign(&self.key.pq_message(account, payload), b""),
    }
    .into()
  }

  fn upgrade_proof(&self, account: &AccountId32) -> PqSignature {
    let m = crate::upgrade_message(account, &self.key.clone().into());
    self.pq.pq_sign(&m, b"")
  }
}

impl From<HybridKey> for MultiPublicKey {
  fn from(x: HybridKey) -> Self {
    Self::Hybrid(Box::new(x))
  }
}

impl From<HybridSignature> for crate::MultiSignature {
  fn from(x: HybridSignature) -> Self {
    Self::Hybrid(Box::new(x))
  }
}

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;
  use crate::MultiSignature;
  use sp_core::Pair;

  fn pq() -> ml_dsa65::Pair {
    ml_dsa65::Pair::from_string("//Alice", None).unwrap()
  }

  fn pair(ec: Arc<dyn EcSigner + Send + Sync>) -> HybridPair {
    HybridPair::new(ec, Arc::new(pq()))
  }

  fn sr() -> Arc<dyn EcSigner + Send + Sync> {
    Arc::new(sr25519::Pair::from_string("//Alice", None).unwrap())
  }

  fn registered(p: &HybridPair) -> Option<MultiPublicKey> {
    Some(p.key().clone().into())
  }

  #[test]
  fn roundtrip_all_ec_schemes() {
    let ecs: Vec<Arc<dyn EcSigner + Send + Sync>> = vec![
      Arc::new(ed25519::Pair::from_string("//Alice", None).unwrap()),
      sr(),
      Arc::new(ecdsa::Pair::from_string("//Alice", None).unwrap()),
      Arc::new(ecdsa::KeccakPair::from_string("//Alice", None).unwrap()),
    ];
    for ec in ecs {
      let p = pair(ec);
      let who = p.account_id();
      assert!(!crate::is_pq_account_id(&who));
      let sig = p.sign(b"msg");
      // The key always comes from the registry.
      assert!(!sig.verify(b"msg", &who, ()));
      assert!(sig.verify(b"msg", &who, registered(&p)));
      assert!(!sig.verify(b"other", &who, registered(&p)));
      let ms = MultiSignature::from(sig);
      assert_eq!(ms.encode()[0], 210);
      assert!(ms.needs_public_key());
      assert!(ms.verify(b"msg", &who, registered(&p)));
    }
  }

  /// The EC half is an ordinary classical signature over the payload (what a hardware wallet
  /// produces), and it alone is rejected once the hybrid key is registered.
  #[test]
  fn ec_half_is_a_plain_classical_signature() {
    let alice = sr25519::Pair::from_string("//Alice", None).unwrap();
    let p = pair(Arc::new(alice.clone()));
    let who = p.account_id();
    let sig = p.sign(b"msg");
    let EcSignature::Sr25519(ec) = &sig.ec else {
      panic!()
    };
    assert!(sr25519::Pair::verify(ec, b"msg", &alice.public()));
    // Built from an external EC signature.
    let assembled = HybridSignature {
      ec: EcSignature::Sr25519(alice.sign(b"msg")),
      pq: sig.pq.clone(),
    };
    assert!(assembled.verify(b"msg", &who, registered(&p)));
    // The EC half alone: valid before the upgrade, rejected after.
    let classical = MultiSignature::Sr25519(*ec);
    assert!(classical.verify(b"msg", &who, ()));
    assert!(!classical.verify(b"msg", &who, registered(&p)));
  }

  #[test]
  fn both_halves_are_required() {
    let p = pair(sr());
    let who = p.account_id();
    let good = p.sign(b"msg");
    let mut bad_ec = good.clone();
    bad_ec.ec = p.sign(b"other").ec;
    assert!(!bad_ec.verify(b"msg", &who, registered(&p)));
    let mut bad_pq = good.clone();
    bad_pq.pq = p.sign(b"other").pq;
    assert!(!bad_pq.verify(b"msg", &who, registered(&p)));
  }

  /// The PQ half is bound to the hybrid domain, the account and the whole hybrid key: it
  /// doesn't verify as a single-key signature (native or upgraded), nor with another EC key.
  #[test]
  fn pq_half_is_bound() {
    let p = pair(sr());
    let who = p.account_id();
    let sig = p.sign(b"msg");
    let PqSignature::MlDsa65(pq_sig) = &sig.pq else {
      panic!()
    };
    let single = |public| {
      MultiSignature::from(ml_dsa65::SignatureWithKey {
        public,
        signature: **pq_sig,
      })
    };
    let pq_key = MultiPublicKey::from(pq().public());
    assert!(!single(Some(pq().public())).verify(b"msg", &pq().account_id(), ()));
    assert!(!single(None).verify(b"msg", &who, Some(pq_key)));
    // Same PQ key, another EC key registered for another account.
    let bob = pair(Arc::new(sr25519::Pair::from_string("//Bob", None).unwrap()));
    let moved = HybridSignature {
      ec: bob.sign(b"msg").ec,
      pq: sig.pq.clone(),
    };
    assert!(!moved.verify(b"msg", &bob.account_id(), registered(&bob)));
  }

  #[test]
  fn wrong_registered_key_or_marked_id_fails() {
    let p = pair(sr());
    let who = p.account_id();
    let sig = p.sign(b"msg");
    let other = HybridPair::new(
      sr(),
      Arc::new(ml_dsa65::Pair::from_string("//Bob", None).unwrap()),
    );
    assert!(!sig.verify(b"msg", &who, registered(&other)));
    assert!(!sig.verify(b"msg", &who, Some(pq().public().into())));
    assert!(!sig.verify(b"msg", &pq().account_id(), registered(&p)));
  }

  #[test]
  fn upgrade_proof() {
    let p = pair(sr());
    let who = p.account_id();
    let key = MultiPublicKey::from(p.key().clone());
    let proof = p.upgrade_proof();
    let v = &crate::DefaultPqVerifier;
    assert!(key.can_upgrade(&who));
    assert!(key.verify_upgrade_proof(&who, &proof, v));
    assert!(!key.verify_upgrade_proof(&AccountId32::new([1; 32]), &proof, v));
    assert!(!key.can_upgrade(&AccountId32::new([1; 32])));
    // A transaction signature's PQ half is not a proof, and a single-key proof by the same
    // PQ key is for a different key.
    assert!(!key.verify_upgrade_proof(&who, &p.sign(&who.encode()).pq, v));
    assert!(!key.verify_upgrade_proof(&who, &pq().upgrade_proof(&who), v));
  }
}
