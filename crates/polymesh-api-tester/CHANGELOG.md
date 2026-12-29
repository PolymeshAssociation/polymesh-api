# Changelog

All notable changes to `polymesh-api-tester` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before this file was started are not recorded here; see the git
history.  For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

### Added

- `experimental_pqc` feature.  Experimental (proof of concept): the API and the on-chain
  formats may change in any release.  With it enabled:
  - `AccountSigner::from_string_ml_dsa65`, `from_string_ml_dsa87` and `from_string_pq` (any
    post-quantum scheme the client exports).
  - `PolymeshTester::pq_user`, which creates a user with an ML-DSA-65 primary
    key.

### Changed

- Polymesh v8 is the only supported chain version.  `polymesh_v7` was the
  default feature, so `cargo test -p polymesh-api-tester` built calls that a v8
  node rejected (`validate_transaction` failed with a codec error).
- User funding always uses `balances.force_set_balance`.

### Deprecated

- The `polymesh_v8` feature.  It does nothing and is kept only so that existing
  `features = ["polymesh_v8"]` dependencies keep building.

### Removed

- The `polymesh_v7` feature.

### Fixed

- The `create_venue` test now passes an empty set of venue signers, as the v8
  `settlement.create_venue` call expects.
