/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;

use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::file_key::FileKey;

/// What the name of a top-level TypeScript `declare module` block resolves to from its file, like
/// an import of the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleAugmentationTarget {
    File(FileKey),
    /// A name that resolves to no module file names a library `declare module`.
    Library(FlowSmolStr),
}

/// Cross-file index of TS `declare global` (and later `declare module`) augmentations.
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

    /// Source files whose `type_sig.global_augmentations` is `Some(...)`, in `FileKey` order.
    pub global_augmentation_files: BTreeSet<FileKey>,
}

impl AugmentationIndex {
    pub fn is_empty(&self) -> bool {
        self.augmentation_files.is_empty()
    }

    pub fn has_global_or_builtin_augmentations(&self) -> bool {
        !self.global_augmentation_files.is_empty()
    }
}
