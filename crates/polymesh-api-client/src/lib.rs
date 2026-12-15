#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod basic_types;
pub use basic_types::*;

pub mod error;
pub use error::*;

pub mod rpc;

pub mod block;
pub use block::*;

/// Signature types shared with the Polymesh runtime.  Experimental.
#[cfg(feature = "experimental_pqc")]
pub use polymesh_signatures as signatures;
#[cfg(feature = "experimental_pqc")]
pub use polymesh_signatures::{fn_dsa512, ml_dsa65, ml_dsa87};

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
