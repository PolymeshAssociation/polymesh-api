//! Code shared by the single-key post-quantum scheme modules.

/// Fixed-size byte newtype.  The SCALE encoding is the raw bytes, with no length prefix (the
/// same as `sp_core`'s `PublicBytes` / `SignatureBytes`).
macro_rules! crypto_bytes {
  ($(#[$attr:meta])* $name:ident, $len:expr) => {
    $(#[$attr])*
    #[derive(
      Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, codec::Encode, codec::Decode,
      codec::DecodeWithMemTracking, codec::MaxEncodedLen,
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

    impl sp_core::crypto::ByteArray for $name {
      const LEN: usize = $len;
    }

    impl sp_core::crypto::CryptoType for $name {
      type Pair = Pair;
    }

    #[cfg(feature = "serde")]
    impl serde::Serialize for $name {
      fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        impl_serde::serialize::serialize(&self.0[..], s)
      }
    }

    #[cfg(feature = "serde")]
    impl<'de> serde::Deserialize<'de> for $name {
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

/// The backend functions of an ML-DSA parameter set, on `libcrux-ml-dsa`
/// (see [`impl_pq_scheme`] for what they must provide).  `k` is the number of `t1` polynomials.
macro_rules! impl_ml_dsa_backend {
  ($backend:ident, $vk:ident, $sig:ident, $sk:ident, k: $k:expr) => {
    /// Length of `rho` at the start of an encoded public key; the rest is `t1`.
    const RHO_SIZE: usize = 32;

    /// Number of `t1` polynomials.
    const K: usize = $k;

    /// FIPS 204 context string of every signature this crate makes (pure mode): empty, which
    /// every signer supports.  Domain separation is in the signed message
    /// ([`crate::pq_signed_message`]).
    pub const CONTEXT: &[u8] = b"";

    /// The expanded signing key.
    #[derive(Clone)]
    struct SecretKey($backend::$sk);

    /// A key for which signatures can be made without the secret: too few coefficients of
    /// `u = 2^d * t1 mod± q` lie outside `[-gamma2, gamma2]` (Quantus-style count; an honest key
    /// has about 15/16 of them outside).  Covers `t1 = 0`, every `t1` coefficient in
    /// `{0, 1023}` (e.g. a key buffer of `0xFF` bytes) and sparse `t1`.
    ///
    /// Not a security boundary: a key whose secret is public is just as forgeable and can't be
    /// detected.  It catches some wallet and serialization bugs.
    fn backend_is_degenerate(public: &Public) -> bool {
      const Q: i64 = 8_380_417;
      const D: u32 = 13;
      const GAMMA2: i64 = (Q - 1) / 32;
      let t1 = &public.0[RHO_SIZE..];
      let mut outside = 0usize;
      // `t1` is packed 10 bits per coefficient, little-endian: 4 coefficients per 5 bytes.
      for chunk in t1.chunks_exact(5) {
        let bits = chunk
          .iter()
          .enumerate()
          .fold(0u64, |acc, (i, b)| acc | (u64::from(*b) << (8 * i)));
        for j in 0..4 {
          let t = ((bits >> (10 * j)) & 0x3ff) as i64;
          let mut u = (t << D) % Q;
          if u > Q / 2 {
            u -= Q;
          }
          if u.abs() > GAMMA2 {
            outside += 1;
          }
        }
      }
      outside < K * 256 / 4
    }

    fn backend_verify(public: &Public, message: &[u8], ctx: &[u8], signature: &Signature) -> bool {
      let vk = $backend::$vk::new(public.0);
      let sig = $backend::$sig::new(signature.0);
      $backend::verify(&vk, message, ctx, &sig).is_ok()
    }

    /// FIPS 204 `ML-DSA.KeyGen_internal(ξ)`.
    fn backend_keygen(xi: &[u8; 32]) -> (SecretKey, Public) {
      let kp = $backend::generate_key_pair(*xi);
      (
        SecretKey(kp.signing_key),
        Public::from_raw(*kp.verification_key.as_ref()),
      )
    }

    /// FIPS 204 `ML-DSA.Sign` with randomness `rnd` (hedged when `rnd` is fresh).  `None` if
    /// libcrux's bounded rejection-sampling loop gives up (probability at most 2^-256); the
    /// caller retries with new randomness.
    fn backend_sign(
      secret: &SecretKey,
      message: &[u8],
      ctx: &[u8],
      rnd: [u8; 32],
    ) -> Option<Signature> {
      $backend::sign(&secret.0, message, ctx, rnd)
        .ok()
        .map(|sig| Signature::from_raw(*sig.as_ref()))
    }

    /// Signing randomness without an OS RNG: FIPS 204's deterministic variant (`rnd = 0^32`).
    #[allow(dead_code)]
    fn backend_fallback_rnd(_xi: &[u8; 32], _ctx: &[u8], _message: &[u8]) -> [u8; 32] {
      [0u8; 32]
    }
  };
}

/// The items every single-key post-quantum scheme module has.
///
/// The module must define, before invoking this macro:
/// - `PUBLIC_KEY_SERIALIZED_SIZE`, `SIGNATURE_SERIALIZED_SIZE`, `CONTEXT` (the transaction
///   context);
/// - `fn backend_verify(public: &Public, message: &[u8], ctx: &[u8], signature: &Signature) -> bool`
///   (must never panic);
/// - `fn backend_is_degenerate(public: &Public) -> bool` (key generation and key import only,
///   never verification);
/// - `struct SecretKey` (`Clone`), `fn backend_keygen(xi: &[u8; 32]) -> (SecretKey, Public)`
///   (`xi` is the 32-byte key-generation seed, [`crate::PqSeed::key_seed`]),
///   `fn backend_sign(secret: &SecretKey, message: &[u8], ctx: &[u8], rnd: [u8; 32]) -> Option<Signature>`
///   and `fn backend_fallback_rnd(xi: &[u8; 32], ctx: &[u8], message: &[u8]) -> [u8; 32]`
///   (signing randomness when there is no OS RNG).
///
/// The optional `sign_cfg` predicate limits the signing items (`Pair::sign_raw` and the methods
/// using it) to the targets where `backend_sign` exists.
///
/// `$variant` names the scheme in [`crate::PqScheme`], [`crate::SchemeId`],
/// [`crate::MultiSignature`], [`crate::MultiPublicKey`], [`crate::PqPublicKey`] and
/// [`crate::PqSignature`].
macro_rules! impl_pq_scheme {
  (
    variant: $variant:ident,
    name: $name:literal,
    crypto_id: $crypto_id:literal,
    hdkd: $hdkd:literal
    $(, sign_cfg: $sign_cfg:meta)? $(,)?
  ) => {
    use alloc::{boxed::Box, vec::Vec};
    use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
    use sp_core::crypto::{
      AccountId32, CryptoType, CryptoTypeId, Derive, DeriveError, DeriveJunction,
      Pair as TraitPair, SecretStringError,
    };

    #[cfg(feature = "serde")]
    use serde::{Deserialize, Serialize};

    use crate::{MultiPublicKey, PqScheme, PqVerifier, PublicKeyLookup, SchemeId};

    /// An identifier used to match public keys against keys of this scheme.
    pub const CRYPTO_ID: CryptoTypeId = CryptoTypeId(*$crypto_id);

    /// The scheme of this module.
    pub const SCHEME: SchemeId = SchemeId::$variant;

    /// The 64-byte seed the key pair is generated from (see [`crate::PqSeed`]).
    pub type Seed = crate::PqSeed;

    crypto_bytes!(
      #[doc = concat!("A ", $name, " public key.")]
      Public,
      PUBLIC_KEY_SERIALIZED_SIZE
    );

    crypto_bytes!(
      #[doc = concat!("A ", $name, " signature.")]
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

      /// Does this key belong to a known family of keys that anyone can sign for?
      ///
      /// For key generation and for wallets importing a raw public key.  Verification does
      /// **not** call it: it is not a security boundary (a key whose secret is public is just
      /// as forgeable and can't be detected), only a check against some wallet bugs.
      pub fn is_degenerate(&self) -> bool {
        backend_is_degenerate(self)
      }
    }

    #[doc = concat!("A ", $name, " signature, with or without the signer's public key.")]
    ///
    /// Without the key the verifier must get it some other way (see [`PublicKeyLookup`]).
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
      pub fn verify<L: PublicKeyLookup>(
        &self,
        message: &[u8],
        signer: &AccountId32,
        keys: L,
      ) -> bool {
        self.verify_with(message, signer, keys, &crate::DefaultPqVerifier)
      }

      /// Like [`Self::verify`], with a chosen verifier.
      ///
      /// Finds the key: for a native (marked) account, the included key or else the lookup's,
      /// which must hash to `signer`; for an upgraded classical account, the lookup's (an
      /// included key must equal it).  Then verifies the signature over
      /// [`crate::pq_signed_message`].
      pub fn verify_with<L: PublicKeyLookup, V: PqVerifier + ?Sized>(
        &self,
        message: &[u8],
        signer: &AccountId32,
        keys: L,
        verifier: &V,
      ) -> bool {
        let looked_up: Box<Public>;
        let public = if crate::is_pq_account_id(signer) {
          let public = match &self.public {
            Some(public) => public,
            None => match keys.lookup(signer) {
              Some(MultiPublicKey::$variant(public)) => {
                looked_up = public;
                &*looked_up
              }
              _ => return false,
            },
          };
          if &account_id(public) != signer {
            return false;
          }
          public
        } else {
          // An upgraded classical account: only its registered key counts.
          match keys.lookup(signer) {
            Some(MultiPublicKey::$variant(public)) => {
              if self.public.is_some_and(|p| p != *public) {
                return false;
              }
              looked_up = public;
              &*looked_up
            }
            _ => return false,
          }
        };
        let m = signed_message(signer, self.public.is_some(), public, message);
        verifier.verify(SCHEME, public.as_ref(), &m, CONTEXT, self.signature.as_ref())
      }
    }

    /// The message a signature by `public` for `account` signs ([`crate::pq_signed_message`]
    /// with [`crate::PQ_TX_DOMAIN`]).
    pub fn signed_message(
      account: &AccountId32,
      key_included: bool,
      public: &Public,
      payload: &[u8],
    ) -> Vec<u8> {
      let hash = crate::key_hash(PqScheme::$variant.tag(), public.as_ref());
      crate::pq_signed_message(crate::PQ_TX_DOMAIN, account, key_included, &hash, payload)
    }

    /// The 32-byte account id for a public key of this scheme.
    pub fn account_id(public: &Public) -> AccountId32 {
      crate::pq_account_id(PqScheme::$variant, public.as_ref())
    }

    /// Verify a signature with the transaction context [`CONTEXT`] (pure Rust).  Never
    /// panics: malformed values return `false`.
    pub fn verify(signature: &Signature, message: &[u8], public: &Public) -> bool {
      backend_verify(public, message, CONTEXT, signature)
    }

    /// Verify a signature made with context `ctx` (at most 255 bytes).
    pub fn verify_with_context(
      signature: &Signature,
      message: &[u8],
      ctx: &[u8],
      public: &Public,
    ) -> bool {
      ctx.len() <= 255 && backend_verify(public, message, ctx, signature)
    }

    /// Like [`verify_with_context`], for raw bytes of any length (wrong lengths return `false`).
    pub fn verify_bytes(public: &[u8], message: &[u8], ctx: &[u8], signature: &[u8]) -> bool {
      match (Public::try_from(public), Signature::try_from(signature)) {
        (Ok(public), Ok(signature)) => verify_with_context(&signature, message, ctx, &public),
        _ => false,
      }
    }

    #[doc = concat!("A ", $name, " key pair.")]
    #[derive(Clone)]
    pub struct Pair {
      seed: Seed,
      #[cfg_attr(not(all($($sign_cfg)?)), allow(dead_code))]
      key_seed: [u8; 32],
      public: Public,
      #[cfg_attr(not(all($($sign_cfg)?)), allow(dead_code))]
      secret: SecretKey,
    }

    /// Derive a single hard junction (hash-only, as for ed25519, but over the whole 64-byte
    /// seed).
    fn derive_hard_junction(secret_seed: &Seed, cc: &[u8; 32]) -> Seed {
      crate::PqSeed(($hdkd, &secret_seed.0, cc).using_encoded(sp_core::hashing::blake2_512))
    }

    impl TraitPair for Pair {
      type Public = Public;
      type Seed = Seed;
      type Signature = Signature;
      type ProofOfPossession = Signature;

      fn from_seed_slice(seed_slice: &[u8]) -> Result<Pair, SecretStringError> {
        let seed = crate::PqSeed(
          seed_slice
            .try_into()
            .map_err(|_| SecretStringError::InvalidSeedLength)?,
        );
        let key_seed = seed.key_seed(*$crypto_id);
        let (secret, public) = backend_keygen(&key_seed);
        // Honest key generation practically never produces one; this catches bugs.
        if backend_is_degenerate(&public) {
          return Err(SecretStringError::InvalidSeed);
        }
        Ok(Pair {
          seed,
          key_seed,
          public,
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
      $(#[cfg($sign_cfg)])?
      fn sign(&self, message: &[u8]) -> Signature {
        self.sign_raw(message)
      }

      fn verify<M: AsRef<[u8]>>(sig: &Signature, message: M, public: &Public) -> bool {
        verify(sig, message.as_ref(), public)
      }

      fn to_raw_vec(&self) -> Vec<u8> {
        self.seed.0.to_vec()
      }
    }

    impl Pair {
      /// Sign `message` with the transaction context [`CONTEXT`].
      ///
      /// Hedged/randomized with fresh randomness from the OS RNG under `std`; without one, the
      /// scheme's deterministic fallback.
      $(#[cfg($sign_cfg)])?
      pub fn sign_raw(&self, message: &[u8]) -> Signature {
        self.sign_with_context(message, CONTEXT)
      }

      /// Sign `message` with context `ctx` (at most 255 bytes), randomized as [`Self::sign_raw`].
      $(#[cfg($sign_cfg)])?
      pub fn sign_with_context(&self, message: &[u8], ctx: &[u8]) -> Signature {
        assert!(ctx.len() <= 255, "context longer than 255 bytes");
        loop {
          let rnd = crate::signing_rnd()
            .unwrap_or_else(|| backend_fallback_rnd(&self.key_seed, ctx, message));
          if let Some(sig) = backend_sign(&self.secret, message, ctx, rnd) {
            return sig;
          }
          // No OS RNG and the fallback failed: there is no new randomness to retry with.
          #[cfg(not(feature = "std"))]
          panic!("signing failed and no fresh randomness is available");
        }
      }

      /// Sign with caller-chosen randomness.  **Known-answer tests only:** production signing
      /// must use fresh randomness ([`Self::sign_with_context`]).
      #[cfg(any(test, feature = "kat"))]
      $(#[cfg($sign_cfg)])?
      pub fn sign_raw_with_rnd(&self, message: &[u8], ctx: &[u8], rnd: [u8; 32]) -> Option<Signature> {
        backend_sign(&self.secret, message, ctx, rnd)
      }

      /// Get the seed for this key.
      pub fn seed(&self) -> Seed {
        self.seed
      }

      /// The account id for this key pair.
      pub fn account_id(&self) -> AccountId32 {
        account_id(&self.public)
      }

      /// Sign `payload` for `account` (the native account, or a classical account this key
      /// is registered for), with or without the public key.
      $(#[cfg($sign_cfg)])?
      pub fn sign_for(
        &self,
        account: &AccountId32,
        payload: &[u8],
        include_key: bool,
      ) -> SignatureWithKey {
        let m = signed_message(account, include_key, &self.public, payload);
        SignatureWithKey {
          public: include_key.then_some(self.public),
          signature: self.sign_raw(&m),
        }
      }

      /// [`Self::sign_for`] with fixed randomness (known-answer tests only).
      #[cfg(any(test, feature = "kat"))]
      $(#[cfg($sign_cfg)])?
      pub fn sign_for_with_rnd(
        &self,
        account: &AccountId32,
        payload: &[u8],
        include_key: bool,
        rnd: [u8; 32],
      ) -> Option<SignatureWithKey> {
        let m = signed_message(account, include_key, &self.public, payload);
        Some(SignatureWithKey {
          public: include_key.then_some(self.public),
          signature: self.sign_raw_with_rnd(&m, CONTEXT, rnd)?,
        })
      }

      /// Sign `payload` for the native account, including the public key.
      $(#[cfg($sign_cfg)])?
      pub fn sign_with_key(&self, payload: &[u8]) -> SignatureWithKey {
        self.sign_for(&self.account_id(), payload, true)
      }

      /// Sign `payload` for the native account without the public key: the verifier must
      /// already know it.
      $(#[cfg($sign_cfg)])?
      pub fn sign_without_key(&self, payload: &[u8]) -> SignatureWithKey {
        self.sign_for(&self.account_id(), payload, false)
      }

      /// The proof of possession for registering this key for the classical `account`.
      $(#[cfg($sign_cfg)])?
      pub fn upgrade_proof(&self, account: &AccountId32) -> crate::PqSignature {
        let m = crate::upgrade_message(account, &MultiPublicKey::from(self.public));
        self.sign_raw(&m).into()
      }
    }

    $(#[cfg($sign_cfg)])?
    impl crate::TxSigner for Pair {
      fn signing_key(&self) -> MultiPublicKey {
        self.public.into()
      }

      fn sign_for(
        &self,
        account: &AccountId32,
        payload: &[u8],
        include_key: bool,
      ) -> crate::MultiSignature {
        Pair::sign_for(self, account, payload, include_key).into()
      }

      fn upgrade_proof(&self, account: &AccountId32) -> crate::PqSignature {
        Pair::upgrade_proof(self, account)
      }
    }

    impl CryptoType for Pair {
      type Pair = Pair;
    }

    impl sp_core::proof_of_possession::NonAggregatable for Pair {}

    impl From<Public> for MultiPublicKey {
      fn from(x: Public) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    impl From<SignatureWithKey> for crate::MultiSignature {
      fn from(x: SignatureWithKey) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    impl From<Public> for crate::PqPublicKey {
      fn from(x: Public) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    impl From<Signature> for crate::PqSignature {
      fn from(x: Signature) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    $(#[cfg($sign_cfg)])?
    impl crate::hybrid::PqSigner for Pair {
      fn pq_public(&self) -> crate::PqPublicKey {
        self.public.into()
      }

      fn pq_sign(&self, message: &[u8], ctx: &[u8]) -> crate::PqSignature {
        self.sign_with_context(message, ctx).into()
      }

      #[cfg(any(test, feature = "kat"))]
      fn pq_sign_with_rnd(&self, message: &[u8], ctx: &[u8], rnd: [u8; 32]) -> crate::PqSignature {
        self
          .sign_raw_with_rnd(message, ctx, rnd)
          .expect("known-answer randomness signs")
          .into()
      }
    }
  };
}

/// Tests every single-key scheme module gets.
#[cfg(all(test, feature = "std"))]
macro_rules! pq_scheme_tests {
  () => {
    mod scheme_tests {
      use super::*;
      use sp_core::crypto::DEV_PHRASE;

      fn seed(b: u8) -> Seed {
        crate::PqSeed([b; crate::PQ_SEED_LEN])
      }

      #[test]
      fn sign_verify_roundtrip() {
        let pair = Pair::from_seed(&seed(7));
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
        // The raw signature is over the bound message, not the bare payload.
        let m = signed_message(&who, true, &pair.public(), b"polymesh pq poc");
        assert!(verify_bytes(
          pair.public().as_ref(),
          &m,
          CONTEXT,
          s.signature.as_ref()
        ));
        assert!(!verify_bytes(
          pair.public().as_ref(),
          b"polymesh pq poc",
          CONTEXT,
          s.signature.as_ref()
        ));
        assert!(!verify_bytes(
          &pair.public().as_ref()[1..],
          &m,
          CONTEXT,
          s.signature.as_ref()
        ));
      }

      /// The signature commits to whether it carries its key: adding or stripping the key
      /// breaks it, even when the verifier knows the key.
      #[test]
      fn included_key_cannot_be_added_or_stripped() {
        let pair = Pair::from_seed(&seed(7));
        let who = pair.account_id();
        let key = Some(MultiPublicKey::from(pair.public()));
        let with = pair.sign_with_key(b"m");
        let without = pair.sign_without_key(b"m");
        assert!(with.verify(b"m", &who, key.clone()));
        assert!(without.verify(b"m", &who, key.clone()));
        let mut stripped = with.clone();
        stripped.public = None;
        assert!(!stripped.verify(b"m", &who, key.clone()));
        let mut added = without.clone();
        added.public = Some(pair.public());
        assert!(!added.verify(b"m", &who, key));
      }

      /// An upgraded classical account: the key must be registered (an included key must
      /// equal it), and a signature for one account fails for another, including the key's
      /// own native account.
      #[test]
      fn upgraded_account() {
        let pair = Pair::from_seed(&seed(7));
        let classical = AccountId32::new([3; 32]);
        assert!(!crate::is_pq_account_id(&classical));
        let key = MultiPublicKey::from(pair.public());
        let sig = pair.sign_for(&classical, b"m", false);
        assert!(!sig.verify(b"m", &classical, ()));
        assert!(sig.verify(b"m", &classical, Some(key.clone())));
        assert!(!sig.verify(b"m", &pair.account_id(), Some(key.clone())));
        let with = pair.sign_for(&classical, b"m", true);
        assert!(!with.verify(b"m", &classical, ()));
        assert!(with.verify(b"m", &classical, Some(key.clone())));
        let other = Pair::from_seed(&seed(8));
        let wrong = other.sign_for(&classical, b"m", true);
        assert!(!wrong.verify(b"m", &classical, Some(key.clone())));
        // The native signature doesn't verify for the upgraded account.
        assert!(!pair
          .sign_with_key(b"m")
          .verify(b"m", &classical, Some(key.clone())));
        // Upgrade proof.
        let proof = pair.upgrade_proof(&classical);
        let v = &crate::DefaultPqVerifier;
        assert!(key.can_upgrade(&classical));
        assert!(key.verify_upgrade_proof(&classical, &proof, v));
        assert!(!key.verify_upgrade_proof(&AccountId32::new([4; 32]), &proof, v));
        assert!(!key.can_upgrade(&pair.account_id()));
      }

      /// The 64-byte seed: the key depends on all of it, so the first 32 bytes (the classical
      /// keys' secret for the same phrase) don't determine it.
      #[test]
      fn key_depends_on_whole_seed() {
        let a = Pair::from_seed(&seed(7));
        let mut s = seed(7);
        s.0[63] ^= 1;
        assert_ne!(Pair::from_seed(&s).public(), a.public());
        assert!(Pair::from_seed_slice(&[7u8; 32]).is_err());
        // `from_phrase` uses the whole 64-byte BIP-39 seed.
        let (p, phrase_seed) = Pair::from_phrase(DEV_PHRASE, None).unwrap();
        assert_eq!(phrase_seed.0.len(), 64);
        assert_eq!(Pair::from_seed(&phrase_seed).public(), p.public());
      }

      #[test]
      fn signing_is_randomized_and_kat_signing_is_deterministic() {
        let pair = Pair::from_seed(&seed(7));
        assert_eq!(Pair::from_seed(&seed(7)).public(), pair.public());
        // Fresh randomness: two signatures of one message differ, and both verify.
        let (a, b) = (pair.sign_raw(b"m"), pair.sign_raw(b"m"));
        assert_ne!(a, b);
        assert!(verify(&a, b"m", &pair.public()) && verify(&b, b"m", &pair.public()));
        // Fixed randomness (known-answer tests only): deterministic.
        let k1 = pair.sign_raw_with_rnd(b"m", CONTEXT, [3; 32]).unwrap();
        let k2 = pair.sign_raw_with_rnd(b"m", CONTEXT, [3; 32]).unwrap();
        assert_eq!(k1, k2);
        assert!(verify(&k1, b"m", &pair.public()));
      }

      #[test]
      fn context_separates_signatures() {
        let pair = Pair::from_seed(&seed(8));
        let sig = pair.sign_with_context(b"m", b"ctx-a");
        assert!(verify_with_context(&sig, b"m", b"ctx-a", &pair.public()));
        assert!(!verify_with_context(&sig, b"m", b"ctx-b", &pair.public()));
        assert!(!verify(&sig, b"m", &pair.public()));
        assert!(verify_bytes(
          pair.public().as_ref(),
          b"m",
          b"ctx-a",
          sig.as_ref()
        ));
      }

      #[test]
      fn generated_keys_are_not_degenerate() {
        for i in 0..8u8 {
          assert!(!Pair::from_seed(&seed(i)).public().is_degenerate());
        }
      }

      #[test]
      fn hard_derivation_only() {
        let root = Pair::from_string(DEV_PHRASE, None).unwrap();
        let alice = Pair::from_string("//Alice", None).unwrap();
        assert_ne!(root.public(), alice.public());
        assert!(Pair::from_string("//Alice/soft", None).is_err());
      }

      #[test]
      fn tampered_signature_fails() {
        let pair = Pair::from_seed(&seed(9));
        let mut sig = pair.sign_raw(b"m");
        assert!(verify(&sig, b"m", &pair.public()));
        let last = sig.0.len() - 1;
        sig.0[last / 2] ^= 1;
        assert!(!verify(&sig, b"m", &pair.public()));
      }
    }
  };
}

/// Tests every ML-DSA parameter set gets.  `$rc` is the RustCrypto `ml-dsa` parameter type;
/// `l`, `omega` and `c_tilde` (bytes) are the FIPS 204 parameters of the set.
#[cfg(all(test, feature = "std"))]
macro_rules! ml_dsa_tests {
  ($rc:ty, l: $l:expr, omega: $omega:expr, c_tilde: $c_tilde:expr) => {
    mod ml_dsa_tests {
      use super::*;
      use sha3::digest::{ExtendableOutput, Update, XofReader};

      fn seed(b: u8) -> Seed {
        crate::PqSeed([b; crate::PQ_SEED_LEN])
      }

      fn shake256(parts: &[&[u8]], out: &mut [u8]) {
        let mut h = sha3::Shake256::default();
        for p in parts {
          h.update(p);
        }
        h.finalize_xof().read(out);
      }

      /// Pack 10-bit `t1` coefficients (FIPS 204 `SimpleBitPack`, little-endian).
      fn pack_t1(coeffs: &[u16]) -> Vec<u8> {
        coeffs
          .chunks_exact(4)
          .flat_map(|c| {
            let bits = c
              .iter()
              .enumerate()
              .fold(0u64, |acc, (j, v)| acc | (u64::from(*v) << (10 * j)));
            bits.to_le_bytes()[..5].to_vec()
          })
          .collect()
      }

      fn key_with_t1(coeffs: &[u16]) -> Public {
        let mut raw = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
        raw[..RHO_SIZE].copy_from_slice(&[0xAB; RHO_SIZE]);
        raw[RHO_SIZE..].copy_from_slice(&pack_t1(coeffs));
        Public::from_raw(raw)
      }

      /// The forgery from the review (finding L3): `z = 0`, `h = 0`, so
      /// `w1' = HighBits(-c * 2^d * t1)`, which is 0 when `t1` is degenerate.  The forger only
      /// needs `c_tilde = H(mu || w1Encode(0))`.  Empty context (transaction signatures).
      fn forge(public: &Public, message: &[u8]) -> Signature {
        let mut tr = [0u8; 64];
        shake256(&[public.as_ref()], &mut tr);
        let mut mu = [0u8; 64];
        shake256(&[&tr, &[0u8, 0u8], message], &mut mu);
        let w1_zero = [0u8; K * 128];
        let mut c_tilde = [0u8; $c_tilde];
        shake256(&[&mu, &w1_zero], &mut c_tilde);
        let mut sig = Vec::with_capacity(SIGNATURE_SERIALIZED_SIZE);
        sig.extend_from_slice(&c_tilde);
        // z = 0: each coefficient packs as gamma1 - 0 = 2^19 in 20 bits.
        for _ in 0..($l * 256 / 4) {
          sig.extend_from_slice(&[0, 0, 0x08, 0, 0x80, 0, 0, 0x08, 0, 0x80]);
        }
        // h = 0: omega + k zero bytes.
        sig.resize(sig.len() + $omega + K, 0);
        Signature::try_from(&sig[..]).expect("forged signature has the right length")
      }

      fn degenerate_families() -> Vec<(&'static str, Public)> {
        let n = K * 256;
        let all_1023 = vec![1023u16; n];
        let mut mixed = vec![0u16; n];
        let mut sparse = vec![0u16; n];
        for i in 0..n {
          // Deterministic "random" choice in {0, 1023}.
          if sp_core::hashing::blake2_256(&(i as u32).to_le_bytes())[0] & 1 == 1 {
            mixed[i] = 1023;
          }
        }
        for i in 0..31 {
          sparse[i * 7] = if i % 2 == 0 { 1 } else { 1022 };
        }
        vec![
          ("t1 = 0", key_with_t1(&vec![0u16; n])),
          ("t1 all 1023 (0xFF bytes)", key_with_t1(&all_1023)),
          ("t1 random in {0, 1023}", key_with_t1(&mixed)),
          ("31 coefficients in {1, 1022}", key_with_t1(&sparse)),
        ]
      }

      /// Every degenerate family is forgeable without a secret, and `is_degenerate` flags it.
      /// Verification itself doesn't call `is_degenerate`.
      #[test]
      fn degenerate_keys_are_forgeable_and_detected() {
        for (name, public) in degenerate_families() {
          assert!(public.is_degenerate(), "{name}: not detected");
          let sig = forge(&public, b"forged");
          assert!(
            verify(&sig, b"forged", &public),
            "{name}: forgery should verify"
          );
          assert!(
            !verify(&sig, b"other", &public),
            "{name}: forgery is message-bound"
          );
        }
        // Control: the same construction fails against an honest key.
        let honest = Pair::from_seed(&seed(7)).public();
        assert!(!honest.is_degenerate());
        assert!(!verify(&forge(&honest, b"forged"), b"forged", &honest));
      }

      /// libcrux and RustCrypto `ml-dsa` must agree: same key from the same seed, same
      /// deterministic signature (`rnd = 0^32`), and each verifies the other's signatures.
      #[test]
      fn matches_rustcrypto_ml_dsa() {
        use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, VerifyingKey};
        for i in 0u8..8 {
          let seed = [i.wrapping_mul(37).wrapping_add(1); 32];
          let ours = Pair::from_seed(&crate::PqSeed([seed[0]; crate::PQ_SEED_LEN]));
          let xi = ours.key_seed;
          let theirs = ExpandedSigningKey::<$rc>::from_seed(&xi.into());
          let their_pk = theirs.verifying_key().encode();
          assert_eq!(ours.public().as_ref(), their_pk.as_slice(), "public key");

          let msg = [i; 100];
          let our_sig = ours.sign_raw_with_rnd(&msg, CONTEXT, [0u8; 32]).unwrap();
          let their_sig = theirs.sign_deterministic(&msg, CONTEXT).unwrap().encode();
          assert_eq!(
            our_sig.as_ref(),
            their_sig.as_slice(),
            "deterministic signature"
          );

          let vk = VerifyingKey::<$rc>::decode(
            &EncodedVerifyingKey::<$rc>::try_from(&their_pk[..]).unwrap(),
          );
          // A hedged signature from RustCrypto: pure mode, `M' = 0 || 0 || M`, non-zero `rnd`.
          let their_hedged = theirs
            .sign_internal(&[&[0u8, 0u8], &msg], &[0x5a; 32].into())
            .encode();
          assert_ne!(their_hedged.as_slice(), their_sig.as_slice());
          assert!(verify_bytes(
            ours.public().as_ref(),
            &msg,
            CONTEXT,
            their_hedged.as_slice()
          ));
          // Our hedged signature verifies with RustCrypto.
          let our_hedged = ours.sign_raw(&msg);
          let decoded = ml_dsa::Signature::<$rc>::try_from(our_hedged.as_ref()).unwrap();
          assert!(vk.verify_with_context(&msg, CONTEXT, &decoded));
          // A one-bit change is rejected by both.
          let mut bad = our_sig;
          bad.0[10] ^= 1;
          assert!(!verify(&bad, &msg, &ours.public()));
          assert!(ml_dsa::Signature::<$rc>::try_from(bad.as_ref())
            .map(|s| !vk.verify_with_context(&msg, CONTEXT, &s))
            .unwrap_or(true));
        }
      }
    }
  };
}
