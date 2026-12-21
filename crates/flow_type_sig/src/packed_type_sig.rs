/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;

use flow_common::flow_import_specifier::Userland;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::FileKey;

use crate::compact_table::Index;
use crate::compact_table::Table;
use crate::type_sig_pack::ModuleKind;
use crate::type_sig_pack::Packed;
use crate::type_sig_pack::PackedDef;
use crate::type_sig_pack::Pattern;
use crate::type_sig_pack::RemoteRef;

/// A requested binding's location in the compact targeted signature tables.
#[derive(Debug, Clone, Copy, Hash, serde::Serialize, serde::Deserialize)]
pub enum TargetedRoot<Loc> {
    LocalDef(Index<Loc>),
    RemoteRef(Index<Loc>),
}

/// A local-only signature and the requested bindings retained within it.
#[derive(Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct TargetedModule<Loc: Ord> {
    pub module: Module<Loc>,
    pub roots: BTreeMap<Loc, TargetedRoot<Loc>>,
}

/// Declarations contributed to the global scope by top-level `declare global` blocks
/// in a TypeScript external module.
#[derive(Debug, Clone, Hash, serde::Serialize, serde::Deserialize)]
pub struct GlobalAugmentations<Loc> {
    pub values: BTreeMap<FlowSmolStr, Index<PackedDef<Loc>>>,
    pub types: BTreeMap<FlowSmolStr, Index<PackedDef<Loc>>>,
}

/// Declarations contributed to a target module by top-level `declare module "spec"` blocks
/// in a TypeScript external module.
#[derive(Debug, Clone, Hash, serde::Serialize, serde::Deserialize)]
pub struct ModuleAugmentation<Loc> {
    pub loc: Loc,
    pub module_ref: Index<Userland>,
    pub values: BTreeMap<FlowSmolStr, Index<PackedDef<Loc>>>,
    pub types: BTreeMap<FlowSmolStr, Index<PackedDef<Loc>>>,
}

#[derive(Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct Module<Loc> {
    pub module_kind: ModuleKind<Index<Loc>>,
    pub module_refs: Table<Userland>,
    pub local_defs: Table<PackedDef<Index<Loc>>>,
    pub dirty_local_defs: Box<[u32]>,
    pub remote_refs: Table<RemoteRef<Index<Loc>>>,
    pub pattern_defs: Table<Packed<Index<Loc>>>,
    pub dirty_pattern_defs: Box<[u32]>,
    pub patterns: Table<Pattern<Index<Loc>>>,
    pub global_augmentations: Option<Box<GlobalAugmentations<Index<Loc>>>>,
    pub module_augmentations: Box<[ModuleAugmentation<Index<Loc>>]>,
}

#[derive(Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct ModuleDef<Loc> {
    pub loc: Loc,
    pub module_kind: ModuleKind<Loc>,
}

#[derive(Debug, Hash, serde::Serialize, serde::Deserialize)]
pub struct Builtins<Loc> {
    pub module_refs: Table<Userland>,
    /// Importing file for `module_refs[idx]` when originating from a source `declare global`
    /// augmentation file, so relative specifiers resolve against the augmenting file's directory.
    pub module_ref_sources: BTreeMap<usize, FileKey>,
    pub local_defs: Table<PackedDef<Index<Loc>>>,
    pub remote_refs: Table<RemoteRef<Index<Loc>>>,
    pub pattern_defs: Table<Packed<Index<Loc>>>,
    pub patterns: Table<Pattern<Index<Loc>>>,
    pub global_values: BTreeMap<FlowSmolStr, Index<PackedDef<Index<Loc>>>>,
    pub global_types: BTreeMap<FlowSmolStr, Index<PackedDef<Index<Loc>>>>,
    pub global_modules: BTreeMap<FlowSmolStr, ModuleDef<Index<Loc>>>,
    /// Modules declaring a UMD global with `export as namespace`, keyed by the global name.
    pub global_umd_modules: BTreeMap<FlowSmolStr, ModuleDef<Index<Loc>>>,
    /// Source modules that TypeScript `declare module` blocks augment, with the blocks merged in.
    pub augmented_modules: BTreeMap<FileKey, ModuleDef<Index<Loc>>>,
}
