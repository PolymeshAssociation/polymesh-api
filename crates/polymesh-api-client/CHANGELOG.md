# Changelog

All notable changes to `polymesh-api-client` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before this file was started are not recorded here; see the git
history.  For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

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
