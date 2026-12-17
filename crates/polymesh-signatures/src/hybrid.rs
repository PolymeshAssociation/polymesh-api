//! 2-of-2 hybrid signatures: one classical (EC) signature and one post-quantum signature, both
//! required.
//!
//! Design: Polymesh `docs/plans/pqc-poc-review-plan.md` (decisions D1, D12, D22, D26).
//!
//! # Message
//!
//! Both halves sign the RFC 10073 (Composite ML-DSA) message representative:
//!
//! ```text
//! M' = PREFIX || Label || len(ctx) || ctx || SHA-512(M)
//! PQ half: PQ.Sign(sk, M', ctx = Label)
//! EC half: EC.Sign(sk, M')
//! ```
//!
//! - `PREFIX` is RFC 10073's `"CompositeAlgorithmSignatures2025"`.
//! - `Label` names the algorithm pair ([`label`]).  RFC 10073 defines
//!   `COMPSIG-MLDSA65-Ed25519-SHA512`; the other pairs use labels in the same format.
//! - The application `ctx` is the signer's 32-byte account id, so a hybrid signature is bound to
//!   one account.
//! - The PQ half's context is the label, so it never verifies as a single-key transaction
//!   signature (empty context).
//!
//! # Accounts
//!
//! - A **native** hybrid account id is [`crate::pq_account_id`]`(PqScheme::Hybrid,
//!   SCALE(HybridKey))`: it carries the PQ marker, so no classical signature is accepted for it.
//!   The signature may carry the [`HybridKey`] or leave it to the [`PublicKeyLookup`].
//! - An **upgraded** classical account keeps its id.  Its [`HybridKey`] (the account's own EC key
//!   plus a PQ key) must come from the [`PublicKeyLookup`] (the runtime's key registry); a key
//!   carried in the signature must equal it.  Once registered, classical signatures for the
//!   account are rejected (see [`crate::MultiSignature::verify_with`]).
//!
//! A hybrid key is meant to be owned by one party: shared control belongs in a multisig.

use alloc::{boxed::Box, sync::Arc, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use sha2::Digest;
use sp_core::{crypto::AccountId32, ecdsa, ed25519, sr25519};
use sp_runtime::traits::{IdentifyAccount, Verify};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{
  fn_dsa512, ml_dsa65, ml_dsa87, MultiPublicKey, PqScheme, PqVerifier, PublicKeyLookup, SchemeId,
};

/// RFC 10073 `Prefix`: the ASCII string `"CompositeAlgorithmSignatures2025"`.
pub const PREFIX: &[u8; 32] = b"CompositeAlgorithmSignatures2025";

/// Context string of the proof of possession that registers a post-quantum key for an
/// existing classical account (in-place upgrade).  The signed message is the account id.
pub const UPGRADE_POP_CONTEXT: &[u8] = b"substrate:pq-key-upgrade-pop";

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

  fn label_name(&self) -> &'static str {
    match self {
      Self::Ed25519(_) => "Ed25519",
      Self::Sr25519(_) => "Sr25519",
      Self::Ecdsa(_) => "ECDSA-secp256k1",
      Self::Eth(_) => "ETH-secp256k1",
    }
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

  fn label_name(&self) -> &'static str {
    match self {
      Self::MlDsa65(_) => "MLDSA65",
      Self::MlDsa87(_) => "MLDSA87",
      Self::FnDsa512(_) => "FNDSA512",
    }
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

/// The label of an algorithm pair, in RFC 10073's format: `COMPSIG-<PQ>-<EC>-SHA512`.
///
/// `COMPSIG-MLDSA65-Ed25519-SHA512` is RFC 10073's own label.  The other pairs have no RFC
/// label; theirs follow the same format.  Provisional (review-plan question Q16).
pub fn label(ec: &EcPublicKey, pq: &PqPublicKey) -> &'static str {
  macro_rules! labels {
    ($($pq:literal),*) => {
      match (pq.label_name(), ec.label_name()) {
        $(
          ($pq, "Ed25519") => concat!("COMPSIG-", $pq, "-Ed25519-SHA512"),
          ($pq, "Sr25519") => concat!("COMPSIG-", $pq, "-Sr25519-SHA512"),
          ($pq, "ECDSA-secp256k1") => concat!("COMPSIG-", $pq, "-ECDSA-secp256k1-SHA512"),
          ($pq, "ETH-secp256k1") => concat!("COMPSIG-", $pq, "-ETH-secp256k1-SHA512"),
        )*
        _ => unreachable!("every algorithm pair has a label"),
      }
    };
  }
  labels!("MLDSA65", "MLDSA87", "FNDSA512")
}

/// RFC 10073's message representative:
/// `PREFIX || label || len(ctx) || ctx || SHA-512(payload)` with `ctx = account`.
pub fn message_representative(label: &str, account: &AccountId32, payload: &[u8]) -> Vec<u8> {
  let ctx: &[u8] = account.as_ref();
  let mut m = Vec::with_capacity(PREFIX.len() + label.len() + 1 + ctx.len() + 64);
  m.extend_from_slice(PREFIX);
  m.extend_from_slice(label.as_bytes());
  m.push(ctx.len() as u8);
  m.extend_from_slice(ctx);
  m.extend_from_slice(&sha2::Sha512::digest(payload));
  m
}

/// A hybrid key: one EC key and one PQ key.
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct HybridKey {
  /// The classical key.
  pub ec: EcPublicKey,
  /// The post-quantum key.
  pub pq: PqPublicKey,
}

impl HybridKey {
  /// The account id of a native hybrid account (marked; commits to both keys and schemes).
  pub fn account_id(&self) -> AccountId32 {
    crate::pq_account_id(PqScheme::Hybrid, &self.encode())
  }

  /// The pair's RFC 10073-style label.
  pub fn label(&self) -> &'static str {
    label(&self.ec, &self.pq)
  }

  /// Check the proof of possession of the PQ key for upgrading the classical `account` in
  /// place: a PQ signature over the account id with context [`UPGRADE_POP_CONTEXT`].  The
  /// classical key's consent is the registering transaction's own signature.
  pub fn verify_upgrade_proof<V: PqVerifier + ?Sized>(
    &self,
    account: &AccountId32,
    proof: &PqSignature,
    verifier: &V,
  ) -> bool {
    self
      .pq
      .verify(proof, account.as_ref(), UPGRADE_POP_CONTEXT, verifier)
  }

  /// Is this the key of `signer`?  A native hybrid account: the key hashes to it.  An upgraded
  /// classical account (unmarked id): the EC key is the account's own key.
  pub fn is_key_of(&self, signer: &AccountId32) -> bool {
    if crate::is_pq_account_id(signer) {
      &self.account_id() == signer
    } else {
      &self.ec.account_id() == signer
    }
  }
}

/// A hybrid signature, with or without the [`HybridKey`].
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct HybridSignature {
  /// The key, if included.  Only native hybrid accounts may rely on it: an upgraded account's
  /// key always comes from the lookup.
  pub key: Option<HybridKey>,
  /// The classical half.
  pub ec: EcSignature,
  /// The post-quantum half.
  pub pq: PqSignature,
}

impl HybridSignature {
  /// Verify a hybrid signature over `payload` by `signer`, with the default PQ verifier.
  pub fn verify<L: PublicKeyLookup>(&self, payload: &[u8], signer: &AccountId32, keys: L) -> bool {
    self.verify_with(payload, signer, keys, &crate::DefaultPqVerifier)
  }

  /// Like [`Self::verify`], with a chosen PQ verifier.
  ///
  /// Checks, in order: the key (see the module docs on where it may come from) is `signer`'s,
  /// the signature schemes match the key's, and both halves verify over the RFC 10073 message.
  pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
    &self,
    payload: &[u8],
    signer: &AccountId32,
    keys: L,
    verifier: &V,
  ) -> bool {
    let looked_up: Box<HybridKey>;
    let key: &HybridKey = if crate::is_pq_account_id(signer) {
      match &self.key {
        Some(key) => key,
        None => match keys.lookup(signer) {
          Some(MultiPublicKey::Hybrid(key)) => {
            looked_up = key;
            &looked_up
          }
          _ => return false,
        },
      }
    } else {
      // An upgraded classical account: only the registered key counts.
      match keys.lookup(signer) {
        Some(MultiPublicKey::Hybrid(key)) => {
          if self.key.as_ref().is_some_and(|k| k != &*key) {
            return false;
          }
          looked_up = key;
          &looked_up
        }
        _ => return false,
      }
    };
    if !key.is_key_of(signer)
      || key.ec.scheme() != self.ec.scheme()
      || key.pq.scheme() != self.pq.scheme()
    {
      return false;
    }
    let label = key.label();
    let m = message_representative(label, signer, payload);
    key.ec.verify(&self.ec, &m) && key.pq.verify(&self.pq, &m, label.as_bytes(), verifier)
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

/// A hybrid key pair: local EC and PQ signers.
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

  /// The native (marked) hybrid account id of this key.
  pub fn account_id(&self) -> AccountId32 {
    self.key.account_id()
  }

  /// The classical account id of the EC key: the account an in-place upgrade attaches this
  /// hybrid key to.
  pub fn upgraded_account_id(&self) -> AccountId32 {
    self.key.ec.account_id()
  }

  /// The proof of possession of the PQ key for upgrading [`Self::upgraded_account_id`] in place
  /// (see [`HybridKey::verify_upgrade_proof`]).
  pub fn upgrade_proof(&self) -> PqSignature {
    let account = self.upgraded_account_id();
    self.pq.pq_sign(account.as_ref(), UPGRADE_POP_CONTEXT)
  }

  /// Sign `payload` for `account` (the native id, or the upgraded classical id).
  pub fn sign_for(
    &self,
    account: &AccountId32,
    payload: &[u8],
    include_key: bool,
  ) -> HybridSignature {
    let label = self.key.label();
    let m = message_representative(label, account, payload);
    HybridSignature {
      key: include_key.then(|| self.key.clone()),
      ec: self.ec.ec_sign(&m),
      pq: self.pq.pq_sign(&m, label.as_bytes()),
    }
  }

  /// Sign `payload` for the native hybrid account.
  pub fn sign(&self, payload: &[u8], include_key: bool) -> HybridSignature {
    self.sign_for(&self.account_id(), payload, include_key)
  }

  /// [`Self::sign_for`] with fixed PQ randomness (known-answer tests only).
  #[cfg(any(test, feature = "kat"))]
  pub fn sign_with_rnd(
    &self,
    account: &AccountId32,
    payload: &[u8],
    include_key: bool,
    rnd: [u8; 32],
  ) -> HybridSignature {
    let label = self.key.label();
    let m = message_representative(label, account, payload);
    HybridSignature {
      key: include_key.then(|| self.key.clone()),
      ec: self.ec.ec_sign(&m),
      pq: self.pq.pq_sign_with_rnd(&m, label.as_bytes(), rnd),
    }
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

  fn pair(ec: Arc<dyn EcSigner + Send + Sync>) -> HybridPair {
    HybridPair::new(
      ec,
      Arc::new(ml_dsa65::Pair::from_string("//Alice", None).unwrap()),
    )
  }

  fn sr() -> Arc<dyn EcSigner + Send + Sync> {
    Arc::new(sr25519::Pair::from_string("//Alice", None).unwrap())
  }

  #[test]
  fn rfc_10073_prefix_and_label() {
    assert_eq!(
      hex::encode(PREFIX),
      "436f6d706f73697465416c676f726974686d5369676e61747572657332303235"
    );
    let ed = Arc::new(ed25519::Pair::from_string("//Alice", None).unwrap());
    assert_eq!(pair(ed).key().label(), "COMPSIG-MLDSA65-Ed25519-SHA512");
    assert_eq!(pair(sr()).key().label(), "COMPSIG-MLDSA65-Sr25519-SHA512");
    let m = message_representative("L", &AccountId32::new([7; 32]), b"payload");
    assert_eq!(&m[..32], PREFIX);
    assert_eq!(&m[32..33], b"L");
    assert_eq!(m[33], 32);
    assert_eq!(&m[34..66], &[7u8; 32]);
    assert_eq!(&m[66..], &sha2::Sha512::digest(b"payload")[..]);
  }

  #[test]
  fn native_hybrid_roundtrip_all_ec_schemes() {
    let ecs: Vec<Arc<dyn EcSigner + Send + Sync>> = vec![
      Arc::new(ed25519::Pair::from_string("//Alice", None).unwrap()),
      sr(),
      Arc::new(ecdsa::Pair::from_string("//Alice", None).unwrap()),
      Arc::new(ecdsa::KeccakPair::from_string("//Alice", None).unwrap()),
    ];
    for ec in ecs {
      let p = pair(ec);
      let who = p.account_id();
      assert!(crate::is_pq_account_id(&who));
      let sig = p.sign(b"msg", true);
      assert!(sig.verify(b"msg", &who, ()), "{}", p.key().label());
      assert!(!sig.verify(b"other", &who, ()));
      // Without the key: needs the lookup.
      let bare = p.sign(b"msg", false);
      assert!(!bare.verify(b"msg", &who, ()));
      assert!(bare.verify(b"msg", &who, Some(MultiPublicKey::from(p.key().clone()))));
      let ms = MultiSignature::from(sig);
      assert_eq!(ms.encode()[0], 210);
      assert!(ms.verify(b"msg", &who, ()));
    }
  }

  #[test]
  fn both_halves_are_required() {
    let p = pair(sr());
    let who = p.account_id();
    let good = p.sign(b"msg", true);
    // Swap in an EC half over another message.
    let mut bad_ec = good.clone();
    bad_ec.ec = p.sign(b"other", true).ec;
    assert!(!bad_ec.verify(b"msg", &who, ()));
    // Swap in a PQ half over another message.
    let mut bad_pq = good.clone();
    bad_pq.pq = p.sign(b"other", true).pq;
    assert!(!bad_pq.verify(b"msg", &who, ()));
  }

  /// The PQ half can't be replayed as a single-key PQ signature (different context), and the
  /// signature is bound to the account in `ctx`.
  #[test]
  fn halves_are_domain_separated() {
    let pq = ml_dsa65::Pair::from_string("//Alice", None).unwrap();
    let p = pair(sr());
    let sig = p.sign(b"msg", true);
    let PqSignature::MlDsa65(pq_sig) = &sig.pq else {
      panic!()
    };
    let m = message_representative(p.key().label(), &p.account_id(), b"msg");
    assert!(!ml_dsa65::verify(pq_sig, &m, &pq.public()));
    let single = MultiSignature::from(ml_dsa65::SignatureWithKey {
      public: Some(pq.public()),
      signature: **pq_sig,
    });
    assert!(!single.verify(&m, &pq.account_id(), ()));
    // Signed for one account, it fails for another.
    let other = AccountId32::new([9; 32]);
    let for_other = p.sign_for(&other, b"msg", true);
    assert!(!for_other.verify(b"msg", &p.account_id(), ()));
  }

  #[test]
  fn upgraded_account_needs_the_registered_key() {
    let p = pair(sr());
    let classical = p.upgraded_account_id();
    assert!(!crate::is_pq_account_id(&classical));
    let registered = MultiPublicKey::from(p.key().clone());
    let sig = p.sign_for(&classical, b"msg", false);
    // No registry entry: rejected.
    assert!(!sig.verify(b"msg", &classical, ()));
    assert!(sig.verify(b"msg", &classical, Some(registered.clone())));
    // A key in the signature doesn't replace the registry ...
    let with_key = p.sign_for(&classical, b"msg", true);
    assert!(!with_key.verify(b"msg", &classical, ()));
    assert!(with_key.verify(b"msg", &classical, Some(registered.clone())));
    // ... and must equal the registered key.
    let other_pq = HybridPair::new(
      sr(),
      Arc::new(ml_dsa65::Pair::from_string("//Bob", None).unwrap()),
    );
    let attacker = other_pq.sign_for(&classical, b"msg", true);
    assert!(!attacker.verify(b"msg", &classical, Some(registered)));
  }

  #[test]
  fn upgrade_proof() {
    let p = pair(sr());
    let classical = p.upgraded_account_id();
    let proof = p.upgrade_proof();
    let v = &crate::DefaultPqVerifier;
    assert!(p.key().verify_upgrade_proof(&classical, &proof, v));
    assert!(!p
      .key()
      .verify_upgrade_proof(&AccountId32::new([1; 32]), &proof, v));
    // A hybrid half or a transaction signature is not a proof.
    let sig = p.sign_for(&classical, classical.as_ref(), false);
    assert!(!p.key().verify_upgrade_proof(&classical, &sig.pq, v));
  }
}
