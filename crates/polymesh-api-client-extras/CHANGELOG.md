# Changelog

All notable changes to `polymesh-api-client-extras` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Changes made before this file was started are not recorded here; see the git
history.  For a summary of changes across all crates, see the
[workspace changelog](../../CHANGELOG.md).

## [Unreleased]

### Changed

- Polymesh v8 is the only supported chain version.  `polymesh_v7` was the
  default feature, which built calls that a v8 node could not decode.
- `get_account_info` always returns `AccountInfo<u32, AccountData<u128>>`, and
  user funding always uses `balances.force_set_balance`.

### Deprecated

- The `polymesh_v8` feature.  It does nothing and is kept only so that existing
  `features = ["polymesh_v8"]` dependencies keep building.

### Removed

- The `polymesh_v7` feature.
- The v7-only `Receipt::uid` field.
- Handling of the v7-only `ChildDidCreated` event.
  `CreatedIds::ChildIdentityCreated` is kept but is never produced.
