//! ML-DSA-87 (FIPS 204) post-quantum signatures (NIST category 5, the CNSA 2.0 level).
//!
//! Same design as [`crate::ml_dsa65`]: optional inline public key, `libcrux-ml-dsa` portable
//! code, keys from the FIPS 204 seed, deterministic signing, pure mode with an empty context,
//! hard-only key derivation.

use libcrux_ml_dsa::ml_dsa_87 as backend;

/// The byte length of an encoded public key (FIPS 204, ML-DSA-87).
pub const PUBLIC_KEY_SERIALIZED_SIZE: usize = 2592;

/// The byte length of an encoded signature (FIPS 204, ML-DSA-87).
pub const SIGNATURE_SERIALIZED_SIZE: usize = 4627;

impl_ml_dsa_backend!(
  backend,
  MLDSA87VerificationKey,
  MLDSA87Signature,
  MLDSA87SigningKey
);

impl_pq_scheme!(
  variant: MlDsa87,
  name: "ML-DSA-87",
  crypto_id: b"md87",
  hdkd: "MlDsa87HDKD",
);

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;

  pq_scheme_tests!();

  #[test]
  fn degenerate_key_is_rejected() {
    let mut raw = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
    raw[..RHO_SIZE].copy_from_slice(&[0xAB; RHO_SIZE]);
    assert!(Public::from_raw(raw).is_degenerate());
    assert!(!Pair::from_seed(&[7u8; 32]).public().is_degenerate());
  }

  /// libcrux and RustCrypto `ml-dsa` must agree (see the ML-DSA-65 test).
  #[test]
  fn matches_rustcrypto_ml_dsa() {
    use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, MlDsa87, VerifyingKey};
    for i in 0u8..8 {
      let seed = [i.wrapping_mul(53).wrapping_add(3); 32];
      let ours = Pair::from_seed(&seed);
      let theirs = ExpandedSigningKey::<MlDsa87>::from_seed(&seed.into());
      let their_pk = theirs.verifying_key().encode();
      assert_eq!(ours.public().as_ref(), their_pk.as_slice(), "public key");

      let msg = [i; 77];
      let our_sig = ours.sign_raw(&msg);
      let their_sig = theirs.sign_deterministic(&msg, CONTEXT).unwrap().encode();
      assert_eq!(
        our_sig.as_ref(),
        their_sig.as_slice(),
        "deterministic signature"
      );

      let vk = VerifyingKey::<MlDsa87>::decode(
        &EncodedVerifyingKey::<MlDsa87>::try_from(&their_pk[..]).unwrap(),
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
      let decoded = ml_dsa::Signature::<MlDsa87>::try_from(our_sig.as_ref()).unwrap();
      assert!(vk.verify_with_context(&msg, CONTEXT, &decoded));
    }
  }
}
