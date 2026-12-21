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
use std::collections::HashSet;
use std::ops::Deref;

use dupe::Dupe;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::instantiation_utils;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::BoundedId;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::nominal;
use flow_utils_concurrency::job_error::JobError;

use crate::flow_js::FlowJs;
use crate::flow_js::TryEvalDestructor;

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

    pub const ENUM: TypeTag = TypeTag(TypeTagInner::EnumTag);
}

pub type TypeTagSet = BTreeSet<type_tag::TypeTag>;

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

#[derive(Clone, Copy)]
struct CycleDeps {
    min_dep: u32,
    max_dep: u32,
}

impl CycleDeps {
    fn single(level: u32) -> Self {
        Self {
            min_dep: level,
            max_dep: level,
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            min_dep: self.min_dep.min(other.min_dep),
            max_dep: self.max_dep.max(other.max_dep),
        }
    }
}

enum TagOutcome {
    Tags(TypeTagSet),
    Unknown,
    /// Cut off by one or more active frames (`Tvar`, `Nominal`, or `Eval`) pushed during this
    /// `tag_of_t` call: `min_dep` is the shallowest frame depended on (when `min_dep >= level` on
    /// pop, the cycle is self-contained and promotes to `Unknown`), and `max_dep` is the deepest
    /// frame depended on (bucketed in `TagMemo::cycle_cutoff` and evicted as soon as `max_dep`
    /// pops so cyclic diamond DAGs run in O(V + E) without poisoning sibling subtrees).
    CycleCutOff(CycleDeps),
    /// Cut off by `cx.recursion_limit()` on `DepthTrace`; depends on call depth.
    DepthCutOff,
}

impl TagOutcome {
    fn into_option(self) -> Option<TypeTagSet> {
        match self {
            TagOutcome::Tags(tags) => Some(tags),
            TagOutcome::Unknown | TagOutcome::CycleCutOff(_) | TagOutcome::DepthCutOff => None,
        }
    }
}

#[derive(Default)]
struct TagMemo {
    /// Expand `CanonicalRendersForm` (`DefaultRenders` -> `Unknown`, `StructuralRenders` ->
    /// `RendersTag` plus structural type tags) recursively for `intersection_types_disjoint`.
    expand_renders: bool,
    /// Permanent memo for outcomes independent of any pushed cycle frame.
    permanent: HashMap<TypeByPtr, Option<TypeTagSet>>,
    /// `CycleCutOff(deps)` outcomes valid while every pushed frame `1..=deps.max_dep` stays active.
    cycle_cutoff: HashMap<TypeByPtr, CycleDeps>,
    /// Keys recorded in `cycle_cutoff` at each 1-based pushed frame level, popped on frame exit.
    cycle_buckets: Vec<Vec<TypeByPtr>>,
    active_tvars: Vec<(i32, u32)>,
    active_nominals: Vec<(nominal::Id, u32)>,
    active_evals: Vec<(eval::Id, u32)>,
}

impl TagMemo {
    fn push_level(&mut self) -> u32 {
        self.cycle_buckets.push(Vec::new());
        self.cycle_buckets.len() as u32
    }

    fn pop_level(&mut self, level: u32) {
        if let Some(keys) = self.cycle_buckets.pop() {
            for key in keys {
                if self
                    .cycle_cutoff
                    .get(&key)
                    .is_some_and(|deps| deps.max_dep == level)
                {
                    self.cycle_cutoff.remove(&key);
                }
            }
        }
    }

    fn insert_cycle_cutoff(&mut self, key: TypeByPtr, deps: CycleDeps) {
        if deps.max_dep >= 1 && (deps.max_dep as usize) <= self.cycle_buckets.len() {
            self.cycle_cutoff.insert(key.dupe(), deps);
            self.cycle_buckets[(deps.max_dep - 1) as usize].push(key);
        }
    }

    fn tvar_level(&self, id: i32) -> u32 {
        self.active_tvars
            .iter()
            .rev()
            .find_map(|&(prev, lvl)| (prev == id).then_some(lvl))
            .unwrap_or(0)
    }

    fn nominal_deps(&self, id: &nominal::Id) -> Option<CycleDeps> {
        let mut deps: Option<CycleDeps> = None;
        for (prev, lvl) in &self.active_nominals {
            if prev == id {
                let single = CycleDeps::single(*lvl);
                deps = Some(deps.map_or(single, |cur| cur.merge(single)));
            }
        }
        deps
    }

    fn eval_level(&self, id: &eval::Id) -> u32 {
        self.active_evals
            .iter()
            .rev()
            .find_map(|(prev, lvl)| (prev == id).then_some(*lvl))
            .unwrap_or(0)
    }
}

fn pop_outcome(level: u32, outcome: TagOutcome) -> TagOutcome {
    match outcome {
        TagOutcome::CycleCutOff(deps) if deps.min_dep >= level => TagOutcome::Unknown,
        TagOutcome::CycleCutOff(deps) => TagOutcome::CycleCutOff(CycleDeps {
            min_dep: deps.min_dep,
            max_dep: deps.max_dep.min(level - 1),
        }),
        other => other,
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
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
    memo: &mut TagMemo,
) -> Result<TagOutcome, JobError> {
    match t.deref() {
        TypeInner::DefT(_, deref!(DefTInner::PolyT(deref!(PolyTData { t_out, .. })))) => {
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            tag_of_t_rec(cx, env, trace, t_out, memo)
        }
        TypeInner::DefT(_, deref!(DefTInner::RendersT(form, _))) if memo.expand_renders => {
            match form.deref() {
                CanonicalRendersForm::DefaultRenders => Ok(TagOutcome::Unknown),
                CanonicalRendersForm::StructuralRenders {
                    renders_structural_type,
                    ..
                } => {
                    let trace = DepthTrace::rec_trace(trace);
                    if trace.depth() >= cx.recursion_limit() as u32 {
                        return Ok(TagOutcome::DepthCutOff);
                    }
                    match tag_of_t_rec(cx, env, trace, renders_structural_type, memo)? {
                        TagOutcome::Tags(mut tags) => {
                            tags.insert(type_tag::TypeTag(type_tag::TypeTagInner::RendersTag));
                            Ok(TagOutcome::Tags(tags))
                        }
                        other => Ok(other),
                    }
                }
                CanonicalRendersForm::IntrinsicRenders(_)
                | CanonicalRendersForm::NominalRenders { .. } => Ok(TagOutcome::Tags(
                    BTreeSet::from([type_tag::TypeTag(type_tag::TypeTagInner::RendersTag)]),
                )),
            }
        }
        TypeInner::DefT(_, d) => Ok(match tag_of_def_t(cx, d.deref()) {
            Some(tags) => TagOutcome::Tags(tags),
            None => TagOutcome::Unknown,
        }),
        TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
            Ok(match tag_of_inst(&instance.inst) {
                Some(tags) => TagOutcome::Tags(tags),
                None => TagOutcome::Unknown,
            })
        }
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            let mut inline = [0i32; 8];
            let mut inline_len = 0usize;
            let mut overflow: Option<Vec<i32>> = None;
            let mut active_hit_id = None;
            let Ok(res) = Context::find_resolved_with(&mut *cx, t, true, |cx, tvar| {
                let id = tvar.id() as i32;
                if env.is_tvar_active(id) {
                    active_hit_id = Some(id);
                    return Ok::<_, std::convert::Infallible>(None);
                }
                if inline_len < inline.len() {
                    inline[inline_len] = id;
                    inline_len += 1;
                } else {
                    overflow.get_or_insert_with(Vec::new).push(id);
                }
                Ok(Some(cx.resolve_tvar(id)))
            });
            let resolved = match res {
                flow_typing_context::FindResolved::Type(resolved) => resolved,
                flow_typing_context::FindResolved::Stopped(_) => {
                    let hit_level = active_hit_id.map_or(0, |id| memo.tvar_level(id));
                    return Ok(if hit_level == 0 {
                        TagOutcome::Unknown
                    } else {
                        TagOutcome::CycleCutOff(CycleDeps::single(hit_level))
                    });
                }
                flow_typing_context::FindResolved::Cycle(_) => return Ok(TagOutcome::Unknown),
            };
            if inline_len == 0 || !flow_js_utils::is_recursive_inspection_target(&resolved) {
                return tag_of_t_rec(cx, env, trace, &resolved, memo);
            }
            let level = memo.push_level();
            let saved_tvars = memo.active_tvars.len();
            let mut next_env = env.dupe();
            for &id in &inline[..inline_len] {
                next_env = next_env.push_tvar_unchecked(id);
                memo.active_tvars.push((id, level));
            }
            if let Some(extra) = overflow {
                for id in extra {
                    next_env = next_env.push_tvar_unchecked(id);
                    memo.active_tvars.push((id, level));
                }
            }
            let res = tag_of_t_rec(cx, &next_env, trace, &resolved, memo);
            memo.active_tvars.truncate(saved_tvars);
            memo.pop_level(level);
            res.map(|outcome| pop_outcome(level, outcome))
        }
        TypeInner::NominalT { nominal_type, .. } => {
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            ) {
                return Ok(TagOutcome::Unknown);
            }
            let Some(inner) = flow_js_utils::visible_underlying_t(cx, nominal_type)
                .or(nominal_type.upper_t.as_ref())
            else {
                return Ok(TagOutcome::Unknown);
            };
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            if !matches!(
                inner.deref(),
                TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _)
            ) && !flow_js_utils::is_recursive_inspection_target(inner)
            {
                return tag_of_t_rec(cx, env, trace, inner, memo);
            }
            let Some(bound_env) = instantiation_utils::type_app_expansion::push_bound_unless_loop(
                cx,
                env,
                &BoundedId::Nominal(nominal_type.dupe()),
            ) else {
                return Ok(match memo.nominal_deps(&nominal_type.nominal_id) {
                    Some(deps) => TagOutcome::CycleCutOff(deps),
                    None => TagOutcome::Unknown,
                });
            };
            let level = memo.push_level();
            memo.active_nominals
                .push((nominal_type.nominal_id.clone(), level));
            let res = tag_of_t_rec(cx, &bound_env, trace, inner, memo);
            memo.active_nominals.pop();
            memo.pop_level(level);
            res.map(|outcome| pop_outcome(level, outcome))
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            match FlowJs::try_eval_destructor(cx, env, trace, root, defer_use_t, id)? {
                TryEvalDestructor::Evaluated(evaluated, next_env) => {
                    let trace = DepthTrace::rec_trace(trace);
                    let level = memo.push_level();
                    memo.active_evals.push((id.dupe(), level));
                    let res = tag_of_t_rec(cx, &next_env, trace, &evaluated, memo);
                    memo.active_evals.pop();
                    memo.pop_level(level);
                    res.map(|outcome| pop_outcome(level, outcome))
                }
                TryEvalDestructor::Cycle => {
                    let hit_level = memo.eval_level(id);
                    Ok(if hit_level == 0 {
                        TagOutcome::Unknown
                    } else {
                        TagOutcome::CycleCutOff(CycleDeps::single(hit_level))
                    })
                }
                TryEvalDestructor::LimitExceeded => Ok(TagOutcome::DepthCutOff),
                TryEvalDestructor::Failed => Ok(TagOutcome::Unknown),
            }
        }
        TypeInner::IntersectionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if let Some(cached) = memo.permanent.get(&key) {
                return Ok(match cached {
                    Some(tags) => TagOutcome::Tags(tags.clone()),
                    None => TagOutcome::Unknown,
                });
            }
            if let Some(&deps) = memo.cycle_cutoff.get(&key) {
                return Ok(TagOutcome::CycleCutOff(deps));
            }
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            let mut acc = TypeTagSet::new();
            let mut saw_unknown = false;
            let mut cycle_deps: Option<CycleDeps> = None;
            for member in rep.members_iter() {
                match tag_of_t_rec(cx, env, trace, member, memo)? {
                    TagOutcome::Tags(tags) if tags.is_empty() => {
                        memo.permanent.insert(key, Some(TypeTagSet::new()));
                        return Ok(TagOutcome::Tags(TypeTagSet::new()));
                    }
                    TagOutcome::Tags(tags) => acc.extend(tags),
                    TagOutcome::Unknown => saw_unknown = true,
                    TagOutcome::CycleCutOff(deps) => {
                        cycle_deps = Some(cycle_deps.map_or(deps, |cur| cur.merge(deps)));
                    }
                    TagOutcome::DepthCutOff => return Ok(TagOutcome::DepthCutOff),
                }
            }
            if let Some(deps) = cycle_deps {
                memo.insert_cycle_cutoff(key, deps);
                Ok(TagOutcome::CycleCutOff(deps))
            } else if saw_unknown {
                memo.permanent.insert(key, None);
                Ok(TagOutcome::Unknown)
            } else {
                // Sound over-approximation: a value of `A & B` may carry tags from any
                // member (e.g. branded primitives, callable subclasses, `C & {...}`).
                memo.permanent.insert(key, Some(acc.clone()));
                Ok(TagOutcome::Tags(acc))
            }
        }
        TypeInner::UnionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if let Some(cached) = memo.permanent.get(&key) {
                return Ok(match cached {
                    Some(tags) => TagOutcome::Tags(tags.clone()),
                    None => TagOutcome::Unknown,
                });
            }
            if let Some(&deps) = memo.cycle_cutoff.get(&key) {
                return Ok(TagOutcome::CycleCutOff(deps));
            }
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            let mut acc = TypeTagSet::new();
            for member in rep.members_iter() {
                match tag_of_t_rec(cx, env, trace, member, memo)? {
                    TagOutcome::Tags(tags) => acc.extend(tags),
                    TagOutcome::Unknown => {
                        memo.permanent.insert(key, None);
                        return Ok(TagOutcome::Unknown);
                    }
                    TagOutcome::CycleCutOff(deps) => {
                        memo.insert_cycle_cutoff(key, deps);
                        return Ok(TagOutcome::CycleCutOff(deps));
                    }
                    TagOutcome::DepthCutOff => return Ok(TagOutcome::DepthCutOff),
                }
            }
            memo.permanent.insert(key, Some(acc.clone()));
            Ok(TagOutcome::Tags(acc))
        }
        // Most of the types below should have boiled away thanks to concretization.
        TypeInner::NamespaceT(ns) => {
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(TagOutcome::DepthCutOff);
            }
            tag_of_t_rec(cx, env, trace, &ns.values_type, memo)
        }
        TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. } => {
            Ok(TagOutcome::Tags(BTreeSet::from([type_tag::TypeTag(
                type_tag::TypeTagInner::StringTag,
            )])))
        }
        TypeInner::GenericT(..)
        | TypeInner::ThisTypeAppT(..)
        | TypeInner::TypeAppT(..)
        | TypeInner::FunProtoT(_)
        | TypeInner::ObjProtoT(_)
        | TypeInner::NullProtoT(_)
        | TypeInner::KeysT(_, _)
        | TypeInner::AnyT(_, _)
        | TypeInner::PlaceholderT(_) => Ok(TagOutcome::Unknown),
    }
}

pub fn tag_of_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<Option<TypeTagSet>, JobError> {
    let mut memo = TagMemo::default();
    Ok(tag_of_t_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)?.into_option())
}

/// Whether following the `OpenT`/`AnnotT` chain from `t` hits a tvar already active on
/// `caller_env` (whose resolution lives outside this walk and could contain `any`), rather than
/// closing an internal cycle or unresolved self-loop.
fn hits_caller_active_tvar<'cx>(
    cx: &mut Context<'cx>,
    caller_env: &FlowJsEnv,
    env: &FlowJsEnv,
    t: &Type,
) -> bool {
    let mut hit_caller = false;
    let Ok(_) = Context::find_resolved_with(cx, t, true, |cx, tvar| {
        let id = tvar.id() as i32;
        if caller_env.is_tvar_active(id) {
            hit_caller = true;
            return Ok::<_, std::convert::Infallible>(None);
        }
        if env.is_tvar_active(id) {
            return Ok(None);
        }
        Ok(Some(cx.resolve_tvar(id)))
    });
    hit_caller
}

fn contains_any_or_placeholder<'cx>(
    cx: &mut Context<'cx>,
    caller_env: &FlowJsEnv,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
    unwrap_generics: bool,
    seen_safe_unions: &mut HashSet<TypeByPtr>,
) -> Result<bool, JobError> {
    match t.deref() {
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(true),
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            match flow_js_utils::find_resolved_with_env(cx, env, t) {
                Some((resolved, next_env)) => contains_any_or_placeholder(
                    cx,
                    caller_env,
                    next_env.as_ref().unwrap_or(env),
                    trace,
                    &resolved,
                    unwrap_generics,
                    seen_safe_unions,
                ),
                None => Ok(hits_caller_active_tvar(cx, caller_env, env, t)),
            }
        }
        TypeInner::GenericT(g) if unwrap_generics => {
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(true);
            }
            if !matches!(
                g.bound.deref(),
                TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _)
            ) && !flow_js_utils::is_recursive_inspection_target(&g.bound)
            {
                return contains_any_or_placeholder(
                    cx,
                    caller_env,
                    env,
                    trace,
                    &g.bound,
                    unwrap_generics,
                    seen_safe_unions,
                );
            }
            let Some(bound_env) = instantiation_utils::type_app_expansion::push_bound_unless_loop(
                cx,
                env,
                &BoundedId::Generic {
                    id: g.id.clone(),
                    name: g.name.dupe(),
                    no_infer: g.no_infer,
                },
            ) else {
                return Ok(true);
            };
            contains_any_or_placeholder(
                cx,
                caller_env,
                &bound_env,
                trace,
                &g.bound,
                unwrap_generics,
                seen_safe_unions,
            )
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(true);
            }
            match FlowJs::try_eval_destructor(cx, env, trace, root, defer_use_t, id)? {
                TryEvalDestructor::Evaluated(evaluated, next_env) => contains_any_or_placeholder(
                    cx,
                    caller_env,
                    &next_env,
                    DepthTrace::rec_trace(trace),
                    &evaluated,
                    unwrap_generics,
                    seen_safe_unions,
                ),
                TryEvalDestructor::Cycle => Ok(caller_env.is_eval_active(id)),
                TryEvalDestructor::LimitExceeded | TryEvalDestructor::Failed => Ok(true),
            }
        }
        TypeInner::UnionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if seen_safe_unions.contains(&key) {
                return Ok(false);
            }
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(true);
            }
            for m in rep.members_iter() {
                if contains_any_or_placeholder(
                    cx,
                    caller_env,
                    env,
                    trace,
                    m,
                    unwrap_generics,
                    seen_safe_unions,
                )? {
                    return Ok(true);
                }
            }
            seen_safe_unions.insert(key);
            Ok(false)
        }
        _ => Ok(false),
    }
}

struct FlattenState {
    members: Vec<Type>,
    has_intersection: bool,
    unwrap_generics: bool,
    visited_intersections: HashSet<TypeByPtr>,
    seen_safe_unions: HashSet<TypeByPtr>,
}

impl FlattenState {
    fn new(unwrap_generics: bool) -> Self {
        Self {
            members: Vec::new(),
            has_intersection: false,
            unwrap_generics,
            visited_intersections: HashSet::new(),
            seen_safe_unions: HashSet::new(),
        }
    }
}

fn flatten_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    caller_env: &FlowJsEnv,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
    state: &mut FlattenState,
) -> Result<bool, JobError> {
    match t.deref() {
        TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _) => {
            match flow_js_utils::find_resolved_with_env(cx, env, t) {
                Some((resolved, next_env)) => flatten_intersection_members(
                    cx,
                    caller_env,
                    next_env.as_ref().unwrap_or(env),
                    trace,
                    &resolved,
                    state,
                ),
                None => Ok(!hits_caller_active_tvar(cx, caller_env, env, t)),
            }
        }
        TypeInner::GenericT(g) if state.unwrap_generics => {
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(false);
            }
            if !matches!(
                g.bound.deref(),
                TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _)
            ) && !flow_js_utils::is_recursive_inspection_target(&g.bound)
            {
                return flatten_intersection_members(cx, caller_env, env, trace, &g.bound, state);
            }
            let Some(bound_env) = instantiation_utils::type_app_expansion::push_bound_unless_loop(
                cx,
                env,
                &BoundedId::Generic {
                    id: g.id.clone(),
                    name: g.name.dupe(),
                    no_infer: g.no_infer,
                },
            ) else {
                return Ok(false);
            };
            flatten_intersection_members(cx, caller_env, &bound_env, trace, &g.bound, state)
        }
        TypeInner::NominalT { nominal_type, .. } => {
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            ) {
                return Ok(false);
            }
            let Some(inner) = flow_js_utils::visible_underlying_t(cx, nominal_type)
                .or(nominal_type.upper_t.as_ref())
            else {
                return Ok(true);
            };
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(false);
            }
            if !matches!(
                inner.deref(),
                TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _)
            ) && !flow_js_utils::is_recursive_inspection_target(inner)
            {
                return flatten_intersection_members(cx, caller_env, env, trace, inner, state);
            }
            let Some(bound_env) = instantiation_utils::type_app_expansion::push_bound_unless_loop(
                cx,
                env,
                &BoundedId::Nominal(nominal_type.dupe()),
            ) else {
                return Ok(false);
            };
            flatten_intersection_members(cx, caller_env, &bound_env, trace, inner, state)
        }
        TypeInner::EvalT {
            type_: root,
            defer_use_t,
            id,
        } => {
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(false);
            }
            match FlowJs::try_eval_destructor(cx, env, trace, root, defer_use_t, id)? {
                TryEvalDestructor::Evaluated(evaluated, next_env) => flatten_intersection_members(
                    cx,
                    caller_env,
                    &next_env,
                    DepthTrace::rec_trace(trace),
                    &evaluated,
                    state,
                ),
                TryEvalDestructor::Cycle
                | TryEvalDestructor::LimitExceeded
                | TryEvalDestructor::Failed => Ok(false),
            }
        }
        TypeInner::IntersectionT(_, rep) => {
            state.has_intersection = true;
            let key = TypeByPtr(t.dupe());
            if state.visited_intersections.contains(&key) {
                return Ok(true);
            }
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return Ok(false);
            }
            for member in rep.members_iter() {
                if !flatten_intersection_members(cx, caller_env, env, trace, member, state)? {
                    return Ok(false);
                }
            }
            state.visited_intersections.insert(key);
            Ok(true)
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(false),
        TypeInner::UnionT(_, _) => {
            if contains_any_or_placeholder(
                cx,
                caller_env,
                env,
                trace,
                t,
                state.unwrap_generics,
                &mut state.seen_safe_unions,
            )? {
                return Ok(false);
            }
            state.members.push(t.dupe());
            Ok(true)
        }
        _ => {
            state.members.push(t.dupe());
            Ok(true)
        }
    }
}

fn constraining_member_tags<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<Option<(Vec<TypeTagSet>, bool)>, JobError> {
    let mut state = FlattenState::new(false);
    if !flatten_intersection_members(cx, env, env, DepthTrace::dummy_trace(), t, &mut state)? {
        return Ok(None);
    }
    let mut tag_sets = Vec::new();
    let mut memo = TagMemo::default();
    for m in &state.members {
        if let Some(tags) =
            tag_of_t_rec(cx, env, DepthTrace::dummy_trace(), m, &mut memo)?.into_option()
        {
            tag_sets.push(tags);
        }
    }
    if tag_sets.is_empty() {
        return Ok(None);
    }
    if state.has_intersection {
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
    Ok(Some((tag_sets, state.has_intersection)))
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

fn collect_ground_leaves<'cx>(
    cx: &Context<'cx>,
    trace: DepthTrace,
    t: &Type,
    visited: &mut HashSet<TypeByPtr>,
    leaves: &mut Vec<Type>,
) -> bool {
    match t.deref() {
        TypeInner::UnionT(_, rep) => {
            let key = TypeByPtr(t.dupe());
            if !visited.insert(key) {
                return true;
            }
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                return false;
            }
            rep.members_iter()
                .all(|m| collect_ground_leaves(cx, trace, m, visited, leaves))
        }
        TypeInner::DefT(_, d)
            if matches!(
                d.deref(),
                DefTInner::SingletonStrT { .. }
                    | DefTInner::SingletonNumT { .. }
                    | DefTInner::SingletonBigIntT { .. }
                    | DefTInner::SingletonBoolT { .. }
            ) =>
        {
            leaves.push(t.dupe());
            true
        }
        _ => false,
    }
}

fn ground_leaves<'cx>(cx: &Context<'cx>, trace: DepthTrace, t: &Type) -> Option<Vec<Type>> {
    let mut visited = HashSet::new();
    let mut leaves = Vec::new();
    if collect_ground_leaves(cx, trace, t, &mut visited, &mut leaves) && !leaves.is_empty() {
        Some(leaves)
    } else {
        None
    }
}

fn expand_intersection_tags(tags: &mut TypeTagSet) {
    use type_tag::TypeTag;
    use type_tag::TypeTagInner;
    // `renders?` / `renders*` inhabit nullish, boolean, and iterable/array values.
    // Run before `ObjTag` expansion adds `RendersTag` via `non_nullish_tags()`.
    if tags.contains(&TypeTag(TypeTagInner::RendersTag)) {
        tags.insert(TypeTag(TypeTagInner::NullTag));
        tags.insert(TypeTag(TypeTagInner::VoidTag));
        tags.insert(TypeTag(TypeTagInner::BoolTag));
        tags.insert(TypeTag(TypeTagInner::ArrTag));
    }
    // A class can extend `Array` (e.g. `class MyArr extends Array<number>`).
    if tags.contains(&TypeTag(TypeTagInner::ClassInstanceTag)) {
        tags.insert(TypeTag(TypeTagInner::ArrTag));
    }
    if tags.contains(&TypeTag(TypeTagInner::ObjTag)) {
        tags.extend(non_nullish_tags());
    }
}

/// The tags a value in this conjunct can have. An inconclusive inspection doesn't
/// rule out any tag. A callable subclass can satisfy a function conjunct, too.
pub fn possible_intersection_tags(
    cx: &mut Context<'_>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<TypeTagSet, JobError> {
    use type_tag::TypeTag;
    use type_tag::TypeTagInner;
    let mut memo = TagMemo {
        expand_renders: true,
        ..TagMemo::default()
    };
    let Some(mut tags) =
        tag_of_t_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)?.into_option()
    else {
        let mut all = non_nullish_tags();
        all.insert(TypeTag(TypeTagInner::NullTag));
        all.insert(TypeTag(TypeTagInner::VoidTag));
        return Ok(all);
    };
    if tags.contains(&TypeTag(TypeTagInner::ClassInstanceTag)) {
        tags.insert(TypeTag(TypeTagInner::FunTag));
    }
    expand_intersection_tags(&mut tags);
    Ok(tags)
}

/// Whether `t1 & t2` is uninhabited (`empty`), accounting for nested intersections,
/// generic bounds, structural object branding on non-nullish types (`string & {__brand: 'Id'}`),
/// `Array` subclasses, and `renders` types.
pub fn intersection_types_disjoint<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t1: &Type,
    t2: &Type,
) -> Result<bool, JobError> {
    let mut s1 = FlattenState::new(true);
    let mut s2 = FlattenState::new(true);
    if !flatten_intersection_members(cx, env, env, trace, t1, &mut s1)?
        || !flatten_intersection_members(cx, env, env, trace, t2, &mut s2)?
    {
        return Ok(false);
    }
    let ground1: Vec<Vec<Type>> = s1
        .members
        .iter()
        .filter_map(|m| ground_leaves(cx, trace, m))
        .collect();
    if !ground1.is_empty() {
        let ground2: Vec<Vec<Type>> = s2
            .members
            .iter()
            .filter_map(|m| ground_leaves(cx, trace, m))
            .collect();
        if ground1.iter().any(|l1| {
            ground2.iter().any(|l2| {
                l1.iter()
                    .all(|a| l2.iter().all(|b| ground_types_differ(a, b)))
            })
        }) {
            return Ok(true);
        }
    }
    let mut memo = TagMemo {
        expand_renders: true,
        ..TagMemo::default()
    };
    let mut collect_expanded = |cx: &mut Context<'cx>,
                                members: &[Type]|
     -> Result<Vec<TypeTagSet>, JobError> {
        let mut out = Vec::new();
        for m in members {
            let Some(mut tags) = tag_of_t_rec(cx, env, trace, m, &mut memo)?.into_option() else {
                continue;
            };
            expand_intersection_tags(&mut tags);
            out.push(tags);
        }
        Ok(out)
    };
    let tags1 = collect_expanded(cx, &s1.members)?;
    let tags2 = collect_expanded(cx, &s2.members)?;
    Ok(tags1
        .iter()
        .any(|t1s| tags2.iter().any(|t2s| !intersection_tags_overlap(t1s, t2s))))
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
