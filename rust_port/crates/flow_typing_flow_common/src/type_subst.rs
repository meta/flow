/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::alpha_rename;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_common::subst_name::SubstName;
use flow_common::subst_name::SubstNameInner;
use flow_common_utils::list_utils;
use flow_data_structure_wrapper::int_map::FxHashMap;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_generics::GenericBound;
use flow_typing_generics::GenericId;
use flow_typing_type::source_or_generated_id::ExactIdMap;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DestructorConditionalTypeData;
use flow_typing_type::type_::DestructorMappedTypeData;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::MappedTypeHomomorphicFlag;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NamedSymbol;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::ObjType;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::Predicate;
use flow_typing_type::type_::PredicateInner;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::TypeParamInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeTKind;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::exports;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::object;
use flow_typing_type::type_::poly;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util::is_atomic_leaf_type;
use flow_typing_type::type_util::mod_reason_of_t;
use flow_typing_type::type_util::reason_of_t;
use flow_typing_type::type_util::union_of_ts;
use flow_typing_type::type_util::union_of_ts_with_branch_locs;
use flow_typing_visitors::type_mapper;
use flow_typing_visitors::type_mapper::TypeMapper;
use flow_typing_visitors::type_visitor::TypeVisitor;

use crate::flow_cache;

// substitutions

#[derive(Debug, Clone)]
pub enum Replacement {
    TypeSubst(
        Type,
        // Free vars in type (lazy for memoization). The lazy receives cx at
        // force time (no context capture needed).
        Rc<flow_lazy::Lazy<Cx, FlowOrdSet<SubstName>>>,
    ),
    AlphaRename(SubstName),
}

/// Substitution map kept as a sorted shared slice rather than a persistent B-tree: almost every
/// substitution binds only a handful of type parameters, so a flat slice avoids allocating a
/// 64-entry B-tree node per substitution.
#[derive(Debug, Clone, Dupe)]
struct ReplacementMap(Rc<[(SubstName, Replacement)]>);

impl ReplacementMap {
    fn empty() -> Self {
        Self(Rc::from([]))
    }

    fn from_ord_map(map: &FlowOrdMap<SubstName, Type>) -> Self {
        let entries: Rc<[(SubstName, Replacement)]> = map
            .iter()
            .map(|(k, v)| (k.dupe(), Self::mk_type_subst(v.dupe())))
            .collect();
        Self(entries)
    }

    fn from_entries<'a>(entries: impl IntoIterator<Item = (&'a SubstName, &'a Type)>) -> Self {
        let mut pairs: Vec<(SubstName, Replacement)> = entries
            .into_iter()
            .map(|(k, v)| (k.dupe(), Self::mk_type_subst(v.dupe())))
            .collect();
        if pairs.len() > 1 {
            pairs.sort_by(|(a, _), (b, _)| a.cmp(b));
            // Preserve last-wins semantics for duplicate keys, matching `FlowOrdMap::insert`.
            let mut write = 0;
            for read in 1..pairs.len() {
                if pairs[write].0 == pairs[read].0 {
                    pairs.swap(write, read);
                } else {
                    write += 1;
                    if write != read {
                        pairs.swap(write, read);
                    }
                }
            }
            pairs.truncate(write + 1);
        }
        Self(pairs.into())
    }

    fn single(name: SubstName, v: Type) -> Self {
        Self(Rc::from([(name, Self::mk_type_subst(v))]))
    }

    fn mk_type_subst(v: Type) -> Replacement {
        let v_c = v.dupe();
        Replacement::TypeSubst(
            v,
            Rc::new(flow_lazy::Lazy::new(move |cx: &mut Context<'_>| {
                free_var_finder(cx, None, &v_c)
            })),
        )
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    fn get(&self, name: &SubstName) -> Option<&Replacement> {
        let slice = &self.0;
        if slice.len() <= 8 {
            slice.iter().find(|(k, _)| k == name).map(|(_, v)| v)
        } else {
            slice
                .binary_search_by(|(k, _)| k.cmp(name))
                .ok()
                .map(|i| &slice[i].1)
        }
    }

    fn contains_key(&self, name: &SubstName) -> bool {
        self.get(name).is_some()
    }

    fn keys(&self) -> impl Iterator<Item = &SubstName> {
        self.0.iter().map(|(k, _)| k)
    }

    fn values(&self) -> impl Iterator<Item = &Replacement> {
        self.0.iter().map(|(_, v)| v)
    }

    fn insert(&self, name: SubstName, value: Replacement) -> Self {
        let slice = &self.0;
        let mut entries = Vec::with_capacity(slice.len() + 1);
        match slice.binary_search_by(|(k, _)| k.cmp(&name)) {
            Ok(idx) => {
                entries.extend_from_slice(&slice[..idx]);
                entries.push((name, value));
                entries.extend_from_slice(&slice[idx + 1..]);
            }
            Err(idx) => {
                entries.extend_from_slice(&slice[..idx]);
                entries.push((name, value));
                entries.extend_from_slice(&slice[idx..]);
            }
        }
        Self(entries.into())
    }

    fn remove(&self, name: &SubstName) -> Self {
        let slice = &self.0;
        match slice.binary_search_by(|(k, _)| k.cmp(name)) {
            Ok(idx) => {
                let mut entries = Vec::with_capacity(slice.len() - 1);
                entries.extend_from_slice(&slice[..idx]);
                entries.extend_from_slice(&slice[idx + 1..]);
                Self(entries.into())
            }
            Err(_) => self.dupe(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct FvAcc {
    /// The type parameters bound where the visitor is, innermost last.
    bound: Vec<SubstName>,
    free: Vec<SubstName>,
}

impl FvAcc {
    fn add_free(&mut self, name: &SubstName) {
        if !self.bound.contains(name) && !self.free.contains(name) {
            self.free.push(name.dupe());
        }
    }
}

enum MemoState {
    Active(usize),
    InCycle {
        min_dep: usize,
        max_dep: usize,
        fvs: Rc<[SubstName]>,
    },
    Finalized(Rc<[SubstName]>),
}

enum InCycleKey {
    Poly(usize),
    Stuck(usize),
    Props(properties::Id),
}

#[derive(Default)]
struct InCycleMemo {
    props: FxHashMap<properties::Id, (usize, usize, Rc<[SubstName]>)>,
    by_depth: Vec<Vec<InCycleKey>>,
}

struct FreeVarVisitor {
    /// The type parameters free in each closed property map already visited. Many properties can
    /// reach the same map, such as the source object of a mapped type, which each property's type
    /// refers to.
    seen_props: ExactIdMap<Rc<[SubstName]>>,
    /// The type parameters free in each polymorphic type already visited, by address (holding
    /// the `DefT` alive for the walk).
    seen_polys: FxHashMap<usize, (DefT, MemoState)>,
    /// Lazily allocated cache of free variables in stuck-eval `NominalT`s, allocated only when
    /// one is encountered so ordinary walks pay zero overhead.
    seen_stuck_evals: Option<Box<FxHashMap<usize, (Rc<NominalType>, MemoState)>>>,
    /// Lazily allocated cycle-scoped memo state (property maps depending on an open ancestor cycle
    /// and depth-bucketed eviction keys), allocated only when a cycle is hit.
    in_cycle: Option<Box<InCycleMemo>>,
    /// Tarjan lowlink tracking: current recursion depth of active `PolyT`/stuck-eval frames,
    /// shallowest ancestor depth (`usize::MAX` when none), and deepest ancestor depth (`0` when
    /// none) reached by a cycle.
    active_depth: usize,
    min_cycle_depth: usize,
    max_cycle_depth: usize,
    /// Whether to reuse and populate `cx.property_map_free_vars` across nested property maps.
    use_cx_cache: bool,
    /// Whether this walk encountered an in-progress `PolyT` cycle; once set, nested property maps
    /// may have incomplete free-var sets and are kept in `seen_props` rather than persisted to `cx`.
    hit_poly_cycle: bool,
}

impl Default for FreeVarVisitor {
    fn default() -> Self {
        Self {
            seen_props: ExactIdMap::default(),
            seen_polys: FxHashMap::default(),
            seen_stuck_evals: None,
            in_cycle: None,
            active_depth: 0,
            min_cycle_depth: usize::MAX,
            max_cycle_depth: 0,
            use_cx_cache: false,
            hit_poly_cycle: false,
        }
    }
}

impl FreeVarVisitor {
    #[cold]
    #[inline(never)]
    fn record_in_cycle(&mut self, max_dep: usize, key: InCycleKey) {
        let buckets = &mut self.in_cycle.get_or_insert_with(Default::default).by_depth;
        if buckets.len() <= max_dep {
            buckets.resize_with(max_dep + 1, Vec::new);
        }
        buckets[max_dep].push(key);
    }

    #[cold]
    #[inline(never)]
    fn evict_in_cycle_from(&mut self, depth: usize) {
        let Some(memo) = self.in_cycle.as_mut() else {
            return;
        };
        if memo.by_depth.len() <= depth {
            return;
        }
        for bucket in memo.by_depth.drain(depth..) {
            for key in bucket {
                match key {
                    InCycleKey::Poly(k) => {
                        if matches!(
                            self.seen_polys.get(&k),
                            Some((_, MemoState::InCycle { .. }))
                        ) {
                            self.seen_polys.remove(&k);
                        }
                    }
                    InCycleKey::Stuck(k) => {
                        if let Some(cache) = self.seen_stuck_evals.as_mut()
                            && matches!(cache.get(&k), Some((_, MemoState::InCycle { .. })))
                        {
                            cache.remove(&k);
                        }
                    }
                    InCycleKey::Props(id) => {
                        memo.props.remove(&id);
                    }
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn visit_stuck_eval_nominal<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        mut acc: FvAcc,
        t: &Type,
        nominal_type: &Rc<NominalType>,
    ) -> FvAcc {
        let key = Rc::as_ptr(nominal_type) as usize;
        let cache = self.seen_stuck_evals.get_or_insert_with(Default::default);
        match cache.get(&key).map(|(_, state)| state) {
            Some(MemoState::Finalized(free_vars)) => {
                let free_vars = free_vars.dupe();
                free_vars.iter().for_each(|name| acc.add_free(name));
                acc
            }
            Some(MemoState::InCycle {
                min_dep,
                max_dep,
                fvs,
            }) => {
                let min_dep = *min_dep;
                let max_dep = *max_dep;
                let free_vars = fvs.dupe();
                self.hit_poly_cycle = true;
                self.min_cycle_depth = self.min_cycle_depth.min(min_dep);
                self.max_cycle_depth = self.max_cycle_depth.max(max_dep);
                free_vars.iter().for_each(|name| acc.add_free(name));
                acc
            }
            Some(MemoState::Active(ancestor_depth)) => {
                let d = *ancestor_depth;
                self.hit_poly_cycle = true;
                self.min_cycle_depth = self.min_cycle_depth.min(d);
                self.max_cycle_depth = self.max_cycle_depth.max(d);
                acc
            }
            None => {
                let my_depth = self.active_depth;
                self.active_depth += 1;
                let prev_min = std::mem::replace(&mut self.min_cycle_depth, usize::MAX);
                let prev_max = std::mem::replace(&mut self.max_cycle_depth, 0);
                cache.insert(key, (nominal_type.dupe(), MemoState::Active(my_depth)));
                let sub_acc = flow_typing_visitors::type_visitor::type_default(
                    self,
                    cx,
                    pole,
                    FvAcc::default(),
                    t,
                );
                self.active_depth -= 1;
                let child_min = self.min_cycle_depth;
                let child_max = self.max_cycle_depth;
                self.evict_in_cycle_from(my_depth);
                let free_vars: Rc<[SubstName]> = sub_acc.free.into();
                if child_min < my_depth {
                    let dep_max = child_max.min(my_depth - 1);
                    if let Some(cache) = self.seen_stuck_evals.as_mut() {
                        cache.insert(
                            key,
                            (
                                nominal_type.dupe(),
                                MemoState::InCycle {
                                    min_dep: child_min,
                                    max_dep: dep_max,
                                    fvs: free_vars.dupe(),
                                },
                            ),
                        );
                    }
                    self.record_in_cycle(dep_max, InCycleKey::Stuck(key));
                    self.min_cycle_depth = prev_min.min(child_min);
                    self.max_cycle_depth = prev_max.max(dep_max);
                } else {
                    if let Some(cache) = self.seen_stuck_evals.as_mut() {
                        cache.insert(
                            key,
                            (nominal_type.dupe(), MemoState::Finalized(free_vars.dupe())),
                        );
                    }
                    self.min_cycle_depth = prev_min;
                    self.max_cycle_depth = prev_max;
                }
                free_vars.iter().for_each(|name| acc.add_free(name));
                acc
            }
        }
    }
}

impl TypeVisitor<FvAcc> for FreeVarVisitor {
    fn type_<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        mut acc: FvAcc,
        t: &Type,
    ) -> FvAcc {
        if is_atomic_leaf_type(t) {
            return acc;
        }
        match t.deref() {
            TypeInner::PlaceholderT(_) => acc,
            // Only an intersection without free type params is normalized.
            TypeInner::EvalT { defer_use_t, .. }
                if matches!(
                    defer_use_t.2.deref(),
                    Destructor::NormalizeIntersection { .. }
                ) =>
            {
                acc
            }
            TypeInner::GenericT(deref!(GenericTData { name, .. })) if !acc.bound.contains(name) => {
                acc.add_free(name);
                // A synthetic generic also refers to the generics it was built from.
                if let SubstNameInner::Synthetic { ts, .. } = name.deref() {
                    ts.iter().for_each(|n| acc.add_free(n));
                }
                flow_typing_visitors::type_visitor::type_default(self, cx, pole, acc, t)
            }
            TypeInner::NominalT { nominal_type, .. }
                if matches!(nominal_type.nominal_id, nominal::Id::StuckEval(_)) =>
            {
                self.visit_stuck_eval_nominal(cx, pole, acc, t, nominal_type)
            }
            TypeInner::DefT(_, def_t) => {
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams: xs,
                        t_out: inner,
                        ..
                    }),
                ) = def_t.deref()
                {
                    let key = def_t.as_ptr() as usize;
                    match self.seen_polys.get(&key).map(|(_, state)| state) {
                        Some(MemoState::Finalized(free_vars)) => {
                            let free_vars = free_vars.dupe();
                            free_vars.iter().for_each(|name| acc.add_free(name));
                            acc
                        }
                        Some(MemoState::InCycle {
                            min_dep,
                            max_dep,
                            fvs,
                        }) => {
                            let min_dep = *min_dep;
                            let max_dep = *max_dep;
                            let free_vars = fvs.dupe();
                            self.hit_poly_cycle = true;
                            self.min_cycle_depth = self.min_cycle_depth.min(min_dep);
                            self.max_cycle_depth = self.max_cycle_depth.max(max_dep);
                            free_vars.iter().for_each(|name| acc.add_free(name));
                            acc
                        }
                        Some(MemoState::Active(ancestor_depth)) => {
                            let d = *ancestor_depth;
                            self.hit_poly_cycle = true;
                            self.min_cycle_depth = self.min_cycle_depth.min(d);
                            self.max_cycle_depth = self.max_cycle_depth.max(d);
                            acc
                        }
                        None => {
                            let my_depth = self.active_depth;
                            self.active_depth += 1;
                            let prev_min = std::mem::replace(&mut self.min_cycle_depth, usize::MAX);
                            let prev_max = std::mem::replace(&mut self.max_cycle_depth, 0);
                            self.seen_polys
                                .insert(key, (def_t.dupe(), MemoState::Active(my_depth)));
                            let mut poly_acc = FvAcc::default();
                            for tp in xs.iter() {
                                poly_acc.bound.push(tp.name.dupe());
                                poly_acc = self.type_param(cx, pole, poly_acc, tp);
                            }
                            poly_acc = self.type_(cx, pole, poly_acc, inner);
                            self.active_depth -= 1;
                            let child_min = self.min_cycle_depth;
                            let child_max = self.max_cycle_depth;
                            self.evict_in_cycle_from(my_depth);
                            let free_vars: Rc<[SubstName]> = poly_acc.free.into();
                            if child_min < my_depth {
                                let dep_max = child_max.min(my_depth - 1);
                                self.seen_polys.insert(
                                    key,
                                    (
                                        def_t.dupe(),
                                        MemoState::InCycle {
                                            min_dep: child_min,
                                            max_dep: dep_max,
                                            fvs: free_vars.dupe(),
                                        },
                                    ),
                                );
                                self.record_in_cycle(dep_max, InCycleKey::Poly(key));
                                self.min_cycle_depth = prev_min.min(child_min);
                                self.max_cycle_depth = prev_max.max(dep_max);
                            } else {
                                self.seen_polys.insert(
                                    key,
                                    (def_t.dupe(), MemoState::Finalized(free_vars.dupe())),
                                );
                                self.min_cycle_depth = prev_min;
                                self.max_cycle_depth = prev_max;
                            }
                            free_vars.iter().for_each(|name| acc.add_free(name));
                            acc
                        }
                    }
                } else {
                    flow_typing_visitors::type_visitor::type_default(self, cx, pole, acc, t)
                }
            }
            TypeInner::ThisInstanceT(
                deref!(ThisInstanceTData {
                    instance,
                    subst_name: this_name,
                    ..
                }),
            ) => {
                let depth = acc.bound.len();
                acc.bound.push(this_name.dupe());
                acc = self.instance_type(cx, pole, acc, instance);
                acc.bound.truncate(depth);
                acc
            }
            _ => flow_typing_visitors::type_visitor::type_default(self, cx, pole, acc, t),
        }
    }

    fn props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        mut acc: FvAcc,
        props_id: properties::Id,
    ) -> FvAcc {
        let free_vars = self.props_fvs(cx, pole, props_id);
        free_vars.iter().for_each(|name| acc.add_free(name));
        acc
    }

    fn destructor<'cx>(&mut self, cx: &mut Context<'cx>, acc: FvAcc, t: &Destructor) -> FvAcc {
        match t {
            Destructor::ConditionalType(
                deref!(DestructorConditionalTypeData {
                    distributive_tparam_name,
                    infer_tparams,
                    extends_t,
                    true_t,
                    false_t,
                }),
            ) => self.with_distributive_tparam_name(
                acc,
                distributive_tparam_name,
                |this, mut acc| {
                    let pole = Polarity::Neutral;
                    acc = this.type_(cx, pole, acc, false_t);
                    for tp in infer_tparams.iter() {
                        acc.bound.push(tp.name.dupe());
                        acc = this.type_param(cx, pole, acc, tp);
                    }
                    acc = this.type_(cx, pole, acc, extends_t);
                    this.type_(cx, pole, acc, true_t)
                },
            ),
            Destructor::MappedType(
                deref!(DestructorMappedTypeData {
                    distributive_tparam_name,
                    property_type,
                    name_type,
                    homomorphic,
                    ..
                }),
            ) => self.with_distributive_tparam_name(
                acc,
                distributive_tparam_name,
                |this, mut acc| {
                    let pole_todo = Polarity::Neutral;
                    acc = this.type_(cx, pole_todo, acc, property_type);
                    acc = match name_type {
                        Some(t) => this.type_(cx, pole_todo, acc, t),
                        None => acc,
                    };
                    match homomorphic {
                        MappedTypeHomomorphicFlag::SemiHomomorphic(t) => {
                            this.type_(cx, pole_todo, acc, t)
                        }
                        MappedTypeHomomorphicFlag::Homomorphic
                        | MappedTypeHomomorphicFlag::Unspecialized => acc,
                    }
                },
            ),
            _ => flow_typing_visitors::type_visitor::destructor_default(self, cx, acc, t),
        }
    }
}

impl FreeVarVisitor {
    fn props_fvs(
        &mut self,
        cx: &mut Context<'_>,
        pole: Polarity,
        props_id: properties::Id,
    ) -> Rc<[SubstName]> {
        if self.use_cx_cache
            && let Some(free_vars) = cx.property_map_free_vars(&props_id)
        {
            return free_vars;
        }
        if let Some(free_vars) = self.seen_props.get(&props_id) {
            return free_vars.dupe();
        }
        if let Some((min_dep, max_dep, free_vars)) = self
            .in_cycle
            .as_ref()
            .and_then(|memo| memo.props.get(&props_id))
        {
            self.hit_poly_cycle = true;
            self.min_cycle_depth = self.min_cycle_depth.min(*min_dep);
            self.max_cycle_depth = self.max_cycle_depth.max(*max_dep);
            return free_vars.dupe();
        }
        let prev_min = std::mem::replace(&mut self.min_cycle_depth, usize::MAX);
        let prev_max = std::mem::replace(&mut self.max_cycle_depth, 0);
        let free_vars: Rc<[SubstName]> = flow_typing_visitors::type_visitor::props_default(
            self,
            cx,
            pole,
            FvAcc::default(),
            props_id.dupe(),
        )
        .free
        .into();
        let child_min = self.min_cycle_depth;
        let child_max = self.max_cycle_depth;
        if child_min == usize::MAX {
            self.min_cycle_depth = prev_min;
            self.max_cycle_depth = prev_max;
            if self.use_cx_cache && !self.hit_poly_cycle {
                cx.set_property_map_free_vars(props_id, free_vars.dupe());
            } else {
                self.seen_props.insert(&props_id, free_vars.dupe());
            }
        } else {
            self.in_cycle
                .get_or_insert_with(Default::default)
                .props
                .insert(props_id.dupe(), (child_min, child_max, free_vars.dupe()));
            self.record_in_cycle(child_max, InCycleKey::Props(props_id));
            self.min_cycle_depth = prev_min.min(child_min);
            self.max_cycle_depth = prev_max.max(child_max);
        }
        free_vars
    }

    fn with_distributive_tparam_name<F>(
        &mut self,
        mut acc: FvAcc,
        name: &Option<SubstName>,
        f: F,
    ) -> FvAcc
    where
        F: FnOnce(&mut Self, FvAcc) -> FvAcc,
    {
        let depth = acc.bound.len();
        if let Some(n) = name {
            acc.bound.push(n.dupe());
        }
        acc = f(self, acc);
        acc.bound.truncate(depth);
        acc
    }
}

pub fn free_var_finder<'cx>(
    cx: &mut Context<'cx>,
    bound: Option<FlowOrdSet<SubstName>>,
    t: &Type,
) -> FlowOrdSet<SubstName> {
    if is_atomic_leaf_type(t) {
        return FlowOrdSet::new();
    }
    let bound = bound
        .map(|bound| bound.iter().map(Dupe::dupe).collect())
        .unwrap_or_default();
    let mut visitor = FreeVarVisitor::default();
    let result = visitor.type_(
        cx,
        Polarity::Positive,
        FvAcc {
            free: Vec::new(),
            bound,
        },
        t,
    );
    result.free.into_iter().collect()
}

/// The type parameters free in the property map `id`.
fn props_free_vars(cx: &mut Context<'_>, id: &properties::Id) -> Rc<[SubstName]> {
    if let Some(free_vars) = cx.property_map_free_vars(id) {
        return free_vars;
    }
    let mut visitor = FreeVarVisitor {
        use_cx_cache: true,
        ..Default::default()
    };
    let free_vars = visitor.props_fvs(cx, Polarity::Positive, id.dupe());
    if visitor.hit_poly_cycle {
        cx.set_property_map_free_vars(id.dupe(), free_vars.dupe());
    }
    free_vars
}

pub fn free_var_finder_in_destructor<'cx>(
    cx: &mut Context<'cx>,
    bound: Option<FlowOrdSet<SubstName>>,
    d: &Destructor,
) -> FlowOrdSet<SubstName> {
    let bound = bound
        .map(|bound| bound.iter().map(Dupe::dupe).collect())
        .unwrap_or_default();
    let mut visitor = FreeVarVisitor::default();
    let result = visitor.destructor(
        cx,
        FvAcc {
            free: Vec::new(),
            bound,
        },
        d,
    );
    result.free.into_iter().collect()
}

// Substitute bound type variables with associated types in a type.

fn fvs_of_map<'cx>(cx: &mut Context<'cx>, map: &ReplacementMap) -> FlowOrdSet<SubstName> {
    let mut acc = FlowOrdSet::new();
    for replacement in map.values() {
        match replacement {
            Replacement::TypeSubst(_, fvs) => {
                acc = acc.union(fvs.get_forced(cx).dupe());
            }
            Replacement::AlphaRename(_) => {}
        }
    }
    acc
}

fn union_ident_map_and_dedup<F>(
    mut f: F,
    t: Type,
    r: &Reason,
    rep: &flow_typing_type::type_::union_rep::UnionRep,
) -> Type
where
    F: FnMut(Type) -> Type,
{
    fn flatten_into(t: Type, seen: &mut BTreeSet<Type>, out: &mut Vec<Type>) {
        match t.deref() {
            TypeInner::UnionT(_, rep) => {
                for t in rep.members_iter() {
                    flatten_into(t.dupe(), seen, out);
                }
            }
            _ => {
                if seen.insert(t.dupe()) {
                    out.push(t);
                }
            }
        }
    }

    let mut mapped_members: Option<Vec<Type>> = None;
    for (i, member) in rep.members_iter().enumerate() {
        let mapped = f(member.dupe());
        if let Some(mapped_members) = mapped_members.as_mut() {
            mapped_members.push(mapped);
        } else if !member.ptr_eq(&mapped) {
            let mut members = Vec::with_capacity(rep.members_iter().size_hint().0);
            members.extend(rep.members_iter().take(i).map(Dupe::dupe));
            members.push(mapped);
            mapped_members = Some(members);
        }
    }

    let Some(mapped_members) = mapped_members else {
        return t;
    };

    if let Some(locs) = rep.branch_locs() {
        fn flatten_into_with_loc(
            t: Type,
            loc: &ALoc,
            seen: &mut BTreeSet<Type>,
            out: &mut Vec<(Type, ALoc)>,
        ) {
            match t.deref() {
                TypeInner::UnionT(r_inner, rep_inner) => {
                    let use_inner = rep_inner.branch_locs().is_some() && r_inner.loc() == loc;
                    for (m, mloc) in rep_inner.members_with_branch_locs() {
                        let next_loc = if use_inner { mloc.unwrap_or(loc) } else { loc };
                        flatten_into_with_loc(m.dupe(), next_loc, seen, out);
                    }
                }
                _ => {
                    if seen.insert(t.dupe()) {
                        out.push((t, loc.dupe()));
                    }
                }
            }
        }

        let mut acc: Vec<(Type, ALoc)> = Vec::new();
        let mut seen = BTreeSet::new();
        for (t_item, loc) in mapped_members.into_iter().zip(locs.iter()) {
            flatten_into_with_loc(t_item, loc, &mut seen, &mut acc);
        }
        return match union_of_ts_with_branch_locs(r.dupe(), acc, union_rep::UnionKind::UnknownKind)
        {
            Some((t, _)) => t,
            None => union_of_ts(r.dupe(), Vec::new(), None),
        };
    }

    let mut acc: Vec<Type> = Vec::new();
    let mut seen = BTreeSet::new();
    for t_item in mapped_members {
        flatten_into(t_item, &mut seen, &mut acc);
    }
    union_of_ts(r.dupe(), acc, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    #[default]
    Normal,
    // In generic conditional type, we have a step to replace all GenericT with any, to see whether
    // the check will still fail (so that we can always take the false branch).
    // During the substitution, we might encounter `Subst_name.Synthetic`. We shouldn't crash
    // over there. Instead, we should keep them as is.
    ConditionalTypeAnySubst,
}

fn strip_generic_id_super(id: &GenericId) -> GenericId {
    match id {
        GenericId::Bound(b) => GenericId::Bound(GenericBound {
            generic: b.generic.clone(),
            super_: None,
        }),
        GenericId::Op(op, spread) => GenericId::Op(
            *op,
            spread.mapped_ref(|b| GenericBound {
                generic: b.generic.clone(),
                super_: None,
            }),
        ),
    }
}

fn restrictive_generic(
    t: &Type,
    reason: &Reason,
    name: &SubstName,
    bound: &Type,
    id: &GenericId,
    no_infer: bool,
) -> Option<Type> {
    let stripped_id = strip_generic_id_super(id);
    if stripped_id == *id
        && matches!(
            bound.deref(),
            TypeInner::DefT(
                _,
                deref!(DefTInner::MixedT(MixedFlavor::MixedEverything, _))
            )
        )
    {
        let _ = t;
        return None;
    }
    Some(Type::new(TypeInner::GenericT(Box::new(GenericTData {
        reason: reason.dupe(),
        name: name.dupe(),
        bound: mixed_t::why(reason.dupe()),
        id: stripped_id,
        no_infer,
    }))))
}

type MapCx = (ReplacementMap, bool, bool, Purpose, Option<UseOp>);

pub fn call_prop<'cx, MapCx, M: TypeMapper<'cx, MapCx>>(
    mapper: &mut M,
    cx: &mut Context<'cx>,
    map_cx: &MapCx,
    id: i32,
) -> i32 {
    let t = cx.find_call(id);
    let t_prime = mapper.type_(cx, map_cx, t.dupe());
    if t.ptr_eq(&t_prime) {
        id
    } else {
        cx.make_call_prop(t_prime)
    }
}

pub fn props<'cx, MapCx, M: TypeMapper<'cx, MapCx>>(
    mapper: &mut M,
    cx: &mut Context<'cx>,
    map_cx: &MapCx,
    id: properties::Id,
) -> properties::Id {
    let props_map = cx.find_props(id.dupe());
    let props_map_prime = props_map.ident_map(|prop| {
        property::ident_map_t(|t| mapper.type_(cx, map_cx, t.dupe()), prop).into_owned()
    });
    if props_map.ptr_eq(&props_map_prime) {
        id
    } else {
        // When substitution results in a new property map, we have to use a
        // generated id, rather than a location from source. The substituted
        // object will have the same location as the generic version, meaning
        // that this location will not serve as a unique identifier.
        cx.generate_property_map(props_map_prime)
    }
}

pub fn exports<'cx, MapCx, M: TypeMapper<'cx, MapCx>>(
    mapper: &mut M,
    cx: &mut Context<'cx>,
    map_cx: &MapCx,
    id: exports::Id,
) -> exports::Id {
    let exps = cx.find_exports(id);
    let exps_prime = exps.ident_map(|ns| {
        let type_prime = mapper.type_(cx, map_cx, ns.type_.dupe());
        let type_for_extends_prime = ns
            .type_for_extends
            .as_ref()
            .map(|t| mapper.type_(cx, map_cx, t.dupe()));
        let type_for_extends_unchanged = match (&ns.type_for_extends, &type_for_extends_prime) {
            (None, None) => true,
            (Some(a), Some(b)) => a.ptr_eq(b),
            _ => false,
        };
        if ns.type_.ptr_eq(&type_prime) && type_for_extends_unchanged {
            ns.dupe()
        } else {
            NamedSymbol::new(
                ns.name_loc.dupe(),
                ns.preferred_def_locs.clone(),
                type_prime,
                type_for_extends_prime,
            )
            .with_optional(ns.optional)
        }
    });
    if exps.ptr_eq(&exps_prime) {
        id
    } else {
        cx.make_export_map(exps_prime)
    }
}

fn opt_use_op_ptr_eq(a: &Option<UseOp>, b: &Option<UseOp>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(u1), Some(u2)) => u1.ptr_eq(u2),
        _ => false,
    }
}

struct PolyMemoEntry {
    _orig: DefT,
    map: ReplacementMap,
    force: bool,
    purpose: Purpose,
    use_op: Option<UseOp>,
    result: DefT,
    change_id: bool,
}

struct Substituter {
    change_id: bool,
    in_obj_type: bool,
    restrictive: bool,
    cached_fvs: Option<(ReplacementMap, FlowOrdSet<SubstName>)>,
    /// How many polymorphic types the substitution is inside of.
    poly_depth: usize,
    /// The objects substituted without a `use_op`, as under a polymorphic type, by address, with
    /// the map, the result, and whether it changes the id of an enclosing polymorphic type. The
    /// polymorphic type of each property of a mapped type refers to the whole source object, which
    /// is then substituted once instead of once per property.
    obj_memo: BTreeMap<usize, (Rc<ObjType>, ReplacementMap, Rc<ObjType>, bool)>,
    /// The polymorphic types substituted with `cached_fvs = None`, by address, so every property
    /// of a mapped type reuses the same substituted polymorphic type and its single `poly::Id`.
    poly_memo: BTreeMap<usize, PolyMemoEntry>,
}

impl Substituter {
    fn new() -> Self {
        Self {
            change_id: false,
            in_obj_type: false,
            restrictive: false,
            cached_fvs: None,
            poly_depth: 0,
            obj_memo: BTreeMap::new(),
            poly_memo: BTreeMap::new(),
        }
    }

    /// The property map `id` with the substitution applied to each property when it is read.
    ///
    /// Only maps in which a substituted type parameter occurs free are substituted this way, so
    /// that, as when substituting them right away, the result is a new map exactly when a property
    /// changes. Under a polymorphic type, whether something was substituted decides the id of that
    /// type, so it is substituted right away; object property maps are kept eager as well.
    fn lazy_props(
        &mut self,
        cx: &mut Context<'_>,
        map_cx: &MapCx,
        id: &properties::Id,
        free_vars: &[SubstName],
    ) -> Option<properties::Id> {
        let (map, _, placeholder_no_infer, _, _) = map_cx;
        if self.poly_depth > 0 || self.in_obj_type || *placeholder_no_infer {
            return None;
        }
        if free_vars
            .iter()
            .any(|name| matches!(map.get(name), Some(Replacement::TypeSubst(..))))
        {
            self.change_id = true;
        }
        let substituted_free_vars: BTreeSet<SubstName> = free_vars
            .iter()
            .flat_map(|name| match map.get(name) {
                None => vec![name.dupe()],
                Some(Replacement::TypeSubst(..)) if self.restrictive => vec![name.dupe()],
                Some(Replacement::TypeSubst(_, fvs)) => {
                    fvs.get_forced(cx).iter().map(Dupe::dupe).collect()
                }
                Some(Replacement::AlphaRename(name_prime)) => vec![name_prime.dupe()],
            })
            .collect();
        let targs = if self.restrictive {
            Rc::from([])
        } else {
            free_vars
                .iter()
                .filter_map(|name| match map.get(name) {
                    Some(Replacement::TypeSubst(t, _)) => Some(t.dupe()),
                    _ => None,
                })
                .collect()
        };
        let new_id = properties::Id::generate_id();
        let map_cx = map_cx.clone();
        let restrictive = self.restrictive;
        cx.add_lazy_property_map(
            new_id.dupe(),
            id.dupe(),
            Rc::new(move |cx: &mut Context<'_>, prop| {
                let mut substituter = Substituter {
                    restrictive,
                    ..Substituter::new()
                };
                property::ident_map_t(|t| substituter.type_(cx, &map_cx, t.dupe()), prop)
                    .into_owned()
            }),
            targs,
            substituted_free_vars.into_iter().collect(),
        );
        Some(new_id)
    }

    fn get_fvs_of_map(
        &mut self,
        cx: &mut Context<'_>,
        map: &ReplacementMap,
    ) -> FlowOrdSet<SubstName> {
        match &self.cached_fvs {
            Some((cached_map, fvs)) if cached_map.ptr_eq(map) => fvs.dupe(),
            _ => {
                let fvs = fvs_of_map(cx, map);
                self.cached_fvs = Some((map.dupe(), fvs.dupe()));
                fvs
            }
        }
    }

    fn name_in_fvs_of_map(
        &self,
        cx: &mut Context<'_>,
        map: &ReplacementMap,
        name: &SubstName,
    ) -> bool {
        match &self.cached_fvs {
            Some((cached_map, fvs)) if cached_map.ptr_eq(map) => fvs.contains(name),
            _ => map.values().any(|replacement| match replacement {
                Replacement::TypeSubst(_, fvs) => fvs.get_forced(cx).contains(name),
                Replacement::AlphaRename(_) => false,
            }),
        }
    }

    fn avoid_capture(
        &mut self,
        cx: &mut Context<'_>,
        map: ReplacementMap,
        name: SubstName,
    ) -> (SubstName, ReplacementMap) {
        if self.name_in_fvs_of_map(cx, &map, &name) {
            let fvs = self.get_fvs_of_map(cx, &map);
            let mut used_names = fvs.dupe();
            used_names.extend(map.keys().map(Dupe::dupe));
            let new_name_val = alpha_rename::subst_name(&name, &used_names);
            let new_map = map.insert(name, Replacement::AlphaRename(new_name_val.dupe()));
            self.cached_fvs = Some((new_map.dupe(), fvs));
            (new_name_val, new_map)
        } else if map.contains_key(&name) {
            let cached_fvs = match &self.cached_fvs {
                Some((cached_map, fvs)) if cached_map.ptr_eq(&map) => Some(fvs.dupe()),
                _ => None,
            };
            let new_map = map.remove(&name);
            if let Some(fvs) = cached_fvs {
                self.cached_fvs = Some((new_map.dupe(), fvs));
            }
            (name, new_map)
        } else {
            (name, map)
        }
    }

    fn subst_distributive_tparam_name(
        &mut self,
        cx: &mut Context<'_>,
        name: &Option<SubstName>,
        map: ReplacementMap,
    ) -> (Option<SubstName>, ReplacementMap) {
        match name {
            None => (None, map),
            Some(name) => {
                let (new_name, new_map) = self.avoid_capture(cx, map, name.dupe());
                (Some(new_name), new_map)
            }
        }
    }
}

impl<'cx> TypeMapper<'cx, MapCx> for Substituter {
    fn tvar(&mut self, _cx: &mut Context<'cx>, _map_cx: &MapCx, _r: &Reason, id: u32) -> u32 {
        id
    }

    fn call_prop(&mut self, cx: &mut Context<'cx>, map_cx: &MapCx, id: i32) -> i32 {
        let (map, _, _, _, _) = map_cx;
        if map.is_empty() {
            id
        } else {
            call_prop(self, cx, map_cx, id)
        }
    }

    fn props(
        &mut self,
        cx: &mut Context<'cx>,
        map_cx: &MapCx,
        id: properties::Id,
    ) -> properties::Id {
        let (map, _, _, _, _) = map_cx;
        if map.is_empty() {
            return id;
        }
        let free_vars = props_free_vars(cx, &id);
        if !free_vars.iter().any(|name| map.contains_key(name)) {
            return id;
        }
        if let Some(new_id) = self.lazy_props(cx, map_cx, &id, &free_vars) {
            new_id
        } else {
            props(self, cx, map_cx, id)
        }
    }

    fn exports(&mut self, cx: &mut Context<'cx>, map_cx: &MapCx, id: exports::Id) -> exports::Id {
        let (map, _, _, _, _) = map_cx;
        if map.is_empty() {
            id
        } else {
            exports(self, cx, map_cx, id)
        }
    }

    fn type_(&mut self, cx: &mut Context<'cx>, map_cx: &MapCx, t: Type) -> Type {
        let (map, force, placeholder_no_infer, purpose, use_op) = map_cx;
        if map.is_empty() {
            return t;
        }
        let t_out = match t.deref() {
            TypeInner::GenericT(
                deref!(GenericTData {
                    name: subst_name,
                    reason,
                    bound,
                    id,
                    no_infer,
                }),
            ) if matches!(subst_name.deref(), SubstNameInner::Synthetic { .. }) => {
                let (name, op_kind, ids) = match &**subst_name {
                    SubstNameInner::Synthetic { name, op_kind, ts } => (name, op_kind, ts),
                    _ => unreachable!(),
                };
                if self.restrictive
                    && (map.contains_key(subst_name) || ids.iter().any(|n| map.contains_key(n)))
                {
                    match restrictive_generic(&t, reason, subst_name, bound, id, *no_infer) {
                        Some(stripped) => {
                            self.change_id = true;
                            stripped
                        }
                        None => t.dupe(),
                    }
                } else if *purpose == Purpose::Normal
                    && ids.iter().any(|name| map.contains_key(name))
                {
                    let op_kind_str = match op_kind {
                        None => "None".to_string(),
                        Some(kind) => format!("{:?}", kind),
                    };
                    panic!(
                        "Cannot substitute through synthetic name {}(kind={}) at {:?}.",
                        name, op_kind_str, reason
                    );
                } else {
                    type_mapper::type_default(self, cx, map_cx, t.dupe())
                }
            }
            TypeInner::GenericT(
                deref!(GenericTData {
                    reason: tp_reason,
                    name,
                    no_infer,
                    bound,
                    id: gen_id,
                }),
            ) => {
                let annot_loc = tp_reason.loc();
                match map.get(name) {
                    None => type_mapper::type_default(self, cx, map_cx, t.dupe()),
                    Some(Replacement::TypeSubst(..)) if self.restrictive => {
                        match restrictive_generic(&t, tp_reason, name, bound, gen_id, *no_infer) {
                            Some(stripped) => {
                                self.change_id = true;
                                stripped
                            }
                            None => t.dupe(),
                        }
                    }
                    Some(Replacement::TypeSubst(param_t, _)) => {
                        self.change_id = true;
                        match (*placeholder_no_infer, *no_infer, &**param_t) {
                            (true, true, TypeInner::PlaceholderT(data)) => cx.mk_placeholder(
                                reason_of_t(param_t).dupe(),
                                data.bound.dupe(),
                                false,
                            ),
                            (true, true, _) => {
                                let reason = reason_of_t(param_t);
                                cx.mk_placeholder(reason.dupe(), mixed_t::why(reason.dupe()), false)
                            }
                            _ => match &**param_t {
                                TypeInner::GenericT(..) => mod_reason_of_t(
                                    &|param_reason| {
                                        param_reason
                                            .reposition(annot_loc.dupe())
                                            .annotate(annot_loc.dupe())
                                    },
                                    param_t,
                                ),
                                _ => param_t.dupe(),
                            },
                        }
                    }
                    Some(Replacement::AlphaRename(name_prime)) => {
                        let t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                            reason: tp_reason.dupe(),
                            name: name_prime.dupe(),
                            bound: bound.dupe(),
                            no_infer: *no_infer,
                            id: gen_id.clone(),
                        })));
                        type_mapper::type_default(self, cx, map_cx, t)
                    }
                }
            }
            TypeInner::DefT(reason, def_t) => {
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams: xs,
                        t_out: inner,
                        id: poly_id,
                        strictness_kind,
                    }),
                ) = def_t.deref()
                {
                    let memoize = !placeholder_no_infer && self.cached_fvs.is_none();
                    let key = def_t.as_ptr() as usize;
                    if memoize
                        && let Some(entry) = self.poly_memo.get(&key)
                        && entry.map.ptr_eq(map)
                        && entry.force == *force
                        && entry.purpose == *purpose
                        && opt_use_op_ptr_eq(&entry.use_op, use_op)
                    {
                        self.change_id |= entry.change_id;
                        if entry.result.ptr_eq(def_t) {
                            t.dupe()
                        } else {
                            Type::new(TypeInner::DefT(reason.dupe(), entry.result.dupe()))
                        }
                    } else {
                        let prev_change_id = self.change_id;
                        self.change_id = false;
                        self.poly_depth += 1;
                        let mut xs_new: Option<Vec<TypeParam>> = None;
                        let mut current_map = map.dupe();
                        let mut changed = false;

                        for (i, typeparam) in xs.iter().enumerate() {
                            let bound = self.type_(
                                cx,
                                &(
                                    current_map.dupe(),
                                    *force,
                                    *placeholder_no_infer,
                                    *purpose,
                                    use_op.dupe(),
                                ),
                                typeparam.bound.dupe(),
                            );
                            let default = match &typeparam.default {
                                None => None,
                                Some(default) => {
                                    let default_prime = self.type_(
                                        cx,
                                        &(
                                            current_map.dupe(),
                                            *force,
                                            *placeholder_no_infer,
                                            *purpose,
                                            use_op.dupe(),
                                        ),
                                        default.dupe(),
                                    );
                                    if default.ptr_eq(&default_prime) {
                                        typeparam.default.dupe()
                                    } else {
                                        Some(default_prime)
                                    }
                                }
                            };
                            let (name, new_map) =
                                self.avoid_capture(cx, current_map, typeparam.name.dupe());
                            current_map = new_map;
                            let bound_changed = !typeparam.bound.ptr_eq(&bound);
                            let name_changed = name != typeparam.name;
                            let default_changed = match (&typeparam.default, &default) {
                                (None, None) => false,
                                (Some(a), Some(b)) => !a.ptr_eq(b),
                                _ => true,
                            };
                            changed = changed || bound_changed || default_changed;
                            let tparam_changed = name_changed || bound_changed || default_changed;
                            if let Some(xs_new) = xs_new.as_mut() {
                                if tparam_changed {
                                    xs_new.push(TypeParam::new(TypeParamInner {
                                        reason: typeparam.reason.dupe(),
                                        name,
                                        bound,
                                        polarity: typeparam.polarity,
                                        default,
                                        is_this: typeparam.is_this,
                                        is_const: typeparam.is_const,
                                        recursive: typeparam.recursive,
                                    }));
                                } else {
                                    xs_new.push(typeparam.dupe());
                                }
                            } else if tparam_changed {
                                let mut new_xs = Vec::with_capacity(xs.len());
                                new_xs.extend(xs[..i].iter().map(Dupe::dupe));
                                new_xs.push(TypeParam::new(TypeParamInner {
                                    reason: typeparam.reason.dupe(),
                                    name,
                                    bound,
                                    polarity: typeparam.polarity,
                                    default,
                                    is_this: typeparam.is_this,
                                    is_const: typeparam.is_const,
                                    recursive: typeparam.recursive,
                                }));
                                xs_new = Some(new_xs);
                            }
                        }

                        let inner_prime = self.type_(
                            cx,
                            &(current_map, false, *placeholder_no_infer, *purpose, None),
                            inner.dupe(),
                        );
                        self.poly_depth -= 1;
                        let changed = changed || !inner.ptr_eq(&inner_prime);
                        let poly_change_id = self.change_id;
                        let new_id = if poly_change_id {
                            poly::Id::generate_id()
                        } else {
                            poly_id.dupe()
                        };
                        self.change_id = prev_change_id || poly_change_id;
                        let new_def_t = if changed {
                            DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                kind: *poly_kind,
                                tparams_loc: tparams_loc.dupe(),
                                tparams: xs_new.map_or_else(|| xs.dupe(), Into::into),
                                t_out: inner_prime,
                                id: new_id,
                                strictness_kind: *strictness_kind,
                            })))
                        } else {
                            def_t.dupe()
                        };
                        if memoize && self.cached_fvs.is_none() {
                            self.poly_memo.insert(
                                key,
                                PolyMemoEntry {
                                    _orig: def_t.dupe(),
                                    map: map.dupe(),
                                    force: *force,
                                    purpose: *purpose,
                                    use_op: use_op.dupe(),
                                    result: new_def_t.dupe(),
                                    change_id: poly_change_id,
                                },
                            );
                        }
                        if changed {
                            Type::new(TypeInner::DefT(reason.dupe(), new_def_t))
                        } else {
                            t.dupe()
                        }
                    }
                } else {
                    type_mapper::type_default(self, cx, map_cx, t.dupe())
                }
            }
            TypeInner::ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: r,
                    instance: this,
                    is_this: i,
                    subst_name: this_name,
                }),
            ) => {
                let (name, new_map) = self.avoid_capture(cx, map.dupe(), this_name.dupe());
                let this_prime = self.instance_type(
                    cx,
                    &(
                        new_map,
                        *force,
                        *placeholder_no_infer,
                        *purpose,
                        use_op.dupe(),
                    ),
                    this,
                );
                if this.ptr_eq(&this_prime) && &name == this_name {
                    t.dupe()
                } else {
                    Type::new(TypeInner::ThisInstanceT(Box::new(ThisInstanceTData {
                        reason: r.dupe(),
                        instance: this_prime,
                        is_this: *i,
                        subst_name: name,
                    })))
                }
            }
            TypeInner::TypeAppT(
                deref!(TypeAppTData {
                    reason,
                    use_op: op,
                    type_: type_inner,
                    targs,
                    from_value,
                    use_desc,
                    strictness_kind,
                }),
            ) => {
                let type_prime = self.type_(cx, map_cx, type_inner.dupe());
                let targs_prime = list_utils::ident_map(
                    |targ| self.type_(cx, map_cx, targ.dupe()),
                    Type::ptr_eq,
                    targs.dupe(),
                );
                if type_inner.ptr_eq(&type_prime) && Rc::ptr_eq(targs, &targs_prime) {
                    t.dupe()
                } else {
                    // If the TypeAppT changed then one of the type arguments had a
                    // GenericT that was substituted. In this case, also change the use_op
                    // so we can point at the op which instantiated the types that
                    // were substituted.
                    let new_use_op = use_op.as_ref().unwrap_or(op).dupe();
                    Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
                        reason: reason.dupe(),
                        use_op: new_use_op,
                        type_: type_prime,
                        targs: targs_prime,
                        from_value: *from_value,
                        use_desc: *use_desc,
                        strictness_kind: *strictness_kind,
                    })))
                }
            }
            TypeInner::EvalT {
                type_: x,
                defer_use_t,
                ..
            } => {
                let op = &defer_use_t.0;
                let r = &defer_use_t.1;
                let d = &defer_use_t.2;
                let x_prime = self.type_(cx, map_cx, x.dupe());
                let d_prime = self.destructor(cx, map_cx, d.dupe());
                if x.ptr_eq(&x_prime) && Rc::ptr_eq(d, &d_prime) {
                    t.dupe()
                } else {
                    // If the EvalT changed then either the target or destructor had a
                    // GenericT that was substituted. In this case, also change the use_op
                    // so we can point at the op which instantiated the types that
                    // were substituted.
                    let new_use_op = use_op.as_ref().unwrap_or(op).dupe();
                    let new_defer_use = flow_typing_type::type_::TypeDestructorT::new(
                        flow_typing_type::type_::TypeDestructorTInner(
                            new_use_op,
                            r.dupe(),
                            d_prime,
                        ),
                    );
                    flow_cache::eval::id(cx, x_prime, new_defer_use)
                }
            }
            TypeInner::UnionT(r, urep) => union_ident_map_and_dedup(
                |t_elem| self.type_(cx, map_cx, t_elem),
                t.dupe(),
                r,
                urep,
            ),
            // An intersection annotation over type params is not normalized where it is written
            // (`intersection_kit`). Once substitution leaves none of them, it gets the `EvalT`
            // that an intersection written that way gets.
            TypeInner::IntersectionT(r, rep) if let Some(tparams) = rep.normalize_when_closed() => {
                let t_prime = type_mapper::type_default(self, cx, map_cx, t.dupe());
                if t_prime.ptr_eq(&t) || *purpose != Purpose::Normal || self.restrictive {
                    t_prime
                } else {
                    let (map, ..) = map_cx;
                    let tparams_prime: BTreeSet<SubstName> = tparams
                        .iter()
                        .flat_map(|name| match map.get(name) {
                            None => vec![name.dupe()],
                            Some(Replacement::TypeSubst(_, fvs)) => {
                                fvs.get_forced(cx).iter().map(Dupe::dupe).collect()
                            }
                            Some(Replacement::AlphaRename(name_prime)) => vec![name_prime.dupe()],
                        })
                        .collect();
                    match t_prime.deref() {
                        TypeInner::IntersectionT(r_prime, rep_prime)
                            if !tparams_prime.is_empty() =>
                        {
                            Type::new(TypeInner::IntersectionT(
                                r_prime.dupe(),
                                rep_prime.with_normalize_when_closed(
                                    tparams_prime.into_iter().collect(),
                                ),
                            ))
                        }
                        _ => flow_cache::eval::id(
                            cx,
                            t_prime,
                            TypeDestructorT::new(TypeDestructorTInner(
                                use_op.dupe().unwrap_or_else(unknown_use),
                                r.dupe(),
                                Rc::new(Destructor::NormalizeIntersection { check_exact: false }),
                            )),
                        ),
                    }
                }
            }
            TypeInner::StringMappingT { reason, kind, arg } => {
                let arg_prime = self.type_(cx, map_cx, arg.dupe());
                if arg.ptr_eq(&arg_prime) {
                    t.dupe()
                } else {
                    // After substitution, `arg` may have become a shape we can
                    // eagerly reduce (e.g. a singleton string, a union of
                    // singletons, a template literal type). Re-resolve so that
                    // `Uppercase<T>` with `T = 'foo'` collapses to `'FOO'`
                    // instead of remaining a deferred
                    // `StringMappingT { arg: 'foo', .. }`, which subtyping would
                    // otherwise compare against the un-cased literal.
                    crate::string_case_transform::resolve(
                        None,
                        cx,
                        *kind,
                        reason.loc().dupe(),
                        arg_prime,
                    )
                }
            }
            _ => type_mapper::type_default(self, cx, map_cx, t.dupe()),
        };
        if t.ptr_eq(&t_out) {
            t
        } else {
            use flow_common::reason::VirtualReasonDesc;
            let t_out_reason = reason_of_t(&t_out);
            match t_out_reason.desc(false) {
                Some(VirtualReasonDesc::RTypeAlias(deref!((name, Some(_), desc)))) => {
                    let new_desc = flow_common::reason::VirtualReasonDesc::RTypeAlias(
                        std::sync::Arc::new((name.dupe(), None, desc.dupe())),
                    );
                    mod_reason_of_t(&|r| r.replace_desc(new_desc.dupe()), &t_out)
                }
                _ => t_out,
            }
        }
    }

    fn predicate(&mut self, cx: &mut Context<'cx>, map_cx: &MapCx, p: &Predicate) -> Predicate {
        match p.deref() {
            PredicateInner::LatentP(..) => type_mapper::predicate_default(self, cx, map_cx, p),
            PredicateInner::LatentThisP(..) => type_mapper::predicate_default(self, cx, map_cx, p),
            _ => p.dupe(),
        }
    }

    fn obj_type(&mut self, cx: &mut Context<'cx>, map_cx: &MapCx, t: Rc<ObjType>) -> Rc<ObjType> {
        let (map, _, placeholder_no_infer, _, use_op) = map_cx;
        let memoize = use_op.is_none() && !placeholder_no_infer;
        let key = Rc::as_ptr(&t) as usize;
        if memoize
            && let Some((_, memo_map, t_prime, change_id)) = self.obj_memo.get(&key)
            && memo_map.ptr_eq(map)
        {
            let (t_prime, change_id) = (t_prime.dupe(), *change_id);
            self.change_id |= change_id;
            return t_prime;
        }
        let outer_change_id = std::mem::replace(&mut self.change_id, false);
        let prev_in_obj_type = std::mem::replace(&mut self.in_obj_type, true);
        let result = type_mapper::obj_type_default(self, cx, map_cx, t.dupe());
        self.in_obj_type = prev_in_obj_type;
        let change_id = self.change_id;
        self.change_id |= outer_change_id;
        if memoize {
            (self.obj_memo).insert(key, (t, map.dupe(), result.dupe(), change_id));
        }
        result
    }

    fn destructor(
        &mut self,
        cx: &mut Context<'cx>,
        map_cx: &MapCx,
        t: Rc<Destructor>,
    ) -> Rc<Destructor> {
        let (map, _, placeholder_no_infer, purpose, use_op) = map_cx;
        match t.deref() {
            Destructor::ConditionalType(
                deref!(DestructorConditionalTypeData {
                    distributive_tparam_name,
                    infer_tparams,
                    extends_t,
                    true_t,
                    false_t,
                }),
            ) => {
                let (distributive_tparam_name_new, mut current_map) =
                    self.subst_distributive_tparam_name(cx, distributive_tparam_name, map.dupe());
                let false_t_prime = self.type_(
                    cx,
                    &(
                        current_map.dupe(),
                        false,
                        *placeholder_no_infer,
                        *purpose,
                        use_op.dupe(),
                    ),
                    false_t.dupe(),
                );
                let mut tparams: Vec<TypeParam> = Vec::new();
                let mut changed = false;
                for typeparam in infer_tparams.iter() {
                    let bound = self.type_(
                        cx,
                        &(
                            current_map.dupe(),
                            false,
                            *placeholder_no_infer,
                            *purpose,
                            use_op.dupe(),
                        ),
                        typeparam.bound.dupe(),
                    );
                    let (name, new_map) =
                        self.avoid_capture(cx, current_map, typeparam.name.dupe());
                    current_map = new_map;
                    let bound_changed = !typeparam.bound.ptr_eq(&bound);
                    changed = changed || bound_changed;
                    tparams.push(TypeParam::new(TypeParamInner {
                        reason: typeparam.reason.dupe(),
                        name,
                        bound,
                        polarity: typeparam.polarity,
                        default: typeparam.default.dupe(),
                        is_this: typeparam.is_this,
                        is_const: typeparam.is_const,
                        recursive: typeparam.recursive,
                    }));
                }
                let extends_t_prime = self.type_(
                    cx,
                    &(
                        current_map.dupe(),
                        false,
                        *placeholder_no_infer,
                        *purpose,
                        use_op.dupe(),
                    ),
                    extends_t.dupe(),
                );
                let true_t_prime = self.type_(
                    cx,
                    &(
                        current_map,
                        false,
                        *placeholder_no_infer,
                        *purpose,
                        use_op.dupe(),
                    ),
                    true_t.dupe(),
                );
                if changed
                    || !extends_t.ptr_eq(&extends_t_prime)
                    || !true_t.ptr_eq(&true_t_prime)
                    || !false_t.ptr_eq(&false_t_prime)
                {
                    Rc::new(Destructor::ConditionalType(Box::new(
                        DestructorConditionalTypeData {
                            distributive_tparam_name: distributive_tparam_name_new,
                            infer_tparams: tparams.into(),
                            extends_t: extends_t_prime,
                            true_t: true_t_prime,
                            false_t: false_t_prime,
                        },
                    )))
                } else {
                    t
                }
            }
            Destructor::MappedType(
                deref!(DestructorMappedTypeData {
                    distributive_tparam_name,
                    property_type,
                    name_type,
                    mapped_type_flags,
                    homomorphic,
                    strictness_kind,
                }),
            ) => {
                let (distributive_tparam_name_new, new_map) =
                    self.subst_distributive_tparam_name(cx, distributive_tparam_name, map.dupe());
                let property_type_prime = self.type_(
                    cx,
                    &(new_map.dupe(), false, *placeholder_no_infer, *purpose, None),
                    property_type.dupe(),
                );
                let name_type_prime = match name_type {
                    None => None,
                    Some(nt) => {
                        let nt_prime = self.type_(
                            cx,
                            &(new_map.dupe(), false, *placeholder_no_infer, *purpose, None),
                            nt.dupe(),
                        );
                        if nt.ptr_eq(&nt_prime) {
                            name_type.clone()
                        } else {
                            Some(nt_prime)
                        }
                    }
                };
                let (homomorphic_prime, homomorphic_changed) = match homomorphic {
                    MappedTypeHomomorphicFlag::SemiHomomorphic(hom_t) => {
                        let hom_t_prime = self.type_(
                            cx,
                            &(new_map, false, *placeholder_no_infer, *purpose, None),
                            hom_t.dupe(),
                        );
                        if hom_t.ptr_eq(&hom_t_prime) {
                            (homomorphic.dupe(), false)
                        } else {
                            (
                                MappedTypeHomomorphicFlag::SemiHomomorphic(hom_t_prime),
                                true,
                            )
                        }
                    }
                    MappedTypeHomomorphicFlag::Homomorphic
                    | MappedTypeHomomorphicFlag::Unspecialized => (homomorphic.dupe(), false),
                };
                let name_type_changed = match (name_type, &name_type_prime) {
                    (None, None) => false,
                    (Some(a), Some(b)) => !a.ptr_eq(b),
                    _ => true,
                };
                if property_type.ptr_eq(&property_type_prime)
                    && !name_type_changed
                    && !homomorphic_changed
                {
                    t
                } else {
                    Rc::new(Destructor::MappedType(Box::new(DestructorMappedTypeData {
                        distributive_tparam_name: distributive_tparam_name_new,
                        property_type: property_type_prime,
                        name_type: name_type_prime,
                        mapped_type_flags: *mapped_type_flags,
                        homomorphic: homomorphic_prime,
                        strictness_kind: *strictness_kind,
                    })))
                }
            }
            _ => type_mapper::destructor_default(self, cx, map_cx, t),
        }
    }

    fn eval_id(
        &mut self,
        _cx: &mut Context<'cx>,
        _map_cx: &MapCx,
        _id: flow_typing_type::type_::eval::Id,
    ) -> flow_typing_type::type_::eval::Id {
        unreachable!("eval_id should never be called on substituter")
    }
}

/// TypeScript's restrictive instantiation (`getRestrictiveInstantiation`):
/// strips each free type parameter's bound to `mixed` and drops super-generic
/// chains while keeping each parameter's own `ALocId` so distinct type
/// parameters never collide.
pub fn restrictive_instantiation<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    free_vars: &FlowOrdSet<SubstName>,
    t: Type,
) -> Type {
    if free_vars.is_empty() {
        return t;
    }
    let marker = mixed_t::why(reason.dupe());
    let replacement_map =
        ReplacementMap::from_entries(free_vars.iter().map(|name| (name, &marker)));
    let mut substituter = Substituter {
        restrictive: true,
        ..Substituter::new()
    };
    substituter.type_(
        cx,
        &(
            replacement_map,
            true,
            false,
            Purpose::ConditionalTypeAnySubst,
            Some(unknown_use()),
        ),
        t,
    )
}

pub fn subst<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: bool,
    placeholder_no_infer: bool,
    purpose: Purpose,
    map: &FlowOrdMap<SubstName, Type>,
    t: Type,
) -> Type {
    // Optimization: if map is empty, return type unchanged
    if map.is_empty() {
        return t;
    }

    let replacement_map = ReplacementMap::from_ord_map(map);
    let mut substituter = Substituter::new();
    substituter.type_(
        cx,
        &(
            replacement_map,
            force,
            placeholder_no_infer,
            purpose,
            use_op,
        ),
        t,
    )
}

pub fn subst_entries<'cx, 'a>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: bool,
    placeholder_no_infer: bool,
    purpose: Purpose,
    entries: impl IntoIterator<Item = (&'a SubstName, &'a Type)>,
    t: Type,
) -> Type {
    let mut entries = entries.into_iter().peekable();
    if entries.peek().is_none() {
        return t;
    }

    let replacement_map = ReplacementMap::from_entries(entries);
    let mut substituter = Substituter::new();
    substituter.type_(
        cx,
        &(
            replacement_map,
            force,
            placeholder_no_infer,
            purpose,
            use_op,
        ),
        t,
    )
}

pub fn subst_single<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: bool,
    placeholder_no_infer: bool,
    purpose: Purpose,
    name: SubstName,
    replacement: Type,
    t: Type,
) -> Type {
    let replacement_map = ReplacementMap::single(name, replacement);
    let mut substituter = Substituter::new();
    substituter.type_(
        cx,
        &(
            replacement_map,
            force,
            placeholder_no_infer,
            purpose,
            use_op,
        ),
        t,
    )
}

/// Instantiates `t_out`, the body of the polymorphic type `id`, for a type application written
/// with `strictness_kind` that applies it to the type arguments in `entries`.
///
/// A type application is an operation, like a spread or an intersection: the types it produces
/// join the strictness of its inputs, the type alias and the code that writes the application. So
/// the types that the body of an applied type alias builds join `strictness_kind` before the type
/// arguments, which keep their own, are substituted into it. Classes, interfaces, opaque types and
/// values are nominal declarations, which keep the strictness they are declared with.
pub fn subst_type_app<'cx, 'a>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    placeholder_no_infer: bool,
    entries: impl IntoIterator<Item = (&'a SubstName, &'a Type)>,
    id: &poly::Id,
    t_out: Type,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    let join = type_app_join(&t_out, strictness_kind);
    let t_out = if join.is_typescript_loose() {
        joined_type_app_body(cx, id, t_out, join)
    } else {
        t_out
    };
    subst_entries(
        cx,
        use_op,
        true,
        placeholder_no_infer,
        Purpose::Normal,
        entries,
        t_out,
    )
}

/// The strictness that the types built by `t_out`, the body of a polymorphic type, join when a
/// type application written with `strictness_kind` instantiates it, as `subst_type_app` does.
pub fn type_app_join(t_out: &Type, strictness_kind: TypeStrictnessKind) -> TypeStrictnessKind {
    match t_out.deref() {
        TypeInner::DefT(_, d)
            if matches!(d.deref(), DefTInner::TypeT(TypeTKind::TypeAliasKind, _)) =>
        {
            strictness_kind
        }
        _ => TypeStrictnessKind::Flow,
    }
}

/// `t_out`, the body of the polymorphic type `id`, with `join` joined into the types it builds,
/// once per file: the join does not depend on the type arguments of an application. An entry holds
/// the body it was joined from, since renaming the type parameters of a polymorphic type to avoid
/// capture keeps its id.
fn joined_type_app_body<'cx>(
    cx: &mut Context<'cx>,
    id: &poly::Id,
    t_out: Type,
    join: TypeStrictnessKind,
) -> Type {
    let key = (id.dupe(), join);
    if let Some((body, joined)) = cx.type_app_joined_bodies_mut().get(&key)
        && body.ptr_eq(&t_out)
    {
        return joined.dupe();
    }
    let joined = StrictnessJoiner { join }.type_(cx, &(), t_out.dupe());
    cx.type_app_joined_bodies_mut()
        .insert(key, (t_out, joined.dupe()));
    joined
}

/// Joins `join` into the strictness of every type that a type alias body builds: objects,
/// functions, arrays, tuples, polymorphic types, mapped types, spreads and type applications.
/// What the body refers to keeps its own strictness: the instances of classes and interfaces,
/// opaque types, the definitions that type applications apply, and the types of type variables.
struct StrictnessJoiner {
    join: TypeStrictnessKind,
}

impl<'cx> TypeMapper<'cx, ()> for StrictnessJoiner {
    fn tvar(&mut self, _cx: &mut Context<'cx>, _map_cx: &(), _r: &Reason, id: u32) -> u32 {
        id
    }

    fn call_prop(&mut self, cx: &mut Context<'cx>, map_cx: &(), id: i32) -> i32 {
        call_prop(self, cx, map_cx, id)
    }

    fn props(&mut self, cx: &mut Context<'cx>, map_cx: &(), id: properties::Id) -> properties::Id {
        props(self, cx, map_cx, id)
    }

    fn exports(&mut self, cx: &mut Context<'cx>, map_cx: &(), id: exports::Id) -> exports::Id {
        exports(self, cx, map_cx, id)
    }

    fn eval_id(
        &mut self,
        _cx: &mut Context<'cx>,
        _map_cx: &(),
        _id: flow_typing_type::type_::eval::Id,
    ) -> flow_typing_type::type_::eval::Id {
        unreachable!("eval_id should never be called on the strictness joiner")
    }

    fn type_(&mut self, cx: &mut Context<'cx>, map_cx: &(), t: Type) -> Type {
        match t.deref() {
            TypeInner::TypeAppT(deref!(data)) => {
                let targs_prime = list_utils::ident_map(
                    |targ| self.type_(cx, map_cx, targ.dupe()),
                    Type::ptr_eq,
                    data.targs.dupe(),
                );
                let strictness_kind = self.join.join(data.strictness_kind);
                if Rc::ptr_eq(&data.targs, &targs_prime) && strictness_kind == data.strictness_kind
                {
                    t
                } else {
                    Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
                        targs: targs_prime,
                        strictness_kind,
                        ..data.clone()
                    })))
                }
            }
            TypeInner::EvalT {
                type_: x,
                defer_use_t,
                ..
            } => {
                let d = &defer_use_t.2;
                let x_prime = self.type_(cx, map_cx, x.dupe());
                let d_prime = self.destructor(cx, map_cx, d.dupe());
                if x.ptr_eq(&x_prime) && Rc::ptr_eq(d, &d_prime) {
                    t
                } else {
                    let new_defer_use = flow_typing_type::type_::TypeDestructorT::new(
                        flow_typing_type::type_::TypeDestructorTInner(
                            defer_use_t.0.dupe(),
                            defer_use_t.1.dupe(),
                            d_prime,
                        ),
                    );
                    flow_cache::eval::id(cx, x_prime, new_defer_use)
                }
            }
            TypeInner::NominalT { .. }
            | TypeInner::ThisInstanceT(..)
            | TypeInner::ThisTypeAppT(..) => t,
            _ => type_mapper::type_default(self, cx, map_cx, t),
        }
    }

    fn def_type(&mut self, cx: &mut Context<'cx>, map_cx: &(), r: &Reason, t: &DefT) -> DefT {
        let t_prime = type_mapper::def_type_default(self, cx, map_cx, r, t);
        match t_prime.deref() {
            DefTInner::PolyT(deref!(data))
                if self.join.join(data.strictness_kind) != data.strictness_kind =>
            {
                DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                    id: poly::Id::generate_id(),
                    strictness_kind: self.join.join(data.strictness_kind),
                    ..data.clone()
                })))
            }
            _ => t_prime,
        }
    }

    fn instance_type(&mut self, _cx: &mut Context<'cx>, _map_cx: &(), t: &InstanceT) -> InstanceT {
        t.dupe()
    }

    fn obj_type(&mut self, cx: &mut Context<'cx>, map_cx: &(), t: Rc<ObjType>) -> Rc<ObjType> {
        let t_prime = type_mapper::obj_type_default(self, cx, map_cx, t);
        let strictness_kind = self.join.join(t_prime.strictness_kind);
        if strictness_kind == t_prime.strictness_kind {
            t_prime
        } else {
            Rc::new(ObjType {
                strictness_kind,
                ..(*t_prime).clone()
            })
        }
    }

    fn fun_type(&mut self, cx: &mut Context<'cx>, map_cx: &(), t: Rc<FunType>) -> Rc<FunType> {
        let t_prime = type_mapper::fun_type_default(self, cx, map_cx, t);
        let strictness_kind = self.join.join(t_prime.strictness_kind);
        if strictness_kind == t_prime.strictness_kind {
            t_prime
        } else {
            Rc::new(FunType {
                strictness_kind,
                ..(*t_prime).clone()
            })
        }
    }

    fn arr_type(&mut self, cx: &mut Context<'cx>, map_cx: &(), t: Rc<ArrType>) -> Rc<ArrType> {
        let t_prime = type_mapper::arr_type_default(self, cx, map_cx, t);
        match t_prime.deref() {
            ArrType::ArrayAT(deref!(a))
                if self.join.join(a.strictness_kind) != a.strictness_kind =>
            {
                Rc::new(ArrType::ArrayAT(Box::new(ArrayATData {
                    strictness_kind: self.join.join(a.strictness_kind),
                    ..a.clone()
                })))
            }
            ArrType::TupleAT(deref!(a))
                if self.join.join(a.strictness_kind) != a.strictness_kind =>
            {
                Rc::new(ArrType::TupleAT(Box::new(TupleATData {
                    strictness_kind: self.join.join(a.strictness_kind),
                    ..a.clone()
                })))
            }
            _ => t_prime,
        }
    }

    fn destructor(
        &mut self,
        cx: &mut Context<'cx>,
        map_cx: &(),
        t: Rc<Destructor>,
    ) -> Rc<Destructor> {
        let t_prime = type_mapper::destructor_default(self, cx, map_cx, t);
        match t_prime.deref() {
            Destructor::MappedType(deref!(data))
                if self.join.join(data.strictness_kind) != data.strictness_kind =>
            {
                Rc::new(Destructor::MappedType(Box::new(DestructorMappedTypeData {
                    strictness_kind: self.join.join(data.strictness_kind),
                    ..data.clone()
                })))
            }
            // A spread produces an object with the strictness of its target.
            Destructor::SpreadType(
                deref!(DestructorSpreadTypeData(target, operands, acc, first_loc,)),
            ) if self.join.join(target.strictness_kind()) != target.strictness_kind() => {
                let target_prime = match *target {
                    object::spread::Target::Value {
                        make_seal,
                        strictness_kind,
                        literal,
                    } => object::spread::Target::Value {
                        make_seal,
                        strictness_kind: self.join.join(strictness_kind),
                        literal,
                    },
                    object::spread::Target::Annot {
                        make_exact,
                        strictness_kind,
                    } => object::spread::Target::Annot {
                        make_exact,
                        strictness_kind: self.join.join(strictness_kind),
                    },
                };
                Rc::new(Destructor::SpreadType(Box::new(DestructorSpreadTypeData(
                    target_prime,
                    operands.dupe(),
                    acc.clone(),
                    first_loc.dupe(),
                ))))
            }
            _ => t_prime,
        }
    }
}

pub fn subst_destructor<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: bool,
    placeholder_no_infer: bool,
    purpose: Purpose,
    map: &FlowOrdMap<SubstName, Type>,
    destructor: Rc<Destructor>,
) -> Rc<Destructor> {
    // Optimization: if map is empty, return destructor unchanged
    if map.is_empty() {
        return destructor;
    }

    let replacement_map = ReplacementMap::from_ord_map(map);
    let mut substituter = Substituter::new();
    substituter.destructor(
        cx,
        &(
            replacement_map,
            force,
            placeholder_no_infer,
            purpose,
            use_op,
        ),
        destructor,
    )
}

/// The distributive conditional type `c` with its `infer` type parameters renamed apart from the
/// type parameters free in `t`, so that substituting `t`, a member that `c` distributes over, for
/// the distributive type parameter in the extends type and the true branch does not capture them.
/// An `infer` type parameter is renamed only if `t` refers to its name and the distributive type
/// parameter occurs in its scope.
pub fn rename_infer_tparams_apart<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    c: &DestructorConditionalTypeData,
) -> DestructorConditionalTypeData {
    let Some(distributive_tparam_name) = &c.distributive_tparam_name else {
        return c.clone();
    };
    if c.infer_tparams.is_empty() {
        return c.clone();
    }
    let fvs = free_var_finder(cx, None, t);
    if !c.infer_tparams.iter().any(|tp| fvs.contains(&tp.name)) {
        return c.clone();
    }
    let in_scope = (c.infer_tparams.iter().map(|tp| &tp.bound))
        .chain([&c.extends_t, &c.true_t])
        .any(|t| free_var_finder(cx, None, t).contains(distributive_tparam_name));
    if !in_scope {
        return c.clone();
    }
    let mut used_names = fvs.dupe();
    used_names.insert(distributive_tparam_name.dupe());
    used_names.extend(c.infer_tparams.iter().map(|tp| tp.name.dupe()));
    let mut map = ReplacementMap::empty();
    let mut substituter = Substituter::new();
    let mut infer_tparams = Vec::with_capacity(c.infer_tparams.len());
    for tp in c.infer_tparams.iter() {
        let bound = substituter.type_(
            cx,
            &(map.dupe(), false, false, Purpose::Normal, None),
            tp.bound.dupe(),
        );
        let name = if fvs.contains(&tp.name) {
            let name = alpha_rename::subst_name(&tp.name, &used_names);
            used_names.insert(name.dupe());
            map = map.insert(tp.name.dupe(), Replacement::AlphaRename(name.dupe()));
            name
        } else {
            tp.name.dupe()
        };
        infer_tparams.push(TypeParam::new(TypeParamInner {
            name,
            bound,
            ..(**tp).clone()
        }));
    }
    let map_cx = (map, false, false, Purpose::Normal, None);
    DestructorConditionalTypeData {
        distributive_tparam_name: c.distributive_tparam_name.dupe(),
        infer_tparams: infer_tparams.into(),
        extends_t: substituter.type_(cx, &map_cx, c.extends_t.dupe()),
        true_t: substituter.type_(cx, &map_cx, c.true_t.dupe()),
        false_t: c.false_t.dupe(),
    }
}

pub fn subst_instance_type<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: bool,
    placeholder_no_infer: bool,
    purpose: Purpose,
    map: &FlowOrdMap<SubstName, Type>,
    instance: &InstanceT,
) -> InstanceT {
    // Optimization: if map is empty, return instance unchanged
    if map.is_empty() {
        return instance.dupe();
    }

    let replacement_map = ReplacementMap::from_ord_map(map);
    let mut substituter = Substituter::new();
    substituter.instance_type(
        cx,
        &(
            replacement_map,
            force,
            placeholder_no_infer,
            purpose,
            use_op,
        ),
        instance,
    )
}
