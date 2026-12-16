/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_type::type_;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_util;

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

#[derive(Default)]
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
    sym_dom: PrimDomain<ALoc>,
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
        let sym_arms: Vec<(&PrimDomain<ALoc>, bool)> = non_pure_top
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

fn collect_dict_key_acc_with<E>(
    t: &Type,
    depth: usize,
    concretize: &mut impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
    acc: &mut DictKeyAcc,
) -> Result<(), E> {
    if acc.has_any {
        return Ok(());
    }
    if depth >= 32 {
        acc.saw_unresolved = true;
        return Ok(());
    }
    let Some(concrete) = concretize(t)? else {
        acc.saw_unresolved = true;
        return Ok(());
    };
    collect_concrete_dict_key_acc(&concrete, depth, concretize, acc)
}

/// Adds the types `concrete`, which `concretize` gives for a key at `depth`, to `acc`.
fn collect_concrete_dict_key_acc<E>(
    concrete: &[Type],
    depth: usize,
    concretize: &mut impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
    acc: &mut DictKeyAcc,
) -> Result<(), E> {
    for c in concrete {
        match c.deref() {
            TypeInner::AnyT(..) => {
                acc.has_any = true;
                acc.has_top = true;
                return Ok(());
            }
            TypeInner::UnionT(_, rep) => {
                for m in rep.members_iter() {
                    collect_dict_key_acc_with(m, depth + 1, concretize, acc)?;
                    if acc.has_any {
                        return Ok(());
                    }
                }
            }
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } if matches!(
                defer_use_t.2.deref(),
                type_::Destructor::NormalizeIntersection { .. }
            ) =>
            {
                collect_dict_key_acc_with(type_, depth + 1, concretize, acc)?;
            }
            TypeInner::GenericT(g) => {
                collect_dict_key_acc_with(&g.bound, depth + 1, concretize, acc)?;
            }
            TypeInner::PlaceholderT(..)
            | TypeInner::OpenT(..)
            | TypeInner::EvalT { .. }
            | TypeInner::TypeAppT(..)
            | TypeInner::AnnotT(..)
            | TypeInner::KeysT(..) => {
                acc.saw_unresolved = true;
            }
            TypeInner::DefT(r, def) => match def.deref() {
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
                type_::DefTInner::UniqueSymbolT(_) => {
                    acc.sym_dom.lits.insert(r.def_loc().dupe());
                }
                _ => {
                    acc.has_brand = true;
                }
            },
            TypeInner::TemplateLiteralT { types, .. } if !types.is_empty() => {
                let mut all_placeholders_have_lit = true;
                let mut any_placeholder_empty = false;
                for p in types {
                    let mut p_acc = DictKeyAcc::default();
                    collect_dict_key_acc_with(p, depth + 1, concretize, &mut p_acc)?;
                    acc.saw_unresolved |= p_acc.saw_unresolved;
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
                if !any_placeholder_empty {
                    if all_placeholders_have_lit {
                        acc.str_dom.has_other_lit = true;
                    } else {
                        acc.str_dom.branded_general = true;
                    }
                }
            }
            TypeInner::TemplateLiteralT { .. } => {
                acc.str_dom.branded_general = true;
            }
            TypeInner::StringMappingT { arg: inner, .. } => {
                let mut inner_acc = DictKeyAcc::default();
                collect_dict_key_acc_with(inner, depth + 1, concretize, &mut inner_acc)?;
                if inner_acc.has_any {
                    acc.has_any = true;
                    acc.has_top = true;
                    return Ok(());
                }
                acc.saw_unresolved |= inner_acc.saw_unresolved;
                if inner_acc.has_top
                    || inner_acc.str_dom.general
                    || inner_acc.str_dom.branded_general
                {
                    acc.str_dom.branded_general = true;
                }
                if !inner_acc.has_top
                    && !inner_acc.str_dom.general
                    && (inner_acc.str_dom.has_unsubsumed_literal()
                        || !inner_acc.num_str_keys.is_empty())
                {
                    acc.str_dom.has_other_lit = true;
                }
            }
            TypeInner::IntersectionT(_, rep) => {
                let mut arms = Vec::new();
                for m in rep.members_iter() {
                    let mut arm = DictKeyAcc::default();
                    collect_dict_key_acc_with(m, depth + 1, concretize, &mut arm)?;
                    arms.push(arm);
                }
                let intersected = DictKeyAcc::intersect_arms(&arms);
                if intersected.has_any {
                    acc.has_any = true;
                    acc.has_top = true;
                    return Ok(());
                }
                acc.union_with(intersected);
            }
            _ => {
                acc.has_brand = true;
            }
        }
    }
    Ok(())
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

/// Whether `t` is a literal dictionary key as written, without resolving anything: `None` when
/// that depends on a part of `t` that is not resolved yet.
pub fn syntactic_literal_dict_key(t: &Type) -> Option<bool> {
    if is_trivial_non_literal(t) {
        return Some(false);
    }
    let mut acc = DictKeyAcc::default();
    let Ok(()) = collect_dict_key_acc_with(t, 0, &mut syntactic_members, &mut acc);
    if acc.saw_unresolved && !acc.has_top {
        None
    } else {
        Some(acc.has_unsubsumed_literal())
    }
}

/// Whether the member `t` of the key of an index signature keeps an index signature: TypeScript
/// keeps one for each member that is a valid key (`isValidIndexKeyType`) and not a literal.
fn keeps_index_signature<E>(
    t: &Type,
    concretize: &mut impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
) -> Result<bool, E> {
    let mut acc = DictKeyAcc::default();
    collect_dict_key_acc_with(t, 0, concretize, &mut acc)?;
    Ok(!acc.has_unsubsumed_literal() && acc.has_index_key())
}

pub fn is_syntactic_literal_dict_key(t: &Type) -> bool {
    syntactic_literal_dict_key(t) == Some(true)
}

/// The members of `t` as written.
fn syntactic_members(t: &Type) -> Result<Option<Vec<Type>>, std::convert::Infallible> {
    Ok(Some(union_members(t)))
}

/// The members of `t` as written: those of a union, or `t` itself.
fn union_members(t: &Type) -> Vec<Type> {
    match t.deref() {
        TypeInner::UnionT(_, rep) => rep.members_iter().duped().collect(),
        _ => vec![t.dupe()],
    }
}

/// The key an index signature written with the key `t` keeps, as TypeScript keeps an index
/// signature for each member of its key that is a valid key and not a literal (see
/// `keeps_index_signature`): the other members are dropped, and `None` is returned when none is
/// left. `concretize` gives the members of a type, or `None` when they are not known.
pub fn index_key<E>(
    t: &Type,
    mut concretize: impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
) -> Result<Option<Type>, E> {
    if is_trivial_non_literal(t) {
        return Ok(Some(t.dupe()));
    }
    let Some(members) = concretize(t)? else {
        return Ok(Some(t.dupe()));
    };
    let mut acc = DictKeyAcc::default();
    collect_concrete_dict_key_acc(&members, 0, &mut concretize, &mut acc)?;
    if !acc.has_unsubsumed_literal() {
        return Ok(Some(t.dupe()));
    }
    let mut kept = Vec::with_capacity(members.len());
    for member in members {
        if keeps_index_signature(&member, &mut concretize)? {
            kept.push(member);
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

/// The key an index signature written with the key `t` keeps, as `index_key` gives it, for a key
/// whose members are decided as written.
pub fn syntactic_index_key(t: &Type) -> Option<Type> {
    let Ok(key) = index_key(t, syntactic_members);
    key
}

/// `t` without the literal members of the keys that `data` holds as declared (see
/// `Destructor::IgnoreLiteralIndexerKeys`), described by `reason`: an index signature whose key is
/// still the declared one keeps the members of its key that `index_key` gives, if any. A key that
/// substitution changed is kept, as it is never resolved, which could instantiate the type without
/// end. `concretize` gives the members of a type, or `None` when they are not known. A type that has
/// no index signatures is kept as is.
pub fn ignore_literal_indexer_keys<E>(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: Type,
    mut concretize: impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
) -> Result<Type, E> {
    let TypeInner::DefT(_, def_t) = t.deref() else {
        return Ok(t);
    };
    let type_::DefTInner::ObjT(o) = def_t.deref() else {
        return Ok(t);
    };
    let mut dicts = Vec::new();
    for (i, dict) in obj_type::get_dicts(&o.flags.obj_kind).iter().enumerate() {
        match data.keys.get(i) {
            Some(Some(declared)) if dict.key.ptr_eq(declared) => {
                if let Some(key) = index_key(&dict.key, &mut concretize)? {
                    if key.ptr_eq(&dict.key) {
                        dicts.push(dict.dupe());
                    } else {
                        dicts.push(type_::DictType { key, ..dict.dupe() });
                    }
                }
            }
            _ => dicts.push(dict.dupe()),
        }
    }
    Ok(with_dicts(reason, data, o, dicts))
}

/// `t` without the index signatures whose keys `data` holds as declared: what a reference to the
/// type reads while `Destructor::IgnoreLiteralIndexerKeys` examines those keys, as TypeScript
/// resolves the properties of a type before its index signatures.
pub fn without_undecided_indexers(
    reason: &Reason,
    data: &type_::DestructorIgnoreLiteralIndexerKeysData,
    t: &Type,
) -> Type {
    let TypeInner::DefT(_, def_t) = t.deref() else {
        return t.dupe();
    };
    let type_::DefTInner::ObjT(o) = def_t.deref() else {
        return t.dupe();
    };
    let dicts = obj_type::get_dicts(&o.flags.obj_kind)
        .iter()
        .enumerate()
        .filter(|(i, _)| !matches!(data.keys.get(*i), Some(Some(_))))
        .map(|(_, dict)| dict.dupe())
        .collect();
    with_dicts(reason, data, o, dicts)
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

pub fn has_literal_dictionary_key_with<E>(
    t: &Type,
    mut concretize: impl FnMut(&Type) -> Result<Option<Vec<Type>>, E>,
) -> Result<bool, E> {
    if is_trivial_non_literal(t) {
        return Ok(false);
    }
    let mut acc = DictKeyAcc::default();
    collect_dict_key_acc_with(t, 0, &mut concretize, &mut acc)?;
    Ok(acc.has_unsubsumed_literal())
}
