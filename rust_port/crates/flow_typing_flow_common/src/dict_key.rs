/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_common::reason::Reason;
use flow_common::reason::SymbolID;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_type::type_;
use flow_typing_type::type_::BoundedId;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_util;

use crate::instantiation_utils;
use crate::obj_type;

#[derive(Clone)]
struct PrimDomain<T: Eq + std::hash::Hash> {
    general: bool,
    branded_general: bool,
    lits: HashSet<T>,
    has_other_lit: bool,
}

impl<T: Eq + std::hash::Hash> Default for PrimDomain<T> {
    fn default() -> Self {
        Self {
            general: false,
            branded_general: false,
            lits: HashSet::new(),
            has_other_lit: false,
        }
    }
}

impl<T: Eq + std::hash::Hash + Clone> PrimDomain<T> {
    fn is_empty(&self) -> bool {
        !self.general && !self.branded_general && self.lits.is_empty() && !self.has_other_lit
    }

    fn has_unsubsumed_literal(&self) -> bool {
        !self.general && (!self.lits.is_empty() || self.has_other_lit)
    }

    fn union_with(&mut self, other: Self) {
        self.general |= other.general;
        self.branded_general |= other.branded_general;
        self.lits.extend(other.lits);
        self.has_other_lit |= other.has_other_lit;
    }

    fn intersect(arms: &[(&Self, bool)], has_brand: bool) -> Self {
        let restricting: Vec<&Self> = arms
            .iter()
            .filter_map(|(dom, pass_through)| (!*pass_through).then_some(*dom))
            .collect();
        if restricting.is_empty() || restricting.iter().any(|d| d.is_empty()) {
            return Self::default();
        }
        let mut res = Self::default();
        if restricting.iter().all(|d| d.general) {
            if has_brand {
                res.branded_general = true;
            } else {
                res.general = true;
            }
            return res;
        }
        if restricting.iter().all(|d| d.general || d.branded_general) {
            res.branded_general = true;
            return res;
        }
        let exact_lit_arms: Vec<&HashSet<T>> = restricting
            .iter()
            .filter(|d| !d.general && !d.branded_general && !d.has_other_lit)
            .map(|d| &d.lits)
            .collect();
        if let Some((first, rest)) = exact_lit_arms.split_first() {
            for lit in *first {
                if rest.iter().all(|set| set.contains(lit)) {
                    res.lits.insert(lit.clone());
                }
            }
        } else {
            res.has_other_lit = true;
        }
        res
    }
}

#[derive(Default, Clone)]
struct BoolDomain {
    general: bool,
    branded_general: bool,
    has_true: bool,
    has_false: bool,
    branded_true: bool,
    branded_false: bool,
}

impl BoolDomain {
    fn is_empty(&self) -> bool {
        !self.general
            && !self.branded_general
            && !self.has_true
            && !self.has_false
            && !self.branded_true
            && !self.branded_false
    }

    fn accepts_true(&self) -> bool {
        self.general || self.branded_general || self.has_true || self.branded_true
    }

    fn accepts_false(&self) -> bool {
        self.general || self.branded_general || self.has_false || self.branded_false
    }

    fn has_unsubsumed_literal(&self) -> bool {
        !self.general
            && (self.branded_true || self.branded_false || (self.has_true != self.has_false))
    }

    fn union_with(&mut self, other: Self) {
        self.general |= other.general;
        self.branded_general |= other.branded_general;
        self.has_true |= other.has_true;
        self.has_false |= other.has_false;
        self.branded_true |= other.branded_true;
        self.branded_false |= other.branded_false;
    }

    fn intersect(arms: &[(&Self, bool)], has_brand: bool) -> Self {
        let restricting: Vec<&Self> = arms
            .iter()
            .filter_map(|(dom, pass_through)| (!*pass_through).then_some(*dom))
            .collect();
        if restricting.is_empty() {
            return Self::default();
        }
        let res_true = restricting.iter().all(|d| d.accepts_true());
        let res_false = restricting.iter().all(|d| d.accepts_false());
        let any_branded = has_brand
            || restricting
                .iter()
                .any(|d| d.branded_general || d.branded_true || d.branded_false);
        let mut res = Self::default();
        if any_branded {
            if res_true && res_false {
                res.branded_general = true;
            } else if res_true {
                res.branded_true = true;
            } else if res_false {
                res.branded_false = true;
            }
        } else if res_true && res_false {
            res.general = true;
        } else if res_true {
            res.has_true = true;
        } else if res_false {
            res.has_false = true;
        }
        res
    }
}

#[derive(Clone, Default)]
struct DictKeyAcc {
    has_any: bool,
    has_top: bool,
    has_brand: bool,
    has_null_or_void: bool,
    str_dom: PrimDomain<FlowSmolStr>,
    num_dom: PrimDomain<u64>,
    num_str_keys: HashSet<(u64, FlowSmolStr)>,
    bool_dom: BoolDomain,
    bigint_dom: PrimDomain<FlowSmolStr>,
    sym_dom: PrimDomain<SymbolID>,
    saw_unresolved: bool,
}

impl DictKeyAcc {
    fn is_empty(&self) -> bool {
        !self.has_any
            && !self.has_top
            && !self.has_brand
            && !self.has_null_or_void
            && !self.saw_unresolved
            && self.str_dom.is_empty()
            && self.num_dom.is_empty()
            && self.num_str_keys.is_empty()
            && self.bool_dom.is_empty()
            && self.bigint_dom.is_empty()
            && self.sym_dom.is_empty()
    }

    fn has_unsubsumed_literal(&self) -> bool {
        if self.has_top {
            return false;
        }
        self.str_dom.has_unsubsumed_literal()
            || self.num_dom.has_unsubsumed_literal()
            || (!self.num_str_keys.is_empty() && !(self.str_dom.general || self.num_dom.general))
            || self.bool_dom.has_unsubsumed_literal()
            || self.bigint_dom.has_unsubsumed_literal()
            || self.sym_dom.has_unsubsumed_literal()
    }

    /// Whether a key can index with this type: TypeScript keeps no index signature for a member of
    /// a key that is `null`, `void`, a boolean or a bigint (`isValidIndexKeyType`).
    fn has_index_key(&self) -> bool {
        self.has_any
            || self.has_top
            || self.has_brand
            || self.saw_unresolved
            || !self.str_dom.is_empty()
            || !self.num_dom.is_empty()
            || !self.num_str_keys.is_empty()
            || !self.sym_dom.is_empty()
    }

    fn union_with(&mut self, other: Self) {
        self.has_any |= other.has_any;
        self.has_top |= other.has_top;
        self.has_brand |= other.has_brand;
        self.has_null_or_void |= other.has_null_or_void;
        self.str_dom.union_with(other.str_dom);
        self.num_dom.union_with(other.num_dom);
        self.num_str_keys.extend(other.num_str_keys);
        self.bool_dom.union_with(other.bool_dom);
        self.bigint_dom.union_with(other.bigint_dom);
        self.sym_dom.union_with(other.sym_dom);
        self.saw_unresolved |= other.saw_unresolved;
    }

    fn intersect_arms(arms: &[Self]) -> Self {
        let mut res = Self::default();
        if arms.iter().any(|a| a.has_any) {
            res.has_any = true;
            res.has_top = true;
            return res;
        }
        res.saw_unresolved = arms.iter().any(|a| a.saw_unresolved);
        let non_pure_top: Vec<&Self> = arms
            .iter()
            .filter(|a| !(a.has_top && !a.has_brand))
            .collect();
        if non_pure_top.is_empty() {
            res.has_top = true;
            return res;
        }
        if non_pure_top.len() == 1 && !non_pure_top[0].has_brand {
            let only = non_pure_top[0];
            res.has_top = only.has_top;
            res.has_brand = only.has_brand;
            res.has_null_or_void = only.has_null_or_void;
            res.str_dom = only.str_dom.clone();
            res.num_dom = only.num_dom.clone();
            res.num_str_keys = only.num_str_keys.clone();
            res.bool_dom = only.bool_dom.clone();
            res.bigint_dom = only.bigint_dom.clone();
            res.sym_dom = only.sym_dom.clone();
            return res;
        }
        let has_brand = non_pure_top.iter().any(|a| a.has_brand);
        let is_pass_through = |a: &DictKeyAcc| {
            a.has_top
                || (a.has_brand
                    && a.str_dom.is_empty()
                    && a.num_dom.is_empty()
                    && a.num_str_keys.is_empty()
                    && a.bool_dom.is_empty()
                    && a.bigint_dom.is_empty()
                    && a.sym_dom.is_empty())
        };
        let has_restricting_arm = non_pure_top.iter().any(|a| !is_pass_through(a));

        let str_augmented: Vec<PrimDomain<FlowSmolStr>> = non_pure_top
            .iter()
            .map(|a| {
                let mut d = a.str_dom.clone();
                for (_, raw) in &a.num_str_keys {
                    d.lits.insert(raw.dupe());
                }
                d
            })
            .collect();
        let num_augmented: Vec<PrimDomain<u64>> = non_pure_top
            .iter()
            .map(|a| {
                let mut d = a.num_dom.clone();
                for (bits, _) in &a.num_str_keys {
                    d.lits.insert(*bits);
                }
                d
            })
            .collect();
        let str_arms: Vec<(&PrimDomain<FlowSmolStr>, bool)> = str_augmented
            .iter()
            .zip(non_pure_top.iter())
            .map(|(d, a)| (d, is_pass_through(a)))
            .collect();
        let num_arms: Vec<(&PrimDomain<u64>, bool)> = num_augmented
            .iter()
            .zip(non_pure_top.iter())
            .map(|(d, a)| (d, is_pass_through(a)))
            .collect();
        let bool_arms: Vec<(&BoolDomain, bool)> = non_pure_top
            .iter()
            .map(|a| (&a.bool_dom, is_pass_through(a)))
            .collect();
        let bigint_arms: Vec<(&PrimDomain<FlowSmolStr>, bool)> = non_pure_top
            .iter()
            .map(|a| (&a.bigint_dom, is_pass_through(a)))
            .collect();
        let sym_arms: Vec<(&PrimDomain<SymbolID>, bool)> = non_pure_top
            .iter()
            .map(|a| (&a.sym_dom, is_pass_through(a)))
            .collect();

        res.str_dom = PrimDomain::intersect(&str_arms, has_brand);
        res.num_dom = PrimDomain::intersect(&num_arms, has_brand);
        res.bool_dom = BoolDomain::intersect(&bool_arms, has_brand);
        res.bigint_dom = PrimDomain::intersect(&bigint_arms, has_brand);
        res.sym_dom = PrimDomain::intersect(&sym_arms, has_brand);
        let any_dom_non_empty = !res.str_dom.is_empty()
            || !res.num_dom.is_empty()
            || !res.bool_dom.is_empty()
            || !res.bigint_dom.is_empty()
            || !res.sym_dom.is_empty();
        res.has_brand = has_brand && (!has_restricting_arm || any_dom_non_empty);
        res
    }
}

fn num_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn needs_concretize(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(..)
        | TypeInner::AnyT(..)
        | TypeInner::UnionT(..)
        | TypeInner::IntersectionT(..)
        | TypeInner::TemplateLiteralT { .. }
        | TypeInner::StringMappingT { .. }
        | TypeInner::GenericT(..)
        | TypeInner::PlaceholderT(..) => false,
        TypeInner::EvalT { defer_use_t, .. }
            if matches!(
                defer_use_t.2.deref(),
                type_::Destructor::NormalizeIntersection { .. }
            ) =>
        {
            false
        }
        _ => true,
    }
}

const DEFAULT_MAX_DEPTH: u32 = 1000;

#[derive(Clone, Dupe)]
struct TypeByPtr(Type);

impl PartialEq for TypeByPtr {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Eq for TypeByPtr {}

impl std::hash::Hash for TypeByPtr {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::ptr::from_ref(self.0.deref()).hash(state);
    }
}

#[derive(Clone, Dupe, PartialEq, Eq, Hash)]
enum DictKeyId {
    Tvar(i32),
    Ptr(TypeByPtr),
}

impl DictKeyId {
    fn of(t: &Type) -> Self {
        let mut cur = t;
        while let TypeInner::AnnotT(_, inner, _) = cur.deref() {
            cur = inner;
        }
        match cur.deref() {
            TypeInner::OpenT(tvar) => DictKeyId::Tvar(tvar.id() as i32),
            _ => DictKeyId::Ptr(TypeByPtr(cur.dupe())),
        }
    }
}

struct DictKeyWalker<'a, 'cx, F> {
    cx: Option<&'a mut Context<'cx>>,
    concretize: F,
    permanent: HashMap<DictKeyId, DictKeyAcc>,
    scoped: HashMap<DictKeyId, DictKeyAcc>,
    buckets: Vec<Vec<DictKeyId>>,
    hit_cutoff: bool,
}

impl<'a, 'cx, F, E> DictKeyWalker<'a, 'cx, F>
where
    F: FnMut(
        Option<&mut Context<'cx>>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
{
    fn new(cx: Option<&'a mut Context<'cx>>, concretize: F) -> Self {
        Self {
            cx,
            concretize,
            permanent: HashMap::new(),
            scoped: HashMap::new(),
            buckets: Vec::new(),
            hit_cutoff: false,
        }
    }

    fn max_depth(&self) -> u32 {
        self.cx
            .as_deref()
            .map_or(DEFAULT_MAX_DEPTH, |cx| cx.recursion_limit() as u32)
    }

    fn push_level(&mut self) {
        self.buckets.push(Vec::new());
    }

    fn pop_level(&mut self) {
        if let Some(keys) = self.buckets.pop() {
            for key in keys {
                self.scoped.remove(&key);
            }
        }
    }

    fn lookup_memo(&mut self, key: &DictKeyId) -> Option<DictKeyAcc> {
        if let Some(val) = self.permanent.get(key) {
            return Some(val.clone());
        }
        if let Some(val) = self.scoped.get(key) {
            self.hit_cutoff = true;
            return Some(val.clone());
        }
        None
    }

    fn store_memo(&mut self, key: DictKeyId, val: DictKeyAcc, subtree_cutoff: bool) {
        if !subtree_cutoff {
            self.permanent.insert(key, val);
        } else if let Some(bucket) = self.buckets.last_mut() {
            self.scoped.insert(key.dupe(), val);
            bucket.push(key);
        }
    }

    fn collect(
        &mut self,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: &Type,
        acc: &mut DictKeyAcc,
    ) -> Result<(), E> {
        if acc.has_any {
            return Ok(());
        }
        if self.cx.is_none() || !needs_concretize(t) {
            return self.collect_concrete(env, trace, t, acc);
        }
        let key = DictKeyId::of(t);
        if let Some(cached) = self.lookup_memo(&key) {
            acc.union_with(cached);
            return Ok(());
        }
        let prev_cutoff = self.hit_cutoff;
        self.hit_cutoff = false;
        let Some(concrete) = (self.concretize)(self.cx.as_deref_mut(), env, trace, t)? else {
            self.hit_cutoff = true;
            acc.saw_unresolved = true;
            return Ok(());
        };
        let mut sub = DictKeyAcc::default();
        for reached in concrete {
            self.collect_concrete(&reached.env, reached.trace, &reached.t, &mut sub)?;
            if sub.has_any {
                break;
            }
        }
        let sub_cutoff = self.hit_cutoff;
        self.hit_cutoff = prev_cutoff || sub_cutoff;
        self.store_memo(key, sub.clone(), sub_cutoff);
        acc.union_with(sub);
        Ok(())
    }

    fn collect_concrete(
        &mut self,
        c_env: &FlowJsEnv,
        trace: DepthTrace,
        c: &Type,
        acc: &mut DictKeyAcc,
    ) -> Result<(), E> {
        let next_trace = DepthTrace::rec_trace(trace);
        if next_trace.depth() >= self.max_depth() {
            self.hit_cutoff = true;
            acc.saw_unresolved = true;
            return Ok(());
        }
        match c.deref() {
            TypeInner::AnyT(..) => {
                acc.has_any = true;
                acc.has_top = true;
                return Ok(());
            }
            TypeInner::UnionT(_, rep) => {
                let key = DictKeyId::Ptr(TypeByPtr(c.dupe()));
                if let Some(cached) = self.lookup_memo(&key) {
                    acc.union_with(cached);
                    return Ok(());
                }
                let prev_cutoff = self.hit_cutoff;
                self.hit_cutoff = false;
                let mut sub = DictKeyAcc::default();
                for m in rep.members_iter() {
                    self.collect(c_env, next_trace, m, &mut sub)?;
                    if sub.has_any {
                        break;
                    }
                }
                let sub_cutoff = self.hit_cutoff;
                self.hit_cutoff = prev_cutoff || sub_cutoff;
                self.store_memo(key, sub.clone(), sub_cutoff);
                acc.union_with(sub);
            }
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } if matches!(
                defer_use_t.2.deref(),
                type_::Destructor::NormalizeIntersection { .. }
            ) =>
            {
                self.collect(c_env, next_trace, type_, acc)?;
            }
            TypeInner::GenericT(g) => {
                let bound_env = match self.cx.as_deref_mut() {
                    Some(cx) => {
                        let bounded_id = BoundedId::Generic {
                            id: g.id.clone(),
                            name: g.name.dupe(),
                            no_infer: g.no_infer,
                        };
                        let Some(bound_env) =
                            instantiation_utils::type_app_expansion::push_bound_unless_loop(
                                cx,
                                c_env,
                                &bounded_id,
                            )
                        else {
                            self.hit_cutoff = true;
                            acc.saw_unresolved = true;
                            return Ok(());
                        };
                        bound_env
                    }
                    None => c_env.dupe(),
                };
                self.push_level();
                let res = self.collect(&bound_env, next_trace, &g.bound, acc);
                self.pop_level();
                res?;
            }
            TypeInner::PlaceholderT(..)
            | TypeInner::OpenT(..)
            | TypeInner::EvalT { .. }
            | TypeInner::TypeAppT(..)
            | TypeInner::AnnotT(..)
            | TypeInner::KeysT(..) => {
                self.hit_cutoff = true;
                acc.saw_unresolved = true;
            }
            TypeInner::DefT(_, def) => match def.deref() {
                type_::DefTInner::MixedT(
                    type_::MixedFlavor::MixedEverything
                    | type_::MixedFlavor::MixedNonMaybe
                    | type_::MixedFlavor::MixedNonNull
                    | type_::MixedFlavor::MixedNonVoid,
                    _,
                ) => {
                    acc.has_top = true;
                }
                type_::DefTInner::EmptyT => {}
                type_::DefTInner::NullT(_)
                | type_::DefTInner::VoidT(_)
                | type_::DefTInner::TsVoidT => {
                    acc.has_null_or_void = true;
                }
                type_::DefTInner::StrGeneralT(_) => acc.str_dom.general = true,
                type_::DefTInner::NumGeneralT(_) => acc.num_dom.general = true,
                type_::DefTInner::BoolGeneralT => acc.bool_dom.general = true,
                type_::DefTInner::BigIntGeneralT(_) => acc.bigint_dom.general = true,
                type_::DefTInner::SymbolT => acc.sym_dom.general = true,
                type_::DefTInner::SingletonStrT { value, .. } => {
                    acc.str_dom.lits.insert(value.dupe());
                }
                type_::DefTInner::SingletonNumT { value, .. } => {
                    acc.num_dom.lits.insert(num_bits(value.0));
                }
                type_::DefTInner::NumericStrKeyT(num_lit) => {
                    acc.num_str_keys
                        .insert((num_bits(num_lit.0), num_lit.1.dupe()));
                }
                type_::DefTInner::SingletonBoolT { value: true, .. } => {
                    acc.bool_dom.has_true = true;
                }
                type_::DefTInner::SingletonBoolT { value: false, .. } => {
                    acc.bool_dom.has_false = true;
                }
                type_::DefTInner::SingletonBigIntT { value, .. } => {
                    acc.bigint_dom.lits.insert(value.1.dupe());
                }
                type_::DefTInner::UniqueSymbolT(data) => {
                    acc.sym_dom.lits.insert(data.symbol.dupe());
                }
                _ => {
                    acc.has_brand = true;
                }
            },
            TypeInner::TemplateLiteralT { types, .. } if !types.is_empty() => {
                let key = DictKeyId::Ptr(TypeByPtr(c.dupe()));
                if let Some(cached) = self.lookup_memo(&key) {
                    acc.union_with(cached);
                    return Ok(());
                }
                let Some(tmpl_env) = c_env.push_template_literal_unless_loop(c) else {
                    self.hit_cutoff = true;
                    acc.saw_unresolved = true;
                    acc.str_dom.branded_general = true;
                    return Ok(());
                };
                let prev_cutoff = self.hit_cutoff;
                self.hit_cutoff = false;
                self.push_level();
                let mut sub = DictKeyAcc::default();
                let mut all_placeholders_have_lit = true;
                let mut any_placeholder_empty = false;
                let mut loop_err = None;
                for p in types {
                    let mut p_acc = DictKeyAcc::default();
                    if let Err(e) = self.collect(&tmpl_env, next_trace, p, &mut p_acc) {
                        loop_err = Some(e);
                        break;
                    }
                    sub.saw_unresolved |= p_acc.saw_unresolved;
                    if p_acc.is_empty() {
                        any_placeholder_empty = true;
                        break;
                    }
                    let p_has_lit = p_acc.has_unsubsumed_literal()
                        || (p_acc.has_null_or_void && !p_acc.str_dom.general && !p_acc.has_top);
                    if !p_has_lit {
                        all_placeholders_have_lit = false;
                    }
                }
                self.pop_level();
                if let Some(e) = loop_err {
                    return Err(e);
                }
                if !any_placeholder_empty {
                    if all_placeholders_have_lit {
                        sub.str_dom.has_other_lit = true;
                    } else {
                        sub.str_dom.branded_general = true;
                    }
                }
                let sub_cutoff = self.hit_cutoff;
                self.hit_cutoff = prev_cutoff || sub_cutoff;
                self.store_memo(key, sub.clone(), sub_cutoff);
                acc.union_with(sub);
            }
            TypeInner::TemplateLiteralT { .. } => {
                acc.str_dom.branded_general = true;
            }
            TypeInner::StringMappingT { arg: inner, .. } => {
                let key = DictKeyId::Ptr(TypeByPtr(c.dupe()));
                if let Some(cached) = self.lookup_memo(&key) {
                    acc.union_with(cached);
                    return Ok(());
                }
                let prev_cutoff = self.hit_cutoff;
                self.hit_cutoff = false;
                let mut inner_acc = DictKeyAcc::default();
                self.collect(c_env, next_trace, inner, &mut inner_acc)?;
                let mut sub = DictKeyAcc::default();
                if inner_acc.has_any {
                    sub.has_any = true;
                    sub.has_top = true;
                } else {
                    sub.saw_unresolved = inner_acc.saw_unresolved;
                    if inner_acc.has_top
                        || inner_acc.str_dom.general
                        || inner_acc.str_dom.branded_general
                    {
                        sub.str_dom.branded_general = true;
                    }
                    if !inner_acc.has_top
                        && !inner_acc.str_dom.general
                        && (inner_acc.str_dom.has_unsubsumed_literal()
                            || !inner_acc.num_str_keys.is_empty())
                    {
                        sub.str_dom.has_other_lit = true;
                    }
                }
                let sub_cutoff = self.hit_cutoff;
                self.hit_cutoff = prev_cutoff || sub_cutoff;
                self.store_memo(key, sub.clone(), sub_cutoff);
                acc.union_with(sub);
            }
            TypeInner::IntersectionT(_, rep) => {
                let key = DictKeyId::Ptr(TypeByPtr(c.dupe()));
                if let Some(cached) = self.lookup_memo(&key) {
                    acc.union_with(cached);
                    return Ok(());
                }
                let prev_cutoff = self.hit_cutoff;
                self.hit_cutoff = false;
                let mut arms = Vec::new();
                for m in rep.members_iter() {
                    let mut arm = DictKeyAcc::default();
                    self.collect(c_env, next_trace, m, &mut arm)?;
                    arms.push(arm);
                }
                let intersected = DictKeyAcc::intersect_arms(&arms);
                let sub_cutoff = self.hit_cutoff;
                self.hit_cutoff = prev_cutoff || sub_cutoff;
                self.store_memo(key, intersected.clone(), sub_cutoff);
                acc.union_with(intersected);
            }
            _ => {
                acc.has_brand = true;
            }
        }
        Ok(())
    }
}

pub fn is_trivial_non_literal(key_t: &Type) -> bool {
    matches!(key_t.deref(), TypeInner::AnyT(..))
        || matches!(
            key_t.deref(),
            TypeInner::DefT(_, def) if matches!(
                def.deref(),
                type_::DefTInner::StrGeneralT(_)
                    | type_::DefTInner::NumGeneralT(_)
                    | type_::DefTInner::BoolGeneralT
                    | type_::DefTInner::BigIntGeneralT(_)
                    | type_::DefTInner::SymbolT
                    | type_::DefTInner::MixedT(..)
                    | type_::DefTInner::EmptyT
                    | type_::DefTInner::NullT(_)
                    | type_::DefTInner::VoidT(_)
                    | type_::DefTInner::TsVoidT
            )
        )
}

/// The members of `t` as written.
fn syntactic_members(
    _cx: Option<&mut Context<'_>>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
) -> Result<Option<Vec<Reached>>, std::convert::Infallible> {
    Ok(Some(
        union_members(t)
            .into_iter()
            .map(|m| Reached {
                t: m,
                env: env.dupe(),
                trace,
                use_op: None,
            })
            .collect(),
    ))
}

/// The members of `t` as written: those of a union, or `t` itself.
fn union_members(t: &Type) -> Vec<Type> {
    match t.deref() {
        TypeInner::UnionT(_, rep) => rep.members_iter().duped().collect(),
        _ => vec![t.dupe()],
    }
}

fn syntactic_dict_key_acc(t: &Type) -> DictKeyAcc {
    let mut acc = DictKeyAcc::default();
    let mut walker = DictKeyWalker::new(None, syntactic_members);
    let Ok(()) = walker.collect(&FlowJsEnv::entry(), DepthTrace::dummy_trace(), t, &mut acc);
    acc
}

/// Whether `t` is a literal dictionary key as written, without resolving anything: `None` when
/// that depends on a part of `t` that is not resolved yet.
pub fn syntactic_literal_dict_key(t: &Type) -> Option<bool> {
    if is_trivial_non_literal(t) {
        return Some(false);
    }
    let acc = syntactic_dict_key_acc(t);
    if acc.saw_unresolved && !acc.has_top {
        None
    } else {
        Some(acc.has_unsubsumed_literal())
    }
}

pub fn is_syntactic_literal_dict_key(t: &Type) -> bool {
    syntactic_literal_dict_key(t) == Some(true)
}

/// The key an index signature written with the key `t` keeps, as TypeScript keeps an index
/// signature for each member of its key that is a valid key and not a literal: the other members
/// are dropped, and `None` is returned when none is left. `concretize` gives the members of a
/// type, or `None` when they are not known.
pub fn index_key<'cx, E>(
    cx: Option<&mut Context<'cx>>,
    t: &Type,
    mut concretize: impl FnMut(
        Option<&mut Context<'cx>>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<Option<Type>, E> {
    if is_trivial_non_literal(t) {
        return Ok(Some(t.dupe()));
    }
    let mut walker = DictKeyWalker::new(cx, |cx, env, trace, t| concretize(cx, env, trace, t));
    let Some(members) = (walker.concretize)(
        walker.cx.as_deref_mut(),
        &FlowJsEnv::entry(),
        DepthTrace::dummy_trace(),
        t,
    )?
    else {
        return Ok(Some(t.dupe()));
    };
    let mut acc = DictKeyAcc::default();
    for member in &members {
        walker.collect_concrete(&member.env, member.trace, &member.t, &mut acc)?;
        if acc.has_any {
            break;
        }
    }
    if !acc.has_unsubsumed_literal() {
        return Ok(Some(t.dupe()));
    }
    let mut kept = Vec::with_capacity(members.len());
    for member in members {
        let mut member_acc = DictKeyAcc::default();
        walker.collect_concrete(&member.env, member.trace, &member.t, &mut member_acc)?;
        if !member_acc.has_unsubsumed_literal() && member_acc.has_index_key() {
            kept.push(member.t);
        }
    }
    Ok(union_of(type_util::reason_of_t(t), kept))
}

/// The union of `members`, described by `reason`, or `None` when there are none.
fn union_of(reason: &Reason, members: Vec<Type>) -> Option<Type> {
    let mut members = members.into_iter();
    match (members.next(), members.next()) {
        (None, _) => None,
        (Some(t), None) => Some(t),
        (Some(t0), Some(t1)) => Some(Type::new(TypeInner::UnionT(
            reason.dupe(),
            type_::union_rep::make(
                None,
                type_::union_rep::UnionKind::UnknownKind,
                t0,
                t1,
                members.collect(),
            ),
        ))),
    }
}

/// The key an index signature keeps once its key, declared as `declared`, is instantiated as
/// `key`. TypeScript decides the index signatures of a declaration and instantiates the ones it
/// keeps, so the members are decided on the declaration: a key that substitution left as declared
/// keeps the members `index_key` gives, a key declared without literal members is kept, and
/// otherwise each member of the declared union decides its instantiation, which is dropped when the
/// member keeps nothing, and kept as a whole otherwise. The instantiated key is never resolved,
/// which could instantiate the type without end.
fn instantiated_index_key<'cx, E>(
    cx: &mut Context<'cx>,
    declared: &Type,
    key: &Type,
    concretize: &mut impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<Option<Type>, E> {
    if key.ptr_eq(declared) {
        return index_key(Some(cx), key, |cx, env, trace, t| {
            let cx = cx.expect("instantiated_index_key always passes Some(cx)");
            concretize(cx, env, trace, t)
        });
    }
    if !has_literal_dictionary_key_with(cx, declared, &mut *concretize)? {
        return Ok(Some(key.dupe()));
    }
    let declared_members = union_members(declared);
    let members = union_members(key);
    if declared_members.len() != members.len() {
        return Ok(Some(key.dupe()));
    }
    let mut kept = Vec::with_capacity(members.len());
    for (declared_member, member) in declared_members.iter().zip(members) {
        let declared_key = index_key(Some(&mut *cx), declared_member, |cx, env, trace, t| {
            let cx = cx.expect("instantiated_index_key always passes Some(cx)");
            concretize(cx, env, trace, t)
        })?;
        if declared_key.is_some() {
            kept.push(member);
        }
    }
    Ok(union_of(type_util::reason_of_t(key), kept))
}

/// The key an index signature written with the key `t` keeps, as `index_key` gives it, for a key
/// whose members are decided as written.
pub fn syntactic_index_key(t: &Type) -> Option<Type> {
    let Ok(key) = index_key(None, t, syntactic_members);
    key
}

/// For each of `dicts`, its key if it is only known once it is resolved: the keys that
/// `syntactic_literal_dict_key` cannot decide, which an index signature keeps as declared.
pub fn undecided_keys(dicts: &[type_::DictType]) -> Vec<Option<Type>> {
    dicts
        .iter()
        .map(|dict| {
            syntactic_literal_dict_key(&dict.key)
                .is_none()
                .then(|| dict.key.dupe())
        })
        .collect()
}

/// The index signatures of the instance of the interface or class type `t`, also within the class
/// that holds it. A polymorphic type has none: wrapping it would make the evaluation the
/// constructor of its type applications, which are related by the identity of that constructor.
pub fn instance_dicts(t: &Type) -> Option<&[type_::DictType]> {
    match t.deref() {
        TypeInner::ThisInstanceT(this) => Some(&this.instance.inst.inst_dicts),
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            type_::DefTInner::InstanceT(instance) => Some(&instance.inst.inst_dicts),
            type_::DefTInner::ClassT(inner) => instance_dicts(inner),
            _ => None,
        },
        _ => None,
    }
}

/// `t` without the literal members of the keys that `data` holds as declared (see
/// `Destructor::IgnoreLiteralIndexerKeys`), described by `reason`. A type that has no index
/// signatures is kept as is; see `ignore_literal_dicts` and `map_indexers`.
pub fn ignore_literal_indexer_keys<'cx, E>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: Type,
    concretize: impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<Type, E> {
    map_indexers(reason, data, t, |dicts| {
        ignore_literal_dicts(cx, dicts, &data.keys, concretize)
    })
}

/// `slice` with the literal members of the keys it holds as declared ignored, as
/// `ignore_literal_indexer_keys` ignores those of an object type.
pub fn ignore_literal_slice_keys<'cx, E>(
    cx: &mut Context<'cx>,
    slice: &type_::object::spread::OperandSlice,
    concretize: impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<type_::object::spread::OperandSlice, E> {
    if slice.undecided.iter().all(Option::is_none) {
        return Ok(slice.dupe());
    }
    let dicts = ignore_literal_dicts(cx, &slice.dicts, &slice.undecided, concretize)?;
    Ok(type_::object::spread::OperandSlice::new(
        type_::object::spread::OperandSliceInner {
            dicts: dicts.into(),
            undecided: Rc::from([]),
            ..(**slice).clone()
        },
    ))
}

/// `dicts`, whose keys `keys` holds as declared when they are only known once they are resolved.
/// A declared key that has no literal member keeps its index signature as is; otherwise the index
/// signature keeps the members of its key that are not literal, if any. `concretize` gives the
/// members of a type, or `None` when they are not known.
fn ignore_literal_dicts<'cx, E>(
    cx: &mut Context<'cx>,
    dicts: &[type_::DictType],
    keys: &[Option<Type>],
    mut concretize: impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<Vec<type_::DictType>, E> {
    let mut kept = Vec::new();
    for (i, dict) in dicts.iter().enumerate() {
        match keys.get(i) {
            Some(Some(declared)) => {
                if let Some(key) =
                    instantiated_index_key(&mut *cx, declared, &dict.key, &mut concretize)?
                {
                    if key.ptr_eq(&dict.key) {
                        kept.push(dict.dupe());
                    } else {
                        kept.push(type_::DictType { key, ..dict.dupe() });
                    }
                }
            }
            _ => kept.push(dict.dupe()),
        }
    }
    Ok(kept)
}

/// `t` without the index signatures whose keys `data` holds as declared: what a reference to the
/// type reads while `Destructor::IgnoreLiteralIndexerKeys` examines those keys, as TypeScript
/// resolves the properties of a type before its index signatures.
pub fn without_undecided_indexers(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: &Type,
) -> Type {
    let Ok(t) = map_indexers(reason, data, t.dupe(), |dicts| {
        Ok::<_, std::convert::Infallible>(
            dicts
                .iter()
                .enumerate()
                .filter(|(i, _)| !matches!(data.keys.get(*i), Some(Some(_))))
                .map(|(_, dict)| dict.dupe())
                .collect(),
        )
    });
    t
}

/// `t` with the index signatures `f` makes of its own: those of an object type, which then has
/// `reason`, or those of the instance of an interface or a class, also within the class that holds
/// it. Other types are kept as is.
fn map_indexers<E>(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: Type,
    f: impl FnOnce(&[type_::DictType]) -> Result<Vec<type_::DictType>, E>,
) -> Result<Type, E> {
    let mut f = Some(f);
    map_indexers_with(reason, data, t, &mut |dicts| match f.take() {
        Some(f) => f(dicts),
        None => Ok(dicts.to_vec()),
    })
}

fn map_indexers_with<E>(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: Type,
    f: &mut dyn FnMut(&[type_::DictType]) -> Result<Vec<type_::DictType>, E>,
) -> Result<Type, E> {
    fn instance<E>(
        instance: &type_::InstanceT,
        f: &mut dyn FnMut(&[type_::DictType]) -> Result<Vec<type_::DictType>, E>,
    ) -> Result<type_::InstanceT, E> {
        let inst = type_::InstType::new(type_::InstTypeInner {
            inst_dicts: f(&instance.inst.inst_dicts)?.into(),
            ..(*instance.inst).clone()
        });
        Ok(type_::InstanceT::new(type_::InstanceTInner {
            inst,
            ..(**instance).clone()
        }))
    }
    match t.deref() {
        TypeInner::ThisInstanceT(this) => Ok(Type::new(TypeInner::ThisInstanceT(Box::new(
            type_::ThisInstanceTData {
                instance: instance(&this.instance, f)?,
                ..(**this).clone()
            },
        )))),
        TypeInner::DefT(r, def_t) => match def_t.deref() {
            type_::DefTInner::ObjT(o) => Ok(with_dicts(
                reason,
                data,
                o,
                f(obj_type::get_dicts(&o.flags.obj_kind))?,
            )),
            type_::DefTInner::InstanceT(i) => Ok(Type::new(TypeInner::DefT(
                r.dupe(),
                type_::DefT::new(type_::DefTInner::InstanceT(Rc::new(instance(i, f)?))),
            ))),
            type_::DefTInner::ClassT(inner) => Ok(Type::new(TypeInner::DefT(
                r.dupe(),
                type_::DefT::new(type_::DefTInner::ClassT(map_indexers_with(
                    reason,
                    data,
                    inner.dupe(),
                    f,
                )?)),
            ))),
            _ => Ok(t),
        },
        _ => Ok(t),
    }
}

fn with_dicts(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    o: &type_::ObjType,
    dicts: Vec<type_::DictType>,
) -> Type {
    let otherwise = if data.exact {
        type_::ObjKind::Exact
    } else {
        type_::ObjKind::Inexact
    };
    let o = type_::ObjType {
        flags: type_::Flags {
            obj_kind: type_::ObjKind::from_dicts(dicts, otherwise),
            ..o.flags.clone()
        },
        ..o.clone()
    };
    Type::new(TypeInner::DefT(
        reason.dupe(),
        type_::DefT::new(type_::DefTInner::ObjT(Rc::new(o))),
    ))
}

pub fn has_literal_dictionary_key_with<'cx, E>(
    cx: &mut Context<'cx>,
    t: &Type,
    mut concretize: impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<Option<Vec<Reached>>, E>,
) -> Result<bool, E> {
    if is_trivial_non_literal(t) {
        return Ok(false);
    }
    let mut acc = DictKeyAcc::default();
    let mut walker = DictKeyWalker::new(Some(cx), |cx, env, trace, t| {
        let cx = cx.expect("has_literal_dictionary_key_with always passes Some(cx)");
        concretize(cx, env, trace, t)
    });
    walker.collect(&FlowJsEnv::entry(), DepthTrace::dummy_trace(), t, &mut acc)?;
    Ok(acc.has_unsubsumed_literal())
}
