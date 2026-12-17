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
  and 2-of-2 hybrid keys (one classical + one post-quantum key, RFC 10073
  message construction).  Post-quantum and hybrid account ids carry a marker
  (bytes 16..24), and classical signatures are rejected for marked ids and for
  classical accounts upgraded to a registered key.  Signing is hedged (ML-DSA)
  or randomized (FN-DSA); fixed-randomness signing is behind the `kat`
  feature.  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.
