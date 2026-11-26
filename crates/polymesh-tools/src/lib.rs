//! Polymesh Tools - Helper utilities for Polymesh chain operations
//!
//! This crate provides various helper tools and utilities for working with Polymesh chains,
//! including chain upgrades, curve tree operations, and other administrative tasks.

use anyhow::{anyhow, Context, Result};
use blake2::digest::{Update, VariableOutput};
use blake2::Blake2bVar;
use codec::{Decode, Encode};
use polymesh_api::polymesh::types::{
  pallet_pips::types::{PipDescription, PipId},
  polymesh_primitives::Url,
  runtime::{events::PipsEvent, RuntimeCall, RuntimeEvent},
};
use polymesh_api_tester::PolymeshTester;
use polymesh_api_tester::{AccountId, AccountSigner, IdentityId, Signer};
use sp_weights::Weight;

#[derive(Clone)]
struct CommitteeKey {
  source: String,
  account: AccountId,
  did: IdentityId,
  signer: AccountSigner,
}

fn required_votes(total_members: usize, threshold: (u32, u32)) -> Result<usize> {
  let (n, d) = threshold;
  if d == 0 {
    return Err(anyhow!(
      "Invalid committee vote threshold: denominator is zero"
    ));
  }

  let total = total_members as u128;
  let req = ((n as u128) * total).div_ceil(d as u128);
  usize::try_from(req).context("Required vote count does not fit in usize")
}

fn matching_key_indexes(keys: &[CommitteeKey], committee_members: &[IdentityId]) -> Vec<usize> {
  keys
    .iter()
    .enumerate()
    .filter_map(|(idx, k)| committee_members.contains(&k.did).then_some(idx))
    .collect()
}

fn bytes_label(input: &str) -> Vec<u8> {
  input.as_bytes().to_vec()
}

fn pip_id_from_events(events: &[polymesh_api::client::EventRecord<RuntimeEvent>]) -> Option<PipId> {
  for rec in events {
    if let RuntimeEvent::Pips(PipsEvent::ProposalCreated(_, _, pip_id, ..)) = &rec.event {
      return Some(pip_id.clone());
    }
  }
  None
}

/// Decodes a hex encoded runtime call (with or without a `0x` prefix).
fn decode_runtime_call(proposal_hex: &str) -> Result<RuntimeCall> {
  let hex_str = proposal_hex.strip_prefix("0x").unwrap_or(proposal_hex);
  let bytes = hex::decode(hex_str).context("Proposal is not valid hex")?;
  if bytes.is_empty() {
    return Err(anyhow!("Proposal call data is empty"));
  }

  let mut input = bytes.as_slice();
  let call =
    RuntimeCall::decode(&mut input).context("Failed to decode proposal as a runtime call")?;
  if !input.is_empty() {
    return Err(anyhow!(
      "Proposal call data has {} trailing bytes after the runtime call",
      input.len()
    ));
  }
  Ok(call)
}

/// Returns a short preview of a debug formatted value, safe for large calls (e.g. set_code).
fn debug_preview(value: &impl std::fmt::Debug, max_chars: usize) -> String {
  let debug = format!("{:?}", value);
  if debug.chars().count() <= max_chars {
    return debug;
  }
  let preview: String = debug.chars().take(max_chars).collect();
  format!("{}...", preview)
}

/// Details of a runtime WASM file, extracted for display and confirmation before an upgrade.
struct RuntimeDetails {
  /// The runtime code as read from the file (possibly compressed); this is what `set_code` submits.
  code: Vec<u8>,
  spec_name: String,
  spec_version: u32,
  /// Human readable version derived from `spec_version` (e.g. `8_002_000` -> `8.2.0`).
  version: String,
  /// Hash of the `System.set_code` call built from `code`.
  set_code_hash: String,
  compressed: bool,
}

/// The SCALE encoded `RuntimeVersion` stored in the WASM `runtime_version` custom section.
/// Mirrors `sp_version::RuntimeVersion` so we can read it without executing the runtime.
/// All fields are needed to decode the layout, even though only some are displayed.
#[derive(Decode)]
#[allow(dead_code)]
struct WasmRuntimeVersion {
  spec_name: String,
  impl_name: String,
  authoring_version: u32,
  spec_version: u32,
  impl_version: u32,
  apis: Vec<([u8; 8], u32)>,
  transaction_version: u32,
  state_version: u8,
}

/// Converts a numeric spec version to a release version string (`8_002_000` -> `8.2.0`).
fn spec_version_string(spec_version: u32) -> String {
  format!(
    "{}.{}.{}",
    spec_version / 1_000_000,
    (spec_version / 1_000) % 1_000,
    (spec_version % 1_000) / 10
  )
}

/// Reads the `runtime_version` custom section from an (uncompressed) runtime WASM.
fn extract_runtime_version(wasm: &[u8]) -> Result<WasmRuntimeVersion> {
  use wasmparser::{Parser, Payload};
  for payload in Parser::new(0).parse_all(wasm) {
    if let Payload::CustomSection(section) = payload.context("Failed to parse runtime WASM")? {
      if section.name() == "runtime_version" {
        return WasmRuntimeVersion::decode(&mut section.data())
          .context("Failed to decode the runtime_version custom section");
      }
    }
  }
  Err(anyhow!(
    "Runtime WASM has no runtime_version custom section; cannot determine the spec version"
  ))
}

/// Computes the blake2_256 hash of the `System.set_code(code)` call.
///
/// The preimage is the call prefix (`0x00` pallet, `0x02` call) followed by the SCALE encoded
/// code blob, matching the hash shown on-chain for the proposal.
fn set_code_hash(code: &[u8]) -> String {
  let mut preimage = vec![0x00, 0x02];
  code.encode_to(&mut preimage);
  let mut hasher = Blake2bVar::new(32).expect("valid blake2 output size");
  hasher.update(&preimage);
  let mut hash = [0u8; 32];
  hasher
    .finalize_variable(&mut hash)
    .expect("valid blake2 output size");
  format!("0x{}", hex::encode(hash))
}

/// Loads a runtime WASM file and extracts its version and `set_code` hash.
fn load_runtime_details(wasm_path: &str) -> Result<RuntimeDetails> {
  let path = std::path::Path::new(wasm_path);
  if !path.exists() {
    return Err(anyhow!("WASM file not found: {}", wasm_path));
  }
  let loader =
    wasm_loader::WasmLoader::load_from_source(&wasm_loader::Source::File(path.to_path_buf()))
      .with_context(|| format!("Failed to load WASM file: {}", wasm_path))?;

  let code = loader.original_bytes().clone();
  if code.is_empty() {
    return Err(anyhow!("WASM file is empty: {}", wasm_path));
  }

  let runtime_version = extract_runtime_version(loader.uncompressed_bytes())?;
  let set_code_hash = set_code_hash(&code);
  let version = spec_version_string(runtime_version.spec_version);
  Ok(RuntimeDetails {
    code,
    spec_name: runtime_version.spec_name,
    spec_version: runtime_version.spec_version,
    version,
    set_code_hash,
    compressed: loader.compression().compressed(),
  })
}

/// Prints the runtime details and asks the user to confirm before proceeding.
fn confirm_runtime(details: &RuntimeDetails, wasm_path: &str, assume_yes: bool) -> Result<()> {
  println!("Runtime details:");
  println!("  WASM file:    {}", wasm_path);
  println!("  Spec name:    {}", details.spec_name);
  println!(
    "  Spec version: {} (v{})",
    details.spec_version, details.version
  );
  println!(
    "  Code size:    {} bytes{}",
    details.code.len(),
    if details.compressed {
      " (compressed)"
    } else {
      ""
    }
  );
  println!("  setCode hash: {}", details.set_code_hash);

  if assume_yes {
    println!("Confirmation skipped (--yes).");
    return Ok(());
  }

  use std::io::Write;
  print!("Proceed with the upgrade? [y/N]: ");
  std::io::stdout()
    .flush()
    .context("Failed to flush stdout")?;
  let mut input = String::new();
  std::io::stdin()
    .read_line(&mut input)
    .context("Failed to read confirmation from stdin")?;
  match input.trim().to_ascii_lowercase().as_str() {
    "y" | "yes" => Ok(()),
    _ => Err(anyhow!("Upgrade aborted by user")),
  }
}

/// Performs a chain upgrade with the provided WASM file
///
/// This function reads the specified WASM file and submits a sudo-wrapped set_code call
/// to upgrade the runtime.
///
/// # Arguments
///
/// * `wasm_path` - Path to the WASM file containing the new runtime code
/// * `assume_yes` - Skip the interactive confirmation prompt
///
/// # Returns
///
/// Returns `Ok(())` on successful upgrade, or an error if the operation fails
pub async fn upgrade_chain(wasm_path: &str, assume_yes: bool) -> Result<()> {
  println!("Starting chain upgrade");

  let details = load_runtime_details(wasm_path)?;
  confirm_runtime(&details, wasm_path, assume_yes)?;

  let tester = PolymeshTester::new()
    .await
    .context("Failed to initialize Polymesh API tester")?;

  let mut sudo = tester
    .sudo
    .clone()
    .ok_or_else(|| anyhow!("No sudo signer found for the connected chain"))?;

  println!("Building runtime upgrade call");
  let set_code = tester
    .api
    .call()
    .system()
    .set_code(details.code)
    .context("Failed to create system.set_code call")?;

  let weight = Weight::from_parts(1_000_000_000, 0);
  println!("Submitting sudo_unchecked_weight upgrade transaction");

  let mut res = tester
    .api
    .call()
    .sudo()
    .sudo_unchecked_weight(set_code.into(), weight)
    .context("Failed to create sudo_unchecked_weight call")?
    .submit_and_watch(&mut sudo)
    .await
    .context("Failed to submit runtime upgrade transaction")?;

  println!("Transaction submitted, waiting for finalization...");
  res
    .wait_finalized()
    .await
    .context("Runtime upgrade transaction was not finalized")?;

  println!("Chain upgrade finalized successfully");
  Ok(())
}

/// Performs a committee-driven chain upgrade using UpgradeCommittee and PolymeshCommittee.
///
/// Reads the new runtime WASM, extracts its spec version, and proposes `System.set_code`
/// through the committee flow. The runtime details are confirmed before proceeding.
pub async fn committee_upgrade(
  wasm_path: &str,
  committee_keys: &[String],
  assume_yes: bool,
) -> Result<()> {
  println!("Starting committee-based chain upgrade");

  let details = load_runtime_details(wasm_path)?;
  confirm_runtime(&details, wasm_path, assume_yes)?;

  let tester = PolymeshTester::new()
    .await
    .context("Failed to initialize Polymesh API tester")?;

  let set_code = tester
    .api
    .call()
    .system()
    .set_code(details.code)
    .context("Failed to build system.set_code call")?
    .into();

  let url = Url(bytes_label(&format!(
    "https://github.com/PolymeshAssociation/Polymesh/releases/tag/v{}",
    details.version
  )));
  let description = PipDescription(bytes_label(&format!("Polymesh v{}", details.version)));

  committee_proposal_flow(
    &tester,
    set_code,
    Some(url),
    Some(description),
    committee_keys,
  )
  .await
}

/// Performs a committee-driven proposal for an arbitrary runtime call.
///
/// The proposal is passed in as hex encoded SCALE call data (with or without a `0x` prefix)
/// and is proposed through the same committee flow as [`committee_upgrade`].
///
/// # Arguments
///
/// * `proposal_hex` - Hex encoded runtime call to propose
/// * `committee_keys` - Committee member keys (private key hex, seed phrase, or //dev shortcut)
/// * `url` - Optional link to a website for proposal discussion
/// * `description` - Optional short description of the proposal
pub async fn committee_proposal(
  proposal_hex: &str,
  committee_keys: &[String],
  url: Option<&str>,
  description: Option<&str>,
) -> Result<()> {
  println!("Starting committee-based proposal");

  let proposal = decode_runtime_call(proposal_hex)?;
  println!("Decoded proposal call: {}", debug_preview(&proposal, 256));

  let tester = PolymeshTester::new()
    .await
    .context("Failed to initialize Polymesh API tester")?;

  let url = url.map(|url| Url(bytes_label(url)));
  let description = description.map(|desc| PipDescription(bytes_label(desc)));

  committee_proposal_flow(&tester, proposal, url, description, committee_keys).await
}

/// Shared committee proposal flow used by [`committee_upgrade`] and [`committee_proposal`].
///
/// Flow:
/// 1. Resolve provided signing keys to on-chain DIDs.
/// 2. Verify committee membership and vote-threshold sufficiency for both committees.
/// 3. Use UpgradeCommittee vote_or_propose to create a committee PIP for the proposal.
/// 4. Use PolymeshCommittee vote_or_propose to approve the committee PIP.
/// 5. Use the PolymeshCommittee release coordinator to reschedule execution to the next block.
async fn committee_proposal_flow(
  tester: &PolymeshTester,
  proposal: RuntimeCall,
  url: Option<Url>,
  description: Option<PipDescription>,
  committee_keys: &[String],
) -> Result<()> {
  if committee_keys.is_empty() {
    return Err(anyhow!("At least one committee key must be provided"));
  }

  println!("Resolving key-to-DID mappings...");
  let mut resolved_keys = Vec::with_capacity(committee_keys.len());
  for key in committee_keys {
    let signer = AccountSigner::from_string(key)
      .with_context(|| format!("Failed to parse committee key: {}", key))?;
    let account = signer.account();
    let Some(did) = tester
      .get_did(account)
      .await
      .with_context(|| format!("Failed to query DID for key: {}", key))?
    else {
      eprintln!("Key is not linked to an on-chain identity: {}", key);
      continue;
    };

    println!("  key: {} -> account: {:?}, did: {:?}", key, account, did);
    resolved_keys.push(CommitteeKey {
      source: key.clone(),
      account,
      did,
      signer,
    });
  }

  for i in 0..resolved_keys.len() {
    for j in (i + 1)..resolved_keys.len() {
      if resolved_keys[i].did == resolved_keys[j].did {
        return Err(anyhow!(
          "Duplicate DID detected across provided keys: {:?}. Provide at most one key per DID",
          resolved_keys[i].did
        ));
      }
    }
  }

  let upgrade_members = tester
    .api
    .query()
    .upgrade_committee()
    .members()
    .await
    .context("Failed to query UpgradeCommittee members")?;
  let upgrade_threshold = tester
    .api
    .query()
    .upgrade_committee()
    .vote_threshold()
    .await
    .context("Failed to query UpgradeCommittee vote threshold")?;

  let polymesh_members = tester
    .api
    .query()
    .polymesh_committee()
    .members()
    .await
    .context("Failed to query PolymeshCommittee members")?;
  let polymesh_threshold = tester
    .api
    .query()
    .polymesh_committee()
    .vote_threshold()
    .await
    .context("Failed to query PolymeshCommittee vote threshold")?;

  let required_upgrade_votes = required_votes(upgrade_members.len(), upgrade_threshold)?;
  let required_polymesh_votes = required_votes(polymesh_members.len(), polymesh_threshold)?;

  let upgrade_key_indexes = matching_key_indexes(&resolved_keys, &upgrade_members);
  let polymesh_key_indexes = matching_key_indexes(&resolved_keys, &polymesh_members);

  println!(
    "UpgradeCommittee: members={}, threshold={}/{}, required_yes_votes={}, matching_keys={}",
    upgrade_members.len(),
    upgrade_threshold.0,
    upgrade_threshold.1,
    required_upgrade_votes,
    upgrade_key_indexes.len()
  );
  println!(
    "PolymeshCommittee: members={}, threshold={}/{}, required_yes_votes={}, matching_keys={}",
    polymesh_members.len(),
    polymesh_threshold.0,
    polymesh_threshold.1,
    required_polymesh_votes,
    polymesh_key_indexes.len()
  );

  if upgrade_key_indexes.len() < required_upgrade_votes {
    return Err(anyhow!(
      "Not enough provided committee keys for UpgradeCommittee: have {}, need {}",
      upgrade_key_indexes.len(),
      required_upgrade_votes
    ));
  }
  if polymesh_key_indexes.len() < required_polymesh_votes {
    return Err(anyhow!(
      "Not enough provided committee keys for PolymeshCommittee: have {}, need {}",
      polymesh_key_indexes.len(),
      required_polymesh_votes
    ));
  }

  let release_coordinator_did = tester
    .api
    .query()
    .polymesh_committee()
    .release_coordinator()
    .await
    .context("Failed to query PolymeshCommittee release coordinator")?
    .ok_or_else(|| anyhow!("PolymeshCommittee release coordinator is not set"))?;

  let release_coordinator_idx = resolved_keys
    .iter()
    .position(|k| k.did == release_coordinator_did)
    .ok_or_else(|| {
      anyhow!(
        "Release coordinator DID {:?} is not in the provided committee keys",
        release_coordinator_did
      )
    })?;

  println!("Release coordinator DID: {:?}", release_coordinator_did);

  println!("Step 1/3: proposing through UpgradeCommittee...");
  let mut pip_id: Option<PipId> = None;
  for (vote_idx, key_idx) in upgrade_key_indexes
    .iter()
    .take(required_upgrade_votes)
    .enumerate()
  {
    let key = &mut resolved_keys[*key_idx];
    println!(
      "  UpgradeCommittee vote {}/{} from DID {:?} (account {:?})",
      vote_idx + 1,
      required_upgrade_votes,
      key.did,
      key.account
    );

    let propose_pip = tester
      .api
      .call()
      .pips()
      .propose(proposal.clone(), 0, url.clone(), description.clone())
      .context("Failed to build pips.propose call")?;
    let committee_vote = tester
      .api
      .call()
      .upgrade_committee()
      .vote_or_propose(true, propose_pip.into())
      .context("Failed to build UpgradeCommittee.vote_or_propose call")?;

    let mut res = committee_vote
      .submit_and_watch(&mut key.signer)
      .await
      .with_context(|| {
        format!(
          "Failed to submit UpgradeCommittee vote from key {}",
          key.source
        )
      })?;

    if let Some(events) = res
      .events()
      .await
      .context("Failed to load transaction events")?
    {
      if let Some(id) = pip_id_from_events(&events.0) {
        pip_id = Some(id);
      }
    }

    res.wait_finalized().await.with_context(|| {
      format!(
        "UpgradeCommittee vote from key {} was not finalized",
        key.source
      )
    })?;
  }

  let pip_id = pip_id.ok_or_else(|| {
    anyhow!(
      "Upgrade committee proposal did not emit Pips.ProposalCreated; unable to determine PipId"
    )
  })?;
  println!("Created committee PIP id: {:?}", pip_id);

  println!("Step 2/3: approving committee PIP through PolymeshCommittee...");
  let mut scheduled_block: Option<u32> = None;
  for (vote_idx, key_idx) in polymesh_key_indexes
    .iter()
    .take(required_polymesh_votes)
    .enumerate()
  {
    let key = &mut resolved_keys[*key_idx];
    println!(
      "  PolymeshCommittee vote {}/{} from DID {:?} (account {:?})",
      vote_idx + 1,
      required_polymesh_votes,
      key.did,
      key.account
    );

    let approve_pip = tester
      .api
      .call()
      .pips()
      .approve_committee_proposal(pip_id.clone())
      .context("Failed to build pips.approve_committee_proposal call")?;
    let committee_vote = tester
      .api
      .call()
      .polymesh_committee()
      .vote_or_propose(true, approve_pip.into())
      .context("Failed to build PolymeshCommittee.vote_or_propose call")?;

    let mut res = committee_vote
      .submit_and_watch(&mut key.signer)
      .await
      .with_context(|| {
        format!(
          "Failed to submit PolymeshCommittee vote from key {}",
          key.source
        )
      })?;

    if let Some(events) = res
      .events()
      .await
      .context("Failed to load transaction events")?
    {
      for rec in &events.0 {
        if let RuntimeEvent::Pips(PipsEvent::ExecutionScheduled(_, scheduled_pip_id, block)) =
          &rec.event
        {
          if *scheduled_pip_id == pip_id {
            scheduled_block = Some(*block);
          }
        }
      }
    }

    res.wait_finalized().await.with_context(|| {
      format!(
        "PolymeshCommittee vote from key {} was not finalized",
        key.source
      )
    })?;
  }

  println!(
    "Committee PIP approved and scheduled{}",
    scheduled_block
      .map(|b| format!(" at block {}", b))
      .unwrap_or_default()
  );

  println!("Step 3/3: rescheduling execution to the next block as release coordinator...");
  let release_key = &mut resolved_keys[release_coordinator_idx];
  let reschedule = tester
    .api
    .call()
    .pips()
    .reschedule_execution(pip_id.clone(), None)
    .context("Failed to build pips.reschedule_execution call")?;

  let mut res = reschedule
    .submit_and_watch(&mut release_key.signer)
    .await
    .with_context(|| {
      format!(
        "Failed to submit pips.reschedule_execution as release coordinator key {}",
        release_key.source
      )
    })?;

  res
    .wait_finalized()
    .await
    .context("Reschedule execution transaction was not finalized")?;

  println!(
    "Committee proposal flow completed successfully for PipId {:?}",
    pip_id
  );
  Ok(())
}
