//! FN-DSA-512 (Falcon, draft FIPS 206) post-quantum signatures.
//!
//! **Provisional:** FIPS 206 is not published yet, so the key and signature encodings could
//! still change.  A change would get a new scheme (codec index); this one keeps its meaning.
//!
//! - Implemented with Thomas Pornin's `fn-dsa` crates (0.4): "pure" mode
//!   (`HASH_ID_RAW`) with an empty domain context.  Public key 897 bytes, signature 666 bytes
//!   (the fixed-size padded format).
//! - Keys are generated deterministically from the 32-byte seed (ChaCha20 seeded from it).
//!   Signing is deterministic too: its randomness (the nonce and the sampler's) comes from
//!   ChaCha20 seeded with a hash of the seed and the message, so each message gets a unique
//!   nonce.
//! - Key derivation is hard-only (hash-based, like ed25519).
//! - Signing is not available on PolkaVM (`target_env = "polkavm"`): `fn-dsa-sign` needs
//!   hardware floating point there.  Key generation (fixed-point) and verification
//!   (integer-only) are.

use fn_dsa_comm::{DOMAIN_NONE, FN_DSA_LOGN_512, HASH_ID_RAW};
use fn_dsa_kgen::{KeyPairGenerator, KeyPairGenerator512};
#[cfg(not(target_env = "polkavm"))]
use fn_dsa_sign::{SigningKey, SigningKey512};
use fn_dsa_vrfy::{VerifyingKey, VerifyingKey512};
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;

/// The byte length of an encoded public key (FN-DSA-512).
pub const PUBLIC_KEY_SERIALIZED_SIZE: usize = fn_dsa_comm::vrfy_key_size(FN_DSA_LOGN_512);

/// The byte length of an encoded signature (FN-DSA-512).
pub const SIGNATURE_SERIALIZED_SIZE: usize = fn_dsa_comm::signature_size(FN_DSA_LOGN_512);

/// The byte length of an encoded signing key (FN-DSA-512).
const SECRET_KEY_SERIALIZED_SIZE: usize = fn_dsa_comm::sign_key_size(FN_DSA_LOGN_512);

const _: () = assert!(PUBLIC_KEY_SERIALIZED_SIZE == 897 && SIGNATURE_SERIALIZED_SIZE == 666);

/// The encoded signing key.
#[derive(Clone)]
struct SecretKey([u8; SECRET_KEY_SERIALIZED_SIZE]);

/// No FN-DSA public key is known to be forgeable without its secret; malformed keys fail to
/// decode and are rejected by verification.
fn backend_is_degenerate(_public: &Public) -> bool {
  false
}

fn backend_verify(public: &Public, message: &[u8], signature: &Signature) -> bool {
  match VerifyingKey512::decode(&public.0) {
    Some(vk) => vk.verify(&signature.0, &DOMAIN_NONE, &HASH_ID_RAW, message),
    None => false,
  }
}

fn backend_keygen(seed: &Seed) -> (SecretKey, Public) {
  let mut rng = ChaCha20Rng::from_seed(
    (b"polymesh:fn-dsa-512:keygen", seed).using_encoded(sp_core::hashing::blake2_256),
  );
  let mut sk = [0u8; SECRET_KEY_SERIALIZED_SIZE];
  let mut pk = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
  KeyPairGenerator512::default().keygen(FN_DSA_LOGN_512, &mut rng, &mut sk, &mut pk);
  (SecretKey(sk), Public::from_raw(pk))
}

#[cfg(not(target_env = "polkavm"))]
fn backend_sign(secret: &SecretKey, seed: &Seed, message: &[u8]) -> Signature {
  let mut sk = SigningKey512::decode(&secret.0).expect("encoded by `backend_keygen`");
  let mut rng = ChaCha20Rng::from_seed(
    (b"polymesh:fn-dsa-512:sign", seed, message).using_encoded(sp_core::hashing::blake2_256),
  );
  let mut sig = [0u8; SIGNATURE_SERIALIZED_SIZE];
  sk.sign(&mut rng, &DOMAIN_NONE, &HASH_ID_RAW, message, &mut sig)
    .expect("the signing key is valid");
  Signature::from_raw(sig)
}

impl_pq_scheme!(
  variant: FnDsa512,
  name: "FN-DSA-512",
  crypto_id: b"fn51",
  hdkd: "FnDsa512HDKD",
  sign_cfg: not(target_env = "polkavm"),
);

#[cfg(all(test, feature = "std"))]
mod tests {
  use super::*;

  pq_scheme_tests!();

  /// Signatures from `fn-dsa`'s own (randomized) signer verify with our verifier, and ours
  /// with `fn-dsa`'s verifier.
  #[test]
  fn interoperates_with_fn_dsa() {
    let pair = Pair::from_seed(&[5u8; 32]);
    let mut sk = SigningKey512::decode(&pair.secret.0).unwrap();
    let mut sig = [0u8; SIGNATURE_SERIALIZED_SIZE];
    sk.sign(
      &mut ChaCha20Rng::from_seed([1u8; 32]),
      &DOMAIN_NONE,
      &HASH_ID_RAW,
      b"msg",
      &mut sig,
    )
    .unwrap();
    assert!(verify_bytes(pair.public().as_ref(), b"msg", &sig));
    // The randomized signature differs from our deterministic one; both verify.
    let ours = pair.sign_raw(b"msg");
    assert_ne!(ours.as_ref(), &sig[..]);
    assert!(verify(&ours, b"msg", &pair.public()));
  }

  #[test]
  fn malformed_key_is_rejected() {
    let pair = Pair::from_seed(&[5u8; 32]);
    let sig = pair.sign_raw(b"m");
    let mut bad = pair.public();
    bad.0[0] = 0x0a; // header for logn = 10
    assert!(!verify(&sig, b"m", &bad));
  }
}
