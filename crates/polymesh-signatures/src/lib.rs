//! Polymesh signature types, shared by the Polymesh runtime and off-chain clients.
//!
//! [`MultiSignature`] / [`MultiPublicKey`] have the same SCALE encoding as
//! `sp_runtime::MultiSignature` / `sp_runtime::MultiSigner` for the classical variants
//! (codec indices 0-3), plus one variant per post-quantum scheme (codec index 200+).
//!
//! A post-quantum signature may leave out the signer's public key (it is large: 1,952 bytes
//! for ML-DSA-65).  The verifier then supplies the key through a [`PublicKeyLookup`]: the
//! runtime from its on-chain key registry, a client from a chain query or its own records.
//! The types themselves don't depend on any chain storage.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::boxed::Box;
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use sp_core::{
  crypto::{AccountId32, UncheckedFrom},
  ecdsa, ed25519, sr25519,
};
use sp_runtime::traits::{IdentifyAccount, Lazy, Verify};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

pub mod ml_dsa65;

/// The post-quantum signature schemes.
///
/// The value is the codec index of the scheme's variant in [`MultiSignature`] and
/// [`MultiPublicKey`], and the scheme tag in [`pq_account_id`].
#[derive(
  Clone,
  Copy,
  Debug,
  PartialEq,
  Eq,
  PartialOrd,
  Ord,
  Hash,
  Encode,
  Decode,
  DecodeWithMemTracking,
  MaxEncodedLen,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum PqScheme {
  /// ML-DSA-65 (FIPS 204).
  #[codec(index = 200)]
  MlDsa65 = 200,
}

impl PqScheme {
  /// The scheme tag (the codec index of its variant).
  pub const fn tag(self) -> u8 {
    self as u8
  }
}

/// Domain-separation prefix for post-quantum account ids.
pub const PQ_ACCOUNT_ID_DOMAIN: &[u8] = b"polymesh:pq-account";

/// The account id of a post-quantum public key:
/// `blake2_256(PQ_ACCOUNT_ID_DOMAIN ++ scheme.tag() ++ public_key)`.
///
/// The scheme tag keeps keys of different schemes from ever sharing an account id.
pub fn pq_account_id(scheme: PqScheme, public: &[u8]) -> AccountId32 {
  let mut data = alloc::vec::Vec::with_capacity(PQ_ACCOUNT_ID_DOMAIN.len() + 1 + public.len());
  data.extend_from_slice(PQ_ACCOUNT_ID_DOMAIN);
  data.push(scheme.tag());
  data.extend_from_slice(public);
  AccountId32::new(blake2_256(&data))
}

#[cfg(feature = "sp-io")]
fn blake2_256(data: &[u8]) -> [u8; 32] {
  sp_io::hashing::blake2_256(data)
}

#[cfg(not(feature = "sp-io"))]
fn blake2_256(data: &[u8]) -> [u8; 32] {
  sp_core::hashing::blake2_256(data)
}

/// Supplies a signer's public key when the signature doesn't include it.
///
/// Implemented for:
/// - `()`: no lookup (only signatures that include their key verify);
/// - `Option<MultiPublicKey>`: a key the caller already has;
/// - closures `Fn(&AccountId32) -> Option<MultiPublicKey>`, e.g. a storage read.
///
/// The lookup is only called when needed.  Its result is not trusted: the key must still hash
/// to the signer's account id.
pub trait PublicKeyLookup {
  /// The public key for `account`, if known.
  fn lookup(self, account: &AccountId32) -> Option<MultiPublicKey>;
}

impl PublicKeyLookup for () {
  fn lookup(self, _account: &AccountId32) -> Option<MultiPublicKey> {
    None
  }
}

impl PublicKeyLookup for Option<MultiPublicKey> {
  fn lookup(self, _account: &AccountId32) -> Option<MultiPublicKey> {
    self
  }
}

impl<F: FnOnce(&AccountId32) -> Option<MultiPublicKey>> PublicKeyLookup for F {
  fn lookup(self, account: &AccountId32) -> Option<MultiPublicKey> {
    self(account)
  }
}

/// Verifies post-quantum signatures.
///
/// The default methods use this crate's pure-Rust code.  The runtime can override them, e.g.
/// to run verification in the Polymesh worker, falling back to the default.  Called only
/// after the key has been checked against the signer's account id.
pub trait PqVerifier {
  /// Verify an ML-DSA-65 signature.
  fn verify_ml_dsa65(
    &self,
    public: &ml_dsa65::Public,
    message: &[u8],
    signature: &ml_dsa65::Signature,
  ) -> bool {
    ml_dsa65::verify(signature, message, public)
  }
}

/// The pure-Rust [`PqVerifier`].
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultPqVerifier;

impl PqVerifier for DefaultPqVerifier {}

/// A signature of any supported scheme.
#[derive(Eq, PartialEq, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum MultiSignature {
  /// An Ed25519 signature.
  #[codec(index = 0)]
  Ed25519(ed25519::Signature),
  /// An Sr25519 signature.
  #[codec(index = 1)]
  Sr25519(sr25519::Signature),
  /// An ECDSA/SECP256k1 signature.
  #[codec(index = 2)]
  Ecdsa(ecdsa::Signature),
  /// An ECDSA/SECP256k1 signature but with a different address derivation.
  #[codec(index = 3)]
  Eth(ecdsa::KeccakSignature),
  /// An ML-DSA-65 (FIPS 204) post-quantum signature, with or without the signer's public key.
  #[codec(index = 200)]
  MlDsa65(Box<ml_dsa65::SignatureWithKey>),
}

impl MultiSignature {
  /// Is this a post-quantum signature?
  pub fn is_post_quantum(&self) -> bool {
    self.pq_scheme().is_some()
  }

  /// The post-quantum scheme, if any.
  pub fn pq_scheme(&self) -> Option<PqScheme> {
    match self {
      Self::MlDsa65(_) => Some(PqScheme::MlDsa65),
      _ => None,
    }
  }

  /// Does verifying this signature need the public key from a [`PublicKeyLookup`]?
  pub fn needs_public_key(&self) -> bool {
    match self {
      Self::MlDsa65(s) => s.public.is_none(),
      _ => false,
    }
  }

  /// The public key included in a post-quantum signature.
  pub fn included_public_key(&self) -> Option<MultiPublicKey> {
    match self {
      Self::MlDsa65(s) => s.public.map(MultiPublicKey::from),
      _ => None,
    }
  }

  /// Verify `message` signed by `signer`, with the default post-quantum verifier.
  ///
  /// `keys` is only asked for the public key when the signature doesn't include one.
  pub fn verify<L: PublicKeyLookup>(&self, message: &[u8], signer: &AccountId32, keys: L) -> bool {
    self.verify_with(message, signer, keys, &DefaultPqVerifier)
  }

  /// Like [`Self::verify`], with a chosen post-quantum verifier.
  pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
    &self,
    message: &[u8],
    signer: &AccountId32,
    keys: L,
    verifier: &V,
  ) -> bool {
    match self {
      Self::MlDsa65(s) => s.verify_with(message, signer, keys, verifier),
      classical => match sp_runtime::MultiSignature::try_from(classical.clone()) {
        // Same checks as `sp_runtime::MultiSignature`.
        Ok(sig) => Verify::verify(&sig, message, signer),
        Err(_) => false,
      },
    }
  }
}

/// Verifies only signatures that include their public key.  Use [`MultiSignature::verify`]
/// with a [`PublicKeyLookup`] to accept the others.
impl Verify for MultiSignature {
  type Signer = MultiPublicKey;

  fn verify<L: Lazy<[u8]>>(&self, mut msg: L, signer: &AccountId32) -> bool {
    MultiSignature::verify(self, msg.get(), signer, ())
  }
}

impl From<ed25519::Signature> for MultiSignature {
  fn from(x: ed25519::Signature) -> Self {
    Self::Ed25519(x)
  }
}

impl From<sr25519::Signature> for MultiSignature {
  fn from(x: sr25519::Signature) -> Self {
    Self::Sr25519(x)
  }
}

impl From<ecdsa::Signature> for MultiSignature {
  fn from(x: ecdsa::Signature) -> Self {
    Self::Ecdsa(x)
  }
}

impl From<ml_dsa65::SignatureWithKey> for MultiSignature {
  fn from(x: ml_dsa65::SignatureWithKey) -> Self {
    Self::MlDsa65(Box::new(x))
  }
}

impl From<sp_runtime::MultiSignature> for MultiSignature {
  fn from(x: sp_runtime::MultiSignature) -> Self {
    match x {
      sp_runtime::MultiSignature::Ed25519(s) => Self::Ed25519(s),
      sp_runtime::MultiSignature::Sr25519(s) => Self::Sr25519(s),
      sp_runtime::MultiSignature::Ecdsa(s) => Self::Ecdsa(s),
      sp_runtime::MultiSignature::Eth(s) => Self::Eth(s),
    }
  }
}

/// Classical signatures convert to `sp_runtime::MultiSignature`; post-quantum ones are returned
/// as the error.
impl TryFrom<MultiSignature> for sp_runtime::MultiSignature {
  type Error = MultiSignature;

  fn try_from(x: MultiSignature) -> Result<Self, Self::Error> {
    match x {
      MultiSignature::Ed25519(s) => Ok(Self::Ed25519(s)),
      MultiSignature::Sr25519(s) => Ok(Self::Sr25519(s)),
      MultiSignature::Ecdsa(s) => Ok(Self::Ecdsa(s)),
      MultiSignature::Eth(s) => Ok(Self::Eth(s)),
      pq => Err(pq),
    }
  }
}

/// A public key of any supported scheme.
#[derive(
  Eq, PartialEq, Ord, PartialOrd, Clone, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, Debug,
)]
#[cfg_attr(feature = "type_info", derive(scale_info::TypeInfo))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum MultiPublicKey {
  /// An Ed25519 public key.
  #[codec(index = 0)]
  Ed25519(ed25519::Public),
  /// An Sr25519 public key.
  #[codec(index = 1)]
  Sr25519(sr25519::Public),
  /// An SECP256k1/ECDSA public key (account id: blake2 of the compressed key).
  #[codec(index = 2)]
  Ecdsa(ecdsa::Public),
  /// An SECP256k1/ECDSA public key (account id: from its eth address).
  #[codec(index = 3)]
  Eth(ecdsa::KeccakPublic),
  /// An ML-DSA-65 public key.
  #[codec(index = 200)]
  MlDsa65(Box<ml_dsa65::Public>),
}

impl MultiPublicKey {
  /// The post-quantum scheme, if any.
  pub fn pq_scheme(&self) -> Option<PqScheme> {
    match self {
      Self::MlDsa65(_) => Some(PqScheme::MlDsa65),
      _ => None,
    }
  }

  /// A degenerate post-quantum key (see [`ml_dsa65::Public::is_degenerate`]).
  pub fn is_degenerate(&self) -> bool {
    match self {
      Self::MlDsa65(p) => p.is_degenerate(),
      _ => false,
    }
  }
}

impl IdentifyAccount for MultiPublicKey {
  type AccountId = AccountId32;

  fn into_account(self) -> AccountId32 {
    match self {
      Self::MlDsa65(public) => ml_dsa65::account_id(&public),
      classical => match sp_runtime::MultiSigner::try_from(classical) {
        Ok(signer) => signer.into_account(),
        Err(_) => unreachable!("all non-post-quantum variants are classical"),
      },
    }
  }
}

impl From<ed25519::Public> for MultiPublicKey {
  fn from(x: ed25519::Public) -> Self {
    Self::Ed25519(x)
  }
}

impl From<sr25519::Public> for MultiPublicKey {
  fn from(x: sr25519::Public) -> Self {
    Self::Sr25519(x)
  }
}

impl From<ecdsa::Public> for MultiPublicKey {
  fn from(x: ecdsa::Public) -> Self {
    Self::Ecdsa(x)
  }
}

impl From<ml_dsa65::Public> for MultiPublicKey {
  fn from(x: ml_dsa65::Public) -> Self {
    Self::MlDsa65(Box::new(x))
  }
}

impl From<sp_runtime::MultiSigner> for MultiPublicKey {
  fn from(x: sp_runtime::MultiSigner) -> Self {
    match x {
      sp_runtime::MultiSigner::Ed25519(k) => Self::Ed25519(k),
      sp_runtime::MultiSigner::Sr25519(k) => Self::Sr25519(k),
      sp_runtime::MultiSigner::Ecdsa(k) => Self::Ecdsa(k),
      sp_runtime::MultiSigner::Eth(k) => Self::Eth(k),
    }
  }
}

/// Classical keys convert to `sp_runtime::MultiSigner`; post-quantum ones are returned as the
/// error.
impl TryFrom<MultiPublicKey> for sp_runtime::MultiSigner {
  type Error = MultiPublicKey;

  fn try_from(x: MultiPublicKey) -> Result<Self, Self::Error> {
    match x {
      MultiPublicKey::Ed25519(k) => Ok(Self::Ed25519(k)),
      MultiPublicKey::Sr25519(k) => Ok(Self::Sr25519(k)),
      MultiPublicKey::Ecdsa(k) => Ok(Self::Ecdsa(k)),
      MultiPublicKey::Eth(k) => Ok(Self::Eth(k)),
      pq => Err(pq),
    }
  }
}

/// For classical keys whose bytes are the account id (`sp_runtime::MultiSigner` does the same).
impl UncheckedFrom<sp_core::H256> for MultiPublicKey {
  fn unchecked_from(x: sp_core::H256) -> Self {
    ed25519::Public::from_h256(x).into()
  }
}

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;
  use sp_core::{crypto::Pair as _, sr25519};

  fn pq_alice() -> ml_dsa65::Pair {
    ml_dsa65::Pair::from_string("//Alice", None).unwrap()
  }

  #[test]
  fn classical_encoding_matches_sp_runtime() {
    let pair = sr25519::Pair::from_string("//Alice", None).unwrap();
    let sig = pair.sign(b"msg");
    let ours = MultiSignature::from(sig);
    let theirs = sp_runtime::MultiSignature::from(sig);
    assert_eq!(ours.encode(), theirs.encode());
    assert_eq!(
      MultiSignature::decode(&mut &theirs.encode()[..]).unwrap(),
      ours
    );
    let key = MultiPublicKey::from(pair.public());
    assert_eq!(
      key.encode(),
      sp_runtime::MultiSigner::from(pair.public()).encode()
    );
    let who = key.clone().into_account();
    assert_eq!(
      who,
      sp_runtime::MultiSigner::from(pair.public()).into_account()
    );
    assert!(ours.verify(b"msg", &who, ()));
    assert!(!ours.verify(b"other", &who, ()));
  }

  #[test]
  fn pq_with_included_key() {
    let pair = pq_alice();
    let who = pair.account_id();
    assert_eq!(MultiPublicKey::from(pair.public()).into_account(), who);
    let sig = MultiSignature::from(pair.sign_with_key(b"msg"));
    assert!(sig.is_post_quantum());
    assert!(!sig.needs_public_key());
    assert_eq!(sig.encode()[0], 200);
    assert!(sig.verify(b"msg", &who, ()));
    assert!(Verify::verify(&sig, &b"msg"[..], &who));
    assert!(!sig.verify(b"other", &who, ()));
    // The lookup is not consulted when the key is included.
    assert!(
      sig.verify(b"msg", &who, |_: &AccountId32| -> Option<MultiPublicKey> {
        panic!("lookup must not be called")
      })
    );
  }

  #[test]
  fn pq_without_key_needs_lookup() {
    let pair = pq_alice();
    let who = pair.account_id();
    let key = MultiPublicKey::from(pair.public());
    let sig = MultiSignature::from(pair.sign_without_key(b"msg"));
    assert!(sig.needs_public_key());
    assert_eq!(
      sig.encode().len(),
      1 + 1 + ml_dsa65::SIGNATURE_SERIALIZED_SIZE,
      "variant index + `None` + signature"
    );
    // No key: fails.
    assert!(!sig.verify(b"msg", &who, ()));
    assert!(!Verify::verify(&sig, &b"msg"[..], &who));
    // Key given directly, or by a lookup.
    assert!(sig.verify(b"msg", &who, Some(key.clone())));
    assert!(sig.verify(b"msg", &who, |a: &AccountId32| (a == &who)
      .then(|| key.clone())));
    // Wrong key (another PQ key, or a classical one): fails.
    let bob = ml_dsa65::Pair::from_string("//Bob", None).unwrap();
    assert!(!sig.verify(b"msg", &who, Some(MultiPublicKey::from(bob.public()))));
    let classical = sr25519::Pair::from_string("//Alice", None)
      .unwrap()
      .public();
    assert!(!sig.verify(b"msg", &who, Some(MultiPublicKey::from(classical))));
  }

  #[test]
  fn pq_signature_for_another_account_fails() {
    let pair = pq_alice();
    let bob = ml_dsa65::Pair::from_string("//Bob", None).unwrap();
    let sig = MultiSignature::from(pair.sign_with_key(b"msg"));
    assert!(!sig.verify(b"msg", &bob.account_id(), ()));
  }

  #[test]
  fn account_id_is_scheme_tagged() {
    let pair = pq_alice();
    let mut data = PQ_ACCOUNT_ID_DOMAIN.to_vec();
    data.push(200);
    data.extend_from_slice(pair.public().as_ref());
    assert_eq!(
      pair.account_id(),
      AccountId32::new(sp_core::hashing::blake2_256(&data))
    );
  }

  /// Regression values computed by this crate (not an external reference): changing them
  /// changes account ids and signature encodings.
  #[test]
  fn known_answers() {
    let alice = pq_alice();
    assert_eq!(
      hex::encode(alice.account_id()),
      "82b73fd35233d657a3113ce389f619f8bd7e5f8a787e3367c0cce5c688f4fb4f",
      "account id for ML-DSA-65 //Alice"
    );
    let sig = MultiSignature::from(alice.sign_with_key(b"kat"));
    assert_eq!(
      hex::encode(sp_core::hashing::blake2_256(&sig.encode())),
      "1e52c70c535d8801638136a643fe67928cd98739860b5f73d96c81a078361061",
      "encoded MultiSignature::MlDsa65"
    );
  }
}
