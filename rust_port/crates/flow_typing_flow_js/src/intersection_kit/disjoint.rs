/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Checks that two concrete types share no value, used by type guard
//! refinement in `predicate_kit` and by the normalization of scalar
//! intersections.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Deref;

use dupe::Dupe;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::nominal;
use flow_utils_concurrency::job_error::JobError;

use crate::flow_js::FlowJs;

// These tags represent sets of values that have no overlap.
// - ObjTag represents objects that are not callable. Callable objects are associated
//   with both the ObjTag and the FunTag.
// - Interfaces can be objects, class instances, arrays, functions and symbols
pub mod type_tag {
    use dupe::Dupe;

    #[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, PartialOrd, Ord)]
    pub(super) enum TypeTagInner {
        BoolTag,
        StringTag,
        NumberTag,
        NullTag,
        VoidTag,
        SymbolTag,
        ObjTag,
        FunTag,
        BigIntTag,
        ClassInstanceTag,
        ArrTag,
        EnumTag,
        RendersTag,
    }

    #[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, PartialOrd, Ord)]
    pub struct TypeTag(pub(super) TypeTagInner);
}

pub type TypeTagSet = BTreeSet<type_tag::TypeTag>;

const MAX_TAG_VISITS: usize = 256;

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

struct TagState<'a> {
    env: &'a FlowJsEnv,
    active: Vec<Type>,
    memo: HashMap<TypeByPtr, Option<TypeTagSet>>,
    budget: usize,
    hit_cutoff: bool,
}

impl<'a> TagState<'a> {
    fn new(env: &'a FlowJsEnv) -> Self {
        Self {
            env,
            active: Vec::new(),
            memo: HashMap::new(),
            budget: MAX_TAG_VISITS,
            hit_cutoff: false,
        }
    }
}

fn non_nullish_tags() -> TypeTagSet {
    use type_tag::TypeTag;
    use type_tag::TypeTagInner;
    BTreeSet::from([
        TypeTag(TypeTagInner::BoolTag),
        TypeTag(TypeTagInner::StringTag),
        TypeTag(TypeTagInner::NumberTag),
        TypeTag(TypeTagInner::SymbolTag),
        TypeTag(TypeTagInner::ObjTag),
        TypeTag(TypeTagInner::FunTag),
        TypeTag(TypeTagInner::BigIntTag),
        TypeTag(TypeTagInner::ClassInstanceTag),
        TypeTag(TypeTagInner::ArrTag),
        TypeTag(TypeTagInner::EnumTag),
        TypeTag(TypeTagInner::RendersTag),
    ])
}

fn tag_of_def_t<'cx>(cx: &mut Context<'cx>, d: &DefTInner) -> Option<TypeTagSet> {
    use type_tag::TypeTag;
    use type_tag::TypeTagInner;
    match d {
        DefTInner::NullT(_) => Some(BTreeSet::from([TypeTag(TypeTagInner::NullTag)])),
        DefTInner::VoidT(_) | DefTInner::TsVoidT => {
            Some(BTreeSet::from([TypeTag(TypeTagInner::VoidTag)]))
        }
        DefTInner::SymbolT | DefTInner::UniqueSymbolT(_) => {
            Some(BTreeSet::from([TypeTag(TypeTagInner::SymbolTag)]))
        }
        DefTInner::FunT(_, _) => Some(BTreeSet::from([TypeTag(TypeTagInner::FunTag)])),
        DefTInner::SingletonBoolT { .. } | DefTInner::BoolGeneralT => {
            Some(BTreeSet::from([TypeTag(TypeTagInner::BoolTag)]))
        }
        DefTInner::SingletonStrT { .. }
        | DefTInner::NumericStrKeyT(_)
        | DefTInner::StrGeneralT(_) => Some(BTreeSet::from([TypeTag(TypeTagInner::StringTag)])),
        DefTInner::SingletonNumT { .. } | DefTInner::NumGeneralT(_) => {
            Some(BTreeSet::from([TypeTag(TypeTagInner::NumberTag)]))
        }
        DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => {
            Some(BTreeSet::from([TypeTag(TypeTagInner::BigIntTag)]))
        }
        DefTInner::ObjT(obj) => {
            if obj.strictness_kind.is_typescript_loose()
                && obj.call_t.is_none()
                && matches!(obj.flags.obj_kind, ObjKind::Exact | ObjKind::Inexact)
                && matches!(obj.proto_t.deref(), TypeInner::ObjProtoT(_))
                && cx.find_props(obj.props_tmap.dupe()).is_empty()
            {
                // In TypeScript, `{}` accepts any non-nullish value (e.g. `string & {}`).
                Some(non_nullish_tags())
            } else if obj.call_t.is_some() {
                Some(BTreeSet::from([
                    TypeTag(TypeTagInner::ObjTag),
                    TypeTag(TypeTagInner::FunTag),
                ]))
            } else {
                Some(BTreeSet::from([TypeTag(TypeTagInner::ObjTag)]))
            }
        }
        DefTInner::InstanceT(instance_t) => tag_of_inst(&instance_t.inst),
        DefTInner::ArrT(_) => Some(BTreeSet::from([TypeTag(TypeTagInner::ArrTag)])),
        DefTInner::EnumValueT(_) => Some(BTreeSet::from([TypeTag(TypeTagInner::EnumTag)])),
        DefTInner::EmptyT => Some(BTreeSet::new()),
        DefTInner::RendersT(_, _) => Some(BTreeSet::from([TypeTag(TypeTagInner::RendersTag)])),
        DefTInner::PolyT(_)
        | DefTInner::MixedT(_, _)
        | DefTInner::ClassT(_)
        | DefTInner::TypeT { .. }
        | DefTInner::ReactAbstractComponentT(_)
        | DefTInner::EnumObjectT { .. } => None,
    }
}

fn tag_of_inst(inst: &InstType) -> Option<TypeTagSet> {
    use type_tag::TypeTag;
    use type_tag::TypeTagInner;
    // Only call signatures justify [FunTag] for tag-based narrowing. A
    // construct signature alone makes [typeof x === 'function'] true at
    // runtime, but Flow's [InstanceT <: FunT] cast and [CallT]
    // rules only honor [inst_call_t] — adding [FunTag] for construct-only
    // interfaces would let [typeof] narrow into a branch where the value
    // can't actually be used as a function, surfacing as confusing "missing
    // method bind" errors.
    let _ = inst.inst_construct_t;
    let mut tags = if inst.inst_call_t.is_some() {
        BTreeSet::from([TypeTag(TypeTagInner::FunTag)])
    } else {
        BTreeSet::new()
    };
    match &inst.inst_kind {
        InstanceKind::ClassKind | InstanceKind::RecordKind { .. } => {
            tags.insert(TypeTag(TypeTagInner::ClassInstanceTag));
        }
        InstanceKind::InterfaceKind { .. } => {
            tags.insert(TypeTag(TypeTagInner::ClassInstanceTag));
            tags.insert(TypeTag(TypeTagInner::ObjTag));
            tags.insert(TypeTag(TypeTagInner::ArrTag));
            tags.insert(TypeTag(TypeTagInner::SymbolTag));
            tags.insert(TypeTag(TypeTagInner::FunTag));
        }
    }
    Some(tags)
}

fn tag_of_t_rec<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    state: &mut TagState<'_>,
) -> Result<Option<TypeTagSet>, JobError> {
    if state.budget == 0 {
        state.hit_cutoff = true;
        return Ok(None);
    }
    state.budget -= 1;
    match t.deref() {
        TypeInner::DefT(_, deref!(DefTInner::PolyT(deref!(PolyTData { t_out, .. })))) => {
            tag_of_t_rec(cx, t_out, state)
        }
        TypeInner::DefT(_, d) => Ok(tag_of_def_t(cx, d.deref())),
        TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
            Ok(tag_of_inst(&instance.inst))
        }
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            let resolved = cx.find_resolved(t);
            if Type::ptr_eq(&resolved, t) || matches!(resolved.deref(), TypeInner::OpenT(_)) {
                Ok(None)
            } else {
                tag_of_t_rec(cx, &resolved, state)
            }
        }
        TypeInner::NominalT { nominal_type, .. } => {
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            ) || state.active.iter().any(|s| Type::ptr_eq(s, t))
            {
                state.hit_cutoff = true;
                return Ok(None);
            }
            state.active.push(t.dupe());
            let inner = flow_js_utils::visible_underlying_t(cx, nominal_type)
                .or(nominal_type.upper_t.as_ref());
            let result = match inner {
                Some(inner) => tag_of_t_rec(cx, inner, state),
                None => Ok(None),
            };
            state.active.pop();
            result
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if state.active.iter().any(|s| Type::ptr_eq(s, t)) {
                state.hit_cutoff = true;
                return Ok(None);
            }
            state.active.push(t.dupe());
            let result = match FlowJs::try_eval_destructor(
                cx,
                state.env,
                flow_typing_type::type_::DepthTrace::dummy_trace(),
                root,
                defer_use_t,
                id,
            ) {
                Ok(crate::flow_js::TryEvalDestructor::Evaluated(evaluated, _)) => {
                    tag_of_t_rec(cx, &evaluated, state)
                }
                Ok(_) => Ok(None),
                Err(e) => Err(e),
            };
            state.active.pop();
            result
        }
        TypeInner::IntersectionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if let Some(cached) = state.memo.get(&key) {
                return Ok(cached.clone());
            }
            if state.active.iter().any(|s| Type::ptr_eq(s, t)) {
                state.hit_cutoff = true;
                return Ok(None);
            }
            state.active.push(t.dupe());
            let prev_cutoff = state.hit_cutoff;
            state.hit_cutoff = false;
            let mut acc = TypeTagSet::new();
            let mut all_known = true;
            let mut has_empty = false;
            let mut err = None;
            for member in rep.members_iter() {
                match tag_of_t_rec(cx, member, state) {
                    Ok(Some(tags)) if tags.is_empty() => {
                        has_empty = true;
                        break;
                    }
                    Ok(Some(tags)) => acc.extend(tags),
                    Ok(None) => {
                        all_known = false;
                    }
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            state.active.pop();
            let subtree_cutoff = state.hit_cutoff;
            state.hit_cutoff = prev_cutoff || subtree_cutoff;
            if let Some(e) = err {
                return Err(e);
            }
            let result = if has_empty {
                Some(TypeTagSet::new())
            } else if all_known {
                // Sound over-approximation: a value of `A & B` may carry tags from any
                // member (e.g. branded primitives, callable subclasses, `C & {...}`).
                Some(acc)
            } else {
                None
            };
            if !subtree_cutoff {
                state.memo.insert(key, result.clone());
            }
            Ok(result)
        }
        TypeInner::UnionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if let Some(cached) = state.memo.get(&key) {
                return Ok(cached.clone());
            }
            if state.active.iter().any(|s| Type::ptr_eq(s, t)) {
                state.hit_cutoff = true;
                return Ok(None);
            }
            state.active.push(t.dupe());
            let prev_cutoff = state.hit_cutoff;
            state.hit_cutoff = false;
            let mut acc = TypeTagSet::new();
            let mut all_known = true;
            let mut err = None;
            for member in rep.members_iter() {
                match tag_of_t_rec(cx, member, state) {
                    Ok(Some(tags)) => acc.extend(tags),
                    Ok(None) => {
                        all_known = false;
                        break;
                    }
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            state.active.pop();
            let subtree_cutoff = state.hit_cutoff;
            state.hit_cutoff = prev_cutoff || subtree_cutoff;
            if let Some(e) = err {
                return Err(e);
            }
            let result = all_known.then_some(acc);
            if !subtree_cutoff {
                state.memo.insert(key, result.clone());
            }
            Ok(result)
        }
        // Most of the types below should have boiled away thanks to concretization.
        TypeInner::NamespaceT(ns) => tag_of_t_rec(cx, &ns.values_type, state),
        TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. } => Ok(Some(
            BTreeSet::from([type_tag::TypeTag(type_tag::TypeTagInner::StringTag)]),
        )),
        TypeInner::GenericT(..)
        | TypeInner::ThisTypeAppT(..)
        | TypeInner::TypeAppT(..)
        | TypeInner::FunProtoT(_)
        | TypeInner::ObjProtoT(_)
        | TypeInner::NullProtoT(_)
        | TypeInner::KeysT(_, _)
        | TypeInner::AnyT(_, _)
        | TypeInner::PlaceholderT(_) => Ok(None),
    }
}

pub fn tag_of_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<Option<TypeTagSet>, JobError> {
    let mut state = TagState::new(env);
    tag_of_t_rec(cx, t, &mut state)
}

fn contains_any_or_placeholder<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
    active: &mut Vec<Type>,
    budget: &mut usize,
) -> Result<bool, JobError> {
    if *budget == 0 {
        return Ok(true);
    }
    *budget -= 1;
    match t.deref() {
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(true),
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            let resolved = cx.find_resolved(t);
            if Type::ptr_eq(&resolved, t) || matches!(resolved.deref(), TypeInner::OpenT(_)) {
                Ok(false)
            } else {
                contains_any_or_placeholder(cx, env, &resolved, active, budget)
            }
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if active.iter().any(|s| Type::ptr_eq(s, t)) {
                return Ok(true);
            }
            active.push(t.dupe());
            let found = match FlowJs::try_eval_destructor(
                cx,
                env,
                flow_typing_type::type_::DepthTrace::dummy_trace(),
                root,
                defer_use_t,
                id,
            ) {
                Ok(crate::flow_js::TryEvalDestructor::Evaluated(evaluated, _)) => {
                    contains_any_or_placeholder(cx, env, &evaluated, active, budget)
                }
                Ok(_) => Ok(true),
                Err(e) => Err(e),
            };
            active.pop();
            found
        }
        TypeInner::UnionT(_, rep) => {
            if active.iter().any(|s| Type::ptr_eq(s, t)) {
                return Ok(false);
            }
            active.push(t.dupe());
            let mut found = Ok(false);
            for m in rep.members_iter() {
                match contains_any_or_placeholder(cx, env, m, active, budget) {
                    Ok(true) => {
                        found = Ok(true);
                        break;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        found = Err(e);
                        break;
                    }
                }
            }
            active.pop();
            found
        }
        _ => Ok(false),
    }
}

fn flatten_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
    out: &mut Vec<Type>,
    has_intersection: &mut bool,
    active: &mut Vec<Type>,
    budget: &mut usize,
) -> Result<bool, JobError> {
    if *budget == 0 {
        return Ok(false);
    }
    *budget -= 1;
    match t.deref() {
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            let resolved = cx.find_resolved(t);
            if Type::ptr_eq(&resolved, t) || matches!(resolved.deref(), TypeInner::OpenT(_)) {
                Ok(true)
            } else {
                flatten_intersection_members(
                    cx,
                    env,
                    &resolved,
                    out,
                    has_intersection,
                    active,
                    budget,
                )
            }
        }
        TypeInner::NominalT { nominal_type, .. } => {
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            ) {
                return Ok(false);
            }
            if active.iter().any(|s| Type::ptr_eq(s, t)) {
                return Ok(false);
            }
            let inner = flow_js_utils::visible_underlying_t(cx, nominal_type)
                .or(nominal_type.upper_t.as_ref());
            match inner {
                Some(inner) => {
                    active.push(t.dupe());
                    let ok = flatten_intersection_members(
                        cx,
                        env,
                        inner,
                        out,
                        has_intersection,
                        active,
                        budget,
                    );
                    active.pop();
                    ok
                }
                None => Ok(true),
            }
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if active.iter().any(|s| Type::ptr_eq(s, t)) {
                return Ok(false);
            }
            active.push(t.dupe());
            let ok = match FlowJs::try_eval_destructor(
                cx,
                env,
                flow_typing_type::type_::DepthTrace::dummy_trace(),
                root,
                defer_use_t,
                id,
            ) {
                Ok(crate::flow_js::TryEvalDestructor::Evaluated(evaluated, _)) => {
                    flatten_intersection_members(
                        cx,
                        env,
                        &evaluated,
                        out,
                        has_intersection,
                        active,
                        budget,
                    )
                }
                Ok(_) => Ok(false),
                Err(e) => Err(e),
            };
            active.pop();
            ok
        }
        TypeInner::IntersectionT(_, rep) => {
            if active.iter().any(|s| Type::ptr_eq(s, t)) {
                return Ok(false);
            }
            *has_intersection = true;
            active.push(t.dupe());
            let mut ok = Ok(true);
            for member in rep.members_iter() {
                match flatten_intersection_members(
                    cx,
                    env,
                    member,
                    out,
                    has_intersection,
                    active,
                    budget,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        ok = Ok(false);
                        break;
                    }
                    Err(e) => {
                        ok = Err(e);
                        break;
                    }
                }
            }
            active.pop();
            ok
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(false),
        TypeInner::UnionT(_, _) => {
            if contains_any_or_placeholder(cx, env, t, active, budget)? {
                return Ok(false);
            }
            out.push(t.dupe());
            Ok(true)
        }
        _ => {
            out.push(t.dupe());
            Ok(true)
        }
    }
}

fn constraining_member_tags<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<Option<(Vec<TypeTagSet>, bool)>, JobError> {
    let mut members = Vec::new();
    let mut has_intersection = false;
    let mut active = Vec::new();
    let mut budget = MAX_TAG_VISITS;
    if !flatten_intersection_members(
        cx,
        env,
        t,
        &mut members,
        &mut has_intersection,
        &mut active,
        &mut budget,
    )? {
        return Ok(None);
    }
    let mut tag_sets = Vec::new();
    for m in &members {
        if let Some(tags) = tag_of_t(cx, env, m)? {
            tag_sets.push(tags);
        }
    }
    if tag_sets.is_empty() {
        return Ok(None);
    }
    if has_intersection {
        let obj_tag = type_tag::TypeTag(type_tag::TypeTagInner::ObjTag);
        // An object-tagged member of an intersection can serve as a structural mixin or
        // phantom brand on any non-nullish kind (e.g. `T & {__brand: 'Id'}`,
        // `Base & {x: number}`, `{a: number} & {b: string}`), so extend it with all
        // non-nullish tags instead of letting it exclude classes, functions, or primitives.
        for tags in &mut tag_sets {
            if tags.contains(&obj_tag) {
                tags.extend(non_nullish_tags());
            }
        }
    }
    Ok(Some((tag_sets, has_intersection)))
}

fn intersection_tags_overlap(t1s: &TypeTagSet, t2s: &TypeTagSet) -> bool {
    if tags_overlap(t1s, t2s) {
        return true;
    }
    // A callable subclass inhabits both `ClassInstanceTag` and `FunTag`, so a
    // `FunTag` member of an intersection does not contradict a `ClassInstanceTag`
    // (e.g. `CallableSub & (() => void)` vs `Base & {extra: string}`).
    let class_tag = type_tag::TypeTag(type_tag::TypeTagInner::ClassInstanceTag);
    let fun_tag = type_tag::TypeTag(type_tag::TypeTagInner::FunTag);
    (t1s.contains(&class_tag) && t2s.contains(&fun_tag))
        || (t1s.contains(&fun_tag) && t2s.contains(&class_tag))
}

/// Checks whether two unrelated types (neither is a subtype of the other), at
/// least one of which is or is bounded by an intersection, have incompatible
/// member tags — e.g. `$FbtResultBaseClass & React.MixedElement` against
/// `renders Badge` or `{[key: string]: T}`.
pub fn intersection_member_tags_differ<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t1: &Type,
    t2: &Type,
) -> Result<bool, JobError> {
    let (Some((tags1, has_inter1)), Some((tags2, has_inter2))) = (
        constraining_member_tags(cx, env, t1)?,
        constraining_member_tags(cx, env, t2)?,
    ) else {
        return Ok(false);
    };
    if !has_inter1 && !has_inter2 {
        return Ok(false);
    }
    Ok(tags1
        .iter()
        .any(|s1| tags2.iter().all(|s2| !intersection_tags_overlap(s1, s2)))
        || tags2
            .iter()
            .any(|s2| tags1.iter().all(|s1| !intersection_tags_overlap(s1, s2))))
}

fn tags_overlap(t1s: &TypeTagSet, t2s: &TypeTagSet) -> bool {
    t1s.intersection(t2s).next().is_some()
}

pub fn tags_differ<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t1: &Type,
    t2: &Type,
) -> Result<bool, JobError> {
    Ok(match (tag_of_t(cx, env, t1)?, tag_of_t(cx, env, t2)?) {
        (Some(ref t1_tags), Some(ref t2_tags)) => !tags_overlap(t1_tags, t2_tags),
        _ => false,
    })
}

// Singleton primitive types are not captured in the tag overlap checks. We are
// handling a few cases here explicitly.
pub fn ground_types_differ(t1: &Type, t2: &Type) -> bool {
    match (t1.deref(), t2.deref()) {
        (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2)) => match (d1.deref(), d2.deref()) {
            (
                DefTInner::SingletonStrT { value: v1, .. },
                DefTInner::SingletonStrT { value: v2, .. },
            ) => v1 != v2,
            (
                DefTInner::SingletonNumT { value: v1, .. },
                DefTInner::SingletonNumT { value: v2, .. },
            ) => v1 != v2,
            (
                DefTInner::SingletonBigIntT { value: v1, .. },
                DefTInner::SingletonBigIntT { value: v2, .. },
            ) => v1.0 != v2.0,
            (
                DefTInner::SingletonBoolT { value: v1, .. },
                DefTInner::SingletonBoolT { value: v2, .. },
            ) => v1 != v2,
            _ => false,
        },
        _ => false,
    }
}
