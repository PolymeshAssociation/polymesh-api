//! Polymesh signature types, shared by the Polymesh runtime and off-chain clients.
//!
//! [`MultiSignature`] / [`MultiPublicKey`] have the same SCALE encoding as
//! `sp_runtime::MultiSignature` / `sp_runtime::MultiSigner` for the classical variants
//! (codec indices 0-3), plus one variant per post-quantum scheme (codec index 200+).
//!
//! Post-quantum schemes: ML-DSA-65 and ML-DSA-87 (FIPS 204), FN-DSA-512 (draft FIPS 206), and
//! 2-of-2 [`hybrid`] keys (the account's classical key plus one post-quantum key, both
//! required).
//!
//! # Accounts
//!
//! - A **native** post-quantum account's id is [`pq_account_id`]: a hash of the scheme and the
//!   public key, with [`PQ_MARKER`] in bytes 16..24.  A classical signature is never accepted
//!   for a marked id: a classical ed25519/sr25519 account id *is* the public key, so without
//!   the marker anyone with a quantum computer could sign for a post-quantum account whose id
//!   happens to decode as a curve point.
//! - An **upgraded** classical account keeps its id and registers a post-quantum key: a single
//!   PQ key, or a [`HybridKey`] whose classical half is the account's own key.  Once
//!   registered, classical signatures for the account are rejected.  There are no native hybrid
//!   accounts.
//!
//! # Key lookup
//!
//! A post-quantum signature may leave out the signer's public key (it is large: 1,952 bytes
//! for ML-DSA-65).  The verifier then supplies the key through a [`PublicKeyLookup`]: the
//! runtime from its on-chain key registry, a client from a chain query or its own records.  An
//! upgraded account's key always comes from the lookup.  The types themselves don't depend on
//! any chain storage.
//!
//! # Signed message
//!
//! A post-quantum signature (single-key, or the PQ half of a hybrid) signs
//! [`pq_signed_message`]: a domain string, the signer's account id, whether the signature
//! includes its key, a hash of the key, then the payload.  So a signature is bound to one
//! account and one key, and nobody can add or strip the included key (which would change the
//! extrinsic hash and its length fee).  The FIPS 204/206 context is empty, which every
//! signer (HSMs and KMSs included) supports.  The classical half of a hybrid signs the plain
//! payload, so existing hardware wallets can produce it.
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

/// Domain string of single-key post-quantum signatures ([`pq_signed_message`]).
pub const PQ_TX_DOMAIN: &[u8] = b"substrate:pq-tx:";

/// Domain string of the post-quantum half of a hybrid signature ([`pq_signed_message`]).
pub const HYBRID_TX_DOMAIN: &[u8] = b"substrate:hybrid-tx:";

/// Domain string of the proof of possession that registers a post-quantum key for an
/// existing classical account ([`upgrade_message`]).
pub const UPGRADE_DOMAIN: &[u8] = b"substrate:pq-key-upgrade:";

/// Domain string of post-quantum key generation from a seed ([`PqSeed`]).
pub const PQ_SEED_DOMAIN: &[u8] = b"substrate:pq-seed:";

/// The length of a post-quantum key pair's seed.
pub const PQ_SEED_LEN: usize = 64;

/// The seed of a post-quantum key pair: 64 bytes.
///
/// `sp_core`'s `Pair::from_phrase` fills the seed from the 64-byte BIP-39 seed ("big seed"),
/// as long as the seed type has that length.  The classical key types take only its first 32
/// bytes, which are therefore the ed25519, sr25519 and ECDSA secrets of the same phrase.  A
/// post-quantum key generated from all 64 bytes ([`PqSeed::key_seed`]) stays secret when a
/// classical key of the same phrase is broken.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PqSeed(pub [u8; PQ_SEED_LEN]);

impl PqSeed {
  /// The 32-byte FIPS 204 / FIPS 206 key-generation seed of the scheme with crypto id `id`
  /// (its 4-byte `sp_core::crypto::CryptoTypeId`):
  /// `blake2_256(PQ_SEED_DOMAIN || id || seed)`.  Each scheme gets an independent key from one
  /// seed.  The same derivation as the upstream `sp_core::pq::Seed::key_seed`.
  pub fn key_seed(&self, id: [u8; 4]) -> [u8; 32] {
    let mut data = Vec::with_capacity(PQ_SEED_DOMAIN.len() + 4 + PQ_SEED_LEN);
    data.extend_from_slice(PQ_SEED_DOMAIN);
    data.extend_from_slice(&id);
    data.extend_from_slice(&self.0);
    sp_core::hashing::blake2_256(&data)
  }
}

impl Default for PqSeed {
  fn default() -> Self {
    Self([0u8; PQ_SEED_LEN])
  }
}

impl From<[u8; PQ_SEED_LEN]> for PqSeed {
  fn from(x: [u8; PQ_SEED_LEN]) -> Self {
    Self(x)
  }
}

impl AsRef<[u8]> for PqSeed {
  fn as_ref(&self) -> &[u8] {
    &self.0[..]
  }
}

impl AsMut<[u8]> for PqSeed {
  fn as_mut(&mut self) -> &mut [u8] {
    &mut self.0[..]
  }
}

impl core::fmt::Debug for PqSeed {
  fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
    f.write_str("PqSeed(..)")
  }
}

/// The hash a post-quantum signature commits to: `blake2_256(SCALE(MultiPublicKey))`, given the
/// key's codec index `tag` and its SCALE encoding (for single keys, the raw key bytes).
pub fn key_hash(tag: u8, encoded_key: &[u8]) -> [u8; 32] {
  let mut data = Vec::with_capacity(1 + encoded_key.len());
  data.push(tag);
  data.extend_from_slice(encoded_key);
  blake2_256(&data)
}

/// The message a post-quantum signature signs:
///
/// ```text
/// domain || account_id (32) || key_included (1: 0 or 1) || key_hash (32) || payload
/// ```
///
/// - `domain` is [`PQ_TX_DOMAIN`] (single-key signatures) or [`HYBRID_TX_DOMAIN`] (the PQ half
///   of a hybrid), so one never verifies as the other.
/// - The account id binds the signature to one account: an upgraded account's PQ key may also
///   have a native account of its own.
/// - `key_included` says whether the signature carries its public key, so nobody can strip
///   the key from, or add it to, a signed transaction.
/// - `key_hash` is [`key_hash`] of the signing key (for a hybrid, the whole [`HybridKey`], so
///   the PQ half also commits to the classical key).
/// - `payload` is what Substrate signs (call, extensions and implicit data, blake2-256 hashed
///   when longer than 256 bytes), or an off-chain message.
pub fn pq_signed_message(
  domain: &[u8],
  account: &AccountId32,
  key_included: bool,
  key_hash: &[u8; 32],
  payload: &[u8],
) -> Vec<u8> {
  let mut m = Vec::with_capacity(domain.len() + 32 + 1 + 32 + payload.len());
  m.extend_from_slice(domain);
  m.extend_from_slice(account.as_ref());
  m.push(key_included as u8);
  m.extend_from_slice(key_hash);
  m.extend_from_slice(payload);
  m
}

/// The message of the proof of possession that registers `key` for the classical `account`
/// (an in-place upgrade): `UPGRADE_DOMAIN || account_id || key_hash`.  Signed by the key's
/// post-quantum half; the classical key's consent is the registering transaction itself.
pub fn upgrade_message(account: &AccountId32, key: &MultiPublicKey) -> Vec<u8> {
  let encoded = key.encode();
  let mut m = Vec::with_capacity(UPGRADE_DOMAIN.len() + 64);
  m.extend_from_slice(UPGRADE_DOMAIN);
  m.extend_from_slice(account.as_ref());
  m.extend_from_slice(&blake2_256(&encoded));
  m
}

/// Signs payloads for an account with a post-quantum key (single-key or hybrid).
pub trait TxSigner {
  /// The key: what a native account id hashes, or what an upgraded account registers.
  fn signing_key(&self) -> MultiPublicKey;

  /// Sign `payload` for `account`.  `include_key` adds the public key to a single-key
  /// signature (hybrid signatures never carry it: their key is always registered).
  fn sign_for(&self, account: &AccountId32, payload: &[u8], include_key: bool) -> MultiSignature;

  /// The proof of possession for registering [`Self::signing_key`] for the classical
  /// `account` (see [`MultiPublicKey::verify_upgrade_proof`]).
  fn upgrade_proof(&self, account: &AccountId32) -> PqSignature;
}

/// The post-quantum signature schemes.
///
/// The value is the codec index of the scheme's variant in [`MultiSignature`] and
/// [`MultiPublicKey`], and the scheme tag in [`pq_account_id`].
/// Index 250 (the removed k-of-n threshold type) stays reserved.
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
  /// A 2-of-2 [`HybridKey`] (the account's classical key and one post-quantum key).  Only for
  /// upgraded classical accounts: no account id is derived from it.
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

/// The account id of a native post-quantum account:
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
/// - `()`: no lookup (only native accounts' signatures that include their key verify);
/// - `Option<MultiPublicKey>`: a key the caller already has;
/// - closures `Fn(&AccountId32) -> Option<MultiPublicKey>`, e.g. a storage read.
///
/// The lookup is called at most once per verification, and only when needed:
/// - a post-quantum signature without its key, for a native (marked) account;
/// - any post-quantum or hybrid signature for an unmarked (upgraded) account, whose key must
///   come from here;
/// - a classical signature for an unmarked account: if the account has a registered key, the
///   classical signature is rejected.
///
/// A key from the lookup must still be the signer's (a native account's key hashes to its id;
/// a hybrid key's classical half is the upgraded account's own key).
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
  /// A 2-of-2 hybrid signature (classical + post-quantum) for an upgraded account.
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
      Self::Hybrid(_) => true,
      _ => false,
    }
  }

  /// The public key included in a post-quantum signature.
  pub fn included_public_key(&self) -> Option<MultiPublicKey> {
    match self {
      Self::MlDsa65(s) => s.public.map(MultiPublicKey::from),
      Self::MlDsa87(s) => s.public.map(MultiPublicKey::from),
      Self::FnDsa512(s) => s.public.map(MultiPublicKey::from),
      // A hybrid key is always registered, never included.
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
  /// A 2-of-2 hybrid key (registered for an upgraded classical account).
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

  /// The post-quantum key: a single PQ key, or a hybrid key's PQ half.
  pub fn pq_key(&self) -> Option<PqPublicKey> {
    match self {
      Self::MlDsa65(p) => Some(PqPublicKey::MlDsa65(p.clone())),
      Self::MlDsa87(p) => Some(PqPublicKey::MlDsa87(p.clone())),
      Self::FnDsa512(p) => Some(PqPublicKey::FnDsa512(p.clone())),
      Self::Hybrid(k) => Some(k.pq.clone()),
      _ => None,
    }
  }

  /// Can this key be registered for `account` as an in-place upgrade?  A single PQ key always
  /// can; a hybrid key only if its classical half is `account`'s own key.  Marked (native) ids
  /// can't be upgraded.
  pub fn can_upgrade(&self, account: &AccountId32) -> bool {
    !is_pq_account_id(account)
      && match self {
        Self::MlDsa65(_) | Self::MlDsa87(_) | Self::FnDsa512(_) => true,
        Self::Hybrid(k) => &k.ec.account_id() == account,
        _ => false,
      }
  }

  /// Check the proof of possession for registering this key for the classical `account`: a
  /// signature by the key's post-quantum half over [`upgrade_message`].
  pub fn verify_upgrade_proof<V: PqVerifier + ?Sized>(
    &self,
    account: &AccountId32,
    proof: &PqSignature,
    verifier: &V,
  ) -> bool {
    match self.pq_key() {
      Some(pq) => pq.verify(proof, &upgrade_message(account, self), b"", verifier),
      None => false,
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
      // A hybrid key belongs to the account of its classical half.
      Self::Hybrid(key) => key.ec.account_id(),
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
    let sig = MultiSignature::from(
      alice
        .sign_for_with_rnd(&alice.account_id(), b"kat", true, [0; 32])
        .unwrap(),
    );
    assert_eq!(
      [
        hex::encode(alice.account_id()),
        hex::encode(sp_core::hashing::blake2_256(&sig.encode())),
      ],
      [
        // ML-DSA-65 //Alice: account id, blake2 of the encoded signature over "kat".
        "7949313babfa867e341afd5c7976e5539fb320216d81be7864c4f8247b6923da",
        "367c9cd3da34b580ba91d15f868a956313d6f16fe3dede06ad666c1dfd0d4913",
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
    let sig = MultiSignature::from(
      ml_dsa87::Pair::from_seed(&PqSeed([1; PQ_SEED_LEN])).sign_with_key(b"m"),
    );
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
    let md87_sig = md87
      .sign_for_with_rnd(&md87.account_id(), b"kat", true, [0; 32])
      .unwrap();
    let fn512_sig = fn512
      .sign_for_with_rnd(&fn512.account_id(), b"kat", true, [0; 32])
      .unwrap();
    let got = [
      hex::encode(md87.account_id()),
      sig(MultiSignature::from(md87_sig).encode()),
      hex::encode(fn512.account_id()),
      sig(MultiSignature::from(fn512_sig).encode()),
      hex::encode(hybrid.key().key_hash()),
      sig(hybrid.sign_with_rnd(b"kat", [0; 32]).pq.encode()),
    ];
    assert_eq!(
      got,
      [
        // ML-DSA-87 //Alice: account id, blake2 of the encoded signature over "kat".
        "ce6ecc1f1e1d034b571b1190da5b38f79fb320216d81be785540fd48b057d3ce",
        "c8bc2f63579d979341f92254fa41c1ff8a6179be19c1be623bcb51af8c19f440",
        // FN-DSA-512 //Alice: same.
        "c0d8a2855f2e4ec9dbe064e3eccc91c59fb320216d81be781873b203a652e2a2",
        "9c26eeca255cae42b9474b359ef1709776aa1f49f4b58ca9e56dcb537c5e2af5",
        // Hybrid (sr25519 //Alice, ML-DSA-65 //Alice): key hash, blake2 of the encoded PQ half
        // over "kat".
        "fa6613d089ef730f8cbce6f0168fb14196241de7634182b7a502903fc20fde8d",
        "c751d3e4f23a5e6db00512ec6ca646310a16903c7c3dcf8d1b831e941f67129a",
      ]
    );
  }
}

#[cfg(all(test, feature = "std"))]
mod upstream_vectors {
  use sp_core::Pair as _;

  /// The same keys as the upstream `sp_core::{ml_dsa65, ml_dsa87, fn_dsa512}` key pairs from
  /// the same SURI (blake2-256 of the public keys); the upstream tests check the same values.
  #[test]
  fn keys_match_upstream_sp_core() {
    let h = |b: &[u8]| hex::encode(sp_core::hashing::blake2_256(b));
    let got = [
      h(crate::ml_dsa65::Pair::from_string("//Alice", None).unwrap().public().as_ref()),
      h(crate::ml_dsa87::Pair::from_string("//Alice", None).unwrap().public().as_ref()),
      h(crate::fn_dsa512::Pair::from_string("//Alice", None).unwrap().public().as_ref()),
    ];
    assert_eq!(
      got,
      [
        "7498498f55adf535b36d576657f6fd81736741be420034c9c12698ec13ae4d94",
        "e32ee812da65422c60c9c8a067a89078b01416605220c15c1dfd65ab499b67cb",
        "caee565bf2ec32de7b81cfb8556af23d42e7ab1bd94f0aaf99b0f2048344f335",
      ]
    );
  }
}
