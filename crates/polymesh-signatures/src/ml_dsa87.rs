//! ML-DSA-87 (FIPS 204) post-quantum signatures (NIST category 5, the CNSA 2.0 level).
//!
//! Same design as [`crate::ml_dsa65`]: optional inline public key, `libcrux-ml-dsa` portable
//! code, keys from the FIPS 204 seed, hedged signing, pure mode (empty transaction context),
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
  MLDSA87SigningKey,
  k: 8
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
  ml_dsa_tests!(ml_dsa::MlDsa87, l: 7, omega: 75, c_tilde: 64);
}
