#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod basic_types;
pub use basic_types::*;

pub mod error;
pub use error::*;

pub mod rpc;

pub mod block;
pub use block::*;

/// The post-quantum key pairs the chain accepts.  Experimental.
#[cfg(feature = "experimental_pqc")]
pub use sp_core::{
  fn_dsa1024, fn_dsa512, ml_dsa44, ml_dsa65, ml_dsa87, slh_dsa_sha2_128s, slh_dsa_sha2_192s,
  slh_dsa_sha2_256s,
};
/// Substrate's post-quantum account signatures (`sp_runtime::pq`), including the client signing
/// helpers (`pq::signing`).  Experimental.
#[cfg(feature = "experimental_pqc")]
pub use sp_runtime::pq;
/// A hybrid key pair (classical + post-quantum).  Experimental.
#[cfg(all(feature = "experimental_pqc", feature = "std"))]
pub use sp_runtime::pq::signing::HybridPair;

pub mod signer;
pub use signer::*;

#[cfg(feature = "std")]
pub mod lockable_signer;
#[cfg(feature = "std")]
pub use lockable_signer::*;

pub mod transaction;
pub use transaction::*;

pub mod storage;
pub use storage::*;

pub mod client;
pub use client::*;

pub mod serde_impl;

#[cfg(feature = "type_info")]
pub mod type_def;

#[cfg(feature = "type_info")]
pub mod type_codec;

#[cfg(feature = "type_info")]
pub mod schema;

#[cfg(feature = "type_info")]
pub mod metadata;
