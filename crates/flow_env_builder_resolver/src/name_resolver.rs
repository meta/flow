/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! This module is responsible for building a mapping from variable reads to the
//! writes and refinements that reach those reads. It is based on the implementation of the
//! ssa_builder, but with enough divergent behavior that the ssa_builder and name_resolver don't
//! actually share much code. If you're here to add support for a new syntax feature, you'll likely
//! need to modify the ssa_builder as well, but not necessarily with identical changes.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use env_api::AssertionConsistencyInfo;
use env_api::AssertionConsistencyMaps;
use env_api::ReadKey;
use env_api::ReadKind;
use env_api::Refinement;
use env_api::TypeGuardConsistencyMaps;
use flow_aloc::ALoc;
use flow_aloc::ALocSet;
use flow_analysis::bindings::Bindings;
use flow_analysis::bindings::Kind as BindingsKind;
use flow_analysis::bindings::Namespace;
use flow_analysis::bindings::SyntheticVar;
use flow_analysis::bindings::VarKey;
use flow_analysis::hoister::LexicalHoister;
use flow_analysis::hoister::field_init_bindings;
use flow_analysis::scope_builder;
use flow_analysis::scope_builder::WithBindings;
use flow_common::js_number::numeric_property_name;
use flow_common::options::JsxMode;
use flow_common::refinement_invalidation::RefinementInvalidation;
use flow_data_structure_wrapper::ord_map::DiffItem;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::red_black_tree_map::FlowRedBlackTreeMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_data_structure_wrapper::vector::FlowVector;
use flow_env_builder::assertion_call_target::AssertionInfo;
use flow_env_builder::assertion_call_target::AssertionKind;
use flow_env_builder::assertion_call_target::AssertionTarget;
use flow_env_builder::assertion_call_target::bare_assertion_call_always_throws;
use flow_env_builder::assertion_call_target::spread_before_index;
use flow_env_builder::env_api;
use flow_env_builder::invalidation_api;
use flow_env_builder::provider_api;
use flow_env_builder::refinement_key;
use flow_env_builder::ssa_val;
use flow_parser::ast;
use flow_parser::ast::IdentifierInner;
use flow_parser::ast::expression::ArgList;
use flow_parser::ast::expression::CallTypeArgs;
use flow_parser::ast::expression::Expression;
use flow_parser::ast::expression::ExpressionInner;
use flow_parser::ast::expression::LogicalOperator;
use flow_parser::ast::expression::Member;
use flow_parser::ast::statement::StatementInner;
use flow_parser::ast::types::TypeGuardKind;
use flow_parser::ast::types::TypeInner;
use flow_parser::ast_utils;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::loc_sig::LocSig;
use flow_parser_utils::type_param_analysis::analyze_type_params;
use flow_typing_errors::error_message::BindingError;
use flow_typing_errors::error_message::EAssignConstLikeBindingData;
use flow_typing_errors::error_message::EInvalidDeclarationData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::MatchErrorKind;
use flow_typing_errors::error_message::MatchInvalidPatternReferenceData;
use flow_typing_errors::error_message::NullWrite;
use flow_typing_errors::error_message::UninitializedPropertyKind;
use flow_typing_errors::intermediate_error_types::AssignedConstLikeBindingType;
use refinement_key::Lookup;
use refinement_key::Proj;
use ssa_val::Val;
use ssa_val::ValCache;
use vec1::Vec1;

use crate::dependency_sigs::Context;
use crate::dependency_sigs::Flow;
use crate::super_call_in_derived_ctor_checker;

#[derive(Debug, Clone, Dupe)]
pub enum RefinementChain {
    Base(Refinement<ALoc>),
    And(usize, usize),
    Or(usize, usize),
    Not(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CondContext {
    SwitchTest,
    OtherTest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionalChainingRefinement {
    CanApplyPropTruthyRefi,
    CanApplyPropNonNullishRefi,
    CanApplyPropNonVoidRefi,
    CanApplyPropIsExactlyNullRefi,
}

type LookupMap = FlowRedBlackTreeMap<Lookup, Val<ALoc>>;

type HeapRefinementMap =
    FlowRedBlackTreeMap<FlowVector<Proj>, Result<Val<ALoc>, RefinementInvalidation>>;

type AppliedRefinementMap = FlowRedBlackTreeMap<usize, (Lookup, RefinementId)>;

fn empty_heap_refinements() -> HeapRefinementMap {
    thread_local! {
        static CACHED: HeapRefinementMap = FlowRedBlackTreeMap::new();
    }
    CACHED.with(|c| c.clone())
}

fn empty_refining_locs() -> FlowOrdSet<ALoc> {
    thread_local! {
        static CACHED: FlowOrdSet<ALoc> = FlowOrdSet::new();
    }
    CACHED.with(|c| c.clone())
}

/// Identifies a binding: its variable, the `EnvValues` that has its value, and a number that
/// tells it from the other bindings there.
#[derive(Debug, Clone, Dupe, PartialEq, Eq, PartialOrd, Ord)]
struct EnvValId(VarKey, u32, u32);

/// The values and heap refinements of the bindings of a function scope. It is persistent, so
/// that a snapshot of the environment is a copy of it, and the clones of a `FullEnv` share it, as
/// they share its bindings.
#[derive(Debug, Clone, Dupe)]
struct EnvValues {
    store: u32,
    next_id: u32,
    vals: FlowOrdMap<EnvValId, Val<ALoc>>,
    // Only the bindings that have heap refinements.
    heap_refinements: FlowOrdMap<EnvValId, HeapRefinementMap>,
}

impl EnvValues {
    fn new() -> Self {
        thread_local! {
            static NEXT_STORE: Cell<u32> = const { Cell::new(0) };
        }
        EnvValues {
            store: NEXT_STORE.with(|next| next.replace(next.get() + 1)),
            next_id: 0,
            vals: FlowOrdMap::new(),
            heap_refinements: FlowOrdMap::new(),
        }
    }

    fn add(&mut self, x: &VarKey, val: Val<ALoc>) -> EnvValId {
        let id = EnvValId(x.dupe(), self.store, self.next_id);
        self.next_id += 1;
        self.vals.insert(id.dupe(), val);
        id
    }

    fn val(&self, env_val: &EnvVal) -> Val<ALoc> {
        self.vals
            .get(&env_val.id)
            .expect("every binding has a value")
            .dupe()
    }

    fn heap_refinements(&self, env_val: &EnvVal) -> HeapRefinementMap {
        match self.heap_refinements.get(&env_val.id) {
            Some(heap_refinements) => heap_refinements.dupe(),
            None => empty_heap_refinements(),
        }
    }

    fn entry(&self, env_val: &EnvVal) -> PartialEnvEntry {
        PartialEnvEntry {
            env_val: self.val(env_val),
            heap_refinements: self.heap_refinements(env_val),
            def_loc: env_val.def_loc.dupe(),
        }
    }

    // Writing what a map already has would copy the nodes it shares with the snapshots.
    fn set_val(&mut self, env_val: &EnvVal, val: Val<ALoc>) {
        if self.vals.get(&env_val.id) != Some(&val) {
            self.vals.insert(env_val.id.dupe(), val);
        }
    }

    fn set_heap_refinements(&mut self, env_val: &EnvVal, heap_refinements: HeapRefinementMap) {
        if !heap_refinements.is_empty() {
            self.heap_refinements
                .insert(env_val.id.dupe(), heap_refinements);
        } else if self.heap_refinements.contains_key(&env_val.id) {
            self.heap_refinements.remove(&env_val.id);
        }
    }

    fn set_entry(&mut self, env_val: &EnvVal, entry: &PartialEnvEntry) {
        self.set_val(env_val, entry.env_val.dupe());
        self.set_heap_refinements(env_val, entry.heap_refinements.dupe());
    }
}

#[derive(Debug, Clone)]
struct EnvValInner {
    id: EnvValId,
    havoc: Val<ALoc>,
    writes_by_closure_provider_val: Option<Val<ALoc>>,
    def_loc: Option<ALoc>,
    // `should_invalidate(false, def_loc)` and `should_invalidate(true, def_loc)`.
    invalidated_by_call: bool,
    invalidated_by_all: bool,
    kind: BindingsKind,
    // Per-loc kind for every declaration site of this name. This preserves the
    // per-loc kind info that to_map collapses (first-kind-wins). Used to judge
    // whether a specific declaration site is e.g. an interface vs. a type alias.
    kind_at_loc: BTreeMap<ALoc, BindingsKind>,
}

impl EnvValInner {
    fn should_invalidate(&self, all: bool) -> bool {
        if all {
            self.invalidated_by_all
        } else {
            self.invalidated_by_call
        }
    }
}

#[derive(Debug, Clone, Dupe)]
struct EnvVal(Rc<EnvValInner>);

impl EnvVal {
    fn new(inner: EnvValInner) -> Self {
        Self(Rc::new(inner))
    }
}

impl std::ops::Deref for EnvVal {
    type Target = EnvValInner;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl PartialEq for EnvVal {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Debug, Clone)]
struct ReadEntry {
    def_loc: Option<ALoc>,
    val_binding_kind: ssa_val::ValBindingKind,
    value: Val<ALoc>,
    name: Option<FlowSmolStr>,
}

type ReadEntryMap = FlowRedBlackTreeMap<ReadKey<ALoc>, ReadEntry>;

/// A variable that a loop body may change or, when `projections` is not empty, a property path
/// on it. Like `refinement_key::Lookup`, except that the base is an environment key, so it can
/// also be a synthetic variable.
struct ChangedEnvKey {
    base: VarKey,
    projections: FlowVector<Proj>,
}

/// A partial environment is a map from variables to environment value snapshots.
/// This environment contains only the set of values that might change under the current scope.
mod partial_env_snapshot {
    use super::*;

    #[derive(Debug, Clone, Dupe)]
    pub(super) struct Entry {
        pub(super) env_val: Val<ALoc>,
        pub(super) heap_refinements: HeapRefinementMap,
        pub(super) def_loc: Option<ALoc>,
    }

    /// The value bindings of the current function scope at some point, and their values then.
    #[derive(Debug, Clone, Dupe)]
    pub(super) struct PartialEnvSnapshot {
        pub(super) locals: FlowOrdMap<VarKey, Vec<EnvVal>>,
        pub(super) captured: FlowOrdMap<VarKey, EnvVal>,
        pub(super) values: EnvValues,
    }

    impl PartialEnvSnapshot {
        pub(super) fn binding(&self, x: &VarKey) -> Option<&EnvVal> {
            self.locals
                .get(x)
                .and_then(|stack| stack.last())
                .or_else(|| self.captured.get(x))
        }

        pub(super) fn get(&self, x: &VarKey) -> Option<Entry> {
            self.binding(x).map(|env_val| self.values.entry(env_val))
        }

        fn iter(&self) -> impl Iterator<Item = (&VarKey, Entry)> {
            let locals = self.locals.iter().filter_map(|(x, stack)| {
                stack.last().map(|env_val| (x, self.values.entry(env_val)))
            });
            let captured = self
                .captured
                .iter()
                .filter(|(x, _)| self.locals.get(x).is_none_or(|stack| stack.is_empty()))
                .map(|(x, env_val)| (x, self.values.entry(env_val)));
            locals.chain(captured)
        }
    }

    pub(super) fn read_with_fallback<F>(x: &VarKey, env: &PartialEnvSnapshot, fallback: F) -> Entry
    where
        F: Fn(&VarKey) -> Entry,
    {
        match env.get(x) {
            Some(v) => v,
            None => fallback(x),
        }
    }

    pub(super) fn merge_env<Acc, V, F>(
        env: Acc,
        s1: &PartialEnvSnapshot,
        s2: &PartialEnvSnapshot,
        mut combine: F,
    ) -> (Acc, BTreeMap<VarKey, V>)
    where
        F: FnMut(Acc, &VarKey, Option<&Entry>, Option<&Entry>) -> (Acc, Option<V>),
    {
        // First: fold over s2, looking up in s1
        let mut map = BTreeMap::new();
        let mut env = env;
        for (key, v2) in s2.iter() {
            let v1opt = s1.get(key);
            let (new_env, vopt) = combine(env, key, v1opt.as_ref(), Some(&v2));
            env = new_env;
            if let Some(v) = vopt {
                map.insert(key.dupe(), v);
            }
        }
        // Second: fold over s1, but only for keys not in s2
        for (key, v1) in s1.iter() {
            let v2opt = s2.binding(key);
            match v2opt {
                None => {
                    let (new_env, vopt) = combine(env, key, Some(&v1), None);
                    env = new_env;
                    if let Some(v) = vopt {
                        map.insert(key.dupe(), v);
                    }
                }
                Some(_) => {}
            }
        }
        (env, map)
    }
}

use partial_env_snapshot::Entry as PartialEnvEntry;
use partial_env_snapshot::PartialEnvSnapshot;

/// In this module, we maintain a mapping from names to mutable environment values that
/// represent the state of the program. Instead of a simple name -> value mapping, we have
/// multiple hierarchies.
///
/// e.g.
/// ```js
/// const foo = 1; /* v1 */
/// () => {
///   const foo = 1; /* v2 */
///   { const foo = 1; /* v3 */ }
/// }
/// ```
///
/// In the inner most scope, a full environment will be:
/// ```text
/// -----------------------
/// {"foo" => [v3; v2]}
/// -----------------------
/// {"foo" => [v1]}
/// -----------------------
/// ```
///
/// Note that we organize the environment into two kinds of stacks:
/// - function scope stack (separated by --- in the ASCII art)
/// - local shadowing stack (separated by ; within [] in the ASCII art)
///
/// We push a new stack function scope entry when we enter the function body.
/// Everything below the entry will be frozen. aka no mutations are possible on
/// any value below the entry will be possible. This encodes the idea that, for
/// type checking purposes, no effect happening inside the function body can leak
/// outside.
///
/// The local shadowing stack represents shadowing that might happen when we enter
/// a new lexical scope. We still need to keep around all the shadowed entries so
/// that refinement invalidation can still be done on those entries.
///
/// In addition to entries that are defined locally in the function scope, we need
/// to also keep tracked of refinements done on captured value. Therefore, in each
/// function scope, we also maintain a lazily populated `captured` map.
///
/// The module also contains some function that merges environment with snapshots.
/// We do not have the invariant that environment and snapshot has the same key set.
/// Instead, the current environment's keyset is a super set of snapshot's key set,
/// since the captured value map is monotonously increasing in the current environment.
mod full_env {
    use dupe::OptionDupedExt;

    use super::*;

    /// Two parallel namespaces — value and type — mirroring type_sig's Scope.
    /// The value namespace carries SSA flow (values, refinements, etc). The type
    /// namespace records type bindings (interface, type alias) so name_def can
    /// find their declaration locs and so reads at type-positions resolve to the
    /// interface rather than the same-named const.
    ///
    /// The value bindings and `values` are persistent, so that snapshots of the environment copy
    /// them. `values` has the values of the bindings made in the function scope.
    #[derive(Debug, Clone)]
    pub(super) struct FunctionScope {
        pub(super) value_local_stacked_env: FlowOrdMap<VarKey, Vec<EnvVal>>,
        pub(super) type_local_stacked_env: BTreeMap<VarKey, Vec<EnvVal>>,
        pub(super) value_captured: Rc<RefCell<FlowOrdMap<VarKey, EnvVal>>>,
        pub(super) type_captured: Rc<RefCell<BTreeMap<VarKey, EnvVal>>>,
        values: Rc<RefCell<EnvValues>>,
    }

    impl FunctionScope {
        fn new(values: Rc<RefCell<EnvValues>>) -> Self {
            FunctionScope {
                value_local_stacked_env: FlowOrdMap::new(),
                type_local_stacked_env: BTreeMap::new(),
                value_captured: Rc::new(RefCell::new(FlowOrdMap::new())),
                type_captured: Rc::new(RefCell::new(BTreeMap::new())),
                values,
            }
        }
    }

    pub(super) struct FunctionScopeLocalEnvSnapshot {
        value: Vec<(VarKey, bool)>,
        type_: Vec<(VarKey, bool)>,
    }

    fn function_scope_read_value(x: &VarKey, scope: &FunctionScope) -> Option<EnvVal> {
        if let Some(stack) = scope.value_local_stacked_env.get(x) {
            return stack.last().duped();
        }
        scope.value_captured.borrow().get(x).duped()
    }

    fn function_scope_read_type(x: &VarKey, scope: &FunctionScope) -> Option<EnvVal> {
        if let Some(stack) = scope.type_local_stacked_env.get(x) {
            return stack.last().duped();
        }
        scope.type_captured.borrow().get(x).duped()
    }

    #[derive(Clone, Copy)]
    enum TypeLookupNamespace {
        Type,
        Value,
    }

    fn value_names_type_in_ts(v: &EnvVal) -> bool {
        v.kind == BindingsKind::TsImport
            || v.kind_at_loc
                .values()
                .any(|kind| *kind == BindingsKind::DeclaredNamespace)
            || (v.def_loc.is_none() && v.kind == BindingsKind::Var)
    }

    fn function_scope_read_value_matching(
        x: &VarKey,
        scope: &FunctionScope,
        pred: impl Fn(&EnvVal) -> bool,
    ) -> Option<EnvVal> {
        if let Some(stack) = scope.value_local_stacked_env.get(x)
            && let Some(v) = stack.iter().rev().find(|v| pred(v))
        {
            return Some(v.dupe());
        }
        scope
            .value_captured
            .borrow()
            .get(x)
            .filter(|v| pred(v))
            .duped()
    }

    fn function_scope_read_type_or_value(
        x: &VarKey,
        scope: &FunctionScope,
        is_ts: bool,
    ) -> Option<(EnvVal, TypeLookupNamespace)> {
        match function_scope_read_type(x, scope) {
            Some(v) => Some((v, TypeLookupNamespace::Type)),
            // A function type's label is only a value. TypeScript keeps the two namespaces apart:
            // a value binding names a type there only if it is an import, which binds both, a
            // namespace, whose types are reached through it (alone or merged with a function), or
            // a global, which the checker looks up as a builtin of either. Walk the value stack
            // in TS so a nearer value-only binding does not hide an outer `TsImport`, namespace,
            // or top-level global.
            None if is_ts => function_scope_read_value_matching(x, scope, value_names_type_in_ts)
                .map(|v| (v, TypeLookupNamespace::Value)),
            None => function_scope_read_value_matching(x, scope, |v| {
                !ssa_val::is_implicit_arguments(&v.havoc)
            })
            .filter(|v| v.kind != BindingsKind::FunctionTypeParameter)
            .map(|v| (v, TypeLookupNamespace::Value)),
        }
    }

    /// Adds to `vars` the variables whose bindings or whose values may differ between two
    /// environments of the same function scope.
    fn add_changed_vars(
        vars: &mut BTreeSet<VarKey>,
        (locals1, captured1, values1): (
            &FlowOrdMap<VarKey, Vec<EnvVal>>,
            &FlowOrdMap<VarKey, EnvVal>,
            &EnvValues,
        ),
        (locals2, captured2, values2): (
            &FlowOrdMap<VarKey, Vec<EnvVal>>,
            &FlowOrdMap<VarKey, EnvVal>,
            &EnvValues,
        ),
    ) {
        fn key_of<'a, K, V>(item: DiffItem<'a, K, V>) -> &'a K {
            match item {
                DiffItem::Add(k, _) | DiffItem::Remove(k, _) => k,
                DiffItem::Update { new: (k, _), .. } => k,
            }
        }
        vars.extend(locals1.diff(locals2).map(key_of).duped());
        vars.extend(captured1.diff(captured2).map(key_of).duped());
        vars.extend(
            values1
                .vals
                .diff(&values2.vals)
                .map(|item| key_of(item).0.dupe()),
        );
        vars.extend(
            values1
                .heap_refinements
                .diff(&values2.heap_refinements)
                .map(|item| key_of(item).0.dupe()),
        );
    }

    #[derive(Debug, Clone)]
    pub(super) struct FullEnv {
        scopes: Vec<FunctionScope>,
        /// Whether the file is TypeScript, where types and values are apart.
        is_ts: bool,
    }

    impl FullEnv {
        pub(super) fn init(
            globals: HashMap<VarKey, EnvVal>,
            values: Rc<RefCell<EnvValues>>,
            is_ts: bool,
        ) -> Self {
            let mut scope = FunctionScope::new(values);
            scope.value_local_stacked_env =
                globals.into_iter().map(|(k, v)| (k, vec![v])).collect();
            FullEnv {
                scopes: vec![scope],
                is_ts,
            }
        }

        fn current_values(&self) -> &RefCell<EnvValues> {
            &self.scopes.last().unwrap().values
        }

        /// The values of the function scope where `env_val` was made.
        fn values_of(&self, env_val: &EnvVal) -> &RefCell<EnvValues> {
            let store = env_val.id.1;
            self.scopes
                .iter()
                .rev()
                .map(|scope| &*scope.values)
                .find(|values| values.borrow().store == store)
                .expect("the function scope of a binding outlives it")
        }

        /// Makes a binding of `x` in the current function scope whose value is `val`.
        pub(super) fn add_binding(&self, x: &VarKey, val: Val<ALoc>) -> EnvValId {
            self.current_values().borrow_mut().add(x, val)
        }

        pub(super) fn val(&self, env_val: &EnvVal) -> Val<ALoc> {
            self.values_of(env_val).borrow().val(env_val)
        }

        pub(super) fn heap_refinements(&self, env_val: &EnvVal) -> HeapRefinementMap {
            self.values_of(env_val).borrow().heap_refinements(env_val)
        }

        pub(super) fn entry(&self, env_val: &EnvVal) -> PartialEnvEntry {
            self.values_of(env_val).borrow().entry(env_val)
        }

        pub(super) fn set_val(&self, env_val: &EnvVal, val: Val<ALoc>) {
            self.values_of(env_val).borrow_mut().set_val(env_val, val);
        }

        pub(super) fn set_heap_refinements(
            &self,
            env_val: &EnvVal,
            heap_refinements: HeapRefinementMap,
        ) {
            self.values_of(env_val)
                .borrow_mut()
                .set_heap_refinements(env_val, heap_refinements);
        }

        pub(super) fn set_entry(&self, env_val: &EnvVal, entry: &PartialEnvEntry) {
            self.values_of(env_val)
                .borrow_mut()
                .set_entry(env_val, entry);
        }

        fn copy_env_val_from_env_below(
            &self,
            should_havoc: impl Fn(&EnvVal) -> bool,
            x: &VarKey,
            env_val: &EnvVal,
        ) -> EnvVal {
            let val = if should_havoc(env_val) {
                env_val.havoc.dupe()
            } else {
                self.val(env_val)
            };
            EnvVal::new(EnvValInner {
                id: self.add_binding(x, val),
                havoc: env_val.havoc.dupe(),
                writes_by_closure_provider_val: env_val.writes_by_closure_provider_val.dupe(),
                def_loc: env_val.def_loc.dupe(),
                invalidated_by_call: env_val.invalidated_by_call,
                invalidated_by_all: env_val.invalidated_by_all,
                kind: env_val.kind,
                kind_at_loc: env_val.kind_at_loc.clone(),
            })
        }

        pub(super) fn snapshot(&self) -> PartialEnvSnapshot {
            let scope = self.scopes.last().unwrap();
            PartialEnvSnapshot {
                locals: scope.value_local_stacked_env.dupe(),
                captured: scope.value_captured.borrow().dupe(),
                values: scope.values.borrow().dupe(),
            }
        }

        /// The variables whose bindings or values may differ between the environment and one of
        /// `envs`.
        pub(super) fn changed_vars(&self, envs: &[&PartialEnvSnapshot]) -> BTreeSet<VarKey> {
            let scope = self.scopes.last().unwrap();
            let captured = scope.value_captured.borrow();
            let values = scope.values.borrow();
            let mut vars = BTreeSet::new();
            for env in envs {
                add_changed_vars(
                    &mut vars,
                    (&scope.value_local_stacked_env, &captured, &values),
                    (&env.locals, &env.captured, &env.values),
                );
            }
            vars
        }

        /// The variables whose bindings or values may differ between `env1` and `env2`.
        pub(super) fn changed_vars_between(
            env1: &PartialEnvSnapshot,
            env2: &PartialEnvSnapshot,
        ) -> BTreeSet<VarKey> {
            let mut vars = BTreeSet::new();
            add_changed_vars(
                &mut vars,
                (&env1.locals, &env1.captured, &env1.values),
                (&env2.locals, &env2.captured, &env2.values),
            );
            vars
        }

        /// Calls `f` on the value bindings of `vars` in the current function scope that are in
        /// scope, first the local ones, then the captured ones.
        pub(super) fn iter_bindings_of(
            &self,
            vars: &BTreeSet<VarKey>,
            mut f: impl FnMut(&VarKey, &EnvVal),
        ) {
            let scope = self.scopes.last().unwrap();
            for x in vars {
                if let Some(env_val) = scope
                    .value_local_stacked_env
                    .get(x)
                    .and_then(|stack| stack.last())
                {
                    f(x, env_val);
                }
            }
            let captured: Vec<(&VarKey, EnvVal)> = {
                let captured = scope.value_captured.borrow();
                vars.iter()
                    .filter(|x| !scope.value_local_stacked_env.contains_key(x))
                    .filter_map(|x| captured.get(x).map(|env_val| (x, env_val.dupe())))
                    .collect()
            };
            for (x, env_val) in captured {
                f(x, &env_val);
            }
        }

        /// The variables of the value bindings in scope in the current function scope that have
        /// heap refinements.
        pub(super) fn vars_with_heap_refinements(&self) -> BTreeSet<VarKey> {
            let scope = self.scopes.last().unwrap();
            let captured = scope.value_captured.borrow();
            scope
                .values
                .borrow()
                .heap_refinements
                .keys()
                .filter(|id| {
                    let x = &id.0;
                    let binding = match scope.value_local_stacked_env.get(x) {
                        Some(stack) => stack.last(),
                        None => captured.get(x),
                    };
                    binding.is_some_and(|env_val| env_val.id == **id)
                })
                .map(|id| id.0.dupe())
                .collect()
        }

        /// The value bindings of the current function scope, also the shadowed ones, that have
        /// heap refinements.
        pub(super) fn current_function_scope_bindings_with_heap_refinements(&self) -> Vec<EnvVal> {
            let scope = self.scopes.last().unwrap();
            let captured = scope.value_captured.borrow();
            scope
                .values
                .borrow()
                .heap_refinements
                .keys()
                .filter_map(|id| {
                    let x = &id.0;
                    scope
                        .value_local_stacked_env
                        .get(x)
                        .and_then(|stack| stack.iter().find(|env_val| env_val.id == *id))
                        .or_else(|| captured.get(x).filter(|env_val| env_val.id == *id))
                        .duped()
                })
                .collect()
        }

        /// Removes `env_val`'s heap refinements and any computed-member refinements whose index
        /// references `env_val`.
        pub(super) fn remove_heap_refinements(&self, env_val: &EnvVal) {
            let mut values = self.values_of(env_val).borrow_mut();
            if values.heap_refinements.contains_key(&env_val.id) {
                values.heap_refinements.remove(&env_val.id);
            }
            let VarKey::Name(name) = &env_val.id.0 else {
                return;
            };
            for (id, hr) in &values.heap_refinements.dupe() {
                let mut new_hr = hr.dupe();
                for projs in hr.keys().filter(|p| Lookup::proj_uses_base(p, name)) {
                    new_hr.remove(projs);
                }
                if new_hr.len() != hr.len() {
                    if new_hr.is_empty() {
                        values.heap_refinements.remove(id);
                    } else {
                        values.heap_refinements.insert(id.dupe(), new_hr);
                    }
                }
            }
        }

        pub(super) fn fold_current_function_scope_values<A, F>(&self, init: A, mut f: F) -> A
        where
            F: FnMut(A, &EnvVal) -> A,
        {
            let scope = self.scopes.last().unwrap();
            let mut acc = init;
            for stack in scope.value_local_stacked_env.values() {
                for v in stack {
                    acc = f(acc, v);
                }
            }
            for v in scope.value_captured.borrow().values() {
                acc = f(acc, v);
            }
            acc
        }

        pub(super) fn env_read_opt(
            &self,
            should_havoc: impl Fn(&EnvVal) -> bool,
            x: &VarKey,
        ) -> Option<EnvVal> {
            let curr_scope = self.scopes.last().unwrap();
            if let Some(v) = function_scope_read_value(x, curr_scope) {
                return Some(v);
            }
            let len = self.scopes.len();
            for i in (0..len.saturating_sub(1)).rev() {
                if let Some(env_val) = function_scope_read_value(x, &self.scopes[i]) {
                    let copy = self.copy_env_val_from_env_below(&should_havoc, x, &env_val);
                    curr_scope
                        .value_captured
                        .borrow_mut()
                        .insert(x.dupe(), copy.dupe());
                    return Some(copy);
                }
            }
            None
        }

        /// The entry that a copy of the binding of `x` below the current function scope would
        /// have.
        pub(super) fn env_read_entry_from_below(
            &self,
            should_havoc: impl Fn(&EnvVal) -> bool,
            x: &VarKey,
        ) -> PartialEnvEntry {
            let len = self.scopes.len();
            for i in (0..len.saturating_sub(1)).rev() {
                if let Some(env_val) = function_scope_read_value(x, &self.scopes[i]) {
                    let val = if should_havoc(&env_val) {
                        env_val.havoc.dupe()
                    } else {
                        self.val(&env_val)
                    };
                    return PartialEnvEntry {
                        env_val: val,
                        heap_refinements: empty_heap_refinements(),
                        def_loc: env_val.def_loc.dupe(),
                    };
                }
            }
            panic!("Missing env entry from below: {x:?}")
        }

        pub(super) fn type_env_read_opt(
            &self,
            should_havoc: impl Fn(&EnvVal) -> bool,
            x: &VarKey,
        ) -> Option<EnvVal> {
            let curr_scope = self.scopes.last().unwrap();
            if let Some((v, _)) = function_scope_read_type_or_value(x, curr_scope, self.is_ts) {
                return Some(v);
            }
            let len = self.scopes.len();
            for i in (0..len.saturating_sub(1)).rev() {
                if let Some((env_val, namespace)) =
                    function_scope_read_type_or_value(x, &self.scopes[i], self.is_ts)
                {
                    let copy = self.copy_env_val_from_env_below(&should_havoc, x, &env_val);
                    match namespace {
                        // In TypeScript a value lookup may find a nearer value binding that this
                        // lookup skipped, so only a type lookup may reuse what it found.
                        TypeLookupNamespace::Value if !self.is_ts => {
                            curr_scope
                                .value_captured
                                .borrow_mut()
                                .insert(x.dupe(), copy.dupe());
                        }
                        TypeLookupNamespace::Type | TypeLookupNamespace::Value => {
                            curr_scope
                                .type_captured
                                .borrow_mut()
                                .insert(x.dupe(), copy.dupe());
                        }
                    }
                    return Some(copy);
                }
            }
            None
        }

        /// Push new bindings that might shadow bindings in the current function scope.
        /// Value and type bindings are pushed independently. Returns a snapshot to
        /// restore old state.
        pub(super) fn push_new_bindings(
            &mut self,
            value: BTreeMap<VarKey, EnvVal>,
            type_: BTreeMap<VarKey, EnvVal>,
        ) -> FunctionScopeLocalEnvSnapshot {
            let scope = self.scopes.last_mut().unwrap();
            let mut value_snapshot = Vec::with_capacity(value.len());
            for (x, v) in value {
                match scope.value_local_stacked_env.get_mut(&x) {
                    Some(stack) => {
                        stack.push(v);
                        value_snapshot.push((x, true));
                    }
                    None => {
                        scope.value_local_stacked_env.insert(x.dupe(), vec![v]);
                        value_snapshot.push((x, false));
                    }
                }
            }
            let mut type_snapshot = Vec::with_capacity(type_.len());
            for (x, v) in type_ {
                match scope.type_local_stacked_env.entry(x) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        type_snapshot.push((entry.key().dupe(), true));
                        entry.get_mut().push(v);
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        type_snapshot.push((entry.key().dupe(), false));
                        entry.insert(vec![v]);
                    }
                }
            }
            FunctionScopeLocalEnvSnapshot {
                value: value_snapshot,
                type_: type_snapshot,
            }
        }

        /// Pops the bindings that `push_new_bindings` pushed. Nothing reads their heap refinements
        /// anymore, so they leave the values.
        pub(super) fn pop_bindings(&mut self, snapshot: FunctionScopeLocalEnvSnapshot) {
            let scope = self.scopes.last_mut().unwrap();
            let mut popped = Vec::with_capacity(snapshot.value.len());
            for (name, had_existing_stack) in snapshot.value {
                if had_existing_stack {
                    match scope.value_local_stacked_env.get_mut(&name) {
                        Some(stack) => {
                            popped.push(stack.pop().expect("Missing value binding stack entry"));
                            debug_assert!(!stack.is_empty());
                        }
                        None => panic!("Missing value binding stack"),
                    }
                } else if let Some(stack) = scope.value_local_stacked_env.remove(&name) {
                    popped.extend(stack);
                }
            }
            {
                let mut values = scope.values.borrow_mut();
                for (name, had_existing_stack) in snapshot.type_ {
                    if had_existing_stack {
                        match scope.type_local_stacked_env.get_mut(&name) {
                            Some(stack) => {
                                let v = stack.pop().expect("Missing type binding stack entry");
                                values.heap_refinements.remove(&v.id);
                                debug_assert!(!stack.is_empty());
                            }
                            None => panic!("Missing type binding stack"),
                        }
                    } else if let Some(stack) = scope.type_local_stacked_env.remove(&name) {
                        for v in stack {
                            values.heap_refinements.remove(&v.id);
                        }
                    }
                }
            }
            for env_val in &popped {
                self.remove_heap_refinements(env_val);
            }
        }

        pub(super) fn push_new_function_scope(&mut self) {
            self.scopes
                .push(FunctionScope::new(Rc::new(RefCell::new(EnvValues::new()))));
        }

        pub(super) fn pop_function_scope(&mut self) {
            self.scopes.pop().unwrap();
        }

        /// Calls `f` on the value bindings in scope in the current function scope, first the
        /// local ones, then the captured ones.
        fn iter_bindings(&self, mut f: impl FnMut(&VarKey, &EnvVal)) {
            let scope = self.scopes.last().unwrap();
            for (x, stack) in scope.value_local_stacked_env.iter() {
                if let Some(last) = stack.last() {
                    f(x, last);
                }
            }
            for (x, v) in scope.value_captured.borrow().iter() {
                if !scope.value_local_stacked_env.contains_key(x) {
                    f(x, v);
                }
            }
        }

        pub(super) fn reset_to_unreachable_env(&self, cache: &mut ValCache<ALoc>) {
            let empty_val = ssa_val::empty(cache);
            self.iter_bindings(|_, env_val| {
                let heap_refinements = self
                    .heap_refinements(env_val)
                    .keys()
                    .map(|k| (k.dupe(), Ok(empty_val.dupe())))
                    .collect();
                self.set_val(env_val, empty_val.dupe());
                self.set_heap_refinements(env_val, heap_refinements);
            });
        }

        /// The innermost local value binding of `x` in the current function scope.
        pub(super) fn local_binding(&self, x: &VarKey) -> Option<EnvVal> {
            self.scopes
                .last()
                .unwrap()
                .value_local_stacked_env
                .get(x)
                .map(|stack| stack.last().unwrap().dupe())
        }

        /// Get an env_val by key from the current scope (value namespace)
        pub(super) fn env_val_by_key(&self, key: &VarKey) -> Option<EnvVal> {
            function_scope_read_value(key, self.scopes.last().unwrap())
        }
    }
}

use full_env::FullEnv;

fn heap_map_find(x: &FlowVector<Proj>, t: &HeapRefinementMap) -> Val<ALoc> {
    match t.get(x) {
        Some(Ok(r)) => r.dupe(),
        Some(Err(_)) | None => panic!("Heap entry missing in map"),
    }
}

/// Abrupt completions induce control flows, so modeling them accurately is
/// necessary for soundnes
mod abrupt_completion {
    use super::*;

    #[derive(Debug, Clone, Dupe, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Label(FlowSmolStr);

    impl std::ops::Deref for Label {
        type Target = FlowSmolStr;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl From<FlowSmolStr> for Label {
        fn from(s: FlowSmolStr) -> Self {
            Label(s)
        }
    }

    impl From<Label> for FlowSmolStr {
        fn from(l: Label) -> Self {
            l.0
        }
    }

    #[derive(Debug, Clone, Dupe, PartialEq, Eq, PartialOrd, Ord)]
    pub enum AbruptCompletion {
        Break(Option<Label>),
        Continue(Option<Label>),
        Return,
        Throw,
    }

    impl AbruptCompletion {
        /// Check if completion matches any in the list
        pub(super) fn mem(&self, list: &[AbruptCompletion]) -> bool {
            list.contains(self)
        }

        /// Match all completions
        pub(super) fn all(_: &AbruptCompletion) -> bool {
            true
        }
    }

    /// An abrupt completion carries an environment, which is the current
    /// environment at the point where the abrupt completion is "raised." This
    /// environment is merged wherever the abrupt completion is "handled."
    pub(super) type AbruptEnv = (AbruptCompletion, PartialEnvSnapshot);
}

pub use abrupt_completion::AbruptCompletion;
use abrupt_completion::AbruptEnv;

// =============================================================================
// Types used within the Make functor (name_resolver class state)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct RefinementId(pub usize);

#[derive(Default, Debug, Clone, Dupe)]
struct Changeset(LookupMap);

impl std::ops::Deref for Changeset {
    type Target = LookupMap;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Changeset {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl IntoIterator for Changeset {
    type Item = (Lookup, Val<ALoc>);
    type IntoIter = flow_data_structure_wrapper::red_black_tree_map::RedBlackTreeMapConsumingIter<
        Lookup,
        Val<ALoc>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

#[derive(Debug, Clone)]
enum RefinementPropInner {
    Refinements {
        applied: AppliedRefinementMap,
        changeset: LookupMap,
    },
    Not(RefinementProp),
    And(RefinementProp, RefinementProp),
    Or(RefinementProp, RefinementProp),
}

#[derive(Debug, Clone, Dupe)]
struct RefinementProp(Rc<RefinementPropInner>);

impl RefinementProp {
    fn new(inner: RefinementPropInner) -> Self {
        RefinementProp(Rc::new(inner))
    }

    fn refinements(applied: AppliedRefinementMap, changeset: LookupMap) -> Self {
        Self::new(RefinementPropInner::Refinements { applied, changeset })
    }

    fn not(prop: RefinementProp) -> Self {
        Self::new(RefinementPropInner::Not(prop))
    }

    fn and(left: RefinementProp, right: RefinementProp) -> Self {
        Self::new(RefinementPropInner::And(left, right))
    }

    fn or(left: RefinementProp, right: RefinementProp) -> Self {
        Self::new(RefinementPropInner::Or(left, right))
    }
}

impl std::ops::Deref for RefinementProp {
    type Target = RefinementPropInner;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

// The `applied` and `changeset` elements of this record describe the refinements and
// values that have presently been applied to the environment, when this is on the
// latest_refinement stack (see below). The `total` describes the same changeset and
// refinements, but in a propositional form that can be negated. We must maintain the invariant
// that normalizing the `total` (using the normalize_total_refinements method below) produces the
// applied and the changeset.
#[derive(Default, Debug, Clone, Dupe)]
struct RefinementMaps {
    applied: AppliedRefinementMap,
    changeset: Changeset,
    total: Option<RefinementProp>,
}

impl RefinementMaps {
    fn empty() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone)]
struct TypeGuardNameInfoInner {
    loc: ALoc,
    name: FlowSmolStr,
    id: usize,
    havoced: RefCell<Option<FlowOrdSet<ALoc>>>,
    inferred: bool,
    is_assertion: bool,
}

#[derive(Debug, Clone, Dupe)]
struct TypeGuardNameInfo(Rc<TypeGuardNameInfoInner>);

impl Deref for TypeGuardNameInfo {
    type Target = TypeGuardNameInfoInner;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

use env_api::EnvEntry;
use env_api::EnvMap;

type RecordedDeclareNamespaceNamePath = FlowVector<FlowSmolStr>;
type RecordedDeclareNamespacePath = FlowVector<env_api::DeclareNamespaceReadPathElement<ALoc>>;
type DeclareNamespacePathsByReadLoc = FlowOrdMap<ALoc, RecordedDeclareNamespacePath>;
type NamespaceNamePath = Vec<FlowSmolStr>;

/// Tracks namespace context for identifier reads inside local `declare namespace` bodies.
///
/// Example:
/// ```ignore
/// declare namespace A {
///   declare namespace B {
///     type T = "inner";
///     declare const v: "value";
///   }
/// }
///
/// declare namespace A {
///   declare namespace B {
///     declare const x: T;
///     declare const y: typeof v;
///   }
/// }
/// ```
///
/// While visiting the `T` or `v` read, checker must later search every
/// declaration fragment for `A.B`, then `A`, then the global scope.
#[derive(Debug, Clone)]
struct DeclareNamespaceReadRecorder {
    /// Persisted to `EnvInfo` after namespace declaration traversal completes.
    ///
    /// In the example, when resolver visits either `T` in `declare const x: T`
    /// or `v` in `declare const y: typeof v`, this stores the read loc mapped
    /// to the name path `[A, B]`. `paths_by_read_loc` later expands that path
    /// with every declaration loc for `A` and `A.B`, so checker can try `A.B`,
    /// then `A`, then global lookup for the requested member.
    name_paths_by_read_loc: FlowOrdMap<ALoc, RecordedDeclareNamespaceNamePath>,

    /// Resolver stack for the namespace body currently being visited.
    ///
    /// In the example, entering the second `A` pushes `A`; entering the second
    /// `B` pushes `B`; leaving those bodies restores the previous stack.
    current_namespace_path: RecordedDeclareNamespaceNamePath,

    /// Declaration locs for repeated namespace declarations.
    ///
    /// In the example, the first body records `[A] -> [first_A]` and `[A, B] ->
    /// [first_B]`. The second body appends `second_A` and `second_B` to those
    /// lists. Reads are expanded only after traversal so forward references can
    /// depend on and search declarations that appear later in the file.
    locs_by_namespace_path: BTreeMap<NamespaceNamePath, FlowVector<ALoc>>,
}

impl DeclareNamespaceReadRecorder {
    fn new() -> Self {
        Self {
            name_paths_by_read_loc: FlowOrdMap::new(),
            current_namespace_path: FlowVector::new(),
            locs_by_namespace_path: BTreeMap::new(),
        }
    }

    fn paths_by_read_loc(&self) -> DeclareNamespacePathsByReadLoc {
        let mut paths_by_read_loc = FlowOrdMap::new();
        for (read_loc, name_path) in self.name_paths_by_read_loc.iter() {
            let mut namespace_name_path = NamespaceNamePath::new();
            let mut path = RecordedDeclareNamespacePath::new();
            for name in name_path.iter() {
                namespace_name_path.push(name.dupe());
                let locs = self
                    .locs_by_namespace_path
                    .get(&namespace_name_path)
                    .expect("namespace path must have declaration locations")
                    .dupe();
                path.push_back(env_api::DeclareNamespaceReadPathElement {
                    name: name.dupe(),
                    locs,
                });
            }
            paths_by_read_loc.insert(read_loc.dupe(), path);
        }
        paths_by_read_loc
    }

    fn record_identifier_read(&mut self, read_loc: ALoc) {
        if !self.current_namespace_path.is_empty() {
            self.name_paths_by_read_loc
                .insert(read_loc, self.current_namespace_path.dupe());
        }
    }

    fn enter_local_namespace(
        &mut self,
        name: FlowSmolStr,
        loc: ALoc,
    ) -> RecordedDeclareNamespaceNamePath {
        let saved_path = self.current_namespace_path.dupe();
        self.current_namespace_path.push_back(name);
        let namespace_path = self
            .current_namespace_path
            .iter()
            .map(|name| name.dupe())
            .collect();
        self.locs_by_namespace_path
            .entry(namespace_path)
            .or_insert_with(FlowVector::new)
            .push_back(loc);
        saved_path
    }

    fn restore_current_path(&mut self, saved_path: RecordedDeclareNamespaceNamePath) {
        self.current_namespace_path = saved_path;
    }
}

/// The fields whose initializers have not run yet when a field's initializer runs: that field
/// and the ones declared after it, among the instance fields or among the static ones. Each is a
/// name and whether the field is private.
type UninitializedFields = Rc<BTreeSet<(FlowSmolStr, bool)>>;

/// Where the walk is relative to a field initializer, for TypeScript's declaration-order rule
/// (TS2729): an initializer that reads a field whose own initializer has not run finds
/// `undefined`.
#[derive(Debug, Clone, Default)]
enum FieldInitializer {
    #[default]
    None,
    /// In a field's declaration, before its initializer.
    Pending(UninitializedFields),
    /// In a field's initializer, outside the functions and classes in it, which run later or
    /// have a `this` of their own.
    Running(UninitializedFields),
}

/// State for the name resolver analysis
#[derive(Debug, Clone)]
struct NameResolverState {
    /// We maintain a map of read locations to raw Val.t and their def locs terms, which are
    /// simplified to lists of write locations once the analysis is done.
    values: ReadEntryMap,
    /// Should not be used for normal checking. It's not comprehensive but it would be helpful
    /// to tell user on hover with certainty that certain values they want to stay refined are
    /// invalidated.
    refinement_invalidation_info: FlowOrdMap<ALoc, RefinementInvalidation>,
    /// We also maintain a list of all write locations, for use in populating the env with types.
    /// Kept persistent so `with_env_state` snapshots stay O(1) across loops and `finally` blocks.
    write_entries: FlowOrdMap<env_api::EnvKey<ALoc>, EnvEntry<ALoc>>,
    type_guard_consistency_maps: TypeGuardConsistencyMaps<ALoc>,
    assertion_consistency_maps: AssertionConsistencyMaps<ALoc>,
    curr_id: usize,
    /// Maps refinement ids to refinements. This mapping contains _all_ the refinements reachable at
    /// any point in the code. The latest_refinement maps keep track of which entries to read.
    /// Wrapped in RefCell for interior mutability, allowing independent borrowing from env field.
    refinement_heap: RefCell<FlowOrdMap<RefinementId, RefinementChain>>,
    latest_refinements: Vec<RefinementMaps>,
    env: FullEnv,
    /// Names excluded from binding in the value/type namespaces (libdef globals and
    /// `declare global` / module-augmentation blocks). Split by namespace so a value-only
    /// declaration inside `declare global` does not hide an outer type/namespace binding,
    /// and a type-only declaration does not hide an outer value binding.
    exclude_value_syms: FlowOrdSet<FlowSmolStr>,
    exclude_type_syms: FlowOrdSet<FlowSmolStr>,
    /// When an abrupt completion is raised, it falls through any subsequent
    /// straight-line code, until it reaches a merge point in the control-flow
    /// graph. At that point, it can be re-raised if and only if all other reaching
    /// control-flow paths also raise the same abrupt completion.
    ///
    /// When re-raising is not possible, we have to save the abrupt completion and
    /// the current environment in a list, so that we can merge such environments
    /// later (when that abrupt completion and others like it are handled).
    ///
    /// Even when raising is possible, we still have to save the current
    /// environment, since the current environment will have to be cleared to model
    /// that the current values of all variables are unreachable.
    ///
    /// NOTE that raising is purely an optimization: we can have more precise
    /// results with raising, but even if we never raised we'd still be sound.
    abrupt_completion_envs: FlowVector<AbruptEnv>,
    /// Track the list of labels that might describe a loop. Used to detect which
    /// labeled continues need to be handled by the loop.
    ///
    /// The idea is that a labeled statement adds its label to the list before
    /// entering its child, and if the child is not a loop or another labeled
    /// statement, the list will be cleared. A loop will consume the list, so we
    /// also clear the list on our way out of any labeled statement.
    possible_labeled_continues: FlowVector<AbruptCompletion>,
    type_guard_name: Option<TypeGuardNameInfo>,
    inferred_type_guard_candidate: Option<(ALoc, FlowSmolStr)>,
    visiting_hoisted_type: bool,
    in_conditional_type_extends: bool,
    interface_merge_conflicts: BTreeMap<ALoc, Vec<ALoc>>,
    declare_class_interface_merge_conflicts: BTreeMap<ALoc, Vec<ALoc>>,
    namespace_merge_conflicts: BTreeMap<ALoc, Vec<ALoc>>,
    declare_namespace_read_recorder: DeclareNamespaceReadRecorder,
    /// The module of the `declare module` block being visited.
    current_declare_module: Option<FlowSmolStr>,
    /// For each identifier read inside a `declare module` block, the module.
    declare_module_reads: FlowOrdMap<ALoc, FlowSmolStr>,
    jsx_base_name: Option<FlowSmolStr>,
    pred_func_map: FlowRedBlackTreeMap<ALoc, env_api::PredFuncInfo<ALoc>>,
    /// Track parameter binding def_locs currently being processed, so that we can
    /// error when these appear in the corresponding annotation.
    current_bindings: FlowOrdMap<ALoc, FlowSmolStr>,
    /// Track when we're visiting a parameter default expression, so we can
    /// produce the appropriate error message for self-references.
    in_param_default: bool,
    invalid_type_param_default_locs: FlowOrdSet<ALoc>,
    /// Member assignment targets whose value `assign_member` does not record. A condition
    /// that tests such an assignment does not refine its target either.
    untracked_member_writes: FlowOrdSet<ALoc>,
    cyclic_type_param_locs: FlowOrdSet<ALoc>,
    recursive_type_param_locs: FlowOrdSet<ALoc>,
    /// The def locs of the type parameters of the innermost class.
    class_type_params: FlowOrdSet<ALoc>,
    /// The def locs of the class type parameters that the static member being visited cannot
    /// reference: those of its class and of the classes whose static members it is nested in.
    static_hidden_type_params: FlowOrdSet<ALoc>,
    invalid_static_type_param_locs: FlowOrdSet<ALoc>,
    /// True while scouting a loop body for written variables. Assertion
    /// refinements are skipped during scouting: they are persistent, so
    /// they would survive into the scout's post-env and masquerade as
    /// writes (fresh SSA ids), spuriously havocing e.g.
    /// `while (c) { assertNumber(x); }` and losing x's pre-loop narrowing
    /// after the loop. Provably-throwing bare calls still run so abrupt
    /// completion is observed like any `throw`.
    in_loop_scout: bool,
    /// True while replaying the later arguments of an assertion call.
    /// Reads keep the entries recorded by the first traversal
    /// (pre-refinement): re-recording a later-arg read of the asserted
    /// binding would resolve it to the lazy `AssertionR` refinement,
    /// whose forcing re-enters the same pred-func lazy while the call's
    /// arguments are being typed and panics. Writes and havoc still
    /// apply so later arguments can invalidate the refinement.
    skip_read_recording: bool,
    /// The location of the constructor of the class whose body is being visited, with the
    /// variables of the fields it must assign (`experimental.strict_property_initialization`).
    class_field_inits: Option<(ALoc, Rc<Bindings<ALoc>>)>,
    /// Whether the code being visited is a constructor's own code, whose assignments to
    /// `this.x` count. Nested functions may run at any time, and a nested class's `this` is
    /// another object, so neither counts.
    in_constructor: bool,
    /// Where the walk is relative to the field initializers of the class being visited
    /// (`experimental.strict_property_initialization`).
    field_initializer: FieldInitializer,
    /// Whether the `yield`s of the function being visited read its `GeneratorNext`. As in
    /// TypeScript, only those of a generator with a return annotation do: an unannotated
    /// generator's `TNext` is inferred from its `yield`s.
    yields_read_generator_next: bool,
}

impl NameResolverState {
    fn new(env: FullEnv, exclude_syms: FlowOrdSet<FlowSmolStr>) -> Self {
        thread_local! {
            static CACHED_VALUES: ReadEntryMap = FlowRedBlackTreeMap::new();
            static CACHED_REFI_INFO: FlowOrdMap<ALoc, RefinementInvalidation> = FlowOrdMap::new();
            static CACHED_WRITE_ENTRIES: FlowOrdMap<env_api::EnvKey<ALoc>, EnvEntry<ALoc>> = FlowOrdMap::new();
            static CACHED_REFI_HEAP: FlowOrdMap<RefinementId, RefinementChain> = FlowOrdMap::new();
            static CACHED_PRED: FlowRedBlackTreeMap<ALoc, env_api::PredFuncInfo<ALoc>> = FlowRedBlackTreeMap::new();
            static CACHED_BINDINGS: FlowOrdMap<ALoc, FlowSmolStr> = FlowOrdMap::new();
        }
        NameResolverState {
            values: CACHED_VALUES.with(|c| c.clone()),
            refinement_invalidation_info: CACHED_REFI_INFO.with(|c| c.clone()),
            write_entries: CACHED_WRITE_ENTRIES.with(|c| c.clone()),
            type_guard_consistency_maps: TypeGuardConsistencyMaps::new(),
            assertion_consistency_maps: AssertionConsistencyMaps::new(),
            curr_id: 0,
            refinement_heap: RefCell::new(CACHED_REFI_HEAP.with(|c| c.clone())),
            latest_refinements: Vec::new(),
            env,
            exclude_value_syms: exclude_syms.dupe(),
            exclude_type_syms: exclude_syms,
            abrupt_completion_envs: FlowVector::new(),
            possible_labeled_continues: FlowVector::new(),
            type_guard_name: None,
            inferred_type_guard_candidate: None,
            visiting_hoisted_type: false,
            in_conditional_type_extends: false,
            interface_merge_conflicts: BTreeMap::new(),
            declare_class_interface_merge_conflicts: BTreeMap::new(),
            namespace_merge_conflicts: BTreeMap::new(),
            declare_namespace_read_recorder: DeclareNamespaceReadRecorder::new(),
            current_declare_module: None,
            declare_module_reads: FlowOrdMap::new(),
            jsx_base_name: None,
            pred_func_map: CACHED_PRED.with(|c| c.clone()),
            current_bindings: CACHED_BINDINGS.with(|c| c.clone()),
            in_param_default: false,
            invalid_type_param_default_locs: FlowOrdSet::new(),
            untracked_member_writes: FlowOrdSet::new(),
            cyclic_type_param_locs: FlowOrdSet::new(),
            recursive_type_param_locs: FlowOrdSet::new(),
            class_type_params: FlowOrdSet::new(),
            static_hidden_type_params: FlowOrdSet::new(),
            invalid_static_type_param_locs: FlowOrdSet::new(),
            in_loop_scout: false,
            skip_read_recording: false,
            class_field_inits: None,
            in_constructor: false,
            field_initializer: FieldInitializer::None,
            yields_read_generator_next: false,
        }
    }
}

/// The name of the field that `element` declares and whether it is private, unless `element` is
/// not a field or its key does not state its name.
fn field_name(
    element: &flow_parser::ast::class::BodyElement<ALoc, ALoc>,
) -> Option<(FlowSmolStr, bool)> {
    use flow_parser::ast::class::BodyElement;

    match element {
        BodyElement::Property(prop) => {
            flow_analysis::hoister::property_key_name(&prop.key, prop.variance.as_ref())
                .map(|(name, _)| (name, false))
        }
        BodyElement::PrivateField(field) => Some((field.key.name.dupe(), true)),
        _ => None,
    }
}

/// Whether `element` declares an optional field (`x?: T`), which may hold `undefined`.
fn is_optional_field(element: &flow_parser::ast::class::BodyElement<ALoc, ALoc>) -> bool {
    use flow_parser::ast::class::BodyElement;

    match element {
        BodyElement::Property(prop) => prop.optional,
        BodyElement::PrivateField(field) => field.optional,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatternWriteKind {
    VarBinding,
    LetBinding,
    ClassBinding,
    ConstBinding,
    FunctionBinding,
    ComponentBinding,
    AssignmentWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThisSuperBindingEnv {
    FunctionEnv,
    ClassInstanceEnv,
    ClassStaticEnv,
    IllegalThisEnv,
}

fn variable_declaration_binding_kind_to_pattern_write_kind(
    kind: Option<flow_parser::ast::VariableKind>,
) -> PatternWriteKind {
    use flow_parser::ast::VariableKind;
    match kind {
        None => PatternWriteKind::AssignmentWrite,
        Some(VariableKind::Var) => PatternWriteKind::VarBinding,
        Some(VariableKind::Let) => PatternWriteKind::LetBinding,
        Some(VariableKind::Const) => PatternWriteKind::ConstBinding,
    }
}

fn error_for_assignment_kind(
    name: &FlowSmolStr,
    assignment_loc: ALoc,
    def_loc_opt: Option<ALoc>,
    stored_binding_kind: flow_analysis::bindings::Kind,
    pattern_write_kind: PatternWriteKind,
    v: &Val<ALoc>,
    enable_const_params: bool,
) -> Option<ErrorMessage<ALoc>> {
    use flow_analysis::bindings::Kind as BK;
    use flow_common::reason::Name;

    fn is_bundled_in_core_dot_js(name: &str) -> bool {
        matches!(
            name,
            "ReadonlyArray"
                | "ReadonlyMap"
                | "ReadonlySet"
                | "$ReadOnlyMap"
                | "$ReadOnlySet"
                | "$ReadOnlyArray"
        )
    }

    fn binding_error(
        error: BindingError,
        assignment_loc: ALoc,
        name: FlowSmolStr,
        def_loc: ALoc,
    ) -> ErrorMessage<ALoc> {
        ErrorMessage::EBindingError(Box::new((error, assignment_loc, Name::new(name), def_loc)))
    }

    fn const_like_binding_error(
        assignment_loc: ALoc,
        name: &FlowSmolStr,
        def_loc: ALoc,
        binding_kind: AssignedConstLikeBindingType,
    ) -> ErrorMessage<ALoc> {
        ErrorMessage::EAssignConstLikeBinding(Box::new(EAssignConstLikeBindingData {
            loc: assignment_loc,
            definition_loc: def_loc,
            name: name.dupe(),
            binding_kind,
        }))
    }

    // Identifiers with no binding can never reintroduce "cannot reassign binding" errors
    let def_loc = def_loc_opt?;

    if is_bundled_in_core_dot_js(name.as_str()) {
        return Some(binding_error(
            BindingError::ENameAlreadyBoundInCoreJs,
            assignment_loc,
            name.dupe(),
            def_loc,
        ));
    }

    match (stored_binding_kind, pattern_write_kind) {
        (
            BK::Const | BK::DeclaredConst | BK::DeclaredNamespace,
            PatternWriteKind::AssignmentWrite,
        ) => Some(binding_error(
            BindingError::EConstReassigned,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (BK::Parameter, PatternWriteKind::AssignmentWrite) if enable_const_params => {
            Some(binding_error(
                BindingError::EConstParamReassigned,
                assignment_loc,
                name.dupe(),
                def_loc,
            ))
        }
        (BK::ComponentParameter, PatternWriteKind::AssignmentWrite) => Some(binding_error(
            BindingError::EConstParamReassigned,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (BK::Class | BK::DeclaredClass, PatternWriteKind::AssignmentWrite) => {
            Some(const_like_binding_error(
                assignment_loc,
                name,
                def_loc,
                AssignedConstLikeBindingType::ClassNameBinding,
            ))
        }
        (BK::Function, PatternWriteKind::AssignmentWrite) => Some(const_like_binding_error(
            assignment_loc,
            name,
            def_loc,
            AssignedConstLikeBindingType::FunctionNameBinding,
        )),
        (BK::Component, PatternWriteKind::AssignmentWrite) => Some(const_like_binding_error(
            assignment_loc,
            name,
            def_loc,
            AssignedConstLikeBindingType::ComponentNameBinding,
        )),
        (BK::Record, PatternWriteKind::AssignmentWrite) => Some(const_like_binding_error(
            assignment_loc,
            name,
            def_loc,
            AssignedConstLikeBindingType::RecordNameBinding,
        )),
        (BK::Import { .. } | BK::TsImport, PatternWriteKind::AssignmentWrite) => {
            Some(binding_error(
                BindingError::EImportReassigned,
                assignment_loc,
                name.dupe(),
                def_loc,
            ))
        }
        (BK::DeclaredFunction, PatternWriteKind::AssignmentWrite) => {
            Some(const_like_binding_error(
                assignment_loc,
                name,
                def_loc,
                AssignedConstLikeBindingType::DeclaredFunctionNameBinding,
            ))
        }
        (
            BK::Var | BK::DeclaredVar,
            PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) => Some(binding_error(
            BindingError::ENameAlreadyBound,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        // We ban var redeclaration on top of other JS illegal rebinding rules.
        (BK::Var | BK::DeclaredVar, PatternWriteKind::VarBinding) if assignment_loc != def_loc => {
            Some(binding_error(
                BindingError::EVarRedeclaration,
                assignment_loc,
                name.dupe(),
                def_loc,
            ))
        }
        (
            BK::Const
            | BK::Let
            | BK::Class
            | BK::Record
            | BK::Enum
            | BK::Function
            | BK::Component
            | BK::Import { .. }
            | BK::TsImport
            | BK::Interface { .. },
            PatternWriteKind::VarBinding
            | PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) if !ssa_val::is_undeclared(v) => Some(binding_error(
            BindingError::ENameAlreadyBound,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (
            BK::Type { .. } | BK::Interface { .. },
            PatternWriteKind::VarBinding
            | PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) if !ssa_val::is_undeclared(v) => {
            // TypeScript-style cross-namespace coexistence: a Type/Interface
            // binding can coexist with a value binding under the same name.
            // The value side is being declared here, so suppress the error.
            None
        }
        (
            BK::DeclaredClass | BK::DeclaredConst | BK::DeclaredNamespace | BK::DeclaredLet,
            PatternWriteKind::VarBinding
            | PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) if assignment_loc != def_loc => Some(binding_error(
            BindingError::ENameAlreadyBound,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (
            BK::DeclaredFunction,
            PatternWriteKind::VarBinding
            | PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::ComponentBinding,
        ) => Some(binding_error(
            BindingError::ENameAlreadyBound,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (BK::Enum, PatternWriteKind::AssignmentWrite) => Some(binding_error(
            BindingError::EEnumReassigned,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (
            BK::Type {
                imported,
                type_only_namespace,
            }
            | BK::Interface {
                imported,
                type_only_namespace,
            },
            PatternWriteKind::AssignmentWrite,
        ) => Some(binding_error(
            BindingError::ETypeInValuePosition {
                imported,
                type_only_namespace,
                name: name.dupe(),
            },
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        (
            BK::Parameter | BK::ComponentParameter,
            PatternWriteKind::VarBinding
            | PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) if (enable_const_params || matches!(stored_binding_kind, BK::ComponentParameter))
            && !ssa_val::is_undeclared(v) =>
        {
            Some(binding_error(
                BindingError::ENameAlreadyBound,
                assignment_loc,
                name.dupe(),
                def_loc,
            ))
        }
        (
            BK::Parameter | BK::ComponentParameter,
            PatternWriteKind::LetBinding
            | PatternWriteKind::ClassBinding
            | PatternWriteKind::ConstBinding
            | PatternWriteKind::FunctionBinding
            | PatternWriteKind::ComponentBinding,
        ) if !ssa_val::is_undeclared(v) => Some(binding_error(
            BindingError::ENameAlreadyBound,
            assignment_loc,
            name.dupe(),
            def_loc,
        )),
        _ => None,
    }
}

fn initialize_globals(
    is_lib: bool,
    exclude_syms: &FlowOrdSet<FlowSmolStr>,
    unbound_names: &BTreeSet<FlowSmolStr>,
    program_loc: ALoc,
    cache: &mut ValCache<ALoc>,
    values: &mut EnvValues,
) -> HashMap<VarKey, EnvVal> {
    use flow_common::reason::VirtualReason;
    use refinement_key::Proj;

    let mut globals = HashMap::with_capacity(unbound_names.len() + exclude_syms.len() + 10);

    for name in unbound_names {
        let key = VarKey::Name(name.dupe());
        let global_val = ssa_val::global(cache, name.dupe());
        let entry = EnvVal::new(EnvValInner {
            id: values.add(&key, global_val.dupe()),
            havoc: global_val,
            writes_by_closure_provider_val: None,
            def_loc: None,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind: BindingsKind::Var,
            kind_at_loc: BTreeMap::new(),
        });
        globals.insert(key, entry);
    }

    for name in exclude_syms {
        let key = VarKey::Name(name.dupe());
        let global_val = ssa_val::global(cache, name.dupe());
        let entry = EnvVal::new(EnvValInner {
            id: values.add(&key, global_val.dupe()),
            havoc: global_val,
            writes_by_closure_provider_val: None,
            def_loc: None,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind: BindingsKind::Var,
            kind_at_loc: BTreeMap::new(),
        });
        globals.insert(key, entry);
    }

    // this has to come later, since this can be thought to be unbound names
    // in SSA builder when it's used as a type.
    {
        let key = VarKey::Name(FlowSmolStr::new_inline("this"));
        let reason = VirtualReason::new(None, program_loc.dupe());
        let v = ssa_val::global_this(cache, reason);
        let entry = EnvVal::new(EnvValInner {
            id: values.add(&key, v.dupe()),
            havoc: v,
            writes_by_closure_provider_val: None,
            def_loc: None,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind: BindingsKind::Var,
            kind_at_loc: BTreeMap::new(),
        });
        globals.insert(key, entry);
    }

    if !is_lib {
        let module_name = FlowSmolStr::new_inline("module");
        let exports_name = FlowSmolStr::new_inline("exports");
        let key = VarKey::Name(module_name.dupe());
        let module_val = ssa_val::global(cache, module_name);
        let exports_val = ssa_val::global(cache, exports_name);

        let mut heap_refinements = FlowRedBlackTreeMap::new();
        heap_refinements.insert(
            FlowVector::unit(Proj::Prop(FlowSmolStr::new_inline("exports"))),
            Ok(exports_val),
        );

        let entry = EnvVal::new(EnvValInner {
            id: values.add(&key, module_val.dupe()),
            havoc: module_val,
            writes_by_closure_provider_val: None,
            def_loc: None,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind: BindingsKind::Var,
            kind_at_loc: BTreeMap::new(),
        });
        values.set_heap_refinements(&entry, heap_refinements);
        globals.insert(key, entry);
    }

    globals
}

/// statement.rs tries to extract the name and traverse at the location of the
/// jsx element if it's an identifier, otherwise it just traverses the
/// jsx_pragma expression
fn extract_jsx_basename(
    expr: &flow_parser::ast::expression::Expression<flow_aloc::ALoc, flow_aloc::ALoc>,
) -> Option<FlowSmolStr> {
    use flow_parser::ast::expression::ExpressionInner;
    match expr.deref() {
        ExpressionInner::Identifier { inner, .. } => Some(inner.name.dupe()),
        _ => None,
    }
}

fn initial_env<Cx: Context>(
    cx: &Cx,
    is_lib: bool,
    exclude_syms: &FlowOrdSet<FlowSmolStr>,
    unbound_names: &BTreeSet<FlowSmolStr>,
    program_loc: ALoc,
    cache: &mut ValCache<ALoc>,
) -> (full_env::FullEnv, Option<FlowSmolStr>) {
    let mut values = EnvValues::new();
    let mut globals = initialize_globals(
        is_lib,
        exclude_syms,
        unbound_names,
        program_loc,
        cache,
        &mut values,
    );

    let exhaustive_key = VarKey::Synthetic(SyntheticVar::MaybeExhaustivelyChecked);
    let exhaustive_val = ssa_val::uninitialized(cache, ALoc::none());
    let exhaustive_entry = EnvVal::new(EnvValInner {
        id: values.add(&exhaustive_key, exhaustive_val.dupe()),
        havoc: exhaustive_val,
        writes_by_closure_provider_val: None,
        def_loc: None,
        invalidated_by_call: true,
        invalidated_by_all: true,
        kind: BindingsKind::Internal,
        kind_at_loc: BTreeMap::new(),
    });
    globals.insert(exhaustive_key, exhaustive_entry);

    // We need to make sure that the base name for jsx is always in scope.
    // statement.rs is going to read these identifiers at jsx calls, even if
    // they haven't been declared locally.
    let jsx_base_name = match cx.jsx() {
        JsxMode::JsxReact => Some(FlowSmolStr::new_inline("React")),
        JsxMode::JsxPragma(_, ast) => extract_jsx_basename(&ast),
    };

    if let Some(ref jsx_name) = jsx_base_name {
        // We use a global here so that if the base name is never created locally
        // we first check the globals before emitting an error
        let key = VarKey::Name(jsx_name.dupe());
        let global_val = ssa_val::global(cache, jsx_name.dupe());
        let env_val = EnvVal::new(EnvValInner {
            id: values.add(&key, global_val.dupe()),
            havoc: global_val,
            writes_by_closure_provider_val: None,
            def_loc: None,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind: BindingsKind::Var,
            kind_at_loc: BTreeMap::new(),
        });
        globals.insert(key, env_val);
    }

    (
        full_env::FullEnv::init(
            globals,
            Rc::new(RefCell::new(values)),
            flow_common::files::has_ts_ext(&cx.file()),
        ),
        jsx_base_name,
    )
}

/// The states at the `?.` of an optional chain from which the code after the chain may start
/// (see `with_optional_chain_short_circuits`).
struct ShortCircuits {
    saved: Vec<PartialEnvSnapshot>,
    /// The links of the chain whose `?.` needs its state saved.
    points: BTreeSet<ALoc>,
}

/// The links of the optional chain `chain` whose `?.` needs its state saved for the code after
/// the chain. Only a call, which can also change what closures assign, or a computed key that is
/// more than a literal or a name can change a variable in a chain: reading a property changes
/// nothing. So the states at the `?.`s between two such links are the same, and the state at a
/// `?.` that no such link follows is the state at the end of the chain. Of the `?.`s between two
/// such links, the first is kept: the later ones only add refinements, which the saved states
/// leave out.
fn optional_chain_short_circuit_points(chain: &Expression<ALoc, ALoc>) -> BTreeSet<ALoc> {
    use flow_parser::ast::expression::OptionalCallKind;
    use flow_parser::ast::expression::OptionalMemberKind;
    use flow_parser::ast::expression::member::Property;

    // Walks from the end of the chain to its start. In a link, the `?.` comes before the call or
    // the key.
    let mut points = BTreeSet::new();
    let mut written_after = false;
    let mut first_since_write: Option<ALoc> = None;
    let mut link = chain;
    loop {
        let (writes, optional, next) = match link.deref() {
            ExpressionInner::OptionalMember { inner, .. } => {
                let writes = match &inner.member.property {
                    Property::PropertyExpression(key) => !matches!(
                        key.deref(),
                        ExpressionInner::StringLiteral { .. }
                            | ExpressionInner::NumberLiteral { .. }
                            | ExpressionInner::Identifier { .. }
                    ),
                    Property::PropertyIdentifier(_) | Property::PropertyPrivateName(_) => false,
                };
                let optional = matches!(inner.optional, OptionalMemberKind::Optional);
                (writes, optional, &inner.member.object)
            }
            ExpressionInner::OptionalCall { inner, .. } => {
                let optional = matches!(inner.optional, OptionalCallKind::Optional);
                (true, optional, &inner.call.callee)
            }
            _ => break,
        };
        if writes {
            points.extend(first_since_write.take());
            written_after = true;
        }
        if optional && written_after {
            first_since_write = Some(link.loc().dupe());
        }
        link = next;
    }
    points.extend(first_since_write);
    points
}

fn conj_total(t1: Option<RefinementProp>, t2: Option<RefinementProp>) -> Option<RefinementProp> {
    match (t1, t2) {
        (Some(t1), Some(t2)) => Some(RefinementProp::and(t1, t2)),
        (Some(t), None) | (None, Some(t)) => Some(t),
        (None, None) => None,
    }
}

/// The objects of the `?.` links of `e`: `x` in `x?.y`, and `x` and `x.y` in `x?.y?.z`. When one of
/// them is nullish, `e` is `undefined`.
fn optional_chain_bases(
    mut e: &Expression<ALoc, ALoc>,
) -> Vec<refinement_key::RefinementKey<ALoc>> {
    let mut bases = Vec::new();
    while let ExpressionInner::OptionalMember { inner, .. } = e.deref() {
        e = &inner.member.object;
        if let ast::expression::OptionalMemberKind::Optional = inner.optional
            && let Some(base) = refinement_key::RefinementKey::of_expression(e)
        {
            bases.push(base);
        }
    }
    bases
}

/// The union of two changesets. For a lookup in both, the larger one keeps its value.
fn union_changesets(c1: LookupMap, c2: LookupMap) -> LookupMap {
    let (mut larger, smaller) = if c1.len() >= c2.len() {
        (c1, c2)
    } else {
        (c2, c1)
    };
    for (lookup, val) in smaller.iter() {
        if !larger.contains_key(lookup) {
            larger.insert(lookup.dupe(), val.dupe());
        }
    }
    larger
}

fn empty_refinements() -> RefinementMaps {
    thread_local! {
        static CACHED: RefinementMaps = RefinementMaps {
            applied: FlowRedBlackTreeMap::new(),
            changeset: Changeset::default(),
            total: None,
        };
    }
    CACHED.with(|c| c.clone())
}

use flow_parser::ast::Program;

struct PendingJsdocFunc {
    this_loc: Option<ALoc>,
    type_guard: Option<(ALoc, FlowSmolStr, bool)>,
    has_return: bool,
}

struct NameResolver<'a, Cx: Context, Fl: Flow<Cx = Cx>> {
    cx: &'a mut Cx,
    class_stack: FlowVector<ALoc>,
    env_state: NameResolverState,
    cache: Rc<RefCell<ValCache<ALoc>>>,
    simplify_cache: RefCell<HashMap<usize, Rc<Vec<env_api::WriteLoc<ALoc>>>>>,
    enable_enums: bool,
    is_ts: bool,
    enable_const_params: bool,
    strict_property_initialization: bool,
    provider_info: Rc<provider_api::Info<ALoc>>,
    prepass_info: &'a flow_analysis::scope_api::ScopeInfo<ALoc>,
    prepass_values: &'a flow_analysis::ssa_api::Values<ALoc>,
    assertion_calls: BTreeMap<ALoc, AssertionInfo>,
    invalidation_caches: RefCell<invalidation_api::InvalidationCaches<ALoc>>,
    jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc>,
    pending_var_decl_jsdoc_has_annot: bool,
    pending_jsdoc_func: Option<PendingJsdocFunc>,
    active_jsdoc_type_guard: Option<(ALoc, ALoc, FlowSmolStr, bool)>,
    match_arg_loc: Option<(ALoc, ALoc)>,
    _phantom: std::marker::PhantomData<Fl>,
}

impl<'a, Cx: Context, Fl: Flow<Cx = Cx>> WithBindings<ALoc, AbruptCompletion>
    for NameResolver<'a, Cx, Fl>
{
    fn with_bindings<T>(
        &mut self,
        _lexical: bool,
        _loc: ALoc,
        bindings: Bindings<ALoc>,
        visit: impl FnOnce(&mut Self) -> Result<T, AbruptCompletion>,
    ) -> Result<T, AbruptCompletion> {
        self.with_scoped_bindings(ThisSuperBindingEnv::FunctionEnv, &bindings, visit)
    }

    fn with_type_param_default<T>(
        &mut self,
        visit: impl FnOnce(&mut Self) -> Result<T, AbruptCompletion>,
    ) -> Result<T, AbruptCompletion> {
        self.with_in_param_default(visit)
    }

    fn with_type_params<T>(
        &mut self,
        tparams: &flow_parser::ast::types::TypeParams<ALoc, ALoc>,
        visit: impl FnOnce(&mut Self) -> Result<T, AbruptCompletion>,
    ) -> Result<T, AbruptCompletion> {
        let analysis = analyze_type_params(tparams);
        let cycles = analysis.cycles();
        for (members, reference_loc) in cycles.invalid {
            let target = *members.first();
            for member in members {
                self.env_state
                    .cyclic_type_param_locs
                    .insert(tparams.params[member].name.loc.dupe());
            }
            Fl::add_output(
                self.cx,
                ErrorMessage::ETrivialRecursiveTypeParameter(Box::new((
                    reference_loc,
                    tparams.params[target].name.name.dupe(),
                ))),
            );
        }
        for member in cycles.recursive {
            self.env_state
                .recursive_type_param_locs
                .insert(tparams.params[member].name.loc.dupe());
        }
        visit(self)
    }
}

impl<'a, Cx: Context, Fl: Flow<Cx = Cx>> NameResolver<'a, Cx, Fl> {
    fn new(
        cx: &'a mut Cx,
        is_lib: bool,
        exclude_syms: FlowOrdSet<FlowSmolStr>,
        prepass: (
            &'a flow_analysis::scope_api::ScopeInfo<ALoc>,
            &'a flow_analysis::ssa_api::Values<ALoc>,
            &BTreeSet<FlowSmolStr>,
        ),
        provider_info: Rc<provider_api::Info<ALoc>>,
        assertion_calls: BTreeMap<ALoc, AssertionInfo>,
        program_loc: ALoc,
    ) -> Self {
        let (prepass_info, prepass_values, unbound_names) = prepass;
        let enable_enums = cx.enable_enums();
        let file = cx.file();
        let is_ts = flow_common::files::has_ts_ext(&file);
        let jsdoc_types = if is_lib {
            flow_parser_utils::jsdoc_type::JsdocTypeMap::empty()
        } else {
            cx.jsdoc_types()
        };
        let enable_const_params = cx.enable_const_params();
        let strict_property_initialization = cx.strict_property_initialization();
        let cache = Rc::new(RefCell::new(ValCache::new()));
        let (env, jsx_base_name) = initial_env(
            cx,
            is_lib,
            &exclude_syms,
            unbound_names,
            program_loc,
            &mut cache.borrow_mut(),
        );
        let mut env_state = NameResolverState::new(env, exclude_syms);
        env_state.jsx_base_name = jsx_base_name;
        NameResolver {
            cx,
            env_state,
            cache,
            simplify_cache: RefCell::new(HashMap::new()),
            enable_enums,
            is_ts,
            enable_const_params,
            strict_property_initialization,
            provider_info,
            prepass_info,
            prepass_values,
            assertion_calls,
            invalidation_caches: RefCell::new(invalidation_api::InvalidationCaches::new()),
            class_stack: FlowVector::new(),
            jsdoc_types,
            pending_var_decl_jsdoc_has_annot: false,
            pending_jsdoc_func: None,
            active_jsdoc_type_guard: None,
            match_arg_loc: None,
            _phantom: std::marker::PhantomData,
        }
    }

    fn visit_jsdoc_type_annot(
        &mut self,
        annot: &ast::types::Annotation<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.hoist_annotations(|this| this.type_annotation(annot))
    }

    fn visit_jsdoc_func_type_body(
        &mut self,
        ft: &ast::types::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.hoist_annotations(|this| {
            if let Some(this_tp) = &ft.params.this {
                this.function_this_param_type(this_tp)?;
            }
            for p in ft.params.params.iter() {
                this.function_param_type(p)?;
            }
            if let Some(rest) = &ft.params.rest {
                this.function_rest_param_type(rest)?;
            }
            this.function_type_return_annotation(&ft.return_)
        })
    }

    fn jsdoc_type_guard_info(
        annot: &ast::types::Annotation<ALoc, ALoc>,
        func: &ast::function::Function<ALoc, ALoc>,
    ) -> (Option<(ALoc, FlowSmolStr, bool)>, bool) {
        if !matches!(func.return_, ast::function::ReturnAnnot::Missing(_)) {
            return (None, false);
        }
        let TypeInner::Function { inner: ft, .. } = annot.annotation.deref() else {
            return (None, false);
        };
        match &ft.return_ {
            ast::types::function::ReturnAnnotation::TypeGuard(tg) => {
                let guard_id = &tg.guard.0;
                let mapped_name = flow_parser_utils::jsdoc_type::map_type_guard_param(
                    ft,
                    &func.params,
                    &guard_id.name,
                );
                (
                    Some((
                        guard_id.loc.dupe(),
                        mapped_name,
                        matches!(tg.kind, TypeGuardKind::Asserts),
                    )),
                    true,
                )
            }
            ast::types::function::ReturnAnnotation::Available(_) => (None, true),
            ast::types::function::ReturnAnnotation::Missing(_) => (None, false),
        }
    }

    fn with_jsdoc_func(
        &mut self,
        func: &ast::function::Function<ALoc, ALoc>,
        jsdoc_annot: Option<&ast::types::Annotation<ALoc, ALoc>>,
        allow_fn_sig: bool,
        allow_this: bool,
        on_tparams: impl FnOnce(
            &mut Self,
            bool,
            &ast::types::Function<ALoc, ALoc>,
        ) -> Result<(), AbruptCompletion>,
        on_default: impl FnOnce(&mut Self, bool) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        let jsdoc_fn = if allow_fn_sig {
            jsdoc_annot
                .and_then(flow_parser_utils::jsdoc_type::FuncAnnot::from_annot)
                .and_then(|jf| jf.as_function())
        } else {
            None
        };
        let jsdoc_tparams = jsdoc_fn.and_then(|ft| {
            if func.tparams.is_none() {
                ft.tparams.as_ref()
            } else {
                None
            }
        });
        let this_loc = if allow_this && func.params.this_.is_none() {
            jsdoc_fn.and_then(|ft| ft.params.this.as_ref().map(|tp| tp.loc.dupe()))
        } else {
            None
        };
        let has_this_param = func.params.this_.is_some() || this_loc.is_some();
        let (type_guard, has_return) = if allow_fn_sig && let Some(a) = jsdoc_annot {
            Self::jsdoc_type_guard_info(a, func)
        } else {
            (None, false)
        };
        let pending = (this_loc.is_some() || type_guard.is_some() || has_return).then_some(
            PendingJsdocFunc {
                this_loc,
                type_guard,
                has_return,
            },
        );
        let prev = std::mem::replace(&mut self.pending_jsdoc_func, pending);
        let res = if jsdoc_tparams.is_some()
            && let Some(ft) = jsdoc_fn
        {
            on_tparams(self, has_this_param, ft)
        } else {
            if let Some(annot) = jsdoc_annot {
                self.with_function_arguments(func.sig_loc.dupe(), |this| {
                    this.visit_jsdoc_type_annot(annot)
                })?;
            }
            on_default(self, has_this_param)
        };
        self.pending_jsdoc_func = prev;
        res
    }

    fn with_jsdoc_method(
        &mut self,
        func: &ast::function::Function<ALoc, ALoc>,
        jsdoc_annot: Option<&ast::types::Annotation<ALoc, ALoc>>,
        allow_fn_sig: bool,
        allow_this: bool,
        visit: impl Fn(&mut Self, bool) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        self.with_jsdoc_func(
            func,
            jsdoc_annot,
            allow_fn_sig,
            allow_this,
            |this, has_this_param, ft| {
                this.with_function_arguments(func.sig_loc.dupe(), |this| {
                    scope_builder::scoped_type_params(
                        this,
                        true,
                        ft.tparams.as_ref(),
                        true,
                        &|this_inner, f| this_inner.hoist_annotations(|this_inner2| f(this_inner2)),
                        &|this_inner| {
                            this_inner.visit_jsdoc_func_type_body(ft)?;
                            visit(this_inner, has_this_param)
                        },
                    )
                })
            },
            |this, has_this_param| visit(this, has_this_param),
        )
    }

    fn valid_declaration_check(&mut self, name: &FlowSmolStr, loc: &ALoc) {
        use invalidation_api::InitializationValid;
        use invalidation_api::declaration_validity;

        let mut error =
            |null_write: Option<ALoc>,
             possible_generic_escape_locs: &flow_data_structure_wrapper::ord_set::FlowOrdSet<
                ALoc,
            >| {
                let null_write = null_write.map(|null_loc| NullWrite {
                    null_loc: null_loc.dupe(),
                    initialized: loc == &null_loc,
                });
                Fl::add_output(
                    self.cx,
                    ErrorMessage::EInvalidDeclaration(Box::new(EInvalidDeclarationData {
                        declaration_loc: loc.dupe(),
                        name: name.dupe(),
                        null_write,
                        possible_generic_escape_locs: possible_generic_escape_locs
                            .iter()
                            .duped()
                            .collect(),
                    })),
                );
            };

        match declaration_validity(
            self.prepass_info,
            self.prepass_values,
            &self.provider_info,
            loc,
        ) {
            InitializationValid::Valid => {}
            InitializationValid::NotWritten {
                possible_generic_escape_locs,
            } => {
                error(None, &possible_generic_escape_locs);
            }
            InitializationValid::NullWritten {
                null_provider_loc,
                possible_generic_escape_locs,
            } => {
                error(Some(null_provider_loc), &possible_generic_escape_locs);
            }
        }
    }

    fn values(&self) -> env_api::Values<ALoc> {
        let mut result = env_api::Values::new();
        for (key, read_entry) in &self.env_state.values {
            let read = ssa_val::simplify(
                &mut *self.simplify_cache.borrow_mut(),
                read_entry.def_loc.dupe(),
                read_entry.val_binding_kind,
                read_entry.name.dupe(),
                &read_entry.value,
            );
            result.insert(key.dupe(), read);
        }
        result
    }

    fn jsx_base_name(&self) -> Option<FlowSmolStr> {
        self.env_state.jsx_base_name.dupe()
    }

    fn take_write_entries(&mut self) -> EnvMap<ALoc, EnvEntry<ALoc>> {
        let mut map = EnvMap::empty();
        map.extend(std::mem::take(&mut self.env_state.write_entries));
        map
    }

    fn refinement_invalidation_info(&self) -> FlowOrdMap<ALoc, RefinementInvalidation> {
        self.env_state.refinement_invalidation_info.dupe()
    }

    fn take_type_guard_consistency_maps(&mut self) -> TypeGuardConsistencyMaps<ALoc> {
        std::mem::replace(
            &mut self.env_state.type_guard_consistency_maps,
            TypeGuardConsistencyMaps::new(),
        )
    }

    fn take_assertion_consistency_maps(&mut self) -> AssertionConsistencyMaps<ALoc> {
        std::mem::take(&mut self.env_state.assertion_consistency_maps)
    }

    fn pred_func_map(&self) -> FlowRedBlackTreeMap<ALoc, env_api::PredFuncInfo<ALoc>> {
        self.env_state.pred_func_map.dupe()
    }

    fn take_assertion_calls(&mut self) -> BTreeMap<ALoc, AssertionInfo> {
        std::mem::take(&mut self.assertion_calls)
    }

    fn interface_merge_conflicts(&self) -> FlowOrdMap<ALoc, Vec<ALoc>> {
        self.env_state
            .interface_merge_conflicts
            .iter()
            .map(|(k, v)| (k.dupe(), v.clone()))
            .collect()
    }

    fn declare_class_interface_merge_conflicts(&self) -> FlowOrdMap<ALoc, Vec<ALoc>> {
        self.env_state
            .declare_class_interface_merge_conflicts
            .iter()
            .map(|(k, v)| (k.dupe(), v.clone()))
            .collect()
    }

    fn namespace_merge_conflicts(&self) -> FlowOrdMap<ALoc, Vec<ALoc>> {
        self.env_state
            .namespace_merge_conflicts
            .iter()
            .map(|(k, v)| (k.dupe(), v.clone()))
            .collect()
    }

    fn is_assigning_write(&self, key: &env_api::EnvKey<ALoc>) -> bool {
        self.env_state
            .write_entries
            .get(key)
            .is_some_and(|entry| match entry {
                EnvEntry::AssigningWrite(_) | EnvEntry::GlobalWrite(_) => true,
                EnvEntry::NonAssigningWrite => false,
            })
    }

    fn merge_vals_with_havoc(
        &self,
        havoc: &Val<ALoc>,
        def_loc: &Option<ALoc>,
        v1: &Val<ALoc>,
        v2: &Val<ALoc>,
    ) -> Val<ALoc> {
        if ssa_val::id_of_val(v1) == ssa_val::id_of_val(v2) {
            return v1.dupe();
        }
        let can_merge_with_havoc = |v_havoc: &Val<ALoc>, v_other: &Val<ALoc>| -> bool {
            ssa_val::id_of_val(v_havoc) == ssa_val::id_of_val(havoc)
                && ssa_val::writes_of_uninitialized(
                    |id| self.refinement_may_be_undefined(RefinementId(id)),
                    v_other,
                )
                .is_empty()
        };
        match def_loc {
            Some(loc) => match self.provider_info.providers_of_def(loc) {
                Some(def_providers)
                    if matches!(
                        def_providers.state,
                        flow_env_builder::find_providers::State::AnnotatedVar { .. }
                            | flow_env_builder::find_providers::State::InitializedVar
                    ) && (can_merge_with_havoc(v1, v2) || can_merge_with_havoc(v2, v1)) =>
                {
                    havoc.dupe()
                }
                _ => ssa_val::merge(&mut self.cache.borrow_mut(), v1.dupe(), v2.dupe()),
            },
            None => ssa_val::merge(&mut self.cache.borrow_mut(), v1.dupe(), v2.dupe()),
        }
    }

    fn is_excluded_ordinary_name(&self, name: &FlowSmolStr) -> bool {
        self.env_state.exclude_value_syms.contains(name)
    }

    fn is_excluded_type_name(&self, name: &FlowSmolStr) -> bool {
        self.env_state.exclude_type_syms.contains(name)
    }

    fn new_id(&mut self) -> usize {
        let new_id = self.env_state.curr_id;
        self.env_state.curr_id += 1;
        new_id
    }

    fn should_invalidate(&self, all: bool, def_loc: &Option<ALoc>) -> bool {
        match def_loc {
            None => true,
            Some(loc) => invalidation_api::should_invalidate(
                all,
                &mut self.invalidation_caches.borrow_mut(),
                self.prepass_info,
                self.prepass_values,
                loc.dupe(),
            ),
        }
    }

    /// Value-namespace read with type-namespace fallback. Mirrors the legacy
    /// single-map behavior: a name like an interface used in value position
    /// (e.g. `new I()`, where I is an interface) resolves to the type
    /// binding so downstream type checking can flag it as a "type used as
    /// value" error rather than crashing on a missing env entry.
    fn env_read(&self, x: &FlowSmolStr) -> EnvVal {
        let key = &VarKey::Name(x.dupe());
        let value_entry = self
            .env_state
            .env
            .env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key);
        match value_entry {
            Some(v) if v.def_loc.is_none() && self.env_state.jsx_base_name.as_ref() == Some(x) => {
                match self
                    .env_state
                    .env
                    .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
                {
                    Some(type_v) if type_v.def_loc.is_some() => type_v,
                    _ => v,
                }
            }
            Some(v) => v,
            None => self
                .env_state
                .env
                .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
                .unwrap_or_else(|| panic!("Missing env entry: {}", x)),
        }
    }

    fn env_read_opt(&self, x: &FlowSmolStr) -> Option<EnvVal> {
        let key = &VarKey::Name(x.dupe());
        let value_entry = self
            .env_state
            .env
            .env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key);
        match value_entry {
            Some(v) if v.def_loc.is_none() && self.env_state.jsx_base_name.as_ref() == Some(x) => {
                match self
                    .env_state
                    .env
                    .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
                {
                    Some(type_v) if type_v.def_loc.is_some() => Some(type_v),
                    _ => Some(v),
                }
            }
            Some(v) => Some(v),
            None => self
                .env_state
                .env
                .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key),
        }
    }

    /// Read a variable the resolver added itself. Synthetic variables live only in the value
    /// namespace, so there is no type-namespace fallback.
    fn synthetic_env_read_opt(&self, var: SyntheticVar) -> Option<EnvVal> {
        let key = &VarKey::Synthetic(var);
        self.env_state
            .env
            .env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
    }

    /// Read a name in the type namespace. Used by visitor entry points for
    /// type-position references. Falls back to the value namespace if no
    /// type binding exists, mirroring type_sig's lookup_type behavior —
    /// needed for class names, declared classes, and other NValueAndType
    /// bindings to be reachable as types.
    fn type_env_read(&self, x: &FlowSmolStr) -> EnvVal {
        let key = &VarKey::Name(x.dupe());
        match self
            .env_state
            .env
            .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
        {
            Some(v) => v,
            None => self.env_read(x),
        }
    }

    /// Read a name written in type position. In a TypeScript file, where a value binding other
    /// than an import or a namespace never names a type, a name that no binding of the type
    /// namespace covers is a global.
    fn type_env_read_opt(&self, x: &FlowSmolStr) -> Option<EnvVal> {
        let key = &VarKey::Name(x.dupe());
        match self
            .env_state
            .env
            .type_env_read_opt(|env_val| self.should_havoc_val_to_initialized(env_val), key)
        {
            Some(v) => Some(v),
            None if self.is_ts => {
                let global_val = ssa_val::global(&mut *self.cache.borrow_mut(), x.dupe());
                Some(EnvVal::new(EnvValInner {
                    id: self.env_state.env.add_binding(key, global_val.dupe()),
                    havoc: global_val,
                    writes_by_closure_provider_val: None,
                    def_loc: None,
                    invalidated_by_call: true,
                    invalidated_by_all: true,
                    kind: BindingsKind::Var,
                    kind_at_loc: BTreeMap::new(),
                }))
            }
            None => self.env_read_opt(x),
        }
    }

    fn env_read_into_snapshot_from_below(&self, x: &VarKey) -> PartialEnvEntry {
        self.env_state
            .env
            .env_read_entry_from_below(|env_val| self.should_havoc_val_to_initialized(env_val), x)
    }

    fn partial_env_snapshot_read(&self, x: &VarKey, env: &PartialEnvSnapshot) -> PartialEnvEntry {
        partial_env_snapshot::read_with_fallback(x, env, |x| {
            self.env_read_into_snapshot_from_below(x)
        })
    }

    fn env_snapshot(&self) -> PartialEnvSnapshot {
        self.env_state.env.snapshot()
    }

    /// We often want to merge the refinement scopes and writes of two environments with
    /// different strategies, especially in logical refinement scopes. In order to do that, we
    /// need to be able to get the writes in our env without the refinement writes. Then we
    /// can merge the refinements from two environments using either AND or OR, and then we can
    /// merge the writes and reapply the merged refinement if the ssa_id in unchanged.
    ///
    /// An alternative implementation here might have just used PHI nodes to model disjunctions
    /// and successive refinement writes to model conjunctions, but it's not clear that that
    /// approach is simpler than this one.
    fn env_snapshot_without_latest_refinements(&self) -> PartialEnvSnapshot {
        struct RefinementsByKey {
            value: BTreeMap<VarKey, BTreeSet<usize>>,
            heap: BTreeMap<VarKey, BTreeMap<FlowVector<Proj>, BTreeSet<usize>>>,
        }

        fn refinements_by_key(refinement_maps: &RefinementMaps) -> RefinementsByKey {
            let mut result = RefinementsByKey {
                value: BTreeMap::new(),
                heap: BTreeMap::new(),
            };
            for (lookup_key, refinement_id) in refinement_maps.applied.values() {
                let key = VarKey::Name(lookup_key.base.dupe());
                if lookup_key.projections.is_empty() {
                    result.value.entry(key).or_default().insert(refinement_id.0);
                } else {
                    result
                        .heap
                        .entry(key)
                        .or_default()
                        .entry(lookup_key.projections.dupe())
                        .or_default()
                        .insert(refinement_id.0);
                }
            }
            result
        }

        fn unrefine(refinement_ids: Option<&BTreeSet<usize>>, v: Val<ALoc>) -> Val<ALoc> {
            match refinement_ids {
                Some(refinement_ids) => {
                    let mut result = v;
                    for &ref_id in refinement_ids {
                        result = ssa_val::unrefine(ref_id, result);
                    }
                    result
                }
                None => v,
            }
        }

        let head = self.env_state.latest_refinements.last().unwrap();
        if head.applied.is_empty() {
            return self.env_snapshot();
        }
        let refinements_by_key = refinements_by_key(head);
        let mut snapshot = self.env_snapshot();
        let refined: BTreeSet<VarKey> = refinements_by_key
            .value
            .keys()
            .chain(refinements_by_key.heap.keys())
            .duped()
            .collect();
        self.env_state
            .env
            .iter_bindings_of(&refined, |name, env_val| {
                let value_refinement_ids = refinements_by_key.value.get(name);
                let heap_refinements_for_name = refinements_by_key.heap.get(name);
                let unrefined_env_val =
                    unrefine(value_refinement_ids, snapshot.values.val(env_val));
                let heap_refinements = snapshot.values.heap_refinements(env_val);
                let unrefined_heap_refinements = match heap_refinements_for_name {
                    None => heap_refinements,
                    Some(heap_refinements_for_name) => heap_refinements
                        .iter()
                        .map(|(projections, heap_val)| {
                            let new_val = match heap_val {
                                Err(invalidation_info) => Err(invalidation_info.dupe()),
                                Ok(v) => Ok(unrefine(
                                    heap_refinements_for_name.get(projections),
                                    v.dupe(),
                                )),
                            };
                            (projections.dupe(), new_val)
                        })
                        .collect(),
                };
                snapshot.values.set_val(env_val, unrefined_env_val);
                snapshot
                    .values
                    .set_heap_refinements(env_val, unrefined_heap_refinements);
            });
        snapshot
    }

    fn merge_heap_refinements(
        &self,
        hr1: &HeapRefinementMap,
        hr2: &HeapRefinementMap,
    ) -> HeapRefinementMap {
        if hr1.ptr_eq(hr2) {
            return hr1.dupe();
        }
        let mut result = FlowRedBlackTreeMap::new();

        // When we merge the heap refinements from two branches we cannot include
        // keys that did not appear on both sides. Take this example:
        // let obj = {};
        // if (true) {
        //   obj.foo = 3;
        // } else {
        //   obj.bar = 4;
        // }
        // (obj.foo: 3); // Should fail because the else branch does not add this refinement
        for (key, v1) in hr1 {
            if let Some(v2) = hr2.get(key) {
                let merged = match (v1, v2) {
                    (Ok(val1), Ok(val2)) => Ok(ssa_val::merge(
                        &mut *self.cache.borrow_mut(),
                        val1.dupe(),
                        val2.dupe(),
                    )),
                    (Err(info), Ok(_)) | (Ok(_), Err(info)) => Err(info.dupe()),
                    (Err(info1), Err(info2)) => {
                        let mut merged_info = info1.dupe();
                        for (k, v) in info2.iter() {
                            if merged_info.get(k).is_none() {
                                merged_info.insert(k.dupe(), *v);
                            }
                        }
                        Err(merged_info)
                    }
                };
                result.insert(key.dupe(), merged);
            }
        }

        result
    }

    // The functions below that set the environment from snapshots only go over the variables
    // that may differ between them: for the others, merging or resetting a binding to the value
    // it has gives that value.

    fn merge_remote_env(&self, env: &PartialEnvSnapshot) {
        // NOTE: env might have more keys than env_state.env, since the environment it
        // describes might be nested inside the current environment
        let changed = self.env_state.env.changed_vars(&[env]);
        self.env_state.env.iter_bindings_of(&changed, |x, env_val| {
            let entry = self.partial_env_snapshot_read(x, env);
            if env_val.def_loc == entry.def_loc {
                let current = self.env_state.env.entry(env_val);
                let merged_val = self.merge_vals_with_havoc(
                    &env_val.havoc,
                    &env_val.def_loc,
                    &current.env_val,
                    &entry.env_val,
                );
                self.env_state.env.set_val(env_val, merged_val);
                let merged_hr =
                    self.merge_heap_refinements(&current.heap_refinements, &entry.heap_refinements);
                self.env_state.env.set_heap_refinements(env_val, merged_hr);
            }
        });
    }

    fn merge_env(&self, env1: &PartialEnvSnapshot, env2: &PartialEnvSnapshot) {
        let mut changed = self.env_state.env.changed_vars(&[env1]);
        changed.extend(FullEnv::changed_vars_between(env1, env2));
        self.env_state.env.iter_bindings_of(&changed, |x, env_val| {
            let e1 = self.partial_env_snapshot_read(x, env1);
            let e2 = self.partial_env_snapshot_read(x, env2);
            let merged_val = self.merge_vals_with_havoc(
                &env_val.havoc,
                &env_val.def_loc,
                &e1.env_val,
                &e2.env_val,
            );
            self.env_state.env.set_val(env_val, merged_val);
            let merged_hr = self.merge_heap_refinements(&e1.heap_refinements, &e2.heap_refinements);
            self.env_state.env.set_heap_refinements(env_val, merged_hr);
        });
    }

    fn merge_self_env(&self, other_env: &PartialEnvSnapshot) {
        let changed = self.env_state.env.changed_vars(&[other_env]);
        self.env_state.env.iter_bindings_of(&changed, |x, env_val| {
            let entry = self.partial_env_snapshot_read(x, other_env);
            let current = self.env_state.env.entry(env_val);
            let merged_val = self.merge_vals_with_havoc(
                &env_val.havoc,
                &env_val.def_loc,
                &current.env_val,
                &entry.env_val,
            );
            self.env_state.env.set_val(env_val, merged_val);
            let merged_hr =
                self.merge_heap_refinements(&current.heap_refinements, &entry.heap_refinements);
            self.env_state.env.set_heap_refinements(env_val, merged_hr);
        });
    }

    fn reset_env(&self, env0: &PartialEnvSnapshot) {
        let changed = self.env_state.env.changed_vars(&[env0]);
        self.env_state.env.iter_bindings_of(&changed, |x, env_val| {
            let entry = self.partial_env_snapshot_read(x, env0);
            self.env_state.env.set_entry(env_val, &entry);
        });
    }

    fn reset_to_unreachable_env(&self) {
        self.env_state
            .env
            .reset_to_unreachable_env(&mut self.cache.borrow_mut());
    }

    /// This method applies a function over the value stored with a refinement key. It is
    /// mostly just a convenient helper so that the process of deconstructing the
    /// key and finding the appropriate Val.t does not have to be repeated in
    /// every method that needs to update an entry. The create_val_for_heap argument can
    /// be used to specify what value to apply the function to if the heap entry
    /// does not yet exist.
    ///
    /// In addition to updating the Val.t, if the callback Val.t updating function
    /// is called (i.e. if we find a value to update), we'll return any additional
    /// data that the function itself returns (as the first element of its return
    /// type tuple). In addition, if we end up creating a new val.t as part of a heap
    /// refinement, we'll return that val.t as well. In cases where this information
    /// isn't necessary, callers can call `map_val_with_lookup` below instead.
    fn map_val_with_lookup_result<R, F>(
        &mut self,
        lookup: &refinement_key::Lookup,
        create_val_for_heap: Option<impl FnOnce(&mut Self) -> Val<ALoc>>,
        f: F,
    ) -> Option<(R, Option<Val<ALoc>>)>
    where
        F: FnOnce(&mut Self, Val<ALoc>) -> (R, Val<ALoc>),
    {
        let base = &lookup.base;
        let projections = &lookup.projections;

        let env_val = self.env_read_opt(base)?;

        if projections.is_empty() {
            let val = self.env_state.env.val(&env_val);
            let (res, new_val) = f(self, val);
            let env_val = self.env_read_opt(base)?;
            self.env_state.env.set_val(&env_val, new_val);
            Some((res, None))
        } else {
            let find_result = self
                .env_state
                .env
                .heap_refinements(&env_val)
                .get(projections)
                .cloned();

            let (res, new_heap_refinements) = match find_result {
                Some(Ok(heap_val)) => {
                    let (res, new_val) = f(self, heap_val);
                    let env_val = self.env_read_opt(base)?;
                    let mut new_hr = self.env_state.env.heap_refinements(&env_val);
                    new_hr.insert(projections.dupe(), Ok(new_val));
                    (Some((res, None)), new_hr)
                }
                None | Some(Err(_)) => match create_val_for_heap {
                    Some(create_default) => {
                        let default = create_default(self);
                        let (res, new_val) = f(self, default.dupe());
                        let env_val = self.env_read_opt(base)?;
                        let mut new_hr = self.env_state.env.heap_refinements(&env_val);
                        new_hr.insert(projections.dupe(), Ok(new_val));
                        (Some((res, Some(default))), new_hr)
                    }
                    None => {
                        let env_val = self.env_read_opt(base)?;
                        let hr = self.env_state.env.heap_refinements(&env_val);
                        (None, hr)
                    }
                },
            };
            let env_val = self.env_read_opt(base)?;
            self.env_state
                .env
                .set_heap_refinements(&env_val, new_heap_refinements);
            res
        }
    }

    fn map_val_with_lookup(
        &mut self,
        lookup: &refinement_key::Lookup,
        create_val_for_heap: Option<impl FnOnce(&mut Self) -> Val<ALoc>>,
        f: impl FnOnce(&mut Self, Val<ALoc>) -> Val<ALoc>,
    ) {
        let _: Option<((), Option<Val<ALoc>>)> =
            self.map_val_with_lookup_result(lookup, create_val_for_heap, |resolver, v| {
                ((), f(resolver, v))
            });
    }

    /// None -> no val for expr
    /// Some (Ok v) -> val for exp
    /// Some (Error info) -> no val for expr, but we would get refinements
    /// if we don't aggressively invalidate heap refinements. info contains
    /// information on the invalidation
    fn get_val_of_expression_with_invalidated_refinement_snapshot(
        &self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Option<Result<Val<ALoc>, flow_common::refinement_invalidation::RefinementInvalidation>>
    {
        let key = refinement_key::RefinementKey::of_expression(expr)?;
        let base = &key.lookup.base;
        let projections = &key.lookup.projections;
        let env_val = self.env_read_opt(base)?;
        let entry = self.env_state.env.entry(&env_val);
        if projections.is_empty() {
            Some(Ok(entry.env_val))
        } else {
            match entry.heap_refinements.get(projections) {
                None => None,
                Some(Ok(v)) => {
                    if ssa_val::contains_bare_projection(v) {
                        None
                    } else {
                        Some(Ok(v.dupe()))
                    }
                }
                Some(Err(info)) => Some(Err(info.dupe())),
            }
        }
    }

    fn get_val_of_expression(
        &self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Option<Val<ALoc>> {
        match self.get_val_of_expression_with_invalidated_refinement_snapshot(expr) {
            None => None,
            Some(Err(_)) => None,
            Some(Ok(v)) => Some(v),
        }
    }

    fn havoc_heap_refinements(&self, env_val: &EnvVal) {
        self.env_state.env.remove_heap_refinements(env_val);
    }

    fn invalidate_heap_refinements(
        &self,
        env_val: &EnvVal,
        invalidation_info: flow_common::refinement_invalidation::RefinementInvalidation,
    ) {
        let map = self.env_state.env.heap_refinements(env_val);
        if map.is_empty() {
            return;
        }
        let new_map: HeapRefinementMap = map
            .iter()
            .map(|(k, _)| (k.dupe(), Err(invalidation_info.dupe())))
            .collect();
        self.env_state.env.set_heap_refinements(env_val, new_map);
    }

    fn invalidate_all_heap_refinements_for_property_assignment(&mut self, loc: ALoc) {
        use flow_common::refinement_invalidation::Reason;
        let invalidation_info =
            flow_common::refinement_invalidation::singleton(loc, Reason::PropertyAssignment);

        let vars = self.env_state.env.vars_with_heap_refinements();
        self.env_state.env.iter_bindings_of(&vars, |_, env_val| {
            self.invalidate_heap_refinements(env_val, invalidation_info.dupe());
        });
    }

    fn havoc_current_env(
        &mut self,
        invalidation_reason: flow_common::refinement_invalidation::Reason,
        loc: ALoc,
    ) {
        use flow_common::refinement_invalidation::Reason;

        let cache = &mut *self.cache.borrow_mut();
        let invalidate_all = matches!(invalidation_reason, Reason::Yield);
        let invalidation_info =
            flow_common::refinement_invalidation::singleton(loc.dupe(), invalidation_reason);

        let env = &self.env_state.env;
        let havoced_ids: BTreeSet<usize> =
            env.fold_current_function_scope_values(BTreeSet::new(), |mut acc, env_val| {
                if env_val.kind == BindingsKind::Internal
                    || !env_val.should_invalidate(invalidate_all)
                {
                    return acc;
                }

                let val = env.val(env_val);
                let havoc_ref = if ssa_val::is_undeclared_or_skipped(&val) {
                    val
                } else {
                    let uninitialized_writes = ssa_val::writes_of_uninitialized(
                        |id| self.refinement_may_be_undefined(RefinementId(id)),
                        &val,
                    );
                    let havoc = match (invalidate_all, &env_val.writes_by_closure_provider_val) {
                        (false, Some(writes_by_closure_provider_val)) => {
                            ssa_val::merge(cache, val, writes_by_closure_provider_val.dupe())
                        }
                        _ => env_val.havoc.dupe(),
                    };
                    uninitialized_writes.into_iter().fold(havoc, |acc, write| {
                        let write_val = ssa_val::of_write(cache, write);
                        ssa_val::merge(cache, acc, write_val)
                    })
                };
                self.havoc_heap_refinements(env_val);
                env.set_val(env_val, havoc_ref.dupe());
                acc.insert(ssa_val::base_id_of_val(&havoc_ref));
                acc
            });
        for env_val in env.current_function_scope_bindings_with_heap_refinements() {
            if env_val.kind != BindingsKind::Internal && !env_val.should_invalidate(invalidate_all)
            {
                self.invalidate_heap_refinements(&env_val, invalidation_info.dupe());
            }
        }

        if let Some(ref tg_info) = self.env_state.type_guard_name {
            if havoced_ids.contains(&tg_info.id) {
                let mut havoced = tg_info.havoced.borrow_mut();
                match &mut *havoced {
                    Some(set) => {
                        set.insert(loc.dupe());
                    }
                    None => {
                        let mut set = empty_refining_locs();
                        set.insert(loc.dupe());
                        *havoced = Some(set);
                    }
                }
            }
        }

        let latest_refinements: Vec<RefinementMaps> = self
            .env_state
            .latest_refinements
            .iter()
            .map(|rm| {
                let applied: AppliedRefinementMap = rm
                    .applied
                    .iter()
                    // Heap refinements stay: a property refined after the call starts
                    // from the value read before it (see `commit_refinement`).
                    .filter(|(ssa_id, _)| !havoced_ids.contains(ssa_id))
                    .map(|(k, v)| (*k, (v.0.dupe(), v.1)))
                    .collect();

                // One proposition per refinement, so that negating the scope negates
                // their conjunction instead of each of them.
                let total = applied.iter().fold(None, |total, (ssa_id, entry)| {
                    let refinement =
                        std::iter::once((*ssa_id, (entry.0.dupe(), entry.1))).collect();
                    conj_total(
                        total,
                        Some(RefinementProp::refinements(refinement, LookupMap::new())),
                    )
                });
                RefinementMaps {
                    applied,
                    changeset: Changeset::default(),
                    total,
                }
            })
            .collect();
        self.env_state.latest_refinements = latest_refinements;
    }

    fn should_havoc_val_to_initialized(&self, env_val: &EnvVal) -> bool {
        if env_val.kind == BindingsKind::Internal {
            return false;
        }
        if env_val.should_invalidate(true) {
            return true;
        }
        let val = self.env_state.env.val(env_val);
        !ssa_val::writes_of_uninitialized(
            |id| self.refinement_may_be_undefined(RefinementId(id)),
            &val,
        )
        .is_empty()
            || ssa_val::is_undeclared_or_skipped(&val)
    }

    fn under_uninitialized_env<T, F: FnOnce(&mut Self) -> T>(&mut self, f: F) -> T {
        self.env_state.env.push_new_function_scope();
        let result = f(self);
        self.env_state.env.pop_function_scope();
        result
    }

    fn refinement_may_be_undefined(&self, id: RefinementId) -> bool {
        fn refine_undefined(kind: &env_api::RefinementKind<ALoc>) -> bool {
            use env_api::RefinementKind;
            match kind {
                RefinementKind::UndefinedR | RefinementKind::MaybeR => true,
                RefinementKind::NotR(r) => !refine_undefined(r),
                RefinementKind::OrR(r1, r2) => refine_undefined(r1) || refine_undefined(r2),
                RefinementKind::AndR(r1, r2) => refine_undefined(r1) && refine_undefined(r2),
                _ => false,
            }
        }
        let Refinement {
            refining_locs: _,
            kind,
        } = self.refinement_of_id(id);
        refine_undefined(&kind)
    }

    fn providers_of_def_loc(
        &self,
        def_loc: ALoc,
        provider_info: &provider_api::Info<ALoc>,
    ) -> (Val<ALoc>, Vec<provider_api::Provider<ALoc>>) {
        let providers = provider_info
            .providers_of_def(&def_loc)
            .map(|def_info| def_info.providers.clone())
            .unwrap_or_default();

        let val = if providers.is_empty() {
            ssa_val::uninitialized(&mut *self.cache.borrow_mut(), def_loc)
        } else {
            ssa_val::providers(&mut *self.cache.borrow_mut(), providers.clone())
        };

        (val, providers)
    }

    /// The starting value of a variable the resolver adds to a scope itself.
    fn synthetic_env_val(
        &mut self,
        var: SyntheticVar,
        kind: BindingsKind,
        loc: &ALoc,
        kind_at_loc: BTreeMap<ALoc, BindingsKind>,
    ) -> EnvVal {
        use env_api::DefLocType;
        use env_api::EnvKey;
        use flow_common::reason::VirtualReason;

        let (val, havoc, def_loc) = match var {
            SyntheticVar::MaybeExhaustivelyChecked => {
                let val = ssa_val::uninitialized(&mut *self.cache.borrow_mut(), loc.dupe());
                (val.dupe(), val, None)
            }
            SyntheticVar::GeneratorNext => {
                let reason = VirtualReason::new(None, loc.dupe());
                self.env_state.write_entries.insert(
                    EnvKey::new(DefLocType::OrdinaryNameLoc, loc.dupe()),
                    EnvEntry::AssigningWrite(reason.dupe()),
                );
                let val = ssa_val::one(&mut *self.cache.borrow_mut(), reason);
                (val.dupe(), val, Some(loc.dupe()))
            }
            // Starts unassigned. A loop resets it to assigned, keeping unassigned only if that
            // reaches the loop.
            SyntheticVar::FieldInit { .. } => {
                let cache = &mut *self.cache.borrow_mut();
                let val = ssa_val::uninitialized(cache, loc.dupe());
                let assigned = ssa_val::one(cache, VirtualReason::new(None, loc.dupe()));
                (val, assigned, Some(loc.dupe()))
            }
        };
        EnvVal::new(EnvValInner {
            id: self.env_state.env.add_binding(&VarKey::Synthetic(var), val),
            havoc,
            writes_by_closure_provider_val: None,
            invalidated_by_call: self.should_invalidate(false, &def_loc),
            invalidated_by_all: self.should_invalidate(true, &def_loc),
            def_loc,
            kind,
            kind_at_loc,
        })
    }

    fn mk_env(
        &mut self,
        this_super_binding_env: ThisSuperBindingEnv,
        bindings: &BTreeMap<VarKey, (BindingsKind, Vec1<(ALoc, BindingsKind)>)>,
    ) -> BTreeMap<VarKey, EnvVal> {
        use env_api::DefLocType;
        use env_api::EnvKey;
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let mut result = BTreeMap::new();

        for (key, (kind, entries)) in bindings {
            let (loc, _) = entries.first();
            let kind_at_loc: BTreeMap<ALoc, BindingsKind> =
                entries.iter().map(|(l, k)| (l.dupe(), *k)).collect();
            let name = match key {
                VarKey::Name(name) => name,
                VarKey::Synthetic(var) => {
                    let env_val = self.synthetic_env_val(var.dupe(), *kind, loc, kind_at_loc);
                    result.insert(key.dupe(), env_val);
                    continue;
                }
            };
            let invalidated_by_call = self.should_invalidate(false, &Some(loc.dupe()));
            let invalidated_by_all = self.should_invalidate(true, &Some(loc.dupe()));

            let env_val = match kind {
                BindingsKind::Type { .. } | BindingsKind::Interface { .. } => {
                    let desc = VirtualReasonDesc::RType(name.dupe());
                    let reason = VirtualReason::new(desc, loc.dupe());
                    self.env_state.write_entries.insert(
                        EnvKey::new(DefLocType::OrdinaryNameLoc, loc.dupe()),
                        EnvEntry::AssigningWrite(reason.dupe()),
                    );
                    let val = ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val.dupe()),
                        havoc: val,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::ThisAnnot => {
                    let reason = VirtualReason::new(None, loc.dupe());
                    self.env_state.write_entries.insert(
                        EnvKey::new(DefLocType::OrdinaryNameLoc, loc.dupe()),
                        EnvEntry::AssigningWrite(reason.dupe()),
                    );
                    let val = ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val.dupe()),
                        havoc: val,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::DeclaredClass
                | BindingsKind::DeclaredVar
                | BindingsKind::DeclaredLet
                | BindingsKind::DeclaredConst
                | BindingsKind::DeclaredNamespace => {
                    let desc = VirtualReasonDesc::RIdentifier(name.dupe());
                    let reason = VirtualReason::new(desc, loc.dupe());
                    self.env_state.write_entries.insert(
                        EnvKey::new(DefLocType::OrdinaryNameLoc, loc.dupe()),
                        EnvEntry::AssigningWrite(reason.dupe()),
                    );
                    let val = ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val.dupe()),
                        havoc: val,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::FunctionTypeParameter => {
                    let desc = VirtualReasonDesc::RIdentifier(name.dupe());
                    let reason = VirtualReason::new(desc, loc.dupe());
                    self.env_state.write_entries.insert(
                        EnvKey::new(DefLocType::FunctionParamLoc, loc.dupe()),
                        EnvEntry::AssigningWrite(reason.dupe()),
                    );
                    let val =
                        ssa_val::function_type_param(&mut *self.cache.borrow_mut(), reason.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val.dupe()),
                        havoc: val,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::Class | BindingsKind::Enum | BindingsKind::Record => {
                    let (havoc, providers) =
                        self.providers_of_def_loc(loc.dupe(), &self.provider_info);
                    for provider in &providers {
                        let provider_loc = provider.reason.loc().dupe();
                        self.env_state.write_entries.insert(
                            EnvKey::new(DefLocType::OrdinaryNameLoc, provider_loc),
                            EnvEntry::AssigningWrite(provider.reason.dupe()),
                        );
                    }
                    let val =
                        ssa_val::undeclared(&mut *self.cache.borrow_mut(), name.dupe(), loc.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val),
                        havoc,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::DeclaredFunction => {
                    let (_, providers) = self.providers_of_def_loc(loc.dupe(), &self.provider_info);
                    for provider in &providers {
                        let provider_loc = provider.reason.loc().dupe();
                        self.env_state.write_entries.insert(
                            EnvKey::new(DefLocType::OrdinaryNameLoc, provider_loc),
                            EnvEntry::AssigningWrite(provider.reason.dupe()),
                        );
                    }
                    let declared_function =
                        ssa_val::declared_function(&mut *self.cache.borrow_mut(), loc.dupe());
                    EnvVal::new(EnvValInner {
                        id: self
                            .env_state
                            .env
                            .add_binding(key, declared_function.dupe()),
                        havoc: declared_function,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::Import { .. } => {
                    // A namespace import keeps its kind. `TsImport` says the
                    // binding covers both namespaces without saying it is one,
                    // and being one is what decides `X.Y`.
                    let kind = if self.is_ts
                        && matches!(kind, BindingsKind::Import { namespace: false })
                    {
                        BindingsKind::TsImport
                    } else {
                        *kind
                    };
                    let (havoc, _) = self.providers_of_def_loc(loc.dupe(), &self.provider_info);
                    let val =
                        ssa_val::undeclared(&mut *self.cache.borrow_mut(), name.dupe(), loc.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val),
                        havoc,
                        writes_by_closure_provider_val: None,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                BindingsKind::Internal => {
                    let val =
                        ssa_val::undeclared(&mut *self.cache.borrow_mut(), name.dupe(), loc.dupe());
                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, val.dupe()),
                        havoc: val,
                        writes_by_closure_provider_val: None,
                        def_loc: None,
                        invalidated_by_call: true,
                        invalidated_by_all: true,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
                _ => {
                    let (initial_val, havoc, writes_by_closure_provider_val) = if name.as_str()
                        == "this"
                    {
                        let reason = VirtualReason::new(None, loc.dupe());
                        let v = match this_super_binding_env {
                            ThisSuperBindingEnv::FunctionEnv => {
                                ssa_val::function_this(&mut *self.cache.borrow_mut(), reason.dupe())
                            }
                            ThisSuperBindingEnv::ClassStaticEnv => ssa_val::class_static_this(
                                &mut *self.cache.borrow_mut(),
                                reason.dupe(),
                            ),
                            ThisSuperBindingEnv::ClassInstanceEnv => ssa_val::class_instance_this(
                                &mut *self.cache.borrow_mut(),
                                reason.dupe(),
                            ),
                            ThisSuperBindingEnv::IllegalThisEnv => {
                                ssa_val::illegal_this(&mut *self.cache.borrow_mut(), reason.dupe())
                            }
                        };
                        (v.dupe(), v, None)
                    } else if name.as_str() == "super" {
                        let reason = VirtualReason::new(None, loc.dupe());
                        let v = match this_super_binding_env {
                            ThisSuperBindingEnv::FunctionEnv => {
                                panic!(
                                    "Env_invariant: Cannot bind super in function env at {:?}",
                                    loc
                                )
                            }
                            ThisSuperBindingEnv::ClassStaticEnv => ssa_val::class_static_super(
                                &mut *self.cache.borrow_mut(),
                                reason.dupe(),
                            ),
                            ThisSuperBindingEnv::ClassInstanceEnv => ssa_val::class_instance_super(
                                &mut *self.cache.borrow_mut(),
                                reason.dupe(),
                            ),
                            ThisSuperBindingEnv::IllegalThisEnv => {
                                ssa_val::illegal_this(&mut *self.cache.borrow_mut(), reason.dupe())
                            }
                        };
                        (v.dupe(), v, None)
                    } else {
                        let initial_val = match kind {
                            // let/const/enum all introduce errors if you try to access or assign them
                            // before syntactically encountering the declaration. All other bindings
                            // do not, so we don't set them to be undeclared
                            BindingsKind::Let
                            | BindingsKind::Const
                            | BindingsKind::Enum
                            | BindingsKind::Parameter
                            | BindingsKind::ComponentParameter
                            | BindingsKind::Function
                            | BindingsKind::Component => ssa_val::undeclared(
                                &mut *self.cache.borrow_mut(),
                                name.dupe(),
                                loc.dupe(),
                            ),
                            _ => ssa_val::uninitialized(&mut *self.cache.borrow_mut(), loc.dupe()),
                        };
                        let (havoc, providers) =
                            self.providers_of_def_loc(loc.dupe(), &self.provider_info);

                        let writes_by_closure = invalidation_api::written_by_closure(
                            self.prepass_info,
                            self.prepass_values,
                            loc,
                        );
                        let provider_locs: ALocSet =
                            providers.iter().map(|p| p.reason.loc().dupe()).collect();
                        let all_writes_are_providers = writes_by_closure
                            .iter()
                            .all(|wl| provider_locs.contains(wl));

                        let writes_by_closure_provider_val = if all_writes_are_providers {
                            let writes_by_closure_providers: Vec<_> = providers
                                .iter()
                                .filter(|p| writes_by_closure.contains(p.reason.loc()))
                                .duped()
                                .collect();
                            if !writes_by_closure_providers.is_empty() {
                                Some(ssa_val::providers(
                                    &mut *self.cache.borrow_mut(),
                                    writes_by_closure_providers,
                                ))
                            } else {
                                None
                            }
                        } else {
                            None
                        };

                        (initial_val, havoc, writes_by_closure_provider_val)
                    };

                    EnvVal::new(EnvValInner {
                        id: self.env_state.env.add_binding(key, initial_val),
                        havoc,
                        writes_by_closure_provider_val,
                        def_loc: Some(loc.dupe()),
                        invalidated_by_call,
                        invalidated_by_all,
                        kind: *kind,
                        kind_at_loc: kind_at_loc.clone(),
                    })
                }
            };

            result.insert(key.dupe(), env_val);
        }

        result.retain(
            |key, _| !matches!(key, VarKey::Name(name) if self.is_excluded_ordinary_name(name)),
        );
        result
    }

    /// Build the type-namespace env. Type bindings (Type/Interface) and the
    /// "type side" of NValueAndType bindings (Class/Enum/DeclaredClass/
    /// DeclaredNamespace) all produce a uniform "type-like" env_val. The
    /// value and havoc are not used for SSA flow on the type side
    /// (types don't change), but they are populated for consistency.
    ///
    /// Critically, EVERY declaration loc in the type namespace gets an
    /// AssigningWrite, including secondary locs of declaration-merged
    /// interfaces (e.g. `class A {}; interface A {}` — both A_loc and
    /// iface_loc need AssigningWrites for name_def to register both).
    fn mk_type_env(
        &mut self,
        bindings: &BTreeMap<VarKey, (BindingsKind, Vec1<(ALoc, BindingsKind)>)>,
        full: &BTreeMap<VarKey, (BindingsKind, Vec1<(ALoc, BindingsKind)>)>,
    ) -> BTreeMap<VarKey, EnvVal> {
        use env_api::DefLocType;
        use env_api::EnvKey;
        use flow_analysis::bindings::Namespace;
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let mut result = BTreeMap::new();
        for (key, (kind, entries)) in bindings {
            // Synthetic variables are values only.
            let VarKey::Name(name) = key else {
                continue;
            };
            let (loc, _) = entries.first();
            let default_type_entries: Vec<(ALoc, BindingsKind)> =
                entries.iter().map(|(l, k)| (l.dupe(), *k)).collect();
            let kind_has_type_namespace =
                |kind: BindingsKind| kind.namespaces().contains(&Namespace::Type);
            let type_canonical_priority = |kind: BindingsKind| match kind {
                BindingsKind::Class | BindingsKind::DeclaredClass | BindingsKind::Enum => 0,
                BindingsKind::DeclaredNamespace => 1,
                BindingsKind::Type { .. }
                | BindingsKind::TypeParam
                | BindingsKind::Interface { .. } => 2,
                _ => 3,
            };
            let type_entries = match full.get(key) {
                None => default_type_entries.clone(),
                Some((_, full_entries)) => full_entries
                    .iter()
                    .filter(|(_, kind)| kind_has_type_namespace(*kind))
                    .map(|(l, k)| (l.dupe(), *k))
                    .collect(),
            };
            let type_entries = if type_entries.is_empty() {
                default_type_entries
            } else {
                type_entries
            };
            let (canonical_loc, canonical_kind) = match type_entries.split_first() {
                Some((first_entry, rest_entries)) => {
                    let (canonical_loc, canonical_kind) =
                        rest_entries
                            .iter()
                            .fold(first_entry.clone(), |best, entry| {
                                if type_canonical_priority(entry.1)
                                    < type_canonical_priority(best.1)
                                {
                                    entry.clone()
                                } else {
                                    best
                                }
                            });
                    (canonical_loc, canonical_kind)
                }
                None => (loc.dupe(), *kind),
            };
            // When the only type-side declaration is a type-only `declare
            // namespace` that gets merged into a sibling function or variable
            // declaration (TS-style `declare function F(...); declare namespace F { type T = ... }`
            // or `declare var X: X.T; declare namespace X { interface T {} }`,
            // in either order), no separate def is emitted at the namespace id.
            // Resolution instead happens at the sibling id via
            // `wrap_with_namespace_types`. Redirect the type-side canonical loc
            // to the sibling id so reads of `F`/`X` in type position find the
            // resolved merged type. A variable only participates when its
            // declaration itself provides a write entry (declared variables,
            // annotated variables, or initialized variables); an unannotated,
            // uninitialized `var`/`let` has no write entry at its declaration
            // loc. A value-bodied `declare namespace` binds as
            // `DeclaredNamespace` (see hoister.rs), which populates only the
            // value namespace, and never enters this type-side map.
            let var_has_own_write = |var_loc: &ALoc, var_kind: BindingsKind| -> bool {
                match var_kind {
                    BindingsKind::DeclaredVar
                    | BindingsKind::DeclaredLet
                    | BindingsKind::DeclaredConst => true,
                    BindingsKind::Var | BindingsKind::Let | BindingsKind::Const => self
                        .provider_info
                        .providers_of_def(var_loc)
                        .is_some_and(|info| {
                            info.providers.iter().any(|p| p.reason.loc() == var_loc)
                        }),
                    _ => false,
                }
            };
            let winning_value_entry = full.get(key).and_then(|(_, full_entries)| {
                full_entries
                    .iter()
                    .find(|(_, k)| k.namespaces().contains(&Namespace::Value))
            });
            let winning_mergeable_entry = winning_value_entry.filter(|(entry_loc, k)| {
                matches!(
                    k,
                    BindingsKind::Function
                        | BindingsKind::DeclaredFunction
                        | BindingsKind::Class
                        | BindingsKind::DeclaredClass
                ) || var_has_own_write(entry_loc, *k)
            });
            let has_non_ns_type_decl = type_entries.iter().any(|(_, k)| {
                matches!(
                    k,
                    BindingsKind::Interface { .. }
                        | BindingsKind::Type {
                            type_only_namespace: false,
                            ..
                        }
                )
            });
            let (canonical_loc, canonical_kind) = match (canonical_kind, winning_mergeable_entry) {
                (
                    BindingsKind::Type {
                        imported: false,
                        type_only_namespace: true,
                    },
                    Some((sibling_loc, sibling_kind)),
                ) if !has_non_ns_type_decl => (sibling_loc.dupe(), *sibling_kind),
                _ => (canonical_loc, canonical_kind),
            };
            let type_kind_at_loc: BTreeMap<ALoc, BindingsKind> =
                type_entries.iter().map(|(l, k)| (l.dupe(), *k)).collect();
            let desc = VirtualReasonDesc::RType(name.dupe());
            let reason = VirtualReason::new(desc, canonical_loc.dupe());
            // Add an AssigningWrite at every type-side decl loc so name_def's
            // resolution finds a tvar to populate. Skip the id loc of a
            // `type_only_namespace` that is being merged into a sibling
            // function/class/variable — the namespace itself has no separate
            // def in name_def (the type members are folded into the sibling via
            // `wrap_with_namespace_types`), so a write at that id would create
            // an unresolvable lazy tvar.
            let merges_into_sibling_declaration = winning_mergeable_entry.is_some();
            for (decl_loc, decl_kind) in type_kind_at_loc.iter() {
                let is_merged_type_only_namespace = matches!(
                    decl_kind,
                    BindingsKind::Type {
                        imported: false,
                        type_only_namespace: true,
                    }
                ) && decl_loc != &canonical_loc;
                if is_merged_type_only_namespace && merges_into_sibling_declaration {
                    continue;
                }
                let decl_desc = VirtualReasonDesc::RType(name.dupe());
                let decl_reason = VirtualReason::new(decl_desc, decl_loc.dupe());
                self.env_state.write_entries.insert(
                    EnvKey::new(DefLocType::OrdinaryNameLoc, decl_loc.dupe()),
                    EnvEntry::AssigningWrite(decl_reason),
                );
            }
            let havoc = ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
            let val = if canonical_kind == BindingsKind::TypeParam {
                ssa_val::uninitialized(&mut *self.cache.borrow_mut(), canonical_loc.dupe())
            } else {
                havoc.dupe()
            };
            let def_loc = Some(canonical_loc);
            let env_val = EnvVal::new(EnvValInner {
                id: self.env_state.env.add_binding(key, val),
                havoc,
                writes_by_closure_provider_val: None,
                invalidated_by_call: self.should_invalidate(false, &def_loc),
                invalidated_by_all: self.should_invalidate(true, &def_loc),
                def_loc,
                kind: canonical_kind,
                kind_at_loc: type_kind_at_loc,
            });
            result.insert(key.dupe(), env_val);
        }
        result.retain(|key, env_val| {
            env_val.kind == BindingsKind::TypeParam
                || !matches!(key, VarKey::Name(name) if self.is_excluded_type_name(name))
        });
        result
    }

    fn push_env(
        &mut self,
        this_super_binding_env: ThisSuperBindingEnv,
        bindings: &flow_analysis::bindings::Bindings<ALoc>,
    ) -> full_env::FunctionScopeLocalEnvSnapshot {
        let (value_bindings, type_bindings) = bindings.split_by_namespace();
        let full_map = bindings.to_map();
        let value_env = self.mk_env(this_super_binding_env, &value_bindings.to_map());
        let type_env = self.mk_type_env(&type_bindings.to_map(), &full_map);
        self.env_state.env.push_new_bindings(value_env, type_env)
    }

    fn pop_env(&mut self, snapshot: full_env::FunctionScopeLocalEnvSnapshot) {
        self.env_state.env.pop_bindings(snapshot);
    }

    fn with_scoped_bindings<T, F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>>(
        &mut self,
        this_super_binding_env: ThisSuperBindingEnv,
        bindings: &flow_analysis::bindings::Bindings<ALoc>,
        visit: F,
    ) -> Result<T, AbruptCompletion> {
        let snapshot = self.push_env(this_super_binding_env, bindings);
        match visit(self) {
            Ok(v) => {
                self.pop_env(snapshot);
                Ok(v)
            }
            Err(e) => {
                self.pop_env(snapshot);
                Err(e)
            }
        }
    }

    fn with_arguments_binding<T, F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>>(
        &mut self,
        def_loc: Option<ALoc>,
        kind: BindingsKind,
        val: Val<ALoc>,
        visit: F,
    ) -> Result<T, AbruptCompletion> {
        let name = FlowSmolStr::new_inline("arguments");
        let key = VarKey::Name(name);
        let env_val = EnvVal::new(EnvValInner {
            id: self.env_state.env.add_binding(&key, val.dupe()),
            havoc: val,
            writes_by_closure_provider_val: None,
            def_loc,
            invalidated_by_call: true,
            invalidated_by_all: true,
            kind,
            kind_at_loc: BTreeMap::new(),
        });
        let mut value_env = BTreeMap::new();
        value_env.insert(key, env_val);
        let snapshot = self
            .env_state
            .env
            .push_new_bindings(value_env, BTreeMap::new());
        let result = visit(self);
        self.pop_env(snapshot);
        result
    }

    fn with_function_arguments<T, F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>>(
        &mut self,
        loc: ALoc,
        visit: F,
    ) -> Result<T, AbruptCompletion> {
        let val = ssa_val::function_arguments(&mut *self.cache.borrow_mut(), loc.dupe());
        self.with_arguments_binding(Some(loc), BindingsKind::Const, val, visit)
    }

    fn with_illegal_arguments_if_function_arguments<
        T,
        F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>,
    >(
        &mut self,
        loc: ALoc,
        visit: F,
    ) -> Result<T, AbruptCompletion> {
        let has_function_arguments = self
            .env_read_opt(&FlowSmolStr::new_inline("arguments"))
            .is_some_and(|env_val| ssa_val::is_function_arguments(&env_val.havoc));
        if has_function_arguments {
            let val = ssa_val::illegal_arguments(&mut *self.cache.borrow_mut(), loc.dupe());
            self.with_arguments_binding(Some(loc), BindingsKind::Const, val, visit)
        } else {
            visit(self)
        }
    }

    fn with_no_implicit_arguments<T, F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>>(
        &mut self,
        visit: F,
    ) -> Result<T, AbruptCompletion> {
        let has_implicit_arguments = self
            .env_read_opt(&FlowSmolStr::new_inline("arguments"))
            .is_some_and(|env_val| ssa_val::is_implicit_arguments(&env_val.havoc));
        if has_implicit_arguments {
            let val = ssa_val::global(
                &mut *self.cache.borrow_mut(),
                FlowSmolStr::new_inline("arguments"),
            );
            self.with_arguments_binding(None, BindingsKind::Var, val, visit)
        } else {
            visit(self)
        }
    }

    fn run<
        T,
        F: FnOnce(&mut Self) -> Result<T, AbruptCompletion>,
        G: FnOnce(&mut Self) -> Result<(), AbruptCompletion>,
    >(
        &mut self,
        f: F,
        finally: G,
    ) -> Result<T, AbruptCompletion> {
        match f(self) {
            Ok(result) => {
                finally(self)?;
                Ok(result)
            }
            Err(e) => {
                finally(self)?;
                Err(e)
            }
        }
    }

    fn run_to_completion<F: FnOnce(&mut Self) -> Result<(), AbruptCompletion>>(
        &mut self,
        f: F,
    ) -> Option<AbruptCompletion> {
        f(self).err()
    }

    fn from_completion(completion: Option<AbruptCompletion>) -> Result<(), AbruptCompletion> {
        match completion {
            None => Ok(()),
            Some(abrupt_completion) => Err(abrupt_completion),
        }
    }

    fn raise_abrupt_completion<T>(
        &mut self,
        abrupt_completion: AbruptCompletion,
    ) -> Result<T, AbruptCompletion> {
        let env = self.env_snapshot();
        self.reset_to_unreachable_env();
        self.env_state
            .abrupt_completion_envs
            .push((abrupt_completion.dupe(), env));
        Err(abrupt_completion)
    }

    fn expecting_abrupt_completions<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::take(&mut self.env_state.abrupt_completion_envs);
        let saved_latest_refinements = self.env_state.latest_refinements.clone();
        let result = f(self);
        let mut new_envs = std::mem::take(&mut self.env_state.abrupt_completion_envs);
        new_envs.extend(saved);
        self.env_state.abrupt_completion_envs = new_envs;
        self.env_state.latest_refinements = saved_latest_refinements;
        result
    }

    fn merge_completion_state_values(
        first: Option<&AbruptCompletion>,
        second: Option<&AbruptCompletion>,
    ) -> Option<AbruptCompletion> {
        match (first, second) {
            (Some(c1), Some(c2)) if c1 == c2 => Some(c1.dupe()),
            (Some(AbruptCompletion::Throw), Some(AbruptCompletion::Return))
            | (Some(AbruptCompletion::Return), Some(AbruptCompletion::Throw)) => {
                Some(AbruptCompletion::Return)
            }
            (Some(AbruptCompletion::Break(opt1)), Some(AbruptCompletion::Continue(opt2)))
            | (Some(AbruptCompletion::Continue(opt1)), Some(AbruptCompletion::Break(opt2)))
                if opt1 == opt2 =>
            {
                Some(AbruptCompletion::Continue(opt1.dupe()))
            }
            _ => None,
        }
    }

    /// Given multiple completion states, (re)raise if all are the same abrupt completion
    /// This function is called at merge points.
    fn merge_completion_states(
        &mut self,
        hd: Option<&AbruptCompletion>,
        tl: &[Option<AbruptCompletion>],
    ) -> Result<(), AbruptCompletion> {
        match hd {
            None => {}
            Some(abrupt_completion) => {
                let mut acc = Some(abrupt_completion.dupe());
                for item in tl {
                    acc = Self::merge_completion_state_values(acc.as_ref(), item.as_ref())
                }
                Self::from_completion(acc)?;
            }
        }
        Ok(())
    }

    /// Given a filter for particular abrupt completions to expect, find the saved
    /// environments corresponding to them, and merge those environments with the
    /// current environment. This function is called when exiting ASTs that
    /// introduce (and therefore expect) particular abrupt completions.
    fn commit_abrupt_completion_matching(
        &mut self,
        filter: impl Fn(&AbruptCompletion) -> bool,
        completion_state: Option<&AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        let (matching, non_matching): (Vec<_>, Vec<_>) = self
            .env_state
            .abrupt_completion_envs
            .iter()
            .duped()
            .partition(|(completion, _)| filter(completion));

        if !matching.is_empty() {
            for (_, env) in &matching {
                self.merge_remote_env(env);
            }
            self.env_state.abrupt_completion_envs = non_matching.into_iter().collect();
        } else if let Some(abrupt_completion) = completion_state {
            if !filter(abrupt_completion) {
                return Err(abrupt_completion.dupe());
            }
        }
        Ok(())
    }

    fn extends_in_infer_type<F, T>(&mut self, visit_type: F) -> T
    where
        F: FnOnce(&mut Self) -> T,
    {
        let saved_in_conditional_type_extends = self.env_state.in_conditional_type_extends;
        self.env_state.in_conditional_type_extends = true;
        let result = visit_type(self);
        self.env_state.in_conditional_type_extends = saved_in_conditional_type_extends;
        result
    }

    fn binding_infer_type_identifier(&mut self, loc: ALoc, name: &FlowSmolStr) {
        use env_api::DefLocType;
        use env_api::EnvKey;
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let desc = VirtualReasonDesc::RType(name.dupe());
        let reason = VirtualReason::new(desc, loc.dupe());
        self.env_state.write_entries.insert(
            EnvKey::new(DefLocType::OrdinaryNameLoc, loc),
            EnvEntry::AssigningWrite(reason),
        );
    }

    // We want to translate object pattern destructing {a:{b:{c}}} = o into o.a.b.c,
    // so the use of refinement can be recorded as a write.
    // We use acc to keep track of the current parent expr
    fn binding_pattern_track_object_destructuring(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        acc: flow_parser::ast::expression::Expression<ALoc, ALoc>,
        expr: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_parser::ast::pattern::Pattern;
        use flow_parser::ast::pattern::object::Property;

        let ploc = expr.loc().dupe();

        match expr {
            Pattern::Object { loc: _, inner } => {
                let ast::pattern::Object {
                    properties,
                    annot,
                    optional: _,
                    comments: _,
                } = inner.as_ref();
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::PatternLoc, ploc.dupe()),
                    env_api::EnvEntry::AssigningWrite(VirtualReason::new(None, ploc.dupe())),
                );

                for prop in properties.iter() {
                    match prop {
                        Property::RestElement(rest) => {
                            self.pattern_object_rest_property(kind, rest)?;
                        }
                        Property::NormalProperty(prop_inner) => {
                            let ast::pattern::object::NormalProperty {
                                loc: _,
                                key,
                                pattern,
                                default,
                                shorthand: _,
                            } = prop_inner;

                            fn handle_prop_with_name<Cx: Context, Fl: Flow<Cx = Cx>>(
                                this: &mut NameResolver<'_, Cx, Fl>,
                                default: &Option<
                                    flow_parser::ast::expression::Expression<ALoc, ALoc>,
                                >,
                                pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
                                acc: flow_parser::ast::expression::Expression<ALoc, ALoc>,
                                kind: Option<flow_parser::ast::VariableKind>,
                                loc: ALoc,
                                name: FlowSmolStr,
                            ) -> Result<(), AbruptCompletion> {
                                this.default_opt(default.as_ref())?;
                                let acc = flow_parser::ast::expression::Expression::new(flow_parser::ast::expression::ExpressionInner::Member {
                                    loc: loc.dupe(),
                                    inner: Arc::new(flow_parser::ast::expression::Member {
                                        object: acc ,
                                        property: flow_parser::ast::expression::member::Property::PropertyIdentifier(
                                            flow_parser::ast::Identifier::new(IdentifierInner {
                                                loc: loc.dupe(),
                                                name: name.dupe(),
                                                comments: None,
                                            }),
                                        ),
                                        comments: None,
                                    }),
                                });

                                match pattern {
                                    Pattern::Identifier {
                                        loc: _,
                                        inner: id_inner,
                                    } => {
                                        let ast::pattern::Identifier {
                                            name,
                                            annot,
                                            optional: _,
                                        } = id_inner.as_ref();
                                        let id_loc = name.loc.dupe();
                                        let id_name = &name.name;
                                        this.recursively_record_member_read(&acc);
                                        match this.get_val_of_expression(&acc) {
                                            None => {
                                                this.pattern(kind, pattern)?;
                                            }
                                            Some(refined_v) => {
                                                this.type_annotation_hint(annot)?;
                                                let write_kind = variable_declaration_binding_kind_to_pattern_write_kind(kind);
                                                let refined_v = refined_v.dupe();
                                                this.bind_pattern_identifier_customized(
                                                    write_kind,
                                                    id_loc,
                                                    id_name,
                                                    |cache, reason| {
                                                        let base = ssa_val::one(cache, reason);
                                                        ssa_val::replace_refinement_base_write(
                                                            cache,
                                                            base,
                                                            refined_v.dupe(),
                                                        )
                                                    },
                                                );
                                            }
                                        }
                                    }
                                    Pattern::Object { loc: _, inner: _ }
                                    | Pattern::Array { loc: _, inner: _ }
                                    | Pattern::Expression { loc: _, inner: _ } => {
                                        this.binding_pattern_track_object_destructuring(
                                            kind, acc, pattern,
                                        )?;
                                    }
                                }
                                Ok(())
                            }

                            use flow_parser::ast::pattern::object::Key;
                            match key {
                                Key::Identifier(id) => {
                                    handle_prop_with_name(
                                        self,
                                        default,
                                        pattern,
                                        acc.clone(),
                                        kind,
                                        id.loc.dupe(),
                                        id.name.dupe(),
                                    )?;
                                }
                                Key::StringLiteral((loc, lit)) => {
                                    handle_prop_with_name(
                                        self,
                                        default,
                                        pattern,
                                        acc.clone(),
                                        kind,
                                        loc.dupe(),
                                        lit.value.dupe(),
                                    )?;
                                }
                                Key::NumberLiteral((loc, lit)) => {
                                    if let Some(name) = numeric_property_name(lit.value) {
                                        handle_prop_with_name(
                                            self,
                                            default,
                                            pattern,
                                            acc.clone(),
                                            kind,
                                            loc.dupe(),
                                            name,
                                        )?;
                                    } else {
                                        self.pattern_object_property(kind, prop_inner)?;
                                    }
                                }
                                Key::BigIntLiteral(_) | Key::Computed(_) => {
                                    self.pattern_object_property(kind, prop_inner)?;
                                }
                            }
                        }
                    }
                }

                self.with_current_pattern_bindings(expr, |this| this.type_annotation_hint(annot))?;
            }
            Pattern::Identifier { loc: _, inner } => {
                let ast::pattern::Identifier {
                    name,
                    annot,
                    optional: _,
                } = inner.as_ref();
                self.pattern_identifier_with_annot_check(kind, ploc, name, annot)?;
            }
            Pattern::Array { loc: _, inner: _ } | Pattern::Expression { loc: _, inner: _ } => {
                self.pattern(kind, expr)?;
            }
        }
        Ok(())
    }

    fn record_pattern_loc_writes(&mut self, expr: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>) {
        use flow_common::reason::VirtualReason;
        use flow_parser::ast::pattern::Pattern;

        let ploc = expr.loc().dupe();

        let reason = VirtualReason::new(None, ploc.dupe());
        self.env_state.write_entries.insert(
            env_api::EnvKey::new(env_api::DefLocType::PatternLoc, ploc),
            env_api::EnvEntry::AssigningWrite(reason),
        );

        match expr {
            Pattern::Array { inner, .. } => {
                for element in inner.elements.iter() {
                    use flow_parser::ast::pattern::array::Element;
                    match element {
                        Element::Hole(_) => {}
                        Element::NormalElement(e) => {
                            self.record_pattern_loc_writes(&e.argument);
                        }
                        Element::RestElement(r) => {
                            self.record_pattern_loc_writes(&r.argument);
                        }
                    }
                }
            }
            Pattern::Object { inner, .. } => {
                for prop in inner.properties.iter() {
                    use flow_parser::ast::pattern::object::Property;
                    match prop {
                        Property::NormalProperty(p) => {
                            self.record_pattern_loc_writes(&p.pattern);
                        }
                        Property::RestElement(r) => {
                            self.record_pattern_loc_writes(&r.argument);
                        }
                    }
                }
            }
            Pattern::Identifier { .. } => {}
            Pattern::Expression { .. } => {}
        }
    }

    fn pattern_identifier_with_annot_check(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        ploc: ALoc,
        name: &flow_parser::ast::Identifier<ALoc, ALoc>,
        annot: &flow_parser::ast::types::AnnotationOrHint<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;

        let reason = VirtualReason::new(None, ploc.dupe());
        self.env_state.write_entries.insert(
            env_api::EnvKey::new(env_api::DefLocType::PatternLoc, ploc),
            env_api::EnvEntry::AssigningWrite(reason),
        );

        self.pattern_identifier(kind, name)?;
        self.with_current_id_binding(name, |this| this.type_annotation_hint(annot))
    }

    fn bind_pattern_identifier_customized<F>(
        &mut self,
        kind: PatternWriteKind,
        loc: ALoc,
        x: &FlowSmolStr,
        get_assigned_val: F,
    ) where
        F: FnOnce(&mut ValCache<ALoc>, flow_common::reason::VirtualReason<ALoc>) -> Val<ALoc>,
    {
        use flow_common::reason::Name;
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let reason = VirtualReason::new(VirtualReasonDesc::RIdentifier(x.dupe()), loc.dupe());

        let env_val = self.env_read(x);
        let stored_binding_kind = env_val.kind;
        let def_loc = env_val.def_loc.dupe();

        match kind {
            // Assignments to undeclared bindings that aren't part of declarations do not
            // initialize those bindings.
            PatternWriteKind::AssignmentWrite
                if ssa_val::is_undeclared_or_skipped(&self.env_state.env.val(&env_val)) =>
            {
                match def_loc {
                    None => {
                        panic!(
                            "Cannot have an undeclared or skipped binding without a def loc at {:?}",
                            loc
                        );
                    }
                    Some(def_loc) => {
                        Fl::add_output(
                            self.cx,
                            ErrorMessage::EBindingError(Box::new((
                                BindingError::EReferencedBeforeDeclaration,
                                loc.dupe(),
                                Name::new(x.dupe()),
                                def_loc,
                            ))),
                        );
                    }
                }
            }
            _ => {
                let err = error_for_assignment_kind(
                    x,
                    loc.dupe(),
                    def_loc.dupe(),
                    stored_binding_kind,
                    kind,
                    &self.env_state.env.val(&env_val),
                    self.enable_const_params,
                );
                match err {
                    Some(err) => {
                        self.error_assignment(
                            loc.dupe(),
                            x,
                            reason,
                            stored_binding_kind,
                            kind,
                            err,
                            &env_val,
                        );
                    }
                    None => {
                        self.havoc_heap_refinements(&env_val);
                        let current_val = self.env_state.env.val(&env_val);
                        if !ssa_val::is_declared_function(&current_val)
                            && !self.is_excluded_ordinary_name(x)
                        {
                            let assigned_val =
                                get_assigned_val(&mut self.cache.borrow_mut(), reason.dupe());
                            self.env_state.env.set_val(&env_val, assigned_val);
                        }
                        let write_entry = if ssa_val::is_global(&current_val) {
                            env_api::EnvEntry::GlobalWrite(reason)
                        } else {
                            env_api::EnvEntry::AssigningWrite(reason)
                        };
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
                            write_entry,
                        );
                    }
                }
            }
        }
    }

    fn error_assignment(
        &mut self,
        loc: ALoc,
        x: &FlowSmolStr,
        reason: flow_common::reason::VirtualReason<ALoc>,
        stored_binding_kind: BindingsKind,
        kind: PatternWriteKind,
        err: ErrorMessage<ALoc>,
        env_val: &EnvVal,
    ) {
        Fl::add_output(self.cx, err);
        let write_entry = match kind {
            PatternWriteKind::ClassBinding => {
                // Record duplicate classes as assigning writes so that in class_identifier_opt
                // we can install entries for "this" and "super".
                if ssa_val::is_global(&self.env_state.env.val(env_val)) {
                    env_api::EnvEntry::GlobalWrite(reason.dupe())
                } else {
                    env_api::EnvEntry::AssigningWrite(reason.dupe())
                }
            }
            _ => env_api::EnvEntry::NonAssigningWrite,
        };
        self.env_state.write_entries.insert(
            env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
            write_entry,
        );
        // Give unsupported var redeclaration a write to avoid spurious errors like use of
        // possibly undefined variable. Essentially, we are treating var redeclaration as a
        // assignment with an any-typed value.
        if matches!(stored_binding_kind, BindingsKind::Var)
            && matches!(kind, PatternWriteKind::VarBinding)
            && !self.is_excluded_ordinary_name(x)
        {
            let illegal_write = ssa_val::illegal_write(&mut *self.cache.borrow_mut(), reason);
            self.env_state.env.set_val(env_val, illegal_write);
        }
    }

    /// This method is called during every read of an identifier. We need to ensure that
    /// if the identifier is refined that we record the refiner as the write that reaches
    /// this read
    ///
    /// Note that we don't emit EBinding errors for referenced-before-declaration errors here.
    /// That is because we may read an UndeclaredTypeAndValue from a type position and the
    /// name_resolver doesn't keep track of whether we are in a type context or not.
    ///
    /// Instead of augmenting the name_resolver with those capabilities, we emit these errors
    /// in the new_env, which does know if it's querying a value or a type.
    fn any_identifier(&mut self, loc: ALoc, name: &FlowSmolStr) {
        let env_val = self.env_read(name);
        self.check_static_type_param_read(&loc, name, &env_val);
        self.record_read(loc, env_val, Some(name.dupe()));
    }

    fn record_declare_module_read(&mut self, loc: &ALoc) {
        if let Some(module) = &self.env_state.current_declare_module {
            self.env_state
                .declare_module_reads
                .insert(loc.dupe(), module.dupe());
        }
    }

    /// Records in the read table that `env_val` is read at `loc`.
    fn record_read(&mut self, loc: ALoc, env_val: EnvVal, name: Option<FlowSmolStr>) {
        self.env_state
            .declare_namespace_read_recorder
            .record_identifier_read(loc.dupe());
        self.record_declare_module_read(&loc);
        let v = if self.env_state.visiting_hoisted_type
            && !(self.env_state.in_param_default && env_val.kind == BindingsKind::TypeParam)
        {
            env_val.havoc.dupe()
        } else {
            self.env_state.env.val(&env_val)
        };
        if self.env_state.in_param_default
            && env_val.kind == BindingsKind::TypeParam
            && !ssa_val::writes_of_uninitialized(|_| true, &v).is_empty()
        {
            self.env_state
                .invalid_type_param_default_locs
                .insert(loc.dupe());
        }
        if self.env_state.skip_read_recording {
            return;
        }
        let entry = ReadEntry {
            def_loc: env_val.def_loc.dupe(),
            value: v,
            val_binding_kind: ssa_val::ValBindingKind::SourceLevelBinding(env_val.kind),
            name,
        };
        self.env_state.values.insert(ReadKey::ordinary(loc), entry);
    }

    fn check_static_type_param_read(&mut self, loc: &ALoc, name: &FlowSmolStr, env_val: &EnvVal) {
        if env_val.kind == BindingsKind::TypeParam
            && env_val
                .def_loc
                .as_ref()
                .is_some_and(|def_loc| self.env_state.static_hidden_type_params.contains(def_loc))
            && self
                .env_state
                .invalid_static_type_param_locs
                .insert(loc.dupe())
                .is_none()
        {
            Fl::add_output(
                self.cx,
                ErrorMessage::EClassTypeParamInStatic(Box::new((loc.dupe(), name.dupe()))),
            );
        }
    }

    /// Type-position read: prefer the type namespace's binding, falling back
    /// to the value namespace via `type_env_read_opt`. This is the analogue of
    /// `any_identifier` for type-position references (interface decls, type
    /// aliases, generic type ids, etc).
    fn any_type_identifier(&mut self, loc: ALoc, name: &FlowSmolStr) {
        self.env_state
            .declare_namespace_read_recorder
            .record_identifier_read(loc.dupe());
        self.record_declare_module_read(&loc);
        let env_val = match self.type_env_read_opt(name) {
            None => return,
            Some(v) => v,
        };
        let v = if self.env_state.visiting_hoisted_type
            && !(self.env_state.in_param_default && env_val.kind == BindingsKind::TypeParam)
        {
            env_val.havoc.dupe()
        } else {
            self.env_state.env.val(&env_val)
        };
        if self.env_state.in_param_default
            && env_val.kind == BindingsKind::TypeParam
            && !ssa_val::writes_of_uninitialized(|_| true, &v).is_empty()
        {
            self.env_state
                .invalid_type_param_default_locs
                .insert(loc.dupe());
        }
        self.check_static_type_param_read(&loc, name, &env_val);
        if self.env_state.skip_read_recording {
            return;
        }
        let entry = ReadEntry {
            def_loc: env_val.def_loc.dupe(),
            value: v,
            val_binding_kind: ssa_val::ValBindingKind::SourceLevelBinding(env_val.kind),
            name: Some(name.dupe()),
        };
        self.env_state.values.insert(ReadKey::ordinary(loc), entry);
    }

    fn with_current_pattern_bindings<F, R>(
        &mut self,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
        f: F,
    ) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let bindings = flow_env_builder::pattern_helper::bindings_of_pattern(pattern);
        let current_bindings: FlowOrdMap<ALoc, FlowSmolStr> = bindings
            .into_iter()
            .map(|(name, (loc, _))| (loc, name))
            .collect();
        let old_val = std::mem::replace(&mut self.env_state.current_bindings, current_bindings);
        let result = f(self);
        self.env_state.current_bindings = old_val;
        result
    }

    fn with_current_id_binding<F, R>(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
        f: F,
    ) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let loc = id.loc.dupe();
        let name = id.name.dupe();
        let mut current_bindings = FlowOrdMap::new();
        current_bindings.insert(loc, name);
        let old_val = std::mem::replace(&mut self.env_state.current_bindings, current_bindings);
        let result = f(self);
        self.env_state.current_bindings = old_val;
        result
    }

    fn with_in_param_default<F, R>(&mut self, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let old_in_param_default = self.env_state.in_param_default;
        self.env_state.in_param_default = true;
        let result = f(self);
        self.env_state.in_param_default = old_in_param_default;
        result
    }

    fn visit_default_with_pattern_bindings(
        &mut self,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
        default_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.with_current_pattern_bindings(pattern, |this| {
            this.with_in_param_default(|this| this.default_opt(Some(default_expr)))
        })
    }

    /// Reports `id` if `env_val`, the binding it reads, is one that is currently being declared.
    fn error_on_reference_to_currently_declared_id(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
        env_val: EnvVal,
    ) {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let loc = id.loc.dupe();
        let def_loc_opt = env_val.def_loc.dupe();
        if let Some(def_loc) = def_loc_opt {
            match self.env_state.current_bindings.get(&def_loc) {
                None => {}
                Some(binding_name) => {
                    let reason = VirtualReason::new(
                        VirtualReasonDesc::RIdentifier(binding_name.dupe()),
                        def_loc.dupe(),
                    );
                    self.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, def_loc.dupe()),
                        env_api::EnvEntry::NonAssigningWrite,
                    );
                    let illegal_write =
                        ssa_val::illegal_write(&mut *self.cache.borrow_mut(), reason);
                    self.env_state.env.set_val(&env_val, illegal_write);
                    Fl::add_output(
                        self.cx,
                        ErrorMessage::EReferenceInAnnotation(Box::new((
                            def_loc,
                            binding_name.dupe(),
                            loc,
                        ))),
                    );
                }
            }
        }
    }

    fn error_on_reference_to_currently_declared_id_in_default(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
        env_val: EnvVal,
    ) {
        let loc = id.loc.dupe();
        let def_loc_opt = env_val.def_loc.dupe();
        if let Some(def_loc) = def_loc_opt {
            match self.env_state.current_bindings.get(&def_loc) {
                None => {}
                Some(binding_name) => {
                    Fl::add_output(
                        self.cx,
                        ErrorMessage::EReferenceInDefault(Box::new((
                            def_loc,
                            binding_name.dupe(),
                            loc,
                        ))),
                    );
                }
            }
        }
    }

    fn invalidate_heap_refinements_using_name(
        &mut self,
        name: &str,
        invalidation_loc: ALoc,
        private_: bool,
    ) {
        use flow_common::refinement_invalidation::Reason;

        let invalidation_info = flow_common::refinement_invalidation::singleton(
            invalidation_loc,
            Reason::PropertyAssignment,
        );

        let vars = self.env_state.env.vars_with_heap_refinements();
        self.env_state.env.iter_bindings_of(&vars, |_, env_val| {
            let heap_refinements = self.env_state.env.heap_refinements(env_val);
            let new_heap: HeapRefinementMap = heap_refinements
                .iter()
                .map(|(projections, entry)| {
                    let new_entry = match entry {
                        Err(existing_invalidation_info) => {
                            Err(flow_common::refinement_invalidation::union(
                                existing_invalidation_info.dupe(),
                                invalidation_info.dupe(),
                            ))
                        }
                        Ok(v) => {
                            if !refinement_key::Lookup::proj_uses_propname(
                                projections,
                                name,
                                private_,
                            ) {
                                Ok(v.dupe())
                            } else {
                                Err(invalidation_info.dupe())
                            }
                        }
                    };
                    (projections.dupe(), new_entry)
                })
                .collect();
            self.env_state.env.set_heap_refinements(env_val, new_heap);
        });
    }

    // This function should be called _after_ a member expression is assigned a value.
    // It havocs other heap refinements depending on the name of the member and then adds
    // a write to the heap refinement entry for that member expression
    fn assign_expression(
        &mut self,
        assign_loc: ALoc,
        lhs: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        rhs: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_parser::ast::expression::ExpressionInner;

        match lhs.deref() {
            ExpressionInner::Member { loc, inner } => {
                let loc = loc.dupe();
                // Use super member to visit sub-expressions to avoid record a read of the member.
                ast_visitor::member_default(self, &loc, inner)?;
                self.expression(rhs)?;
                let reason = VirtualReason::new(None, loc.dupe());
                let assigned_val = ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
                self.assign_member(
                    false,
                    inner,
                    assign_loc,
                    loc.dupe(),
                    assigned_val,
                    reason.dupe(),
                );
                match &**rhs {
                    ExpressionInner::ArrowFunction { loc: fun_loc, .. } => {
                        let reason = VirtualReason::new(None, fun_loc.dupe());
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(
                                env_api::DefLocType::OrdinaryNameLoc,
                                fun_loc.dupe(),
                            ),
                            env_api::EnvEntry::AssigningWrite(reason),
                        );
                    }
                    _ => {}
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn assign_member(
        &mut self,
        delete: bool,
        lhs_member: &flow_parser::ast::expression::Member<ALoc, ALoc>,
        assign_loc: ALoc,
        lhs_loc: ALoc,
        assigned_val: Val<ALoc>,
        val_reason: flow_common::reason::VirtualReason<ALoc>,
    ) {
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::member::Property;

        self.post_assignment_heap_refinement_havoc(assign_loc.dupe(), lhs_member);

        let lookup = refinement_key::Lookup::of_member(lhs_member, false);

        let property_matches = match &lhs_member.property {
            Property::PropertyIdentifier(_) | Property::PropertyPrivateName(_) => true,
            Property::PropertyExpression(expr) => matches!(
                expr.deref(),
                ExpressionInner::StringLiteral { .. } | ExpressionInner::NumberLiteral { .. }
            ),
        };

        match (property_matches, lookup) {
            (true, Some(lookup)) if self.computed_keys_are_const_like(&lookup) => {
                let assigned_val_for_heap = assigned_val.dupe();
                self.map_val_with_lookup(
                    &lookup,
                    Some(move |_: &mut Self| assigned_val_for_heap),
                    |_, _| assigned_val.dupe(),
                );
                if !delete {
                    self.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, lhs_loc),
                        env_api::EnvEntry::AssigningWrite(val_reason),
                    );
                }
            }
            _ => {
                self.env_state.untracked_member_writes.insert(lhs_loc);
            }
        }
    }

    /// Whether every computed key in `lookup` is a variable whose reads all see the same write,
    /// so the key cannot change between a write to the member and a later read of it.
    fn computed_keys_are_const_like(&self, lookup: &Lookup) -> bool {
        lookup.projections.iter().all(|proj| match proj {
            Proj::Elem(key) => {
                key.projections.is_empty()
                    && self
                        .env_read_opt(&key.base)
                        .and_then(|val| val.def_loc.dupe())
                        .is_some_and(|loc| {
                            !invalidation_api::should_invalidate(
                                true,
                                &mut self.invalidation_caches.borrow_mut(),
                                self.prepass_info,
                                self.prepass_values,
                                loc,
                            )
                        })
            }
            Proj::Prop(_) | Proj::PrivateField(_) => true,
        })
    }

    // This method is called after assigning a member expression but _before_ the refinement for
    // that assignment is recorded.
    fn post_assignment_heap_refinement_havoc(
        &mut self,
        assign_loc: ALoc,
        lhs: &flow_parser::ast::expression::Member<ALoc, ALoc>,
    ) {
        use flow_parser::ast::expression::member::Property;

        match &lhs.property {
            Property::PropertyPrivateName(pn) => {
                // Yes, we want to havoc using the PROPERTY name here. This is because we
                // do not do any alias tracking, so we want to have the following behavior:
                // let x = {};
                // let y = x;
                // x.foo = 3;
                // y.foo = 4;
                // (x.foo: 3) // MUST error!
                self.invalidate_heap_refinements_using_name(&pn.name, assign_loc, true);
            }
            Property::PropertyIdentifier(id) => {
                // As in the previous case, we can't know if this object is aliased nor what property
                // is being written. We are forced to conservatively havoc ALL heap refinements in this
                // situation.
                self.invalidate_heap_refinements_using_name(&id.name, assign_loc, false);
            }
            Property::PropertyExpression(_) => {
                self.invalidate_all_heap_refinements_for_property_assignment(assign_loc);
            }
        }
    }

    fn is_refining_read(&self, read: &env_api::Read<ALoc>) -> bool {
        read.write_locs
            .iter()
            .any(|wl| matches!(wl, env_api::WriteLoc::Refinement { .. }))
    }

    fn conditional_branches(
        &mut self,
        expr: &flow_parser::ast::expression::Conditional<ALoc, ALoc>,
        on_branch: impl Fn(&mut Self, &Expression<ALoc, ALoc>) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        let ast::expression::Conditional {
            test,
            consequent,
            alternate,
            comments: _,
        } = expr;
        self.push_refinement_scope(empty_refinements());
        self.expression_refinement(test)?;
        let test_refinements = self.peek_new_refinements();
        let env0 = self.env_snapshot_without_latest_refinements();
        let consequent_completion_state = self.run_to_completion(|r| {
            on_branch(r, consequent)?;
            Ok(())
        });
        let consequent_env_no_refinements = self.env_snapshot_without_latest_refinements();
        let consequent_env_with_refinements = self.env_snapshot();
        self.pop_refinement_scope();
        self.reset_env(&env0);
        self.push_refinement_scope(test_refinements);
        self.negate_new_refinements();
        let alternate_completion_state = self.run_to_completion(|r| {
            on_branch(r, alternate)?;
            Ok(())
        });
        let alternate_env_no_refinements = self.env_snapshot_without_latest_refinements();
        let alternate_env_with_refinements = self.env_snapshot();
        self.pop_refinement_scope();
        self.reset_env(&env0);
        self.merge_conditional_branches_with_refinements(
            (
                &consequent_env_no_refinements,
                &consequent_env_with_refinements,
                consequent_completion_state.as_ref(),
            ),
            (
                &alternate_env_no_refinements,
                &alternate_env_with_refinements,
                alternate_completion_state.as_ref(),
            ),
        );
        self.merge_completion_states(
            consequent_completion_state.as_ref(),
            &[alternate_completion_state],
        )
    }

    fn record_type_guard_maps(
        &mut self,
        tg_info: &TypeGuardNameInfo,
        return_reason: flow_common::reason::VirtualReason<ALoc>,
        ret_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // Each branch of a returned conditional is a return under its own path condition.
        if !tg_info.inferred
            && let ExpressionInner::Conditional { inner, .. } = ret_expr.deref()
        {
            return self.conditional_branches(inner, |r, branch| {
                let reason = flow_common::reason::mk_reason(None, branch.loc().dupe());
                r.record_type_guard_maps(tg_info, reason, branch)
            });
        }
        let guard_param_loc = tg_info.loc.dupe();
        let name = &tg_info.name;
        let inferred = tg_info.inferred;

        self.push_refinement_scope(RefinementMaps::empty());
        self.expression_refinement(ret_expr)?;
        // Visiting the expression can add to this set.
        let havoced = tg_info.havoced.borrow();
        let positive_read = self.synthesize_read(name);
        if !inferred || self.is_refining_read(&positive_read) {
            self.negate_new_refinements();
            let negative_read = self.synthesize_read(name);

            let entry = self
                .env_state
                .type_guard_consistency_maps
                .entry(guard_param_loc.dupe())
                .or_insert_with(|| (None, Vec::new()));

            match (&mut entry.0, &*havoced) {
                (None, Some(h)) => entry.0 = Some(h.dupe()),
                (Some(existing), Some(h)) => {
                    existing.extend(h.iter().duped());
                }
                _ => {}
            }

            entry.1.push(env_api::TypeGuardConsistencyEntry(
                ret_expr.clone(),
                return_reason,
                positive_read,
                negative_read,
            ));
        }

        self.pop_refinement_scope();
        Ok(())
    }

    fn record_assertion_exit(&mut self, tg_info: &TypeGuardNameInfo, return_loc: Option<ALoc>) {
        let read = self.synthesize_read(&tg_info.name);
        let entry = self
            .env_state
            .assertion_consistency_maps
            .entry(tg_info.loc.dupe())
            .or_insert_with(AssertionConsistencyInfo::default);
        // The havoc set only grows during the walk, so the latest one covers
        // every exit recorded so far.
        entry.havoced = tg_info.havoced.borrow().dupe();
        entry
            .exits
            .push(env_api::AssertionExit { return_loc, read });
    }

    /// The variable of the field that `member` refers to, if `member` is `this.x`, `this['x']` or
    /// `this.#x` in a constructor's own code and the constructor must assign that field.
    fn field_init_of_member(&self, member: &Member<ALoc, ALoc>) -> Option<EnvVal> {
        if !self.env_state.in_constructor {
            return None;
        }
        let lookup = Lookup::of_member(member, false)?;
        if lookup.base != "this" || lookup.projections.len() != 1 {
            return None;
        }
        let (name, private_) = match lookup.projections.front()? {
            Proj::Prop(name) => (name, false),
            Proj::PrivateField(name) => (name, true),
            Proj::Elem(_) => return None,
        };
        self.env_state
            .env
            .env_val_by_key(&VarKey::Synthetic(SyntheticVar::FieldInit {
                name: name.dupe(),
                private_,
            }))
    }

    fn mark_field_assigned(&mut self, member: &Member<ALoc, ALoc>, loc: ALoc) {
        use flow_common::reason::VirtualReason;

        let Some(env_val) = self.field_init_of_member(member) else {
            return;
        };
        let assigned = ssa_val::one(&mut *self.cache.borrow_mut(), VirtualReason::new(None, loc));
        self.env_state.env.set_val(&env_val, assigned);
    }

    /// Records a field's state when construction ends, as a read at the field's declaration.
    fn record_field_init_check(&mut self, decl_loc: ALoc, value: Val<ALoc>) {
        // Arguments replayed after an assertion call can revisit a class; the reads of its
        // first visit stand.
        if self.env_state.skip_read_recording {
            return;
        }
        self.env_state.values.insert(
            ReadKey::new(ReadKind::FieldInitCheck, decl_loc.dupe()),
            ReadEntry {
                def_loc: Some(decl_loc),
                value,
                val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                name: None,
            },
        );
    }

    /// Records a field's state where the constructor reads it (`this.x`). A read can be visited
    /// more than once, as in a loop guard: the last visit wins, as it does for the ordinary read
    /// at the same location.
    fn record_field_read(&mut self, expr: &Expression<ALoc, ALoc>) {
        let (loc, member) = match expr.deref() {
            ExpressionInner::Member { loc, inner } => (loc, inner.as_ref()),
            ExpressionInner::OptionalMember { loc, inner } => (loc, &inner.member),
            _ => return,
        };
        let Some(env_val) = self.field_init_of_member(member) else {
            return;
        };
        let value = self.env_state.env.val(&env_val);
        self.env_state.values.insert(
            ReadKey::new(ReadKind::FieldInitUse, loc.dupe()),
            ReadEntry {
                def_loc: env_val.def_loc.dupe(),
                value,
                val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                name: None,
            },
        );
    }

    /// Reports `this.x`, `this?.x` or `this.#x` in a field initializer when the initializer of
    /// field `x` has not run yet. TypeScript (TS2729) leaves out `this['x']`.
    fn check_field_initialized(&mut self, expr: &Expression<ALoc, ALoc>) {
        use flow_parser::ast::expression::member::Property;

        let FieldInitializer::Running(uninitialized) = &self.env_state.field_initializer else {
            return;
        };
        let (loc, member) = match expr.deref() {
            ExpressionInner::Member { loc, inner } => (loc, inner.as_ref()),
            ExpressionInner::OptionalMember { loc, inner } => (loc, &inner.member),
            _ => return,
        };
        if !matches!(member.object.deref(), ExpressionInner::This { .. }) {
            return;
        }
        let (name, private_) = match &member.property {
            Property::PropertyIdentifier(id) => (&id.name, false),
            Property::PropertyPrivateName(private_name) => (&private_name.name, true),
            Property::PropertyExpression(_) => return,
        };
        if !uninitialized.contains(&(name.dupe(), private_)) {
            return;
        }
        let name = if private_ {
            FlowSmolStr::from(format!("#{name}"))
        } else {
            name.dupe()
        };
        Fl::add_output(
            self.cx,
            ErrorMessage::EUninitializedProperty(Box::new((
                loc.dupe(),
                name,
                UninitializedPropertyKind::UsedBeforeInitialization,
            ))),
        );
    }

    /// Records each field's state at the end of the constructor body, merged with its state at
    /// each saved `return`.
    fn record_field_init_exits(&mut self, field_inits: &Bindings<ALoc>) {
        let mut exits = vec![self.env_snapshot()];
        exits.extend(
            self.env_state
                .abrupt_completion_envs
                .iter()
                .filter(|(completion, _)| matches!(completion, AbruptCompletion::Return))
                .map(|(_, env)| env.dupe()),
        );
        for (key, (_, entries)) in field_inits.to_map() {
            let value = exits
                .iter()
                .filter_map(|env| env.get(&key))
                .map(|entry| entry.env_val.dupe())
                .reduce(|acc, value| ssa_val::merge(&mut *self.cache.borrow_mut(), acc, value));
            if let Some(value) = value {
                let (decl_loc, _) = entries.first();
                self.record_field_init_check(decl_loc.dupe(), value);
            }
        }
    }

    fn visit_match_case<'ast, B, F>(
        &mut self,
        case: &'ast flow_parser::ast::match_::Case<ALoc, ALoc, B>,
        arg_loc: &ALoc,
        on_case_body: &mut F,
    ) -> (
        PartialEnvSnapshot,
        PartialEnvSnapshot,
        Option<AbruptCompletion>,
    )
    where
        F: FnMut(&mut Self, &'ast B) -> Result<(), AbruptCompletion>,
    {
        let ast::match_::Case {
            loc: _,
            pattern,
            body,
            guard,
            comments: _,
            invalid_syntax: _,
            case_match_root_loc,
        } = case;

        let env0 = self.env_snapshot();

        let mut lexical_hoist = LexicalHoister::new(self.enable_enums);
        let Ok(()) = lexical_hoist.match_pattern(pattern);
        let bindings = lexical_hoist.into_bindings();

        let completion_state = self
            .with_bindings(true, case_match_root_loc.dupe(), bindings, |r| {
                r.push_refinement_scope(empty_refinements());

                let arg = flow_parser::ast::expression::Expression::new(
                    flow_parser::ast::expression::ExpressionInner::Identifier {
                        loc: case_match_root_loc.dupe(),
                        inner: ast_utils::match_root_ident::<ALoc, ALoc>(
                            case_match_root_loc.dupe(),
                        ),
                    },
                );

                let prev_match_arg_loc = r
                    .match_arg_loc
                    .replace((case_match_root_loc.dupe(), arg_loc.dupe()));
                let pattern_res = r.visit_match_pattern(&arg, pattern);
                r.match_arg_loc = prev_match_arg_loc;
                pattern_res?;

                match r.get_val_of_expression(&arg) {
                    Some(refined_value) if !r.env_state.skip_read_recording => {
                        r.env_state.values.insert(
                            ReadKey::ordinary(case_match_root_loc.dupe()),
                            ReadEntry {
                                def_loc: None,
                                value: refined_value,
                                val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                                name: None,
                            },
                        );
                    }
                    _ => {}
                }
                let completion_state = r.run_to_completion(|resolver| {
                    if let Some(g) = guard {
                        resolver.expression_refinement(g)?;
                    }
                    on_case_body(resolver, body)?;
                    Ok(())
                });

                Ok(completion_state)
            })
            .unwrap_or(None);

        let body_env_no_refinements = self.env_snapshot_without_latest_refinements();
        let body_env_with_refinements = self.env_snapshot();
        self.pop_refinement_scope();
        self.reset_env(&env0);

        (
            body_env_no_refinements,
            body_env_with_refinements,
            completion_state,
        )
    }

    fn visit_match_pattern(
        &mut self,
        arg: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        root_pattern: &flow_parser::ast::match_pattern::MatchPattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::VariableKind;
        use flow_parser::ast::expression::Expression;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::Member;
        use flow_parser::ast::expression::member::Property as MemberProperty;
        use flow_parser::ast::match_pattern::MatchPattern;
        use flow_parser::ast::match_pattern::RestPattern;
        use flow_parser::ast::match_pattern::object_pattern;

        type BindingsMap =
            BTreeMap<FlowSmolStr, Vec<(VariableKind, flow_parser::ast::Identifier<ALoc, ALoc>)>>;

        {
            let root_loc = root_pattern.loc().dupe();
            let reason = flow_common::reason::mk_reason(None, root_loc.dupe());
            let key = env_api::EnvKey::new(env_api::DefLocType::MatchCasePatternLoc, root_loc);
            self.env_state
                .write_entries
                .insert(key, env_api::EnvEntry::AssigningWrite(reason));
        }

        fn add_binding(
            kind: VariableKind,
            id: &flow_parser::ast::Identifier<ALoc, ALoc>,
            bindings: &mut BindingsMap,
        ) {
            let name = id.name.dupe();
            bindings
                .entry(name)
                .and_modify(|v| v.push((kind, id.dupe())))
                .or_insert_with(|| vec![(kind, id.dupe())]);
        }

        fn bindings_of_rest(bindings: &mut BindingsMap, rest: &Option<RestPattern<ALoc, ALoc>>) {
            if let Some(RestPattern {
                loc: _,
                argument: Some((_, binding)),
                comments: _,
            }) = rest
            {
                let ast::match_pattern::BindingPattern {
                    id,
                    kind,
                    comments: _,
                } = binding;
                add_binding(*kind, id, bindings);
            }
        }

        fn needs_prop_exists_refi(pattern: &MatchPattern<ALoc, ALoc>) -> Option<ALoc> {
            match pattern {
                MatchPattern::WildcardPattern { loc, .. }
                | MatchPattern::BindingPattern { loc, .. }
                | MatchPattern::IdentifierPattern { loc, .. }
                | MatchPattern::MemberPattern { loc, .. }
                | MatchPattern::ObjectPattern { loc, .. }
                | MatchPattern::InstancePattern { loc, .. }
                | MatchPattern::ArrayPattern { loc, .. } => Some(loc.dupe()),
                MatchPattern::NumberPattern { .. }
                | MatchPattern::BigIntPattern { .. }
                | MatchPattern::StringPattern { .. }
                | MatchPattern::BooleanPattern { .. }
                | MatchPattern::NullPattern { .. }
                | MatchPattern::UnaryPattern { .. } => None,
                MatchPattern::AsPattern { inner, .. } => needs_prop_exists_refi(&inner.pattern),
                MatchPattern::OrPattern { inner, .. } => {
                    inner.patterns.iter().find_map(needs_prop_exists_refi)
                }
            }
        }

        struct LocalHelpers<'a, 'b, Cx: Context, Fl: Flow<Cx = Cx>> {
            resolver: &'a mut NameResolver<'b, Cx, Fl>,
        }

        impl<Cx: Context, Fl: Flow<Cx = Cx>> LocalHelpers<'_, '_, Cx, Fl> {
            fn eq_refinement(
                &mut self,
                acc: &Expression<ALoc, ALoc>,
                loc: ALoc,
                refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
            ) -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
                match refinement_key::RefinementKey::of_expression(acc) {
                    Some(key) => {
                        let reason = flow_common::reason::mk_reason(key.reason_desc(), loc.dupe());
                        let entry_key =
                            env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, loc.dupe());
                        self.resolver
                            .env_state
                            .write_entries
                            .insert(entry_key, env_api::EnvEntry::AssigningWrite(reason));
                        let mut refining_locs = empty_refining_locs();
                        refining_locs.insert(loc.dupe());
                        self.resolver.extend_refinement(
                            &key,
                            refining_locs,
                            RefinementKind::EqR(loc),
                            refis,
                        )
                    }
                    None => refis,
                }
            }

            fn impossible_refinement(&mut self, acc: &Expression<ALoc, ALoc>, loc: ALoc) {
                if let Some(key) = refinement_key::RefinementKey::of_expression(acc) {
                    if key.lookup.projections.is_empty() {
                        let mut refining_locs = empty_refining_locs();
                        refining_locs.insert(loc);
                        self.resolver.add_single_refinement(
                            &key,
                            refining_locs,
                            RefinementKind::NotR(Rc::new(RefinementKind::ImpossibleR)),
                        );
                    }
                }
            }

            fn check_invalid_reference(
                &mut self,
                bindings: &BindingsMap,
                id: &flow_parser::ast::Identifier<ALoc, ALoc>,
            ) {
                let loc = id.loc.dupe();
                let name = &id.name;
                if let Some(binding_list) = bindings.get(name) {
                    if let Some((_, first_binding)) = binding_list.first() {
                        let binding_loc = first_binding.loc.dupe();
                        Fl::add_output(
                            self.resolver.cx,
                            ErrorMessage::EMatchError(
                                MatchErrorKind::MatchInvalidPatternReference(Box::new(
                                    MatchInvalidPatternReferenceData {
                                        loc,
                                        binding_loc,
                                        name: name.dupe(),
                                    },
                                )),
                            ),
                        );
                    }
                }
            }

            fn recurse(
                &mut self,
                acc: &Expression<ALoc, ALoc>,
                pattern: &MatchPattern<ALoc, ALoc>,
                bindings: &mut BindingsMap,
                non_binding_leaves: &mut ALocSet,
            ) -> Result<(), AbruptCompletion> {
                {
                    let loc = pattern.loc().dupe();
                    let reason = flow_common::reason::mk_reason(None, loc.dupe());
                    let key = env_api::EnvKey::new(env_api::DefLocType::PatternLoc, loc);
                    self.resolver
                        .env_state
                        .write_entries
                        .insert(key, env_api::EnvEntry::AssigningWrite(reason));
                }

                match pattern {
                    MatchPattern::NumberPattern { loc, inner } => {
                        let lit = (inner.value, inner.raw.dupe());
                        let refi = RefinementKind::SingletonNumR {
                            loc: loc.dupe(),
                            sense: true,
                            lit,
                        };
                        let expr = Expression::new(ExpressionInner::NumberLiteral {
                            loc: loc.dupe(),
                            inner: Arc::new(inner.as_ref().clone()),
                        });
                        self.resolver
                            .literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::BigIntPattern { loc, inner } => {
                        let lit = (inner.value, inner.raw.dupe());
                        let refi = RefinementKind::SingletonBigIntR {
                            loc: loc.dupe(),
                            sense: true,
                            lit,
                        };
                        let expr = Expression::new(ExpressionInner::BigIntLiteral {
                            loc: loc.dupe(),
                            inner: Arc::new(inner.as_ref().clone()),
                        });
                        self.resolver
                            .literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::StringPattern { loc, inner } => {
                        let refi = RefinementKind::SingletonStrR {
                            loc: loc.dupe(),
                            sense: true,
                            lit: inner.value.dupe(),
                        };
                        let expr = Expression::new(ExpressionInner::StringLiteral {
                            loc: loc.dupe(),
                            inner: Arc::new(inner.as_ref().clone()),
                        });
                        self.resolver
                            .literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::BooleanPattern { loc, inner } => {
                        let refi = RefinementKind::SingletonBoolR {
                            loc: loc.dupe(),
                            sense: true,
                            lit: inner.value,
                        };
                        let expr = Expression::new(ExpressionInner::BooleanLiteral {
                            loc: loc.dupe(),
                            inner: Arc::new(inner.as_ref().clone()),
                        });
                        self.resolver
                            .literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::NullPattern { loc, inner: _ } => {
                        let null_lit = Expression::new(ExpressionInner::NullLiteral {
                            loc: loc.dupe(),
                            inner: Arc::new(None),
                        });
                        self.resolver
                            .null_test(true, true, loc.dupe(), acc, &null_lit)?;
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::IdentifierPattern { loc, inner: id } => {
                        self.check_invalid_reference(bindings, id);
                        self.resolver.identifier(id)?;
                        let id_expr = Expression::new(ExpressionInner::Identifier {
                            loc: loc.dupe(),
                            inner: id.as_ref().dupe(),
                        });
                        let refis = self.resolver.maybe_sentinel(
                            true,
                            true,
                            loc.dupe(),
                            acc,
                            id_expr.loc().dupe(),
                        );
                        let refis = self.eq_refinement(acc, loc.dupe(), refis);
                        self.resolver.commit_refinement(refis);
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::MemberPattern {
                        loc,
                        inner: member_pattern,
                    } => {
                        let mut captured_error: Option<AbruptCompletion> = None;
                        let (mem_expr, root_ident) = ast_utils::expression_of_match_member_pattern(
                            &mut |e: &Expression<ALoc, ALoc>| {
                                if captured_error.is_none() {
                                    if let Err(err) = self.resolver.expression(e) {
                                        captured_error = Some(err);
                                    }
                                }
                            },
                            member_pattern,
                        );
                        if let Some(err) = captured_error {
                            return Err(err);
                        }
                        self.check_invalid_reference(bindings, &root_ident);
                        let refis = self.resolver.maybe_sentinel(
                            true,
                            true,
                            loc.dupe(),
                            acc,
                            mem_expr.loc().dupe(),
                        );
                        let refis = self.eq_refinement(acc, loc.dupe(), refis);
                        self.resolver.commit_refinement(refis);
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::UnaryPattern { loc, inner } => {
                        let ast::match_pattern::UnaryPattern {
                            operator,
                            argument: (_, arg),
                            comments: _,
                        } = inner.as_ref();
                        match arg {
                            flow_parser::ast::match_pattern::unary_pattern::Argument::NumberLiteral(
                                num_lit,
                            ) => {
                                let (value, raw) = match operator {
                                    flow_parser::ast::match_pattern::unary_pattern::Operator::Plus => {
                                        (num_lit.value, num_lit.raw.dupe())
                                    }
                                    flow_parser::ast::match_pattern::unary_pattern::Operator::Minus => {
                                        ast_utils::negate_number_literal((
                                            num_lit.value,
                                            num_lit.raw.dupe(),
                                        ))
                                    }
                                };
                                let refi = RefinementKind::SingletonNumR {
                                    loc: loc.dupe(),
                                    sense: true,
                                    lit: (value, raw.dupe()),
                                };
                                let expr = Expression::new(ExpressionInner::NumberLiteral {
                                    loc: loc.dupe(),
                                    inner: Arc::new(flow_parser::ast::NumberLiteral {
                                        value,
                                        raw,
                                        comments: num_lit.comments.dupe(),
                                    }),
                                });
                                self.resolver.literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                            }
                            flow_parser::ast::match_pattern::unary_pattern::Argument::BigIntLiteral(
                                bigint_lit,
                            ) => {
                                let (value, raw) = match operator {
                                    flow_parser::ast::match_pattern::unary_pattern::Operator::Plus => {
                                        (bigint_lit.value , bigint_lit.raw.dupe())
                                    }
                                    flow_parser::ast::match_pattern::unary_pattern::Operator::Minus => {
                                        ast_utils::negate_bigint_literal((
                                            bigint_lit.value ,
                                            bigint_lit.raw.dupe(),
                                        ))
                                    }
                                };
                                let refi = RefinementKind::SingletonBigIntR {
                                    loc: loc.dupe(),
                                    sense: true,
                                    lit: (value, raw.dupe()),
                                };
                                let expr = Expression::new(ExpressionInner::BigIntLiteral {
                                    loc: loc.dupe(),
                                    inner: Arc::new(flow_parser::ast::BigIntLiteral {
                                        value,
                                        raw,
                                        comments: bigint_lit.comments.dupe(),
                                    }),
                                });
                                self.resolver.literal_test(true, true, loc.dupe(), acc, refi, &expr)?;
                            }
                        }
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::AsPattern { loc: _, inner } => {
                        let ast::match_pattern::AsPattern {
                            pattern,
                            target,
                            comments: _,
                        } = inner.as_ref();
                        match target {
                            flow_parser::ast::match_pattern::as_pattern::Target::Binding {
                                loc: _,
                                pattern: binding,
                            } => {
                                let ast::match_pattern::BindingPattern {
                                    id,
                                    kind,
                                    comments: _,
                                } = binding;
                                add_binding(*kind, id, bindings);
                            }
                            flow_parser::ast::match_pattern::as_pattern::Target::Identifier(id) => {
                                add_binding(VariableKind::Const, id, bindings);
                            }
                        }
                        self.recurse(acc, pattern, bindings, non_binding_leaves)?;
                    }
                    MatchPattern::BindingPattern { loc, inner } => {
                        let ast::match_pattern::BindingPattern {
                            id,
                            kind,
                            comments: _,
                        } = inner.as_ref();
                        self.impossible_refinement(acc, loc.dupe());
                        add_binding(*kind, id, bindings);
                    }
                    MatchPattern::WildcardPattern { loc, inner: _ } => {
                        self.impossible_refinement(acc, loc.dupe());
                        non_binding_leaves.insert(loc.dupe());
                    }
                    MatchPattern::OrPattern { loc: _, inner } => {
                        let ast::match_pattern::OrPattern {
                            patterns,
                            comments: _,
                        } = inner.as_ref();
                        let patterns_rev: Vec<_> = patterns.iter().rev().collect();
                        self.check_or(&patterns_rev, acc, bindings, non_binding_leaves)?;
                    }
                    MatchPattern::ObjectPattern { loc, inner } => {
                        if let Some(key) = refinement_key::RefinementKey::of_expression(acc) {
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(loc.dupe());
                            // typeof x === 'object' && x !== null
                            let refi = RefinementKind::AndR(
                                Rc::new(RefinementKind::ObjectR),
                                Rc::new(RefinementKind::NotR(Rc::new(RefinementKind::NullR))),
                            );
                            self.resolver
                                .add_single_refinement(&key, refining_locs, refi);
                        }
                        self.object_pattern_props(false, acc, inner, bindings, non_binding_leaves)?;
                    }
                    MatchPattern::ArrayPattern { loc, inner } => {
                        self.array_pattern(acc, loc.dupe(), inner, bindings, non_binding_leaves)?;
                    }
                    MatchPattern::InstancePattern { loc, inner } => {
                        let ast::match_pattern::InstancePattern {
                            constructor,
                            properties: (_, properties),
                            comments: _,
                        } = inner.as_ref();
                        let (expr, id) = match constructor {
                            flow_parser::ast::match_pattern::InstancePatternConstructor::IdentifierConstructor(ctor_id) => {
                                self.resolver.identifier(ctor_id)?;
                                let expr = Expression::new(ExpressionInner::Identifier {
                                    loc: ctor_id.loc.dupe(),
                                    inner: ctor_id.dupe(),
                                });
                                (expr, ctor_id.dupe())
                            }
                            flow_parser::ast::match_pattern::InstancePatternConstructor::MemberConstructor(member) => {
                                let mut captured_error: Option<AbruptCompletion> = None;
                                let result = ast_utils::expression_of_match_member_pattern(
                                    &mut |e: &Expression<ALoc, ALoc>| {
                                        if captured_error.is_none() {
                                            if let Err(err) = self.resolver.expression(e) {
                                                captured_error = Some(err);
                                            }
                                        }
                                    },
                                    member,
                                );
                                if let Some(err) = captured_error {
                                    return Err(err);
                                }
                                result
                            }
                        };
                        self.check_invalid_reference(bindings, &id);
                        self.resolver.instance_test(
                            env_api::refi::InstanceofContext::MatchInstancePattern,
                            loc.dupe(),
                            acc,
                            &expr,
                        )?;
                        self.object_pattern_props(
                            true,
                            acc,
                            properties,
                            bindings,
                            non_binding_leaves,
                        )?;
                    }
                }
                Ok(())
            }

            fn check_or(
                &mut self,
                patterns: &[&MatchPattern<ALoc, ALoc>],
                acc: &Expression<ALoc, ALoc>,
                bindings: &mut BindingsMap,
                non_binding_leaves: &mut ALocSet,
            ) -> Result<(), AbruptCompletion> {
                match patterns {
                    [] => {}
                    [pattern] => {
                        self.recurse(acc, pattern, bindings, non_binding_leaves)?;
                    }
                    [rhs, rest @ ..] => {
                        self.resolver.push_refinement_scope(RefinementMaps::empty());
                        self.check_or(rest, acc, bindings, non_binding_leaves)?;
                        let lhs_latest_refinements = self.resolver.peek_new_refinements();
                        let env1 = self.resolver.env_snapshot_without_latest_refinements();
                        self.resolver.negate_new_refinements();
                        self.resolver.push_refinement_scope(RefinementMaps::empty());
                        self.recurse(acc, rhs, bindings, non_binding_leaves)?;
                        let rhs_latest_refinements = self.resolver.peek_new_refinements();
                        self.resolver.pop_refinement_scope();
                        self.resolver.pop_refinement_scope();
                        self.resolver.merge_self_env(&env1);
                        self.resolver.merge_refinement_scopes(
                            false,
                            &lhs_latest_refinements,
                            &rhs_latest_refinements,
                        );
                    }
                }
                Ok(())
            }

            fn array_pattern(
                &mut self,
                acc: &Expression<ALoc, ALoc>,
                loc: ALoc,
                pattern: &flow_parser::ast::match_pattern::ArrayPattern<ALoc, ALoc>,
                bindings: &mut BindingsMap,
                non_binding_leaves: &mut ALocSet,
            ) -> Result<(), AbruptCompletion> {
                let ast::match_pattern::ArrayPattern {
                    elements,
                    rest,
                    comments: _,
                } = pattern;
                if let Some(key) = refinement_key::RefinementKey::of_expression(acc) {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    let refis = self.resolver.start_refinement(
                        &key,
                        refining_locs.dupe(),
                        RefinementKind::IsArrayR,
                    );
                    let op = if rest.is_some() {
                        env_api::refi::ArrayLengthOp::ArrLenGreaterThanEqual
                    } else {
                        env_api::refi::ArrayLengthOp::ArrLenEqual
                    };
                    // Check the length
                    let refis = self.resolver.extend_refinement(
                        &key,
                        refining_locs,
                        RefinementKind::ArrLenR {
                            op,
                            n: elements.len() as i32,
                        },
                        refis,
                    );
                    self.resolver.commit_refinement(refis);
                }

                fn number_of_i(i: usize) -> flow_parser::ast::NumberLiteral<ALoc> {
                    flow_parser::ast::NumberLiteral {
                        value: i as f64,
                        raw: FlowSmolStr::new(i.to_string()),
                        comments: None,
                    }
                }

                for (i, elem) in elements.iter().enumerate() {
                    let ast::match_pattern::array_pattern::Element { pattern, index } = elem;
                    let pat_loc = pattern.loc().dupe();
                    let member = Expression::new(ExpressionInner::Member {
                        loc: index.dupe(),
                        inner: Arc::new(Member {
                            object: acc.clone(),
                            property: MemberProperty::PropertyExpression(Expression::new(
                                ExpressionInner::NumberLiteral {
                                    loc: pat_loc,
                                    inner: Arc::new(number_of_i(i)),
                                },
                            )),
                            comments: None,
                        }),
                    });
                    self.recurse(&member, pattern, bindings, non_binding_leaves)?;
                }

                bindings_of_rest(bindings, rest);
                Ok(())
            }

            fn object_pattern_props(
                &mut self,
                instance_pattern: bool,
                acc: &Expression<ALoc, ALoc>,
                pattern: &flow_parser::ast::match_pattern::ObjectPattern<ALoc, ALoc>,
                bindings: &mut BindingsMap,
                non_binding_leaves: &mut ALocSet,
            ) -> Result<(), AbruptCompletion> {
                let ast::match_pattern::ObjectPattern {
                    properties,
                    rest,
                    comments: _,
                } = pattern;
                for prop in properties.iter() {
                    match prop {
                        object_pattern::Property::Valid {
                            loc,
                            property: inner,
                        } => {
                            let object_pattern::PropertyStruct {
                                key,
                                pattern: property_pattern,
                                shorthand: _,
                                comments: _,
                            } = inner;
                            let (property, propname): (MemberProperty<ALoc, ALoc>, FlowSmolStr) =
                                match key {
                                    object_pattern::Key::Identifier(id) => (
                                        MemberProperty::PropertyIdentifier(id.dupe()),
                                        id.name.dupe(),
                                    ),
                                    object_pattern::Key::StringLiteral((key_loc, lit)) => (
                                        MemberProperty::PropertyExpression(Expression::new(
                                            ExpressionInner::StringLiteral {
                                                loc: key_loc.dupe(),
                                                inner: Arc::new(lit.clone()),
                                            },
                                        )),
                                        lit.value.dupe(),
                                    ),
                                    object_pattern::Key::NumberLiteral((key_loc, lit)) => {
                                        let name =
                                            flow_common::js_number::ecma_string_of_float(lit.value);
                                        (
                                            MemberProperty::PropertyExpression(Expression::new(
                                                ExpressionInner::NumberLiteral {
                                                    loc: key_loc.dupe(),
                                                    inner: Arc::new(lit.clone()),
                                                },
                                            )),
                                            FlowSmolStr::new(&name),
                                        )
                                    }
                                    object_pattern::Key::BigIntLiteral((key_loc, lit)) => (
                                        MemberProperty::PropertyExpression(Expression::new(
                                            ExpressionInner::BigIntLiteral {
                                                loc: key_loc.dupe(),
                                                inner: Arc::new(lit.clone()),
                                            },
                                        )),
                                        lit.raw.dupe(),
                                    ),
                                };

                            let member = Expression::new(ExpressionInner::Member {
                                loc: loc.dupe(),
                                inner: Arc::new(Member {
                                    object: acc.clone(),
                                    property,
                                    comments: None,
                                }),
                            });

                            if !instance_pattern {
                                if let Some(pat_loc) = needs_prop_exists_refi(property_pattern) {
                                    if let Some(key) =
                                        refinement_key::RefinementKey::of_expression(acc)
                                    {
                                        let refi = RefinementKind::PropExistsR {
                                            propname,
                                            loc: pat_loc.dupe(),
                                        };
                                        let mut refining_locs = empty_refining_locs();
                                        refining_locs.insert(pat_loc);
                                        self.resolver.add_single_refinement(
                                            &key,
                                            refining_locs,
                                            refi,
                                        );
                                    }
                                }
                            }

                            self.recurse(&member, property_pattern, bindings, non_binding_leaves)?;
                        }
                        object_pattern::Property::InvalidShorthand {
                            loc: _,
                            identifier: _,
                        } => {}
                    }
                }

                bindings_of_rest(bindings, rest);
                Ok(())
            }
        }

        let (bindings, non_binding_leaves) = {
            let mut bindings: BindingsMap = BTreeMap::new();
            let mut non_binding_leaves: ALocSet = ALocSet::new();

            {
                let mut helpers = LocalHelpers { resolver: self };
                helpers.recurse(arg, root_pattern, &mut bindings, &mut non_binding_leaves)?;
            }

            (bindings, non_binding_leaves)
        };

        for binding_list in bindings.values() {
            for (kind, id) in binding_list.iter() {
                match kind {
                    VariableKind::Var | VariableKind::Let => {}
                    VariableKind::Const => {
                        self.pattern_identifier(Some(*kind), id)?;
                    }
                }
            }
        }

        for loc in non_binding_leaves.iter() {
            let write_entry =
                env_api::EnvEntry::AssigningWrite(flow_common::reason::mk_reason(None, loc.dupe()));
            let key = env_api::EnvKey::new(env_api::DefLocType::PatternLoc, loc.dupe());
            self.env_state.write_entries.insert(key, write_entry);
        }
        Ok(())
    }

    fn merge_conditional_branches_with_refinements(
        &mut self,
        (env1, refined_env1, completion_state1): (
            &PartialEnvSnapshot,
            &PartialEnvSnapshot,
            Option<&AbruptCompletion>,
        ),
        (env2, refined_env2, completion_state2): (
            &PartialEnvSnapshot,
            &PartialEnvSnapshot,
            Option<&AbruptCompletion>,
        ),
    ) {
        // We only want to merge the refined environments from the two branches of an if-statement
        // if there was an assignment in one of the branches. Otherwise, merging the positive and
        // negative branches of the refinement into a union would be unnecessary work to
        // reconstruct the original type.
        //
        // If one of the branches abnormally completes then we can just take the refinements
        // from the other branch.
        match (completion_state1, completion_state2) {
            (None, Some(_)) => self.reset_env(refined_env1),
            (Some(_), None) => self.reset_env(refined_env2),
            _ => {
                // A variable whose bindings and values are the same in the four environments as
                // in the current one keeps its value, and its heap refinements only change if it
                // has some.
                let mut keys =
                    self.env_state
                        .env
                        .changed_vars(&[env1, env2, refined_env1, refined_env2]);
                keys.extend(self.env_state.env.vars_with_heap_refinements());
                self.env_state.env.iter_bindings_of(&keys, |key, env_val| {
                    let PartialEnvEntry {
                        env_val: value1,
                        heap_refinements: heap_entries1,
                        def_loc: _,
                    } = self.partial_env_snapshot_read(key, env1);
                    let PartialEnvEntry {
                        env_val: value2,
                        heap_refinements: heap_entries2,
                        def_loc: _,
                    } = self.partial_env_snapshot_read(key, env2);
                    let PartialEnvEntry {
                        env_val: refined_value1,
                        heap_refinements: refined_heap_entries1,
                        def_loc: _,
                    } = self.partial_env_snapshot_read(key, refined_env1);
                    let PartialEnvEntry {
                        env_val: refined_value2,
                        heap_refinements: refined_heap_entries2,
                        def_loc: _,
                    } = self.partial_env_snapshot_read(key, refined_env2);

                    let merged_heap = {
                        let mut result: HeapRefinementMap = FlowRedBlackTreeMap::new();
                        let mut all_keys: std::collections::BTreeSet<_> =
                            refined_heap_entries1.keys().duped().collect();
                        all_keys.extend(refined_heap_entries2.keys().duped());
                        for key in all_keys {
                            let refined_heap_val1 = refined_heap_entries1.get(&key);
                            let refined_heap_val2 = refined_heap_entries2.get(&key);
                            let merged = match (refined_heap_val1, refined_heap_val2) {
                                (Some(Ok(rhv1)), Some(Ok(rhv2))) => {
                                    let heap_val1 = heap_map_find(&key, &heap_entries1);
                                    let heap_val2 = heap_map_find(&key, &heap_entries2);
                                    if ssa_val::id_of_val(&heap_val1)
                                        == ssa_val::id_of_val(&heap_val2)
                                    {
                                        if ssa_val::contains_bare_projection(&heap_val1) {
                                            None
                                        } else {
                                            Some(Ok(heap_val1))
                                        }
                                    } else {
                                        let v = ssa_val::merge(
                                            &mut self.cache.borrow_mut(),
                                            rhv1.dupe(),
                                            rhv2.dupe(),
                                        );
                                        if ssa_val::contains_bare_projection(&v) {
                                            None
                                        } else {
                                            Some(Ok(v))
                                        }
                                    }
                                }
                                (Some(Ok(_)), Some(Err(invalidation_info))) => {
                                    let heap_val1 = heap_map_find(&key, &heap_entries1);
                                    if ssa_val::contains_bare_projection(&heap_val1) {
                                        None
                                    } else {
                                        Some(Err(invalidation_info.dupe()))
                                    }
                                }
                                (Some(Err(invalidation_info)), Some(Ok(_))) => {
                                    let heap_val2 = heap_map_find(&key, &heap_entries2);
                                    if ssa_val::contains_bare_projection(&heap_val2) {
                                        None
                                    } else {
                                        Some(Err(invalidation_info.dupe()))
                                    }
                                }
                                (Some(Err(info1)), Some(Err(info2))) => {
                                    Some(Err(flow_common::refinement_invalidation::merge(
                                        Some(info1.dupe()),
                                        Some(info2.dupe()),
                                    )
                                    .unwrap()))
                                }
                                (None, _) | (_, None) => None,
                            };
                            if let Some(v) = merged {
                                result.insert(key, v);
                            }
                        }
                        result
                    };
                    self.env_state
                        .env
                        .set_heap_refinements(env_val, merged_heap);

                    let val = if ssa_val::id_of_val(&value1) == ssa_val::id_of_val(&value2) {
                        value1
                    } else {
                        self.merge_vals_with_havoc(
                            &env_val.havoc,
                            &env_val.def_loc,
                            &refined_value1,
                            &refined_value2,
                        )
                    };
                    self.env_state.env.set_val(env_val, val);
                });
            }
        }
    }

    fn with_env_state<T, F: FnOnce(&mut Self) -> T>(&mut self, f: F) -> T {
        let pre_state = self.env_state.clone();
        let pre_env = self.env_snapshot();
        let result = f(self);
        self.env_state = pre_state;
        // It's not enough to just restore the old env_state, since the env itself contains
        // refs. We need to call reset_env to _fully_ reset the env_state
        self.reset_env(&pre_env);
        result
    }

    /// Like `with_env_state`, but keeps the refinements made by `f`, which the envs it returns
    /// may refer to.
    fn with_env_state_preserving_refinements<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let (result, refinement_heap, curr_id) = self.with_env_state(|r| {
            let result = f(r);
            let refinement_heap = r.env_state.refinement_heap.borrow().dupe();
            (result, refinement_heap, r.env_state.curr_id)
        });
        *self.env_state.refinement_heap.borrow_mut() = refinement_heap;
        self.env_state.curr_id = curr_id;
        result
    }

    /// Runs a `finally` block once for each target of a pending `break`, `continue` or `return`,
    /// entered from the envs that jump there, and returns the jumps that leave the block: the same
    /// target when the block completes, or else the block's own jumps.
    fn jumps_through_finally(
        &mut self,
        fin_loc: &ALoc,
        fin_block: &flow_parser::ast::statement::Block<ALoc, ALoc>,
    ) -> Vec<AbruptEnv> {
        let pending = self.env_state.abrupt_completion_envs.dupe();
        let targets: BTreeSet<&AbruptCompletion> = pending
            .iter()
            .map(|(completion, _)| completion)
            .filter(|completion| **completion != AbruptCompletion::Throw)
            .collect();
        targets
            .into_iter()
            .flat_map(|target| {
                self.with_env_state_preserving_refinements(|r| {
                    r.reset_to_unreachable_env();
                    for (_, env) in pending
                        .iter()
                        .filter(|(completion, _)| completion == target)
                    {
                        r.merge_remote_env(env);
                    }
                    r.expecting_abrupt_completions(|r| {
                        if r.run_to_completion(|r| r.block(fin_loc, fin_block))
                            .is_none()
                        {
                            r.run_to_completion(|r| r.raise_abrupt_completion(target.dupe()));
                        }
                        std::mem::take(&mut r.env_state.abrupt_completion_envs)
                    })
                })
            })
            .collect()
    }

    // Functions called inside scout_changed_refinement_keys are responsible for popping any refinement
    // scopes they may introduce
    fn scout_changed_refinement_keys<F: FnOnce(&mut Self) -> Result<(), AbruptCompletion>>(
        &mut self,
        scout: F,
        continues: &[AbruptCompletion],
    ) -> Vec<ChangedEnvKey> {
        // Calling scout may have side effects, like adding new abrupt completions. We
        // need to be sure to restore the old abrupt completion envs after scouting,
        // because a scout should be followed-up by a run that revisits everything visited by
        // the scout. with_env_state will ensure that all mutable state is restored.
        self.with_env_state(|this| {
            this.env_state.in_loop_scout = true;
            let pre_env = this.env_snapshot();
            let completion_state = this.run_to_completion(scout);
            this.run_to_completion(|r| {
                r.commit_abrupt_completion_matching(|c| c.mem(continues), completion_state.as_ref())
            });
            let post_env = this.env_snapshot();
            partial_env_snapshot::merge_env(
                Vec::new(),
                &pre_env,
                &post_env,
                |acc, key, pre_env_v, post_env_v| {
                    let PartialEnvEntry {
                        env_val: post_env_val,
                        heap_refinements: post_env_heap_refinements,
                        def_loc,
                    } = match post_env_v {
                        Some(v) => v.dupe(),
                        None => this.env_read_into_snapshot_from_below(key),
                    };
                    let PartialEnvEntry {
                        env_val: pre_env_val,
                        heap_refinements: pre_env_heap_refinements,
                        def_loc: _,
                    } = match pre_env_v {
                        Some(v) => v.dupe(),
                        None => this.env_read_into_snapshot_from_below(key),
                    };
                    let mut acc = post_env_heap_refinements.iter().fold(
                        acc,
                        |mut acc, (k, post_env_heap_refinement)| match post_env_heap_refinement {
                            Err(_) => acc,
                            Ok(post_env_heap_refinement) => match pre_env_heap_refinements.get(k) {
                                None | Some(Err(_)) => {
                                    acc.push(ChangedEnvKey {
                                        base: key.dupe(),
                                        projections: k.dupe(),
                                    });
                                    acc
                                }
                                Some(Ok(pre_env_heap_refinement)) => {
                                    if ssa_val::id_of_val(post_env_heap_refinement)
                                        == ssa_val::id_of_val(pre_env_heap_refinement)
                                    {
                                        acc
                                    } else {
                                        acc.push(ChangedEnvKey {
                                            base: key.dupe(),
                                            projections: k.dupe(),
                                        });
                                        acc
                                    }
                                }
                            },
                        },
                    );
                    let is_definitely_const_like = match &def_loc {
                        None => false,
                        Some(loc) => !flow_env_builder::invalidation_api::should_invalidate(
                            true,
                            &mut this.invalidation_caches.borrow_mut(),
                            this.prepass_info,
                            this.prepass_values,
                            loc.dupe(),
                        ),
                    };
                    if is_definitely_const_like
                        || ssa_val::id_of_val(&pre_env_val) == ssa_val::id_of_val(&post_env_val)
                    {
                        (acc, None::<()>)
                    } else {
                        acc.push(ChangedEnvKey {
                            base: key.dupe(),
                            projections: FlowVector::new(),
                        });
                        (acc, None::<()>)
                    }
                },
            )
            .0
        })
    }

    fn havoc_changed_refinement_keys(&mut self, changed: &[ChangedEnvKey]) {
        for lookup in changed {
            // If a var is changed then all the heap refinements on that var should
            // also be havoced. If only heap refinements are havoced then there's no
            // need to havoc the subject of the projection
            if lookup.projections.is_empty() {
                let env_val = match &lookup.base {
                    VarKey::Name(name) => self.env_read_opt(name),
                    VarKey::Synthetic(var) => self.synthetic_env_read_opt(var.dupe()),
                };
                if let Some(env_val) = env_val {
                    if !matches!(
                        env_val.kind,
                        BindingsKind::Const
                            | BindingsKind::DeclaredConst
                            | BindingsKind::DeclaredNamespace
                    ) && !ssa_val::is_undeclared_or_skipped(&self.env_state.env.val(&env_val))
                    {
                        self.havoc_heap_refinements(&env_val);
                        let writes = ssa_val::writes_of_uninitialized(
                            |id| self.refinement_may_be_undefined(RefinementId(id)),
                            &self.env_state.env.val(&env_val),
                        );
                        let new_val =
                            writes.into_iter().fold(env_val.havoc.dupe(), |acc, write| {
                                let write_val =
                                    ssa_val::of_write(&mut *self.cache.borrow_mut(), write);
                                ssa_val::merge(&mut *self.cache.borrow_mut(), acc, write_val)
                            });
                        self.env_state.env.set_val(&env_val, new_val);
                    }
                }
            } else {
                let base = &lookup.base;
                let projs = &lookup.projections;
                if let Some(env_val) = self.env_state.env.local_binding(base) {
                    let mut heap_refinements = self.env_state.env.heap_refinements(&env_val);
                    heap_refinements.remove(projs);
                    self.env_state
                        .env
                        .set_heap_refinements(&env_val, heap_refinements);
                }
            }
        }
    }

    fn handle_continues(
        &mut self,
        loop_completion_state: Option<&AbruptCompletion>,
        continues: &[AbruptCompletion],
    ) -> Option<AbruptCompletion> {
        self.run_to_completion(|this| {
            this.commit_abrupt_completion_matching(|c| c.mem(continues), loop_completion_state)
        })
    }

    /// After a loop we need to negate the loop guard and apply the refinement. The
    /// targets of those refinements may have been changed by the loop, but that
    /// doesn't matter. The only way to get out of the loop is for the negation of
    /// the refinement to hold, so we apply that negation even though the ssa_id might
    /// not match.
    ///
    /// The exception here is, of course, if we break out of the loop. If we break
    /// inside the loop then we should not negate the refinements because it is
    /// possible that we just exited the loop by breaking.
    ///
    /// We don't need to check for continues because they are handled before this point.
    /// We don't check for throw/return because then we wouldn't proceed to the line
    /// after the loop anyway.
    fn post_loop_refinements(
        &mut self,
        env_before_guard: &PartialEnvSnapshot,
        guard: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if !self
            .env_state
            .abrupt_completion_envs
            .iter()
            .any(|(c, _)| matches!(c, AbruptCompletion::Break(None)))
        {
            self.with_persistent_refinement_scope(|this| {
                this.expression_refinement(guard)?;
                this.negate_new_refinements();
                Ok(())
            })?;
            let final_env = self.env_snapshot();
            self.reset_env(env_before_guard);
            self.push_refinement_scope(RefinementMaps::empty());
            self.expression_refinement(guard)?;
            self.pop_refinement_scope();
            self.reset_env(&final_env);
        }
        Ok(())
    }

    /// Unlike the ssa_builder, the name_resolver does not create REF unresolved
    /// Val.ts to model the write states of variables in loops. This approach
    /// would cause a lot of cycles in the ordering algorithm, which means
    /// we'd need to ask for a lot of annotations. Moreover, it's not clear where
    /// those annotations should go.
    ///
    /// Instead, we scout the body of the loop to find which variables are
    /// written to. If a variable is written, then we havoc that variable
    /// before entering the loop. This does not apply to variables that are
    /// only refined.
    ///
    /// After visiting the body, we reset the state in the ssa environment,
    /// havoc any vars that need to be havoced, and then visit the body again.
    /// After that we negate the refinements on the loop guard by revisiting the guard
    /// with the post-loop state and negating the refinement.
    ///
    /// This last part that revisits the guard will record writes that we don't want recorded. To
    /// restore the original state, we reset the environment to what it was when we originally
    /// visited the guard and then visit it again. You can see this in post_loop_refinements.
    ///
    /// Here's how each param should be used:
    /// scout: Visit the guard and any updaters if applicable, then visit the body
    /// guard: An optional expression AST that is the predicate that is evaluated before
    ///   entering the loop body.
    /// visit_guard_and_body: Visit the guard with a refinement scope, any updaters
    ///   if applicable, and then visit the body. Return the loop completion state.
    /// make_completion_states: given the loop completion state, give the list of
    ///   possible completion states for the loop. For do while loops this is different
    ///   than regular while loops, so those two implementations may be instructive.
    /// auto_handle_continues: Every loop needs to filter out continue completion states.
    ///   The default behavior is to do that filtering at the end of the body.
    ///   If you need to handle continues before that, like in a do/while loop, then
    ///   set this to false. Ensure that you handle continues in both the scouting and
    ///   main passes.
    fn env_loop<'b, FScout, FVisit, FMakeCompletion>(
        &mut self,
        guard: Option<&'b flow_parser::ast::expression::Expression<ALoc, ALoc>>,
        scout: FScout,
        visit_guard_and_body: FVisit,
        make_completion_states: FMakeCompletion,
        auto_handle_continues: bool,
        continues: Vec<AbruptCompletion>,
    ) -> Result<(), AbruptCompletion>
    where
        FScout: FnOnce(&mut Self) -> Result<(), AbruptCompletion>,
        FVisit: FnOnce(
            &mut Self,
        ) -> Result<
            (
                Option<AbruptCompletion>,
                PartialEnvSnapshot,
                Option<PartialEnvSnapshot>,
            ),
            AbruptCompletion,
        >,
        FMakeCompletion: FnOnce(
            Option<AbruptCompletion>,
        )
            -> (Option<AbruptCompletion>, Vec<Option<AbruptCompletion>>),
    {
        self.expecting_abrupt_completions(|this| {
            // Scout the body for changed vars
            let changed_refinement_keys = this.scout_changed_refinement_keys(scout, &continues);

            // We havoc the changed vars in order to prevent loops in the EnvBuilder writes-graph,
            // which would require a fix-point analysis that would not be compatible with
            // local type inference
            this.havoc_changed_refinement_keys(&changed_refinement_keys);

            // Now we push a refinement scope and visit the guard/body. At the end, we completely
            // get rid of refinements introduced by the guard, even if they occur in a PHI node, to
            // ensure that the refinement does not escape the loop via something like
            // control flow. For example:
            // while (x != null) {
            //   if (x == 3) {
            //     x = 4;
            //   }
            // }
            // x; // Don't want x to be a PHI of x != null and x = 4.
            this.push_refinement_scope(RefinementMaps::empty());
            let (loop_completion_state, env_before_guard, env_after_guard_no_refinements) =
                visit_guard_and_body(this)?;

            let loop_completion_state = if auto_handle_continues {
                this.handle_continues(loop_completion_state.as_ref(), &continues)
            } else {
                loop_completion_state
            };
            this.pop_refinement_scope_after_loop();

            // We either enter the loop body or we don't
            if let Some(ref env) = env_after_guard_no_refinements {
                this.merge_self_env(env);
            }
            if let Some(guard_expr) = guard {
                this.post_loop_refinements(&env_before_guard, guard_expr)?;
            }

            let (hd, tl) = make_completion_states(loop_completion_state);
            let completion_state =
                this.run_to_completion(|r| r.merge_completion_states(hd.as_ref(), &tl));

            this.commit_abrupt_completion_matching(
                |c| matches!(c, AbruptCompletion::Break(None)),
                completion_state.as_ref(),
            )
        })
    }

    fn scoped_for_statement(
        &mut self,
        _loc: ALoc,
        stmt: &flow_parser::ast::statement::For<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::For {
            init,
            test,
            update,
            body,
            comments: _,
        } = stmt;
        let continues: Vec<AbruptCompletion> = std::iter::once(AbruptCompletion::Continue(None))
            .chain(self.env_state.possible_labeled_continues.dupe())
            .collect();

        let continues_for_scout = continues.clone();

        let scout = move |resolver: &mut Self| {
            if let Some(init) = init {
                resolver.for_statement_init(init)?;
            }
            if let Some(test) = test {
                resolver.expression(test)?;
            }
            let loop_completion_state = resolver.run_to_completion(|r| r.statement(body));
            let loop_completion_state =
                resolver.handle_continues(loop_completion_state.as_ref(), &continues_for_scout);
            if loop_completion_state.is_none() {
                if let Some(update) = update {
                    resolver.expression(update)?;
                }
            }
            Ok(())
        };

        let continues_for_visit = continues.clone();

        let visit_guard_and_body = move |resolver: &mut Self| {
            if let Some(init) = init {
                if let Err(ac) = resolver.for_statement_init(init) {
                    return Ok((Some(ac), resolver.env_snapshot(), None));
                }
            }
            let env_before_guard = resolver.env_snapshot();
            if let Some(test) = test {
                if let Err(ac) = resolver.expression_refinement(test) {
                    return Ok((Some(ac), env_before_guard, None));
                }
            }
            let env = resolver.env_snapshot_without_latest_refinements();
            let loop_completion_state = resolver.run_to_completion(|r| r.statement(body));
            let loop_completion_state =
                resolver.handle_continues(loop_completion_state.as_ref(), &continues_for_visit);
            if loop_completion_state.is_none() {
                if let Some(update) = update {
                    if let Err(ac) = resolver.expression(update) {
                        return Ok((Some(ac), env_before_guard, Some(env)));
                    }
                }
            }
            Ok((loop_completion_state, env_before_guard, Some(env)))
        };

        let make_completion_states =
            |loop_completion_state: Option<AbruptCompletion>| (None, vec![loop_completion_state]);

        self.env_loop(
            test.as_ref(),
            scout,
            visit_guard_and_body,
            make_completion_states,
            false,
            continues,
        )
    }

    fn for_in_or_of_left_declaration(
        &mut self,
        left: &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), AbruptCompletion> {
        let (loc, decl) = left;
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(first) = decl.declarations.first()
            && let Some(annot) = jsdoc_types.var_declarator(first.id.loc())
        {
            self.visit_jsdoc_type_annot(annot)?;
        }
        let flow_parser::ast::statement::VariableDeclaration {
            declarations,
            kind,
            comments: _,
        } = decl;
        match &**declarations {
            [declarator] => {
                use flow_parser::ast::pattern::Pattern;
                let ast::statement::variable::Declarator {
                    loc: _,
                    id,
                    init: _,
                    definite: _,
                } = declarator;
                match id {
                    Pattern::Identifier { .. } | Pattern::Object { .. } | Pattern::Array { .. } => {
                        self.pattern(Some(*kind), id)?;
                        Ok(())
                    }
                    _ => {
                        let loc = id.loc();
                        panic!("Env_invariant: unexpected AST node at {:?}", loc)
                    }
                }
            }
            _ => {
                panic!(
                    "Env_invariant: Syntactically valid for-in loops must have exactly one left declaration at {:?}",
                    loc
                )
            }
        }
    }

    fn scoped_for_in_or_of_statement<FLeft>(
        &mut self,
        traverse_left: FLeft,
        body: &flow_parser::ast::statement::Statement<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion>
    where
        FLeft: Fn(&mut Self) -> Result<(), AbruptCompletion> + Clone,
    {
        let continues: Vec<AbruptCompletion> = std::iter::once(AbruptCompletion::Continue(None))
            .chain(self.env_state.possible_labeled_continues.dupe())
            .collect();

        // You might be wondering why the lhs has to be scouted-- the LHS can be a pattern that
        // includes a default write with a variable that is written to inside the loop. It's
        // critical that we catch loops in the dependency graph with such variables, since the
        // ordering algorithm will not have a good place to ask for an annotation in that case.
        let scout = |resolver: &mut Self| {
            traverse_left(resolver)?;
            resolver.run_to_completion(|r| r.statement(body));
            Ok(())
        };

        let visit_guard_and_body = |resolver: &mut Self| {
            let env = resolver.env_snapshot();
            traverse_left(resolver)?;
            let loop_completion_state = resolver.run_to_completion(|r| r.statement(body));
            Ok((loop_completion_state, env.dupe(), Some(env)))
        };

        let make_completion_states =
            |loop_completion_state: Option<AbruptCompletion>| (None, vec![loop_completion_state]);

        self.env_loop(
            None,
            scout,
            visit_guard_and_body,
            make_completion_states,
            true,
            continues,
        )
    }

    fn scoped_for_in_statement(
        &mut self,
        _loc: ALoc,
        stmt: &flow_parser::ast::statement::ForIn<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::ForIn {
            left,
            right,
            body,
            comments: _,
        } = stmt;
        let traverse_left = |resolver: &mut Self| resolver.for_in_statement_lhs(left);
        self.push_refinement_scope(RefinementMaps::empty());
        self.expression_refinement(right)?;
        self.scoped_for_in_or_of_statement(traverse_left, body)?;
        self.pop_refinement_scope();
        Ok(())
    }

    fn scoped_for_of_statement(
        &mut self,
        _loc: ALoc,
        stmt: &flow_parser::ast::statement::ForOf<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::ForOf {
            left,
            right,
            body,
            await_: _,
            comments: _,
        } = stmt;
        self.expression(right)?;
        let traverse_left = |resolver: &mut Self| resolver.for_of_statement_lhs(left);
        self.scoped_for_in_or_of_statement(traverse_left, body)
    }

    fn switch_completeness(&mut self, loc: ALoc) {
        use flow_common::reason::VirtualReason;
        let reason = VirtualReason::new(None, loc);
        let env_val = self
            .synthetic_env_read_opt(SyntheticVar::MaybeExhaustivelyChecked)
            .expect("should be bound in every function and component body, and at the top level");
        let new_val = ssa_val::one(&mut *self.cache.borrow_mut(), reason);
        self.env_state.env.set_val(&env_val, new_val);
    }

    // **********************************************************
    //  [PRE] switch (e) { case e1: s1 ... case eN: sN } [POST] *
    // **********************************************************
    //      |                                                   *
    //      e                                                   *
    //     /                                                    *
    //    e1                                                    *
    //    | \                                                   *
    //    .  s1                                                 *
    //    |   |                                                 *
    //    ei  .                                                 *
    //    | \ |                                                 *
    //    .  si                                                 *
    //    |   |                                                 *
    //    eN  .                                                 *
    //    | \ |                                                 *
    //    |  sN                                                 *
    //     \  |                                                 *
    //       \|                                                 *
    //        |                                                 *
    // **********************************************************
    //  [PRE] e [ENV0]                                          *
    //  ENV0' = empty                                           *
    //  \forall i = 0..N-1:                                     *
    //    [ENVi] ei+1 [ENVi+1]                                  *
    //    [ENVi+1 | ENVi'] si+1 [ENVi+1']                       *
    //  POST = ENVN | ENVN'                                     *
    // **********************************************************
    fn switch_cases_with_lexical_bindings<'b>(
        &mut self,
        switch_loc: &ALoc,
        exhaustive_out: &ALoc,
        discriminant: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        cases_with_lexical_bindings: &[(
            &'b flow_parser::ast::statement::switch::Case<ALoc, ALoc>,
            BTreeMap<
                VarKey,
                (
                    flow_analysis::bindings::Kind,
                    Vec1<(ALoc, flow_analysis::bindings::Kind)>,
                ),
            >,
        )],
    ) -> Result<(), AbruptCompletion> {
        let incoming_env = self.env_snapshot();
        self.expecting_abrupt_completions(|resolver| {
            let mut case_starting_env = incoming_env.dupe();
            let mut case_completion_states: Vec<Option<AbruptCompletion>> = Vec::new();
            let mut fallthrough_env: Option<PartialEnvSnapshot> = None;
            let mut has_default = false;

            for (case, lexical_bindings) in cases_with_lexical_bindings {
                let (
                    new_case_starting_env,
                    new_completion_state,
                    new_fallthrough_env,
                    new_has_default,
                ) = resolver.env_switch_case(
                    discriminant,
                    (case_starting_env, fallthrough_env, has_default),
                    case,
                    lexical_bindings,
                )?;
                case_starting_env = new_case_starting_env;
                case_completion_states.push(new_completion_state);
                fallthrough_env = new_fallthrough_env;
                has_default = new_has_default;
            }

            resolver.reset_env(&case_starting_env);
            if !has_default {
                let discriminant_after_all_negated_refinements =
                    resolver.get_val_of_expression(discriminant);
                if let Some(discriminant_val) = discriminant_after_all_negated_refinements {
                    resolver.env_state.values.insert(
                        ReadKey::ordinary(switch_loc.dupe()),
                        ReadEntry {
                            def_loc: None,
                            value: discriminant_val,
                            val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                            name: None,
                        },
                    );
                }
            }

            match (&fallthrough_env, has_default) {
                // If the switch has a default then it is exhaustive. Thus, the post-env can be
                // determined by joining all of the breaks with the last fallthrough env. If there
                // was no fallthrough env, then the we can use empty as the base.
                (Some(env), true) => resolver.reset_env(env),
                (None, true) => resolver.reset_to_unreachable_env(),
                // If the switch wasn't exhaustive then merge with the case_starting_env as a base. If
                // the last case fell out then merge that in too.
                (Some(fallthrough), false) => {
                    resolver.switch_completeness(exhaustive_out.dupe());
                    resolver.merge_self_env(fallthrough);
                }
                (None, false) => {
                    resolver.switch_completeness(exhaustive_out.dupe());
                }
            }

            // In general, cases are non-exhaustive, but if it has a default case then it is!
            let completion_state = if has_default && !case_completion_states.is_empty() {
                // Since there is a default we know there is at least one element in this
                // list, which means calling List.hd or tail will not fail
                let mut remaining_states = case_completion_states;
                let first_state = remaining_states.remove(0);
                resolver.run_to_completion(|r| {
                    r.merge_completion_states(first_state.as_ref(), &remaining_states)
                })
            } else {
                None
            };

            resolver.commit_abrupt_completion_matching(
                |c| matches!(c, AbruptCompletion::Break(None)),
                completion_state.as_ref(),
            )
        })
    }

    fn env_switch_case(
        &mut self,
        discriminant: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        (case_starting_env, fallthrough_env, has_default): (
            PartialEnvSnapshot,
            Option<PartialEnvSnapshot>,
            bool,
        ),
        case: &flow_parser::ast::statement::switch::Case<ALoc, ALoc>,
        lexical_bindings: &BTreeMap<
            VarKey,
            (
                flow_analysis::bindings::Kind,
                Vec1<(ALoc, flow_analysis::bindings::Kind)>,
            ),
        >,
    ) -> Result<
        (
            PartialEnvSnapshot,
            Option<AbruptCompletion>,
            Option<PartialEnvSnapshot>,
            bool,
        ),
        AbruptCompletion,
    > {
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::statement::switch::Case;

        let Case {
            loc: case_loc,
            test,
            case_test_loc: _,
            consequent,
            comments: _,
        } = case;
        self.reset_env(&case_starting_env);
        // Reset discriminant
        self.push_refinement_scope(RefinementMaps::empty());
        let (has_default, latest_refinements, case_starting_env) = match test {
            None => (true, RefinementMaps::empty(), self.env_snapshot()),
            Some(test) => {
                match discriminant.deref() {
                    ExpressionInner::Member { inner, .. } => {
                        match self.get_val_of_expression(&inner.object) {
                            None => {
                                self.env_state
                                    .values
                                    .remove(&ReadKey::ordinary(case_loc.dupe()));
                            }
                            Some(refined_v) => {
                                self.env_state.values.insert(
                                    ReadKey::ordinary(case_loc.dupe()),
                                    ReadEntry {
                                        def_loc: None,
                                        value: refined_v,
                                        val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                                        name: None,
                                    },
                                );
                            }
                        }
                    }
                    _ => {}
                }

                self.expression(test)?;
                let test_loc = test.loc();
                self.eq_test(
                    true,
                    true,
                    CondContext::SwitchTest,
                    test_loc.dupe(),
                    discriminant,
                    test,
                )?;
                (
                    has_default,
                    self.peek_new_refinements(),
                    self.env_snapshot_without_latest_refinements(),
                )
            }
        };
        if let Some(ref fallthrough) = fallthrough_env {
            self.merge_self_env(fallthrough);
        }
        for (key, (kind, locs)) in lexical_bindings {
            let VarKey::Name(name) = key else {
                continue;
            };
            if self.is_excluded_ordinary_name(name) {
                continue;
            }
            use flow_analysis::bindings::Kind;
            match kind {
                Kind::Let
                | Kind::Const
                | Kind::DeclaredLet
                | Kind::DeclaredConst
                | Kind::DeclaredNamespace => {
                    let env_entry = self.env_read(name);
                    self.havoc_heap_refinements(&env_entry);
                    let (loc, _) = locs.first();
                    let loc = loc.dupe();
                    let skipped = ssa_val::declared_but_skipped(
                        &mut *self.cache.borrow_mut(),
                        name.dupe(),
                        loc,
                    );
                    self.env_state.env.set_val(&env_entry, skipped);
                }
                _ => {}
            }
        }
        let case_completion_state = self.run_to_completion(|r| {
            for stmt in consequent.iter() {
                r.statement(stmt)?;
            }
            Ok(())
        });
        let fallthrough_env = match &case_completion_state {
            None => Some(self.env_snapshot()),
            Some(_) => None,
        };
        self.pop_refinement_scope();
        self.reset_env(&case_starting_env);
        let negated_refinements = self.negate_refinements(&latest_refinements);
        self.push_refinement_scope(negated_refinements);
        let case_starting_env = self.env_snapshot();
        self.pop_refinement_scope();

        Ok((
            case_starting_env,
            case_completion_state,
            fallthrough_env,
            has_default,
        ))
    }

    fn this_binding_function_id_opt(
        &mut self,
        fun_loc: ALoc,
        has_this_annot: bool,
        id: Option<&flow_parser::ast::Identifier<ALoc, ALoc>>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;

        if let Some(id) = id {
            self.function_identifier(id)?;
        }

        let function_write_loc = match id {
            Some(id) => id.loc.dupe(),
            None => {
                let reason = VirtualReason::new(None, fun_loc.dupe());
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, fun_loc.dupe()),
                    env_api::EnvEntry::AssigningWrite(reason),
                );
                fun_loc.dupe()
            }
        };

        let function_write_key = env_api::EnvKey::new(
            env_api::DefLocType::OrdinaryNameLoc,
            function_write_loc.dupe(),
        );
        if self.is_assigning_write(&function_write_key) && !has_this_annot {
            let reason = VirtualReason::new(None, fun_loc.dupe());
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::FunctionThisLoc, fun_loc),
                env_api::EnvEntry::AssigningWrite(reason),
            );
        }

        Ok(())
    }

    fn visit_function_or_component_param_pattern(
        &mut self,
        is_rest: bool,
        ploc: ALoc,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;
        use flow_parser::ast::pattern::Pattern;

        let reason = match pattern {
            Pattern::Identifier { inner, .. } => {
                if is_rest {
                    VirtualReason::new(None, ploc.dupe())
                } else {
                    VirtualReason::new(
                        VirtualReasonDesc::RIdentifier(inner.name.name.dupe()),
                        ploc.dupe(),
                    )
                }
            }
            _ => VirtualReason::new(None, ploc.dupe()),
        };
        self.env_state.write_entries.insert(
            env_api::EnvKey::new(env_api::DefLocType::FunctionParamLoc, ploc),
            env_api::EnvEntry::AssigningWrite(reason),
        );
    }

    fn component_body_with_params(
        &mut self,
        _component_loc: &ALoc,
        body: &(ALoc, flow_parser::ast::statement::Block<ALoc, ALoc>),
        params: &flow_parser::ast::statement::component_params::Params<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let f = |resolver: &mut Self| -> Result<(), AbruptCompletion> {
            let env = resolver.env_snapshot();
            resolver.run(
                |r| {
                    let saved_type_guard_name = r.env_state.type_guard_name.take();
                    let completion_state = r.run_to_completion(|r2| {
                        let loc = body.0.dupe();

                        let bindings = Bindings::singleton(flow_analysis::bindings::Entry {
                            loc: loc.dupe(),
                            key: VarKey::Synthetic(SyntheticVar::MaybeExhaustivelyChecked),
                            kind: BindingsKind::Internal,
                        });
                        r2.with_no_implicit_arguments(|r2| {
                            r2.with_scoped_bindings(
                                ThisSuperBindingEnv::FunctionEnv,
                                &bindings,
                                |r3| {
                                    r3.cx.add_exhaustive_check(loc.dupe(), (vec![], false));
                                    scope_builder::component_body_with_params(
                                        r3,
                                        r3.enable_enums,
                                        true,
                                        body,
                                        params,
                                    )?;

                                    if let Some(env_val) = r3.synthetic_env_read_opt(
                                        SyntheticVar::MaybeExhaustivelyChecked,
                                    ) {
                                        let val = r3.env_state.env.val(&env_val);
                                        let mut cache = HashMap::new();
                                        let simplified = ssa_val::simplify(
                                            &mut cache,
                                            None,
                                            ssa_val::ValBindingKind::InternalBinding,
                                            None,
                                            &val,
                                        );
                                        let mut locs: Vec<ALoc> = Vec::new();
                                        let mut uninitialized = false;
                                        for write_loc in simplified.write_locs.iter() {
                                            match write_loc {
                                                env_api::WriteLoc::Uninitialized { .. } => {
                                                    uninitialized = true
                                                }
                                                env_api::WriteLoc::Write(r) => {
                                                    locs.push(r.loc().dupe())
                                                }
                                                _ => {
                                                    panic!(
                                                        "Env invariant: Unexpected env state for maybe_exhaustively_checked at {:?}",
                                                        loc
                                                    );
                                                }
                                            }
                                        }
                                        r3.cx.add_exhaustive_check(loc, (locs, uninitialized));
                                    }

                                    Ok(())
                                },
                            )
                        })
                    });
                    r.env_state.type_guard_name = saved_type_guard_name;

                    r.commit_abrupt_completion_matching(
                        |c| matches!(c, AbruptCompletion::Return | AbruptCompletion::Throw),
                        completion_state.as_ref(),
                    )
                },
                |r| {
                    r.reset_env(&env);
                    Ok(())
                },
            )
        };

        self.under_uninitialized_env(|resolver| resolver.expecting_abrupt_completions(f))
    }

    fn visit_non_arrow_function_sig_and_body(
        &mut self,
        is_arrow_this: bool,
        hoist_tparams: bool,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let generator_return_loc = match (func.generator, &func.return_) {
            (false, _) => None,
            (
                true,
                ast::function::ReturnAnnot::Available(ast::types::Annotation { loc, .. })
                | ast::function::ReturnAnnot::Missing(loc)
                | ast::function::ReturnAnnot::TypeGuard(ast::types::TypeGuardAnnotation {
                    loc, ..
                }),
            ) => Some(loc),
        };
        self.with_function_arguments(func.sig_loc.dupe(), |this| {
            scope_builder::scoped_type_params(
                this,
                true,
                func.tparams.as_ref(),
                hoist_tparams,
                &|this2, f| this2.hoist_annotations(|this3| f(this3)),
                &|this2| {
                    this2.lambda(
                        is_arrow_this,
                        loc,
                        generator_return_loc,
                        &func.params,
                        &func.return_,
                        func.predicate.as_ref(),
                        &func.body,
                    )
                },
            )
        })
    }

    // Helper for function expressions - adapted from scope_builder
    fn function_expression_without_name(
        &mut self,
        is_arrow: bool,
        loc: &ALoc,
        expr: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::function_expression_without_name(
            self,
            self.enable_enums,
            true,
            is_arrow,
            loc,
            expr,
            &|this, f| this.hoist_annotations(|this_inner| f(this_inner)),
            |this, fun_loc, has_this_annot, id| {
                this.this_binding_function_id_opt(fun_loc.dupe(), has_this_annot, id)
            },
            |this,
             _enable_enums,
             _with_types,
             is_arrow,
             fun_loc,
             generator_return_loc,
             params,
             return_,
             predicate,
             body| {
                this.lambda(
                    is_arrow,
                    fun_loc,
                    generator_return_loc,
                    params,
                    return_,
                    predicate,
                    body,
                )
            },
        )
    }

    fn non_arrow_function_expression(
        &mut self,
        is_arrow_this: bool,
        loc: &ALoc,
        expr: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let bindings = match &expr.id {
            Some(name) => Bindings::singleton(flow_analysis::bindings::Entry {
                loc: name.loc.dupe(),
                key: VarKey::Name(name.name.dupe()),
                kind: BindingsKind::Function,
            }),
            None => Bindings::empty(),
        };
        self.with_bindings(true, loc.dupe(), bindings, |this| {
            if is_arrow_this {
                if let Some(id) = &expr.id {
                    this.function_identifier(id)?;
                }
            } else {
                this.this_binding_function_id_opt(
                    loc.dupe(),
                    expr.params.this_.is_some(),
                    expr.id.as_ref(),
                )?;
            }
            this.visit_non_arrow_function_sig_and_body(is_arrow_this, false, loc, expr)
        })
    }

    fn class_impl(
        &mut self,
        loc: &ALoc,
        cls: &flow_parser::ast::class::Class<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let mut modified_cls;
        let cls = if cls.implements.is_none()
            && let Some(impls) = self.jsdoc_types.class_implements(loc)
        {
            modified_cls = cls.clone();
            modified_cls.implements = Some(impls.clone());
            &modified_cls
        } else {
            cls
        };
        self.with_class_type_params(cls.tparams.as_ref(), |this| {
            scope_builder::class_(this, true, loc, cls, |v, class_loc, id| {
                v.class_identifier_opt(class_loc, id)
            })
        })
    }

    fn with_class_type_params<T>(
        &mut self,
        tparams: Option<&flow_parser::ast::types::TypeParams<ALoc, ALoc>>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let class_type_params = tparams
            .iter()
            .flat_map(|tparams| tparams.params.iter())
            .map(|tparam| tparam.name.loc.dupe())
            .collect();
        let enclosing = std::mem::replace(&mut self.env_state.class_type_params, class_type_params);
        let result = f(self);
        self.env_state.class_type_params = enclosing;
        result
    }

    /// Visits the elements of a class body in order. Field initializers run in that order, so
    /// before each field, notes the fields whose initializers will not have run when its own does.
    /// Optional fields are left out, since reading `undefined` from one is expected, as in
    /// TypeScript.
    fn class_elements(
        &mut self,
        elements: &[&flow_parser::ast::class::BodyElement<ALoc, ALoc>],
    ) -> Result<(), AbruptCompletion> {
        let fields: Vec<((FlowSmolStr, bool), bool)> = if self.strict_property_initialization {
            elements
                .iter()
                .filter_map(|element| {
                    field_name(element).map(|name| (name, is_optional_field(element)))
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut uninitialized = fields.as_slice();
        for element in elements {
            if self.strict_property_initialization && field_name(element).is_some() {
                self.env_state.field_initializer = FieldInitializer::Pending(Rc::new(
                    uninitialized
                        .iter()
                        .filter(|(_, optional)| !optional)
                        .map(|((name, private_), _)| (name.dupe(), *private_))
                        .collect(),
                ));
                uninitialized = &uninitialized[1..];
            }
            self.class_element(element)?;
            self.env_state.field_initializer = FieldInitializer::None;
        }
        Ok(())
    }

    /// Visit a static member of the innermost class, which cannot reference the type parameters
    /// of that class.
    fn in_static_member<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let enclosing = self.env_state.static_hidden_type_params.dupe();
        self.env_state.static_hidden_type_params = enclosing
            .dupe()
            .union(self.env_state.class_type_params.dupe());
        let result = f(self);
        self.env_state.static_hidden_type_params = enclosing;
        result
    }

    fn lambda(
        &mut self,
        is_arrow: bool,
        fun_loc: &ALoc,
        generator_return_loc: Option<&ALoc>,
        params: &flow_parser::ast::function::Params<ALoc, ALoc>,
        return_: &flow_parser::ast::function::ReturnAnnot<ALoc, ALoc>,
        predicate: Option<&flow_parser::ast::types::Predicate<ALoc, ALoc>>,
        body: &flow_parser::ast::function::Body<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let f = |resolver: &mut Self| -> Result<(), AbruptCompletion> {
            let env = resolver.env_snapshot();
            resolver.run(
                |r| {
                    // If this is a type guard function type_guard_name will be set in
                    // type_guard_annotation. Otherwise it must not refer to the guard of
                    // an enclosing function.
                    let saved_type_guard_name = r.env_state.type_guard_name.take();
                    let field_inits = r
                        .env_state
                        .class_field_inits
                        .as_ref()
                        .filter(|(constructor_loc, _)| constructor_loc == fun_loc)
                        .map(|(_, field_inits)| field_inits.dupe());
                    let saved_in_constructor =
                        std::mem::replace(&mut r.env_state.in_constructor, field_inits.is_some());
                    let saved_field_initializer = std::mem::take(&mut r.env_state.field_initializer);
                    let (jsdoc_this_loc, jsdoc_tg, jsdoc_has_return) =
                        match r.pending_jsdoc_func.take() {
                            Some(p) => (p.this_loc, p.type_guard, p.has_return),
                            None => (None, None, false),
                        };
                    let jsdoc_has_available_return = jsdoc_has_return && jsdoc_tg.is_none();
                    let saved_yields_read_generator_next = std::mem::replace(
                        &mut r.env_state.yields_read_generator_next,
                        matches!(return_, flow_parser::ast::function::ReturnAnnot::Available(_))
                            || jsdoc_has_available_return,
                    );
                    let saved_inferred_candidate = r.env_state.inferred_type_guard_candidate.dupe();
                    r.env_state.inferred_type_guard_candidate = if jsdoc_has_return {
                        None
                    } else {
                        flow_parser::ast_utils::get_inferred_type_guard_candidate(
                            params, body, return_,
                        )
                        .map(|(loc, name)| (loc.dupe(), FlowSmolStr::from(name)))
                    };
                    let completion_state = r.run_to_completion(|r2| {
                        let body_loc = match body {
                            flow_parser::ast::function::Body::BodyBlock((loc, _)) => loc.dupe(),
                            flow_parser::ast::function::Body::BodyExpression(expr) => expr.loc().dupe(),
                        };
                        let mut bindings = Bindings::singleton(flow_analysis::bindings::Entry {
                            loc: body_loc.dupe(),
                            key: VarKey::Synthetic(SyntheticVar::MaybeExhaustivelyChecked),
                            kind: BindingsKind::Internal,
                        });
                        if let Some(field_inits) = &field_inits {
                            bindings.push(field_inits.as_ref().clone());
                        }

                        if !is_arrow {
                            match params
                                .this_
                                .as_ref()
                                .map(|tp| tp.loc.dupe())
                                .or(jsdoc_this_loc)
                            {
                                Some(this_loc) => {
                                    r2.env_state.write_entries.insert(
                                        env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, this_loc.dupe()),
                                        env_api::EnvEntry::AssigningWrite(
                                            flow_common::reason::VirtualReason::new(
                                                None,
                                                this_loc.dupe(),
                                            ),
                                        ),
                                    );
                                    bindings.add(flow_analysis::bindings::Entry {
                                        loc: this_loc,
                                        key: VarKey::Name(FlowSmolStr::new_inline("this")),
                                        kind: BindingsKind::ThisAnnot,
                                    });
                                }
                                None => {
                                    bindings.add(flow_analysis::bindings::Entry {
                                        loc: fun_loc.dupe(),
                                        key: VarKey::Name(FlowSmolStr::new_inline("this")),
                                        kind: BindingsKind::Const,
                                    });
                                }
                            }
                        }
                        if let Some(return_loc) = generator_return_loc {
                            bindings.add(flow_analysis::bindings::Entry {
                                loc: return_loc.dupe(),
                                key: VarKey::Synthetic(SyntheticVar::GeneratorNext),
                                kind: BindingsKind::Internal,
                            });
                        }
                        r2.with_scoped_bindings(ThisSuperBindingEnv::FunctionEnv, &bindings, |r3| {
                            r3.cx.add_exhaustive_check(body_loc.dupe(), (vec![], false));
                            let prev_active_tg = std::mem::replace(
                                &mut r3.active_jsdoc_type_guard,
                                jsdoc_tg.map(|(loc, name, is_assertion)| {
                                    (body_loc.dupe(), loc, name, is_assertion)
                                }),
                            );
                            let body_completion = scope_builder::lambda(
                                r3,
                                r3.enable_enums,
                                true,
                                is_arrow,
                                fun_loc,
                                generator_return_loc,
                                params,
                                return_,
                                predicate,
                                body,
                            );
                            r3.active_jsdoc_type_guard = prev_active_tg;
                            if let Some(field_inits) = &field_inits {
                                r3.record_field_init_exits(field_inits);
                            }
                            body_completion?;
                            if let Some(env_val) = r3.synthetic_env_read_opt(SyntheticVar::MaybeExhaustivelyChecked) {
                                let val = r3.env_state.env.val(&env_val);
                                let mut cache = HashMap::new();
                                let simplified = ssa_val::simplify(&mut cache, None, ssa_val::ValBindingKind::InternalBinding, None, &val);
                                let mut locs: Vec<ALoc> = Vec::new();
                                let mut uninitialized = false;
                                for write_loc in simplified.write_locs.iter() {
                                    match write_loc {
                                        env_api::WriteLoc::Uninitialized { .. } => uninitialized = true,
                                        env_api::WriteLoc::Write(r) => locs.push(r.loc().dupe()),
                                        _ => {
                                            panic!(
                                                "Env invariant: Unexpected env state for maybe_exhaustively_checked at {:?}",
                                                body_loc
                                            );
                                        }
                                    }
                                }
                                r3.cx.add_exhaustive_check(body_loc, (locs, uninitialized));
                            }

                            Ok(())
                        })
                    });
                    r.env_state.type_guard_name = saved_type_guard_name;
                    r.env_state.inferred_type_guard_candidate = saved_inferred_candidate;
                    r.env_state.in_constructor = saved_in_constructor;
                    r.env_state.field_initializer = saved_field_initializer;
                    r.env_state.yields_read_generator_next = saved_yields_read_generator_next;
                    r.commit_abrupt_completion_matching(
                        |c| matches!(c, AbruptCompletion::Return | AbruptCompletion::Throw),
                        completion_state.as_ref(),
                    )
                },
                |r| {
                    r.reset_env(&env);
                    Ok(())
                },
            )
        };
        self.under_uninitialized_env(|resolver| resolver.expecting_abrupt_completions(f))
    }

    fn check_class_name(&mut self, name_loc: ALoc, name: &FlowSmolStr) {
        use std::str::FromStr;

        use flow_typing_errors::error_message::BindingError;
        use flow_typing_errors::intermediate_error_types::IncorrectType;
        if let Ok(keyword) = IncorrectType::from_str(name.as_str()) {
            if keyword.is_type_reserved() {
                Fl::add_output(
                    self.cx,
                    ErrorMessage::EBindingError(Box::new((
                        BindingError::EReservedKeyword { keyword },
                        name_loc.dupe(),
                        flow_common::reason::Name::new(name.dupe()),
                        name_loc,
                    ))),
                );
            }
        }
    }

    fn class_identifier_opt(
        &mut self,
        class_loc: &ALoc,
        id: Option<&flow_parser::ast::Identifier<ALoc, ALoc>>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let (class_write_loc, class_self_reason) = match id {
            Some(identifier) => {
                // Process `class <name> {}`
                let name_loc = identifier.loc.dupe();
                let name = &identifier.name;
                self.check_class_name(name_loc.dupe(), name);
                self.bind_pattern_identifier_customized(
                    PatternWriteKind::ClassBinding,
                    name_loc.dupe(),
                    name,
                    ssa_val::one,
                );
                ast_visitor::identifier_default(self, identifier)?;

                let reason =
                    VirtualReason::new(VirtualReasonDesc::RType(name.dupe()), name_loc.dupe());
                (name_loc, reason)
            }
            None => {
                // Process annonymous class
                let reason = VirtualReason::new(
                    VirtualReasonDesc::RType(FlowSmolStr::new_inline("<<anonymous class>>")),
                    class_loc.dupe(),
                );
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, class_loc.dupe()),
                    EnvEntry::AssigningWrite(reason.dupe()),
                );
                (class_loc.dupe(), reason)
            }
        };
        if self.is_assigning_write(&env_api::EnvKey::ordinary(class_write_loc.dupe())) {
            let self_write = EnvEntry::AssigningWrite(class_self_reason);
            let this_write = EnvEntry::AssigningWrite(VirtualReason::new(None, class_loc.dupe()));
            let super_write = EnvEntry::AssigningWrite(VirtualReason::new(None, class_loc.dupe()));

            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassSelfLoc, class_loc.dupe()),
                self_write,
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassInstanceThisLoc, class_loc.dupe()),
                this_write.dupe(),
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassInstanceSuperLoc, class_loc.dupe()),
                super_write.dupe(),
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassStaticThisLoc, class_loc.dupe()),
                this_write,
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassStaticSuperLoc, class_loc.dupe()),
                super_write,
            );
        }
        Ok(())
    }

    fn add_sentinel_check_writes(
        &mut self,
        checks: std::collections::BTreeMap<FlowSmolStr, flow_common::hint::SentinelRefinement>,
    ) {
        use flow_common::hint::SentinelRefinement;

        for (_, check) in checks {
            if let SentinelRefinement::Member(reason) = check {
                let loc = reason.loc().dupe();
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, loc),
                    env_api::EnvEntry::AssigningWrite(reason),
                );
            }
        }
    }

    fn non_this_binding_function(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.non_arrow_function_expression(true, loc, func)
    }

    // A method with a `this` parameter binds `this` like a function expression, but its value
    // belongs to the class def, so unlike a function expression it records no write of its own.
    fn this_binding_method(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.visit_non_arrow_function_sig_and_body(false, false, loc, func)
    }

    fn delete(&mut self, loc: ALoc, argument: &Expression<ALoc, ALoc>) {
        use flow_common::reason::mk_reason;

        let undefined_reason = mk_reason(None, loc.dupe());
        let undefined = flow_env_builder::ssa_val::undefined(
            &mut *self.cache.borrow_mut(),
            undefined_reason.dupe(),
        );
        match argument.deref() {
            ExpressionInner::Identifier { loc: id_loc, inner }
                if !self.is_excluded_ordinary_name(&inner.name) =>
            {
                let env_val = self.env_read(&inner.name);
                let stored_binding_kind = env_val.kind;
                let def_loc = env_val.def_loc.dupe();
                let val_snapshot = self.env_state.env.val(&env_val);
                match error_for_assignment_kind(
                    &inner.name,
                    id_loc.dupe(),
                    def_loc,
                    stored_binding_kind,
                    PatternWriteKind::AssignmentWrite,
                    &val_snapshot,
                    self.enable_const_params,
                ) {
                    None => {
                        self.env_state.env.set_val(&env_val, undefined);
                    }
                    Some(err) => {
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(
                                env_api::DefLocType::OrdinaryNameLoc,
                                argument.loc().dupe(),
                            ),
                            env_api::EnvEntry::NonAssigningWrite,
                        );
                        Fl::add_output(self.cx, err);
                    }
                }
            }
            ExpressionInner::Member { inner: member, .. } => {
                self.assign_member(true, member, loc.dupe(), loc, undefined, undefined_reason);
            }
            _ => {}
        }
    }

    // When the refinement scope we push is non-empty we want to make sure that the variables
    // that scope refines are given their new refinement writes in the environment
    fn push_refinement_scope(&mut self, new_latest_refinements: RefinementMaps) {
        let RefinementMaps {
            ref applied,
            ref changeset,
            total: _,
        } = new_latest_refinements;
        let applied = applied.dupe();
        let changeset = changeset.dupe();
        self.env_state
            .latest_refinements
            .push(new_latest_refinements);
        for (ssa_id, (lookup, refinement_id)) in &applied {
            let ssa_id = *ssa_id;
            let refinement_id = *refinement_id;
            let refine_val = |this: &mut Self, v: Val<ALoc>| {
                if ssa_val::base_id_of_val(&v) == ssa_id {
                    ssa_val::refinement(&mut this.cache.borrow_mut(), refinement_id.0, v)
                } else {
                    v
                }
            };
            let create_val_for_heap = changeset
                .0
                .get(lookup)
                .duped()
                .map(|v| move |_: &mut Self| v);
            self.map_val_with_lookup(lookup, create_val_for_heap, refine_val);
        }
    }

    // See pop_refinement_scope. The only difference here is that we unrefine values deeply
    // instead of just at the top level. The reason for this is that intermediate control-flow
    // can introduce refinement writes into phi nodes, and we don't want those refinements to
    // escape the scope of the loop. You may find it instructive to change the calls to
    // just pop_refinement_scope to see the behavioral differences.
    fn pop_refinement_scope_after_loop(&mut self) {
        let RefinementMaps {
            applied,
            changeset: _,
            total: _,
        } = self.env_state.latest_refinements.last().unwrap().dupe();
        self.env_state.latest_refinements.pop();
        for (lookup, refinement_id) in applied.values() {
            let refinement_id = *refinement_id;
            let unrefine_deeply = |this: &mut Self, x: Val<ALoc>| {
                ssa_val::unrefine_deeply(&mut this.cache.borrow_mut(), refinement_id.0, x)
            };
            self.map_val_with_lookup(lookup, None::<fn(&mut Self) -> Val<ALoc>>, unrefine_deeply);
        }
    }

    // Invariant refinement scopes can be popped, but the refinement should continue living on.
    // To model that, we pop the refinement scope but do not unrefine the refinements. The
    // refinements live on in the Refinement writes in the env.
    fn pop_refinement_scope_without_unrefining(&mut self) {
        self.env_state.latest_refinements.pop();
    }

    /// Run `f` under a fresh refinement scope, popped without unrefining so
    /// statement-level facts live on in the env.
    fn with_persistent_refinement_scope<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.push_refinement_scope(empty_refinements());
        let result = f(self);
        self.pop_refinement_scope_without_unrefining();
        result
    }

    // When a refinement scope ends, we need to undo the refinement applied to the
    // variables mentioned in the latest_refinements head. Some of these values may no
    // longer be the refined value, in which case Val.unrefine will be a no-op. Otherwise,
    // the Refinement Val.t is replaced with the original Val.t that was being refined, with
    // the same original ssa_id. That means that if for some reason you needed to push the refinement
    // scope again that you would re-refine the unrefined variables, which is desirable in cases
    // where we juggle refinement scopes like we do for nullish coalescing
    fn pop_refinement_scope(&mut self) {
        let Some(refinement_maps) = self.env_state.latest_refinements.pop() else {
            return;
        };
        let applied = refinement_maps.applied;

        for (_, (lookup, refinement_id)) in applied.iter() {
            let refinement_id = *refinement_id;
            self.map_val_with_lookup(lookup, None::<fn(&mut Self) -> Val<ALoc>>, |_, v| {
                ssa_val::unrefine(refinement_id.0, v)
            });
        }
    }

    fn peek_new_refinements(&self) -> RefinementMaps {
        self.env_state
            .latest_refinements
            .last()
            .duped()
            .unwrap_or_else(RefinementMaps::empty)
    }

    fn negate_refinements(&mut self, maps: &RefinementMaps) -> RefinementMaps {
        match &maps.total {
            None => RefinementMaps::empty(),
            Some(total) => {
                let negated = RefinementProp::not(total.dupe());
                let (applied, changeset) = self.normalize_total_refinements(&negated);
                RefinementMaps {
                    applied,
                    changeset: Changeset(changeset),
                    total: Some(negated),
                }
            }
        }
    }

    fn negate_new_refinements(&mut self) {
        let Some(head) = self.env_state.latest_refinements.last().duped() else {
            return;
        };
        let new_latest_refinements = self.negate_refinements(&head);
        self.pop_refinement_scope();
        self.push_refinement_scope(new_latest_refinements);
    }

    fn merge_self_refinement_scope(&mut self, other: &RefinementMaps) {
        let RefinementMaps {
            applied: _,
            changeset: _,
            total,
        } = other;
        let RefinementMaps {
            applied: _,
            changeset: _,
            total: head_total,
        } = self.env_state.latest_refinements.last().unwrap().dupe();
        let merged = conj_total(head_total, total.dupe());
        let (applied, changeset) = match &merged {
            Some(m) => self.normalize_total_refinements(m),
            None => (FlowRedBlackTreeMap::new(), LookupMap::new()),
        };
        let refis = RefinementMaps {
            applied,
            changeset: Changeset(changeset),
            total: merged,
        };
        self.pop_refinement_scope();
        self.push_refinement_scope(refis);
    }

    fn normalize_total_refinements(
        &mut self,
        total: &RefinementProp,
    ) -> (AppliedRefinementMap, LookupMap) {
        fn nnf(total: &RefinementProp) -> RefinementProp {
            match &**total {
                RefinementPropInner::Not(inner) => match &**inner {
                    RefinementPropInner::And(t1, t2) => RefinementProp::or(
                        nnf(&RefinementProp::not(t1.dupe())),
                        nnf(&RefinementProp::not(t2.dupe())),
                    ),
                    RefinementPropInner::Or(t1, t2) => RefinementProp::and(
                        nnf(&RefinementProp::not(t1.dupe())),
                        nnf(&RefinementProp::not(t2.dupe())),
                    ),
                    RefinementPropInner::Not(t) => nnf(t),
                    RefinementPropInner::Refinements { .. } => total.dupe(),
                },
                RefinementPropInner::And(t1, t2) => RefinementProp::and(nnf(t1), nnf(t2)),
                RefinementPropInner::Or(t1, t2) => RefinementProp::or(nnf(t1), nnf(t2)),
                RefinementPropInner::Refinements { .. } => total.dupe(),
            }
        }
        fn recur<'a, Cx: Context, Fl: Flow<Cx = Cx>>(
            resolver: &mut NameResolver<'a, Cx, Fl>,
            total: &RefinementProp,
        ) -> (AppliedRefinementMap, LookupMap) {
            match &**total {
                RefinementPropInner::Refinements {
                    applied: r,
                    changeset: c,
                } => (r.dupe(), c.dupe()),
                RefinementPropInner::Not(inner)
                    if matches!(&**inner, RefinementPropInner::Refinements { .. }) =>
                {
                    let RefinementPropInner::Refinements {
                        applied: r,
                        changeset: c,
                    } = &**inner
                    else {
                        unreachable!()
                    };
                    let negated_r: AppliedRefinementMap = r
                        .iter()
                        .map(|(ssa_id, (lookup, refinement_id))| {
                            let new_refinement_id = resolver.new_id();
                            resolver.env_state.refinement_heap.borrow_mut().insert(
                                RefinementId(new_refinement_id),
                                RefinementChain::Not(refinement_id.0),
                            );
                            (*ssa_id, (lookup.dupe(), RefinementId(new_refinement_id)))
                        })
                        .collect();
                    (negated_r, c.dupe())
                }
                RefinementPropInner::Not(_) => {
                    panic!("Env_invariant: Impossible - Negations not resolved")
                }
                RefinementPropInner::And(t1, t2) => {
                    let (r1, c1) = recur(resolver, t1);
                    let (r2, c2) = recur(resolver, t2);
                    let mut r = r1;
                    for (ssa_id, (lookup2, rid2)) in r2.iter() {
                        let lookup1_opt = r.get(ssa_id).cloned();
                        if let Some((lookup1, rid1)) = lookup1_opt {
                            if lookup1 == *lookup2 {
                                let new_refinement_id = resolver.new_id();
                                resolver.env_state.refinement_heap.borrow_mut().insert(
                                    RefinementId(new_refinement_id),
                                    RefinementChain::And(rid1.0, rid2.0),
                                );
                                r.insert(*ssa_id, (lookup1, RefinementId(new_refinement_id)));
                            } else {
                                r.remove(ssa_id);
                            }
                        } else {
                            r.insert(*ssa_id, (lookup2.dupe(), *rid2));
                        }
                    }
                    let c = union_changesets(c1, c2);
                    (r, c)
                }
                RefinementPropInner::Or(t1, t2) => {
                    let (r1, c1) = recur(resolver, t1);
                    let (r2, c2) = recur(resolver, t2);
                    let mut r = FlowRedBlackTreeMap::new();
                    for (ssa_id, (lookup1, rid1)) in r1.iter() {
                        if let Some((lookup2, rid2)) = r2.get(ssa_id) {
                            if lookup1 == lookup2 {
                                let new_refinement_id = resolver.new_id();
                                resolver.env_state.refinement_heap.borrow_mut().insert(
                                    RefinementId(new_refinement_id),
                                    RefinementChain::Or(rid1.0, rid2.0),
                                );
                                r.insert(
                                    *ssa_id,
                                    (lookup1.dupe(), RefinementId(new_refinement_id)),
                                );
                            }
                        }
                    }
                    let c = union_changesets(c1, c2);
                    (r, c)
                }
            }
        }
        let nnf_result = nnf(total);
        recur(self, &nnf_result)
    }

    fn commit_refinement(&mut self, refinements: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>) {
        let Some(head) = self.env_state.latest_refinements.last().cloned() else {
            return;
        };
        let RefinementMaps {
            applied,
            changeset: old_changeset,
            total,
        } = head;

        let (applied, changeset, map) = refinements.into_iter().fold(
            (applied, BTreeMap::new(), BTreeMap::new()),
            |(mut applied, mut changeset, mut map), (key, (loc, refinement))| {
                // Prevent refinement on undeclared const/let.
                let should_not_refine = if key.projections.is_empty() {
                    if let Some(env_val) = self.env_read_opt(&key.base) {
                        matches!(
                            env_val.kind,
                            BindingsKind::Const
                                | BindingsKind::Let
                                | BindingsKind::DeclaredConst
                                | BindingsKind::DeclaredNamespace
                                | BindingsKind::DeclaredLet
                        ) && ssa_val::is_undeclared_or_skipped(&self.env_state.env.val(&env_val))
                            && env_val.def_loc.is_some()
                    } else {
                        false
                    }
                } else {
                    false
                };

                if should_not_refine || self.env_state.untracked_member_writes.contains(&loc) {
                    return (applied, changeset, map);
                }

                let add_refinements = |resolver: &mut Self, v: Val<ALoc>| {
                    let ssa_id = ssa_val::base_id_of_val(&v);
                    let refinement_id = resolver.new_id();
                    resolver.env_state.refinement_heap.borrow_mut().insert(
                        RefinementId(refinement_id),
                        RefinementChain::Base(refinement.dupe()),
                    );
                    let latest_refinement_opt = applied.get(&ssa_id).cloned();
                    let (final_refinement_id, unrefined_v) = match latest_refinement_opt {
                        Some((_, existing_refinement_id)) => {
                            let unrefined_v = ssa_val::unrefine(existing_refinement_id.0, v.dupe());
                            let new_refinement_id = resolver.new_id();
                            let new_chain =
                                RefinementChain::And(existing_refinement_id.0, refinement_id);
                            resolver
                                .env_state
                                .refinement_heap
                                .borrow_mut()
                                .insert(RefinementId(new_refinement_id), new_chain);
                            (new_refinement_id, unrefined_v)
                        }
                        None => (refinement_id, v),
                    };
                    (
                        (ssa_id, refinement_id, final_refinement_id),
                        ssa_val::refinement(
                            &mut *resolver.cache.borrow_mut(),
                            final_refinement_id,
                            unrefined_v,
                        ),
                    )
                };

                let key_for_heap = key.dupe();
                let loc_for_heap = loc.dupe();
                let result = self.map_val_with_lookup_result(
                    &key,
                    Some(|resolver: &mut Self| {
                        use flow_common::reason::mk_reason;
                        // A call between the read and the refinement, as in `f(x.y)`,
                        // invalidates the entry: refine the value that was read.
                        if let Some(read) = resolver
                            .env_state
                            .values
                            .get(&ReadKey::ordinary(loc_for_heap.dupe()))
                        {
                            return read.value.dupe();
                        }
                        let refi_key = refinement_key::RefinementKey {
                            lookup: key_for_heap.dupe(),
                            loc: loc_for_heap.dupe(),
                        };
                        let reason = mk_reason(refi_key.reason_desc(), loc_for_heap.dupe());
                        resolver.env_state.write_entries.insert(
                            env_api::EnvKey::new(
                                env_api::DefLocType::OrdinaryNameLoc,
                                loc_for_heap.dupe(),
                            ),
                            env_api::EnvEntry::AssigningWrite(reason),
                        );
                        ssa_val::projection(&mut *resolver.cache.borrow_mut(), loc_for_heap.dupe())
                    }),
                    add_refinements,
                );

                match result {
                    Some(((ssa_id, base_refinement_id, final_refinement_id), change)) => {
                        applied.insert(ssa_id, (key.dupe(), RefinementId(final_refinement_id)));
                        if let Some(change) = change {
                            changeset.insert(key.dupe(), change);
                        }
                        map.insert(ssa_id, (key, RefinementId(base_refinement_id)));
                        (applied, changeset, map)
                    }
                    None => (applied, changeset, map),
                }
            },
        );

        let merged_changeset: LookupMap = {
            let mut merged: LookupMap = changeset
                .iter()
                .map(|(k, v)| (k.dupe(), v.dupe()))
                .collect();
            for (k, v) in old_changeset {
                if !merged.contains_key(&k) {
                    merged.insert(k, v);
                }
            }
            merged
        };
        let changeset_for_prop: LookupMap = changeset.into_iter().collect();
        let map_for_prop: AppliedRefinementMap = map.into_iter().collect();
        let new_total = conj_total(
            total,
            Some(RefinementProp::refinements(
                map_for_prop,
                changeset_for_prop,
            )),
        );
        if let Some(latest) = self.env_state.latest_refinements.last_mut() {
            latest.applied = applied;
            latest.changeset = Changeset(merged_changeset);
            latest.total = new_total;
        }
    }

    fn add_single_refinement(
        &mut self,
        key: &refinement_key::RefinementKey<ALoc>,
        refining_locs: FlowOrdSet<ALoc>,
        refi_kind: env_api::RefinementKind<ALoc>,
    ) {
        let refis = self.start_refinement(key, refining_locs, refi_kind);
        self.commit_refinement(refis);
    }

    /// Runs `f` with read recording disabled: writes and havoc still apply,
    /// but reads keep the entries recorded by the first traversal instead
    /// of being re-recorded in the current (possibly refined) env. Used
    /// when replaying assertion-call arguments for invalidation effects.
    fn with_skip_read_recording<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let was_skipping = std::mem::replace(&mut self.env_state.skip_read_recording, true);
        let result = f(self);
        self.env_state.skip_read_recording = was_skipping;
        result
    }

    fn add_assertion_call_refinement(
        &mut self,
        loc: &ALoc,
        call: &flow_parser::ast::expression::Call<ALoc, ALoc>,
        assertion: AssertionInfo,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::ExpressionOrSpread;

        let (asserted, replay_from) = match assertion.target {
            AssertionTarget::Parameter(index) => {
                if spread_before_index(&call.arguments.arguments, index) {
                    return Ok(());
                }
                let Some(ExpressionOrSpread::Expression(argument)) =
                    call.arguments.arguments.get(index)
                else {
                    return Ok(());
                };
                (argument, index + 1)
            }
            AssertionTarget::Receiver => {
                let receiver = match call.callee.deref() {
                    ExpressionInner::Member { inner, .. } => &inner.object,
                    ExpressionInner::OptionalMember { inner, .. } => &inner.member.object,
                    _ => return Ok(()),
                };
                (receiver, 0)
            }
        };
        match assertion.kind {
            AssertionKind::Bare => {
                if bare_assertion_call_always_throws(assertion, &call.arguments.arguments) {
                    return self.raise_abrupt_completion(AbruptCompletion::Throw);
                }
                self.push_refinement_scope(empty_refinements());
                // The arguments were already visited in order, with their reads recorded.
                let result =
                    self.with_skip_read_recording(|this| this.expression_refinement(asserted));
                self.pop_refinement_scope_without_unrefining();
                result
            }
            AssertionKind::TypeGuard => self.with_persistent_refinement_scope(|this| {
                let key = if assertion.target == AssertionTarget::Receiver
                    && matches!(asserted.deref(), ExpressionInner::Super { .. })
                {
                    Some(refinement_key::RefinementKey::of_name(
                        FlowSmolStr::new_inline("this"),
                        asserted.loc().dupe(),
                    ))
                } else {
                    refinement_key::RefinementKey::of_expression(asserted)
                };
                let Some(key) = key else {
                    return Ok(());
                };
                let call_expr = Expression::new(ExpressionInner::Call {
                    loc: loc.dupe(),
                    inner: Arc::new(call.clone()),
                });
                this.add_pred_func_info(
                    call.callee.loc().dupe(),
                    call_expr,
                    call.callee.dupe(),
                    call.targs.clone(),
                    call.arguments.clone(),
                );
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc.dupe());
                let bases = match assertion.target {
                    AssertionTarget::Parameter(_) => optional_chain_bases(asserted),
                    AssertionTarget::Receiver => Vec::new(),
                };
                let keys = bases.iter().map(|base| (base, true));
                for (key, chain_base) in std::iter::once((&key, false)).chain(keys) {
                    this.add_single_refinement(
                        key,
                        refining_locs.dupe(),
                        env_api::RefinementKind::AssertionR {
                            func: Rc::new(call.callee.dupe()),
                            targs: call.targs.clone().map(Rc::new),
                            arguments: Rc::new(call.arguments.clone()),
                            target: assertion.target,
                            chain_base,
                        },
                    );
                }
                Ok(())
            }),
        }?;
        // Arguments evaluated after the asserted value can invalidate its refinement.
        // Keep their original reads to avoid recursively forcing the call's predicate.
        self.with_skip_read_recording(|this| {
            for arg in call.arguments.arguments.iter().skip(replay_from) {
                this.expression_or_spread(arg)?;
            }
            Ok(())
        })
    }

    fn add_pred_func_info(
        &mut self,
        callee_loc: ALoc,
        call_expr: Expression<ALoc, ALoc>,
        callee: Expression<ALoc, ALoc>,
        targs: Option<CallTypeArgs<ALoc, ALoc>>,
        arguments: ArgList<ALoc, ALoc>,
    ) {
        self.env_state.pred_func_map.insert(
            callee_loc,
            env_api::PredFuncInfo {
                class_stack: self.class_stack.dupe(),
                call_expr,
                callee,
                targs,
                arguments,
            },
        );
    }

    fn start_refinement(
        &self,
        key: &refinement_key::RefinementKey<ALoc>,
        refining_locs: FlowOrdSet<ALoc>,
        refi_kind: env_api::RefinementKind<ALoc>,
    ) -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
        let mut result = BTreeMap::new();
        let refinement = Refinement {
            refining_locs,
            kind: refi_kind,
        };
        result.insert(key.lookup.dupe(), (key.loc.dupe(), refinement));
        result
    }

    fn extend_refinement(
        &self,
        key: &refinement_key::RefinementKey<ALoc>,
        refining_locs: FlowOrdSet<ALoc>,
        refi_kind: env_api::RefinementKind<ALoc>,
        mut refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
    ) -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
        use env_api::RefinementKind;

        let new_refinement = Refinement {
            refining_locs: refining_locs.dupe(),
            kind: refi_kind,
        };

        refis
            .entry(key.lookup.dupe())
            .and_modify(|(loc1, existing)| {
                if *loc1 != key.loc {
                    panic!("Env_invariant: Loc mismatch");
                }
                existing.refining_locs = existing.refining_locs.dupe().union(refining_locs.dupe());
                existing.kind = RefinementKind::AndR(
                    Rc::new(existing.kind.dupe()),
                    Rc::new(new_refinement.kind.dupe()),
                );
            })
            .or_insert((key.loc.dupe(), new_refinement));

        refis
    }

    fn identifier_refinement(&mut self, loc: &ALoc, name: FlowSmolStr) {
        self.any_identifier(loc.dupe(), &name);

        if let Some(env_val) = self.env_read_opt(&name) {
            if !ssa_val::is_undeclared_or_skipped(&self.env_state.env.val(&env_val)) {
                let key = refinement_key::RefinementKey::of_name(name, loc.dupe());
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc.dupe());
                self.add_single_refinement(&key, refining_locs, env_api::RefinementKind::TruthyR);
            }
        }
    }

    fn merge(
        &mut self,
        conjunction: bool,
        maps1: &RefinementMaps,
        maps2: &RefinementMaps,
    ) -> RefinementMaps {
        let total = match (&maps1.total, &maps2.total) {
            (Some(t1), Some(t2)) => {
                if conjunction {
                    Some(RefinementProp::and(t1.dupe(), t2.dupe()))
                } else {
                    Some(RefinementProp::or(t1.dupe(), t2.dupe()))
                }
            }
            (Some(t), None) | (None, Some(t)) => {
                let empty_refis =
                    RefinementProp::refinements(FlowRedBlackTreeMap::new(), LookupMap::new());
                if conjunction {
                    Some(RefinementProp::and(t.dupe(), empty_refis))
                } else {
                    Some(RefinementProp::or(t.dupe(), empty_refis))
                }
            }
            (None, None) => None,
        };
        let (applied, changeset) = match &total {
            Some(t) => {
                let (app, cset) = self.normalize_total_refinements(t);
                (app, Changeset(cset))
            }
            None => (FlowRedBlackTreeMap::new(), Changeset::default()),
        };
        RefinementMaps {
            applied,
            changeset,
            total,
        }
    }

    fn merge_refinement_scopes(
        &mut self,
        conjunction: bool,
        lhs: &RefinementMaps,
        rhs: &RefinementMaps,
    ) {
        let new_latest_refinements = self.merge(conjunction, lhs, rhs);
        self.merge_self_refinement_scope(&new_latest_refinements);
    }

    // Refines an expr if that expr has a refinement key, othewise does nothing
    fn add_refinement_to_expr(
        &mut self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        refining_locs: FlowOrdSet<ALoc>,
        refi_kind: env_api::RefinementKind<ALoc>,
    ) {
        if let Some(key) = refinement_key::RefinementKey::of_expression(expr) {
            self.add_single_refinement(&key, refining_locs, refi_kind);
        }
    }

    fn logical_refinement(
        &mut self,
        operator: LogicalOperator,
        left_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        right_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::LogicalOperator as Op;

        let loc = left_expr.loc().dupe();

        self.push_refinement_scope(RefinementMaps::empty());
        // The RHS is _only_ evaluated if the LHS fails its check. That means that patterns like
        // x || invariant(false) should propagate the truthy refinement to the next line. We keep track
        // of the completion state on the rhs to do that. If the LHS throws then the entire expression
        // throws, so there's no need to catch the exception from the LHS
        let (lhs_latest_refinements, rhs_latest_refinements, env1, rhs_completion_state) =
            match operator {
                Op::Or | Op::And => {
                    self.expression_refinement(left_expr)?;
                    let lhs_latest_refinements_or = self.peek_new_refinements();
                    let env1 = self.env_snapshot_without_latest_refinements();

                    if matches!(operator, Op::Or) {
                        self.negate_new_refinements();
                    }

                    self.push_refinement_scope(RefinementMaps::empty());
                    let rhs_completion_state = self.run_to_completion(|this| {
                        this.expression_refinement(right_expr)?;
                        Ok(())
                    });
                    let rhs_latest_refinements = self.peek_new_refinements();
                    // Pop RHS refinement scope
                    self.pop_refinement_scope();

                    // If this is `or`, the RHS did not fire if the LHS was truthy, so we want
                    // the original, un-havoced refinements
                    // If this is `and`, we want to save the LHS refinements that may have been
                    // havoced by the RHS.
                    let lhs_latest_refinements = match operator {
                        Op::Or => lhs_latest_refinements_or,
                        _ => self.peek_new_refinements(),
                    };
                    // Pop LHS refinement scope
                    self.pop_refinement_scope();
                    (
                        lhs_latest_refinements,
                        rhs_latest_refinements,
                        env1,
                        rhs_completion_state,
                    )
                }
                Op::NullishCoalesce => {
                    // If this overall expression is truthy, then either the LHS or the RHS has to be truthy.
                    // If it's because the LHS is truthy, then the LHS also has to be non-maybe (this is of course
                    // true by definition, but it's also true because of the nature of ??).
                    // But if we're evaluating the RHS, the LHS doesn't have to be truthy, it just has to be
                    // non-maybe. As a result, we do this weird dance of refinements so that when we traverse the
                    // RHS we have done the null-test but the overall result of this expression includes both the
                    // truthy and non-maybe qualities.
                    //
                    // We can't use null_test here because null_test requires some actual null for the
                    // sentinel refinement it can create. We can add some complexity here to introduce a
                    // synthetic null `Val` and get sentinel refinements against null here, but that seems
                    // like an unlikely way for nullish coalescing to be used. Instead, we simply add a
                    // NotR(MaybeR) refinement to the left
                    self.expression(left_expr)?;
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.add_refinement_to_expr(
                        left_expr,
                        refining_locs.dupe(),
                        RefinementKind::NotR(Rc::new(RefinementKind::MaybeR)),
                    );
                    let nullish = self.peek_new_refinements();
                    let env1 = self.env_snapshot_without_latest_refinements();
                    self.negate_new_refinements();

                    self.push_refinement_scope(RefinementMaps::empty());
                    let rhs_completion_state = self.run_to_completion(|this| {
                        this.expression_refinement(right_expr)?;
                        Ok(())
                    });
                    let rhs_latest_refinements = self.peek_new_refinements();
                    self.pop_refinement_scope();
                    self.pop_refinement_scope();

                    self.push_refinement_scope(RefinementMaps::empty());
                    self.add_refinement_to_expr(left_expr, refining_locs, RefinementKind::TruthyR);
                    let truthy_refinements = self.peek_new_refinements();
                    self.pop_refinement_scope();

                    self.push_refinement_scope(RefinementMaps::empty());
                    self.merge_refinement_scopes(true, &nullish, &truthy_refinements);
                    let lhs_latest_refinements = self.peek_new_refinements();
                    self.pop_refinement_scope();

                    (
                        lhs_latest_refinements,
                        rhs_latest_refinements,
                        env1,
                        rhs_completion_state,
                    )
                }
            };

        let conjunction = matches!(operator, Op::And);

        match rhs_completion_state {
            Some(AbruptCompletion::Throw) => {
                let env2 = self.env_snapshot();
                self.reset_env(&env1);
                self.push_refinement_scope(lhs_latest_refinements);
                self.pop_refinement_scope_without_unrefining();
                self.merge_self_env(&env2);
            }
            _ => {
                self.merge_self_env(&env1);
                self.merge_refinement_scopes(
                    conjunction,
                    &lhs_latest_refinements,
                    &rhs_latest_refinements,
                );
            }
        }
        Ok(())
    }

    /// Handle null test refinement.
    fn null_test(
        &mut self,
        sense: bool,
        strict: bool,
        loc: ALoc,
        expr: &Expression<ALoc, ALoc>,
        other: &Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;

        let other_loc = other.loc().dupe();

        if strict {
            // It's easier to reason about the following code if we only consider
            // `foo?.bar === null` for now.
            // We will have sentinel refinement on `foo` and is-null refinement `foo.bar` linked
            // together.
            // In addition to the linked refinement above, we also have a separate implicit
            // refinement on the optional chaining. Since we know that the prop foo.bar must be
            // exactly null and thus `foo` must not be maybe.
            //
            // Now for the sense=false case, we simply negative everything at the end. The linked
            // refinement will be negated together.
            let refis = self.maybe_sentinel(true, strict, loc.dupe(), expr, other_loc.dupe());
            let will_negate = !sense;
            let refis = self.maybe_prop_nullish(
                will_negate,
                sense,
                strict,
                loc.dupe(),
                expr,
                other_loc.dupe(),
                other,
                refis,
            );
            let refis = match refinement_key::RefinementKey::of_expression(expr) {
                None => refis,
                Some(key) => {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.extend_refinement(&key, refining_locs, RefinementKind::NullR, refis)
                }
            };
            self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                OptionalChainingRefinement::CanApplyPropIsExactlyNullRefi,
                expr,
            )?;
            self.commit_refinement(refis);
            if will_negate {
                self.negate_new_refinements();
            }
        } else {
            // It's easier to reason about the following code if we only consider
            // `foo?.bar != null` for now.
            // We will have sentinel refinement on `foo` and non-maybe refinement `foo.bar` linked
            // together.
            // In addition to the linked refinement above, we also have a separate implicit
            // refinement on the optional chaining. Since we know that the prop foo.bar must exist
            // and thus `foo` must not be maybe.
            //
            // Now for the sense=true case, we simply negative everything at the end. The linked
            // refinement will be negated together.
            // Negating if sense is false is handled by negate_new_refinements.
            let refis = self.maybe_sentinel(true, strict, loc.dupe(), expr, other_loc.dupe());
            let will_negate = sense;
            let refis = self.maybe_prop_nullish(
                will_negate,
                sense,
                strict,
                loc.dupe(),
                expr,
                other_loc.dupe(),
                other,
                refis,
            );
            let refis = match refinement_key::RefinementKey::of_expression(expr) {
                None => refis,
                Some(key) => {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.extend_refinement(
                        &key,
                        refining_locs,
                        RefinementKind::NotR(Rc::new(RefinementKind::MaybeR)),
                        refis,
                    )
                }
            };
            self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                expr,
            )?;
            self.commit_refinement(refis);
            if will_negate {
                self.negate_new_refinements();
            }
        }
        Ok(())
    }

    fn is_global_undefined(&mut self) -> bool {
        let undefined_name = FlowSmolStr::new_inline("undefined");
        match self.env_read_opt(&undefined_name) {
            None => false,
            Some(entry) => ssa_val::is_global_undefined(&self.env_state.env.val(&entry)),
        }
    }

    fn void_test(
        &mut self,
        sense: bool,
        strict: bool,
        check_for_bound_undefined: bool,
        loc: ALoc,
        expr: &Expression<ALoc, ALoc>,
        other: &Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;

        self.expression(other)?;
        let other_loc = other.loc().dupe();
        // Negating if sense is true is handled by negate_new_refinements.
        let refis = self.maybe_sentinel(false, strict, loc.dupe(), expr, other_loc.dupe());
        if !check_for_bound_undefined || self.is_global_undefined() {
            // It's easier to reason about the following code if we only consider
            // `foo?.bar !== undefined` for now.
            // We will have sentinel refinement on `foo` and non-void refinement `foo.bar` linked
            // together.
            // In addition to the linked refinement above, we also have a separate implicit
            // refinement on the optional chaining. Since we know that the prop foo.bar must be void
            // and thus `foo` must not be maybe.
            //
            // Now for the sense=true case, we simply negative everything at the end. The linked
            // refinement will be negated together.
            let will_negate = sense;
            let refis = self.maybe_prop_nullish(
                will_negate,
                sense,
                strict,
                loc.dupe(),
                expr,
                other_loc.dupe(),
                other,
                refis,
            );
            let refis = match refinement_key::RefinementKey::of_expression(expr) {
                None => refis,
                Some(key) => {
                    let refinement = if strict {
                        RefinementKind::NotR(Rc::new(RefinementKind::UndefinedR))
                    } else {
                        RefinementKind::NotR(Rc::new(RefinementKind::MaybeR))
                    };
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.extend_refinement(&key, refining_locs, refinement, refis)
                }
            };
            let can_refine_obj_prop = if strict {
                OptionalChainingRefinement::CanApplyPropNonVoidRefi
            } else {
                OptionalChainingRefinement::CanApplyPropNonNullishRefi
            };
            self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                can_refine_obj_prop,
                expr,
            )?;
            self.commit_refinement(refis);
            if will_negate {
                self.negate_new_refinements();
            }
        } else {
            self.expression(expr)?;
            self.commit_refinement(refis);
        }
        Ok(())
    }

    fn typeof_test(
        &mut self,
        loc: ALoc,
        arg: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        str_loc: ALoc,
        typename: &str,
        sense: bool,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;

        let (refinement, undef) = match typename {
            "boolean" => (Some(RefinementKind::BoolR(loc.dupe())), false),
            "function" => (Some(RefinementKind::FunctionR), false),
            "number" => (Some(RefinementKind::NumberR(loc.dupe())), false),
            "object" => (Some(RefinementKind::ObjectR), false),
            "string" => (Some(RefinementKind::StringR(loc.dupe())), false),
            "symbol" => (Some(RefinementKind::SymbolR(loc.dupe())), false),
            "undefined" => (Some(RefinementKind::UndefinedR), true),
            "bigint" => (Some(RefinementKind::BigIntR(loc.dupe())), false),
            _ => {
                Fl::add_output(
                    self.cx,
                    ErrorMessage::EInvalidTypeof(Box::new((str_loc, typename.into()))),
                );
                (None, false)
            }
        };

        match (
            refinement,
            refinement_key::RefinementKey::of_expression(arg),
        ) {
            (Some(refi), Some(refinement_key)) => {
                if undef {
                    // It's easier to reason about the following code if we only consider
                    // `typeof foo?.bar !== 'undefined'` for now.
                    // First, we will have non-void refinement `foo.bar`.
                    // In addition, we also have a separate implicit refinement on the optional chaining.
                    // Since we know that the prop foo.bar must exist and thus `foo` must not be maybe.
                    //
                    // Now for the sense=true case, we simply negative everything at the end.
                    self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                        OptionalChainingRefinement::CanApplyPropNonVoidRefi,
                        arg,
                    )?;
                    let refinement = RefinementKind::NotR(Rc::new(refi));
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc);
                    self.add_single_refinement(&refinement_key, refining_locs, refinement);
                    if sense {
                        self.negate_new_refinements();
                    }
                } else {
                    // It's easier to reason about the following code if we only consider
                    // `typeof foo?.bar === 'string'` for now.
                    // First, we will have typeof refinement on `foo.bar`.
                    // In addition, we also have a separate implicit refinement on the optional chaining.
                    // Since we know that the prop foo.bar must not be nullish and thus `foo` must not be maybe.
                    //
                    // Now for the sense=false case, we simply negative everything at the end.
                    self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                        OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                        arg,
                    )?;
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc);
                    self.add_single_refinement(&refinement_key, refining_locs, refi);
                    if !sense {
                        self.negate_new_refinements();
                    }
                }
            }
            _ => {
                self.expression(arg)?;
            }
        }
        Ok(())
    }

    fn literal_test(
        &mut self,
        strict: bool,
        sense: bool,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        refinement: env_api::RefinementKind<ALoc>,
        other: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // It's easier to reason about the following code if we only consider
        // `foo?.bar === 3` for now.
        // First, we will have literal refinement on `foo.bar`.
        // In addition, we also have a separate implicit refinement on the optional chaining.
        // Since we know that the prop foo.bar must not be nullish and thus `foo` must not be maybe.
        //
        // Now for the sense=true case, we simply negative everything at the end.
        let other_loc = other.loc().dupe();
        let mut refis = self.maybe_sentinel(true, strict, loc.dupe(), expr, other_loc);

        refis = match refinement_key::RefinementKey::of_expression(expr) {
            Some(key) if strict => {
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc.dupe());
                self.extend_refinement(&key, refining_locs, refinement, refis)
            }
            _ => refis,
        };
        self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
            OptionalChainingRefinement::CanApplyPropNonNullishRefi,
            expr,
        )?;
        self.commit_refinement(refis);
        if !sense {
            self.negate_new_refinements();
        }
        Ok(())
    }

    fn maybe_prop_nullish(
        &mut self,
        will_negate: bool,
        sense: bool,
        strict: bool,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        other_loc: ALoc,
        other: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
    ) -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
        use env_api::RefinementKind;
        use flow_common::reason::VirtualReason;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::member::Property as MemberProperty;

        if strict {
            return refis;
        }

        let member_expr = match expr.deref() {
            ExpressionInner::OptionalMember { inner, .. } => Some(&inner.member),
            ExpressionInner::Member { inner, .. } => Some(inner.as_ref()),
            _ => None,
        };
        let get_refis = |this: &mut Self,
                         ploc: ALoc,
                         _object: &Expression<ALoc, ALoc>,
                         prop_name: FlowSmolStr|
         -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
            let sentinel = match other.deref() {
                ExpressionInner::NullLiteral { .. } => Some(RefinementKind::PropNullishR {
                    propname: prop_name.dupe(),
                    loc: other_loc.dupe(),
                }),
                ExpressionInner::Identifier { inner, .. }
                    if inner.name == "undefined" && this.is_global_undefined() =>
                {
                    Some(RefinementKind::PropNullishR {
                        propname: prop_name.dupe(),
                        loc: other_loc.dupe(),
                    })
                }
                ExpressionInner::Unary { inner, .. }
                    if inner.operator == flow_parser::ast::expression::UnaryOperator::Void =>
                {
                    Some(RefinementKind::PropNullishR {
                        propname: prop_name.dupe(),
                        loc: other_loc.dupe(),
                    })
                }
                _ => None,
            };

            match (
                refinement_key::RefinementKey::of_expression(_object),
                sentinel,
            ) {
                (Some(refinement_key), Some(sent)) => {
                    let reason = VirtualReason::new(None, ploc);
                    this.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, other_loc.dupe()),
                        env_api::EnvEntry::AssigningWrite(reason),
                    );
                    let refinement = if sense {
                        sent.dupe()
                    } else {
                        RefinementKind::NotR(Rc::new(sent.dupe()))
                    };
                    let refinement = if will_negate {
                        RefinementKind::NotR(Rc::new(refinement))
                    } else {
                        refinement
                    };
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    this.extend_refinement(
                        &refinement_key,
                        refining_locs,
                        refinement,
                        refis.clone(),
                    )
                }
                _ => refis.clone(),
            }
        };

        match member_expr {
            Some(member) => match &member.property {
                MemberProperty::PropertyIdentifier(id) => {
                    get_refis(self, id.loc.dupe(), &member.object, id.name.dupe())
                }
                MemberProperty::PropertyExpression(prop_expr) => match prop_expr.deref() {
                    ExpressionInner::StringLiteral {
                        loc: ploc, inner, ..
                    } => get_refis(self, ploc.dupe(), &member.object, inner.value.dupe()),
                    ExpressionInner::NumberLiteral {
                        loc: ploc, inner, ..
                    } if let Some(prop_name) = numeric_property_name(inner.value) => {
                        get_refis(self, ploc.dupe(), &member.object, prop_name)
                    }
                    _ => refis,
                },
                _ => refis,
            },
            None => refis,
        }
    }

    fn maybe_sentinel(
        &mut self,
        sense: bool,
        strict: bool,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        other_loc: ALoc,
    ) -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
        use env_api::RefinementKind;
        use flow_common::reason::VirtualReason;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::member::Property as MemberProperty;

        let member_expr = match expr.deref() {
            ExpressionInner::OptionalMember { inner, .. } => Some(&inner.member),
            ExpressionInner::Member { inner, .. } => Some(inner.as_ref()),
            _ => None,
        };

        let get_refis = |this: &mut Self,
                         ploc: ALoc,
                         object: &Expression<ALoc, ALoc>,
                         prop_name: FlowSmolStr| {
            match refinement_key::RefinementKey::of_expression(object) {
                Some(refinement_key) => {
                    let reason = VirtualReason::new(None, ploc);
                    this.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, other_loc.dupe()),
                        env_api::EnvEntry::AssigningWrite(reason),
                    );
                    let sentinel_loc = match &this.match_arg_loc {
                        Some((root_loc, arg_loc)) if object.loc() == root_loc => arg_loc.dupe(),
                        _ => object.loc().dupe(),
                    };
                    let refinement = if sense {
                        RefinementKind::SentinelR {
                            prop: prop_name,
                            other_loc: other_loc.dupe(),
                            loc: sentinel_loc,
                        }
                    } else {
                        RefinementKind::NotR(Rc::new(RefinementKind::SentinelR {
                            prop: prop_name,
                            other_loc: other_loc.dupe(),
                            loc: sentinel_loc,
                        }))
                    };
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    this.start_refinement(&refinement_key, refining_locs, refinement)
                }
                None => BTreeMap::new(),
            }
        };

        match (strict, member_expr) {
            (true, Some(member)) => match &member.property {
                MemberProperty::PropertyIdentifier(id) => {
                    get_refis(self, id.loc.dupe(), &member.object, id.name.dupe())
                }
                MemberProperty::PropertyExpression(prop_expr) => match prop_expr.deref() {
                    ExpressionInner::StringLiteral {
                        loc: ploc, inner, ..
                    } => get_refis(self, ploc.dupe(), &member.object, inner.value.dupe()),
                    ExpressionInner::NumberLiteral {
                        loc: ploc, inner, ..
                    } if let Some(prop_name) = numeric_property_name(inner.value) => {
                        get_refis(self, ploc.dupe(), &member.object, prop_name)
                    }
                    _ => BTreeMap::new(),
                },
                _ => BTreeMap::new(),
            },
            _ => BTreeMap::new(),
        }
    }

    fn eq_test(
        &mut self,
        strict: bool,
        sense: bool,
        cond_context: CondContext,
        loc: ALoc,
        left: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        right: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_env_builder::eq_test::EqTestAction;

        let eq = |this: &mut Self,
                  refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
                  left: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
                  right: &flow_parser::ast::expression::Expression<ALoc, ALoc>|
         -> BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> {
            let right_loc = right.loc().dupe();
            match (
                refinement_key::RefinementKey::of_expression(left),
                refinement_key::RefinementKey::of_expression(right),
            ) {
                (Some(lhs_key), Some(rhs_key))
                    if strict
                        && lhs_key.lookup.base != rhs_key.lookup.base
                        // `left` is refined after `right` runs, so `right` must not write.
                        && !matches!(right.deref(), ExpressionInner::Assignment { .. }) =>
                {
                    let reason =
                        flow_common::reason::VirtualReason::new(lhs_key.reason_desc(), loc.dupe());
                    this.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, right_loc.dupe()),
                        EnvEntry::AssigningWrite(reason),
                    );
                    let refinement = RefinementKind::EqR(right_loc);
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    this.extend_refinement(&lhs_key, refining_locs, refinement, refis)
                }
                _ => refis,
            }
        };

        let action = flow_env_builder::eq_test::dispatch_eq_test(
            cond_context == CondContext::SwitchTest,
            strict,
            sense,
            loc.dupe(),
            left,
            right,
        );

        match action {
            EqTestAction::TypeOf(loc, arg, str_expr, typename, sense) => {
                let str_loc = str_expr.loc().dupe();
                self.typeof_test(loc, arg, str_loc, typename, sense)?;
            }
            EqTestAction::Literal(strict, sense, loc, expr, refinement, other) => {
                self.literal_test(strict, sense, loc, expr, refinement, other)?;
            }
            EqTestAction::Null(sense, strict, loc, expr, other) => {
                self.null_test(sense, strict, loc, expr, other)?;
            }
            EqTestAction::Void(sense, strict, check, loc, expr, other) => {
                self.void_test(sense, strict, check, loc, expr, other)?;
            }
            EqTestAction::MemberEqOther(expr, other) => {
                self.expression(expr)?;
                let other_loc = other.loc().dupe();
                let refis = self.maybe_sentinel(true, strict, loc.dupe(), expr, other_loc);
                let refis = eq(self, refis, expr, other);
                self.expression(other)?;
                self.commit_refinement(refis);
                if !sense {
                    self.negate_new_refinements();
                }
            }
            EqTestAction::OtherEqMember(other, expr) => {
                let other_loc = other.loc().dupe();
                let refis = self.maybe_sentinel(true, strict, loc.dupe(), expr, other_loc);
                let refis = eq(self, refis, other, expr);
                self.expression(other)?;
                self.expression(expr)?;
                self.commit_refinement(refis);
                if !sense {
                    self.negate_new_refinements();
                }
            }
            EqTestAction::Other(left, right) => {
                let refis = eq(self, BTreeMap::new(), left, right);
                self.expression(left)?;
                self.expression(right)?;
                self.commit_refinement(refis);
                if !sense {
                    self.negate_new_refinements();
                }
            }
        }
        Ok(())
    }

    fn in_test(
        &mut self,
        loc: ALoc,
        prop_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        obj_expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::ExpressionInner;

        self.expression(prop_expr)?;
        // We already ensure that RHS of `in` must be object,
        // so the expression must be at least truthy as well
        self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
            OptionalChainingRefinement::CanApplyPropTruthyRefi,
            obj_expr,
        )?;

        match refinement_key::RefinementKey::of_expression(obj_expr) {
            None => {}
            Some(obj_refinement_key) => {
                let propname: Option<FlowSmolStr> = match prop_expr.deref() {
                    ExpressionInner::StringLiteral { inner, .. } => Some(inner.value.dupe()),
                    ExpressionInner::NumberLiteral { inner, .. } => {
                        numeric_property_name(inner.value)
                    }
                    _ => None,
                };

                if let Some(propname) = propname {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.add_single_refinement(
                        &obj_refinement_key,
                        refining_locs,
                        RefinementKind::PropExistsR { propname, loc },
                    );
                }
            }
        }
        Ok(())
    }

    fn instance_test(
        &mut self,
        context: env_api::refi::InstanceofContext,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        instance: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;

        // We already ensure that RHS of instanceof must be object,
        // so the expression must be at least truthy as well
        self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
            OptionalChainingRefinement::CanApplyPropTruthyRefi,
            expr,
        )?;

        self.expression(instance)?;
        match refinement_key::RefinementKey::of_expression(expr) {
            None => {}
            Some(refinement_key) => {
                let instance_loc = instance.loc().dupe();
                // instance is not something the name_resolver can reason about.
                // However, we still need to has a read and write entry, so we can
                // record it in statement.rs and use it in new-env.
                let reason = flow_common::reason::VirtualReason::new(
                    refinement_key.reason_desc(),
                    instance_loc.dupe(),
                );
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, instance_loc),
                    env_api::EnvEntry::AssigningWrite(reason),
                );
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc);
                self.add_single_refinement(
                    &refinement_key,
                    refining_locs,
                    RefinementKind::InstanceOfR {
                        expr: Rc::new(instance.clone()),
                        context,
                    },
                );
            }
        }
        Ok(())
    }

    fn binary_refinement(
        &mut self,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Binary<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::refi::InstanceofContext;
        use flow_parser::ast::expression::BinaryOperator as Operator;

        let operator = &expr.operator;
        let left = &expr.left;
        let right = &expr.right;
        match operator {
            // == and != refine if lhs or rhs is an ident and other side is null
            Operator::Equal => {
                self.eq_test(false, true, CondContext::OtherTest, loc.dupe(), left, right)?
            }
            Operator::NotEqual => self.eq_test(
                false,
                false,
                CondContext::OtherTest,
                loc.dupe(),
                left,
                right,
            )?,
            Operator::StrictEqual => {
                self.eq_test(true, true, CondContext::OtherTest, loc.dupe(), left, right)?
            }
            Operator::StrictNotEqual => {
                self.eq_test(true, false, CondContext::OtherTest, loc.dupe(), left, right)?
            }
            Operator::Instanceof => {
                self.instance_test(InstanceofContext::InstanceOfExpr, loc, left, right)?;
            }
            Operator::In => {
                self.in_test(loc, left, right)?;
            }
            Operator::LessThan
            | Operator::LessThanEqual
            | Operator::GreaterThan
            | Operator::GreaterThanEqual
            | Operator::LShift
            | Operator::RShift
            | Operator::RShift3
            | Operator::Plus
            | Operator::Minus
            | Operator::Mult
            | Operator::Exp
            | Operator::Div
            | Operator::Mod
            | Operator::BitOr
            | Operator::Xor
            | Operator::BitAnd => {
                self.binary(&loc, expr)?;
            }
        }
        Ok(())
    }

    fn call_refinement(
        &mut self,
        loc: ALoc,
        call: &flow_parser::ast::expression::Call<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::Expression;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::ExpressionOrSpread;

        if ast_utils::is_call_to_is_array(&call.callee)
            && call.arguments.arguments.len() == 1
            && matches!(
                &call.arguments.arguments[0],
                ExpressionOrSpread::Expression(_)
            )
        {
            let arg = match &call.arguments.arguments[0] {
                ExpressionOrSpread::Expression(e) => e,
                _ => unreachable!(),
            };

            let refi = match refinement_key::RefinementKey::of_expression(arg) {
                None => BTreeMap::new(),
                Some(refinement_key) => {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.start_refinement(&refinement_key, refining_locs, RefinementKind::IsArrayR)
                }
            };

            self.expression(&call.callee)?;
            self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                OptionalChainingRefinement::CanApplyPropTruthyRefi,
                arg,
            )?;
            self.commit_refinement(refi);
            return Ok(());
        }

        let callee = &call.callee;
        self.expression(callee)?;
        if let Some(targs) = &call.targs {
            self.call_type_args(targs)?;
        }
        self.arg_list(&call.arguments)?;
        let assertion = self.assertion_calls.get(callee.loc()).copied();
        if let Some(assertion) = assertion
            && bare_assertion_call_always_throws(assertion, &call.arguments.arguments)
        {
            self.raise_abrupt_completion(AbruptCompletion::Throw)?;
        }
        // Proven assertion calls (e.g. a userland `invariant`) are assumed
        // pure: unlike ordinary calls they do not invalidate refinements.
        if assertion.is_none() {
            self.havoc_current_env(
                flow_common::refinement_invalidation::Reason::FunctionCall,
                loc.dupe(),
            );
        }

        let call_exp = Expression::new(ExpressionInner::Call {
            loc: loc.dupe(),
            inner: Arc::new(call.clone()),
        });
        self.latent_call_refinement(loc, call_exp, call);
        Ok(())
    }

    /// Adds the type-guard refinements of `call`, an evaluated call or optional call.
    /// When an optional chain can skip the call, the callee type includes `void`,
    /// so the guard narrows neither branch.
    fn latent_call_refinement(
        &mut self,
        loc: ALoc,
        call_exp: Expression<ALoc, ALoc>,
        call: &flow_parser::ast::expression::Call<ALoc, ALoc>,
    ) {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::ExpressionOrSpread;
        use flow_parser::ast::expression::member::Property as MemberProperty;

        let callee = &call.callee;
        let arguments = &call.arguments;
        let targs = &call.targs;

        // Predicate calls can produce refinements when their arguments contain no spreads.
        //
        // Assuming there are no spreads we create a mapping from each argument
        // index to the refinement key at that index.
        //
        // The semantics for passing the same argument multiple times to predicate
        // function are sketchy. Pre-LTI Flow allows you to do this but it is buggy. See
        // https://fburl.com/vf52s7rb on v0.155.0
        //
        // We should strongly consider disallowing the same refinement key to
        // appear multiple times in the arguments.
        let arglist = &arguments.arguments;
        let has_spread = arglist
            .iter()
            .any(|arg| matches!(arg, ExpressionOrSpread::Spread(_)));
        let refinement_keys: Vec<Option<refinement_key::RefinementKey<ALoc>>> = if has_spread {
            Vec::new()
        } else {
            arglist
                .iter()
                .map(refinement_key::RefinementKey::of_argument)
                .collect()
        };

        let mut refis: BTreeMap<Lookup, (ALoc, env_api::refi::Refinement<ALoc>)> = BTreeMap::new();

        // Paremeter type-guard refinements
        // Function calls may introduce refinements if the function called is a
        // type-guard function. The EnvBuilder has no idea if a function is a
        // type-guard function or not. To handle that, we encode that a variable
        // _might_ be havoced by a function call if that variable is passed
        // as an argument. Variables not passed into the function are havoced if
        // the invalidation api says they can be invalidated.
        let callee_loc = callee.loc().dupe();
        let mut key_map: BTreeMap<Lookup, (refinement_key::RefinementKey<ALoc>, Vec<i32>, bool)> =
            BTreeMap::new();
        for (index, key_opt) in refinement_keys.iter().enumerate() {
            if let Some(key) = key_opt {
                let entry = key_map
                    .entry(key.lookup.dupe())
                    .or_insert_with(|| (key.dupe(), Vec::new(), false));
                // Handles cases like `if (foo(x, x)) {}`
                entry.1.push(index as i32);
            }
        }
        for (index, arg) in arglist.iter().enumerate() {
            let e = match arg {
                ExpressionOrSpread::Expression(e) if !has_spread => e,
                _ => continue,
            };
            for base in optional_chain_bases(e) {
                let entry = key_map.entry(base.lookup.dupe());
                if let (_, indices, true) = entry.or_insert((base, Vec::new(), true)) {
                    indices.push(index as i32);
                }
            }
        }

        if !key_map.is_empty() {
            self.add_pred_func_info(
                callee_loc.dupe(),
                call_exp.clone(),
                callee.clone(),
                targs.clone(),
                arguments.clone(),
            );
            for (key, indices, chain_base) in key_map.values() {
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc.dupe());
                refis = self.extend_refinement(
                    key,
                    refining_locs,
                    RefinementKind::LatentR {
                        func: Rc::new(callee.clone()),
                        targs: targs.clone().map(Rc::new),
                        arguments: Rc::new(arguments.clone()),
                        index: Rc::from(indices.as_slice()),
                        chain_base: *chain_base,
                    },
                    refis,
                );
            }
        }

        let member = match callee.deref() {
            ExpressionInner::Member { inner, loc } => Some((loc, inner.as_ref())),
            ExpressionInner::OptionalMember { inner, loc } => Some((loc, &inner.member)),
            _ => None,
        };
        if let Some((member_loc, member)) = member
            && let MemberProperty::PropertyIdentifier(_) = &member.property
            && let Some(key) = refinement_key::RefinementKey::of_expression(&member.object)
            // TODO For now in `x.f(x)` we do not consider the this-refinement on x.
            // This is not fundamentally impossible, but causes crashes.
            && !matches!(key_map.get(&key.lookup), Some((_, _, false)))
        {
            // In `x.f(x?.y)`, the refinement of `x` as `this` replaces its chain-base refinement.
            refis.remove(&key.lookup);
            self.add_pred_func_info(
                member_loc.dupe(),
                call_exp,
                callee.clone(),
                targs.clone(),
                arguments.clone(),
            );
            let mut refining_locs = empty_refining_locs();
            refining_locs.insert(loc.dupe());
            refis = self.extend_refinement(
                &key,
                refining_locs,
                RefinementKind::LatentThisR {
                    func: Rc::new(callee.clone()),
                    targs: targs.clone().map(Rc::new),
                    arguments: Rc::new(arguments.clone()),
                },
                refis,
            );
        }

        if !refis.is_empty() {
            self.commit_refinement(refis);
        }
    }

    fn unary_refinement(
        &mut self,
        loc: &ALoc,
        unary: &flow_parser::ast::expression::Unary<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::UnaryOperator;

        match unary.operator {
            UnaryOperator::Not => {
                self.push_refinement_scope(RefinementMaps::empty());
                self.expression_refinement(&unary.argument)?;
                self.negate_new_refinements();
                let negated_refinements = self.peek_new_refinements();
                self.pop_refinement_scope();
                self.merge_self_refinement_scope(&negated_refinements);
            }
            _ => {
                self.unary_expression(loc, unary)?;
            }
        }
        Ok(())
    }

    fn record_member_read(&mut self, expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>) {
        use flow_parser::ast::expression::ExpressionInner;

        // Reads keep their first-traversal entries while replaying
        // assertion arguments for invalidation effects only.
        if self.env_state.skip_read_recording {
            return;
        }
        self.record_field_read(expr);
        self.check_field_initialized(expr);
        let loc = expr.loc().dupe();
        match expr.deref() {
            ExpressionInner::OptionalMember { .. } | ExpressionInner::Member { .. } => {
                match self.get_val_of_expression_with_invalidated_refinement_snapshot(expr) {
                    None => {
                        // In some cases, we may re-visit the same expression multiple times via different
                        // environments--for example, visiting the discriminant of a switch statement. In
                        // these cases, it's possible that there was a val for an expression in a previous
                        // environment which is no longer available when seen through a subsequent. In order
                        // to prevent old environment values from "leaking" through, we need to actively remove
                        // values that may have previously existed but no longer do.
                        self.env_state.values.remove(&ReadKey::ordinary(loc));
                    }
                    Some(Err(invalidation_info)) => {
                        self.env_state.values.remove(&ReadKey::ordinary(loc.dupe()));
                        self.env_state
                            .refinement_invalidation_info
                            .insert(loc, invalidation_info);
                    }
                    Some(Ok(refined_v)) => {
                        // We model a heap refinement as a separate const binding. We prefer this over using
                        // None so that we can report errors when using this value in a type position
                        self.env_state.values.insert(
                            ReadKey::ordinary(loc),
                            ReadEntry {
                                def_loc: None,
                                value: refined_v,
                                val_binding_kind: ssa_val::ValBindingKind::SourceLevelBinding(
                                    BindingsKind::Const,
                                ),
                                name: None,
                            },
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn recursively_record_member_read(
        &mut self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) {
        use flow_parser::ast::expression::ExpressionInner;

        match expr.deref() {
            ExpressionInner::OptionalMember { inner, .. } => {
                self.recursively_record_member_read(&inner.member.object);
            }
            ExpressionInner::Member { inner, .. } => {
                self.recursively_record_member_read(&inner.object);
            }
            _ => {}
        }
        self.record_member_read(expr);
    }

    fn optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
        &mut self,
        can_refine_obj_prop: OptionalChainingRefinement,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.with_optional_chain_short_circuits(expr, |this, short_circuits| {
            this.visit_optional_chain(can_refine_obj_prop, expr, short_circuits)
        })
    }

    /// Visits a whole optional chain, `chain`. A `?.` that finds `null` or `undefined` skips the
    /// rest of the chain, so the code after the chain also starts from the state at each `?.`, as
    /// the code after `&&` and `||` also starts from the state before their right side. `visit`
    /// saves those states in `short_circuits`, only where they can differ (see
    /// `optional_chain_short_circuit_points`).
    fn with_optional_chain_short_circuits(
        &mut self,
        chain: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        visit: impl FnOnce(&mut Self, &mut ShortCircuits) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        let mut short_circuits = ShortCircuits {
            saved: Vec::new(),
            points: optional_chain_short_circuit_points(chain),
        };
        let completion_state = self.run_to_completion(|this| visit(this, &mut short_circuits));
        if short_circuits.saved.is_empty() || completion_state.is_some() {
            return Self::from_completion(completion_state);
        }
        let refinements = self.peek_new_refinements();
        self.pop_refinement_scope();
        for env in &short_circuits.saved {
            self.merge_self_env(env);
        }
        self.push_refinement_scope(refinements);
        Ok(())
    }

    /// Saves the state at the `?.` of the link `link` of an optional chain, for the code after
    /// the chain.
    fn save_short_circuit(
        &self,
        link: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        short_circuits: &mut ShortCircuits,
    ) {
        if short_circuits.points.contains(link.loc()) {
            short_circuits
                .saved
                .push(self.env_snapshot_without_latest_refinements());
        }
    }

    fn visit_optional_chain(
        &mut self,
        can_refine_obj_prop: OptionalChainingRefinement,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        short_circuits: &mut ShortCircuits,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::OptionalCallKind;

        let loc = expr.loc().dupe();
        self.record_member_read(expr);
        match expr.deref() {
            ExpressionInner::OptionalMember { loc: _, inner: _ } => {
                self.visit_optional_member(
                    can_refine_obj_prop,
                    loc,
                    expr,
                    BTreeMap::new(),
                    short_circuits,
                )?;
            }
            ExpressionInner::OptionalCall { loc: _, inner } => {
                let ast::expression::OptionalCall {
                    call:
                        ast::expression::Call {
                            callee,
                            targs,
                            arguments,
                            comments: _,
                        },
                    filtered_out: _,
                    optional,
                } = inner.as_ref();

                // TODO: Currently, optional call foo?.(...) is not modeled as NotR(MaybeR) on foo and
                // then call foo(...) at all. Before MethodT is un-entangled, let's not add the
                // non-maybe refinement on callee for now.
                let refi: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)> = BTreeMap::new();

                self.push_refinement_scope(empty_refinements());
                self.run(
                    |this| {
                        // The refinement made here is local to the call expression and won't
                        // escape. We do need to refine. Consider x?.(x), the x in the args position
                        // should read a refined value, because otherwise the function won't be
                        // called and the arguments won't be evaluated.
                        this.visit_optional_chain(
                            OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                            callee,
                            short_circuits,
                        )?;
                        if matches!(optional, OptionalCallKind::Optional) {
                            this.save_short_circuit(expr, short_circuits);
                        }
                        this.commit_refinement(refi);
                        if let Some(targs) = targs {
                            this.call_type_args(targs)?;
                        }
                        this.arg_list(arguments)
                    },
                    |this| {
                        this.pop_refinement_scope();
                        Ok(())
                    },
                )?;
                if let Some(assertion) = self.assertion_calls.get(callee.loc()).copied() {
                    if bare_assertion_call_always_throws(assertion, &arguments.arguments) {
                        self.raise_abrupt_completion(AbruptCompletion::Throw)?;
                    }
                } else {
                    self.havoc_current_env(
                        flow_common::refinement_invalidation::Reason::FunctionCall,
                        loc,
                    );
                }
            }
            ExpressionInner::Member {
                inner,
                loc: member_loc,
            } => {
                self.member(member_loc, inner)?;
            }
            ExpressionInner::Call {
                inner,
                loc: call_loc,
            } => {
                self.call(call_loc, inner)?;
            }
            _ => {
                self.expression(expr)?;
            }
        }
        Ok(())
    }

    fn member_expression_refinement_must_be_able_to_refine_base_object_to_non_maybe(
        &mut self,
        can_refine_obj_prop: OptionalChainingRefinement,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
    ) -> Result<(), AbruptCompletion> {
        self.with_optional_chain_short_circuits(expr, |this, short_circuits| {
            this.visit_optional_member(can_refine_obj_prop, loc, expr, refis, short_circuits)
        })
    }

    fn visit_optional_member(
        &mut self,
        can_refine_obj_prop: OptionalChainingRefinement,
        loc: ALoc,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
        refis: BTreeMap<Lookup, (ALoc, Refinement<ALoc>)>,
        short_circuits: &mut ShortCircuits,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::OptionalMemberKind;
        use flow_parser::ast::expression::member::Property as MemberProperty;

        let (member, optional_kind) = match expr.deref() {
            ExpressionInner::OptionalMember { loc: _, inner } => {
                let ast::expression::OptionalMember {
                    member,
                    filtered_out: _,
                    optional,
                } = inner.as_ref();
                (member, Some(optional))
            }
            ExpressionInner::Member { loc: _, inner } => (inner.as_ref(), None),
            _ => {
                panic!(
                    "member_expression_refinement can only be called on OptionalMember or Member"
                );
            }
        };
        let ast::expression::Member {
            object,
            property,
            comments: _,
        } = member;
        let optional = match optional_kind {
            Some(
                OptionalMemberKind::AssertNonnull { assertion_loc: _ }
                | OptionalMemberKind::Optional,
            ) => true,
            Some(OptionalMemberKind::NonOptional) | None => false,
        };

        if let Some(optional_kind) = optional_kind {
            self.visit_optional_chain(
                OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                object,
                short_circuits,
            )?;
            if matches!(optional_kind, OptionalMemberKind::Optional) {
                self.save_short_circuit(expr, short_circuits);
            }
        } else {
            // A plain member ends the chain of its object: in `(a?.b).c`, `.c` runs even when
            // `a?.b` stops.
            self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                object,
            )?;
        }

        let propname: Option<FlowSmolStr> = match property {
            MemberProperty::PropertyIdentifier(id) => Some(id.name.dupe()),
            MemberProperty::PropertyExpression(prop_expr) => match prop_expr.deref() {
                ExpressionInner::StringLiteral { inner, .. } => Some(inner.value.dupe()),
                ExpressionInner::NumberLiteral { inner, .. } => numeric_property_name(inner.value),
                _ => None,
            },
            MemberProperty::PropertyPrivateName(_) => None,
        };

        let refinement_key_opt = refinement_key::RefinementKey::of_expression(object);

        match refinement_key_opt {
            None => {
                self.member_property(property)?;
            }
            Some(refinement_key) => {
                if optional {
                    let mut refining_locs = empty_refining_locs();
                    refining_locs.insert(loc.dupe());
                    self.add_single_refinement(
                        &refinement_key,
                        refining_locs,
                        RefinementKind::NotR(Rc::new(RefinementKind::MaybeR)),
                    );
                }
                self.member_property(property)?;

                let mut refis = refis;
                match can_refine_obj_prop {
                    OptionalChainingRefinement::CanApplyPropTruthyRefi => {
                        if let Some(propname) = propname {
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(loc.dupe());
                            refis = self.extend_refinement(
                                &refinement_key,
                                refining_locs,
                                RefinementKind::PropTruthyR {
                                    propname,
                                    loc: loc.dupe(),
                                },
                                refis,
                            );
                        }
                    }
                    OptionalChainingRefinement::CanApplyPropNonNullishRefi => {
                        if let Some(propname) = propname {
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(loc.dupe());
                            refis = self.extend_refinement(
                                &refinement_key,
                                refining_locs,
                                RefinementKind::NotR(Rc::new(RefinementKind::PropNullishR {
                                    propname,
                                    loc: loc.dupe(),
                                })),
                                refis,
                            );
                        }
                    }
                    OptionalChainingRefinement::CanApplyPropNonVoidRefi => {
                        if let Some(propname) = propname {
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(loc.dupe());
                            refis = self.extend_refinement(
                                &refinement_key,
                                refining_locs,
                                RefinementKind::PropNonVoidR {
                                    propname,
                                    loc: loc.dupe(),
                                },
                                refis,
                            );
                        }
                    }
                    OptionalChainingRefinement::CanApplyPropIsExactlyNullRefi => {
                        if let Some(propname) = propname {
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(loc.dupe());
                            refis = self.extend_refinement(
                                &refinement_key,
                                refining_locs,
                                RefinementKind::PropIsExactlyNullR {
                                    propname,
                                    loc: loc.dupe(),
                                },
                                refis,
                            );
                        }
                    }
                }

                self.commit_refinement(refis);
            }
        }
        Ok(())
    }

    fn expression_refinement(
        &mut self,
        expression: &Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.handle_array_providers(expression);
        let loc = expression.loc().dupe();
        match expression.deref() {
            ExpressionInner::Identifier { inner, loc, .. } => {
                self.identifier_refinement(loc, inner.name.dupe());
            }
            ExpressionInner::Logical { inner, .. } => {
                self.logical_refinement(inner.operator, &inner.left, &inner.right)?;
            }
            ExpressionInner::Assignment { inner, loc, .. } => {
                self.assignment(loc, inner)?;
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(loc.dupe());
                self.add_refinement_to_expr(
                    expression,
                    refining_locs,
                    env_api::RefinementKind::TruthyR,
                );
            }
            ExpressionInner::Binary { inner, loc, .. } => {
                self.binary_refinement(loc.dupe(), inner)?;
            }
            ExpressionInner::Call { inner, loc, .. } => {
                self.call_refinement(loc.dupe(), inner)?;
            }
            ExpressionInner::OptionalCall { inner, loc, .. } => {
                self.expression(expression)?;
                self.latent_call_refinement(loc.dupe(), expression.dupe(), &inner.call);
            }
            ExpressionInner::Unary { inner, loc, .. } => {
                self.unary_refinement(loc, inner)?;
            }
            ExpressionInner::Member { .. } | ExpressionInner::OptionalMember { .. } => {
                // Add a PropTruthy refinement to the object and a
                // Truthy heap refinement to the access
                let refis = match refinement_key::RefinementKey::of_expression(expression) {
                    None => BTreeMap::new(),
                    Some(key) => {
                        let mut refining_locs = empty_refining_locs();
                        refining_locs.insert(loc.dupe());
                        self.start_refinement(&key, refining_locs, env_api::RefinementKind::TruthyR)
                    }
                };
                self.record_member_read(expression);
                // Over here, optional chaining appears directly at the truthy refinement position,
                // so the following holds
                self.member_expression_refinement_must_be_able_to_refine_base_object_to_non_maybe(
                    OptionalChainingRefinement::CanApplyPropTruthyRefi,
                    loc,
                    expression,
                    refis,
                )?;
            }
            ExpressionInner::Array { .. }
            | ExpressionInner::ArrowFunction { .. }
            | ExpressionInner::AsConstExpression { .. }
            | ExpressionInner::AsExpression { .. }
            | ExpressionInner::Class { .. }
            | ExpressionInner::Conditional { .. }
            | ExpressionInner::Function { .. }
            | ExpressionInner::Import { .. }
            | ExpressionInner::JSXElement { .. }
            | ExpressionInner::JSXFragment { .. }
            | ExpressionInner::StringLiteral { .. }
            | ExpressionInner::NumberLiteral { .. }
            | ExpressionInner::BooleanLiteral { .. }
            | ExpressionInner::NullLiteral { .. }
            | ExpressionInner::RegExpLiteral { .. }
            | ExpressionInner::BigIntLiteral { .. }
            | ExpressionInner::Match { .. }
            | ExpressionInner::ModuleRefLiteral { .. }
            | ExpressionInner::MetaProperty { .. }
            | ExpressionInner::New { .. }
            | ExpressionInner::Object { .. }
            | ExpressionInner::Record { .. }
            | ExpressionInner::Sequence { .. }
            | ExpressionInner::Super { .. }
            | ExpressionInner::TaggedTemplate { .. }
            | ExpressionInner::TemplateLiteral { .. }
            | ExpressionInner::TypeCast { .. }
            | ExpressionInner::TSSatisfies { .. }
            | ExpressionInner::This { .. }
            | ExpressionInner::Update { .. }
            | ExpressionInner::Yield { .. } => {
                self.expression(expression)?;
            }
        }
        Ok(())
    }

    fn chain_to_refinement(&self, chain: &RefinementChain) -> Refinement<ALoc> {
        match chain {
            RefinementChain::Base(refinement) => refinement.dupe(),
            RefinementChain::And(id1, id2) => {
                let chain1 = self
                    .env_state
                    .refinement_heap
                    .borrow()
                    .get(&RefinementId(*id1))
                    .unwrap()
                    .dupe();
                let Refinement {
                    refining_locs: locs1,
                    kind: ref1,
                } = self.chain_to_refinement(&chain1);
                let chain2 = self
                    .env_state
                    .refinement_heap
                    .borrow()
                    .get(&RefinementId(*id2))
                    .unwrap()
                    .dupe();
                let Refinement {
                    refining_locs: locs2,
                    kind: ref2,
                } = self.chain_to_refinement(&chain2);
                let mut refining_locs = locs1;
                refining_locs.extend(locs2);
                Refinement {
                    refining_locs,
                    kind: env_api::RefinementKind::AndR(Rc::new(ref1), Rc::new(ref2)),
                }
            }
            RefinementChain::Or(id1, id2) => {
                let chain1 = self
                    .env_state
                    .refinement_heap
                    .borrow()
                    .get(&RefinementId(*id1))
                    .unwrap()
                    .dupe();
                let Refinement {
                    refining_locs: locs1,
                    kind: ref1,
                } = self.chain_to_refinement(&chain1);
                let chain2 = self
                    .env_state
                    .refinement_heap
                    .borrow()
                    .get(&RefinementId(*id2))
                    .unwrap()
                    .dupe();
                let Refinement {
                    refining_locs: locs2,
                    kind: ref2,
                } = self.chain_to_refinement(&chain2);
                let mut refining_locs = locs1;
                refining_locs.extend(locs2);
                Refinement {
                    refining_locs,
                    kind: env_api::RefinementKind::OrR(Rc::new(ref1), Rc::new(ref2)),
                }
            }
            RefinementChain::Not(id) => {
                let inner_chain = self
                    .env_state
                    .refinement_heap
                    .borrow()
                    .get(&RefinementId(*id))
                    .unwrap()
                    .dupe();
                let Refinement {
                    refining_locs: locs,
                    kind: ref_kind,
                } = self.chain_to_refinement(&inner_chain);
                Refinement {
                    refining_locs: locs,
                    kind: env_api::RefinementKind::NotR(Rc::new(ref_kind)),
                }
            }
        }
    }

    fn refinement_of_id(&self, id: RefinementId) -> Refinement<ALoc> {
        let chain = self
            .env_state
            .refinement_heap
            .borrow()
            .get(&id)
            .unwrap()
            .dupe();
        self.chain_to_refinement(&chain)
    }

    fn handle_array_providers(
        &mut self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) {
        use env_api::DefLocType;
        use env_api::EnvEntry;
        use env_api::EnvKey;
        use flow_common::reason::mk_reason;

        let loc = expr.loc();
        if self.provider_info.is_array_provider(loc) {
            let reason = mk_reason(None, expr.loc().dupe());
            let key = EnvKey::new(DefLocType::ArrayProviderLoc, loc.dupe());
            self.env_state
                .write_entries
                .insert(key, EnvEntry::AssigningWrite(reason));
        }
    }

    fn hoist_annotations<F, R>(&mut self, f: F) -> R
    where
        F: FnOnce(&mut Self) -> R,
    {
        let visiting_hoisted_type = self.env_state.visiting_hoisted_type;
        self.env_state.visiting_hoisted_type = true;
        let result = f(self);
        self.env_state.visiting_hoisted_type = visiting_hoisted_type;
        result
    }

    fn jsx_function_call(&mut self, loc: ALoc) -> Result<(), AbruptCompletion> {
        use flow_common::options::JsxMode;
        use flow_common::options::ReactRuntime;
        let jsx_base_name = self.env_state.jsx_base_name.dupe();
        match (self.cx.react_runtime(), jsx_base_name, self.cx.jsx()) {
            (ReactRuntime::Classic, Some(name), JsxMode::JsxReact) => {
                self.any_identifier(loc, &name);
            }
            (_, Some(name), JsxMode::JsxPragma(_, _)) => {
                self.any_identifier(loc, &name);
            }
            (_, None, JsxMode::JsxPragma(_, ref ast)) => {
                self.expression(ast)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn statements_with_bindings(
        &mut self,
        loc: ALoc,
        bindings: flow_analysis::bindings::Bindings<ALoc>,
        statements: &[flow_parser::ast::statement::Statement<ALoc, ALoc>],
    ) -> Option<AbruptCompletion> {
        self.report_duplicate_imports(&bindings);
        self.with_bindings(true, loc, bindings, |resolver| {
            let completion = resolver.run_to_completion(|r| r.statement_list(statements));
            Ok(completion)
        })
        .unwrap_or_default()
    }

    /// Reports an import of a name that an earlier import binds, even when one imports a type and
    /// the other a value. The error points to the first binding of the name in a namespace the
    /// import populates, as the rebinding check's error does, so that a pair it already reports is
    /// reported once.
    fn report_duplicate_imports(&mut self, bindings: &Bindings<ALoc>) {
        for (key, (_, entries)) in bindings.to_map() {
            let VarKey::Name(name) = key else {
                continue;
            };
            for (i, (loc, kind)) in entries.iter().enumerate() {
                let earlier = &entries[..i];
                if !kind.is_import() {
                    continue;
                }
                let Some(first_import) = earlier
                    .iter()
                    .find(|(_, earlier_kind)| earlier_kind.is_import())
                else {
                    continue;
                };
                let (def_loc, _) = [Namespace::Value, Namespace::Type]
                    .iter()
                    .filter(|namespace| kind.namespaces().contains(namespace))
                    .find_map(|namespace| {
                        earlier
                            .iter()
                            .find(|(_, earlier_kind)| earlier_kind.namespaces().contains(namespace))
                    })
                    .unwrap_or(first_import);
                Fl::add_output(
                    self.cx,
                    ErrorMessage::EBindingError(Box::new((
                        BindingError::ENameAlreadyBound,
                        loc.dupe(),
                        flow_common::reason::Name::new(name.dupe()),
                        def_loc.dupe(),
                    ))),
                );
            }
        }
    }

    /// Reports a function type parameter whose name an earlier parameter of the same function
    /// type binds, as TypeScript does.
    fn report_duplicate_function_type_params(
        &mut self,
        params: &ast::types::function::Params<ALoc, ALoc>,
    ) {
        let mut labels: HashMap<FlowSmolStr, ALoc> = HashMap::new();
        let names = params
            .params
            .iter()
            .chain(params.rest.iter().map(|rest| &rest.argument))
            .flat_map(|param| match &param.param {
                ast::types::function::ParamKind::Labeled { name, .. } => {
                    vec![(name.name.dupe(), name.loc.dupe())]
                }
                ast::types::function::ParamKind::Destructuring(pattern) => {
                    ast_utils::fold_bindings_of_pattern(
                        Vec::new(),
                        pattern,
                        &mut |mut names, id| {
                            names.push((id.name.dupe(), id.loc.dupe()));
                            names
                        },
                    )
                }
                ast::types::function::ParamKind::Anonymous(_) => Vec::new(),
            });
        for (name, loc) in names {
            match labels.get(&name) {
                Some(def_loc) => Fl::add_output(
                    self.cx,
                    ErrorMessage::EBindingError(Box::new((
                        BindingError::ENameAlreadyBound,
                        loc,
                        flow_common::reason::Name::new(name),
                        def_loc.dupe(),
                    ))),
                ),
                None => {
                    labels.insert(name, loc);
                }
            }
        }
    }

    fn statements_with_global_bindings(
        &mut self,
        loc: ALoc,
        bindings: Bindings<ALoc>,
        statements: &[flow_parser::ast::statement::Statement<ALoc, ALoc>],
        augmentation_module: Option<&str>,
    ) -> Option<AbruptCompletion> {
        use flow_analysis::bindings::Namespace;

        let mut value_names = FlowOrdSet::new();
        let mut type_names = FlowOrdSet::new();
        for (key, (_, entries)) in bindings.to_map() {
            let VarKey::Name(name) = key else {
                continue;
            };
            let mut has_value = false;
            let mut has_type = false;
            for (_, kind) in entries.iter() {
                let namespaces = kind.namespaces();
                if namespaces.contains(&Namespace::Value) {
                    has_value = true;
                }
                if namespaces.contains(&Namespace::Type)
                    || *kind == BindingsKind::DeclaredNamespace
                    || (!self.is_ts && namespaces.contains(&Namespace::Value))
                {
                    has_type = true;
                }
            }
            if has_value
                || self
                    .cx
                    .has_augmentation_target_value(augmentation_module, &name)
            {
                value_names.insert(name.dupe());
            }
            if has_type
                || self
                    .cx
                    .has_augmentation_target_type(augmentation_module, &name)
            {
                type_names.insert(name.dupe());
            }
        }
        let mk_global = |this: &mut Self, name: &FlowSmolStr, kind: BindingsKind| {
            let key = VarKey::Name(name.dupe());
            let val = ssa_val::global(&mut this.cache.borrow_mut(), name.dupe());
            let entry = EnvVal::new(EnvValInner {
                id: this.env_state.env.add_binding(&key, val.dupe()),
                havoc: val,
                writes_by_closure_provider_val: None,
                def_loc: None,
                invalidated_by_call: true,
                invalidated_by_all: true,
                kind,
                kind_at_loc: BTreeMap::new(),
            });
            (key, entry)
        };
        let value_globals: BTreeMap<_, _> = value_names
            .iter()
            .map(|name| {
                // Value-only globals carry `DeclaredVar` so TS type lookups skip them and keep
                // seeing outer `TsImport` / namespace / top-level global type bindings.
                let kind = if type_names.contains(name) {
                    BindingsKind::Var
                } else {
                    BindingsKind::DeclaredVar
                };
                mk_global(self, name, kind)
            })
            .collect();
        let type_globals: BTreeMap<_, _> = type_names
            .iter()
            .map(|name| mk_global(self, name, BindingsKind::Var))
            .collect();
        let snapshot = self
            .env_state
            .env
            .push_new_bindings(value_globals, type_globals);
        let saved_exclude_value_syms =
            std::mem::replace(&mut self.env_state.exclude_value_syms, value_names);
        let saved_exclude_type_syms =
            std::mem::replace(&mut self.env_state.exclude_type_syms, type_names);
        let result = self.statements_with_bindings(loc, bindings, statements);
        self.env_state.exclude_value_syms = saved_exclude_value_syms;
        self.env_state.exclude_type_syms = saved_exclude_type_syms;
        self.pop_env(snapshot);
        result
    }

    /// Reports a `declare function` whose name an implementation in the same scope binds. When the
    /// implementation comes first, the rebinding check reports the declaration instead.
    fn report_declared_function_implementation(&mut self, id: &ast::Identifier<ALoc, ALoc>) {
        let env_val = self.env_read(&id.name);
        if env_val.kind != BindingsKind::DeclaredFunction {
            return;
        }
        let Some(implementation_loc) = env_val
            .kind_at_loc
            .iter()
            .find_map(|(loc, kind)| (*kind == BindingsKind::Function).then_some(loc))
        else {
            return;
        };
        Fl::add_output(
            self.cx,
            ErrorMessage::EBindingError(Box::new((
                BindingError::ENameAlreadyBound,
                id.loc.dupe(),
                flow_common::reason::Name::new(id.name.dupe()),
                implementation_loc.dupe(),
            ))),
        );
    }

    fn synthesize_read(&self, name: &FlowSmolStr) -> env_api::Read<ALoc> {
        let env_val = self.env_read(name);
        let v = if self.env_state.visiting_hoisted_type {
            env_val.havoc.dupe()
        } else {
            self.env_state.env.val(&env_val)
        };
        ssa_val::simplify(
            &mut *self.simplify_cache.borrow_mut(),
            env_val.def_loc.dupe(),
            ssa_val::ValBindingKind::SourceLevelBinding(env_val.kind),
            Some(name.dupe()),
            &v,
        )
    }

    fn visit_program(&mut self, program: &Program<ALoc, ALoc>) -> Option<AbruptCompletion> {
        let ast::Program {
            loc,
            statements,
            interpreter: _,
            comments: _,
            all_comments: _,
        } = program;
        let loc = loc.dupe();
        use flow_analysis::hoister::Hoister;
        use flow_parser::ast_visitor::AstVisitor;
        let mut hoist = Hoister::new(self.enable_enums, true);
        let Ok(()) = hoist.program(program);
        let bindings = hoist.into_bindings();
        self.statements_with_bindings(loc, bindings, statements)
    }
}

// =============================================================================
// AstVisitor implementation for NameResolver
// =============================================================================

impl<'ast, 'a, Cx: Context, Fl: Flow<Cx = Cx>>
    AstVisitor<'ast, ALoc, ALoc, &'ast ALoc, AbruptCompletion> for NameResolver<'a, Cx, Fl>
{
    fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
        loc
    }

    fn normalize_type(type_: &'ast ALoc) -> &'ast ALoc {
        type_
    }

    fn type_(
        &mut self,
        t: &flow_parser::ast::types::Type<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        match t.deref() {
            TypeInner::Infer { loc, inner } if !self.env_state.in_conditional_type_extends => {
                Fl::add_output(self.cx, ErrorMessage::EInvalidInfer(loc.dupe()));
                let ast::types::Infer {
                    tparam,
                    comments: _,
                } = inner.as_ref();
                let ast::types::TypeParam {
                    loc: _,
                    name,
                    bound: _,
                    bound_kind: _,
                    variance: _,
                    default: _,
                    const_: _,
                } = tparam;
                let name_loc = name.loc.dupe();
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, name_loc),
                    env_api::EnvEntry::NonAssigningWrite,
                );
                Ok(())
            }
            TypeInner::Any {
                loc: _,
                comments: _,
            }
            | TypeInner::Mixed {
                loc: _,
                comments: _,
            }
            | TypeInner::Empty {
                loc: _,
                comments: _,
            }
            | TypeInner::Void {
                loc: _,
                comments: _,
            }
            | TypeInner::Null {
                loc: _,
                comments: _,
            }
            | TypeInner::Symbol {
                loc: _,
                comments: _,
            }
            | TypeInner::Number {
                loc: _,
                comments: _,
            }
            | TypeInner::BigInt {
                loc: _,
                comments: _,
            }
            | TypeInner::String {
                loc: _,
                comments: _,
            }
            | TypeInner::Boolean {
                loc: _,
                raw: _,
                comments: _,
            }
            | TypeInner::Exists {
                loc: _,
                comments: _,
            }
            | TypeInner::Unknown {
                loc: _,
                comments: _,
            }
            | TypeInner::Never {
                loc: _,
                comments: _,
            }
            | TypeInner::Undefined {
                loc: _,
                comments: _,
            }
            | TypeInner::UniqueSymbol {
                loc: _,
                symbol_loc: _,
                comments: _,
            }
            | TypeInner::StringLiteral { loc: _, literal: _ }
            | TypeInner::NumberLiteral { loc: _, literal: _ }
            | TypeInner::BigIntLiteral { loc: _, literal: _ }
            | TypeInner::BooleanLiteral { loc: _, literal: _ }
            | TypeInner::Nullable { loc: _, inner: _ }
            | TypeInner::Array { loc: _, inner: _ }
            | TypeInner::Conditional { loc: _, inner: _ }
            | TypeInner::Infer { loc: _, inner: _ }
            | TypeInner::Typeof { loc: _, inner: _ }
            | TypeInner::Keyof { loc: _, inner: _ }
            | TypeInner::Renders { loc: _, inner: _ }
            | TypeInner::ReadOnly { loc: _, inner: _ }
            | TypeInner::Function { loc: _, inner: _ }
            | TypeInner::ConstructorType {
                loc: _,
                abstract_: _,
                inner: _,
            }
            | TypeInner::Component { loc: _, inner: _ }
            | TypeInner::Object { loc: _, inner: _ }
            | TypeInner::Interface { loc: _, inner: _ }
            | TypeInner::Generic { loc: _, inner: _ }
            | TypeInner::IndexedAccess { loc: _, inner: _ }
            | TypeInner::OptionalIndexedAccess { loc: _, inner: _ }
            | TypeInner::Union { loc: _, inner: _ }
            | TypeInner::Intersection { loc: _, inner: _ }
            | TypeInner::Tuple { loc: _, inner: _ }
            | TypeInner::TemplateLiteral { loc: _, inner: _ } => ast_visitor::type_default(self, t),
        }
    }

    fn binding_type_identifier(
        &mut self,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;
        use flow_typing_errors::intermediate_error_types::IncorrectType;

        let loc = ident.loc.dupe();
        let name = &ident.name;
        let env_val = self.type_env_read(name);
        let kind = env_val.kind;
        let def_loc = env_val.def_loc.dupe();
        let kind_at_loc = env_val.kind_at_loc.clone();
        let current_kind = kind_at_loc.get(&loc).copied();
        let reserved_keyword_error = if let Ok(keyword) = name.as_str().parse::<IncorrectType>() {
            if keyword.is_type_reserved() {
                match kind {
                    BindingsKind::Type { .. }
                    | BindingsKind::TypeParam
                    | BindingsKind::Interface { .. } => {
                        Some(ErrorMessage::EBindingError(Box::new((
                            BindingError::EReservedKeyword { keyword },
                            loc.dupe(),
                            flow_common::reason::Name::new(name.dupe()),
                            loc.dupe(),
                        ))))
                    }
                    _ => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        let error = match reserved_keyword_error {
            Some(error) => Some(error),
            None => match def_loc {
                // Identifiers with no binding can never reintroduce "cannot reassign binding" errors
                None => None,
                Some(ref def_loc_val) => match kind {
                    BindingsKind::Interface { .. }
                        if loc != *def_loc_val
                            && matches!(
                                kind_at_loc.get(&loc),
                                Some(BindingsKind::Interface { .. })
                            ) =>
                    {
                        // Both the existing binding and this declaration are interfaces:
                        // allow declaration merging. Record conflict for post-inference check
                        // and add AssigningWrite so name_def resolves this declaration.
                        let entry = self
                            .env_state
                            .interface_merge_conflicts
                            .entry(def_loc_val.dupe())
                            .or_insert_with(Vec::new);
                        entry.push(loc.dupe());
                        let reason =
                            VirtualReason::new(VirtualReasonDesc::RType(name.dupe()), loc.dupe());
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
                            env_api::EnvEntry::AssigningWrite(reason),
                        );
                        None
                    }
                    BindingsKind::DeclaredNamespace
                        if loc != *def_loc_val
                            && matches!(
                                kind_at_loc.get(&loc),
                                Some(BindingsKind::Interface { .. })
                            ) =>
                    {
                        // TypeScript-style declaration merging: an interface
                        // declaration with the same name as a declared
                        // namespace is allowed and merges into the namespace's
                        // type side. Add an AssigningWrite for this loc so
                        // name_def resolves the interface declaration.
                        let reason =
                            VirtualReason::new(VirtualReasonDesc::RType(name.dupe()), loc.dupe());
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
                            env_api::EnvEntry::AssigningWrite(reason),
                        );
                        None
                    }
                    BindingsKind::DeclaredClass
                        if loc != *def_loc_val
                            && matches!(current_kind, Some(BindingsKind::Interface { .. })) =>
                    {
                        // TS-style declaration merging: a `declare class` and a same-named
                        // `interface` merge into a single class type. Record the conflict so
                        // the typing layer can fold interface members into the class's
                        // InstanceT prop maps, and add an AssigningWrite so name_def
                        // actually resolves the interface body (its prop ids must land in
                        // the registry).
                        let entry = self
                            .env_state
                            .declare_class_interface_merge_conflicts
                            .entry(def_loc_val.dupe())
                            .or_insert_with(Vec::new);
                        entry.push(loc.dupe());
                        let reason =
                            VirtualReason::new(VirtualReasonDesc::RType(name.dupe()), loc.dupe());
                        self.env_state.write_entries.insert(
                            env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
                            env_api::EnvEntry::AssigningWrite(reason),
                        );
                        None
                    }
                    BindingsKind::Class | BindingsKind::DeclaredClass
                        if loc != *def_loc_val
                            && matches!(
                                current_kind,
                                Some(BindingsKind::Interface { .. })
                                    | Some(BindingsKind::Type {
                                        type_only_namespace: true,
                                        ..
                                    })
                            ) =>
                    {
                        // TS-style declaration merging: interfaces and type-only
                        // `declare namespace`s may coexist with classes/declare
                        // classes while the class remains the canonical type binding.
                        // The namespace's type members are folded into the class via
                        // name_def's `namespace_types` plumbing and `wrap_with_namespace_types`.
                        None
                    }
                    BindingsKind::Type {
                        type_only_namespace: true,
                        ..
                    } if loc != *def_loc_val
                        && matches!(
                            current_kind,
                            Some(BindingsKind::Type {
                                type_only_namespace: true,
                                ..
                            })
                        ) =>
                    {
                        None
                    }
                    _ if loc != *def_loc_val
                        && match current_kind {
                            Some(current_kind) => kind.can_coexist(&current_kind),
                            None => false,
                        } =>
                    {
                        None
                    }
                    BindingsKind::Type { .. }
                    | BindingsKind::TypeParam
                    | BindingsKind::Interface { .. }
                    | BindingsKind::DeclaredClass
                    | BindingsKind::DeclaredVar
                    | BindingsKind::DeclaredLet
                    | BindingsKind::DeclaredConst
                        if loc != *def_loc_val =>
                    {
                        // Types are already bound in hoister,
                        // so we only check for rebind in different locations.
                        Some(ErrorMessage::EBindingError(Box::new((
                            BindingError::ENameAlreadyBound,
                            loc.dupe(),
                            flow_common::reason::Name::new(name.dupe()),
                            def_loc_val.dupe(),
                        ))))
                    }
                    BindingsKind::Type { .. }
                    | BindingsKind::TypeParam
                    | BindingsKind::Interface { .. } => None,
                    BindingsKind::Var
                    | BindingsKind::Const
                    | BindingsKind::Let
                    | BindingsKind::Class
                    | BindingsKind::Enum
                    | BindingsKind::Record
                    | BindingsKind::Function
                    | BindingsKind::Component
                    | BindingsKind::Parameter
                    | BindingsKind::ComponentParameter
                    | BindingsKind::Import { .. }
                    | BindingsKind::TsImport => Some(ErrorMessage::EBindingError(Box::new((
                        BindingError::ENameAlreadyBound,
                        loc.dupe(),
                        flow_common::reason::Name::new(name.dupe()),
                        def_loc_val.dupe(),
                    )))),
                    _ => None,
                },
            },
        };
        if let Some(err) = error {
            let is_reserved_keyword = matches!(
                &err,
                ErrorMessage::EBindingError(deref!((
                    BindingError::EReservedKeyword { .. },
                    _,
                    _,
                    _
                )))
            );
            Fl::add_output(self.cx, err);
            if !is_reserved_keyword {
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc.dupe()),
                    env_api::EnvEntry::NonAssigningWrite,
                );
            }
        }
        if kind == BindingsKind::TypeParam {
            self.env_state.env.set_val(&env_val, env_val.havoc.dupe());
        }
        ast_visitor::identifier_default(self, ident)
    }

    fn function_identifier(
        &mut self,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // The parent flow_ast_mapper treats functions as Vars, but in Flow
        // (not JS, Flow) they have special behavior with functions.
        let loc = ident.loc.dupe();
        let x = &ident.name;
        self.bind_pattern_identifier_customized(
            PatternWriteKind::FunctionBinding,
            loc,
            x,
            ssa_val::one,
        );
        ast_visitor::identifier_default(self, ident)
    }

    fn component_identifier(
        &mut self,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let loc = ident.loc.dupe();
        let x = &ident.name;
        self.bind_pattern_identifier_customized(
            PatternWriteKind::ComponentBinding,
            loc,
            x,
            ssa_val::one,
        );
        ast_visitor::identifier_default(self, ident)
    }

    // Override the object type constuctor to disable the EReferenceInAnnotation check
    // since this is a common and safe way to encode recursive object types.
    fn object_type(
        &mut self,
        ot: &flow_parser::ast::types::Object<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let old_val = std::mem::take(&mut self.env_state.current_bindings);
        let result = ast_visitor::object_type_default(self, ot);
        self.env_state.current_bindings = old_val;
        result
    }

    // An object type property is static only as a member of a `declare class`.
    fn object_property_type(
        &mut self,
        prop: &flow_parser::ast::types::object::NormalProperty<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if prop.static_ {
            self.in_static_member(|this| ast_visitor::object_property_type_default(this, prop))
        } else {
            ast_visitor::object_property_type_default(self, prop)
        }
    }

    // A computed key in a type is never evaluated. A name in it, or a property
    // read off one, is only read, and the checker reads it the way `typeof` does.
    // Visiting via `self.expression` rather than `self.object_key` avoids creating
    // an `ExpressionLoc` def that would evaluate the key without `as_const` and
    // poison `cx.node_cache()` (e.g. generalizing `[-1]` to `number`).
    fn object_property_type_key(
        &mut self,
        key: &flow_parser::ast::expression::object::Key<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        match key {
            ast::expression::object::Key::Computed(computed) => {
                self.expression(&computed.expression)
            }
            ast::expression::object::Key::StringLiteral(_)
            | ast::expression::object::Key::NumberLiteral(_)
            | ast::expression::object::Key::BigIntLiteral(_)
            | ast::expression::object::Key::Identifier(_)
            | ast::expression::object::Key::PrivateName(_) => self.object_key(key),
        }
    }

    fn object_indexer_property_type(
        &mut self,
        indexer: &flow_parser::ast::types::object::Indexer<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if indexer.static_ {
            self.in_static_member(|this| {
                ast_visitor::object_indexer_property_type_default(this, indexer)
            })
        } else {
            ast_visitor::object_indexer_property_type_default(self, indexer)
        }
    }

    fn object_internal_slot_property_type(
        &mut self,
        slot: &flow_parser::ast::types::object::InternalSlot<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if slot.static_ {
            self.in_static_member(|this| {
                ast_visitor::object_internal_slot_property_type_default(this, slot)
            })
        } else {
            ast_visitor::object_internal_slot_property_type_default(self, slot)
        }
    }

    fn object_call_property_type(
        &mut self,
        call_prop: &flow_parser::ast::types::object::CallProperty<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if call_prop.static_ {
            self.in_static_member(|this| {
                ast_visitor::object_call_property_type_default(this, call_prop)
            })
        } else {
            ast_visitor::object_call_property_type_default(self, call_prop)
        }
    }

    fn call_type_arg(
        &mut self,
        t: &flow_parser::ast::expression::CallTypeArg<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if flow_parser::ast_utils::implicit_call_type_arg_loc(self.is_ts, t).is_some() {
            return Ok(());
        }
        ast_visitor::call_type_arg_default(self, t)
    }

    fn type_identifier_reference(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let env_val = self.type_env_read(&id.name);
        if self.env_state.in_param_default {
            self.error_on_reference_to_currently_declared_id_in_default(id, env_val);
        } else {
            self.error_on_reference_to_currently_declared_id(id, env_val);
        }
        ast_visitor::type_identifier_reference_default(self, id)
    }

    /// `type_identifier` is the funnel through which type-position identifier
    /// references reach the visitor (super.type_identifier_reference ->
    /// super.type_identifier -> self.identifier in ast_visitor). We override
    /// it here to record the read against the type namespace instead of the
    /// value namespace, so a name like `A` used at `let x: A` resolves to
    /// the interface (when `const A = 1; interface A {}`) rather than the const.
    fn type_identifier(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let loc = id.loc.dupe();
        let name = id.name.dupe();
        self.any_type_identifier(loc, &name);
        Ok(())
    }

    fn typeof_identifier(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let env_val = self.env_read(&id.name);
        self.error_on_reference_to_currently_declared_id(id, env_val);
        let loc = id.loc.dupe();
        let name = id.name.dupe();
        self.any_identifier(loc, &name);
        Ok(())
    }

    fn this_expression(
        &mut self,
        loc: &ALoc,
        _this: &flow_parser::ast::expression::This<ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.any_identifier(loc.dupe(), &FlowSmolStr::new_inline("this"));
        Ok(())
    }

    fn super_expression(
        &mut self,
        loc: &ALoc,
        _super: &flow_parser::ast::expression::Super<ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.any_identifier(loc.dupe(), &FlowSmolStr::new_inline("super"));
        Ok(())
    }

    fn identifier(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let loc = id.loc.dupe();
        let x = &id.name;
        if self.env_state.in_param_default {
            let env_val = self.env_read(x);
            self.error_on_reference_to_currently_declared_id_in_default(id, env_val);
        }
        self.any_identifier(loc, x);
        ast_visitor::identifier_default(self, id)
    }

    fn untyped_identifier(
        &mut self,
        id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let loc = id.loc.dupe();
        let x = &id.name;
        self.any_identifier(loc, x);
        ast_visitor::untyped_identifier_default(self, id)
    }

    fn generic_identifier_type(
        &mut self,
        mut git: &flow_parser::ast::types::generic::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::types::generic::Identifier;

        let mut qualified = false;
        loop {
            match git {
                Identifier::Unqualified(i) => {
                    // A qualified type name `X.T` inside `var X: X.T` reads a member of a
                    // type-only namespace merged into `X`, not `X`'s own value annotation.
                    if qualified
                        && self.type_env_read_opt(&i.name).is_some_and(|env_val| {
                            env_val.kind_at_loc.values().any(|k| {
                                matches!(
                                    k,
                                    BindingsKind::Type {
                                        imported: false,
                                        type_only_namespace: true,
                                    }
                                )
                            })
                        })
                    {
                        self.type_identifier(i)?;
                    } else {
                        self.type_identifier_reference(i)?;
                    }
                    return Ok(());
                }
                Identifier::Qualified(qual) => {
                    qualified = true;
                    let ast::types::generic::Qualified {
                        loc: _,
                        qualification,
                        id: _,
                    } = qual.as_ref();
                    git = qualification;
                }
                Identifier::ImportTypeAnnot(_) => {
                    return Ok(());
                }
            }
        }
    }

    fn jsx_element_name_identifier(
        &mut self,
        ident: &flow_parser::ast::jsx::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::jsx::Identifier {
            loc,
            name,
            comments: _,
        } = ident;
        self.any_identifier(loc.dupe(), name);
        Ok(())
    }

    fn jsx_element_name_namespaced(
        &mut self,
        _ns: &flow_parser::ast::jsx::NamespacedName<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // TODO: what identifiers does `<foo:bar />` read?
        Ok(())
    }

    fn jsx_member_expression(
        &mut self,
        jsx_mem_expr: &flow_parser::ast::jsx::MemberExpression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::Identifier;
        use flow_parser::ast::expression;
        use flow_parser::ast::expression::member;
        use flow_parser::ast::jsx::member_expression;

        fn obj_to_expr(
            obj: &member_expression::Object<ALoc, ALoc>,
        ) -> expression::Expression<ALoc, ALoc> {
            match obj {
                member_expression::Object::Identifier(jsx_id) => {
                    let ast::jsx::Identifier {
                        loc,
                        name,
                        comments,
                    } = jsx_id;
                    let id_loc = loc.dupe();
                    expression::Expression::new(expression::ExpressionInner::Identifier {
                        loc: id_loc.dupe(),
                        inner: Identifier::new(IdentifierInner {
                            loc: id_loc,
                            name: name.dupe(),
                            comments: comments.dupe(),
                        }),
                    })
                }
                member_expression::Object::MemberExpression(mem_expr) => {
                    let ast::jsx::MemberExpression {
                        loc,
                        object,
                        property,
                    } = mem_expr.as_ref();
                    let ast::jsx::Identifier {
                        loc: prop_loc,
                        name,
                        comments,
                    } = property;
                    expression::Expression::new(expression::ExpressionInner::Member {
                        loc: loc.dupe(),
                        inner: Arc::new(expression::Member {
                            object: obj_to_expr(object),
                            property: member::Property::PropertyIdentifier(Identifier::new(
                                IdentifierInner {
                                    loc: prop_loc.dupe(),
                                    name: name.dupe(),
                                    comments: comments.dupe(),
                                },
                            )),
                            comments: None,
                        }),
                    })
                }
            }
        }

        let ast::jsx::MemberExpression {
            loc,
            object,
            property,
        } = jsx_mem_expr;
        let wrapped_obj = member_expression::Object::MemberExpression(Arc::new(
            flow_parser::ast::jsx::MemberExpression {
                loc: loc.dupe(),
                object: object.clone(),
                property: property.clone(),
            },
        ));
        let expr = obj_to_expr(&wrapped_obj);
        self.expression(&expr)?;
        Ok(())
    }

    fn pattern(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;

        let ploc = pattern.loc().dupe();
        if flow_parser::ast_utils::pattern_has_binding(pattern) {
            let reason = VirtualReason::new(None, ploc.dupe());
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::PatternLoc, ploc),
                env_api::EnvEntry::AssigningWrite(reason),
            );
        }
        match pattern {
            ast::pattern::Pattern::Object { loc: _, inner: _ }
            | ast::pattern::Pattern::Array { loc: _, inner: _ }
            | ast::pattern::Pattern::Identifier { loc: _, inner: _ }
            | ast::pattern::Pattern::Expression { loc: _, inner: _ } => {
                ast_visitor::pattern_default(self, kind, pattern)
            }
        }
    }

    fn pattern_identifier(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let loc = ident.loc.dupe();
        let x = &ident.name;
        let pattern_write_kind = variable_declaration_binding_kind_to_pattern_write_kind(kind);
        self.bind_pattern_identifier_customized(pattern_write_kind, loc, x, ssa_val::one);
        ast_visitor::identifier_default(self, ident)
    }

    fn pattern_array_element(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        elem: &flow_parser::ast::pattern::array::NormalElement<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::pattern::array::NormalElement {
            loc: _,
            argument,
            default,
        } = elem;
        // Flip order compared to base class
        self.default_opt(default.as_ref())?;
        self.pattern_array_element_pattern(kind, argument)?;
        Ok(())
    }

    // Override pattern_object_property to detect SELF-references in pattern-inline defaults.
    // For {a = a}, check if a's default references a itself (self-reference) - ERROR.
    // For {a, b = a}, b's default references a, not b - OK (not a self-reference).
    // For {a = b, b}, a's default references b - handled by reference-before-declaration.
    // We only check for self-references here; forward references are caught elsewhere.
    fn pattern_object_property(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        prop: &flow_parser::ast::pattern::object::NormalProperty<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::pattern::object::NormalProperty {
            loc: _,
            key,
            pattern,
            default,
            shorthand: _,
        } = prop;
        self.pattern_object_property_key(kind, key)?;
        self.pattern_object_property_pattern(kind, pattern)?;
        if let Some(default_expr) = default {
            self.visit_default_with_pattern_bindings(pattern, default_expr)?;
        }
        Ok(())
    }

    // A default runs only when the value it replaces is `undefined`, so the code after it
    // also runs with the state from before it, as after the right side of `??`.
    fn default_opt(
        &mut self,
        default: Option<&'ast Expression<ALoc, ALoc>>,
    ) -> Result<(), AbruptCompletion> {
        let Some(default) = default else {
            return Ok(());
        };
        let skipped_env = self.env_snapshot();
        self.run_to_completion(|this| this.expression(default));
        self.merge_self_env(&skipped_env);
        Ok(())
    }

    fn function_param(
        &mut self,
        param: &flow_parser::ast::function::Param<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let (argument, default) = match param {
            flow_parser::ast::function::Param::RegularParam {
                loc: _,
                argument,
                default,
            } => (argument, default),
            flow_parser::ast::function::Param::ParamProperty {
                loc: _,
                property: _,
            } => {
                // Skip parameter properties, they are not supported
                return Ok(());
            }
        };
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.param(argument.loc()) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        self.visit_function_or_component_param_pattern(false, argument.loc().dupe(), argument);
        ast_visitor::function_param_pattern_default(self, argument)?;
        if let Some(default_expr) = default {
            self.visit_default_with_pattern_bindings(argument, default_expr)?;
        }
        Ok(())
    }

    // Order of evaluation matters
    fn assignment(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Assignment<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_common::reason::mk_reason;
        use flow_parser::ast::expression::AssignmentOperator as Operator;
        use flow_parser::ast::expression::Expression;
        use flow_parser::ast::expression::ExpressionInner;
        use flow_parser::ast::expression::member::Property as MemberProperty;
        use flow_parser::ast::pattern::Pattern;

        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.assignment(loc) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        let assign_loc = loc.dupe();
        let ast::expression::Assignment {
            operator,
            left: original_left,
            right,
            comments: _,
        } = expr;
        let (left, _) = ast_utils::unwrap_nonnull_lhs(original_left);
        let left_loc = left.loc().dupe();
        if let Pattern::Expression {
            loc: _,
            inner: member_expr,
        } = &*left
        {
            if let ExpressionInner::Member {
                loc: _,
                inner: member,
            } = &***member_expr
            {
                if let MemberProperty::PropertyExpression(prop_expr) = &member.property {
                    let prop_loc = prop_expr.loc().dupe();
                    let reason = mk_reason(None, prop_expr.loc().dupe());
                    self.env_state.write_entries.insert(
                        env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, prop_loc),
                        env_api::EnvEntry::AssigningWrite(reason),
                    );
                }
            }
        }

        match operator {
            None => match &*left {
                Pattern::Identifier { loc: _, inner: _ }
                | Pattern::Object { loc: _, inner: _ }
                | Pattern::Array { loc: _, inner: _ } => {
                    // given `x = e`, read e then write x
                    self.expression(right)?;
                    self.binding_pattern_track_object_destructuring(None, right.clone(), &left)?;
                }
                Pattern::Expression { loc: _, inner: e } => {
                    // given `o.x = e`, read o then read e
                    self.assign_expression(assign_loc, e, right)?;
                    self.check_field_initialized(e);
                    if let ExpressionInner::Member { loc, inner } = &***e {
                        self.mark_field_assigned(inner, loc.dupe());
                    }
                }
            },
            Some(
                Operator::PlusAssign
                | Operator::MinusAssign
                | Operator::MultAssign
                | Operator::ExpAssign
                | Operator::DivAssign
                | Operator::ModAssign
                | Operator::LShiftAssign
                | Operator::RShiftAssign
                | Operator::RShift3Assign
                | Operator::BitOrAssign
                | Operator::BitXorAssign
                | Operator::BitAndAssign,
            ) => {
                match &*left {
                    Pattern::Identifier { loc: _, inner } => {
                        // given `x += e`, read x then read e then write x
                        self.identifier(&inner.name)?;
                        self.expression(right)?;
                        self.assignment_pattern(&left)?;
                    }
                    Pattern::Expression { loc: _, inner: e } => {
                        // given `o.x += e`, read o then read e
                        self.pattern_expression(e)?;
                        self.assign_expression(assign_loc, e, right)?;
                    }
                    Pattern::Object { loc: _, inner: _ } | Pattern::Array { loc: _, inner: _ } => {}
                }
            }
            Some(op @ (Operator::OrAssign | Operator::AndAssign | Operator::NullishAssign)) => {
                let left_expr: Option<Expression<ALoc, ALoc>> = match &*left {
                    Pattern::Identifier {
                        loc: lhs_loc,
                        inner,
                    } => Some(Expression::new(ExpressionInner::Identifier {
                        loc: lhs_loc.dupe(),
                        inner: inner.name.dupe(),
                    })),
                    Pattern::Expression {
                        loc: lhs_loc,
                        inner,
                    } => {
                        if let ExpressionInner::Member { loc: _, inner: mem } = &***inner {
                            Some(Expression::new(ExpressionInner::Member {
                                loc: lhs_loc.dupe(),
                                inner: mem.clone(),
                            }))
                        } else {
                            None
                        }
                    }
                    Pattern::Object { loc: _, inner: _ } | Pattern::Array { loc: _, inner: _ } => {
                        None
                    }
                };

                self.push_refinement_scope(empty_refinements());

                match &left_expr {
                    None => {}
                    Some(left_expr) => match op {
                        Operator::OrAssign | Operator::AndAssign => {
                            self.expression_refinement(left_expr)?;
                        }
                        Operator::NullishAssign => {
                            self.expression(left_expr)?;
                            let mut refining_locs = empty_refining_locs();
                            refining_locs.insert(left_loc.dupe());
                            self.add_refinement_to_expr(
                                left_expr,
                                refining_locs,
                                RefinementKind::NotR(Rc::new(RefinementKind::MaybeR)),
                            );
                        }
                        _ => {}
                    },
                }

                let env1 = self.env_snapshot_without_latest_refinements();
                let env1_with_refinements = self.env_snapshot();
                match op {
                    Operator::NullishAssign | Operator::OrAssign => {
                        self.negate_new_refinements();
                    }
                    _ => {}
                }

                // The RHS is _only_ evaluated if the LHS fails its check. That means that patterns like
                // x || invariant(false) should propagate the truthy refinement to the next line. We keep track
                // of the completion state on the rhs to do that. If the LHS throws then the entire expression
                // throws, so there's no need to catch the exception from the LHS
                let rhs_completion_state = self.run_to_completion(|this| this.expression(right));
                match rhs_completion_state {
                    Some(AbruptCompletion::Throw) => {
                        self.reset_env(&env1_with_refinements);
                        self.pop_refinement_scope_without_unrefining();
                    }
                    _ => {
                        self.pop_refinement_scope();
                        self.merge_self_env(&env1);
                    }
                }
                match &*left {
                    Pattern::Expression { loc, inner } => {
                        if let ExpressionInner::Member { loc: _, inner: mem } = &***inner {
                            let reason = flow_common::reason::VirtualReason::new(None, loc.dupe());
                            let assigned_val =
                                ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe());
                            self.assign_member(
                                false,
                                mem,
                                assign_loc,
                                loc.dupe(),
                                assigned_val,
                                reason,
                            );
                            // `&&=` leaves an unassigned field unassigned.
                            if !matches!(op, Operator::AndAssign) {
                                self.mark_field_assigned(mem, loc.dupe());
                            }
                        }
                    }
                    Pattern::Identifier { loc: _, inner: _ } => {
                        self.assignment_pattern(&left)?;
                    }
                    Pattern::Object { loc: _, inner: _ } | Pattern::Array { loc: _, inner: _ } => {}
                }
            }
        }
        Ok(())
    }

    fn variable_declaration(
        &mut self,
        _loc: &ALoc,
        decl: &flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::VariableDeclaration {
            declarations,
            kind,
            comments: _,
        } = decl;
        let kind = *kind;

        if kind != flow_parser::ast::VariableKind::Const {
            for declarator in declarations.iter() {
                flow_parser::ast_utils::fold_bindings_of_pattern(
                    (),
                    &declarator.id,
                    &mut |_, id| {
                        self.valid_declaration_check(&id.name, &id.loc);
                    },
                );
            }
        }
        let jsdoc_types = self.jsdoc_types.dupe();
        for declarator in declarations.iter() {
            let jsdoc_annot = jsdoc_types.var_declarator(declarator.id.loc());
            if let Some(annot) = jsdoc_annot {
                self.visit_jsdoc_type_annot(annot)?;
            }
            self.pending_var_decl_jsdoc_has_annot = jsdoc_annot.is_some();
            self.variable_declarator(kind, declarator)?;
            self.pending_var_decl_jsdoc_has_annot = false;
        }
        Ok(())
    }

    // Order of evaluation matters
    fn variable_declarator(
        &mut self,
        kind: flow_parser::ast::VariableKind,
        decl: &flow_parser::ast::statement::variable::Declarator<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;
        use flow_parser::ast::pattern::Pattern;
        use flow_parser::ast::types::AnnotationOrHint;

        let ast::statement::variable::Declarator {
            loc: _,
            id,
            init,
            definite,
        } = decl;

        let annot = match id {
            Pattern::Identifier { loc: _, inner } => {
                let ast::pattern::Identifier {
                    name: _,
                    annot,
                    optional: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Object { loc: _, inner } => {
                let ast::pattern::Object {
                    properties: _,
                    annot,
                    optional: _,
                    comments: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Array { loc: _, inner } => {
                let ast::pattern::Array {
                    elements: _,
                    annot,
                    optional: _,
                    comments: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Expression { loc: _, inner: _ } => return Ok(()),
        };

        let jsdoc_has_annot = self.pending_var_decl_jsdoc_has_annot;
        self.pending_var_decl_jsdoc_has_annot = false;
        let has_annot = matches!(annot, AnnotationOrHint::Available(_)) || jsdoc_has_annot;

        // Special case: empty array literal with identifier pattern and missing annotation
        if let (
            Some(init_expr),
            Pattern::Identifier {
                inner: id_inner,
                loc: _,
            },
        ) = (init, id)
        {
            if let ExpressionInner::Array { inner: arr, .. } = &**init_expr {
                if arr.elements.is_empty() && !has_annot {
                    let name_loc = id_inner.name.loc.dupe();
                    let x = &id_inner.name.name;
                    let write_kind =
                        variable_declaration_binding_kind_to_pattern_write_kind(Some(kind));
                    let reason = VirtualReason::new(
                        VirtualReasonDesc::RIdentifier(x.dupe()),
                        name_loc.dupe(),
                    );
                    let write_entry = env_api::EnvEntry::AssigningWrite(reason.dupe());
                    let assigned_val = match self.provider_info.providers_of_def(&name_loc) {
                        Some(def_providers) => ssa_val::empty_array(
                            &mut *self.cache.borrow_mut(),
                            reason.dupe(),
                            def_providers.array_providers.dupe(),
                        ),
                        None => ssa_val::one(&mut *self.cache.borrow_mut(), reason.dupe()),
                    };

                    let env_entry = self.env_read(x);
                    let stored_binding_kind = env_entry.kind;
                    let def_loc = env_entry.def_loc.dupe();

                    let val_snapshot = self.env_state.env.val(&env_entry);
                    match error_for_assignment_kind(
                        x,
                        name_loc.dupe(),
                        def_loc,
                        stored_binding_kind,
                        write_kind,
                        &val_snapshot,
                        self.enable_const_params,
                    ) {
                        Some(err) => {
                            Fl::add_output(self.cx, err);
                            self.env_state.write_entries.insert(
                                env_api::EnvKey::new(
                                    env_api::DefLocType::OrdinaryNameLoc,
                                    name_loc.dupe(),
                                ),
                                env_api::EnvEntry::NonAssigningWrite,
                            );
                        }
                        None => {
                            self.record_pattern_loc_writes(id);
                            self.havoc_heap_refinements(&env_entry);
                            if !ssa_val::is_declared_function(&self.env_state.env.val(&env_entry)) {
                                if !self.is_excluded_ordinary_name(x) {
                                    self.env_state.env.set_val(&env_entry, assigned_val);
                                }
                                self.env_state.write_entries.insert(
                                    env_api::EnvKey::new(
                                        env_api::DefLocType::OrdinaryNameLoc,
                                        name_loc.dupe(),
                                    ),
                                    write_entry,
                                );
                            } else {
                                self.env_state
                                    .write_entries
                                    .entry(env_api::EnvKey::new(
                                        env_api::DefLocType::OrdinaryNameLoc,
                                        name_loc.dupe(),
                                    ))
                                    .or_insert(env_api::EnvEntry::NonAssigningWrite);
                            }
                        }
                    }
                    return Ok(());
                }
            }
        }

        match (init, id) {
            (Some(init_expr), _) => {
                // given `var x = e`, read e then write x
                self.expression(init_expr)?;
                self.binding_pattern_track_object_destructuring(Some(kind), init_expr.clone(), id)?;
            }
            // `let x!: T` asserts that `x` is assigned before it is read, so the declaration
            // writes `x` with its annotation, as `declare let x: T` does, instead of leaving it
            // uninitialized.
            (None, Pattern::Identifier { inner, .. }) if *definite && has_annot => {
                self.record_pattern_loc_writes(id);
                self.pattern_identifier(Some(kind), &inner.name)?;
                self.with_current_pattern_bindings(id, |this| this.type_annotation_hint(annot))?;
            }
            (None, _) => {
                // No rhs means no write occurs, but the variable moves from undeclared to uninitialized.
                self.record_pattern_loc_writes(id);
                flow_parser::ast_utils::fold_bindings_of_pattern((), id, &mut |(), identifier| {
                    let loc = identifier.loc.dupe();
                    let name = &identifier.name;

                    let env_val = self.env_read(name);
                    let stored_binding_kind = env_val.kind;
                    let def_loc = env_val.def_loc.dupe();
                    let write_kind =
                        variable_declaration_binding_kind_to_pattern_write_kind(Some(kind));
                    let val = self.env_state.env.val(&env_val);
                    let error = error_for_assignment_kind(
                        name,
                        loc.dupe(),
                        def_loc.dupe(),
                        stored_binding_kind,
                        write_kind,
                        &val,
                        self.enable_const_params,
                    );
                    if ssa_val::is_undeclared(&val) && !self.is_excluded_ordinary_name(name) {
                        let uninitialized =
                            ssa_val::uninitialized(&mut *self.cache.borrow_mut(), loc.dupe());
                        self.env_state.env.set_val(&env_val, uninitialized);
                    }
                    let reason =
                        VirtualReason::new(VirtualReasonDesc::RIdentifier(name.dupe()), loc.dupe());

                    match (error, has_annot) {
                        (None, true) => {
                            self.env_state.write_entries.insert(
                                env_api::EnvKey::new(env_api::DefLocType::OrdinaryNameLoc, loc),
                                env_api::EnvEntry::AssigningWrite(reason),
                            );
                        }
                        (Some(err), _) => {
                            self.error_assignment(
                                loc,
                                name,
                                reason,
                                stored_binding_kind,
                                write_kind,
                                err,
                                &env_val,
                            );
                        }
                        _ => {}
                    }
                });

                self.with_current_pattern_bindings(id, |this| this.type_annotation_hint(annot))?;
            }
        }

        Ok(())
    }

    fn declare_variable(
        &mut self,
        _loc: &ALoc,
        decl: &flow_parser::ast::statement::DeclareVariable<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::DeclareVariable {
            kind,
            declarations,
            comments: _,
        } = decl;
        for ast::statement::variable::Declarator {
            loc: _,
            id,
            init,
            definite: _,
        } in declarations.iter()
        {
            if let flow_parser::ast::pattern::Pattern::Identifier { loc: _, inner } = id {
                let ast::pattern::Identifier {
                    name: ident,
                    annot,
                    optional: _,
                } = inner.as_ref();
                self.pattern_identifier(Some(*kind), ident)?;
                self.hoist_annotations(|this| {
                    this.with_current_id_binding(ident, |this| {
                        if let flow_parser::ast::types::AnnotationOrHint::Available(annot) = annot {
                            this.type_annotation(annot)?;
                        }
                        if let Some(init) = init {
                            this.expression(init)?;
                        }
                        Ok(())
                    })
                })?;
            }
        }
        Ok(())
    }

    fn update_expression(
        &mut self,
        update_loc: &ALoc,
        expr: &flow_parser::ast::expression::Update<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::ExpressionInner;

        let ast::expression::Update {
            argument,
            operator: _,
            prefix: _,
            comments: _,
        } = expr;
        match argument.deref() {
            ExpressionInner::Identifier { inner: x, .. } => {
                // given `x++`, read x then write x
                self.identifier(x)?;
                self.pattern_identifier(None, x)?;
            }
            ExpressionInner::Member { loc, inner: member } => {
                // given `o.x++`, read o.x then write o.x
                self.expression(argument)?;
                self.pattern_expression(argument)?;
                self.post_assignment_heap_refinement_havoc(update_loc.dupe(), member);
                let val_reason = flow_common::reason::VirtualReason::new(None, loc.dupe());
                let assigned_val = ssa_val::number(&mut *self.cache.borrow_mut(), val_reason);
                match refinement_key::Lookup::of_member(member, false) {
                    Some(lookup) => {
                        let assigned_val_1 = assigned_val.dupe();
                        self.map_val_with_lookup(
                            &lookup,
                            Some(|_: &mut Self| assigned_val.dupe()),
                            |_, _| assigned_val_1,
                        );
                    }
                    _ => {}
                }
            }
            _ => {
                // given 'o()++`, read o
                self.expression(argument)?;
            }
        }
        Ok(())
    }

    // things that cause abrupt completions

    fn break_(
        &mut self,
        _loc: &ALoc,
        break_stmt: &flow_parser::ast::statement::Break<ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::Break { label, comments: _ } = break_stmt;
        let label = label
            .as_ref()
            .map(|l| abrupt_completion::Label::from(l.name.dupe()));
        self.raise_abrupt_completion(AbruptCompletion::Break(label))
    }

    fn continue_(
        &mut self,
        _loc: &ALoc,
        cont: &flow_parser::ast::statement::Continue<ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::Continue { label, comments: _ } = cont;
        let label = label
            .as_ref()
            .map(|l| abrupt_completion::Label::from(l.name.dupe()));
        self.raise_abrupt_completion(AbruptCompletion::Continue(label))
    }

    fn body_expression(
        &mut self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        match self.env_state.type_guard_name.dupe() {
            Some(tg_info) if tg_info.is_assertion => {
                ast_visitor::body_expression_default(self, expr)?;
                self.record_assertion_exit(&tg_info, Some(expr.loc().dupe()));
            }
            Some(tg_info) => {
                let return_reason = flow_common::reason::mk_reason(None, expr.loc().dupe());
                self.record_type_guard_maps(&tg_info, return_reason, expr)?;
            }
            None => {
                ast_visitor::body_expression_default(self, expr)?;
            }
        }
        Ok(())
    }

    fn return_(
        &mut self,
        loc: &ALoc,
        ret: &flow_parser::ast::statement::Return<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::Return {
            argument,
            comments: _,
            return_out: _,
        } = ret;
        match (self.env_state.type_guard_name.dupe(), argument) {
            (Some(tg_info), argument) if tg_info.is_assertion => {
                if let Some(arg) = argument {
                    self.expression(arg)?;
                }
                self.record_assertion_exit(&tg_info, Some(loc.dupe()));
            }
            (None, _) | (Some(_), None) => {
                if let Some(arg) = argument {
                    self.expression(arg)?;
                }
            }
            (Some(tg_info), Some(argument)) => {
                let return_reason = flow_common::reason::mk_reason(None, argument.loc().dupe());
                self.record_type_guard_maps(&tg_info, return_reason, argument)?;
            }
        }
        self.raise_abrupt_completion(AbruptCompletion::Return)
    }

    fn throw(
        &mut self,
        _loc: &ALoc,
        throw_stmt: &flow_parser::ast::statement::Throw<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::Throw {
            argument,
            comments: _,
        } = throw_stmt;
        self.expression(argument)?;
        self.raise_abrupt_completion(AbruptCompletion::Throw)
    }

    fn if_statement(
        &mut self,
        _loc: &ALoc,
        stmt: &flow_parser::ast::statement::If<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::If {
            test,
            consequent,
            alternate,
            comments: _,
        } = stmt;

        self.push_refinement_scope(empty_refinements());
        self.expression_refinement(test)?;
        let test_refinements = self.peek_new_refinements();
        let env0 = self.env_snapshot_without_latest_refinements();
        // collect completions and environments of every branch
        let then_completion_state = self.run_to_completion(|r| {
            r.if_consequent_statement(alternate.is_some(), consequent)?;
            Ok(())
        });
        let then_env_no_refinements = self.env_snapshot_without_latest_refinements();
        let then_env_with_refinements = self.env_snapshot();
        self.pop_refinement_scope();
        self.reset_env(&env0);
        self.push_refinement_scope(test_refinements);
        self.negate_new_refinements();
        let else_completion_state = self.run_to_completion(|r| {
            if let Some(ast::statement::if_::Alternate {
                loc: _,
                body,
                comments: _,
            }) = alternate
            {
                r.statement(body)?;
            }
            Ok(())
        });
        // merge environments
        let else_env_no_refinements = self.env_snapshot_without_latest_refinements();
        let else_env_with_refinements = self.env_snapshot();
        self.pop_refinement_scope();
        self.reset_env(&env0);
        self.merge_conditional_branches_with_refinements(
            (
                &then_env_no_refinements,
                &then_env_with_refinements,
                then_completion_state.as_ref(),
            ),
            (
                &else_env_no_refinements,
                &else_env_with_refinements,
                else_completion_state.as_ref(),
            ),
        );

        // merge completions
        self.merge_completion_states(then_completion_state.as_ref(), &[else_completion_state])
    }

    fn conditional(
        &mut self,
        _loc: &ALoc,
        expr: &flow_parser::ast::expression::Conditional<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.conditional_branches(expr, |r, branch| r.expression(branch))
    }

    fn match_<B>(
        &mut self,
        _match_loc: &ALoc,
        x: &'ast flow_parser::ast::match_::Match<ALoc, ALoc, B>,
        mut on_case_body: impl FnMut(&mut Self, &'ast B) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::match_::Match;
        let Match {
            arg,
            cases,
            match_keyword_loc,
            comments: _,
        } = x;
        self.expression(arg)?;
        let env0 = self.env_snapshot();
        let bindings = {
            let match_root_id = ast_utils::match_root_ident::<ALoc, ALoc>(match_keyword_loc.dupe());
            let entry = flow_analysis::bindings::Entry {
                loc: match_root_id.loc.dupe(),
                key: VarKey::Name(match_root_id.name.dupe()),
                kind: flow_analysis::bindings::Kind::Internal,
            };
            Bindings::singleton(entry)
        };
        let cases_info = self.with_bindings(true, match_keyword_loc.dupe(), bindings, |r| {
            let match_root_id2 =
                ast_utils::match_root_ident::<ALoc, ALoc>(match_keyword_loc.dupe());
            let missing_annot = flow_parser::ast::types::AnnotationOrHint::Missing(ALoc::none());
            r.pattern_identifier_with_annot_check(
                Some(flow_parser::ast::VariableKind::Const),
                match_keyword_loc.dupe(),
                &match_root_id2,
                &missing_annot,
            )?;
            r.identifier(&ast_utils::match_root_ident(match_keyword_loc.dupe()))?;
            let cases_info: Vec<_> = cases
                .iter()
                .map(|case| r.visit_match_case(case, arg.loc(), &mut on_case_body))
                .collect();
            let match_expr = flow_parser::ast::expression::Expression::new(
                flow_parser::ast::expression::ExpressionInner::Identifier {
                    loc: match_keyword_loc.dupe(),
                    inner: ast_utils::match_root_ident(match_keyword_loc.dupe()),
                },
            );
            if let Some(refined_value) = r.get_val_of_expression(&match_expr) {
                r.env_state.values.insert(
                    ReadKey::ordinary(match_keyword_loc.dupe()),
                    ReadEntry {
                        def_loc: None,
                        value: refined_value,
                        val_binding_kind: ssa_val::ValBindingKind::InternalBinding,
                        name: None,
                    },
                );
            }

            Ok(cases_info)
        })?;
        self.reset_env(&env0);

        match cases_info.as_slice() {
            [] => {}
            [(_, env_next, completion_state)] => {
                if completion_state.is_none() {
                    self.reset_env(env_next);
                }
                Self::from_completion(completion_state.dupe())?;
            }
            [(_, first_env, first_completion_state), rest_cases_info @ ..] => {
                let (next_env, rest_completion_states) = rest_cases_info.iter().fold(
                    (first_env.dupe(), vec![]),
                    |(env_acc, mut completion_states_acc), (_, case_env, completion_state)| {
                        self.merge_env(&env_acc, case_env);
                        completion_states_acc.push(completion_state.dupe());
                        (self.env_snapshot(), completion_states_acc)
                    },
                );
                self.reset_env(&env0);
                self.merge_completion_states(
                    first_completion_state.as_ref(),
                    &rest_completion_states,
                )?;
                self.reset_env(&next_env);
            }
        }
        Ok(())
    }

    fn while_(
        &mut self,
        _loc: &ALoc,
        stmt: &flow_parser::ast::statement::While<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::While {
            test,
            body,
            comments: _,
        } = stmt;
        let scout = |resolver: &mut Self| {
            resolver.expression(test)?;
            resolver.run_to_completion(|r| {
                r.statement(body)?;
                Ok(())
            });
            Ok(())
        };
        let visit_guard_and_body = |resolver: &mut Self| {
            let env_before_guard = resolver.env_snapshot();
            if let Err(ac) = resolver.expression_refinement(test) {
                return Ok((Some(ac), env_before_guard, None));
            }
            let env = resolver.env_snapshot_without_latest_refinements();
            let loop_completion_state = resolver.run_to_completion(|r| {
                r.statement(body)?;
                Ok(())
            });
            Ok((loop_completion_state, env_before_guard, Some(env)))
        };
        let make_completion_states =
            |loop_completion_state: Option<AbruptCompletion>| (None, vec![loop_completion_state]);
        let continues: Vec<AbruptCompletion> = std::iter::once(AbruptCompletion::Continue(None))
            .chain(self.env_state.possible_labeled_continues.dupe())
            .collect();
        self.env_loop(
            Some(test),
            scout,
            visit_guard_and_body,
            make_completion_states,
            true,
            continues,
        )
    }

    fn do_while(
        &mut self,
        _loc: &ALoc,
        stmt: &flow_parser::ast::statement::DoWhile<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::DoWhile {
            body,
            test,
            comments: _,
        } = stmt;
        let continues: Vec<AbruptCompletion> = std::iter::once(AbruptCompletion::Continue(None))
            .chain(self.env_state.possible_labeled_continues.dupe())
            .collect();

        let scout = {
            let continues_clone = continues.clone();
            move |resolver: &mut Self| {
                let loop_completion_state = resolver.run_to_completion(|r| {
                    r.statement(body)?;
                    Ok(())
                });
                resolver.handle_continues(loop_completion_state.as_ref(), &continues_clone);
                if loop_completion_state.is_none() {
                    resolver.expression(test)?;
                }
                Ok(())
            }
        };

        let visit_guard_and_body = {
            let continues_clone = continues.clone();
            move |resolver: &mut Self| {
                let loop_completion_state = resolver.run_to_completion(|r| {
                    r.statement(body)?;
                    Ok(())
                });
                let loop_completion_state =
                    resolver.handle_continues(loop_completion_state.as_ref(), &continues_clone);
                let env_before_guard = resolver.env_snapshot();
                if loop_completion_state.is_none() {
                    if let Err(ac) = resolver.expression_refinement(test) {
                        return Ok((Some(ac), env_before_guard, None));
                    }
                }
                Ok((loop_completion_state, env_before_guard, None))
            }
        };

        let make_completion_states =
            |loop_completion_state: Option<AbruptCompletion>| (loop_completion_state, vec![]);

        self.env_loop(
            Some(test),
            scout,
            visit_guard_and_body,
            make_completion_states,
            false,
            continues,
        )
    }

    fn for_statement(
        &mut self,
        loc: &ALoc,
        stmt: &flow_parser::ast::statement::For<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::for_statement(self, self.enable_enums, loc, stmt, |this, loc, stmt| {
            this.scoped_for_statement(loc.dupe(), stmt)
        })
    }

    fn for_in_statement(
        &mut self,
        loc: &ALoc,
        stmt: &flow_parser::ast::statement::ForIn<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::for_in_statement(self, self.enable_enums, loc, stmt, |this, loc, stmt| {
            this.scoped_for_in_statement(loc.dupe(), stmt)
        })
    }

    fn for_of_statement(
        &mut self,
        loc: &ALoc,
        stmt: &flow_parser::ast::statement::ForOf<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::for_of_statement(self, self.enable_enums, loc, stmt, |this, loc, stmt| {
            this.scoped_for_of_statement(loc.dupe(), stmt)
        })
    }

    fn for_in_left_declaration(
        &mut self,
        left: &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), AbruptCompletion> {
        self.for_in_or_of_left_declaration(left)
    }

    fn for_of_left_declaration(
        &mut self,
        left: &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), AbruptCompletion> {
        self.for_in_or_of_left_declaration(left)
    }

    // Block hoisting for lexical declarations
    fn block(
        &mut self,
        loc: &ALoc,
        stmt: &flow_parser::ast::statement::Block<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let mut lexical_hoist = LexicalHoister::new(self.enable_enums);
        for s in stmt.body.iter() {
            let Ok(()) = lexical_hoist.statement(s);
        }
        let lexical_bindings = lexical_hoist.into_bindings();
        self.with_bindings(true, loc.dupe(), lexical_bindings, |r| {
            ast_visitor::block_default(r, loc, stmt)
        })
    }

    // Function and component bodies bypass the block's lexical hoisting since
    // they have their own scoping handled in lambda/component methods

    fn function_body(
        &mut self,
        body: &(ALoc, flow_parser::ast::statement::Block<ALoc, ALoc>),
    ) -> Result<(), AbruptCompletion> {
        let tg_info = self.env_state.type_guard_name.dupe();
        ast_visitor::block_default(self, &body.0, &body.1)?;
        if let Some(tg_info) = tg_info
            && tg_info.is_assertion
        {
            self.record_assertion_exit(&tg_info, None);
        }
        Ok(())
    }

    fn component_body(
        &mut self,
        body: &(ALoc, flow_parser::ast::statement::Block<ALoc, ALoc>),
    ) -> Result<(), AbruptCompletion> {
        ast_visitor::block_default(self, &body.0, &body.1)
    }

    fn catch_clause(
        &mut self,
        clause: &flow_parser::ast::statement::try_::CatchClause<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::catch_clause(self, self.enable_enums, clause, |this, clause| {
            ast_visitor::catch_clause_default(this, clause)
        })
    }

    fn match_case<B>(
        &mut self,
        case: &'ast flow_parser::ast::match_::Case<ALoc, ALoc, B>,
        on_case_body: &mut impl FnMut(&mut Self, &'ast B) -> Result<(), AbruptCompletion>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::match_case(self, self.enable_enums, case, on_case_body)
    }

    fn switch(
        &mut self,
        loc: &ALoc,
        switch: &flow_parser::ast::statement::Switch<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::statement::Switch;

        let incoming_env = self.env_snapshot();
        let Switch {
            discriminant,
            cases,
            comments: _,
            exhaustive_out,
        } = switch;
        self.expression(discriminant)?;
        let mut lexical_hoist = LexicalHoister::new(self.enable_enums);

        let cases_with_lexical_bindings: Vec<_> = cases
            .iter()
            .map(|case| {
                let bindings = lexical_hoist.acc().to_map();
                for stmt in case.consequent.iter() {
                    let Ok(()) = lexical_hoist.statement(stmt);
                }
                (case, bindings)
            })
            .collect();

        self.run(
            |resolver| {
                resolver.with_bindings(true, loc.dupe(), lexical_hoist.into_bindings(), |r| {
                    r.switch_cases_with_lexical_bindings(
                        loc,
                        exhaustive_out,
                        discriminant,
                        &cases_with_lexical_bindings,
                    )
                })
            },
            |resolver| {
                let post_env = resolver.env_snapshot();
                // After all refinements and potential shadowing inside switch,
                // we need to re-read the discriminant to restore it.
                resolver.reset_env(&incoming_env);
                resolver.expression(discriminant)?;
                resolver.reset_env(&post_env);
                Ok(())
            },
        )?;
        Ok(())
    }

    fn try_catch(
        &mut self,
        _loc: &ALoc,
        stmt: &flow_parser::ast::statement::Try<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::statement::Try;

        self.expecting_abrupt_completions(|resolver| {
            let Try {
                block: (loc, block),
                handler,
                finalizer,
                comments: _,
            } = stmt;

            let try_entry_env = resolver.env_snapshot();
            let try_completion_state = resolver.run_to_completion(|r| r.block(loc, block));
            let try_exit_env = resolver.env_snapshot();
            // The catch entry env must take into account the fact that any line in the try may
            // have thrown. We conservatively approximate this by assuming that the very first
            // line may have thrown, so we merge the entrance env. The other possible states that
            //can bring us to the catch are the envs at exceptions explicitly thrown in try, so
            // we merge those in as well.
            resolver.merge_self_env(&try_entry_env);
            // Merge in all the throw envs
            resolver.commit_abrupt_completion_matching(
                |c| matches!(c, AbruptCompletion::Throw),
                None,
            )?;

            let catch_completion_state = match handler {
                Some(clause) => resolver.run_to_completion(|r| r.catch_clause(clause)),
                None => {
                    // No catch is like having a catch that always re-throws the error from the try block.
                    resolver
                        .run_to_completion(|r| r.raise_abrupt_completion(AbruptCompletion::Throw))
                }
            };
            let catch_exit_env = resolver.env_snapshot();
            let completion_state = match (&try_completion_state, &catch_completion_state) {
                (Some(AbruptCompletion::Throw), Some(AbruptCompletion::Throw))
                | (Some(AbruptCompletion::Return), Some(_)) => try_completion_state.dupe(),
                (Some(AbruptCompletion::Throw), Some(AbruptCompletion::Return)) => {
                    catch_completion_state.dupe()
                }
                _ => None,
            };

            // Finalizers are checked under several environments. We need one to determine
            // what the env should be after the try/catch/finally, which assumes that either try or
            // catch did not throw. This assumption, however, is too optimistic, so checking the
            // finally under this assumption would be unsound. To soundly check the finally, we make
            // no assumptions about throws. In that case, the entry env here is a merge of the try
            // start env, try exit env, and catch exit env, along with every abrupt completion env
            // from both the try and the catch. Each pending `break`, `continue` and `return` also
            // runs the finally block and then continues to its target, and a pending `throw`
            // continues from the conservative check.
            let finally_completion_state = match finalizer {
                Some((fin_loc, fin_block)) => {
                    let has_throw = resolver
                        .env_state
                        .abrupt_completion_envs
                        .iter()
                        .any(|(completion, _)| *completion == AbruptCompletion::Throw);
                    let jumps = resolver.jumps_through_finally(fin_loc, fin_block);
                    let finally_jumps = resolver.expecting_abrupt_completions(|r| {
                        match &catch_completion_state {
                            None => r.merge_env(&try_exit_env, &catch_exit_env),
                            Some(_) => r.reset_env(&try_exit_env),
                        }
                        r.run_to_completion(|r2| r2.block(loc, fin_block));
                        std::mem::take(&mut r.env_state.abrupt_completion_envs)
                    });
                    let exit_env = resolver.env_snapshot();
                    // Now check assuming that we may throw anywhere in try or catch so that
                    // we can conservatively check the finally case. The starting env here is modeled as
                    // the merge of the try_entry_env with the catch_exit env, and we include all abrupt
                    // completion envs
                    resolver.merge_env(&try_entry_env, &try_exit_env);
                    resolver.merge_self_env(&catch_exit_env);
                    resolver.commit_abrupt_completion_matching(
                        AbruptCompletion::all,
                        completion_state.as_ref(),
                    )?;
                    let completion_state = resolver.run_to_completion(|r| r.block(loc, fin_block));
                    if has_throw && completion_state.is_none() {
                        resolver.run_to_completion(|r| {
                            r.raise_abrupt_completion(AbruptCompletion::Throw)
                        });
                    }
                    resolver.reset_env(&exit_env);
                    resolver.env_state.abrupt_completion_envs.extend(jumps);
                    resolver
                        .env_state
                        .abrupt_completion_envs
                        .extend(finally_jumps);
                    completion_state
                }
                None => {
                    match &catch_completion_state {
                        None => resolver.merge_env(&try_exit_env, &catch_exit_env),
                        Some(_) => resolver.reset_env(&try_exit_env),
                    }
                    None
                }
            };

            // If finally has some sort of abnormal completion then we re-raise it. If not, we
            // consider the completion states from try/catch
            Self::from_completion(finally_completion_state)?;
            Self::from_completion(completion_state)
        })
    }

    fn function_param_pattern(
        &mut self,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ploc = pattern.loc().dupe();
        self.visit_function_or_component_param_pattern(false, ploc, pattern);
        ast_visitor::function_param_pattern_default(self, pattern)
    }

    fn function_rest_param(
        &mut self,
        rest_param: &flow_parser::ast::function::RestParam<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::function::RestParam {
            loc: _,
            argument,
            comments: _,
        } = rest_param;
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.rest_param(argument.loc()) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        let ploc = argument.loc().dupe();
        self.visit_function_or_component_param_pattern(true, ploc, argument);
        ast_visitor::function_param_pattern_default(self, argument)
    }

    fn component_param_pattern(
        &mut self,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ploc = pattern.loc().dupe();
        self.visit_function_or_component_param_pattern(false, ploc, pattern);
        ast_visitor::component_param_pattern_default(self, pattern)?;
        Ok(())
    }

    fn component_rest_param(
        &mut self,
        rest_param: &flow_parser::ast::statement::component_params::RestParam<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::component_params::RestParam {
            loc: _,
            argument,
            comments: _,
        } = rest_param;
        let ploc = argument.loc().dupe();
        self.visit_function_or_component_param_pattern(true, ploc, argument);
        ast_visitor::component_param_pattern_default(self, argument)
    }

    fn function_declaration(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let jsdoc_types = self.jsdoc_types.dupe();
        let jsdoc_annot = jsdoc_types.function_decl(&func.sig_loc);
        self.with_jsdoc_func(
            func,
            jsdoc_annot,
            true,
            true,
            |this, has_this_param, ft| {
                this.this_binding_function_id_opt(loc.dupe(), has_this_param, func.id.as_ref())?;
                let generator_return_loc = match (func.generator, &func.return_) {
                    (false, _) => None,
                    (
                        true,
                        ast::function::ReturnAnnot::Available(ast::types::Annotation {
                            loc, ..
                        })
                        | ast::function::ReturnAnnot::Missing(loc)
                        | ast::function::ReturnAnnot::TypeGuard(ast::types::TypeGuardAnnotation {
                            loc,
                            ..
                        }),
                    ) => Some(loc),
                };
                this.with_function_arguments(func.sig_loc.dupe(), |this| {
                    scope_builder::scoped_type_params(
                        this,
                        true,
                        ft.tparams.as_ref(),
                        true,
                        &|this_inner, f| this_inner.hoist_annotations(|this_inner2| f(this_inner2)),
                        &|this_inner| {
                            this_inner.visit_jsdoc_func_type_body(ft)?;
                            this_inner.lambda(
                                false,
                                loc,
                                generator_return_loc,
                                &func.params,
                                &func.return_,
                                func.predicate.as_ref(),
                                &func.body,
                            )
                        },
                    )
                })
            },
            |this, has_this_param| {
                this.this_binding_function_id_opt(
                    loc.dupe(),
                    func.params.this_.is_some() || has_this_param,
                    func.id.as_ref(),
                )?;
                this.visit_non_arrow_function_sig_and_body(false, true, loc, func)
            },
        )
    }

    fn function_(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.non_arrow_function_expression(false, loc, func)
    }

    fn arrow_function(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.function_expression_without_name(true, loc, func)
    }

    fn type_alias(
        &mut self,
        _loc: &ALoc,
        alias: &flow_parser::ast::statement::TypeAlias<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::type_alias(self, true, alias, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn opaque_type(
        &mut self,
        _loc: &ALoc,
        opaque: &flow_parser::ast::statement::OpaqueType<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::opaque_type(self, true, opaque, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn interface(
        &mut self,
        _loc: &ALoc,
        iface: &flow_parser::ast::statement::Interface<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::interface(self, true, iface, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn function_type(
        &mut self,
        ft: &flow_parser::ast::types::Function<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.report_duplicate_function_type_params(&ft.params);
        scope_builder::function_type(self, true, ft, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn component_declaration(
        &mut self,
        loc: &ALoc,
        component: &flow_parser::ast::statement::ComponentDeclaration<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::component_declaration(
            self,
            true,
            loc,
            component,
            &|this, f| this.hoist_annotations(|this_inner| f(this_inner)),
            |this, body, params| this.component_body_with_params(loc, body, params),
        )
    }

    fn declare_component(
        &mut self,
        _loc: &ALoc,
        decl: &flow_parser::ast::statement::DeclareComponent<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::declare_component(self, true, decl, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn component_type(
        &mut self,
        _loc: &ALoc,
        t: &flow_parser::ast::types::Component<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::component_type(self, true, t, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    fn object_mapped_type_property(
        &mut self,
        mt: &flow_parser::ast::types::object::MappedType<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::object_mapped_type_property(self, true, mt, &|this, f| {
            this.hoist_annotations(|this_inner| f(this_inner))
        })
    }

    // =========================================================================
    // Stopper methods - prevent certain identifiers from being visited as reads
    // =========================================================================

    fn member_property_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn typeof_member_identifier(
        &mut self,
        _ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn member_type_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn pattern_object_property_identifier_key(
        &mut self,
        _kind: Option<flow_parser::ast::VariableKind>,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn match_object_pattern_property_key(
        &mut self,
        _key: &flow_parser::ast::match_pattern::object_pattern::Key<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn match_object_pattern_property(
        &mut self,
        prop: &flow_parser::ast::match_pattern::object_pattern::Property<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::match_pattern::object_pattern::Property;
        match prop {
            Property::Valid { .. } => {
                ast_visitor::match_object_pattern_property_default(self, prop)
            }
            Property::InvalidShorthand { .. } => Ok(()),
        }
    }

    fn enum_member_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn enum_declaration(
        &mut self,
        loc: &ALoc,
        enum_decl: &flow_parser::ast::statement::EnumDeclaration<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if !self.enable_enums {
            Ok(())
        } else {
            ast_visitor::enum_declaration_default(self, loc, enum_decl)
        }
    }

    fn object_key_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn component_param_name(
        &mut self,
        _param_name: &flow_parser::ast::statement::component_params::ParamName<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    // Import/export handling - avoid visiting aliased names that aren't variables
    fn import_named_specifier(
        &mut self,
        import_kind: flow_parser::ast::statement::ImportKind,
        specifier: &flow_parser::ast::statement::import_declaration::NamedSpecifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::import_named_specifier(self, true, import_kind, specifier)
    }

    /// `import X = A.B.C` reads `A` as `typeof A.B.C` does: in the value namespace, else in the
    /// type namespace, since `X` aliases every meaning of the entity.
    fn import_equals_module_reference(
        &mut self,
        module_ref: &'ast flow_parser::ast::statement::import_equals_declaration::ModuleReference<
            ALoc,
            ALoc,
        >,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::statement::import_equals_declaration::ModuleReference;
        use flow_parser::ast::types::generic::Identifier;
        let ModuleReference::Identifier(entity) = module_ref else {
            return ast_visitor::import_equals_module_reference_default(self, module_ref);
        };
        let mut entity = entity;
        loop {
            match entity {
                Identifier::Unqualified(id) => return self.typeof_identifier(id),
                Identifier::Qualified(qual) => entity = &qual.qualification,
                Identifier::ImportTypeAnnot(_) => return Ok(()),
            }
        }
    }

    fn export_default_declaration(
        &mut self,
        loc: &ALoc,
        decl: &ast::statement::ExportDefaultDeclaration<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.export_default_expr(&decl.default) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        ast_visitor::export_default_declaration_default(self, loc, decl)
    }

    // don't rename the `bar` in `export {foo as bar}`
    fn export_named_declaration_specifier(
        &mut self,
        spec: &flow_parser::ast::statement::export_named_declaration::ExportSpecifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::statement::export_named_declaration::ExportSpecifier {
            loc: _,
            local,
            exported: _,
            export_kind: _,
            from_remote: _,
            imported_name_def_loc: _,
        } = spec;
        self.identifier(local)?;
        Ok(())
    }

    fn conditional_type(
        &mut self,
        conditional: &flow_parser::ast::types::Conditional<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        scope_builder::conditional_type(
            self,
            conditional,
            |this, extends_type| this.extends_in_infer_type(|v| v.type_(extends_type)),
            |this, loc, tps, in_tparam_scope| {
                scope_builder::scoped_infer_type_params(
                    this,
                    true,
                    loc,
                    tps,
                    |s, id| {
                        s.binding_infer_type_identifier(id.loc.dupe(), &id.name);
                        Ok(())
                    },
                    in_tparam_scope,
                )
            },
        )
    }

    // Visits of infer type are skipped, because they are handled in conditional type above
    fn infer_type(
        &mut self,
        _infer: &flow_parser::ast::types::Infer<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        Ok(())
    }

    fn class_expression(
        &mut self,
        loc: &ALoc,
        cls: &flow_parser::ast::class::Class<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // Give class body the location of the entire class,
        // so class body visitor can use it as the def loc of super.
        let mut modified_cls = cls.clone();
        modified_cls.body.loc = loc.dupe();
        scope_builder::class_expression(self, loc, &modified_cls, |this, loc, cls| {
            this.class_impl(loc, cls)
        })
    }

    fn declare_class(
        &mut self,
        loc: &ALoc,
        decl: &flow_parser::ast::statement::DeclareClass<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        self.with_class_type_params(decl.tparams.as_ref(), |this| {
            scope_builder::declare_class(this, true, decl, &|this, f| {
                this.hoist_annotations(|this_inner| f(this_inner))
            })
        })?;
        let id = &decl.id;
        if self.is_assigning_write(&env_api::EnvKey::ordinary(id.loc.dupe())) {
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassSelfLoc, loc.dupe()),
                EnvEntry::AssigningWrite(VirtualReason::new(
                    VirtualReasonDesc::RType(id.name.dupe()),
                    id.loc.dupe(),
                )),
            );
        }
        Ok(())
    }

    fn declare_function(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::statement::DeclareFunction<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if self.cx.ban_declare_function_with_implementation()
            && !expr.implicit_declare
            && let Some(id) = &expr.id
        {
            self.report_declared_function_implementation(id);
        }
        if let Some(id) = &expr.id {
            self.function_identifier(id)?;
        }
        self.with_function_arguments(loc.dupe(), |this| {
            this.type_annotation(&expr.annot)?;
            if let Some(predicate) = &expr.predicate {
                this.predicate(predicate)?;
            }
            this.syntax_opt(expr.comments.as_ref())?;
            this.hoist_annotations(|this_inner| this_inner.type_annotation(&expr.annot))
        })
    }

    fn function_params(
        &mut self,
        params: &flow_parser::ast::function::Params<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if let Some((loc, name)) = &self.env_state.inferred_type_guard_candidate {
            let entry = self.env_read(name);
            let id = self.env_state.env.val(&entry).id;
            let info = TypeGuardNameInfo(Rc::new(TypeGuardNameInfoInner {
                loc: loc.dupe(),
                name: name.dupe(),
                id,
                havoced: RefCell::new(None),
                inferred: true,
                is_assertion: false,
            }));
            self.env_state.type_guard_name = Some(info);
        }
        ast_visitor::function_params_default(self, params)
    }

    fn function_body_any(
        &mut self,
        body: &ast::function::Body<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let body_loc = match body {
            ast::function::Body::BodyBlock((loc, _)) => loc,
            ast::function::Body::BodyExpression(expr) => expr.loc(),
        };
        if self
            .active_jsdoc_type_guard
            .as_ref()
            .is_some_and(|(bl, ..)| bl == body_loc)
            && let Some((_, loc, name, is_assertion)) = self.active_jsdoc_type_guard.take()
        {
            let entry = self.env_read(&name);
            let id = self.env_state.env.val(&entry).id;
            let info = TypeGuardNameInfo(Rc::new(TypeGuardNameInfoInner {
                loc,
                name,
                id,
                havoced: RefCell::new(None),
                inferred: false,
                is_assertion,
            }));
            self.env_state.type_guard_name = Some(info);
        }
        ast_visitor::function_body_any_default(self, body)
    }

    fn type_guard_annotation(
        &mut self,
        tg: &flow_parser::ast::types::TypeGuardAnnotation<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let guard_id = &tg.guard.guard.0;
        let loc = guard_id.loc.dupe();
        let name = guard_id.name.dupe();
        let entry = self.env_read(&name);
        let id = self.env_state.env.val(&entry).id;
        let info = TypeGuardNameInfo(Rc::new(TypeGuardNameInfoInner {
            loc,
            name,
            id,
            havoced: RefCell::new(None),
            inferred: false,
            is_assertion: matches!(tg.guard.kind, TypeGuardKind::Asserts),
        }));
        self.env_state.type_guard_name = Some(info);
        ast_visitor::type_guard_annotation_default(self, tg)
    }

    fn class_(
        &mut self,
        loc: &ALoc,
        cls: &flow_parser::ast::class::Class<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        super_call_in_derived_ctor_checker::check(
            self.enable_enums,
            &mut |msg| Fl::add_output(self.cx, msg),
            loc.dupe(),
            cls,
        );
        self.class_stack.push_back(loc.dupe());
        let mut modified_cls = cls.clone();
        modified_cls.body.loc = loc.dupe();
        // Give class body the location of the entire class,
        // so class body visitor can use it as the def loc of super.
        self.class_impl(loc, &modified_cls)?;
        self.class_stack.pop_back();
        Ok(())
    }

    fn class_identifier(
        &mut self,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        // Called by `declare class`. Use ClassBinding (matching `class_identifier_opt`)
        // so that on a same-namespace conflict (e.g. `declare const C; declare class C`)
        // the type-side AssigningWrite at this loc — installed by `mk_type_env` — is
        // preserved by `error_assignment` rather than overwritten with NonAssigningWrite.
        // Otherwise the class's type binding disappears from the name_def graph and any
        // later type-position read of `C` (such as a constructor return type) crashes
        // with `MissingEnvWrite`.
        self.check_class_name(ident.loc.dupe(), &ident.name);
        self.bind_pattern_identifier_customized(
            PatternWriteKind::ClassBinding,
            ident.loc.dupe(),
            &ident.name,
            ssa_val::one,
        );
        ast_visitor::identifier_default(self, ident)?;
        Ok(())
    }

    fn class_body(
        &mut self,
        cls_body: &flow_parser::ast::class::Body<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_analysis::bindings;
        use flow_parser::ast::class::BodyElement;

        let ast::class::Body {
            loc,
            body,
            comments: _,
        } = cls_body;

        let (static_body, instance_body): (Vec<_>, Vec<_>) =
            body.iter().partition(|element| match element {
                BodyElement::Method(method) => method.static_,
                BodyElement::Property(prop) => prop.static_,
                BodyElement::PrivateField(field) => field.static_,
                BodyElement::DeclareMethod(dm) => dm.static_,
                BodyElement::StaticBlock(_) => true,
                BodyElement::AbstractMethod(_) => false,
                BodyElement::AbstractProperty(_) => false,
                BodyElement::IndexSignature(idx) => idx.static_,
            });

        let mut this_super_bindings = bindings::Bindings::empty();
        this_super_bindings.add(bindings::Entry {
            loc: loc.dupe(),
            key: VarKey::Name(FlowSmolStr::from("this")),
            kind: bindings::Kind::Const,
        });
        this_super_bindings.add(bindings::Entry {
            loc: loc.dupe(),
            key: VarKey::Name(FlowSmolStr::from("super")),
            kind: bindings::Kind::Const,
        });
        let field_inits = Rc::new(if self.strict_property_initialization {
            field_init_bindings(&instance_body)
        } else {
            Bindings::empty()
        });
        let constructor_loc = instance_body.iter().find_map(|element| match element {
            BodyElement::Method(method)
                if matches!(
                    method.kind,
                    flow_parser::ast::class::MethodKind::Constructor
                ) =>
            {
                Some(method.value.0.dupe())
            }
            _ => None,
        });
        let has_constructor = constructor_loc.is_some();
        let saved_field_inits = std::mem::replace(
            &mut self.env_state.class_field_inits,
            constructor_loc.map(|loc| (loc, field_inits.dupe())),
        );
        let saved_in_constructor = std::mem::replace(&mut self.env_state.in_constructor, false);
        let saved_field_initializer = std::mem::take(&mut self.env_state.field_initializer);
        let result = self
            .with_scoped_bindings(
                ThisSuperBindingEnv::ClassInstanceEnv,
                &this_super_bindings,
                |this| this.class_elements(&instance_body),
            )
            .and_then(|()| {
                self.in_static_member(|this| {
                    this.with_scoped_bindings(
                        ThisSuperBindingEnv::ClassStaticEnv,
                        &this_super_bindings,
                        |this| this.class_elements(&static_body),
                    )
                })
            });
        self.env_state.class_field_inits = saved_field_inits;
        self.env_state.in_constructor = saved_in_constructor;
        self.env_state.field_initializer = saved_field_initializer;
        if !has_constructor {
            // Without a constructor, nothing assigns the fields.
            for (_, (_, entries)) in field_inits.to_map() {
                let (decl_loc, _) = entries.first();
                let unassigned =
                    ssa_val::uninitialized(&mut *self.cache.borrow_mut(), decl_loc.dupe());
                self.record_field_init_check(decl_loc.dupe(), unassigned);
            }
        }
        result
    }

    fn class_method(
        &mut self,
        meth: &flow_parser::ast::class::Method<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let ast::class::Method {
            loc: _,
            kind,
            key,
            value: (f_loc, f),
            static_: _,
            override_: _,
            ts_accessibility: _,
            decorators,
            comments: _,
        } = meth;
        let jsdoc_types = self.jsdoc_types.dupe();
        let jsdoc_annot = jsdoc_types.class_member(&meth.loc);
        self.object_key(key)?;
        // When there is no `this` annotation, we treat the method like an arrow function:
        // it will now inherit `this` from parent scope.
        self.with_jsdoc_method(
            f,
            jsdoc_annot,
            *kind == ast::class::MethodKind::Method,
            true,
            |this, has_this_param| {
                if has_this_param {
                    this.this_binding_method(f_loc, f)
                } else {
                    this.non_this_binding_function(f_loc, f)
                }
            },
        )?;
        for d in decorators.iter() {
            self.class_decorator(d)?;
        }
        Ok(())
    }

    fn class_property(
        &mut self,
        prop: &flow_parser::ast::class::Property<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.class_member(&prop.loc) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        let static_ = prop.static_;
        if static_ {
            ast_visitor::class_property_default(self, prop)
        } else {
            self.under_uninitialized_env(|this| {
                let env = this.env_snapshot();
                this.run(
                    |this2| ast_visitor::class_property_default(this2, prop),
                    |this2| {
                        this2.reset_env(&env);
                        Ok(())
                    },
                )
            })
        }
    }

    fn class_property_value(
        &mut self,
        value: &flow_parser::ast::class::property::Value<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        if let FieldInitializer::Pending(uninitialized) =
            std::mem::take(&mut self.env_state.field_initializer)
        {
            self.env_state.field_initializer = FieldInitializer::Running(uninitialized);
        }
        let result = match value {
            ast::class::property::Value::Initialized(expr) => self
                .with_illegal_arguments_if_function_arguments(expr.loc().dupe(), |this| {
                    ast_visitor::class_property_value_default(this, value)
                }),
            ast::class::property::Value::Declared | ast::class::property::Value::Uninitialized => {
                ast_visitor::class_property_value_default(self, value)
            }
        };
        self.env_state.field_initializer = FieldInitializer::None;
        result
    }

    fn class_declare_method(
        &mut self,
        decl_meth: &flow_parser::ast::class::DeclareMethod<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.object_key(&decl_meth.key)?;
        self.with_function_arguments(decl_meth.loc.dupe(), |this| {
            this.type_annotation(&decl_meth.annot)
        })?;
        self.syntax_opt(decl_meth.comments.as_ref())
    }

    fn class_abstract_method(
        &mut self,
        abs_meth: &flow_parser::ast::class::AbstractMethod<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.object_key(&abs_meth.key)?;
        self.with_function_arguments(abs_meth.loc.dupe(), |this| {
            this.function_type(&abs_meth.annot.1)
        })?;
        self.syntax_opt(abs_meth.comments.as_ref())
    }

    fn class_private_field(
        &mut self,
        field: &flow_parser::ast::class::PrivateField<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let jsdoc_types = self.jsdoc_types.dupe();
        if let Some(annot) = jsdoc_types.class_member(&field.loc) {
            self.visit_jsdoc_type_annot(annot)?;
        }
        let static_ = field.static_;
        if static_ {
            ast_visitor::class_private_field_default(self, field)
        } else {
            self.under_uninitialized_env(|this| {
                let env = this.env_snapshot();
                this.run(
                    |this2| ast_visitor::class_private_field_default(this2, field),
                    |this2| {
                        this2.reset_env(&env);
                        Ok(())
                    },
                )
            })
        }
    }

    fn record_declaration(
        &mut self,
        loc: &ALoc,
        record: &flow_parser::ast::statement::RecordDeclaration<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let name_loc = record.id.loc.dupe();
        let name = &record.id.name;

        self.class_stack.push_back(loc.dupe());
        self.check_class_name(name_loc.dupe(), name);

        let mut modified_record = record.clone();
        modified_record.body.loc = loc.dupe();
        scope_builder::record_declaration(self, true, &modified_record, &|v, f| {
            v.hoist_annotations(f)
        })?;

        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;

        let record_self_reason =
            VirtualReason::new(VirtualReasonDesc::RType(name.dupe()), name_loc.dupe());
        if self.is_assigning_write(&env_api::EnvKey::ordinary(name_loc.dupe())) {
            let self_write = env_api::EnvEntry::AssigningWrite(record_self_reason);
            let this_write =
                env_api::EnvEntry::AssigningWrite(VirtualReason::new(None, loc.dupe()));
            let super_write =
                env_api::EnvEntry::AssigningWrite(VirtualReason::new(None, loc.dupe()));

            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassSelfLoc, loc.dupe()),
                self_write,
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassInstanceThisLoc, loc.dupe()),
                this_write.dupe(),
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassInstanceSuperLoc, loc.dupe()),
                super_write.dupe(),
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassStaticThisLoc, loc.dupe()),
                this_write,
            );
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::ClassStaticSuperLoc, loc.dupe()),
                super_write,
            );
        }

        self.class_stack.pop_back();
        Ok(())
    }

    fn record_declaration_body(
        &mut self,
        body: &flow_parser::ast::statement::record_declaration::Body<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_analysis::bindings;
        use flow_parser::ast::statement::record_declaration::BodyElement;

        let ast::statement::record_declaration::Body {
            loc,
            body: elements,
            comments: _,
        } = body;

        let (static_elements, instance_elements): (Vec<_>, Vec<_>) =
            elements.iter().partition(|element| match element {
                BodyElement::Method(method) => method.static_,
                BodyElement::Property(_) => false,
                BodyElement::StaticProperty(_) => true,
            });

        let mut this_super_bindings = bindings::Bindings::empty();
        this_super_bindings.add(bindings::Entry {
            loc: loc.dupe(),
            key: VarKey::Name(FlowSmolStr::from("this")),
            kind: bindings::Kind::Const,
        });
        this_super_bindings.add(bindings::Entry {
            loc: loc.dupe(),
            key: VarKey::Name(FlowSmolStr::from("super")),
            kind: bindings::Kind::Const,
        });

        self.with_scoped_bindings(
            ThisSuperBindingEnv::ClassInstanceEnv,
            &this_super_bindings,
            |this| {
                for element in &instance_elements {
                    this.record_declaration_body_element(element)?;
                }
                Ok(())
            },
        )?;
        self.with_scoped_bindings(
            ThisSuperBindingEnv::ClassStaticEnv,
            &this_super_bindings,
            |this| {
                for element in &static_elements {
                    this.record_declaration_body_element(element)?;
                }
                Ok(())
            },
        )?;

        Ok(())
    }

    fn record_declaration_property(
        &mut self,
        prop: &flow_parser::ast::statement::record_declaration::Property<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.under_uninitialized_env(|this| {
            let env = this.env_snapshot();
            this.run(
                |this2| {
                    this2.object_key(&prop.key)?;
                    this2.type_annotation(&prop.annot)?;
                    if let Some(default_value) = &prop.default_value {
                        this2.with_illegal_arguments_if_function_arguments(
                            default_value.loc().dupe(),
                            |this3| this3.expression(default_value),
                        )?;
                    }
                    this2.syntax_opt(prop.comments.as_ref())
                },
                |this2| {
                    this2.reset_env(&env);
                    Ok(())
                },
            )
        })?;
        Ok(())
    }

    fn record_declaration_static_property(
        &mut self,
        prop: &flow_parser::ast::statement::record_declaration::StaticProperty<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.object_key(&prop.key)?;
        self.type_annotation(&prop.annot)?;
        self.with_illegal_arguments_if_function_arguments(prop.value.loc().dupe(), |this| {
            this.expression(&prop.value)
        })?;
        self.syntax_opt(prop.comments.as_ref())
    }

    fn object(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Object<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let properties = &expr.properties;
        let checks =
            flow_env_builder::eq_test::object_properties_possible_sentinel_refinements(properties);
        self.add_sentinel_check_writes(checks);
        if flow_env_builder::object_this::object_has_this_using_member(expr, &self.jsdoc_types) {
            use flow_common::reason::VirtualReason;
            self.env_state.write_entries.insert(
                env_api::EnvKey::new(env_api::DefLocType::FunctionThisLoc, loc.dupe()),
                env_api::EnvEntry::AssigningWrite(VirtualReason::new(None, loc.dupe())),
            );
        }
        ast_visitor::object_default(self, loc, expr)
    }

    fn object_property(
        &mut self,
        prop: &flow_parser::ast::expression::object::NormalProperty<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::object::NormalProperty;

        let jsdoc_types = self.jsdoc_types.dupe();
        let jsdoc_annot = jsdoc_types.object_property(prop.loc());
        match prop {
            NormalProperty::Init {
                loc: _,
                key: _,
                value: _,
                shorthand: _,
            } => {
                if let Some(annot) = jsdoc_annot {
                    self.visit_jsdoc_type_annot(annot)?;
                }
                ast_visitor::object_property_default(self, prop)
            }
            NormalProperty::Method { loc: _, key, value }
            | NormalProperty::Get {
                loc: _,
                key,
                value,
                comments: _,
            }
            | NormalProperty::Set {
                loc: _,
                key,
                value,
                comments: _,
            } => {
                self.object_key(key)?;
                let (loc, func) = value;
                let member_kind = match prop {
                    NormalProperty::Method { .. } => {
                        flow_env_builder::object_this::ObjectThisMemberKind::Method
                    }
                    NormalProperty::Get { .. } => {
                        flow_env_builder::object_this::ObjectThisMemberKind::Get
                    }
                    NormalProperty::Set { .. } => {
                        flow_env_builder::object_this::ObjectThisMemberKind::Set
                    }
                    NormalProperty::Init { .. } => unreachable!(),
                };
                if flow_env_builder::object_this::uses_this(func)
                    || flow_env_builder::object_this::has_explicit_this_param(
                        member_kind,
                        func,
                        jsdoc_annot,
                    )
                {
                    let illegal_super_binding = flow_analysis::bindings::Bindings::singleton(
                        flow_analysis::bindings::Entry {
                            loc: loc.dupe(),
                            key: VarKey::Name(FlowSmolStr::new_inline("super")),
                            kind: flow_analysis::bindings::Kind::Const,
                        },
                    );
                    let is_method = matches!(prop, NormalProperty::Method { .. });
                    self.with_scoped_bindings(
                        ThisSuperBindingEnv::IllegalThisEnv,
                        &illegal_super_binding,
                        |this| {
                            this.with_jsdoc_method(
                                func,
                                jsdoc_annot,
                                is_method,
                                true,
                                |this_inner, has_this_param| {
                                    if !has_this_param {
                                        use flow_common::reason::VirtualReason;
                                        this_inner.env_state.write_entries.insert(
                                            env_api::EnvKey::new(
                                                env_api::DefLocType::FunctionThisLoc,
                                                loc.dupe(),
                                            ),
                                            env_api::EnvEntry::AssigningWrite(VirtualReason::new(
                                                None,
                                                loc.dupe(),
                                            )),
                                        );
                                    }
                                    this_inner.this_binding_method(loc, func)
                                },
                            )
                        },
                    )
                } else {
                    let mut illegal_this_super_binding =
                        flow_analysis::bindings::Bindings::singleton(
                            flow_analysis::bindings::Entry {
                                loc: loc.dupe(),
                                key: VarKey::Name(FlowSmolStr::new_inline("this")),
                                kind: flow_analysis::bindings::Kind::Const,
                            },
                        );
                    illegal_this_super_binding.add(flow_analysis::bindings::Entry {
                        loc: loc.dupe(),
                        key: VarKey::Name(FlowSmolStr::new_inline("super")),
                        kind: flow_analysis::bindings::Kind::Const,
                    });
                    // Do not bind this to a function-level this as usual. We use arrow function visitor
                    // so that we purposely skip this binding, and instead we bind this under a special
                    // IllegalThisEnv.
                    self.with_scoped_bindings(
                        ThisSuperBindingEnv::IllegalThisEnv,
                        &illegal_this_super_binding,
                        |this| {
                            this.with_jsdoc_method(
                                func,
                                jsdoc_annot,
                                matches!(prop, NormalProperty::Method { .. }),
                                false,
                                |this_inner, _| this_inner.non_this_binding_function(loc, func),
                            )
                        },
                    )
                }
            }
        }
    }

    fn call(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Call<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::mk_reason;
        use flow_common::refinement_invalidation::Reason;

        let ast::expression::Call {
            callee,
            targs,
            arguments,
            comments: _,
        } = expr;

        match flow_parser::ast_utils::get_call_to_object_dot_freeze_arg(callee, targs, arguments) {
            Some((obj_loc, obj)) => {
                ast_visitor::expression_default(self, callee)?;
                self.object(obj_loc, obj)?;
                let call_expr = flow_parser::ast::expression::Expression::new(
                    flow_parser::ast::expression::ExpressionInner::Call {
                        loc: loc.dupe(),
                        inner: Arc::new(expr.clone()),
                    },
                );
                let reason = mk_reason(None, call_expr.loc().dupe());
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, loc.dupe()),
                    env_api::EnvEntry::AssigningWrite(reason),
                );
            }
            None => {
                ast_visitor::call_default(self, loc, expr)?;
                let assertion = self.assertion_calls.get(callee.loc()).copied();
                if let Some(assertion) = assertion
                    && bare_assertion_call_always_throws(assertion, &expr.arguments.arguments)
                {
                    self.raise_abrupt_completion(AbruptCompletion::Throw)?;
                }
                // Proven assertion calls (e.g. a userland `invariant`) are assumed
                // pure: unlike ordinary calls they do not invalidate refinements.
                if assertion.is_none() {
                    self.havoc_current_env(Reason::FunctionCall, loc.dupe());
                }
            }
        }
        Ok(())
    }

    fn arg_list(
        &mut self,
        arg_list: &flow_parser::ast::expression::ArgList<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::mk_reason;
        use flow_parser::ast::expression::ExpressionOrSpread;

        let ast::expression::ArgList {
            loc: _,
            arguments,
            comments: _,
        } = arg_list;
        for arg in arguments.iter() {
            let expr = match arg {
                ExpressionOrSpread::Expression(expr) => expr,
                ExpressionOrSpread::Spread(spread) => &spread.argument,
            };
            let loc = expr.loc().dupe();
            if !self.provider_info.is_array_provider(&loc) {
                let reason = mk_reason(None, expr.loc().dupe());
                self.env_state.write_entries.insert(
                    env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, loc),
                    env_api::EnvEntry::AssigningWrite(reason),
                );
            }
        }
        ast_visitor::arg_list_default(self, arg_list)
    }

    fn new(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::New<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::refinement_invalidation::Reason;

        ast_visitor::new_default(self, loc, expr)?;
        self.havoc_current_env(Reason::ConstructorCall, loc.dupe());
        Ok(())
    }

    fn unary_expression(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Unary<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::refinement_invalidation::Reason;
        use flow_parser::ast::expression::UnaryOperator;

        let ast::expression::Unary {
            argument,
            operator,
            comments: _,
        } = expr;
        self.expression(argument)?;
        match operator {
            UnaryOperator::Await => {
                self.havoc_current_env(Reason::Await, loc.dupe());
            }
            UnaryOperator::Delete => {
                self.delete(loc.dupe(), argument);
            }
            UnaryOperator::Minus
            | UnaryOperator::Plus
            | UnaryOperator::Not
            | UnaryOperator::BitNot
            | UnaryOperator::Typeof
            | UnaryOperator::Void
            | UnaryOperator::Nonnull => {}
        }
        Ok(())
    }

    fn yield_(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Yield<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::refinement_invalidation::Reason;
        if self.env_state.yields_read_generator_next {
            let next = self
                .synthetic_env_read_opt(SyntheticVar::GeneratorNext)
                .expect("should be bound by the generator that contains the `yield`");
            self.record_read(loc.dupe(), next, None);
        }
        ast_visitor::yield_default(self, loc, expr)?;
        self.havoc_current_env(Reason::Yield, loc.dupe());
        Ok(())
    }

    fn object_key_computed(
        &mut self,
        key: &flow_parser::ast::ComputedKey<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_common::reason::mk_reason;

        let ast::ComputedKey {
            loc: _,
            expression,
            comments: _,
        } = key;
        let expression_loc = expression.loc().dupe();
        let reason = mk_reason(None, expression.loc().dupe());
        self.env_state.write_entries.insert(
            env_api::EnvKey::new(env_api::DefLocType::ExpressionLoc, expression_loc),
            env_api::EnvEntry::AssigningWrite(reason),
        );
        self.expression(expression)?;
        Ok(())
    }

    // Labeled statements handle labeled breaks, but also push labeled continues
    // that are expected to be handled by immediately nested loops.
    fn labeled_statement(
        &mut self,
        _loc: &ALoc,
        stmt: &flow_parser::ast::statement::Labeled<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.expecting_abrupt_completions(|this| {
            let ast::statement::Labeled {
                label,
                body,
                comments: _,
            } = stmt;

            let label_name: Option<abrupt_completion::Label> = Some(label.name.dupe().into());
            this.env_state
                .possible_labeled_continues
                .push(AbruptCompletion::Continue(label_name.dupe()));
            let completion_state = this.run_to_completion(|r| r.statement(body));
            this.env_state.possible_labeled_continues.clear();
            this.commit_abrupt_completion_matching(
                |c| matches!(c, AbruptCompletion::Break(l) if *l == label_name),
                completion_state.as_ref(),
            )
        })
    }

    fn statement(
        &mut self,
        stmt: &flow_parser::ast::statement::Statement<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        match stmt.deref() {
            StatementInner::While { loc: _, inner: _ }
            | StatementInner::DoWhile { loc: _, inner: _ }
            | StatementInner::For { loc: _, inner: _ }
            | StatementInner::ForIn { loc: _, inner: _ }
            | StatementInner::ForOf { loc: _, inner: _ }
            | StatementInner::Labeled { loc: _, inner: _ } => {}
            StatementInner::Block { loc: _, inner: _ }
            | StatementInner::Break { loc: _, inner: _ }
            | StatementInner::ClassDeclaration { loc: _, inner: _ }
            | StatementInner::ComponentDeclaration { loc: _, inner: _ }
            | StatementInner::Continue { loc: _, inner: _ }
            | StatementInner::Debugger { loc: _, inner: _ }
            | StatementInner::DeclareClass { loc: _, inner: _ }
            | StatementInner::DeclareComponent { loc: _, inner: _ }
            | StatementInner::DeclareEnum { loc: _, inner: _ }
            | StatementInner::EnumDeclaration { loc: _, inner: _ }
            | StatementInner::DeclareExportDeclaration { loc: _, inner: _ }
            | StatementInner::DeclareFunction { loc: _, inner: _ }
            | StatementInner::DeclareInterface { loc: _, inner: _ }
            | StatementInner::InterfaceDeclaration { loc: _, inner: _ }
            | StatementInner::DeclareModule { loc: _, inner: _ }
            | StatementInner::DeclareModuleExports { loc: _, inner: _ }
            | StatementInner::DeclareNamespace { loc: _, inner: _ }
            | StatementInner::DeclareTypeAlias { loc: _, inner: _ }
            | StatementInner::TypeAlias { loc: _, inner: _ }
            | StatementInner::DeclareOpaqueType { loc: _, inner: _ }
            | StatementInner::OpaqueType { loc: _, inner: _ }
            | StatementInner::DeclareVariable { loc: _, inner: _ }
            | StatementInner::Empty { loc: _, inner: _ }
            | StatementInner::ExportDefaultDeclaration { loc: _, inner: _ }
            | StatementInner::ExportNamedDeclaration { loc: _, inner: _ }
            | StatementInner::ExportAssignment { loc: _, inner: _ }
            | StatementInner::NamespaceExportDeclaration { loc: _, inner: _ }
            | StatementInner::Expression { loc: _, inner: _ }
            | StatementInner::FunctionDeclaration { loc: _, inner: _ }
            | StatementInner::If { loc: _, inner: _ }
            | StatementInner::ImportDeclaration { loc: _, inner: _ }
            | StatementInner::ImportEqualsDeclaration { loc: _, inner: _ }
            | StatementInner::Match { loc: _, inner: _ }
            | StatementInner::RecordDeclaration { loc: _, inner: _ }
            | StatementInner::Return { loc: _, inner: _ }
            | StatementInner::Switch { loc: _, inner: _ }
            | StatementInner::Throw { loc: _, inner: _ }
            | StatementInner::Try { loc: _, inner: _ }
            | StatementInner::VariableDeclaration { loc: _, inner: _ }
            | StatementInner::With { loc: _, inner: _ } => {
                self.env_state.possible_labeled_continues.clear();
            }
        }
        ast_visitor::statement_default(self, stmt)
    }

    fn statement_list(
        &mut self,
        stmts: &[flow_parser::ast::statement::Statement<ALoc, ALoc>],
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::statement::VariableDeclaration;
        use flow_parser::ast::statement::variable::Declarator;

        // Function declarations are hoisted to the top of a block, so that they may be considered
        // initialized before they are read.
        let stmts_hoisted =
            flow_parser::ast_utils::hoist_function_and_component_declarations(stmts);
        // If there is any abnormal control flow, add errors on any statements that are
        // lexically after the place where abnormal control was raised.
        let abrupt_completion = stmts_hoisted.iter().fold(None, |abrupt_completion, stmt| {
            if abrupt_completion.is_some() {
                match stmt.deref() {
                    StatementInner::Empty { .. } => {}
                    StatementInner::VariableDeclaration { loc: _, inner } => {
                        let VariableDeclaration {
                            declarations,
                            kind: _,
                            comments: _,
                        } = &**inner;
                        for declarator in declarations.iter() {
                            match declarator {
                                Declarator {
                                    loc: _,
                                    id: _,
                                    init: Some(init),
                                    definite: _,
                                } => {
                                    Fl::add_output(
                                        self.cx,
                                        ErrorMessage::EUnreachable(init.loc().dupe()),
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {
                        Fl::add_output(self.cx, ErrorMessage::EUnreachable(stmt.loc().dupe()));
                    }
                }
                abrupt_completion
            } else {
                self.statement(stmt).err()
            }
        });
        Self::from_completion(abrupt_completion)
    }

    fn binary(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Binary<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::BinaryOperator;

        let operator = &expr.operator;
        let left = &expr.left;
        let right = &expr.right;

        let eq_test = |_this: &mut Self, strict: bool, sense: bool| {
            flow_env_builder::eq_test::dispatch_eq_test(
                false, // is_switch_cond_context
                strict,
                sense,
                loc.dupe(),
                left,
                right,
            );
        };

        match operator {
            BinaryOperator::StrictEqual => {
                eq_test(self, true, true);
                ast_visitor::binary_default(self, loc, expr)
            }
            BinaryOperator::StrictNotEqual => {
                eq_test(self, true, false);
                ast_visitor::binary_default(self, loc, expr)
            }
            BinaryOperator::Equal
            | BinaryOperator::NotEqual
            | BinaryOperator::Instanceof
            | BinaryOperator::LessThan
            | BinaryOperator::LessThanEqual
            | BinaryOperator::GreaterThan
            | BinaryOperator::GreaterThanEqual
            | BinaryOperator::In
            | BinaryOperator::LShift
            | BinaryOperator::RShift
            | BinaryOperator::RShift3
            | BinaryOperator::Plus
            | BinaryOperator::Minus
            | BinaryOperator::Mult
            | BinaryOperator::Exp
            | BinaryOperator::Div
            | BinaryOperator::Mod
            | BinaryOperator::BitOr
            | BinaryOperator::Xor
            | BinaryOperator::BitAnd => ast_visitor::binary_default(self, loc, expr),
        }
    }

    fn logical(
        &mut self,
        _loc: &ALoc,
        expr: &flow_parser::ast::expression::Logical<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::RefinementKind;
        use flow_parser::ast::expression::LogicalOperator;

        let ast::expression::Logical {
            operator,
            left,
            right,
            comments: _,
        } = expr;
        let left_loc = left.loc().dupe();
        self.push_refinement_scope(empty_refinements());
        // THe LHS is unconditionally evaluated, so we don't run-to-completion and catch the error here
        match operator {
            LogicalOperator::Or | LogicalOperator::And => {
                self.expression_refinement(left)?;
            }
            LogicalOperator::NullishCoalesce => {
                self.expression(left)?;
                let mut refining_locs = empty_refining_locs();
                refining_locs.insert(left_loc.dupe());
                self.add_refinement_to_expr(
                    left,
                    refining_locs,
                    RefinementKind::NotR(Rc::new(RefinementKind::MaybeR)),
                );
            }
        }
        let env1 = self.env_snapshot_without_latest_refinements();
        let env1_with_refinements = self.env_snapshot();
        match operator {
            LogicalOperator::NullishCoalesce | LogicalOperator::Or => {
                self.negate_new_refinements();
            }
            LogicalOperator::And => {}
        }
        // The RHS is _only_ evaluated if the LHS fails its check. That means that patterns like
        // x || invariant(false) should propagate the truthy refinement to the next line. We keep track
        // of the completion state on the rhs to do that. If the LHS throws then the entire expression
        // throws, so there's no need to catch the exception from the LHS
        let rhs_completion_state = self.run_to_completion(|this| this.expression(right));
        match rhs_completion_state {
            Some(AbruptCompletion::Throw) => {
                let env2 = self.env_snapshot();
                self.reset_env(&env1_with_refinements);
                self.pop_refinement_scope_without_unrefining();
                self.merge_self_env(&env2);
            }
            _ => {
                self.pop_refinement_scope();
                self.merge_self_env(&env1);
            }
        }
        Ok(())
    }

    fn expression(
        &mut self,
        expr: &flow_parser::ast::expression::Expression<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::expression::ExpressionInner;

        self.handle_array_providers(expr);
        let result = match expr.deref() {
            ExpressionInner::Call { loc: _, inner: _ }
            | ExpressionInner::OptionalCall { loc: _, inner: _ }
            | ExpressionInner::Member { loc: _, inner: _ }
            | ExpressionInner::OptionalMember { loc: _, inner: _ } => {
                self.push_refinement_scope(empty_refinements());
                let res = self.optional_chain_must_be_able_to_refine_base_object_to_non_maybe(
                    // The refinement made here is local to the expression and won't escape
                    OptionalChainingRefinement::CanApplyPropNonNullishRefi,
                    expr,
                );
                self.pop_refinement_scope();
                res
            }
            ExpressionInner::Array { loc: _, inner: _ }
            | ExpressionInner::ArrowFunction { loc: _, inner: _ }
            | ExpressionInner::AsConstExpression { loc: _, inner: _ }
            | ExpressionInner::AsExpression { loc: _, inner: _ }
            | ExpressionInner::Assignment { loc: _, inner: _ }
            | ExpressionInner::Binary { loc: _, inner: _ }
            | ExpressionInner::Class { loc: _, inner: _ }
            | ExpressionInner::Conditional { loc: _, inner: _ }
            | ExpressionInner::Function { loc: _, inner: _ }
            | ExpressionInner::Identifier { loc: _, inner: _ }
            | ExpressionInner::Import { loc: _, inner: _ }
            | ExpressionInner::JSXElement { loc: _, inner: _ }
            | ExpressionInner::JSXFragment { loc: _, inner: _ }
            | ExpressionInner::StringLiteral { loc: _, inner: _ }
            | ExpressionInner::BooleanLiteral { loc: _, inner: _ }
            | ExpressionInner::NullLiteral { loc: _, inner: _ }
            | ExpressionInner::NumberLiteral { loc: _, inner: _ }
            | ExpressionInner::BigIntLiteral { loc: _, inner: _ }
            | ExpressionInner::RegExpLiteral { loc: _, inner: _ }
            | ExpressionInner::ModuleRefLiteral { loc: _, inner: _ }
            | ExpressionInner::Logical { loc: _, inner: _ }
            | ExpressionInner::Match { loc: _, inner: _ }
            | ExpressionInner::MetaProperty { loc: _, inner: _ }
            | ExpressionInner::New { loc: _, inner: _ }
            | ExpressionInner::Object { loc: _, inner: _ }
            | ExpressionInner::Record { loc: _, inner: _ }
            | ExpressionInner::Sequence { loc: _, inner: _ }
            | ExpressionInner::Super { loc: _, inner: _ }
            | ExpressionInner::TaggedTemplate { loc: _, inner: _ }
            | ExpressionInner::TemplateLiteral { loc: _, inner: _ }
            | ExpressionInner::This { loc: _, inner: _ }
            | ExpressionInner::TypeCast { loc: _, inner: _ }
            | ExpressionInner::TSSatisfies { loc: _, inner: _ }
            | ExpressionInner::Unary { loc: _, inner: _ }
            | ExpressionInner::Update { loc: _, inner: _ }
            | ExpressionInner::Yield { loc: _, inner: _ } => {
                ast_visitor::expression_default(self, expr)
            }
        };
        result?;
        let call = if let ExpressionInner::Call { loc, inner } = expr.deref() {
            Some((loc, inner.as_ref()))
        } else if let ExpressionInner::OptionalCall { loc, inner } = expr.deref() {
            Some((loc, &inner.call))
        } else {
            None
        };
        if let Some((loc, call)) = call
            && let Some(assertion) = self.assertion_calls.get(call.callee.loc()).copied()
            && (!self.env_state.in_loop_scout
                || bare_assertion_call_always_throws(assertion, &call.arguments.arguments))
        {
            self.add_assertion_call_refinement(loc, call, assertion)?;
        }
        Ok(())
    }

    fn component_param(
        &mut self,
        param: &flow_parser::ast::statement::component_params::Param<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::statement::component_params::ParamName;

        let ast::statement::component_params::Param {
            loc: _,
            name,
            local,
            default,
            shorthand: _,
        } = param;
        match name {
            ParamName::Identifier(id) if id.name.as_str() == "ref" => {
                self.any_identifier(id.loc.dupe(), &FlowSmolStr::new_inline("React"));
            }
            ParamName::StringLiteral((loc, string_lit)) if string_lit.value.as_str() == "ref" => {
                self.any_identifier(loc.dupe(), &FlowSmolStr::new_inline("React"));
            }
            _ => {}
        }
        self.component_param_name(name)?;
        let ploc = local.loc().dupe();
        self.visit_function_or_component_param_pattern(false, ploc, local);
        self.with_current_pattern_bindings(local, |this| {
            ast_visitor::component_param_pattern_default(this, local)?;
            if let Some(default_expr) = default {
                this.with_in_param_default(|this| this.expression(default_expr))?;
            }
            Ok(())
        })
    }

    fn jsx_element(
        &mut self,
        loc: &ALoc,
        element: &flow_parser::ast::jsx::Element<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        let name = &element.opening_element.name;
        let opening_attributes = &element.opening_element.attributes;
        let checks = flow_env_builder::eq_test::jsx_attributes_possible_sentinel_refinements(
            opening_attributes,
        );
        self.add_sentinel_check_writes(checks);
        // Record a phantom read of "stylex" when the configured shorthand prop is used on
        // lowercase elements, but only if stylex is actually in scope (i.e. imported).
        if let Some(shorthand_prop_name) = self.cx.stylex_shorthand_prop().map(FlowSmolStr::new) {
            match name {
                flow_parser::ast::jsx::Name::Identifier(ident)
                    if ident
                        .name
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_lowercase) =>
                {
                    let stylex_name = FlowSmolStr::new_inline("stylex");
                    if self.env_read_opt(&stylex_name).is_some() {
                        for attr in opening_attributes.iter() {
                            match attr {
                                flow_parser::ast::jsx::OpeningAttribute::Attribute(attr_inner) => {
                                    match &attr_inner.name {
                                        flow_parser::ast::jsx::attribute::Name::Identifier(id)
                                            if id.name.as_str() == shorthand_prop_name.as_str() =>
                                        {
                                            self.any_identifier(id.loc.dupe(), &stylex_name);
                                        }
                                        _ => {}
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.jsx_function_call(loc.dupe())?;
        ast_visitor::jsx_element_default(self, loc, element)
    }

    fn jsx_fragment(
        &mut self,
        loc: &ALoc,
        fragment: &flow_parser::ast::jsx::Fragment<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        self.jsx_function_call(loc.dupe())?;
        ast_visitor::jsx_fragment_default(self, loc, fragment)
    }

    fn declare_module(
        &mut self,
        _loc: &ALoc,
        m: &flow_parser::ast::statement::DeclareModule<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_analysis::hoister::Hoister;

        let ast::statement::DeclareModule {
            id,
            body: (block_loc, block),
            comments: _,
        } = m;
        let ast::statement::Block {
            body: statements,
            comments: _,
        } = block;
        let mut hoister = Hoister::new(self.enable_enums, true);
        for stmt in statements.iter() {
            let Ok(()) = hoister.statement(stmt);
        }
        let bindings = hoister.into_bindings();
        let module = match id {
            flow_parser::ast::statement::declare_module::Id::Identifier(id) => id.name.dupe(),
            flow_parser::ast::statement::declare_module::Id::Literal((_, lit)) => lit.value.dupe(),
        };
        let saved_exclude_value_syms = std::mem::take(&mut self.env_state.exclude_value_syms);
        let saved_exclude_type_syms = std::mem::take(&mut self.env_state.exclude_type_syms);
        let saved_declare_module = self.env_state.current_declare_module.replace(module.dupe());
        // Like TypeScript, a name that a module augmentation declares refers to the declaration
        // merged into the module, like a name that a `declare global` block declares.
        if self.cx.augments_module(&module) {
            self.statements_with_global_bindings(
                block_loc.dupe(),
                bindings,
                statements,
                Some(module.as_str()),
            );
        } else {
            self.statements_with_bindings(block_loc.dupe(), bindings, statements);
        }
        self.env_state.current_declare_module = saved_declare_module;
        self.env_state.exclude_value_syms = saved_exclude_value_syms;
        self.env_state.exclude_type_syms = saved_exclude_type_syms;
        Ok(())
    }

    fn declare_namespace(
        &mut self,
        _loc: &ALoc,
        m: &flow_parser::ast::statement::DeclareNamespace<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use env_api::DefLocType;
        use env_api::EnvKey;
        use flow_analysis::hoister::Hoister;
        use flow_common::reason::VirtualReason;
        use flow_common::reason::VirtualReasonDesc;
        use flow_parser::ast::statement::declare_namespace::Id;

        let ast::statement::DeclareNamespace {
            id,
            body: (block_loc, block),
            implicit_declare: _,
            comments: _,
            keyword: _,
        } = m;
        match id {
            Id::Global(_) => {}
            Id::Local(id) => {
                let type_only = m
                    .body
                    .1
                    .body
                    .iter()
                    .all(flow_parser::ast_utils::is_type_only_declaration_statement);
                let merged_with_declaration = self.env_read_opt(&id.name).is_some_and(|env_val| {
                    env_val.def_loc.as_ref().is_some_and(|def_loc| {
                        def_loc < &id.loc
                            && (matches!(
                                env_val.kind,
                                BindingsKind::Function
                                    | BindingsKind::DeclaredFunction
                                    | BindingsKind::Class
                                    | BindingsKind::DeclaredClass
                            ) || (type_only
                                && match env_val.kind {
                                    BindingsKind::DeclaredVar
                                    | BindingsKind::DeclaredLet
                                    | BindingsKind::DeclaredConst => true,
                                    BindingsKind::Var | BindingsKind::Let | BindingsKind::Const => {
                                        self.provider_info.providers_of_def(def_loc).is_some_and(
                                            |info| {
                                                info.providers
                                                    .iter()
                                                    .any(|p| p.reason.loc() == def_loc)
                                            },
                                        )
                                    }
                                    _ => false,
                                }))
                    })
                });
                if !merged_with_declaration {
                    // Like TypeScript, a namespace with values merges into an earlier namespace of
                    // the same name. Its declaration still resolves, for the earlier one to read.
                    let merged_namespace_loc = if self.is_ts && !type_only {
                        self.env_read_opt(&id.name)
                            .and_then(|env_val| match env_val.kind {
                                BindingsKind::DeclaredNamespace => env_val
                                    .def_loc
                                    .as_ref()
                                    .filter(|def_loc| *def_loc < &id.loc)
                                    .map(|def_loc| def_loc.dupe()),
                                _ => None,
                            })
                    } else {
                        None
                    };
                    match merged_namespace_loc {
                        Some(def_loc) => {
                            self.env_state
                                .namespace_merge_conflicts
                                .entry(def_loc)
                                .or_default()
                                .push(id.loc.dupe());
                            let reason = VirtualReason::new(
                                VirtualReasonDesc::RIdentifier(id.name.dupe()),
                                id.loc.dupe(),
                            );
                            self.env_state.write_entries.insert(
                                EnvKey::new(DefLocType::OrdinaryNameLoc, id.loc.dupe()),
                                EnvEntry::AssigningWrite(reason),
                            );
                        }
                        None if type_only => self.binding_type_identifier(id)?,
                        None => self
                            .pattern_identifier(Some(flow_parser::ast::VariableKind::Const), id)?,
                    }
                }
            }
        }

        let ast::statement::Block {
            body: statements,
            comments: _,
        } = block;
        let mut hoister = Hoister::new(self.enable_enums, true);
        for stmt in statements.iter() {
            let Ok(()) = hoister.statement(stmt);
        }
        let bindings = hoister.into_bindings();
        let saved_declare_namespace_path = if let Id::Local(id) = id {
            Some(
                self.env_state
                    .declare_namespace_read_recorder
                    .enter_local_namespace(id.name.dupe(), id.loc.dupe()),
            )
        } else {
            None
        };
        let saved_exclude_value_syms = std::mem::take(&mut self.env_state.exclude_value_syms);
        let saved_exclude_type_syms = std::mem::take(&mut self.env_state.exclude_type_syms);
        let _completion = if matches!(id, Id::Global(_)) {
            self.statements_with_global_bindings(block_loc.dupe(), bindings, statements, None)
        } else {
            self.statements_with_bindings(block_loc.dupe(), bindings, statements)
        };
        self.env_state.exclude_value_syms = saved_exclude_value_syms;
        self.env_state.exclude_type_syms = saved_exclude_type_syms;
        if let Some(saved_path) = saved_declare_namespace_path {
            self.env_state
                .declare_namespace_read_recorder
                .restore_current_path(saved_path);
        }
        Ok(())
    }

    // Skip destructuring patterns in function type params (e.g. in
    // `declare function f({a}: T): R`), as they are not runtime bindings.
    // But still visit the type annotation so type references get registered.
    fn function_param_type_pattern(
        &mut self,
        patt: &'ast flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), AbruptCompletion> {
        use flow_parser::ast::pattern::Pattern;
        let annot = match patt {
            Pattern::Object { loc: _, inner } => {
                let ast::pattern::Object {
                    properties: _,
                    annot,
                    optional: _,
                    comments: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Array { loc: _, inner } => {
                let ast::pattern::Array {
                    elements: _,
                    annot,
                    optional: _,
                    comments: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Identifier { loc: _, inner } => {
                let ast::pattern::Identifier {
                    name: _,
                    annot,
                    optional: _,
                } = inner.as_ref();
                annot
            }
            Pattern::Expression { loc: _, inner: _ } => return Ok(()),
        };
        self.type_annotation_hint(annot)?;
        Ok(())
    }
}

// The EnvBuilder does not traverse dead code, but statement.rs does. Dead code
// is an error in Flow, so type checking after that point is not very meaningful.
// In order to support statement.rs's queries, we must ensure that the value map we
// send to it has the dead code reads filled in. An alternative approach to this visitor
// would be to assume that if the entry does not exist in the map then it is unreachable,
// but that assumes that the EnvBuilder is 100% correct. This approach lets us discriminate
// between real dead code and issues with the EnvBuilder, which seems far better than
// the alternative.
struct DeadCodeMarker<'a, Cx: Context> {
    cx: &'a mut Cx,
    values: Values<ALoc>,
    write_entries: EnvMap<ALoc, EnvEntry<ALoc>>,
    jsx_base_name: Option<FlowSmolStr>,
    /// As in `NameResolverState`.
    yields_read_generator_next: bool,
    jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc>,
    pending_jsdoc_has_available_return: bool,
}

impl<'a, Cx: Context> DeadCodeMarker<'a, Cx> {
    fn new(
        cx: &'a mut Cx,
        jsx_base_name: Option<FlowSmolStr>,
        values: Values<ALoc>,
        write_entries: EnvMap<ALoc, EnvEntry<ALoc>>,
    ) -> Self {
        DeadCodeMarker {
            cx,
            values,
            write_entries,
            jsx_base_name,
            yields_read_generator_next: false,
            jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap::empty(),
            pending_jsdoc_has_available_return: false,
        }
    }

    fn jsdoc_annot_has_available_return(
        annot: &ast::types::Annotation<ALoc, ALoc>,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> bool {
        matches!(func.return_, ast::function::ReturnAnnot::Missing(_))
            && matches!(
                annot.annotation.deref(),
                TypeInner::Function { inner, .. }
                    if matches!(inner.return_, ast::types::function::ReturnAnnotation::Available(_))
            )
    }

    fn any_identifier(&mut self, loc: ALoc, name: FlowSmolStr) {
        self.mark_unreachable_read(loc, Some(name));
    }

    fn mark_unreachable_read(&mut self, loc: ALoc, name: Option<FlowSmolStr>) {
        use env_api::Read;
        use env_api::WriteLoc;

        self.values
            .entry(ReadKey::ordinary(loc.dupe()))
            .or_insert_with(|| Read {
                def_loc: None,
                write_locs: Rc::new(vec![WriteLoc::Unreachable(loc)]),
                val_kind: env_api::ValKind::Value,
                name,
                id: None,
            });
    }

    fn jsx_function_call(&mut self, loc: ALoc) {
        use flow_common::options::JsxMode;
        use flow_common::options::ReactRuntime;
        match (self.cx.react_runtime(), &self.jsx_base_name, self.cx.jsx()) {
            (ReactRuntime::Classic, Some(name), JsxMode::JsxReact) => {
                self.any_identifier(loc, name.dupe());
            }
            (_, Some(name), JsxMode::JsxPragma(_, _)) => {
                self.any_identifier(loc, name.dupe());
            }
            (_, None, JsxMode::JsxPragma(_, ref ast)) => {
                let Ok(()) = AstVisitor::expression(self, ast);
            }
            _ => {}
        }
    }

    fn mark_dead_write(&mut self, key: env_api::EnvKey<ALoc>) {
        self.write_entries
            .entry(key)
            .or_insert(EnvEntry::NonAssigningWrite);
    }

    /// The variables that a `for-in` or `for-of` loop declares have no initializer, but the loop
    /// assigns them.
    fn loop_left_declaration(
        &mut self,
        (_, decl): &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), !> {
        decl.declarations
            .iter()
            .try_for_each(|declarator| AstVisitor::pattern(self, Some(decl.kind), &declarator.id))
    }

    fn function_expression_without_name(
        &mut self,
        is_arrow: bool,
        loc: &ALoc,
        expr: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), !> {
        scope_builder::function_expression_without_name(
            self,
            true,
            true,
            is_arrow,
            loc,
            expr,
            &|this, f| f(this),
            |this, _fun_loc, _has_this_annot, id| {
                if let Some(id) = id {
                    let Ok(()) = AstVisitor::function_identifier(this, id);
                }
                Ok(())
            },
            |this,
             _enable_enums,
             _with_types,
             is_arrow,
             fun_loc,
             generator_return_loc,
             params,
             return_,
             predicate,
             body| {
                this.lambda(
                    is_arrow,
                    fun_loc,
                    generator_return_loc,
                    params,
                    return_,
                    predicate,
                    body,
                )
            },
        )
    }

    fn visit_function_or_component_param_pattern(&mut self, loc: ALoc) {
        self.write_entries
            .entry(env_api::EnvKey {
                def_loc_type: env_api::DefLocType::FunctionParamLoc,
                loc,
            })
            .or_insert(EnvEntry::NonAssigningWrite);
    }

    fn lambda(
        &mut self,
        is_arrow: bool,
        _fun_loc: &ALoc,
        generator_return_loc: Option<&ALoc>,
        params: &flow_parser::ast::function::Params<ALoc, ALoc>,
        return_: &flow_parser::ast::function::ReturnAnnot<ALoc, ALoc>,
        predicate: Option<&flow_parser::ast::types::Predicate<ALoc, ALoc>>,
        body: &flow_parser::ast::function::Body<ALoc, ALoc>,
    ) -> Result<(), !> {
        let loc = match body {
            flow_parser::ast::function::Body::BodyBlock((loc, _)) => loc,
            flow_parser::ast::function::Body::BodyExpression(expr) => expr.loc(),
        };
        if let Some(return_loc) = generator_return_loc {
            self.write_entries
                .entry(env_api::EnvKey::new(
                    env_api::DefLocType::OrdinaryNameLoc,
                    return_loc.dupe(),
                ))
                .or_insert(EnvEntry::NonAssigningWrite);
        }
        if self.cx.exhaustive_check(loc).is_none() {
            self.cx.add_exhaustive_check(loc.dupe(), (vec![], false));
        }
        let jsdoc_has_available_return =
            std::mem::take(&mut self.pending_jsdoc_has_available_return);
        let saved_yields_read_generator_next = std::mem::replace(
            &mut self.yields_read_generator_next,
            matches!(
                return_,
                flow_parser::ast::function::ReturnAnnot::Available(_)
            ) || jsdoc_has_available_return,
        );
        let result = scope_builder::lambda(
            self,
            true,
            true,
            is_arrow,
            loc,
            generator_return_loc,
            params,
            return_,
            predicate,
            body,
        );
        self.yields_read_generator_next = saved_yields_read_generator_next;
        result
    }

    fn run(
        &mut self,
        program: &Program<ALoc, ALoc>,
        jsdoc_types: flow_parser_utils::jsdoc_type::JsdocTypeMap<ALoc>,
    ) {
        self.jsdoc_types = jsdoc_types.dupe();
        let Ok(()) = AstVisitor::program(self, program);
        for annot in jsdoc_types.iter() {
            let Ok(()) = AstVisitor::type_annotation(self, annot);
        }
    }

    fn into_values_and_entries(self) -> (Values<ALoc>, EnvMap<ALoc, EnvEntry<ALoc>>) {
        (self.values, self.write_entries)
    }
}

impl<'a, Cx: Context> scope_builder::WithBindings<ALoc, !> for DeadCodeMarker<'a, Cx> {
    fn with_bindings<T>(
        &mut self,
        _lexical: bool,
        _loc: ALoc,
        _bindings: flow_analysis::bindings::Bindings<ALoc>,
        visit: impl FnOnce(&mut Self) -> Result<T, !>,
    ) -> Result<T, !> {
        visit(self)
    }
}

impl<'ast, 'a, Cx: Context> AstVisitor<'ast, ALoc, ALoc, &'ast ALoc, !> for DeadCodeMarker<'a, Cx> {
    fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
        loc
    }

    fn normalize_type(type_: &'ast ALoc) -> &'ast ALoc {
        type_
    }

    // =========================================================================
    // Non-binding identifiers
    // =========================================================================

    fn member_property_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn typeof_member_identifier(
        &mut self,
        _ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn call_type_arg(
        &mut self,
        t: &flow_parser::ast::expression::CallTypeArg<ALoc, ALoc>,
    ) -> Result<(), !> {
        if flow_parser::ast_utils::implicit_call_type_arg_loc(
            flow_common::files::has_ts_ext(&self.cx.file()),
            t,
        )
        .is_some()
        {
            return Ok(());
        }
        ast_visitor::call_type_arg_default(self, t)
    }

    fn member_type_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn pattern_object_property_identifier_key(
        &mut self,
        _kind: Option<flow_parser::ast::VariableKind>,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn match_object_pattern_property_key(
        &mut self,
        _key: &flow_parser::ast::match_pattern::object_pattern::Key<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn match_object_pattern_property(
        &mut self,
        prop: &flow_parser::ast::match_pattern::object_pattern::Property<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_parser::ast::match_pattern::object_pattern::Property;
        match prop {
            Property::Valid { .. } => {
                ast_visitor::match_object_pattern_property_default(self, prop)
            }
            Property::InvalidShorthand { .. } => Ok(()),
        }
    }

    fn enum_member_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn object_key_identifier(
        &mut self,
        _id: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn component_param_name(
        &mut self,
        _param_name: &flow_parser::ast::statement::component_params::ParamName<ALoc, ALoc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn import_named_specifier(
        &mut self,
        import_kind: flow_parser::ast::statement::ImportKind,
        specifier: &flow_parser::ast::statement::import_declaration::NamedSpecifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        scope_builder::import_named_specifier(self, true, import_kind, specifier)
    }

    fn export_named_declaration_specifier(
        &mut self,
        specifier: &flow_parser::ast::statement::export_named_declaration::ExportSpecifier<
            ALoc,
            ALoc,
        >,
    ) -> Result<(), !> {
        let Ok(()) = self.identifier(&specifier.local);
        Ok(())
    }

    fn this_expression(
        &mut self,
        loc: &ALoc,
        _this_: &flow_parser::ast::expression::This<ALoc>,
    ) -> Result<(), !> {
        self.any_identifier(loc.dupe(), FlowSmolStr::new("this"));
        Ok(())
    }

    fn super_expression(
        &mut self,
        loc: &ALoc,
        _super_: &flow_parser::ast::expression::Super<ALoc>,
    ) -> Result<(), !> {
        self.any_identifier(loc.dupe(), FlowSmolStr::new("super"));
        Ok(())
    }

    fn binding_type_identifier(
        &mut self,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        ast_visitor::identifier_default(self, ident)
    }

    fn identifier(&mut self, ident: &flow_parser::ast::Identifier<ALoc, ALoc>) -> Result<(), !> {
        let loc = ident.loc.dupe();
        let name = ident.name.dupe();
        self.any_identifier(loc, name);
        ast_visitor::identifier_default(self, ident)
    }

    fn jsx_element_name_identifier(
        &mut self,
        ident: &flow_parser::ast::jsx::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        let loc = ident.loc.dupe();
        let name = ident.name.dupe();
        self.any_identifier(loc, name);
        ast_visitor::jsx_identifier_default(self, ident)
    }

    fn component_param(
        &mut self,
        param: &flow_parser::ast::statement::component_params::Param<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_common::options::JsxMode;
        use flow_common::options::ReactRuntime;
        use flow_parser::ast::statement::component_params::ParamName;

        let name = &param.name;
        match (
            name,
            self.cx.react_runtime(),
            &self.jsx_base_name,
            self.cx.jsx(),
        ) {
            (
                ParamName::Identifier(ident),
                ReactRuntime::Classic,
                Some(base_name),
                JsxMode::JsxReact,
            ) if ident.name.as_str() == "ref" => {
                self.any_identifier(ident.loc.dupe(), base_name.dupe());
            }
            (
                ParamName::StringLiteral((loc, lit)),
                ReactRuntime::Classic,
                Some(base_name),
                JsxMode::JsxReact,
            ) if lit.value.as_str() == "ref" => {
                self.any_identifier(loc.dupe(), base_name.dupe());
            }
            _ => {}
        }
        ast_visitor::component_param_default(self, param)
    }

    fn jsx_element(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::jsx::Element<ALoc, ALoc>,
    ) -> Result<(), !> {
        let closing_element = &expr.closing_element;
        let call_loc = match closing_element {
            None => expr.opening_element.loc.dupe(),
            _ => loc.dupe(),
        };
        self.jsx_function_call(call_loc);
        ast_visitor::jsx_element_default(self, loc, expr)
    }

    fn jsx_fragment(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::jsx::Fragment<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.jsx_function_call(loc.dupe());
        ast_visitor::jsx_fragment_default(self, loc, expr)
    }

    fn pattern_identifier(
        &mut self,
        _kind: Option<flow_parser::ast::VariableKind>,
        ident: &flow_parser::ast::Identifier<ALoc, ALoc>,
    ) -> Result<(), !> {
        let loc = ident.loc.dupe();
        self.write_entries
            .entry(env_api::EnvKey::new(
                env_api::DefLocType::OrdinaryNameLoc,
                loc,
            ))
            .or_insert(EnvEntry::NonAssigningWrite);
        Ok(())
    }

    fn assignment(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Assignment<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_parser::ast::pattern::Pattern;

        let operator = &expr.operator;
        let (left, _) = ast_utils::unwrap_nonnull_lhs(&expr.left);
        if operator.is_some() {
            if let Pattern::Identifier { inner, .. } = &*left {
                let Ok(()) = self.identifier(&inner.name);
            }
        }
        ast_visitor::assignment_default(self, loc, expr)
    }

    fn update_expression(
        &mut self,
        _loc: &ALoc,
        expr: &flow_parser::ast::expression::Update<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_parser::ast::expression::ExpressionInner;

        let argument = &expr.argument;
        match argument.deref() {
            ExpressionInner::Identifier { inner, .. } => {
                let Ok(()) = self.identifier(inner);
                let Ok(()) = self.pattern_identifier(None, inner);
            }
            _ => {
                let Ok(()) = ast_visitor::expression_default(self, argument);
            }
        }
        Ok(())
    }

    fn variable_declarator(
        &mut self,
        kind: flow_parser::ast::VariableKind,
        decl: &flow_parser::ast::statement::variable::Declarator<ALoc, ALoc>,
    ) -> Result<(), !> {
        let init = &decl.init;
        match init {
            Some(_) => ast_visitor::variable_declarator_default(self, kind, decl),
            // When there is no init, we should avoid calls to pattern_identifier so that we won't
            // mark normal declaration without initialization as non-assigning writes.
            None => Ok(()),
        }
    }

    fn pattern(
        &mut self,
        kind: Option<flow_parser::ast::VariableKind>,
        pattern: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), !> {
        if flow_parser::ast_utils::pattern_has_binding(pattern) {
            self.mark_dead_write(env_api::EnvKey::new(
                env_api::DefLocType::PatternLoc,
                pattern.loc().dupe(),
            ));
        }
        ast_visitor::pattern_default(self, kind, pattern)
    }

    fn for_in_left_declaration(
        &mut self,
        left: &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), !> {
        self.loop_left_declaration(left)
    }

    fn for_of_left_declaration(
        &mut self,
        left: &(
            ALoc,
            flow_parser::ast::statement::VariableDeclaration<ALoc, ALoc>,
        ),
    ) -> Result<(), !> {
        self.loop_left_declaration(left)
    }

    fn yield_(
        &mut self,
        loc: &ALoc,
        yield_: &flow_parser::ast::expression::Yield<ALoc, ALoc>,
    ) -> Result<(), !> {
        if self.yields_read_generator_next {
            self.mark_unreachable_read(loc.dupe(), None);
        }
        ast_visitor::yield_default(self, loc, yield_)
    }

    fn match_<B>(
        &mut self,
        loc: &'ast ALoc,
        m: &'ast flow_parser::ast::match_::Match<ALoc, ALoc, B>,
        on_case_body: impl FnMut(&mut Self, &'ast B) -> Result<(), !>,
    ) -> Result<(), !> {
        let Ok(()) = self.identifier(&ast_utils::match_root_ident(m.match_keyword_loc.dupe()));
        ast_visitor::match_default(self, loc, m, on_case_body)
    }

    fn class_(
        &mut self,
        loc: &ALoc,
        cls: &flow_parser::ast::class::Class<ALoc, ALoc>,
    ) -> Result<(), !> {
        if cls.id.is_none() {
            self.mark_dead_write(env_api::EnvKey::new(
                env_api::DefLocType::OrdinaryNameLoc,
                loc.dupe(),
            ));
        }
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassSelfLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassInstanceThisLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassInstanceSuperLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassStaticThisLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassStaticSuperLoc,
            loc.dupe(),
        ));
        ast_visitor::class_default(self, loc, cls)
    }

    fn declare_class(
        &mut self,
        loc: &ALoc,
        decl: &flow_parser::ast::statement::DeclareClass<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassSelfLoc,
            loc.dupe(),
        ));
        ast_visitor::declare_class_default(self, loc, decl)
    }

    fn record_declaration(
        &mut self,
        loc: &ALoc,
        record: &flow_parser::ast::statement::RecordDeclaration<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassSelfLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassInstanceThisLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassInstanceSuperLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassStaticThisLoc,
            loc.dupe(),
        ));
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::ClassStaticSuperLoc,
            loc.dupe(),
        ));
        scope_builder::record_declaration(self, true, record, &|this, f| f(this))
    }

    fn function_(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), !> {
        if func.id.is_none() {
            self.mark_dead_write(env_api::EnvKey::new(
                env_api::DefLocType::OrdinaryNameLoc,
                loc.dupe(),
            ));
        }
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::FunctionThisLoc,
            loc.dupe(),
        ));
        self.function_expression_without_name(false, loc, func)
    }

    fn arrow_function(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.function_expression_without_name(true, loc, func)
    }

    fn class_method(
        &mut self,
        meth: &flow_parser::ast::class::Method<ALoc, ALoc>,
    ) -> Result<(), !> {
        let ast::class::Method {
            loc: _,
            kind,
            key,
            value: (f_loc, f),
            static_: _,
            override_: _,
            ts_accessibility: _,
            decorators,
            comments: _,
        } = meth;
        let Ok(()) = self.object_key(key);
        let has_ret = *kind == ast::class::MethodKind::Method
            && f.generator
            && self
                .jsdoc_types
                .class_member(&meth.loc)
                .is_some_and(|a| Self::jsdoc_annot_has_available_return(a, f));
        let prev = std::mem::replace(&mut self.pending_jsdoc_has_available_return, has_ret);
        let Ok(()) = self.function_(f_loc, f);
        self.pending_jsdoc_has_available_return = prev;
        for d in decorators.iter() {
            let Ok(()) = self.class_decorator(d);
        }
        Ok(())
    }

    fn object(
        &mut self,
        loc: &ALoc,
        expr: &flow_parser::ast::expression::Object<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::FunctionThisLoc,
            loc.dupe(),
        ));
        ast_visitor::object_default(self, loc, expr)
    }

    fn object_property(
        &mut self,
        prop: &flow_parser::ast::expression::object::NormalProperty<ALoc, ALoc>,
    ) -> Result<(), !> {
        match prop {
            ast::expression::object::NormalProperty::Method {
                value: (f_loc, _), ..
            }
            | ast::expression::object::NormalProperty::Get {
                value: (f_loc, _), ..
            }
            | ast::expression::object::NormalProperty::Set {
                value: (f_loc, _), ..
            } => {
                self.mark_dead_write(env_api::EnvKey::new(
                    env_api::DefLocType::FunctionThisLoc,
                    f_loc.dupe(),
                ));
            }
            ast::expression::object::NormalProperty::Init { .. } => {}
        }
        if let ast::expression::object::NormalProperty::Method {
            key,
            value: (f_loc, func),
            ..
        } = prop
        {
            let Ok(()) = self.object_key(key);
            let has_ret = func.generator
                && self
                    .jsdoc_types
                    .object_property(prop.loc())
                    .is_some_and(|a| Self::jsdoc_annot_has_available_return(a, func));
            let prev = std::mem::replace(&mut self.pending_jsdoc_has_available_return, has_ret);
            let Ok(()) = self.function_(f_loc, func);
            self.pending_jsdoc_has_available_return = prev;
            Ok(())
        } else {
            ast_visitor::object_property_default(self, prop)
        }
    }

    fn function_declaration(
        &mut self,
        loc: &ALoc,
        func: &flow_parser::ast::function::Function<ALoc, ALoc>,
    ) -> Result<(), !> {
        let has_ret = func.generator
            && self
                .jsdoc_types
                .function_decl(&func.sig_loc)
                .is_some_and(|a| Self::jsdoc_annot_has_available_return(a, func));
        let prev = std::mem::replace(&mut self.pending_jsdoc_has_available_return, has_ret);
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::FunctionThisLoc,
            loc.dupe(),
        ));
        let res = scope_builder::function_declaration(
            self,
            true,
            true,
            loc,
            func,
            &|this, f| f(this),
            |this, _fun_loc, _has_this_annot, id| {
                if let Some(id) = id {
                    let Ok(()) = AstVisitor::function_identifier(this, id);
                }
                Ok(())
            },
            |this,
             _enable_enums,
             _with_types,
             is_arrow,
             fun_loc,
             generator_return_loc,
             params,
             return_,
             predicate,
             body| {
                this.lambda(
                    is_arrow,
                    fun_loc,
                    generator_return_loc,
                    params,
                    return_,
                    predicate,
                    body,
                )
            },
        );
        self.pending_jsdoc_has_available_return = prev;
        res
    }

    fn function_param_pattern(
        &mut self,
        patt: &flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), !> {
        let loc = patt.loc();
        self.visit_function_or_component_param_pattern(loc.dupe());
        ast_visitor::function_param_pattern_default(self, patt)
    }

    fn component_declaration(
        &mut self,
        loc: &ALoc,
        component: &flow_parser::ast::statement::ComponentDeclaration<ALoc, ALoc>,
    ) -> Result<(), !> {
        self.mark_dead_write(env_api::EnvKey::new(
            env_api::DefLocType::FunctionThisLoc,
            loc.dupe(),
        ));
        scope_builder::component_declaration(
            self,
            true,
            loc,
            component,
            &|this, f| f(this),
            |this, body, params| {
                scope_builder::component_body_with_params(this, true, true, body, params)
            },
        )
    }

    fn declare_component(
        &mut self,
        _loc: &ALoc,
        component: &flow_parser::ast::statement::DeclareComponent<ALoc, ALoc>,
    ) -> Result<(), !> {
        scope_builder::declare_component(self, true, component, &|this, f| f(this))
    }

    fn declare_namespace(
        &mut self,
        loc: &ALoc,
        n: &flow_parser::ast::statement::DeclareNamespace<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_parser::ast::statement::Statement;
        use flow_parser::ast::statement::declare_namespace::Id;

        match &n.id {
            Id::Global(_) => {}
            Id::Local(id_ident) => {
                let stmt = Statement::new(StatementInner::DeclareNamespace {
                    loc: loc.dupe(),
                    inner: Arc::new(n.clone()),
                });
                if flow_parser::ast_utils::is_type_only_declaration_statement(&stmt) {
                    let Ok(()) = self.binding_type_identifier(id_ident);
                } else {
                    let Ok(()) = self
                        .pattern_identifier(Some(flow_parser::ast::VariableKind::Const), id_ident);
                }
            }
        }
        let body_loc = &n.body.0;
        let body_block = &n.body.1;
        let Ok(()) = self.block(body_loc, body_block);
        Ok(())
    }

    // Skip destructuring patterns in function type params (e.g. in
    // `declare function f({a}: T): R`), as they are not runtime bindings.
    // But still visit the type annotation so type references get registered.
    fn function_param_type_pattern(
        &mut self,
        patt: &'ast flow_parser::ast::pattern::Pattern<ALoc, ALoc>,
    ) -> Result<(), !> {
        use flow_parser::ast::pattern::Pattern;
        let annot = match patt {
            Pattern::Object { inner, .. } => &inner.annot,
            Pattern::Array { inner, .. } => &inner.annot,
            Pattern::Identifier { inner, .. } => &inner.annot,
            Pattern::Expression { .. } => return Ok(()),
        };
        let Ok(()) = self.type_annotation_hint(annot);
        Ok(())
    }
}

// =============================================================================
// Public API
// =============================================================================

use env_api::Values;

#[derive(Clone, Dupe)]
pub struct RefinementOfId {
    refinement_heap: FlowOrdMap<RefinementId, RefinementChain>,
    /// `And`/`Or` chains reference sub-chains by id, so the heap is a DAG that
    /// expanding per lookup walks as a tree. Callers also ask for the same ids
    /// repeatedly while building the def graph, and every level unions
    /// `refining_locs`.
    cache: Rc<RefCell<HashMap<usize, Refinement<ALoc>>>>,
}

impl RefinementOfId {
    pub fn new(refinement_heap: FlowOrdMap<RefinementId, RefinementChain>) -> Self {
        Self {
            refinement_heap,
            cache: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    pub fn get(&self, id: i32) -> Refinement<ALoc> {
        self.get_by_id(id as usize)
    }

    fn get_by_id(&self, id: usize) -> Refinement<ALoc> {
        if let Some(refinement) = self.cache.borrow().get(&id) {
            return refinement.dupe();
        }
        let chain = self
            .refinement_heap
            .get(&RefinementId(id))
            .expect("refinement id should be present in the refinement heap")
            .dupe();
        let refinement = self.chain_to_refinement(&chain);
        self.cache.borrow_mut().insert(id, refinement.dupe());
        refinement
    }

    fn chain_to_refinement(&self, chain: &RefinementChain) -> Refinement<ALoc> {
        match chain {
            RefinementChain::Base(refinement) => refinement.dupe(),
            RefinementChain::And(id1, id2) => {
                let Refinement {
                    refining_locs: locs1,
                    kind: ref1,
                } = self.get_by_id(*id1);
                let Refinement {
                    refining_locs: locs2,
                    kind: ref2,
                } = self.get_by_id(*id2);
                let mut refining_locs = locs1;
                refining_locs.extend(locs2);
                Refinement {
                    refining_locs,
                    kind: env_api::RefinementKind::AndR(Rc::new(ref1), Rc::new(ref2)),
                }
            }
            RefinementChain::Or(id1, id2) => {
                let Refinement {
                    refining_locs: locs1,
                    kind: ref1,
                } = self.get_by_id(*id1);
                let Refinement {
                    refining_locs: locs2,
                    kind: ref2,
                } = self.get_by_id(*id2);
                let mut refining_locs = locs1;
                refining_locs.extend(locs2);
                Refinement {
                    refining_locs,
                    kind: env_api::RefinementKind::OrR(Rc::new(ref1), Rc::new(ref2)),
                }
            }
            RefinementChain::Not(id1) => {
                let Refinement {
                    refining_locs: locs1,
                    kind: ref1,
                } = self.get_by_id(*id1);
                Refinement {
                    refining_locs: locs1,
                    kind: env_api::RefinementKind::NotR(Rc::new(ref1)),
                }
            }
        }
    }
}

pub struct NameResolverResult {
    pub scopes: flow_analysis::scope_api::ScopeInfo<ALoc>,
    pub env_values: Values<ALoc>,
    pub field_init_uses: BTreeMap<ALoc, Vec<ALoc>>,
    pub env_refinement_invalidation_info: FlowOrdMap<ALoc, RefinementInvalidation>,
    pub env_entries: EnvMap<ALoc, EnvEntry<ALoc>>,
    pub providers: Rc<provider_api::Info<ALoc>>,
    pub type_guard_consistency_maps: TypeGuardConsistencyMaps<ALoc>,
    pub assertion_consistency_maps: AssertionConsistencyMaps<ALoc>,
    pub refinement_of_id: RefinementOfId,
    pub pred_func_map: FlowRedBlackTreeMap<ALoc, env_api::PredFuncInfo<ALoc>>,
    pub interface_merge_conflicts: FlowOrdMap<ALoc, Vec<ALoc>>,
    pub declare_class_interface_merge_conflicts: FlowOrdMap<ALoc, Vec<ALoc>>,
    pub namespace_merge_conflicts: FlowOrdMap<ALoc, Vec<ALoc>>,
    pub invalid_type_param_default_locs: FlowOrdSet<ALoc>,
    pub cyclic_type_param_locs: FlowOrdSet<ALoc>,
    pub recursive_type_param_locs: FlowOrdSet<ALoc>,
    pub invalid_static_type_param_locs: FlowOrdSet<ALoc>,
    pub declare_namespace_read_paths:
        FlowOrdMap<ALoc, FlowVector<env_api::DeclareNamespaceReadPathElement<ALoc>>>,
    pub declare_module_reads: FlowOrdMap<ALoc, FlowSmolStr>,
    pub assertion_calls: BTreeMap<ALoc, AssertionInfo>,
}

impl NameResolverResult {
    pub fn to_env_info(self) -> env_api::EnvInfo<ALoc> {
        let refinement_of_id = self.refinement_of_id;
        env_api::EnvInfo {
            scopes: self.scopes,
            env_values: self.env_values,
            field_init_uses: self.field_init_uses,
            env_refinement_invalidation_info: self.env_refinement_invalidation_info,
            env_entries: self.env_entries,
            type_guard_consistency_maps: self.type_guard_consistency_maps,
            assertion_consistency_maps: self.assertion_consistency_maps,
            providers: self.providers,
            refinement_of_id: Box::new(move |id| refinement_of_id.get(id)),
            pred_func_map: self.pred_func_map,
            interface_merge_conflicts: self.interface_merge_conflicts,
            declare_class_interface_merge_conflicts: self.declare_class_interface_merge_conflicts,
            namespace_merge_conflicts: self.namespace_merge_conflicts,
            invalid_type_param_default_locs: Rc::new(self.invalid_type_param_default_locs),
            cyclic_type_param_locs: Rc::new(self.cyclic_type_param_locs),
            recursive_type_param_locs: Rc::new(self.recursive_type_param_locs),
            invalid_static_type_param_locs: Rc::new(self.invalid_static_type_param_locs),
            declare_namespace_read_paths: self.declare_namespace_read_paths,
            declare_module_reads: self.declare_module_reads,
            assertion_calls: self.assertion_calls,
        }
    }
}

/// The shared structural analyses that both the targeted callee analysis and
/// name resolution consume. Built once; the targeted analysis runs between
/// this and the resolver walk so assertion calls are known before control
/// flow is modeled.
pub fn prepass<Cx: Context>(
    cx: &Cx,
    program: &Program<ALoc, ALoc>,
) -> (
    ALoc,
    flow_analysis::scope_api::ScopeInfo<ALoc>,
    flow_analysis::ssa_api::Values<ALoc>,
    BTreeSet<FlowSmolStr>,
    Rc<provider_api::Info<ALoc>>,
) {
    use flow_analysis::scope_builder;
    use flow_analysis::ssa_builder;

    let (loc, _) = (program.loc.dupe(), &program.statements);
    let jsx_mode = cx.jsx();
    let jsx_ast = match &jsx_mode {
        JsxMode::JsxReact => None,
        JsxMode::JsxPragma(_, ast) => Some(ast),
    };
    let enable_enums = cx.enable_enums();
    let is_ts = flow_common::files::has_ts_ext(&cx.file());
    let scopes = scope_builder::program(enable_enums, true, true, is_ts, program);
    let (_ssa_completion_state, (ssa_values, mut unbound_names)) =
        ssa_builder::program_with_scope_and_jsx_pragma(enable_enums, jsx_ast, true, is_ts, program);
    let jsdoc_types = cx.jsdoc_types();
    if !jsdoc_types.is_empty() {
        struct JsdocIdentCollector<'a>(&'a mut BTreeSet<FlowSmolStr>);
        impl<'ast> AstVisitor<'ast, ALoc> for JsdocIdentCollector<'_> {
            fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
                loc
            }
            fn normalize_type(type_: &'ast ALoc) -> &'ast ALoc {
                type_
            }
            fn identifier(&mut self, id: &'ast ast::Identifier<ALoc, ALoc>) -> Result<(), !> {
                self.0.insert(id.name.dupe());
                Ok(())
            }
            fn untyped_identifier(
                &mut self,
                id: &'ast ast::Identifier<ALoc, ALoc>,
            ) -> Result<(), !> {
                self.0.insert(id.name.dupe());
                Ok(())
            }
        }
        let mut collector = JsdocIdentCollector(&mut unbound_names);
        for annot in jsdoc_types.iter() {
            let Ok(()) = collector.type_annotation(annot);
        }
    }
    let providers = Rc::new(provider_api::find_providers(program, &jsdoc_types));
    (loc, scopes, ssa_values, unbound_names, providers)
}

pub fn program_with_scope<Cx: Context, Fl: Flow<Cx = Cx>>(
    cx: &mut Cx,
    is_lib: bool,
    exclude_syms: FlowOrdSet<FlowSmolStr>,
    program: &Program<ALoc, ALoc>,
) -> (Option<AbruptCompletion>, NameResolverResult) {
    let (loc, scopes, ssa_values, unbound_names, providers) = prepass(cx, program);
    walk_with_prepass::<Cx, Fl>(
        cx,
        is_lib,
        exclude_syms,
        loc,
        scopes,
        ssa_values,
        unbound_names,
        providers,
        BTreeMap::new(),
        program,
        program,
    )
}

/// Used when the targeted callee analysis must run between the prepass and this walk.
///
/// `typed_program` is the program whose typed AST is checked. It is `program`, except in a
/// library file, where `program` lacks the statements the library validator ignores. Those
/// statements are not walked, but they stay in the typed AST, so their reads are filled in as
/// unreachable, like the reads in dead code.
#[allow(clippy::too_many_arguments)]
pub fn walk_with_prepass<Cx: Context, Fl: Flow<Cx = Cx>>(
    cx: &mut Cx,
    is_lib: bool,
    exclude_syms: FlowOrdSet<FlowSmolStr>,
    program_loc: ALoc,
    scopes: flow_analysis::scope_api::ScopeInfo<ALoc>,
    ssa_values: flow_analysis::ssa_api::Values<ALoc>,
    unbound_names: BTreeSet<FlowSmolStr>,
    providers: Rc<provider_api::Info<ALoc>>,
    assertion_calls: BTreeMap<ALoc, AssertionInfo>,
    program: &Program<ALoc, ALoc>,
    typed_program: &Program<ALoc, ALoc>,
) -> (Option<AbruptCompletion>, NameResolverResult) {
    let prepass = (&scopes, &ssa_values, &unbound_names);

    let mut env_walk = NameResolver::<Cx, Fl>::new(
        cx,
        is_lib,
        exclude_syms,
        prepass,
        providers.dupe(),
        assertion_calls,
        program_loc,
    );
    let completion_state = env_walk.visit_program(program);
    env_walk.cache.borrow_mut().clear();
    // Fill in dead code reads
    let jsdoc_types = env_walk.jsdoc_types.dupe();
    let jsx_base_name = env_walk.jsx_base_name();
    let values = env_walk.values();
    let write_entries = env_walk.take_write_entries();
    let mut dead_code_marker =
        DeadCodeMarker::new(env_walk.cx, jsx_base_name, values, write_entries);
    dead_code_marker.run(typed_program, jsdoc_types);
    let (env_values, env_entries) = dead_code_marker.into_values_and_entries();
    let mut field_init_uses: BTreeMap<ALoc, Vec<ALoc>> = BTreeMap::new();
    for (loc, read) in env_values.iter_kind(ReadKind::FieldInitUse) {
        if let Some(def_loc) = &read.def_loc {
            field_init_uses
                .entry(def_loc.dupe())
                .or_default()
                .push(loc.dupe());
        }
    }
    let env_refinement_invalidation_info = env_walk.refinement_invalidation_info();
    let type_guard_consistency_maps = env_walk.take_type_guard_consistency_maps();
    let assertion_consistency_maps = env_walk.take_assertion_consistency_maps();
    let refinement_heap = env_walk.env_state.refinement_heap.borrow().dupe();
    let refinement_of_id = RefinementOfId::new(refinement_heap);
    let pred_func_map = env_walk.pred_func_map();
    let interface_merge_conflicts = env_walk.interface_merge_conflicts();
    let declare_class_interface_merge_conflicts =
        env_walk.declare_class_interface_merge_conflicts();
    let namespace_merge_conflicts = env_walk.namespace_merge_conflicts();
    let invalid_type_param_default_locs = env_walk.env_state.invalid_type_param_default_locs.dupe();
    let cyclic_type_param_locs = env_walk.env_state.cyclic_type_param_locs.dupe();
    let recursive_type_param_locs = env_walk.env_state.recursive_type_param_locs.dupe();
    let invalid_static_type_param_locs = env_walk.env_state.invalid_static_type_param_locs.dupe();
    let declare_namespace_read_paths = env_walk
        .env_state
        .declare_namespace_read_recorder
        .paths_by_read_loc();
    let declare_module_reads = env_walk.env_state.declare_module_reads.dupe();
    let assertion_calls = env_walk.take_assertion_calls();
    (
        completion_state,
        NameResolverResult {
            scopes,
            env_values,
            field_init_uses,
            env_refinement_invalidation_info,
            env_entries,
            providers,
            type_guard_consistency_maps,
            assertion_consistency_maps,
            refinement_of_id,
            pred_func_map,
            interface_merge_conflicts,
            declare_class_interface_merge_conflicts,
            namespace_merge_conflicts,
            invalid_type_param_default_locs,
            cyclic_type_param_locs,
            recursive_type_param_locs,
            invalid_static_type_param_locs,
            declare_namespace_read_paths,
            declare_module_reads,
            assertion_calls,
        },
    )
}

pub fn program<Cx: Context, Fl: Flow<Cx = Cx>>(
    cx: &mut Cx,
    is_lib: bool,
    exclude_syms: FlowOrdSet<FlowSmolStr>,
    program: &Program<ALoc, ALoc>,
) -> NameResolverResult {
    let (_, result) = program_with_scope::<Cx, Fl>(cx, is_lib, exclude_syms, program);
    result
}
