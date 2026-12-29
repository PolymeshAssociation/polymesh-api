#[cfg(feature = "std")]
use sp_core::Pair;

use sp_std::prelude::*;

use async_trait::async_trait;

#[cfg(not(feature = "std"))]
use alloc::string::ToString;

use crate::*;

#[cfg(feature = "std")]
pub type DefaultSigner = PairSigner<sp_core::sr25519::Pair>;
#[cfg(not(feature = "std"))]
pub type DefaultSigner = PairSigner<subxt_signer::sr25519::Keypair>;

pub mod dev {
  use super::DefaultSigner;

  pub fn alice() -> DefaultSigner {
    DefaultSigner::from_string("//Alice", None).expect("Const seed")
  }

  pub fn bob() -> DefaultSigner {
    DefaultSigner::from_string("//Bob", None).expect("Const seed")
  }

  pub fn charlie() -> DefaultSigner {
    DefaultSigner::from_string("//Charlie", None).expect("Const seed")
  }

  pub fn dave() -> DefaultSigner {
    DefaultSigner::from_string("//Dave", None).expect("Const seed")
  }

  pub fn eve() -> DefaultSigner {
    DefaultSigner::from_string("//Eve", None).expect("Const seed")
  }

  pub fn ferdie() -> DefaultSigner {
    DefaultSigner::from_string("//Ferdie", None).expect("Const seed")
  }

  pub fn one() -> DefaultSigner {
    DefaultSigner::from_string("//One", None).expect("Const seed")
  }

  pub fn two() -> DefaultSigner {
    DefaultSigner::from_string("//Two", None).expect("Const seed")
  }

  pub fn alice_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Alice//stash", None).expect("Const seed")
  }

  pub fn bob_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Bob//stash", None).expect("Const seed")
  }

  pub fn charlie_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Charlie//stash", None).expect("Const seed")
  }

  pub fn dave_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Dave//stash", None).expect("Const seed")
  }

  pub fn eve_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Eve//stash", None).expect("Const seed")
  }

  pub fn ferdie_stash() -> DefaultSigner {
    DefaultSigner::from_string("//Ferdie//stash", None).expect("Const seed")
  }
}

#[async_trait]
pub trait Signer: Send + Sync {
  fn account(&self) -> AccountId;

  /// Optional - The signer can manage their `nonce` for improve transaction performance.
  /// The default implmentation will query the next `nonce` from chain storage.
  async fn nonce(&self) -> Option<u32> {
    None
  }

  /// Optional - The signer can manage their `nonce` for improve transaction performance.
  /// If the transaction is accepted by the RPC node, then the `nonce` we be increased, to
  /// allow the next transaction to be signed & submitted without waiting for the next block.
  async fn set_nonce(&mut self, _nonce: u32) {}

  async fn sign(&self, msg: &[u8]) -> Result<MultiSignature>;

  /// Optional support for locking the signer.
  async fn lock(&self) -> Option<Box<dyn Signer>> {
    None
  }
}

pub trait KeypairSigner: Send + Sync + Sized + Clone {
  fn account(&self) -> AccountId;
  fn sign(&self, message: &[u8]) -> MultiSignature;
  fn from_string(s: &str, password_override: Option<&str>) -> Result<Self>;

  fn verify<M: AsRef<[u8]>>(&self, _sig: &MultiSignature, _message: M) -> Result<bool> {
    unimplemented!()
  }
}

#[cfg(feature = "std")]
impl KeypairSigner for sp_core::ed25519::Pair {
  fn account(&self) -> AccountId {
    self.public().into()
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    <sp_core::ed25519::Pair as sp_core::Pair>::sign(self, message).into()
  }

  fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
    Ok(<sp_core::ed25519::Pair as sp_core::Pair>::from_string(
      s,
      password_override,
    )?)
  }

  fn verify<M: AsRef<[u8]>>(&self, sig: &MultiSignature, message: M) -> Result<bool> {
    let sig = match sig {
      MultiSignature::Ed25519(sig) => sig,
      _ => {
        return Err(Error::CoreCryptoError(format!(
          "Invalid signature type: {sig:?}"
        )))
      }
    };
    Ok(<sp_core::ed25519::Pair as sp_core::Pair>::verify(
      sig,
      message.as_ref(),
      &self.public(),
    ))
  }
}

#[cfg(feature = "std")]
impl KeypairSigner for sp_core::sr25519::Pair {
  fn account(&self) -> AccountId {
    self.public().into()
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    <sp_core::sr25519::Pair as sp_core::Pair>::sign(self, message).into()
  }

  fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
    Ok(<sp_core::sr25519::Pair as sp_core::Pair>::from_string(
      s,
      password_override,
    )?)
  }

  fn verify<M: AsRef<[u8]>>(&self, sig: &MultiSignature, message: M) -> Result<bool> {
    let sig = match sig {
      MultiSignature::Sr25519(sig) => sig,
      _ => {
        return Err(Error::CoreCryptoError(format!(
          "Invalid signature type: {sig:?}"
        )))
      }
    };
    Ok(<sp_core::sr25519::Pair as sp_core::Pair>::verify(
      sig,
      message.as_ref(),
      &self.public(),
    ))
  }
}

impl KeypairSigner for subxt_signer::sr25519::Keypair {
  fn account(&self) -> AccountId {
    AccountId(self.public_key().0)
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    let sig = subxt_signer::sr25519::Keypair::sign(self, message).0;
    MultiSignature::Sr25519(sig.into())
  }

  fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
    use alloc::str::FromStr;
    let mut uri = subxt_signer::SecretUri::from_str(s)?;
    if let Some(password_override) = password_override {
      uri.password = Some(password_override.to_string().into());
    }
    Ok(subxt_signer::sr25519::Keypair::from_uri(&uri)?)
  }
}

impl KeypairSigner for subxt_signer::ecdsa::Keypair {
  fn account(&self) -> AccountId {
    let pub_key = self.public_key();
    let hash = sp_core::hashing::blake2_256(&pub_key.0[..]);
    AccountId(hash)
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    let sig = subxt_signer::ecdsa::Keypair::sign(self, message).0;
    MultiSignature::Ecdsa(sig.into())
  }

  fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
    use alloc::str::FromStr;
    let mut uri = subxt_signer::SecretUri::from_str(s)?;
    if let Some(password_override) = password_override {
      uri.password = Some(password_override.to_string().into());
    }
    Ok(subxt_signer::ecdsa::Keypair::from_uri(&uri)?)
  }
}

/// Post-quantum key pairs (Substrate's `sp_core` ML-DSA, FN-DSA and SLH-DSA keys), signing for
/// their native account.
/// Experimental (proof of concept).
///
/// SURIs work as for other key types (`//Alice`, `<mnemonic>//hard`), but only hard derivation
/// is supported.  The account id is a hash of the public key
/// ([`crate::pq::PqPublicKey::account_id`]).  Signatures include the public key, so the account
/// needs no registration (`system.register_account_key` lets later signatures leave it out).
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
macro_rules! impl_pq_keypair_signer {
  ($module:ident) => {
    impl KeypairSigner for crate::$module::Pair {
      fn account(&self) -> AccountId {
        native_pq_account(sp_core::Pair::public(self))
      }

      fn sign(&self, message: &[u8]) -> MultiSignature {
        let account = native_pq_account(sp_core::Pair::public(self));
        crate::pq::signing::sign(self, &account.into(), message, true)
      }

      fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
        Ok(<crate::$module::Pair as sp_core::Pair>::from_string(
          s,
          password_override,
        )?)
      }

      fn verify<M: AsRef<[u8]>>(&self, sig: &MultiSignature, message: M) -> Result<bool> {
        use sp_runtime::traits::Verify;
        let account = native_pq_account(sp_core::Pair::public(self));
        Ok(sig.verify(message.as_ref(), &account.into()))
      }
    }
  };
}

/// The native account of a post-quantum public key.
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
fn native_pq_account(public: impl Into<crate::PqMultiSigner>) -> AccountId {
  use sp_runtime::traits::IdentifyAccount;
  public.into().into_account().into()
}

#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(ml_dsa44);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(ml_dsa65);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(ml_dsa87);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(fn_dsa512);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(fn_dsa1024);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(slh_dsa_sha2_128s);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(slh_dsa_sha2_192s);
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl_pq_keypair_signer!(slh_dsa_sha2_256s);

/// Verify `sig` for `account`, whose registered key is `key` (what the chain does once the key is
/// in its account-key registry).
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
fn verify_with_registered_key(
  sig: &MultiSignature,
  message: &[u8],
  account: AccountId,
  key: &crate::PqMultiSigner,
) -> bool {
  use codec::Encode;
  use sp_runtime::traits::Verify;
  sig.verify_with_account_keys(message, &account.into(), |_| Some(key.encode()))
}

/// A 2-of-2 hybrid key (the account's classical key + a post-quantum key pair), signing for the
/// classical account of its classical half.  Experimental (proof of concept).
///
/// Upgrade the account first (`system.upgrade_account_key` with [`HybridPair::signer`] and
/// [`HybridPair::upgrade_proof`], signed with the classical key); after that the chain takes the
/// key from its registry and rejects classical signatures for the account.  Build one with
/// [`HybridPair::new`]; it has no SURI form.
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl<E, P> KeypairSigner for crate::HybridPair<E, P>
where
  E: sp_core::Pair + Clone + Send + Sync,
  E::Public: Into<crate::pq::EcPublicKey>,
  E::Signature: Into<crate::pq::EcSignature>,
  P: sp_core::Pair + Clone + Send + Sync,
  P::Public: Into<crate::PqPublicKey>,
  P::Signature: Into<crate::PqSignature>,
{
  fn account(&self) -> AccountId {
    self.account_id().into()
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    crate::HybridPair::sign(self, message)
  }

  fn from_string(_s: &str, _password_override: Option<&str>) -> Result<Self> {
    Err(Error::CoreCryptoError(
      "Hybrid keys have no SURI form: use `HybridPair::new`".into(),
    ))
  }

  fn verify<M: AsRef<[u8]>>(&self, sig: &MultiSignature, message: M) -> Result<bool> {
    Ok(verify_with_registered_key(
      sig,
      message.as_ref(),
      self.account_id().into(),
      &self.signer(),
    ))
  }
}

/// A single post-quantum key pair signing for an existing classical account upgraded in place
/// (the account keeps its id).  The chain takes the key from its registry, so signatures leave
/// it out.  Upgrade the account first (`system.upgrade_account_key` with
/// [`UpgradedPqPair::signer`] and [`UpgradedPqPair::upgrade_proof`], signed with the classical
/// key); after that the chain rejects classical signatures for the account.  Experimental (proof
/// of concept).
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
#[derive(Clone)]
pub struct UpgradedPqPair<P> {
  /// The post-quantum key pair.
  pub pair: P,
  /// The upgraded classical account.
  pub account: AccountId,
}

#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl<P> UpgradedPqPair<P>
where
  P: sp_core::Pair,
  P::Public: Into<crate::PqPublicKey>,
  P::Signature: Into<crate::PqSignature>,
{
  /// The key to register for the account.
  pub fn signer(&self) -> crate::PqMultiSigner {
    sp_core::Pair::public(&self.pair).into().into()
  }

  /// The proof of possession for upgrading the account to [`Self::signer`].
  pub fn upgrade_proof(&self) -> crate::PqSignature {
    crate::pq::signing::upgrade_proof(&self.pair, &self.signer(), &self.account.into())
  }
}

#[cfg(all(feature = "experimental_pqc", feature = "std"))]
impl<P> KeypairSigner for UpgradedPqPair<P>
where
  P: sp_core::Pair + Clone + Send + Sync,
  P::Public: Into<crate::PqPublicKey>,
  P::Signature: Into<crate::PqSignature>,
  sp_runtime::pq::SignatureWithKey<P::Public, P::Signature>: Into<MultiSignature>,
{
  fn account(&self) -> AccountId {
    self.account
  }

  fn sign(&self, message: &[u8]) -> MultiSignature {
    crate::pq::signing::sign(&self.pair, &self.account.into(), message, false)
  }

  fn from_string(_s: &str, _password_override: Option<&str>) -> Result<Self> {
    Err(Error::CoreCryptoError(
      "An upgraded account needs its classical account id: build `UpgradedPqPair` directly".into(),
    ))
  }

  fn verify<M: AsRef<[u8]>>(&self, sig: &MultiSignature, message: M) -> Result<bool> {
    Ok(verify_with_registered_key(
      sig,
      message.as_ref(),
      self.account,
      &self.signer(),
    ))
  }
}

/// Post-quantum (ML-DSA-65) signer.  Experimental (proof of concept).
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
pub type PqSigner = PairSigner<crate::ml_dsa65::Pair>;

#[derive(Clone)]
pub struct PairSigner<P: KeypairSigner + Clone> {
  pub pair: P,
  pub nonce: u32,
  pub account: AccountId,
}

impl<P> PairSigner<P>
where
  P: KeypairSigner,
{
  pub fn new(pair: P) -> Self {
    let account = pair.account();
    Self {
      pair,
      nonce: 0,
      account,
    }
  }

  /// Generate signing key pair from string `s`.
  pub fn from_string(s: &str, password_override: Option<&str>) -> Result<Self> {
    Ok(Self::new(P::from_string(s, password_override)?))
  }
}

#[async_trait]
impl Signer for Box<dyn Signer> {
  fn account(&self) -> AccountId {
    self.as_ref().account()
  }

  async fn nonce(&self) -> Option<u32> {
    self.as_ref().nonce().await
  }

  async fn set_nonce(&mut self, nonce: u32) {
    self.as_mut().set_nonce(nonce).await
  }

  async fn sign(&self, msg: &[u8]) -> Result<MultiSignature> {
    self.as_ref().sign(msg).await
  }

  async fn lock(&self) -> Option<Box<dyn Signer>> {
    self.as_ref().lock().await
  }
}

#[async_trait]
impl<P: KeypairSigner> Signer for PairSigner<P> {
  fn account(&self) -> AccountId {
    self.account.clone()
  }

  async fn nonce(&self) -> Option<u32> {
    if self.nonce > 0 {
      Some(self.nonce)
    } else {
      None
    }
  }

  async fn set_nonce(&mut self, nonce: u32) {
    self.nonce = nonce;
  }

  async fn sign(&self, msg: &[u8]) -> Result<MultiSignature> {
    Ok(self.pair.sign(msg))
  }
}

#[cfg(all(test, feature = "experimental_pqc", feature = "std"))]
mod pq_tests {
  use super::*;
  use crate::{ml_dsa65, ml_dsa87, HybridPair};

  #[test]
  fn native_pq_signer_includes_its_key() {
    let pair = <ml_dsa65::Pair as KeypairSigner>::from_string("//Alice", None).unwrap();
    let sig = KeypairSigner::sign(&pair, b"payload");
    match &sig {
      MultiSignature::MlDsa65(s) => assert_eq!(s.public, Some(sp_core::Pair::public(&pair))),
      other => panic!("expected ML-DSA-65, got {other:?}"),
    }
    assert!(pair.verify(&sig, b"payload").unwrap());
    assert!(!pair.verify(&sig, b"other").unwrap());
    // The account is the key's native account, not a classical one.
    let other = <ml_dsa87::Pair as KeypairSigner>::from_string("//Alice", None).unwrap();
    assert_ne!(
      KeypairSigner::account(&pair),
      KeypairSigner::account(&other)
    );
    assert!(!other.verify(&sig, b"payload").unwrap());
  }

  /// Every scheme the chain accepts signs for its native account, with its key included.
  #[test]
  fn every_pq_scheme_signs_and_verifies() {
    fn check<P: KeypairSigner + sp_core::Pair>(name: &str)
    where
      P::Public: Into<crate::PqMultiSigner>,
    {
      let pair = <P as KeypairSigner>::from_string("//Alice", None).unwrap();
      let sig = KeypairSigner::sign(&pair, b"payload");
      assert!(
        KeypairSigner::verify(&pair, &sig, b"payload").unwrap(),
        "{name}"
      );
      assert!(
        !KeypairSigner::verify(&pair, &sig, b"other").unwrap(),
        "{name}"
      );
      let account: AccountId = native_pq_account(sp_core::Pair::public(&pair));
      assert_eq!(KeypairSigner::account(&pair), account, "{name}");
    }
    check::<crate::ml_dsa44::Pair>("ML-DSA-44");
    check::<crate::ml_dsa65::Pair>("ML-DSA-65");
    check::<crate::ml_dsa87::Pair>("ML-DSA-87");
    check::<crate::fn_dsa512::Pair>("FN-DSA-512");
    check::<crate::fn_dsa1024::Pair>("FN-DSA-1024");
    check::<crate::slh_dsa_sha2_128s::Pair>("SLH-DSA-SHA2-128s");
    check::<crate::slh_dsa_sha2_192s::Pair>("SLH-DSA-SHA2-192s");
    check::<crate::slh_dsa_sha2_256s::Pair>("SLH-DSA-SHA2-256s");
  }

  #[test]
  fn hybrid_signer_signs_for_the_classical_account() {
    let ec = <sp_core::sr25519::Pair as sp_core::Pair>::from_string("//Alice", None).unwrap();
    let pq = <ml_dsa65::Pair as sp_core::Pair>::from_string("//Alice", None).unwrap();
    let pair = HybridPair::new(ec.clone(), pq);
    assert_eq!(KeypairSigner::account(&pair), KeypairSigner::account(&ec));
    let sig = KeypairSigner::sign(&pair, b"payload");
    assert!(matches!(sig, MultiSignature::Hybrid(_)));
    assert!(KeypairSigner::verify(&pair, &sig, b"payload").unwrap());
    assert!(!KeypairSigner::verify(&pair, &sig, b"other").unwrap());
    // A classical signature doesn't verify against the hybrid key.
    let classical = KeypairSigner::sign(&ec, b"payload");
    assert!(!KeypairSigner::verify(&pair, &classical, b"payload").unwrap());
  }

  #[test]
  fn upgraded_pq_signer_leaves_its_key_out() {
    let ec = <sp_core::sr25519::Pair as sp_core::Pair>::from_string("//Bob", None).unwrap();
    let pair = UpgradedPqPair {
      pair: <ml_dsa87::Pair as sp_core::Pair>::from_string("//Bob", None).unwrap(),
      account: KeypairSigner::account(&ec),
    };
    let sig = KeypairSigner::sign(&pair, b"payload");
    match &sig {
      MultiSignature::MlDsa87(s) => assert_eq!(s.public, None),
      other => panic!("expected ML-DSA-87, got {other:?}"),
    }
    assert!(pair.verify(&sig, b"payload").unwrap());
    assert!(!pair.verify(&sig, b"other").unwrap());
    // The upgrade proof verifies for the account and key.
    assert!(pair
      .signer()
      .verify_upgrade_proof(&pair.account.into(), &pair.upgrade_proof()));
  }
}
