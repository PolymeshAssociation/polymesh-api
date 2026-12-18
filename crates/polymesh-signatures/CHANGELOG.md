# Changelog

All notable changes to `polymesh-signatures` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

### Added

- New crate: signature and public key types shared by the Polymesh runtime and
  off-chain clients.  `MultiSignature` and `MultiPublicKey` cover the classical
  schemes plus ML-DSA-65 and ML-DSA-87 (FIPS 204), FN-DSA-512 (draft FIPS 206)
  and 2-of-2 hybrid keys (an upgraded account's classical key + one
  post-quantum key).  Native post-quantum account ids carry a marker (bytes
  16..24), and classical signatures are rejected for marked ids and for
  classical accounts upgraded to a registered key (single post-quantum or
  hybrid).  Post-quantum signatures sign a message that binds the account id
  and the key, including whether the key is in the signature; a hybrid's
  classical half signs the plain payload (hardware-wallet compatible).  Key
  pairs use 64-byte seeds (the whole BIP-39 seed).  Signing is hedged
  (ML-DSA) or randomized (FN-DSA); fixed-randomness signing is behind the
  `kat` feature.  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.
