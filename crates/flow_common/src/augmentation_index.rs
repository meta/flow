/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::FileKey;

/// What the name of a top-level TypeScript `declare module` block resolves to from its file, like
/// an import of the name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModuleAugmentationTarget {
    File(FileKey),
    /// A name that resolves to no module file names a library `declare module`.
    Library(FlowSmolStr),
}

/// Cross-file index of TS `declare global` and `declare module` augmentations.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize
)]
pub struct AugmentationIndex {
    /// All source files that have packed augmentations.
    pub augmentation_files: BTreeSet<FileKey>,

    /// Source files that the builtins read, in `FileKey` order: those whose
    /// `type_sig.global_augmentations` is `Some(...)`, `.d.ts` files with `export as namespace`
    /// and imports, those with `declare module` blocks, and the modules that the blocks augment.
    pub global_augmentation_files: BTreeSet<FileKey>,

    /// For each source file with `declare module` blocks, what the names of the blocks that
    /// resolve resolve to.
    pub module_augmentations: BTreeMap<FileKey, BTreeMap<FlowSmolStr, ModuleAugmentationTarget>>,
}

impl AugmentationIndex {
    pub fn is_empty(&self) -> bool {
        self.augmentation_files.is_empty() && self.global_augmentation_files.is_empty()
    }

    pub fn has_global_or_builtin_augmentations(&self) -> bool {
        !self.global_augmentation_files.is_empty()
    }

    /// The modules that `declare module` blocks augment.
    pub fn augmented_files(&self) -> BTreeSet<FileKey> {
        self.module_augmentations
            .values()
            .flat_map(|targets| targets.values())
            .filter_map(|target| match target {
                ModuleAugmentationTarget::File(file) => Some(file.dupe()),
                ModuleAugmentationTarget::Library(_) => None,
            })
            .collect()
    }
}
