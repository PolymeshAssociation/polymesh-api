//! ML-DSA-65 (FIPS 204) post-quantum signatures.
//!
//! - The account id is [`crate::pq_account_id`]`(PqScheme::MlDsa65, public_key)`.
//! - A signature may carry the signer's public key ([`SignatureWithKey::public`] is `Some`), or
//!   leave it out when the verifier can look it up (e.g. from an on-chain key registry).
//! - Implemented with `libcrux-ml-dsa` (portable code; no SIMD features).  Keys come from the
//!   FIPS 204 seed `ξ`; signing is hedged (fresh randomness from the OS RNG), and verification
//!   accepts hedged and deterministic signatures.  FIPS 204 "pure" mode; transaction signatures
//!   use an empty context, hybrid halves use the RFC 10073 label.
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
  MLDSA65SigningKey,
  k: 6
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
  ml_dsa_tests!(ml_dsa::MlDsa65, l: 5, omega: 55, c_tilde: 48);
}
