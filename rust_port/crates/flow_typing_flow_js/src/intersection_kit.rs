/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Normalization of intersection annotations.
//!
//! An intersection annotation without free type params is wrapped in an `EvalT`
//! with `Destructor::NormalizeIntersection`; one over type params gets it from
//! `type_subst`, once an instantiation leaves none. Evaluating it replaces the
//! intersection with a single type when its concrete members allow it:
//!
//! - Scalars (`scalars`): `string & 'a'` is `'a'`, `number & number` is
//!   `number`, and `'a' & 'b'` or `string & number` is `empty`, by the
//!   disjointness checks shared with type guard refinement (`disjoint`).
//! - Objects and interfaces (`objects`): `{a: A, ...} & {b: B, ...}` is
//!   `{a: A, b: B, ...}`. A prop in several members gets the intersection of
//!   their types, itself normalized by a nested `EvalT`.
//!
//! Any other intersection evaluates to itself.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_typing_context::Context;
use flow_typing_errors::error_message::EInvalidExactObjectIntersectionData;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::tvar_visitors;
use flow_typing_flow_common::instantiation_utils::type_app_expansion;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::type_app_expansion::Bound;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util;

use crate::flow_js::FlowJs;

pub mod disjoint;
mod objects;
mod scalars;

/// Unsupported intersections retain their original representation. Exact Flow
/// objects forbid the properties they do not declare, so an intersection of
/// Flow types is invalid when one member requires a property that an exact
/// member lacks. It still normalizes to the merge of its members.
pub enum Normalization {
    Normalized(Type),
    Unchanged,
    InvalidExact(Type, Box<EInvalidExactObjectIntersectionData<ALoc>>),
}

/// Normalization shares one reason across members and nested properties.
pub struct Normalizer<'a> {
    env: &'a FlowJsEnv,
    reason: &'a Reason,
}

impl<'a> Normalizer<'a> {
    /// The environment supplies the equality rules used when combining members.
    pub fn new(env: &'a FlowJsEnv, reason: &'a Reason) -> Self {
        Self { env, reason }
    }

    /// `concretize` resolves one member to its concrete types: the constraint
    /// system in `eval_destructor`, annotation inference after sig merge.
    /// Nested intersections are flattened, so `A & (B & C)` normalizes like
    /// `A & B & C`.
    ///
    /// Returns `Unchanged` when the intersection should stay as written: a
    /// member does not concretize to exactly one type (e.g. a union or maybe),
    /// or the members are not all scalars or all supported objects.
    pub fn normalize<'cx, E>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        mut concretize: impl FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    ) -> Result<Normalization, E> {
        let TypeInner::IntersectionT(reason, rep) = t.deref() else {
            return Ok(Normalization::Unchanged);
        };
        let Some(members) = concretize_members(cx, self.env, reason, rep, |cx, member| {
            concretize(cx, self.reason, member)
        })?
        .and_then(|members| {
            members
                .into_iter()
                .map(|alternatives| <[Type; 1]>::try_from(alternatives).ok().map(|[t]| t))
                .collect::<Option<Vec<_>>>()
        }) else {
            return Ok(Normalization::Unchanged);
        };
        if let Some(t) = scalars::normalize(cx, self, &members) {
            return Ok(Normalization::Normalized(t));
        }
        objects::normalize(cx, self, &members, &mut concretize)
    }

    /// Computes the apparent structural type of an intersection `t` for subtyping or inference
    /// against an object or structural interface `target`, mirroring TypeScript's
    /// `getApparentType(source)` + merged structural comparison (`relater.go:3816, 3861`,
    /// `checker.go:21207-21564`, `inference.go:289-301`):
    ///
    /// - Flattens nested intersections and unwraps `GenericT` / bounded `NominalT` constraints
    ///   (`getBaseConstraintOfType`).
    /// - Drops `mixed` (`unknown`), which is the identity of intersection.
    /// - Reduces `empty` (`never`), `any`, and disjoint scalars (`scalars::normalize`).
    /// - Promotes primitives to boxed wrappers when `target` is TS-loose and accepts primitives,
    ///   and turns arrays/tuples into their builtin `Array`/`ReadonlyArray` instances.
    /// - Merges properties, indexers, and call/construct signatures across all object, interface,
    ///   class, and callable constituents into one structural type.
    pub fn normalize_apparent_for_subtyping<'cx>(
        &self,
        cx: &mut Context<'cx>,
        trace: Option<DepthTrace>,
        t: &Type,
        target: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let TypeInner::IntersectionT(_, rep) = t.deref() else {
            return Ok(None);
        };
        let (target_class_id, allow_class_members, promote_primitives, target_is_ts_loose) =
            match target.deref() {
                TypeInner::DefT(_, d) => match d.deref() {
                    DefTInner::ObjT(obj) => (
                        None,
                        obj.strictness_kind.is_typescript_loose(),
                        obj.strictness_kind.is_typescript_loose(),
                        obj.strictness_kind.is_typescript_loose(),
                    ),
                    DefTInner::InstanceT(inst)
                        if let InstanceKind::InterfaceKind {
                            reject_primitives, ..
                        } = inst.inst.inst_kind =>
                    {
                        let class_id =
                            (!inst.inst.type_args.is_empty()).then_some(&inst.inst.class_id);
                        (
                            class_id,
                            true,
                            !reject_primitives && inst.inst.strictness_kind.is_typescript_loose(),
                            inst.inst.strictness_kind.is_typescript_loose(),
                        )
                    }
                    _ => return Ok(None),
                },
                _ => return Ok(None),
            };

        let mut stack: Vec<Type> = rep.members_iter().duped().collect();
        stack.reverse();
        let mut seen: BTreeSet<Type> = BTreeSet::new();
        let mut apparent_members: Vec<Type> = Vec::new();
        let mut steps = 0;

        while let Some(member) = stack.pop() {
            steps += 1;
            if steps > 64 {
                return Ok(None);
            }
            if !seen.insert(member.dupe()) {
                continue;
            }
            let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                self.env,
                trace,
                self.reason,
                &member,
            )?;
            let [concrete] = concrete.as_slice() else {
                return Ok(None);
            };
            match concrete.deref() {
                TypeInner::IntersectionT(_, nested_rep) => {
                    let nested: Vec<Type> = nested_rep.members_iter().duped().collect();
                    for n in nested.into_iter().rev() {
                        stack.push(n);
                    }
                }
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                    stack.push(bound.dupe());
                }
                TypeInner::NominalT { nominal_type, .. } => {
                    if let Some(upper) = &nominal_type.upper_t {
                        stack.push(upper.dupe());
                    }
                }
                TypeInner::ThisInstanceT(data) => {
                    let fixed = flow_js_utils::fix_this_instance(
                        cx,
                        data.reason.dupe(),
                        data.reason.dupe(),
                        &data.instance,
                        data.is_this,
                        data.subst_name.dupe(),
                    );
                    stack.push(fixed);
                }
                TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::MixedT(_, _)) => {}
                TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT) => {
                    return Ok(Some(concrete.dupe()));
                }
                TypeInner::AnyT(_, _) => {
                    return Ok(Some(concrete.dupe()));
                }
                TypeInner::DefT(r, deref!(DefTInner::ArrT(arr))) => {
                    let (name, elem_t) = match arr.deref() {
                        ArrType::ArrayAT(deref!(ArrayATData { elem_t, .. })) => ("Array", elem_t),
                        ArrType::TupleAT(deref!(TupleATData { elem_t, .. }))
                        | ArrType::ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                            ("ReadonlyArray", elem_t)
                        }
                    };
                    let builtin = FlowJs::get_builtin_typeapp_with_env(
                        cx,
                        self.env,
                        r,
                        None,
                        name,
                        vec![elem_t.dupe()],
                    );
                    stack.push(builtin);
                }
                _ => apparent_members.push(concrete.dupe()),
            }
        }

        // Reduce scalars BEFORE promoting primitives to boxed builtins (matching `tsgo`:
        // `string & number = never`, `1 & 2 = never`).
        if apparent_members.len() > 1 {
            if let Some(scalar) = scalars::normalize(cx, self, &apparent_members) {
                return Ok(Some(scalar));
            }
        }

        if promote_primitives {
            for m in apparent_members.iter_mut() {
                let builtin_name = match m.deref() {
                    TypeInner::DefT(
                        _,
                        deref!(DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }),
                    ) => Some("Boolean"),
                    TypeInner::DefT(
                        _,
                        deref!(DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }),
                    ) => Some("Number"),
                    TypeInner::DefT(
                        _,
                        deref!(DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }),
                    ) => Some("BigInt"),
                    TypeInner::DefT(
                        _,
                        deref!(DefTInner::SymbolT | DefTInner::UniqueSymbolT(_)),
                    ) => Some("Symbol"),
                    TypeInner::DefT(
                        _,
                        deref!(DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }),
                    ) => Some("String"),
                    _ => None,
                };
                if let Some(name) = builtin_name {
                    let r = type_util::reason_of_t(m).dupe();
                    let builtin =
                        FlowJs::get_builtin_type_with_env(cx, self.env, None, &r, None, name)?;
                    *m = builtin;
                }
            }
        }

        match apparent_members.as_slice() {
            [] => Ok(None),
            [single] => Ok(Some(single.dupe())),
            _ => objects::normalize_apparent(
                cx,
                self,
                trace,
                &apparent_members,
                target_class_id,
                allow_class_members,
                target_is_ts_loose,
            ),
        }
    }

    /// The members of the union that the intersection `t` is: as in TypeScript, `&` distributes
    /// over `|`, so `X & (A | B)` is `X & A | X & B`. A member that concretizes to several types,
    /// such as a union or the keys of an object, makes the intersection such a union. Each of its
    /// members is normalized, and the `empty` ones are dropped: `keyof {a: A, b: B} & ('a' | 'c')`
    /// is `'a'`.
    ///
    /// Returns `None` when every member concretizes to exactly one type, as the intersection is then
    /// not a union.
    pub fn distribute<'cx, E>(
        &self,
        cx: &mut Context<'cx>,
        t: &Type,
        mut concretize: impl FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    ) -> Result<Option<Vec<Type>>, E> {
        let TypeInner::IntersectionT(reason, rep) = t.deref() else {
            return Ok(None);
        };
        let Some(members) = concretize_members(cx, self.env, reason, rep, |cx, member| {
            concretize(cx, self.reason, member)
        })?
        else {
            return Ok(None);
        };
        if members.iter().all(|alternatives| alternatives.len() == 1) {
            return Ok(None);
        }
        let mut members = members.into_iter();
        let mut union = members.next().unwrap_or_default();
        for alternatives in members {
            let mut next = Vec::new();
            for left in &union {
                for right in &alternatives {
                    let intersection = Type::new(TypeInner::IntersectionT(
                        reason.dupe(),
                        inter_rep::make(left.dupe(), right.dupe(), Rc::from([])),
                    ));
                    let t = match self.normalize(cx, &intersection, &mut concretize)? {
                        Normalization::Normalized(t) | Normalization::InvalidExact(t, _) => t,
                        Normalization::Unchanged => intersection,
                    };
                    match t.deref() {
                        TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT) => {
                        }
                        _ => next.push(t),
                    }
                }
            }
            union = next;
        }
        Ok(Some(union))
    }
}

#[derive(Clone, Dupe)]
struct InterRepByPtr(inter_rep::InterRep);

impl PartialEq for InterRepByPtr {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Eq for InterRepByPtr {}

impl std::hash::Hash for InterRepByPtr {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.ptr_id().hash(state);
    }
}

fn unwrap_annot(mut t: &Type) -> &Type {
    while let TypeInner::AnnotT(_, inner, _) = t.deref() {
        t = inner;
    }
    t
}

/// The concrete types of each member, with the members of a member that is an intersection in
/// its place. `None` when flattening the nested intersections loops.
fn concretize_members<'cx, E>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    root_reason: &Reason,
    root_rep: &inter_rep::InterRep,
    mut concretize: impl FnMut(&mut Context<'cx>, &Type) -> Result<Vec<Type>, E>,
) -> Result<Option<Vec<Vec<Type>>>, E> {
    enum Step {
        Member(Type, FlowJsEnv),
        Exit(InterRepByPtr, Option<ALoc>),
    }

    let limit = cx.type_expansion_recursion_limit();
    let mut active_ptrs = HashSet::new();
    let mut done_ptrs = HashSet::new();
    let mut active_locs: HashMap<ALoc, i32> = HashMap::new();
    let mut stack = Vec::new();
    let mut result = Vec::new();

    let root_key = InterRepByPtr(root_rep.dupe());
    let root_loc = root_reason.def_loc().dupe();
    active_ptrs.insert(root_key.dupe());
    active_locs.insert(root_loc.dupe(), 1);
    stack.push(Step::Exit(root_key, Some(root_loc)));
    let root_members: Vec<Type> = root_rep.members_iter().map(Dupe::dupe).collect();
    for member in root_members.into_iter().rev() {
        stack.push(Step::Member(member, env.dupe()));
    }

    while let Some(step) = stack.pop() {
        match step {
            Step::Exit(key, loc) => {
                active_ptrs.remove(&key);
                done_ptrs.insert(key);
                if let Some(loc) = loc
                    && let Some(count) = active_locs.get_mut(&loc)
                {
                    *count -= 1;
                    if *count == 0 {
                        active_locs.remove(&loc);
                    }
                }
            }
            Step::Member(member, step_env) => {
                let (next_env, guarded_type_app) = match unwrap_annot(&member).deref() {
                    TypeInner::TypeAppT(deref!(TypeAppTData { type_, targs, .. })) => {
                        let Some(next_env) = type_app_expansion::push_unless_loop(
                            cx,
                            &step_env,
                            Bound::Lower,
                            type_,
                            targs,
                        ) else {
                            return Ok(None);
                        };
                        (next_env, true)
                    }
                    _ => (step_env, false),
                };
                let concrete = concretize(cx, &member)?;
                let [concrete] = concrete.as_slice() else {
                    result.push(concrete);
                    continue;
                };
                match concrete.deref() {
                    TypeInner::IntersectionT(nested_reason, nested_rep) => {
                        let nested_key = InterRepByPtr(nested_rep.dupe());
                        if done_ptrs.contains(&nested_key) {
                            continue;
                        }
                        if active_ptrs.contains(&nested_key) {
                            return Ok(None);
                        }
                        let exit_loc = if guarded_type_app {
                            None
                        } else {
                            let nested_loc = nested_reason.def_loc().dupe();
                            let count = active_locs.get(&nested_loc).copied().unwrap_or(0);
                            if count >= limit {
                                return Ok(None);
                            }
                            active_locs.insert(nested_loc.dupe(), count + 1);
                            Some(nested_loc)
                        };
                        active_ptrs.insert(nested_key.dupe());
                        stack.push(Step::Exit(nested_key, exit_loc));
                        let nested_members: Vec<Type> =
                            nested_rep.members_iter().map(Dupe::dupe).collect();
                        for nested in nested_members.into_iter().rev() {
                            stack.push(Step::Member(nested, next_env.dupe()));
                        }
                    }
                    _ => result.push(vec![concrete.dupe()]),
                }
            }
        }
    }
    Ok(Some(result))
}

/// An intersection over type params gets no `EvalT`. It is marked with them instead, and
/// `type_subst` gives an instantiation of it the `EvalT`, with `check_exact: false`, once
/// none are left: `B<number>` for `type B<T> = A<T> & {...}` normalizes like
/// `A<number> & {...}`.
fn normalize_when_closed(intersection: Type, tparams: FlowOrdSet<SubstName>) -> Type {
    match intersection.deref() {
        TypeInner::IntersectionT(reason, rep) => Type::new(TypeInner::IntersectionT(
            reason.dupe(),
            rep.with_normalize_when_closed(tparams.iter().duped().collect()),
        )),
        _ => intersection,
    }
}

/// Signature merging defers evaluation until the imported members resolve.
/// `annotation_inference::elab_t` evaluates the `EvalT` on demand.
pub fn defer_annotation<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    intersection: Type,
    id: impl FnOnce(&mut Context<'cx>) -> eval::Id,
) -> Type {
    let tparams = type_subst::free_var_finder(cx, None, &intersection);
    if tparams.is_empty() {
        make_eval(reason, intersection, id(cx))
    } else {
        normalize_when_closed(intersection, tparams)
    }
}

/// Local annotations evaluate immediately, unless their members have placeholders: then the
/// `EvalT` is left for `eval_destructor`.
pub fn evaluate_annotation<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    intersection: Type,
    id: impl FnOnce(&mut Context<'cx>) -> eval::Id,
) -> Result<Type, FlowJsException> {
    let tparams = type_subst::free_var_finder(cx, None, &intersection);
    if !tparams.is_empty() {
        return Ok(normalize_when_closed(intersection, tparams));
    }
    let id = id(cx);
    if tvar_visitors::has_placeholders(cx, &intersection) {
        return Ok(make_eval(reason.dupe(), intersection, id));
    }
    FlowJs::mk_possibly_evaluated_destructor_for_annotations(
        cx,
        unknown_use(),
        reason,
        &intersection,
        &Destructor::NormalizeIntersection { check_exact: true },
        id,
    )
}

/// The type of a prop shared by several members. It is evaluated lazily, and
/// `flow_cache::eval::id` keys it on its operands, so normalizing `A & B` for
/// `type A = {next: A, ...}` and `type B = {next: B, ...}` gives an object
/// whose `next` is this same `EvalT` again rather than recursing forever.
///
/// `?L & ?R` becomes `?(L & R)`: as a member, a union concretizes to several types, which would
/// leave the whole intersection unnormalized.
fn make_recursive_eval<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    left: Type,
    right: Type,
) -> Type {
    if let Some(left) = type_util::non_maybe_members(&left)
        && let Some(right) = type_util::non_maybe_members(&right)
    {
        return type_util::maybe_t(
            None,
            reason.dupe(),
            make_recursive_eval(cx, reason, left, right),
        );
    }
    let intersection = Type::new(TypeInner::IntersectionT(
        reason.dupe(),
        inter_rep::make(left, right, Rc::from([])),
    ));
    let destructor = TypeDestructorT::new(TypeDestructorTInner(
        unknown_use(),
        reason.dupe(),
        Rc::new(Destructor::NormalizeIntersection { check_exact: false }),
    ));
    flow_cache::eval::id(cx, intersection, destructor)
}

fn make_eval(reason: Reason, intersection: Type, id: eval::Id) -> Type {
    Type::new(TypeInner::EvalT {
        type_: intersection,
        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
            unknown_use(),
            reason,
            Rc::new(Destructor::NormalizeIntersection { check_exact: true }),
        )),
        id,
    })
}
