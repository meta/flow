/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! New Environment:
//! New environment maps locs to types using the ssa builder

use std::rc::Rc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::vector::FlowVector;
use flow_env_builder::env_api::DefLocType;
use flow_env_builder::env_api::EnvInfo;
use flow_env_builder::env_api::EnvKey;
use flow_env_builder::env_api::EnvMap;
use flow_env_builder::name_def_types::EnvEntriesMap;
use flow_env_builder::name_def_types::HintMap;
use flow_env_builder::name_def_types::ScopeKind;
use flow_lazy::ContextFamily;
use flow_parser::loc_sig::LocSig;
use flow_typing_type::type_::ClassBinding;
use flow_typing_type::type_::LazyHintT;
use flow_typing_type::type_::PredFuncallInfo;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_util::mod_reason_of_t;

pub struct TypeEntry<CX: ContextFamily = ()> {
    pub t: Type,
    pub state: Rc<flow_lazy::Lazy<CX, Type>>,
    /// For a parameter whose type mentions type parameters in scope where it is bound, what a
    /// type-position read of it instantiates, and those type parameters (see
    /// `flow_js_utils::param_type_view`).
    pub type_view: Option<ParamTypeView<CX>>,
}

pub type ParamTypeView<CX> = Rc<flow_lazy::Lazy<CX, Option<(Type, Rc<[(SubstName, Type)]>)>>>;

impl<CX: ContextFamily> Clone for TypeEntry<CX> {
    fn clone(&self) -> Self {
        TypeEntry {
            t: self.t.clone(),
            state: self.state.clone(),
            type_view: self.type_view.clone(),
        }
    }
}

type LazyResult<CX, T> =
    Rc<flow_lazy::Lazy<CX, Result<T, flow_utils_concurrency::job_error::JobError>>>;

/// Lazily-resolved information about a call site whose callee might be a
/// predicate function, split into two stages.
///
/// Deciding whether the callee is a predicate function only needs `callee`.
/// Most call sites are not predicate functions, so `full` -- which additionally
/// converts the type arguments and types every call argument -- is only forced
/// once that check has passed. `full` reuses `callee`'s result, so the callee is
/// typed at most once.
pub struct PredFuncLazy<CX: ContextFamily> {
    pub callee: LazyResult<CX, Type>,
    pub full: LazyResult<CX, PredFuncallInfo>,
}

impl<CX: ContextFamily> Clone for PredFuncLazy<CX> {
    fn clone(&self) -> Self {
        PredFuncLazy {
            callee: self.callee.dupe(),
            full: self.full.dupe(),
        }
    }
}

impl<CX: ContextFamily> Dupe for PredFuncLazy<CX> {}

pub struct LocEnv<CX: ContextFamily = ()> {
    pub types: EnvMap<ALoc, TypeEntry<CX>>,
    pub tparams: EnvMap<ALoc, (SubstName, TypeParam, Type)>,
    pub class_bindings: EnvMap<ALoc, ClassBinding>,
    pub class_stack: FlowVector<ALoc>,
    pub scope_kind: ScopeKind,
    pub ast_hint_map: HintMap,
    pub hint_map: EnvMap<ALoc, LazyHintT<CX>>,
    pub var_info: Rc<EnvInfo<ALoc>>,
    pub pred_func_map: FlowOrdMap<ALoc, PredFuncLazy<CX>>,
    pub name_defs: EnvEntriesMap,
}

impl<CX: ContextFamily> Clone for LocEnv<CX> {
    fn clone(&self) -> Self {
        LocEnv {
            types: self.types.clone(),
            tparams: self.tparams.clone(),
            class_bindings: self.class_bindings.clone(),
            class_stack: self.class_stack.clone(),
            scope_kind: self.scope_kind.clone(),
            ast_hint_map: self.ast_hint_map.clone(),
            hint_map: self.hint_map.clone(),
            var_info: self.var_info.clone(),
            pred_func_map: self.pred_func_map.clone(),
            name_defs: self.name_defs.clone(),
        }
    }
}

impl<CX: ContextFamily> LocEnv<CX> {
    pub fn initialize(&mut self, def_loc_kind: DefLocType, loc: ALoc, state: TypeEntry<CX>) {
        let key = EnvKey::new(def_loc_kind, loc.dupe());
        if self.types.contains_key(&key) {
            panic!("{} already initialized", loc.debug_to_string(true));
        }
        self.types.insert(key, state);
    }

    pub fn update_reason(&mut self, def_loc_kind: DefLocType, loc: ALoc, reason: Reason) {
        let f = |_: Reason| reason.dupe();
        let key = EnvKey::new(def_loc_kind, loc);
        match self.types.get(&key) {
            Some(TypeEntry {
                t,
                state,
                type_view,
            }) => {
                let new_entry = TypeEntry {
                    t: mod_reason_of_t(&f, t),
                    state: state.dupe(),
                    type_view: type_view.clone(),
                };
                self.types.insert(key, new_entry);
            }
            None => panic!("Cannot update reason on non-existent entry"),
        }
    }

    pub fn update_state(
        &mut self,
        def_loc_kind: DefLocType,
        loc: ALoc,
        state: flow_lazy::Lazy<CX, Type>,
    ) {
        let key = EnvKey::new(def_loc_kind, loc);
        match self.types.get(&key) {
            Some(TypeEntry { t, type_view, .. }) => {
                let new_entry = TypeEntry {
                    t: t.dupe(),
                    state: Rc::new(state),
                    type_view: type_view.clone(),
                };
                self.types.insert(key, new_entry);
            }
            None => panic!("Cannot update state on non-existent entry"),
        }
    }

    pub fn set_type_view(&mut self, def_loc_kind: DefLocType, loc: ALoc, view: ParamTypeView<CX>) {
        let key = EnvKey::new(def_loc_kind, loc);
        match self.types.get(&key) {
            Some(TypeEntry { t, state, .. }) => {
                let new_entry = TypeEntry {
                    t: t.dupe(),
                    state: state.dupe(),
                    type_view: Some(view),
                };
                self.types.insert(key, new_entry);
            }
            None => panic!("Cannot set the type view of a non-existent entry"),
        }
    }

    pub fn find_write(&self, def_loc_kind: DefLocType, loc: ALoc) -> Option<&TypeEntry<CX>> {
        self.types.get(&EnvKey::new(def_loc_kind, loc))
    }

    pub fn find_ordinary_write(&self, loc: ALoc) -> Option<&TypeEntry<CX>> {
        self.find_write(DefLocType::OrdinaryNameLoc, loc)
    }

    pub fn empty(scope_kind: ScopeKind) -> Self {
        // Cache the non-generic fields in a thread_local to avoid expensive
        // im::OrdMap pool allocations (Arc::new) on every empty() call.
        // Fields that depend on CX cannot be cached (different type params)
        // so they are constructed fresh.
        struct CachedFields {
            tparams: EnvMap<ALoc, (SubstName, TypeParam, Type)>,
            class_bindings: EnvMap<ALoc, ClassBinding>,
            class_stack: FlowVector<ALoc>,
            var_info: Rc<EnvInfo<ALoc>>,
            name_defs: EnvEntriesMap,
        }
        thread_local! {
            static CACHED: CachedFields = CachedFields {
                tparams: EnvMap::empty(),
                class_bindings: EnvMap::empty(),
                class_stack: FlowVector::new(),
                var_info: Rc::new(EnvInfo::empty()),
                name_defs: EnvMap::empty(),
            };
        }
        CACHED.with(|cached| LocEnv {
            types: EnvMap::empty(),
            tparams: cached.tparams.clone(),
            class_bindings: cached.class_bindings.clone(),
            class_stack: cached.class_stack.clone(),
            scope_kind,
            ast_hint_map: HintMap::new(),
            hint_map: EnvMap::empty(),
            var_info: cached.var_info.clone(),
            pred_func_map: FlowOrdMap::new(),
            name_defs: cached.name_defs.clone(),
        })
    }

    pub fn with_info(
        scope_kind: ScopeKind,
        ast_hint_map: HintMap,
        hint_map: EnvMap<ALoc, LazyHintT<CX>>,
        var_info: Rc<EnvInfo<ALoc>>,
        pred_func_map: FlowOrdMap<ALoc, PredFuncLazy<CX>>,
        name_defs: EnvEntriesMap,
    ) -> Self {
        let mut env = Self::empty(scope_kind);
        env.ast_hint_map = ast_hint_map;
        env.hint_map = hint_map;
        env.var_info = var_info;
        env.pred_func_map = pred_func_map;
        env.name_defs = name_defs;
        env
    }
}
