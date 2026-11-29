//! Storage entries with `Compact` keys or values must keep the `Compact` wrapper in the
//! generated API, because storage keys and values are encoded and decoded directly
//! (there is no field to carry a `#[codec(compact)]` attribute).
//!
//! No current Polymesh runtime has a `Compact` storage key, so this test adds two maps to the
//! checked-in v8.2.1 metadata and checks the generated query functions:
//! `TestCompactMap: map Compact<u32> => Compact<u32>` and
//! `TestCompactDoubleMap: double_map (Compact<u32>, u32) => Compact<u32>`.
//!
//! The generated code hashes `key.encode()`, so with a `Compact<u32>` key the hashed bytes are
//! the compact encoding, as in the runtime (`1` is `04`); with a plain `u32` they were the
//! 4-byte encoding (`01000000`), which is a different storage key.

use codec::Decode;
use frame_metadata::{
  v14::{StorageEntryMetadata, StorageEntryModifier, StorageEntryType, StorageHasher},
  RuntimeMetadata, RuntimeMetadataPrefixed,
};
use scale_info::{
  form::PortableForm, Path, PortableRegistry, PortableType, Type, TypeDef, TypeDefPrimitive,
  TypeDefTuple,
};

const METADATA: &[u8] = include_bytes!("../../../specs/polymesh_dev_spec_8002010.meta");

fn find_type(types: &PortableRegistry, f: impl Fn(&TypeDef<PortableForm>) -> bool) -> u32 {
  types
    .types
    .iter()
    .find(|ty| f(&ty.ty.type_def))
    .map(|ty| ty.id)
    .expect("metadata has the type")
}

fn map(
  name: &str,
  hashers: Vec<StorageHasher>,
  key: u32,
  value: u32,
) -> StorageEntryMetadata<PortableForm> {
  StorageEntryMetadata {
    name: name.into(),
    modifier: StorageEntryModifier::Optional,
    ty: StorageEntryType::Map {
      hashers,
      key: key.into(),
      value: value.into(),
    },
    default: vec![0],
    docs: vec![],
  }
}

/// Generate the API with the two test maps added to the first pallet that has storage, and
/// return the code with whitespace removed.
fn generate_with_compact_maps() -> String {
  let mut metadata = RuntimeMetadataPrefixed::decode(&mut &METADATA[..]).expect("decode metadata");
  let RuntimeMetadata::V14(md) = &mut metadata.1 else {
    panic!("expected V14 metadata");
  };
  let u32_id = find_type(&md.types, |def| {
    matches!(def, TypeDef::Primitive(TypeDefPrimitive::U32))
  });
  let compact_u32 = find_type(&md.types, |def| match def {
    TypeDef::Compact(compact) => compact.type_param.id == u32_id,
    _ => false,
  });
  // The `(Compact<u32>, u32)` key tuple of the double map.
  let tuple_id = md.types.types.len() as u32;
  md.types.types.push(PortableType {
    id: tuple_id,
    ty: Type {
      path: Path::default(),
      type_params: vec![],
      type_def: TypeDef::Tuple(TypeDefTuple {
        fields: vec![compact_u32.into(), u32_id.into()],
      }),
      docs: vec![],
    },
  });

  let pallet = md
    .pallets
    .iter_mut()
    .find(|p| p.storage.is_some())
    .expect("a pallet with storage");
  let storage = pallet.storage.as_mut().unwrap();
  storage.entries.push(map(
    "TestCompactMap",
    vec![StorageHasher::Blake2_128Concat],
    compact_u32,
    compact_u32,
  ));
  storage.entries.push(map(
    "TestCompactDoubleMap",
    vec![StorageHasher::Blake2_128Concat, StorageHasher::Twox64Concat],
    tuple_id,
    compact_u32,
  ));

  let code = polymesh_api_codegen::generate(metadata)
    .expect("generate")
    .to_string();
  code.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn compact_storage_keys_keep_compact_wrapper() {
  let code = generate_with_compact_maps();
  let expected = [
    // Query: the key is hashed as `Compact<u32>`, and the value decoded as one.
    "pubasyncfntest_compact_map(&self,key_0:::codec::Compact<u32>,)\
     ->::polymesh_api_client::error::Result<Option<::codec::Compact<u32>>>",
    // Paged query: returned keys are decoded as `Compact<u32>`.
    "pubfntest_compact_map(&self,)\
     ->::polymesh_api_client::StoragePaged<::codec::Compact<u32>,::codec::Compact<u32>>",
    // Double map query: each key of the tuple keeps its own type.
    "pubasyncfntest_compact_double_map(&self,key_0:::codec::Compact<u32>,key_1:u32,)",
    // Paged double map: the prefix key is hashed as `Compact<u32>`, and the last key decoded
    // as `u32`.
    "pubfntest_compact_double_map(&self,key_0:::codec::Compact<u32>,)\
     ->::polymesh_api_client::StoragePaged<u32,::codec::Compact<u32>>",
  ];
  for expected in expected {
    assert!(code.contains(expected), "missing `{expected}`");
  }
}
