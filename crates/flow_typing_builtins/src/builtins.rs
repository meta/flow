/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocFuzzyMap;
use flow_common::augmentation_index::AugmentationIndex;
use flow_common::augmentation_index::ModuleAugmentationTarget;
use flow_common::flow_import_specifier::Userland;
use flow_common::flow_import_specifier::WildcardModulePattern;
use flow_common::flow_import_specifier::collect_wildcard_patterns;
use flow_common::flow_import_specifier::find_wildcard_match;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_lazy::ContextFamily;
use flow_parser::file_key::FileKey;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::constraint::forcing_state::ModuleTypeForcingState;

pub type LazyVal<CX> = Rc<flow_lazy::Lazy<CX, (ALoc, Type)>>;

pub type LazyModule<CX> = (Reason, ModuleTypeForcingState<CX>);

/// The names the builtins bind, without their types.
#[derive(Debug, Default)]
pub struct BuiltinNames {
    global_values: FlowOrdSet<FlowSmolStr>,
    /// Global names that bind a type in TypeScript (both global types and type-binding entries in
    /// `global_values`, such as classes/enums/namespaces).
    global_types: FlowOrdSet<FlowSmolStr>,
    global_umd_values: FlowOrdSet<FlowSmolStr>,
    global_modules: FlowOrdSet<FlowSmolStr>,
    wildcard_global_modules: Vec<(WildcardModulePattern, FlowSmolStr, ())>,
    augmented_modules: FlowOrdSet<FileKey>,
    augmented_module_type_names: FlowOrdMap<FileKey, FlowOrdSet<FlowSmolStr>>,
    global_module_type_names: FlowOrdMap<FlowSmolStr, FlowOrdSet<FlowSmolStr>>,
    /// What the names of the `declare module` blocks of each source file resolve to.
    augmentation_index: Arc<AugmentationIndex>,
    /// The qualified names of the members of library namespaces, keyed by their definitions.
    pub namespace_members: ALocFuzzyMap<FlowSmolStr>,
}

impl BuiltinNames {
    pub fn builtin_ordinary_name_set(&self) -> BTreeSet<FlowSmolStr> {
        self.global_values
            .iter()
            .chain(self.global_types.iter())
            .chain(self.global_umd_values.iter())
            .duped()
            .collect()
    }

    pub fn builtin_modules_set(&self) -> BTreeSet<FlowSmolStr> {
        self.global_modules
            .iter()
            .filter(|k| !k.contains('*'))
            .duped()
            .collect()
    }

    pub fn has_value(&self, name: &str) -> bool {
        self.global_values.contains(name)
    }

    pub fn has_type(&self, name: &str) -> bool {
        self.global_types.contains(name)
    }

    pub fn has_module_augmentation_packed_type(
        &self,
        file: &FileKey,
        module: &str,
        name: &str,
    ) -> bool {
        match self.module_augmentation_target(file, module) {
            Some(ModuleAugmentationTarget::File(target)) => self
                .augmented_module_type_names
                .get(target)
                .is_some_and(|names| names.contains(name)),
            Some(ModuleAugmentationTarget::Library(lib_module)) => self
                .global_module_type_names
                .get(lib_module.as_str())
                .is_some_and(|names| names.contains(name)),
            None => false,
        }
    }

    /// Resolves `name` to the canonical declared module name, checking exact
    /// `declare module` names first and then the most specific matching wildcard.
    pub fn resolve_module_name(&self, name: &Userland) -> Option<FlowSmolStr> {
        if self.global_modules.contains(name.as_str()) {
            return Some(FlowSmolStr::new(name.as_str()));
        }
        find_wildcard_match(&self.wildcard_global_modules, name.as_str())
            .map(|(canonical, ())| canonical.dupe())
    }

    /// The module that the top-level `declare module` block `name` of `file` augments.
    pub fn module_augmentation_target(
        &self,
        file: &FileKey,
        name: &str,
    ) -> Option<&ModuleAugmentationTarget> {
        self.augmentation_index
            .module_augmentations
            .get(file)?
            .get(name)
    }

    /// Whether `declare module` blocks augment the source module `file`.
    pub fn is_augmented_module(&self, file: &FileKey) -> bool {
        self.augmented_modules.contains(file)
    }

    /// Whether the top-level `declare module` block `name` of `file` augments a module.
    pub fn augments_module(&self, file: &FileKey, name: &str) -> bool {
        match self.module_augmentation_target(file, name) {
            Some(ModuleAugmentationTarget::File(target)) => self.augmented_modules.contains(target),
            Some(ModuleAugmentationTarget::Library(module)) => {
                self.global_modules.contains(module.as_str())
            }
            None => false,
        }
    }
}

/// The builtins, whose types are merged into the context they belong to when they are forced.
pub struct Builtins<CX: ContextFamily> {
    names: Rc<BuiltinNames>,
    global_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    global_types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    global_modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
    /// UMD globals declared with `export as namespace`. They never shadow the globals above.
    global_umd_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    /// Source modules that TypeScript `declare module` blocks augment, with the blocks merged in.
    augmented_modules: FlowOrdMap<FileKey, LazyModule<CX>>,
}

impl<CX: ContextFamily> std::fmt::Debug for Builtins<CX> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Builtins")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

impl<CX: ContextFamily> Builtins<CX> {
    pub fn names(&self) -> &Rc<BuiltinNames> {
        &self.names
    }

    pub fn global_value(&self, name: &str) -> Option<&LazyVal<CX>> {
        self.global_values.get(name)
    }

    pub fn global_type(&self, name: &str) -> Option<&LazyVal<CX>> {
        self.global_types.get(name)
    }

    /// The UMD global `name`.
    pub fn global_umd_value(&self, name: &str) -> Option<&LazyVal<CX>> {
        self.global_umd_values.get(name)
    }

    /// The global module declared under the exact name `name`.
    pub fn global_module(&self, name: &str) -> Option<&LazyModule<CX>> {
        self.global_modules.get(name)
    }

    /// The source module `file`, with the `declare module` blocks that augment it merged in.
    pub fn augmented_module(&self, file: &FileKey) -> Option<&LazyModule<CX>> {
        self.augmented_modules.get(file)
    }

    pub fn of_name_map(
        values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
    ) -> Self {
        let global_type_names = types.keys().duped().collect();
        Self::new(
            values,
            types,
            global_type_names,
            modules,
            FlowOrdMap::new(),
            ALocFuzzyMap::default(),
            FlowOrdMap::new(),
            FlowOrdMap::new(),
            FlowOrdMap::new(),
            Arc::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        global_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        global_types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        global_type_names: FlowOrdSet<FlowSmolStr>,
        global_modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
        global_umd_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        namespace_members: ALocFuzzyMap<FlowSmolStr>,
        augmented_modules: FlowOrdMap<FileKey, LazyModule<CX>>,
        augmented_module_type_names: FlowOrdMap<FileKey, FlowOrdSet<FlowSmolStr>>,
        global_module_type_names: FlowOrdMap<FlowSmolStr, FlowOrdSet<FlowSmolStr>>,
        augmentation_index: Arc<AugmentationIndex>,
    ) -> Self {
        let names = BuiltinNames {
            global_values: global_values.keys().duped().collect(),
            global_types: global_type_names,
            global_umd_values: global_umd_values.keys().duped().collect(),
            global_modules: global_modules.keys().duped().collect(),
            wildcard_global_modules: collect_wildcard_patterns(
                global_modules.keys().map(|name| (name.dupe(), ())),
            ),
            augmented_modules: augmented_modules.keys().duped().collect(),
            augmented_module_type_names,
            global_module_type_names,
            augmentation_index,
            namespace_members,
        };
        Builtins {
            names: Rc::new(names),
            global_values,
            global_types,
            global_modules,
            global_umd_values,
            augmented_modules,
        }
    }
}
