//! Polymesh signature types, shared by the Polymesh runtime and off-chain clients.
//!
//! [`MultiSignature`] / [`MultiPublicKey`] have the same SCALE encoding as
//! `sp_runtime::MultiSignature` / `sp_runtime::MultiSigner` for the classical variants
//! (codec indices 0-3), plus one variant per post-quantum scheme (codec index 200+).
//!
//! Post-quantum schemes: ML-DSA-65 and ML-DSA-87 (FIPS 204), FN-DSA-512 (draft FIPS 206), and
//! 2-of-2 [`hybrid`] keys (one classical plus one post-quantum key, both required).
//!
//! # Account ids
//!
//! Post-quantum and hybrid account ids carry [`PQ_MARKER`] in bytes 16..24 ([`pq_account_id`]).
//! A classical signature is never accepted for a marked id: a classical ed25519/sr25519 account
//! id *is* the public key, so without the marker anyone with a quantum computer could sign for
//! a post-quantum account whose id happens to decode as a curve point (review finding H1).
//!
//! # Key lookup and upgraded accounts
//!
//! A post-quantum signature may leave out the signer's public key (it is large: 1,952 bytes
//! for ML-DSA-65).  The verifier then supplies the key through a [`PublicKeyLookup`]: the
//! runtime from its on-chain key registry, a client from a chain query or its own records.
//! The same registry upgrades a classical account in place to a hybrid key: once the account
//! has a registered key, classical signatures for it are rejected.  The types themselves don't
//! depend on any chain storage.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::{boxed::Box, vec, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use sp_core::{
  crypto::{AccountId32, UncheckedFrom},
  ecdsa, ed25519, sr25519,
};
use sp_runtime::traits::{IdentifyAccount, Lazy, Verify};

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[macro_use]
mod macros;

pub mod fn_dsa512;
pub mod hybrid;
pub mod ml_dsa65;
pub mod ml_dsa87;

pub use hybrid::{
  EcPublicKey, EcSignature, EcSigner, HybridKey, HybridPair, HybridSignature, PqPublicKey,
  PqSignature, PqSigner,
};

/// The post-quantum signature schemes.
///
/// The value is the codec index of the scheme's variant in [`MultiSignature`] and
/// [`MultiPublicKey`], and the scheme tag in [`pq_account_id`].  Index 250 (the removed k-of-n
/// threshold type) stays reserved.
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
  /// ML-DSA-87 (FIPS 204).
  #[codec(index = 201)]
  MlDsa87 = 201,
  /// FN-DSA-512 (draft FIPS 206).
  #[codec(index = 202)]
  FnDsa512 = 202,
  // 203 is reserved for SLH-DSA-SHA2-128s.
  /// A 2-of-2 [`HybridKey`] (one classical and one post-quantum key).
  #[codec(index = 210)]
  Hybrid = 210,
}

impl PqScheme {
  /// The scheme tag (the codec index of its variant).
  pub const fn tag(self) -> u8 {
    self as u8
  }
}

/// A single-key signature algorithm: what one signature check runs.
///
/// The value is the algorithm's codec index in [`MultiSignature`] (and in the halves of a
/// [`HybridSignature`]), and selects its verify weight.  It is **not** the algorithm id of the
/// runtime-to-host ABI: `polymesh-crypto-host` has its own versioned ids, so a breaking change
/// to verification is a new host id while the codec index stays.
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
pub enum SchemeId {
  /// Ed25519.
  #[codec(index = 0)]
  Ed25519 = 0,
  /// Sr25519 (Schnorrkel).
  #[codec(index = 1)]
  Sr25519 = 1,
  /// ECDSA over secp256k1 (blake2-256 of the message).
  #[codec(index = 2)]
  Ecdsa = 2,
  /// ECDSA over secp256k1 with an Ethereum address (keccak-256 of the message).
  #[codec(index = 3)]
  Eth = 3,
  /// ML-DSA-65 (FIPS 204).
  #[codec(index = 200)]
  MlDsa65 = 200,
  /// ML-DSA-87 (FIPS 204).
  #[codec(index = 201)]
  MlDsa87 = 201,
  /// FN-DSA-512 (draft FIPS 206).
  #[codec(index = 202)]
  FnDsa512 = 202,
}

impl SchemeId {
  /// The algorithm id (the codec index).
  pub const fn id(self) -> u8 {
    self as u8
  }

  /// The scheme with algorithm id `id`.
  pub const fn from_id(id: u8) -> Option<Self> {
    Some(match id {
      0 => Self::Ed25519,
      1 => Self::Sr25519,
      2 => Self::Ecdsa,
      3 => Self::Eth,
      200 => Self::MlDsa65,
      201 => Self::MlDsa87,
      202 => Self::FnDsa512,
      _ => return None,
    })
  }

  /// Is this a post-quantum algorithm?
  pub const fn is_post_quantum(self) -> bool {
    self.id() >= 200
  }
}

/// Verify a post-quantum signature from raw bytes with this crate's pure-Rust code.
///
/// `ctx` is the FIPS 204 / FIPS 206 context (at most 255 bytes).  Returns `None` for a classical
/// scheme (verify those with `sp_core`/`sp_io`), else whether the signature is valid; wrong
/// lengths are invalid.  No message-length limit: the caller (the runtime) owns that.  Never
/// panics.
pub fn verify_pq_bytes(
  scheme: SchemeId,
  public: &[u8],
  message: &[u8],
  ctx: &[u8],
  signature: &[u8],
) -> Option<bool> {
  Some(match scheme {
    SchemeId::MlDsa65 => ml_dsa65::verify_bytes(public, message, ctx, signature),
    SchemeId::MlDsa87 => ml_dsa87::verify_bytes(public, message, ctx, signature),
    SchemeId::FnDsa512 => fn_dsa512::verify_bytes(public, message, ctx, signature),
    SchemeId::Ed25519 | SchemeId::Sr25519 | SchemeId::Ecdsa | SchemeId::Eth => return None,
  })
}

/// Domain-separation prefix for post-quantum account ids.
pub const PQ_ACCOUNT_ID_DOMAIN: &[u8] = b"substrate:pq-account";

/// The marker in bytes 16..24 of every post-quantum and hybrid account id:
/// `blake2_256("substrate:pq-account-marker")[0..8]`.
///
/// In the middle of the id, so it doesn't shorten what wallets show of an address (its start
/// and end).  Bytes 4..8 are not `0xEE`, so no Ethereum fallback id (`H160 || [0xEE; 12]`) can
/// carry it.
pub const PQ_MARKER: [u8; 8] = [0x9f, 0xb3, 0x20, 0x21, 0x6d, 0x81, 0xbe, 0x78];

/// The bytes of an account id that hold [`PQ_MARKER`].
pub const PQ_MARKER_RANGE: core::ops::Range<usize> = 16..24;

/// Does `account` carry [`PQ_MARKER`]?  Then no classical signature is accepted for it.
pub fn is_pq_account_id(account: &AccountId32) -> bool {
  let bytes: &[u8] = account.as_ref();
  bytes[PQ_MARKER_RANGE] == PQ_MARKER
}

/// The account id of a post-quantum (or hybrid) public key:
/// `h = blake2_256(PQ_ACCOUNT_ID_DOMAIN || scheme.tag() || public_key)`, then `h[16..24]` is
/// replaced by [`PQ_MARKER`] and the top bit of `h[31]` is set.
///
/// - The scheme tag keeps keys of different schemes from ever sharing an account id.
/// - The top bit of byte 31 is clear in every canonical Ristretto encoding, so no sr25519
///   public key can equal a marked id.
/// - About 191 hash bits remain.
pub fn pq_account_id(scheme: PqScheme, public: &[u8]) -> AccountId32 {
  let mut data = alloc::vec::Vec::with_capacity(PQ_ACCOUNT_ID_DOMAIN.len() + 1 + public.len());
  data.extend_from_slice(PQ_ACCOUNT_ID_DOMAIN);
  data.push(scheme.tag());
  data.extend_from_slice(public);
  let mut id = blake2_256(&data);
  id[PQ_MARKER_RANGE].copy_from_slice(&PQ_MARKER);
  id[31] |= 0x80;
  AccountId32::new(id)
}

/// Fresh signing randomness: the OS RNG under `std`, else `None`.
pub(crate) fn signing_rnd() -> Option<[u8; 32]> {
  #[cfg(feature = "std")]
  {
    use rand_core::RngCore;
    let mut rnd = [0u8; 32];
    rand_core::OsRng.fill_bytes(&mut rnd);
    Some(rnd)
  }
  #[cfg(not(feature = "std"))]
  {
    None
  }
}

#[cfg(feature = "sp-io")]
fn blake2_256(data: &[u8]) -> [u8; 32] {
  sp_io::hashing::blake2_256(data)
}

#[cfg(not(feature = "sp-io"))]
fn blake2_256(data: &[u8]) -> [u8; 32] {
  sp_core::hashing::blake2_256(data)
}

/// The signer's registered key: supplies a public key the signature doesn't include, and marks
/// an upgraded classical account.
///
/// Implemented for:
/// - `()`: no lookup (only signatures that include their key verify; no upgraded accounts);
/// - `Option<MultiPublicKey>`: a key the caller already has;
/// - closures `Fn(&AccountId32) -> Option<MultiPublicKey>`, e.g. a storage read.
///
/// The lookup is called at most once per verification, and only when needed:
/// - a post-quantum or hybrid signature without its key;
/// - a hybrid signature for an unmarked (upgraded) account, whose key must come from here;
/// - a classical signature for an unmarked account: if the account has a registered key, the
///   classical signature is rejected.
///
/// A key from the lookup must still be the signer's (it hashes to the id, or, for an upgraded
/// account, its EC key is the account's key).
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
/// The default method uses this crate's pure-Rust code ([`verify_pq_bytes`]).  The runtime
/// can override it, e.g. to run verification in the Polymesh worker or a host function,
/// falling back to the default.  Called only with a post-quantum `scheme`, a key of the right
/// length that has been checked against the signer's account id, a signature of the right
/// length, and the FIPS 204/206 context `ctx`.
pub trait PqVerifier {
  /// Verify a `scheme` signature.
  fn verify(
    &self,
    scheme: SchemeId,
    public: &[u8],
    message: &[u8],
    ctx: &[u8],
    signature: &[u8],
  ) -> bool {
    verify_pq_bytes(scheme, public, message, ctx, signature).unwrap_or(false)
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
  /// An ML-DSA-87 (FIPS 204) post-quantum signature, with or without the signer's public key.
  #[codec(index = 201)]
  MlDsa87(Box<ml_dsa87::SignatureWithKey>),
  /// An FN-DSA-512 (draft FIPS 206) post-quantum signature, with or without the signer's
  /// public key.
  #[codec(index = 202)]
  FnDsa512(Box<fn_dsa512::SignatureWithKey>),
  /// A 2-of-2 hybrid signature (classical + post-quantum), with or without the hybrid key.
  #[codec(index = 210)]
  Hybrid(Box<HybridSignature>),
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
      Self::MlDsa87(_) => Some(PqScheme::MlDsa87),
      Self::FnDsa512(_) => Some(PqScheme::FnDsa512),
      Self::Hybrid(_) => Some(PqScheme::Hybrid),
      _ => None,
    }
  }

  /// The signature checks verifying this signature runs, one entry per check (a hybrid
  /// signature has two).  Used to weigh verification.
  pub fn signature_schemes(&self) -> Vec<SchemeId> {
    match self {
      Self::Ed25519(_) => vec![SchemeId::Ed25519],
      Self::Sr25519(_) => vec![SchemeId::Sr25519],
      Self::Ecdsa(_) => vec![SchemeId::Ecdsa],
      Self::Eth(_) => vec![SchemeId::Eth],
      Self::MlDsa65(_) => vec![SchemeId::MlDsa65],
      Self::MlDsa87(_) => vec![SchemeId::MlDsa87],
      Self::FnDsa512(_) => vec![SchemeId::FnDsa512],
      Self::Hybrid(s) => s.signature_schemes().to_vec(),
    }
  }

  /// Does verifying this signature need the public key from a [`PublicKeyLookup`]?
  pub fn needs_public_key(&self) -> bool {
    match self {
      Self::MlDsa65(s) => s.public.is_none(),
      Self::MlDsa87(s) => s.public.is_none(),
      Self::FnDsa512(s) => s.public.is_none(),
      Self::Hybrid(s) => s.key.is_none(),
      _ => false,
    }
  }

  /// The public key included in a post-quantum signature.
  pub fn included_public_key(&self) -> Option<MultiPublicKey> {
    match self {
      Self::MlDsa65(s) => s.public.map(MultiPublicKey::from),
      Self::MlDsa87(s) => s.public.map(MultiPublicKey::from),
      Self::FnDsa512(s) => s.public.map(MultiPublicKey::from),
      Self::Hybrid(s) => s.key.clone().map(MultiPublicKey::from),
      _ => None,
    }
  }

  /// Verify `message` signed by `signer`, with the default post-quantum verifier.
  ///
  /// `keys` is the signer's registered key (see [`PublicKeyLookup`] for when it is asked).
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
      Self::MlDsa87(s) => s.verify_with(message, signer, keys, verifier),
      Self::FnDsa512(s) => s.verify_with(message, signer, keys, verifier),
      Self::Hybrid(s) => s.verify_with(message, signer, keys, verifier),
      classical => {
        // Never for a post-quantum or hybrid account (review finding H1), nor for a classical
        // account upgraded to a registered key.
        if is_pq_account_id(signer) || keys.lookup(signer).is_some() {
          return false;
        }
        match sp_runtime::MultiSignature::try_from(classical.clone()) {
          // Same checks as `sp_runtime::MultiSignature`.
          Ok(sig) => Verify::verify(&sig, message, signer),
          Err(_) => false,
        }
      }
    }
  }
}

/// Verifies only signatures that include their public key, and knows no upgraded accounts.
/// Use [`MultiSignature::verify`] with a [`PublicKeyLookup`] for those.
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
  /// An ML-DSA-87 public key.
  #[codec(index = 201)]
  MlDsa87(Box<ml_dsa87::Public>),
  /// An FN-DSA-512 public key.
  #[codec(index = 202)]
  FnDsa512(Box<fn_dsa512::Public>),
  /// A 2-of-2 hybrid key.
  #[codec(index = 210)]
  Hybrid(Box<HybridKey>),
}

impl MultiPublicKey {
  /// The post-quantum scheme, if any.
  pub fn pq_scheme(&self) -> Option<PqScheme> {
    match self {
      Self::MlDsa65(_) => Some(PqScheme::MlDsa65),
      Self::MlDsa87(_) => Some(PqScheme::MlDsa87),
      Self::FnDsa512(_) => Some(PqScheme::FnDsa512),
      Self::Hybrid(_) => Some(PqScheme::Hybrid),
      _ => None,
    }
  }

  /// Does this key contain a post-quantum key of a known family anyone can sign for (see
  /// [`ml_dsa65::Public::is_degenerate`])?  For key generation, registration and wallet key
  /// import; verification doesn't call it.
  pub fn is_degenerate(&self) -> bool {
    match self {
      Self::MlDsa65(p) => p.is_degenerate(),
      Self::MlDsa87(p) => p.is_degenerate(),
      Self::FnDsa512(p) => p.is_degenerate(),
      Self::Hybrid(k) => k.pq.is_degenerate(),
      _ => false,
    }
  }
}

impl IdentifyAccount for MultiPublicKey {
  type AccountId = AccountId32;

  fn into_account(self) -> AccountId32 {
    match self {
      Self::MlDsa65(public) => ml_dsa65::account_id(&public),
      Self::MlDsa87(public) => ml_dsa87::account_id(&public),
      Self::FnDsa512(public) => fn_dsa512::account_id(&public),
      Self::Hybrid(key) => key.account_id(),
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
  use sp_core::{crypto::Pair as _, ecdsa, ed25519, sr25519};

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
  fn account_id_is_scheme_tagged_and_marked() {
    let pair = pq_alice();
    let mut data = PQ_ACCOUNT_ID_DOMAIN.to_vec();
    data.push(200);
    data.extend_from_slice(pair.public().as_ref());
    let mut expected = sp_core::hashing::blake2_256(&data);
    expected[16..24].copy_from_slice(&PQ_MARKER);
    expected[31] |= 0x80;
    assert_eq!(pair.account_id(), AccountId32::new(expected));
    assert!(is_pq_account_id(&pair.account_id()));
  }

  #[test]
  fn marker_value() {
    let h = sp_core::hashing::blake2_256(b"substrate:pq-account-marker");
    assert_eq!(PQ_MARKER, h[..8]);
    assert!(PQ_MARKER[4..].iter().any(|b| *b != 0xEE));
  }

  /// Classical account ids are not marked (a match would be a 2^-64 accident); Ethereum
  /// fallback ids never are.
  #[test]
  fn classical_ids_are_not_marked() {
    for i in 0..64u32 {
      let s = alloc::format!("//key{i}");
      let ids = [
        MultiPublicKey::from(sr25519::Pair::from_string(&s, None).unwrap().public()).into_account(),
        MultiPublicKey::from(ed25519::Pair::from_string(&s, None).unwrap().public()).into_account(),
        MultiPublicKey::from(ecdsa::Pair::from_string(&s, None).unwrap().public()).into_account(),
      ];
      for id in ids {
        assert!(!is_pq_account_id(&id));
      }
    }
    let mut eth = [0xEEu8; 32];
    eth[..20].copy_from_slice(&[0x9f; 20]);
    assert!(!is_pq_account_id(&AccountId32::new(eth)));
  }

  /// A classical signature is rejected once the account has a registered key (an upgraded
  /// account), and for any marked id.
  #[test]
  fn classical_signature_rejected_for_registered_account() {
    let pair = sr25519::Pair::from_string("//Alice", None).unwrap();
    let who = MultiPublicKey::from(pair.public()).into_account();
    let sig = MultiSignature::from(pair.sign(b"msg"));
    assert!(sig.verify(b"msg", &who, ()));
    let registered = MultiPublicKey::from(pq_alice().public());
    assert!(!sig.verify(b"msg", &who, Some(registered)));
    // Only asked when needed: a PQ signature with its key never consults it.
    let pq = MultiSignature::from(pq_alice().sign_with_key(b"msg"));
    assert!(pq.verify(
      b"msg",
      &pq_alice().account_id(),
      |_: &AccountId32| -> Option<MultiPublicKey> { panic!("lookup must not be called") }
    ));
  }

  /// Regression values computed by this crate (not an external reference): changing them
  /// changes account ids and signature encodings.  Signatures use fixed randomness.
  #[test]
  fn known_answers() {
    let alice = pq_alice();
    let sig = MultiSignature::from(ml_dsa65::SignatureWithKey {
      public: Some(alice.public()),
      signature: alice
        .sign_raw_with_rnd(b"kat", ml_dsa65::CONTEXT, [0; 32])
        .unwrap(),
    });
    assert_eq!(
      [
        hex::encode(alice.account_id()),
        hex::encode(sp_core::hashing::blake2_256(&sig.encode())),
      ],
      [
        // ML-DSA-65 //Alice: account id, blake2 of the encoded signature over "kat".
        "170c0764e9b95b56f6b189cc97c2eec89fb320216d81be782bdf85b19e3307f9",
        "1e52c70c535d8801638136a643fe67928cd98739860b5f73d96c81a078361061",
      ]
    );
  }

  #[test]
  fn new_schemes_roundtrip() {
    let md87 = ml_dsa87::Pair::from_string("//Alice", None).unwrap();
    let fn512 = fn_dsa512::Pair::from_string("//Alice", None).unwrap();
    for (sig, who, key, tag) in [
      (
        MultiSignature::from(md87.sign_with_key(b"msg")),
        md87.account_id(),
        MultiPublicKey::from(md87.public()),
        201u8,
      ),
      (
        MultiSignature::from(fn512.sign_with_key(b"msg")),
        fn512.account_id(),
        MultiPublicKey::from(fn512.public()),
        202,
      ),
    ] {
      assert_eq!(sig.encode()[0], tag);
      assert_eq!(key.encode()[0], tag);
      assert_eq!(key.clone().into_account(), who);
      assert_eq!(sig.included_public_key(), Some(key));
      assert!(sig.verify(b"msg", &who, ()));
      assert!(!sig.verify(b"other", &who, ()));
      let decoded = MultiSignature::decode(&mut &sig.encode()[..]).unwrap();
      assert_eq!(decoded, sig);
    }
    // The same seed gives a different account under each scheme.
    let md65 = pq_alice();
    assert_ne!(md65.account_id(), md87.account_id());
    assert_ne!(md65.account_id(), fn512.account_id());
    // A key of the wrong scheme from a lookup is rejected.
    let bare = MultiSignature::from(md87.sign_without_key(b"msg"));
    assert!(!bare.verify(
      b"msg",
      &md87.account_id(),
      Some(MultiPublicKey::from(fn512.public()))
    ));
    assert!(bare.verify(
      b"msg",
      &md87.account_id(),
      Some(MultiPublicKey::from(md87.public()))
    ));
  }

  #[test]
  fn scheme_ids_match_codec_indices() {
    for id in 0..=255u8 {
      if let Some(s) = SchemeId::from_id(id) {
        assert_eq!(s.id(), id);
        assert_eq!(s.encode(), vec![id]);
        assert_eq!(s.is_post_quantum(), id >= 200);
      }
    }
    assert_eq!(PqScheme::MlDsa87.tag(), SchemeId::MlDsa87.id());
    assert_eq!(PqScheme::FnDsa512.tag(), SchemeId::FnDsa512.id());
    let sig = MultiSignature::from(ml_dsa87::Pair::from_seed(&[1; 32]).sign_with_key(b"m"));
    assert_eq!(sig.signature_schemes(), vec![SchemeId::MlDsa87]);
  }

  /// Regression values computed by this crate (not an external reference).
  #[test]
  fn known_answers_new_schemes() {
    let md87 = ml_dsa87::Pair::from_string("//Alice", None).unwrap();
    let fn512 = fn_dsa512::Pair::from_string("//Alice", None).unwrap();
    let hybrid = HybridPair::new(
      alloc::sync::Arc::new(sr25519::Pair::from_string("//Alice", None).unwrap()),
      alloc::sync::Arc::new(ml_dsa65::Pair::from_string("//Alice", None).unwrap()),
    );
    let sig = |raw: Vec<u8>| hex::encode(sp_core::hashing::blake2_256(&raw));
    let md87_sig = ml_dsa87::SignatureWithKey {
      public: Some(md87.public()),
      signature: md87
        .sign_raw_with_rnd(b"kat", ml_dsa87::CONTEXT, [0; 32])
        .unwrap(),
    };
    let fn512_sig = fn_dsa512::SignatureWithKey {
      public: Some(fn512.public()),
      signature: fn512
        .sign_raw_with_rnd(b"kat", fn_dsa512::CONTEXT, [0; 32])
        .unwrap(),
    };
    let got = [
      hex::encode(md87.account_id()),
      sig(MultiSignature::from(md87_sig).encode()),
      hex::encode(fn512.account_id()),
      sig(MultiSignature::from(fn512_sig).encode()),
      hex::encode(hybrid.account_id()),
    ];
    assert_eq!(
      got,
      [
        // ML-DSA-87 //Alice: account id, blake2 of the encoded signature over "kat".
        "4652c2e00976ee7d6abdaf7c190f84ef9fb320216d81be78d0884871adccc389",
        "05806024067d2fc02162eb187fc993ee3145c54bde53c81c44539144f29ad7a9",
        // FN-DSA-512 //Alice: same.
        "32662defb2384bc3d87d00025faf8afc9fb320216d81be78c4cce08cb20555ea",
        "a3c11071148691302d9e7aa92d689b65df77de50208f12708b308333ec84c777",
        // Hybrid (sr25519 //Alice, ML-DSA-65 //Alice) account id.
        "00be161be61187c1689f8959686045579fb320216d81be789edaadd9b2510ae6",
      ]
    );
  }
}
