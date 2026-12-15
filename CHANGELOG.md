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

## Summary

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

### [3.15.0]

#### Changed

- The `rpc` feature now enables the `serde` feature, because the RPC client
  requires serde support for the generated types.
- The `serde` feature no longer enables `polymesh-api-client/serde`, so it no
  longer pulls in `polymesh-api-client` when `rpc` is disabled.

#### Removed

- The `ink` feature and the `polymesh_api::ink` re-export of `polymesh-api-ink`.
