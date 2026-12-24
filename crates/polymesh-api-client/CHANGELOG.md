# Changelog

All notable changes to `polymesh-api-client` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before this file was started are not recorded here; see the git
history.  For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

### Added

- `experimental_pqc` feature.  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.  With it enabled:
  - `MultiSignature` is Substrate's `sp_runtime::pq::PqMultiSignature`, which adds
    post-quantum (ML-DSA-65, ML-DSA-87) and hybrid variants to the classical ones (same
    encoding).  `PqMultiSigner`, `PqPublicKey`, `PqSignature` and `HybridKey` are also
    exported.  Without it, `MultiSignature` is still `sp_runtime::MultiSignature`.
  - `pq` (re-export of `sp_runtime::pq`, with the `pq::signing` helpers), the `ml_dsa65` and
    `ml_dsa87` modules (`sp_core`) and `HybridPair`.
  - `KeypairSigner` for the ML-DSA-65 and ML-DSA-87 key pairs (native accounts) and hybrid
    key pairs (the upgraded classical account of their classical key), `UpgradedPqPair` (a
    single post-quantum key signing for an upgraded classical account, with `signer` and
    `upgrade_proof` for `system.upgrade_account_key`), and the `PqSigner` (ML-DSA-65) type
    alias.
  - Needs the Polymesh polkadot-sdk fork (the workspace patches the crates.io `sp-*` crates
    to it) until the post-quantum support is in a Substrate release.

### Changed

- `Extra` always decodes the `CheckMetadataHash` mode, as used by Polymesh v8.

### Deprecated

- The `polymesh_v8` feature.  It does nothing and is kept only so that existing
  `features = ["polymesh_v8"]` dependencies keep building.

## [3.16.0]

### Changed

- Serde support is always enabled.  The crate did not compile with the `serde`
  feature disabled, and most of the client API (RPC requests, subscriptions,
  `state_call`, storage keys) depends on serde.
- `parity-scale-codec` is now used with its `serde` feature, which serde support
  for `Compact<T>` requires.
- The `type_info` feature no longer enables `serde`.

### Deprecated

- The `serde` feature.  It does nothing and is kept only so that existing
  `features = ["serde"]` dependencies keep building.

### Removed

- The non-serde variants of `RuntimeTraits` and `AccountTraits`, and the
  hex-only `AccountId::to_ss58check` that was used when the `serde` feature was
  disabled.
