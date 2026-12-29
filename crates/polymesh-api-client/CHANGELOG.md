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
    post-quantum (ML-DSA-44/65/87, FN-DSA-512/1024, SLH-DSA-SHA2-128s/192s/256s) and hybrid
    variants to the classical ones (same
    encoding).  `PqMultiSigner`, `PqPublicKey`, `PqSignature` and `HybridKey` are also
    exported.  Without it, `MultiSignature` is still `sp_runtime::MultiSignature`.
  - `pq` (re-export of `sp_runtime::pq`, with the `pq::signing` helpers), the `ml_dsa44`,
    `ml_dsa65`, `ml_dsa87`, `fn_dsa512`, `fn_dsa1024`, `slh_dsa_sha2_128s`,
    `slh_dsa_sha2_192s` and `slh_dsa_sha2_256s` modules (`sp_core`) and `HybridPair`.
  - `KeypairSigner` for the key pairs of all those schemes (native accounts) and hybrid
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
