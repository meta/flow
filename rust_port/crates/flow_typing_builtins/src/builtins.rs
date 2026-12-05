/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocFuzzyMap;
use flow_common::flow_import_specifier::Userland;
use flow_common::flow_import_specifier::WildcardModulePattern;
use flow_common::flow_import_specifier::collect_wildcard_patterns;
use flow_common::flow_import_specifier::find_wildcard_match;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_lazy::ContextFamily;
use flow_typing_type::type_::ModuleType;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::constraint::forcing_state::ModuleTypeForcingState;

pub type LazyVal<CX> = Rc<flow_lazy::Lazy<CX, (ALoc, Type)>>;

pub type LazyModule<CX> = (Reason, ModuleTypeForcingState<CX>);

pub type WildcardModules<CX> = Rc<Vec<(WildcardModulePattern, FlowSmolStr, LazyModule<CX>)>>;

/// Reads a builtin into the context that asked for it.
pub type ReadBuiltin<CX, B, T> =
    Rc<dyn for<'a> Fn(&mut <CX as ContextFamily>::Context<'a>, &B) -> T>;

pub struct Builtins<CX: ContextFamily> {
    original_global_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    original_global_types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    original_global_modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
    wildcard_global_modules: WildcardModules<CX>,
    /// UMD globals declared with `export as namespace`. They never shadow the globals above.
    original_global_umd_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
    read_value: ReadBuiltin<CX, LazyVal<CX>, (ALoc, Type)>,
    read_module: ReadBuiltin<CX, LazyModule<CX>, (Reason, Result<ModuleType, Type>)>,
    /// The qualified names of the members of library namespaces, keyed by their definitions.
    pub namespace_members: Rc<ALocFuzzyMap<FlowSmolStr>>,
}

impl<CX: ContextFamily> std::fmt::Debug for Builtins<CX> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Builtins")
            .field(
                "original_global_values",
                &format!("<{} entries>", self.original_global_values.len()),
            )
            .field(
                "original_global_types",
                &format!("<{} entries>", self.original_global_types.len()),
            )
            .field(
                "original_global_modules",
                &format!("<{} entries>", self.original_global_modules.len()),
            )
            .field(
                "wildcard_global_modules",
                &format!("<{} entries>", self.wildcard_global_modules.len()),
            )
            .field(
                "original_global_umd_values",
                &format!("<{} entries>", self.original_global_umd_values.len()),
            )
            .finish()
    }
}

impl<CX: ContextFamily> Builtins<CX> {
    pub fn builtin_ordinary_name_set(&self) -> BTreeSet<FlowSmolStr> {
        let mut result = BTreeSet::new();
        for k in self.original_global_values.keys() {
            result.insert(k.dupe());
        }
        for k in self.original_global_types.keys() {
            result.insert(k.dupe());
        }
        result
    }

    pub fn builtin_modules_set(&self) -> BTreeSet<FlowSmolStr> {
        self.original_global_modules
            .keys()
            .filter(|k| !k.contains('*'))
            .duped()
            .collect()
    }

    /// Reads the global value `name` into `cx`. Each read forces and copies it again, so the
    /// context memoizes the result.
    pub fn read_value_opt(&self, cx: &mut CX::Context<'_>, name: &str) -> Option<(ALoc, Type)> {
        let lazy_val = self.original_global_values.get(name)?;
        Some((self.read_value)(cx, lazy_val))
    }

    /// Reads the global type `name` into `cx`, like [Builtins::read_value_opt].
    pub fn read_type_opt(&self, cx: &mut CX::Context<'_>, name: &str) -> Option<(ALoc, Type)> {
        let lazy_val = self.original_global_types.get(name)?;
        Some((self.read_value)(cx, lazy_val))
    }

    /// Reads the UMD global `name` into `cx`, like [Builtins::read_value_opt].
    pub fn read_umd_value_opt(&self, cx: &mut CX::Context<'_>, name: &str) -> Option<(ALoc, Type)> {
        let lazy_val = self.original_global_umd_values.get(name)?;
        Some((self.read_value)(cx, lazy_val))
    }

    /// Resolves `name` to the canonical declared module name, checking exact
    /// `declare module` names first and then the most specific matching wildcard.
    pub fn resolve_module_name(&self, name: &Userland) -> Option<FlowSmolStr> {
        if let Some((key, _)) = self.original_global_modules.get_key_value(name.as_str()) {
            return Some(key.dupe());
        }
        find_wildcard_match(&self.wildcard_global_modules, name.as_str())
            .map(|(canonical, _)| canonical.dupe())
    }

    /// Reads the global module declared under the exact name `name` into `cx`.
    pub fn read_exact_module_opt(
        &self,
        cx: &mut CX::Context<'_>,
        name: &str,
    ) -> Option<(Reason, Result<ModuleType, Type>)> {
        let lazy_module = self.original_global_modules.get(name)?;
        Some((self.read_module)(cx, lazy_module))
    }

    /// Builtins read in the context that forces them.
    pub fn of_name_map(
        values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
    ) -> Self {
        let wildcard_modules = Rc::new(collect_wildcard_patterns(
            modules.iter().map(|(k, v)| (k.dupe(), v.clone())),
        ));
        Self::of_name_map_with_readers(
            Rc::new(|cx: &mut CX::Context<'_>, lazy_val: &LazyVal<CX>| {
                lazy_val.get_forced(cx).clone()
            }),
            Rc::new(
                |cx: &mut CX::Context<'_>, (reason, forcing_state): &LazyModule<CX>| {
                    let module = forcing_state.force(cx, |_cx, r| Err(any_t::error(r.dupe())));
                    (reason.dupe(), module)
                },
            ),
            values,
            types,
            modules,
            wildcard_modules,
            FlowOrdMap::new(),
            Rc::default(),
        )
    }

    /// Builtins whose lazy values belong to another context, which `read_value` and
    /// `read_module` force and copy into the context asking for them.
    pub fn of_name_map_with_readers(
        read_value: ReadBuiltin<CX, LazyVal<CX>, (ALoc, Type)>,
        read_module: ReadBuiltin<CX, LazyModule<CX>, (Reason, Result<ModuleType, Type>)>,
        values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        types: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        modules: FlowOrdMap<FlowSmolStr, LazyModule<CX>>,
        wildcard_modules: WildcardModules<CX>,
        umd_values: FlowOrdMap<FlowSmolStr, LazyVal<CX>>,
        namespace_members: Rc<ALocFuzzyMap<FlowSmolStr>>,
    ) -> Self {
        Builtins {
            original_global_values: values,
            original_global_types: types,
            original_global_modules: modules,
            wildcard_global_modules: wildcard_modules,
            original_global_umd_values: umd_values,
            read_value,
            read_module,
            namespace_members,
        }
    }

    pub fn empty() -> Self {
        Self::of_name_map(FlowOrdMap::new(), FlowOrdMap::new(), FlowOrdMap::new())
    }
}

impl<CX: ContextFamily> Default for Builtins<CX> {
    fn default() -> Self {
        Self::empty()
    }
}
