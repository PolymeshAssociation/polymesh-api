# Changelog

This repository contains several crates, each versioned independently with its
own changelog.  This file summarizes notable changes across the workspace and
also records the changes to the top-level `polymesh-api` crate.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before these files were started are not recorded; see the git
history.

| Crate | Changelog |
| --- | --- |
| `polymesh-api` | [below](#polymesh-api) |
| `polymesh-api-client` | [crates/polymesh-api-client/CHANGELOG.md](crates/polymesh-api-client/CHANGELOG.md) |
| `polymesh-api-codegen` | [crates/polymesh-api-codegen/CHANGELOG.md](crates/polymesh-api-codegen/CHANGELOG.md) |
| `polymesh-api-codegen-macro` | [crates/polymesh-api-codegen-macro/CHANGELOG.md](crates/polymesh-api-codegen-macro/CHANGELOG.md) |
| `polymesh-api-client-extras` | [crates/polymesh-api-client-extras/CHANGELOG.md](crates/polymesh-api-client-extras/CHANGELOG.md) |
| `polymesh-api-tester` | [crates/polymesh-api-tester/CHANGELOG.md](crates/polymesh-api-tester/CHANGELOG.md) |
| `polymesh-offline-signer` | [crates/polymesh-offline-signer/CHANGELOG.md](crates/polymesh-offline-signer/CHANGELOG.md) |
| `polymesh-tools` | [crates/polymesh-tools/CHANGELOG.md](crates/polymesh-tools/CHANGELOG.md) |
| `polymesh-signatures` | [crates/polymesh-signatures/CHANGELOG.md](crates/polymesh-signatures/CHANGELOG.md) |

## Summary

### Unreleased

- **Experimental post-quantum signatures.**  ML-DSA-44/65/87, FN-DSA-512/1024,
  SLH-DSA-SHA2-128s/192s/256s and 2-of-2 hybrid
  (classical + post-quantum) transaction signatures, with Substrate's `sp_runtime::pq` types
  and `frame-system`'s account-key registry (from the Polymesh polkadot-sdk fork for now).  The
  client, codegen and tester support is behind the new `experimental_pqc` feature, which is
  off by default.  The separate `polymesh-signatures` crate (the earlier design) is kept, but
  the client no longer uses it.
- **Polymesh v7 support dropped.**  Polymesh v8 is now the only supported
  chain version.  The `polymesh_v7` feature is removed from `polymesh-api`,
  `polymesh-api-client-extras` and `polymesh-api-tester`, and `polymesh_v8` is
  now a deprecated no-op in those crates and in `polymesh-api-client`.
- **Tester fixed for v8 chains.**  `polymesh-api-tester` and
  `polymesh-api-client-extras` defaulted to `polymesh_v7`, so their calls could
  not be decoded by a Polymesh v8 node.
- **Repository cleanup.**  Removed the v7 metadata files
  (`specs/polymesh_dev_spec_7003000.meta`, `7003003`, `7004000`), and the
  wasm CI check no longer enables `polymesh_v7`.

### polymesh-api 3.15.0 release

Releases: `polymesh-api` 3.15.0, `polymesh-api-client` 3.16.0,
`polymesh-api-codegen` 3.10.0, `polymesh-api-codegen-macro` 3.9.0.

- **Ink! support removed.**  Ink! is no longer maintained, no contracts were ever
  deployed on Polymesh using the old `pallet_contracts`, and the new Revive
  contract support (EVM and PVM contracts) does not use Ink! or `polymesh-api`.
  The `ink` features are gone from `polymesh-api`, `polymesh-api-codegen` and
  `polymesh-api-codegen-macro`.
- **`polymesh-api-ink` retired.**  The crate has been removed from the workspace.
  Its last release is 1.7.0 and it will not be updated.
- **Serde always enabled in `polymesh-api-client`.**  The crate did not compile
  without its `serde` feature, which is now a deprecated no-op.  In
  `polymesh-api`, the `rpc` feature now enables `serde`.
- **Repository cleanup.**  Removed the Ink! example contracts
  (`examples/settlements`, `examples/runtime-tester`) and the Ink! CI workflow.

## polymesh-api

### [Unreleased]

#### Added

- `experimental_pqc` feature: enables `polymesh-api-client/experimental_pqc`
  and maps the `sp_runtime::pq` types in chain metadata to the client's
  signature types.  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.

#### Changed

- The generated API is always built from the Polymesh v8 metadata
  (`specs/polymesh_dev_spec_8002010.meta`), unless `download_metadata` is
  enabled.
- `polymesh_v8` is no longer a default feature.

#### Deprecated

- The `polymesh_v8` feature.  It does nothing and is kept only so that existing
  `features = ["polymesh_v8"]` dependencies keep building.

#### Removed

- The `polymesh_v7` feature and the v7 metadata files.  The v7 metadata was
  also shipped in the published crate.

### [3.15.0]

#### Changed

- The `rpc` feature now enables the `serde` feature, because the RPC client
  requires serde support for the generated types.
- The `serde` feature no longer enables `polymesh-api-client/serde`, so it no
  longer pulls in `polymesh-api-client` when `rpc` is disabled.

#### Removed

- The `ink` feature and the `polymesh_api::ink` re-export of `polymesh-api-ink`.
