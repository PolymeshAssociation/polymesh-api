//! ML-DSA-65 (FIPS 204) post-quantum signatures.
//!
//! - The account id is [`crate::pq_account_id`]`(PqScheme::MlDsa65, public_key)`.
//! - A signature may carry the signer's public key ([`SignatureWithKey::public`] is `Some`), or
//!   leave it out when the verifier can look it up (e.g. from an on-chain key registry).
//! - Implemented with `libcrux-ml-dsa` (portable code; no SIMD features).  Keys come from the
//!   FIPS 204 seed `ξ`; signing is the FIPS 204 deterministic variant, and verification accepts
//!   deterministic and hedged signatures.  FIPS 204 "pure" mode with an empty context.
//! - Key derivation is hard-only (hash-based, like ed25519).

use libcrux_ml_dsa::ml_dsa_65 as backend;

/// The byte length of an encoded public key (FIPS 204, ML-DSA-65).
pub const PUBLIC_KEY_SERIALIZED_SIZE: usize = 1952;

/// The byte length of an encoded signature (FIPS 204, ML-DSA-65).
pub const SIGNATURE_SERIALIZED_SIZE: usize = 3309;

impl_ml_dsa_backend!(
  backend,
  MLDSA65VerificationKey,
  MLDSA65Signature,
  MLDSA65SigningKey
);

impl_pq_scheme!(
  variant: MlDsa65,
  name: "ML-DSA-65",
  crypto_id: b"md65",
  hdkd: "MlDsa65HDKD",
);

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;

  pq_scheme_tests!();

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

  /// libcrux and RustCrypto `ml-dsa` must agree: same key from the same seed, same
  /// deterministic signature, and each verifies the other's signatures.
  #[test]
  fn matches_rustcrypto_ml_dsa() {
    use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, MlDsa65, VerifyingKey};
    for i in 0u8..8 {
      let seed = [i.wrapping_mul(37).wrapping_add(1); 32];
      let ours = Pair::from_seed(&seed);
      let theirs = ExpandedSigningKey::<MlDsa65>::from_seed(&seed.into());
      let their_pk = theirs.verifying_key().encode();
      assert_eq!(ours.public().as_ref(), their_pk.as_slice(), "public key");

      let msg = [i; 100];
      let our_sig = ours.sign_raw(&msg);
      let their_sig = theirs.sign_deterministic(&msg, CONTEXT).unwrap().encode();
      assert_eq!(
        our_sig.as_ref(),
        their_sig.as_slice(),
        "deterministic signature"
      );

      let vk = VerifyingKey::<MlDsa65>::decode(
        &EncodedVerifyingKey::<MlDsa65>::try_from(&their_pk[..]).unwrap(),
      );
      // A hedged (randomized) signature: FIPS 204 pure mode, `M' = 0 || 0 || M` for an empty
      // context, with non-zero `rnd`.
      let their_hedged = theirs
        .sign_internal(&[&[0u8, 0u8], &msg], &[0x5a; 32].into())
        .encode();
      assert_ne!(their_hedged.as_slice(), their_sig.as_slice());
      assert!(verify_bytes(
        ours.public().as_ref(),
        &msg,
        their_hedged.as_slice()
      ));
      let decoded = ml_dsa::Signature::<MlDsa65>::try_from(our_sig.as_ref()).unwrap();
      assert!(vk.verify_with_context(&msg, CONTEXT, &decoded));
      // A one-bit change is rejected by both.
      let mut bad = our_sig;
      bad.0[10] ^= 1;
      assert!(!verify(&bad, &msg, &ours.public()));
      assert!(ml_dsa::Signature::<MlDsa65>::try_from(bad.as_ref())
        .map(|s| !vk.verify_with_context(&msg, CONTEXT, &s))
        .unwrap_or(true));
    }
  }
}
