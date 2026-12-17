# Changelog

All notable changes to `polymesh-api-codegen` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before this file was started are not recorded here; see the git
history.  For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

### Added

- `experimental_pqc` feature: maps the `polymesh_signatures::MultiSignature`,
  `MultiPublicKey` and `PqSignature` types in chain metadata to the client's
  types.
  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.

## [3.10.0]

### Removed

- The `ink` feature and all Ink!-specific generated code: synchronous storage
  getters, raw-encoded call builders, `Api::new()`, `Api::runtime()`,
  `Api::read_storage()` and the `polymesh_api_ink::Call` `WrappedCall` type.
- The `StorageLayout` derive on generated types.  The `Copy` and `Default`
  derives on those types are kept.
