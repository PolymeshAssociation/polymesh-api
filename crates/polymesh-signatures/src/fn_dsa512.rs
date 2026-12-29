//! FN-DSA-512 (Falcon, draft FIPS 206) post-quantum signatures.
//!
//! **Provisional:** FIPS 206 is not published yet, so the key and signature encodings could
//! still change.  A change would get a new scheme (codec index); this one keeps its meaning.
//!
//! - Implemented with Thomas Pornin's `fn-dsa` crates (0.4): "pure" mode
//!   (`HASH_ID_RAW`) with an empty domain context.  Public key 897 bytes, signature 666 bytes
//!   (the fixed-size padded format).
//! - Keys are generated deterministically from the 32-byte key-generation seed
//!   ([`crate::PqSeed::key_seed`] of the 64-byte seed), with ChaCha20 seeded from it.
//!   **Provisional:** this wrapper is ours; it is replaced by FIPS 206 seed-based key generation
//!   as soon as a FIPS 206 draft defines it.
//! - Signing is randomized, as the Falcon specification intends: a fresh salt and sampler
//!   randomness for every signature, from the OS RNG under `std`.  Without an OS RNG it falls
//!   back to randomness derived from the key seed, context and message.
//! - Signatures use an empty domain context; the signed message carries the domain
//!   ([`crate::pq_signed_message`]).
//! - Key derivation is hard-only (hash-based, like ed25519).
//! - Signing is not available on PolkaVM (`target_env = "polkavm"`): `fn-dsa-sign` needs
//!   hardware floating point there.  Key generation (fixed-point) and verification
//!   (integer-only) are.

use fn_dsa_comm::{DomainContext, FN_DSA_LOGN_512, HASH_ID_RAW};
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

/// Domain context of every signature this crate makes (empty).
pub const CONTEXT: &[u8] = b"";

/// The 512 coefficients of an encoded public key: header byte `0x09`, then 14-bit values,
/// most significant bit first.
fn public_coefficients(public: &Public) -> [u16; 512] {
  let mut out = [0u16; 512];
  let mut acc = 0u32;
  let mut bits = 0u32;
  let mut i = 0usize;
  for b in &public.0[1..] {
    acc = (acc << 8) | u32::from(*b);
    bits += 8;
    if bits >= 14 {
      bits -= 14;
      if i < out.len() {
        out[i] = ((acc >> bits) & 0x3fff) as u16;
        i += 1;
      }
    }
  }
  out
}

/// A key with a constant `h` (all values equal, or all but the first zero, which covers a
/// constant polynomial in either NTT or coefficient form).  Anyone can sign for such a key
/// (review finding L3).  Not a complete test: no complete test exists, since any key whose
/// secret is public is just as forgeable.
fn backend_is_degenerate(public: &Public) -> bool {
  let h = public_coefficients(public);
  h.iter().all(|c| *c == h[0]) || h[1..].iter().all(|c| *c == 0)
}

fn backend_verify(public: &Public, message: &[u8], ctx: &[u8], signature: &Signature) -> bool {
  match VerifyingKey512::decode(&public.0) {
    Some(vk) => vk.verify(&signature.0, &DomainContext(ctx), &HASH_ID_RAW, message),
    None => false,
  }
}

fn backend_keygen(xi: &[u8; 32]) -> (SecretKey, Public) {
  let mut rng = ChaCha20Rng::from_seed(
    (b"substrate:fn-dsa-512:keygen", xi).using_encoded(sp_core::hashing::blake2_256),
  );
  let mut sk = [0u8; SECRET_KEY_SERIALIZED_SIZE];
  let mut pk = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
  KeyPairGenerator512::default().keygen(FN_DSA_LOGN_512, &mut rng, &mut sk, &mut pk);
  (SecretKey(sk), Public::from_raw(pk))
}

/// Sign with the randomness stream `ChaCha20(rnd)`: randomized when `rnd` is fresh.
#[cfg(not(target_env = "polkavm"))]
fn backend_sign(
  secret: &SecretKey,
  message: &[u8],
  ctx: &[u8],
  rnd: [u8; 32],
) -> Option<Signature> {
  let mut sk = SigningKey512::decode(&secret.0)?;
  let mut rng = ChaCha20Rng::from_seed(rnd);
  let mut sig = [0u8; SIGNATURE_SERIALIZED_SIZE];
  sk.sign(
    &mut rng,
    &DomainContext(ctx),
    &HASH_ID_RAW,
    message,
    &mut sig,
  )?;
  Some(Signature::from_raw(sig))
}

/// Signing randomness without an OS RNG (derandomized fallback).
#[cfg(not(target_env = "polkavm"))]
#[allow(dead_code)]
fn backend_fallback_rnd(xi: &[u8; 32], ctx: &[u8], message: &[u8]) -> [u8; 32] {
  (b"substrate:fn-dsa-512:sign", xi, ctx, message).using_encoded(sp_core::hashing::blake2_256)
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

  /// Signatures from `fn-dsa`'s own signer verify with our verifier, and ours with `fn-dsa`'s
  /// verifier.
  #[test]
  fn interoperates_with_fn_dsa() {
    let pair = Pair::from_seed(&crate::PqSeed([5u8; crate::PQ_SEED_LEN]));
    let mut sk = SigningKey512::decode(&pair.secret.0).unwrap();
    let mut sig = [0u8; SIGNATURE_SERIALIZED_SIZE];
    sk.sign(
      &mut ChaCha20Rng::from_seed([1u8; 32]),
      &DomainContext(CONTEXT),
      &HASH_ID_RAW,
      b"msg",
      &mut sig,
    )
    .unwrap();
    assert!(verify_bytes(pair.public().as_ref(), b"msg", CONTEXT, &sig));
    let ours = pair.sign_raw(b"msg");
    assert_ne!(ours.as_ref(), &sig[..]);
    assert!(verify(&ours, b"msg", &pair.public()));
    let vk = VerifyingKey512::decode(pair.public().as_ref()).unwrap();
    assert!(vk.verify(ours.as_ref(), &DomainContext(CONTEXT), &HASH_ID_RAW, b"msg"));
  }

  #[test]
  fn malformed_key_is_rejected() {
    let pair = Pair::from_seed(&crate::PqSeed([5u8; crate::PQ_SEED_LEN]));
    let sig = pair.sign_raw(b"m");
    let mut bad = pair.public();
    bad.0[0] = 0x0a; // header for logn = 10
    assert!(!verify(&sig, b"m", &bad));
  }

  /// Encode 512 14-bit values as a public key (header `0x09`, MSB first).
  fn encode_public(h: &[u16; 512]) -> Public {
    let mut raw = [0u8; PUBLIC_KEY_SERIALIZED_SIZE];
    raw[0] = 0x09;
    let (mut acc, mut bits, mut o) = (0u32, 0u32, 1usize);
    for v in h {
      acc = (acc << 14) | u32::from(*v);
      bits += 14;
      while bits >= 8 {
        bits -= 8;
        raw[o] = (acc >> bits) as u8;
        o += 1;
      }
    }
    Public::from_raw(raw)
  }

  #[test]
  fn constant_h_keys_are_detected() {
    let pair = Pair::from_seed(&crate::PqSeed([5u8; crate::PQ_SEED_LEN]));
    assert_eq!(
      encode_public(&public_coefficients(&pair.public())),
      pair.public()
    );
    assert!(!pair.public().is_degenerate());
    for lambda in [5000u16, 7000, 9999, 12000] {
      // Constant in NTT form (every slot lambda) and in coefficient form (lambda, 0, ..).
      assert!(encode_public(&[lambda; 512]).is_degenerate());
      let mut coeff = [0u16; 512];
      coeff[0] = lambda;
      assert!(encode_public(&coeff).is_degenerate());
    }
  }
}
