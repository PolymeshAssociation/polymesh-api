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
/// (see [`impl_pq_scheme`] for what they must provide).
macro_rules! impl_ml_dsa_backend {
  ($backend:ident, $vk:ident, $sig:ident, $sk:ident) => {
    /// Length of `rho` at the start of an encoded public key; the rest is `t1`.
    const RHO_SIZE: usize = 32;

    /// FIPS 204 context string used for every signature.
    pub const CONTEXT: &[u8] = b"";

    /// The expanded signing key.
    #[derive(Clone)]
    struct SecretKey($backend::$sk);

    /// A key whose `t1` part is all zeros.
    fn backend_is_degenerate(public: &Public) -> bool {
      public.0[RHO_SIZE..].iter().all(|b| *b == 0)
    }

    fn backend_verify(public: &Public, message: &[u8], signature: &Signature) -> bool {
      let vk = $backend::$vk::new(public.0);
      let sig = $backend::$sig::new(signature.0);
      $backend::verify(&vk, message, CONTEXT, &sig).is_ok()
    }

    /// FIPS 204 `ML-DSA.KeyGen_internal(ξ)` with `ξ = seed`.
    fn backend_keygen(seed: &Seed) -> (SecretKey, Public) {
      let kp = $backend::generate_key_pair(*seed);
      (
        SecretKey(kp.signing_key),
        Public::from_raw(*kp.verification_key.as_ref()),
      )
    }

    /// FIPS 204 deterministic signing (`rnd = 0^32`).  libcrux bounds the number of
    /// rejection-sampling rounds; in the (negligible) case it gives up, sign hedged with
    /// randomness derived from the seed and message, which still verifies.
    fn backend_sign(secret: &SecretKey, seed: &Seed, message: &[u8]) -> Signature {
      let mut rnd = [0u8; 32];
      for attempt in 0u32.. {
        if let Ok(sig) = $backend::sign(&secret.0, message, CONTEXT, rnd) {
          return Signature::from_raw(*sig.as_ref());
        }
        rnd = (b"polymesh:ml-dsa:rnd", seed, message, attempt)
          .using_encoded(sp_core::hashing::blake2_256);
      }
      unreachable!("signing retries until it succeeds")
    }
  };
}

/// The items every single-key post-quantum scheme module has.
///
/// The module must define, before invoking this macro:
/// - `PUBLIC_KEY_SERIALIZED_SIZE`, `SIGNATURE_SERIALIZED_SIZE`;
/// - `fn backend_verify(public: &Public, message: &[u8], signature: &Signature) -> bool`
///   (must never panic);
/// - `fn backend_is_degenerate(public: &Public) -> bool`;
/// - `struct SecretKey` (`Clone`), `fn backend_keygen(seed: &Seed) -> (SecretKey, Public)` and
///   `fn backend_sign(secret: &SecretKey, seed: &Seed, message: &[u8]) -> Signature`.
///
/// The optional `sign_cfg` predicate limits the signing items (`Pair::sign_raw` and the methods
/// using it, `LeafSigner`) to the targets where `backend_sign` exists.
///
/// `$variant` names the scheme in [`crate::PqScheme`], [`crate::SchemeId`],
/// [`crate::MultiSignature`] and [`crate::MultiPublicKey`].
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

    /// The 32-byte seed the key pair is generated from.
    pub type Seed = [u8; 32];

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

      /// A key that needs no secret to produce signatures that verify.  Never accepted.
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
      /// Checks, in order: the key (inline, else from `keys`) is a key of this scheme, it isn't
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
            Some(MultiPublicKey::$variant(public)) => {
              looked_up = public;
              &*looked_up
            }
            _ => return false,
          },
        };
        !public.is_degenerate()
          && &account_id(public) == signer
          && verifier.verify(SCHEME, public.as_ref(), message, self.signature.as_ref())
      }
    }

    /// The 32-byte account id for a public key of this scheme.
    pub fn account_id(public: &Public) -> AccountId32 {
      crate::pq_account_id(PqScheme::$variant, public.as_ref())
    }

    /// Verify a signature (pure Rust).  Never panics: degenerate keys and malformed values
    /// return `false`.
    pub fn verify(signature: &Signature, message: &[u8], public: &Public) -> bool {
      !public.is_degenerate() && backend_verify(public, message, signature)
    }

    /// Like [`verify`], for raw bytes of any length (wrong lengths return `false`).
    pub fn verify_bytes(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
      match (Public::try_from(public), Signature::try_from(signature)) {
        (Ok(public), Ok(signature)) => verify(&signature, message, &public),
        _ => false,
      }
    }

    #[doc = concat!("A ", $name, " key pair.")]
    #[derive(Clone)]
    pub struct Pair {
      seed: Seed,
      public: Public,
      #[cfg_attr(not(all($($sign_cfg)?)), allow(dead_code))]
      secret: SecretKey,
    }

    /// Derive a single hard junction (hash-only, as for ed25519).
    fn derive_hard_junction(secret_seed: &Seed, cc: &[u8; 32]) -> Seed {
      ($hdkd, secret_seed, cc).using_encoded(sp_core::hashing::blake2_256)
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
        let (secret, public) = backend_keygen(&seed);
        Ok(Pair {
          seed,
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
        self.seed.to_vec()
      }
    }

    impl Pair {
      /// Sign `message` (deterministic).
      $(#[cfg($sign_cfg)])?
      pub fn sign_raw(&self, message: &[u8]) -> Signature {
        backend_sign(&self.secret, &self.seed, message)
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
      $(#[cfg($sign_cfg)])?
      pub fn sign_with_key(&self, message: &[u8]) -> SignatureWithKey {
        SignatureWithKey {
          public: Some(self.public),
          signature: self.sign_raw(message),
        }
      }

      /// Sign without the public key: the verifier must already know it.
      $(#[cfg($sign_cfg)])?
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

    impl From<Public> for crate::LeafPublicKey {
      fn from(x: Public) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    impl From<Signature> for crate::LeafSignature {
      fn from(x: Signature) -> Self {
        Self::$variant(Box::new(x))
      }
    }

    $(#[cfg($sign_cfg)])?
    impl crate::LeafSigner for Pair {
      fn leaf_public(&self) -> crate::LeafPublicKey {
        self.public.into()
      }

      fn sign_leaf(&self, message: &[u8]) -> crate::LeafSignature {
        self.sign_raw(message).into()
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
        assert!(verify_bytes(
          pair.public().as_ref(),
          b"polymesh pq poc",
          s.signature.as_ref()
        ));
        assert!(!verify_bytes(
          &pair.public().as_ref()[1..],
          b"polymesh pq poc",
          s.signature.as_ref()
        ));
      }

      #[test]
      fn signing_is_deterministic() {
        let pair = Pair::from_seed(&[7u8; 32]);
        assert_eq!(pair.sign_raw(b"m"), pair.sign_raw(b"m"));
        assert_eq!(Pair::from_seed(&[7u8; 32]).public(), pair.public());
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
        let pair = Pair::from_seed(&[9u8; 32]);
        let mut sig = pair.sign_raw(b"m");
        assert!(verify(&sig, b"m", &pair.public()));
        let last = sig.0.len() - 1;
        sig.0[last / 2] ^= 1;
        assert!(!verify(&sig, b"m", &pair.public()));
      }
    }
  };
}
