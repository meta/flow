/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Port of type_filter.rs

use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::js_number::canonical_numeric_property_value;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_common::reason::mk_reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::instantiation_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js::flow_js::TryEvalDestructor;
use flow_typing_flow_js::template_literal_type;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::ArrayLengthOp;
use flow_typing_type::type_::BigIntLiteral;
use flow_typing_type::type_::BoundedId;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::EnumInfoInner;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::PlaceholderTData;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleView;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UnionEnum;
use flow_typing_type::type_::UnionEnumStar;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::null;
use flow_typing_type::type_::property;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::symbol_t;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_::void;
use flow_typing_type::type_util::is_falsy;
use flow_typing_type::type_util::reason_of_t;
use flow_utils_concurrency::job_error::JobError;

#[derive(Clone, Dupe)]
pub struct FilterResult {
    pub type_: Type,
    pub changed: bool,
}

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

#[derive(Default)]
struct FilterMemo {
    permanent: HashMap<TypeByPtr, FilterResult>,
    scoped: HashMap<TypeByPtr, FilterResult>,
    buckets: Vec<Vec<TypeByPtr>>,
    hit_cutoff: bool,
}

impl FilterMemo {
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

    fn get(&mut self, key: &TypeByPtr) -> Option<FilterResult> {
        if let Some(res) = self.permanent.get(key) {
            return Some(res.dupe());
        }
        if let Some(res) = self.scoped.get(key) {
            self.hit_cutoff = true;
            return Some(res.dupe());
        }
        None
    }

    fn store(&mut self, key: TypeByPtr, res: FilterResult, subtree_cutoff: bool) {
        if !subtree_cutoff {
            self.permanent.insert(key, res);
        } else if let Some(bucket) = self.buckets.last_mut() {
            self.scoped.insert(key.dupe(), res);
            bucket.push(key);
        }
    }
}

fn changed_result(type_: Type) -> FilterResult {
    FilterResult {
        type_,
        changed: true,
    }
}

pub fn unchanged_result(type_: Type) -> FilterResult {
    FilterResult {
        type_,
        changed: false,
    }
}

type FilterFn<'cx> = dyn Fn(
    &mut Context<'cx>,
    &FlowJsEnv,
    DepthTrace,
    Type,
    &mut FilterMemo,
) -> Result<FilterResult, JobError>;

/// Filters see the members of an optimized union and the bounds of opaque or stuck-conditional
/// types as they are, not concretized. Resolve through type variables, annotations, and type
/// destructors so nested evaluations (such as conditional branches inside a stuck conditional's
/// upper bound) are filtered.
fn resolved<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    mut trace: DepthTrace,
    t: &Type,
    memo: &mut FilterMemo,
) -> Result<(Type, Option<FlowJsEnv>, DepthTrace), JobError> {
    let Some((mut t, mut owned_env)) = flow_js_utils::find_resolved_with_env(cx, env, t) else {
        memo.hit_cutoff = true;
        return Ok((t.dupe(), None, trace));
    };
    while let TypeInner::EvalT {
        type_: root,
        defer_use_t,
        id,
    } = t.deref()
    {
        if trace.depth() >= cx.recursion_limit() as u32 {
            memo.hit_cutoff = true;
            break;
        }
        let cur_env = owned_env.as_ref().unwrap_or(env);
        match FlowJs::try_eval_destructor(cx, cur_env, trace, root, defer_use_t, id)? {
            TryEvalDestructor::Evaluated(evaluated, next_env) => {
                trace = DepthTrace::rec_trace(trace);
                match flow_js_utils::find_resolved_with_env(cx, &next_env, &evaluated) {
                    Some((resolved, resolved_env)) => {
                        owned_env = Some(resolved_env.unwrap_or(next_env));
                        t = resolved;
                    }
                    None => {
                        memo.hit_cutoff = true;
                        owned_env = Some(next_env);
                        t = evaluated;
                        break;
                    }
                }
            }
            TryEvalDestructor::Cycle | TryEvalDestructor::LimitExceeded => {
                memo.hit_cutoff = true;
                break;
            }
            TryEvalDestructor::Failed => break,
        }
    }
    Ok((t, owned_env, trace))
}

fn recurse_into_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    filter_fn: &FilterFn<'cx>,
    outer: &Type,
    r: Reason,
    ts: Vec<Type>,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    let key = TypeByPtr(outer.dupe());
    if let Some(cached) = memo.get(&key) {
        return Ok(cached);
    }
    let trace = DepthTrace::rec_trace(trace);
    if trace.depth() >= cx.recursion_limit() as u32 {
        memo.hit_cutoff = true;
        return Ok(unchanged_result(outer.dupe()));
    }
    let prev_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = false;
    let mut new_ts = Vec::new();
    let mut changed_acc = false;
    for t in ts {
        let (t, member_env, member_trace) = resolved(cx, env, trace, &t, memo)?;
        let FilterResult { type_, changed } = match member_env {
            Some(ref next_env) => {
                memo.push_level();
                let res = filter_fn(cx, next_env, member_trace, t, memo);
                memo.pop_level();
                res?
            }
            None => filter_fn(cx, env, member_trace, t, memo)?,
        };
        changed_acc = changed_acc || changed;
        if !matches!(type_.deref(), TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT)) {
            new_ts.push(type_);
        }
    }
    let res = match new_ts.len() {
        0 => FilterResult {
            type_: Type::new(TypeInner::DefT(r, DefT::new(DefTInner::EmptyT))),
            changed: changed_acc,
        },
        1 => FilterResult {
            type_: new_ts.pop().unwrap(),
            changed: changed_acc,
        },
        _ => {
            let mut new_ts = new_ts.into_iter();
            let t0 = new_ts.next().unwrap();
            let t1 = new_ts.next().unwrap();
            FilterResult {
                type_: Type::new(TypeInner::UnionT(
                    r,
                    union_rep::make(None, UnionKind::UnknownKind, t0, t1, new_ts.collect()),
                )),
                changed: changed_acc,
            }
        }
    };
    let sub_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = prev_cutoff || sub_cutoff;
    memo.store(key, res.dupe(), sub_cutoff);
    Ok(res)
}

fn recurse_into_intersection<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    filter_fn: &FilterFn<'cx>,
    outer: &Type,
    r: Reason,
    ts: Vec<Type>,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    let key = TypeByPtr(outer.dupe());
    if let Some(cached) = memo.get(&key) {
        return Ok(cached);
    }
    let trace = DepthTrace::rec_trace(trace);
    if trace.depth() >= cx.recursion_limit() as u32 {
        memo.hit_cutoff = true;
        return Ok(unchanged_result(outer.dupe()));
    }
    let prev_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = false;
    let mut result = Vec::new();
    let mut changed_acc = false;
    for t in ts {
        let (t, member_env, member_trace) = resolved(cx, env, trace, &t, memo)?;
        let FilterResult { type_, changed } = match member_env {
            Some(ref next_env) => {
                memo.push_level();
                let res = filter_fn(cx, next_env, member_trace, t, memo);
                memo.pop_level();
                res?
            }
            None => filter_fn(cx, env, member_trace, t, memo)?,
        };
        changed_acc = changed_acc || changed;
        if matches!(type_.deref(), TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT)) {
            result.clear();
            break;
        }
        result.push(type_);
    }
    let res = match result.len() {
        0 => FilterResult {
            type_: Type::new(TypeInner::DefT(r, DefT::new(DefTInner::EmptyT))),
            changed: changed_acc,
        },
        1 => FilterResult {
            type_: result.pop().unwrap(),
            changed: changed_acc,
        },
        _ => {
            let mut result = result.into_iter();
            let t0 = result.next().unwrap();
            let t1 = result.next().unwrap();
            FilterResult {
                type_: Type::new(TypeInner::IntersectionT(
                    r,
                    inter_rep::make(t0, t1, result.collect()),
                )),
                changed: changed_acc,
            }
        }
    };
    let sub_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = prev_cutoff || sub_cutoff;
    memo.store(key, res.dupe(), sub_cutoff);
    Ok(res)
}

fn filter_opaque<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    filter_fn: &FilterFn<'cx>,
    t: &Type,
    reason: Reason,
    nominal_type: &Rc<NominalType>,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    if matches!(
        nominal_type.nominal_id,
        nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
    ) {
        return Ok(unchanged_result(t.dupe()));
    }
    let key = TypeByPtr(t.dupe());
    if let Some(cached) = memo.get(&key) {
        return Ok(cached);
    }
    let trace = DepthTrace::rec_trace(trace);
    if trace.depth() >= cx.recursion_limit() as u32 {
        memo.hit_cutoff = true;
        return Ok(unchanged_result(t.dupe()));
    }
    let prev_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = false;
    let filter_inner = |cx: &mut Context<'cx>,
                        inner: Type,
                        skip_bound_guard: bool,
                        memo: &mut FilterMemo|
     -> Result<Option<FilterResult>, JobError> {
        if skip_bound_guard
            || (!matches!(
                inner.deref(),
                TypeInner::OpenT(_) | TypeInner::AnnotT(_, _, _)
            ) && !flow_js_utils::is_recursive_inspection_target(&inner))
        {
            return filter_fn(cx, env, trace, inner, memo).map(Some);
        }
        let bounded_id = BoundedId::Nominal(nominal_type.dupe());
        if env.is_exact_bound_active(&bounded_id) {
            memo.hit_cutoff = true;
            return Ok(None);
        }
        let Some(bound_env) =
            instantiation_utils::type_app_expansion::push_bound_unless_loop(cx, env, &bounded_id)
        else {
            memo.hit_cutoff = true;
            return Ok(None);
        };
        memo.push_level();
        let res = (|| {
            let (inner, inner_env, inner_trace) = resolved(cx, &bound_env, trace, &inner, memo)?;
            filter_fn(
                cx,
                inner_env.as_ref().unwrap_or(&bound_env),
                inner_trace,
                inner,
                memo,
            )
            .map(Some)
        })();
        memo.pop_level();
        res
    };
    let res = match (
        flow_js_utils::visible_underlying_t(cx, nominal_type).duped(),
        &nominal_type.underlying_t,
    ) {
        (Some(inner), nominal::UnderlyingT::OpaqueWithLocal { .. }) => {
            match filter_inner(cx, inner, false, memo)? {
                None => unchanged_result(t.dupe()),
                Some(FilterResult { type_, changed }) => match type_.deref() {
                    TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT) => changed_result(
                        Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::EmptyT))),
                    ),
                    _ => FilterResult {
                        type_: Type::new(TypeInner::NominalT {
                            reason,
                            nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                                underlying_t: nominal::UnderlyingT::OpaqueWithLocal { t: type_ },
                                ..NominalTypeInner::clone(&**nominal_type)
                            })),
                        }),
                        changed,
                    },
                },
            }
        }
        (
            Some(inner),
            nominal::UnderlyingT::CustomError(
                deref!(nominal::CustomErrorData {
                    custom_error_loc,
                    ..
                }),
            ),
        ) => match filter_inner(cx, inner, false, memo)? {
            None => unchanged_result(t.dupe()),
            Some(FilterResult { type_, changed }) => match type_.deref() {
                TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT) => changed_result(
                    Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::EmptyT))),
                ),
                _ => FilterResult {
                    type_: Type::new(TypeInner::NominalT {
                        reason,
                        nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                            underlying_t: nominal::UnderlyingT::CustomError(Box::new(
                                nominal::CustomErrorData {
                                    custom_error_loc: custom_error_loc.dupe(),
                                    t: type_,
                                },
                            )),
                            ..NominalTypeInner::clone(&**nominal_type)
                        })),
                    }),
                    changed,
                },
            },
        },
        _ => {
            let (upper_t, is_default_mixed) = match nominal_type.upper_t.clone() {
                Some(upper_t) => (upper_t, false),
                None => (mixed_t::make(reason.dupe()), true),
            };
            match filter_inner(cx, upper_t, is_default_mixed, memo)? {
                None => unchanged_result(t.dupe()),
                Some(FilterResult { type_, changed }) => match type_.deref() {
                    TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT) => changed_result(
                        Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::EmptyT))),
                    ),
                    _ => FilterResult {
                        type_: Type::new(TypeInner::NominalT {
                            reason,
                            nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                                upper_t: Some(type_),
                                ..NominalTypeInner::clone(&**nominal_type)
                            })),
                        }),
                        changed,
                    },
                },
            }
        }
    };
    let sub_cutoff = memo.hit_cutoff;
    memo.hit_cutoff = prev_cutoff || sub_cutoff;
    memo.store(key, res.dupe(), sub_cutoff);
    Ok(res)
}

fn try_map_poly<E>(
    f: &mut dyn FnMut(Type) -> Result<FilterResult, E>,
    t: Type,
) -> Result<FilterResult, E> {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::PolyT(
                deref!(PolyTData {
                    kind: poly_kind,
                    tparams_loc,
                    tparams,
                    t_out,
                    id,
                    strictness_kind,
                }),
            ) => {
                let FilterResult { type_, changed } = f(t_out.dupe())?;
                Ok(match type_.deref() {
                    TypeInner::DefT(_, d2) if matches!(&**d2, DefTInner::EmptyT) => {
                        changed_result(type_)
                    }
                    _ => FilterResult {
                        type_: Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                kind: *poly_kind,
                                tparams_loc: tparams_loc.dupe(),
                                tparams: tparams.dupe(),
                                t_out: type_,
                                id: id.dupe(),
                                strictness_kind: *strictness_kind,
                            }))),
                        )),
                        changed,
                    },
                })
            }
            _ => Ok(unchanged_result(t)),
        },
        _ => Ok(unchanged_result(t)),
    }
}

fn map_poly(f: &mut dyn FnMut(Type) -> FilterResult, t: Type) -> FilterResult {
    let Ok(res) = try_map_poly(&mut |t| Ok::<_, std::convert::Infallible>(f(t)), t);
    res
}

pub fn empty(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn truthy<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    truthy_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn truthy_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    if is_falsy(&t) {
        return Ok(changed_result(empty_t::why(reason_of_t(&t).dupe())));
    }
    match t.deref() {
        // unknown things become truthy
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &truthy_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::BoolGeneralT => changed_result(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::SingletonBoolT {
                    from_annot: false,
                    value: true,
                }),
            ))),
            DefTInner::StrGeneralT(Literal::AnyLiteral) => changed_result(Type::new(
                TypeInner::DefT(r.dupe(), DefT::new(DefTInner::StrGeneralT(Literal::Truthy))),
            )),
            DefTInner::NumGeneralT(Literal::AnyLiteral) => changed_result(Type::new(
                TypeInner::DefT(r.dupe(), DefT::new(DefTInner::NumGeneralT(Literal::Truthy))),
            )),
            DefTInner::MixedT(_, source) => changed_result(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::MixedT(MixedFlavor::MixedTruthy, *source)),
            ))),
            _ => unchanged_result(t),
        }),
        // an intersection passes through iff all of its members pass through
        TypeInner::IntersectionT(r, rep) => recurse_into_intersection(
            cx,
            env,
            trace,
            &truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        _ => Ok(unchanged_result(t)),
    }
}

// A TypeScript `{length: number}` can include `''`, but a `Node` requires
// properties none of the primitive wrappers provide. Check names, not the
// assignability of property types that may still contain type parameters.
fn excludes_falsy_wrappers<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    d: &DefTInner,
) -> Result<bool, FlowJsException> {
    let trace = Some(DepthTrace::dummy_trace());
    let inspect = |cx: &mut Context<'cx>, r: &Reason, t: &Type| {
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, trace, r, t)
    };
    let (props, callable, constructible) = match d {
        DefTInner::ObjT(obj) => (vec![obj.props_tmap.dupe()], obj.call_t.is_some(), false),
        DefTInner::InstanceT(inst) => (
            flow_js_utils::key_sources_of_instance_t(cx, inspect, inst)?.0,
            inst.inst.inst_call_t.is_some(),
            inst.inst.inst_construct_t.is_some(),
        ),
        _ => return Ok(false),
    };
    for name in ["String", "Number", "Boolean", "BigInt"] {
        if cx.builtin_type_opt(name).is_none() {
            return Ok(false);
        }
        let wrapper = FlowJs::get_builtin_type_with_env(cx, env, trace, reason, None, name)?;
        let types = inspect(cx, reason, &wrapper)?;
        let [t] = types.as_slice() else {
            return Ok(false);
        };
        let TypeInner::DefT(_, deref!(DefTInner::InstanceT(inst))) = t.deref() else {
            return Ok(false);
        };
        if !matches!(
            inst.super_.deref(),
            TypeInner::ObjProtoT(_) | TypeInner::NullProtoT(_)
        ) || inst.inst.inst_dicts.iter().any(|dict| {
            !matches!(
                dict.key.deref(),
                TypeInner::DefT(_, deref!(DefTInner::NumGeneralT(_)))
            )
        }) {
            return Ok(false);
        }
        if (callable && inst.inst.inst_call_t.is_none())
            || (constructible && inst.inst.inst_construct_t.is_none())
        {
            continue;
        }
        let missing = props.iter().any(|id| {
            cx.find_props(id.dupe()).iter().any(|(key, p)| {
                !property::is_optional(p)
                    && key.as_str_opt().is_some_and(|s| {
                        s != "constructor" && canonical_numeric_property_value(s).is_none()
                    })
                    && !flow_js_utils::is_object_prototype_method(key)
                    && cx.get_prop(inst.inst.own_props.dupe(), key).is_none()
                    && cx.get_prop(inst.inst.proto_props.dupe(), key).is_none()
            })
        });
        if !missing {
            return Ok(false);
        }
    }
    Ok(true)
}

// Both callers have already ruled out the falsy singletons with `is_falsy`.
fn truthy_after_falsy_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    d: &DefTInner,
) -> Result<bool, JobError> {
    Ok(match d {
        DefTInner::ObjT(_) | DefTInner::InstanceT(_) => {
            if !flow_js_utils::accepts_primitive_wrapper(d) {
                return Ok(true);
            }
            // This is an optional proof, not a constraint on the surrounding branch.
            // A failed or incomplete inspection cannot establish truthiness.
            let probe = cx.with_suppressed_errors(|cx| {
                let errors = cx.error_version();
                let excluded = excludes_falsy_wrappers(cx, &env.without_speculation(), reason, d)?;
                Ok(excluded && cx.error_version() == errors)
            });
            match probe {
                Err(FlowJsException::LimitExceeded) => false,
                result => flow_js_utils::flow_js_result_to_job_error(result)?,
            }
        }
        DefTInner::SingletonBoolT { .. }
        | DefTInner::SingletonStrT { .. }
        | DefTInner::NumericStrKeyT(_)
        | DefTInner::StrGeneralT(Literal::Truthy)
        | DefTInner::ArrT(_)
        | DefTInner::ClassT(_)
        | DefTInner::EnumObjectT { .. }
        | DefTInner::FunT(_, _)
        | DefTInner::ReactAbstractComponentT(_)
        | DefTInner::SingletonNumT { .. }
        | DefTInner::NumGeneralT(Literal::Truthy)
        | DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => true,
        DefTInner::EnumValueT(ev) => {
            let repr = match &***ev {
                EnumInfoInner::ConcreteEnum(info) => &info.representation_t,
                EnumInfoInner::AbstractEnum { representation_t } => representation_t,
            };
            matches!(repr.deref(), TypeInner::DefT(_, d) if matches!(d.deref(),
                DefTInner::SingletonBoolT { .. }
                | DefTInner::StrGeneralT(Literal::Truthy)
                | DefTInner::NumGeneralT(Literal::Truthy)
                | DefTInner::BigIntGeneralT(Literal::Truthy)
            ))
        }
        _ => false,
    })
}

/// Whether an operator's concrete operand can be truthy and whether it can be falsy.
/// A union permits either member's outcomes; an intersection requires all members to
/// permit an outcome. Its members have already been concretized together.
pub(super) fn concrete_truthiness<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Result<(bool, bool), JobError> {
    fn visit<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
        memo: &mut HashMap<TypeByPtr, (bool, bool)>,
    ) -> Result<(bool, bool), JobError> {
        let key = TypeByPtr(t.dupe());
        if let Some(result) = memo.get(&key) {
            return Ok(*result);
        }
        let result = match t.deref() {
            TypeInner::UnionT(_, rep) => {
                rep.members_iter()
                    .try_fold((false, false), |(a, b), member| {
                        let (truthy, falsy) = visit(cx, env, member, memo)?;
                        Ok::<_, JobError>((a || truthy, b || falsy))
                    })?
            }
            TypeInner::IntersectionT(_, rep) => {
                rep.members_iter()
                    .try_fold((true, true), |(a, b), member| {
                        let (truthy, falsy) = visit(cx, env, member, memo)?;
                        Ok::<_, JobError>((a && truthy, b && falsy))
                    })?
            }
            // TypeScript's void can stand for an arbitrary ignored return value.
            TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::TsVoidT) => (true, true),
            _ if is_falsy(t) => (false, true),
            TypeInner::DefT(_, d) => match d.deref() {
                DefTInner::EmptyT => (false, false),
                DefTInner::SingletonBigIntT {
                    value: BigIntLiteral(Some(n), _),
                    ..
                } => (*n != 0, *n == 0),
                DefTInner::BigIntGeneralT(Literal::Truthy)
                | DefTInner::MixedT(MixedFlavor::MixedFunction, _)
                | DefTInner::SymbolT
                | DefTInner::UniqueSymbolT(_) => (true, false),
                d => (true, !truthy_after_falsy_check(cx, env, reason_of_t(t), d)?),
            },
            TypeInner::ThisInstanceT(_) | TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_) => {
                (true, false)
            }
            _ => (true, true),
        };
        if matches!(
            t.deref(),
            TypeInner::UnionT(..) | TypeInner::IntersectionT(..)
        ) {
            memo.insert(key, result);
        }
        Ok(result)
    }
    visit(cx, env, t, &mut HashMap::new())
}

pub fn not_truthy<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    not_truthy_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn not_truthy_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    if is_falsy(&t) {
        // falsy things pass through
        return Ok(unchanged_result(t));
    }
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => {
            let trace = DepthTrace::rec_trace(trace);
            if trace.depth() >= cx.recursion_limit() as u32 {
                memo.hit_cutoff = true;
                return Ok(unchanged_result(t));
            }
            try_map_poly(&mut |t| not_truthy_rec(cx, env, trace, t, memo), t)
        }
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &not_truthy_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::AnyT(r, _)
        | TypeInner::PlaceholderT(deref!(PlaceholderTData { reason: r, .. })) => {
            Ok(changed_result(empty_t::why(r.dupe())))
        }
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &not_truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        // truthy things get removed
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            d if truthy_after_falsy_check(cx, env, r, d)? => changed_result(empty_t::why(r.dupe())),
            // unknown boolies become falsy
            DefTInner::BoolGeneralT => changed_result(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::SingletonBoolT {
                    value: false,
                    from_annot: true,
                }),
            ))),
            DefTInner::StrGeneralT(Literal::AnyLiteral) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: true,
                        value: "".into(),
                    }),
                )))
            }
            DefTInner::NumGeneralT(Literal::AnyLiteral) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::SingletonNumT {
                        from_annot: true,
                        value: NumberLiteral(0.0, "0".into()),
                    }),
                )))
            }
            _ => unchanged_result(t),
        }),
        TypeInner::ThisInstanceT(deref!(ThisInstanceTData { reason, .. })) => {
            Ok(changed_result(empty_t::why(reason.dupe())))
        }
        // an intersection passes through iff all of its members pass through
        TypeInner::IntersectionT(r, rep) => recurse_into_intersection(
            cx,
            env,
            trace,
            &not_truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        // things that don't track truthiness pass through
        _ => Ok(unchanged_result(t)),
    }
}

pub fn maybe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    maybe_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn maybe_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &maybe_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &maybe_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedEverything, _) => {
                changed_result(Type::new(TypeInner::UnionT(
                    r.dupe(),
                    union_rep::make(
                        None,
                        UnionKind::UnknownKind,
                        null::why(r.dupe()),
                        void::why(r.dupe()),
                        Rc::from([]),
                    ),
                )))
            }
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(empty_t::why(r.dupe()))
            }
            DefTInner::MixedT(MixedFlavor::MixedNonMaybe, _) => {
                changed_result(empty_t::why(r.dupe()))
            }
            DefTInner::MixedT(MixedFlavor::MixedNonVoid, _) => changed_result(null::why(r.dupe())),
            DefTInner::MixedT(MixedFlavor::MixedNonNull, _) => changed_result(void::why(r.dupe())),
            DefTInner::NullT(_) => unchanged_result(t),
            DefTInner::VoidT(_) | DefTInner::TsVoidT => unchanged_result(t),
            _ => changed_result(empty_t::why(r.dupe())),
        }),
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(unchanged_result(t)),
        _ => Ok(changed_result(empty_t::why(reason_of_t(&t).dupe()))),
    }
}

pub fn not_maybe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    not_maybe_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn not_maybe_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &not_maybe_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &not_maybe_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::NullT(_) | DefTInner::VoidT(_) | DefTInner::TsVoidT => {
                changed_result(empty_t::why(r.dupe()))
            }
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => unchanged_result(t),
            DefTInner::MixedT(MixedFlavor::MixedNonMaybe, _) => unchanged_result(t),
            DefTInner::MixedT(
                MixedFlavor::MixedEverything
                | MixedFlavor::MixedNonVoid
                | MixedFlavor::MixedNonNull,
                source,
            ) => changed_result(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
            ))),
            _ => unchanged_result(t),
        }),
        _ => Ok(unchanged_result(t)),
    }
}

pub fn null_filter<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    null_filter_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn null_filter_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &null_filter_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::NullT(_) => unchanged_result(t),
            DefTInner::MixedT(MixedFlavor::MixedEverything, _)
            | DefTInner::MixedT(MixedFlavor::MixedNonVoid, _) => {
                changed_result(null::why(r.dupe()))
            }
            _ => changed_result(empty_t::why(r.dupe())),
        }),
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(changed_result(t)),
        _ => Ok(changed_result(empty_t::why(reason_of_t(&t).dupe()))),
    }
}

pub fn not_null<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    not_null_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn not_null_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &not_null_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &not_null_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::NullT(_) => changed_result(empty_t::why(r.dupe())),
            DefTInner::MixedT(MixedFlavor::MixedEverything, source) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonNull, *source)),
                )))
            }
            DefTInner::MixedT(MixedFlavor::MixedNonVoid, source) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
                )))
            }
            _ => unchanged_result(t),
        }),
        _ => Ok(unchanged_result(t)),
    }
}

pub fn undefined<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    undefined_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn undefined_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &undefined_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::VoidT(_) | DefTInner::TsVoidT) => {
            Ok(unchanged_result(t))
        }
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedEverything, _)
            | DefTInner::MixedT(MixedFlavor::MixedNonNull, _) => {
                changed_result(void::why(r.dupe()))
            }
            _ => changed_result(empty_t::why(r.dupe())),
        }),
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Ok(unchanged_result(t)),
        _ => Ok(changed_result(empty_t::why(reason_of_t(&t).dupe()))),
    }
}

pub fn not_undefined<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    let mut memo = FilterMemo::default();
    not_undefined_rec(cx, env, DepthTrace::dummy_trace(), t, &mut memo)
}

fn not_undefined_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: Type,
    memo: &mut FilterMemo,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            env,
            trace,
            &not_undefined_rec,
            &t,
            reason.dupe(),
            nominal_type,
            memo,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            env,
            trace,
            &not_undefined_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
            memo,
        ),
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::VoidT(_) | DefTInner::TsVoidT => changed_result(empty_t::why(r.dupe())),
            DefTInner::MixedT(MixedFlavor::MixedEverything, source) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonVoid, *source)),
                )))
            }
            DefTInner::MixedT(MixedFlavor::MixedNonNull, source) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
                )))
            }
            _ => unchanged_result(t),
        }),
        _ => Ok(unchanged_result(t)),
    }
}

pub fn string_literal(expected_loc: ALoc, expected: FlowSmolStr, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::SingletonStrT { from_annot, value } => {
                if *value == expected {
                    unchanged_result(t)
                } else {
                    changed_result(Type::new(TypeInner::DefT(
                        mk_reason(None, expected_loc),
                        DefT::new(DefTInner::SingletonStrT {
                            from_annot: *from_annot,
                            value: expected,
                        }),
                    )))
                }
            }
            DefTInner::StrGeneralT(Literal::Truthy) if expected.as_str() != "" => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            DefTInner::StrGeneralT(Literal::AnyLiteral) | DefTInner::MixedT(_, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        TypeInner::TemplateLiteralT { quasis, types, .. } => {
            // `x === 'lit'` keeps the literal when it matches the template
            // shape, and empties only on certain mismatch. Placeholders that
            // cannot be decided match conservatively.
            let (quasis, types) = template_literal_type::fold_concrete_placeholders(quasis, types);
            match template_literal_type::match_string_against_template(
                expected.as_str(),
                &quasis,
                &types,
            ) {
                template_literal_type::MatchResult::Match(_) => {
                    changed_result(Type::new(TypeInner::DefT(
                        reason_of_t(&t).dupe().replace_desc_new(None),
                        DefT::new(DefTInner::SingletonStrT {
                            from_annot: false,
                            value: expected,
                        }),
                    )))
                }
                template_literal_type::MatchResult::Mismatch => {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
                // Malformed templates cannot occur; leave them alone rather
                // than inventing an empty.
                template_literal_type::MatchResult::InvariantViolation => unchanged_result(t),
            }
        }
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_string_literal(expected: FlowSmolStr, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonStrT { value, .. } if *value == expected => {
                changed_result(empty_t::why(r.dupe()))
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn number_literal(expected_loc: ALoc, expected: NumberLiteral, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::SingletonNumT { from_annot, value } => {
                if value.1 == expected.1 {
                    unchanged_result(t)
                } else {
                    changed_result(Type::new(TypeInner::DefT(
                        mk_reason(None, expected_loc),
                        DefT::new(DefTInner::SingletonNumT {
                            from_annot: *from_annot,
                            value: expected,
                        }),
                    )))
                }
            }
            DefTInner::NumGeneralT(Literal::Truthy) if expected.1.as_str() != "0" => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonNumT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            DefTInner::NumGeneralT(Literal::AnyLiteral) | DefTInner::MixedT(_, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonNumT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_number_literal(expected: NumberLiteral, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonNumT { value, .. } if value.1 == expected.1 => {
                changed_result(empty_t::why(r.dupe()))
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn bigint_literal(expected_loc: ALoc, expected: BigIntLiteral, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::SingletonBigIntT { from_annot, value } => {
                if value.1 == expected.1 {
                    unchanged_result(t)
                } else {
                    changed_result(Type::new(TypeInner::DefT(
                        mk_reason(None, expected_loc),
                        DefT::new(DefTInner::SingletonBigIntT {
                            from_annot: *from_annot,
                            value: expected,
                        }),
                    )))
                }
            }
            DefTInner::BigIntGeneralT(Literal::Truthy) if expected.1.as_str() != "0n" => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonBigIntT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            DefTInner::BigIntGeneralT(Literal::AnyLiteral) | DefTInner::MixedT(_, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    reason_of_t(&t).dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonBigIntT {
                        from_annot: false,
                        value: expected,
                    }),
                )))
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_bigint_literal(expected: BigIntLiteral, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonBigIntT { value, .. } if value.1 == expected.1 => {
                changed_result(empty_t::why(r.dupe()))
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn true_(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonBoolT {
                from_annot,
                value: true,
            } => unchanged_result(Type::new(TypeInner::DefT(
                r.dupe().replace_desc_new(None),
                DefT::new(DefTInner::SingletonBoolT {
                    from_annot: *from_annot,
                    value: true,
                }),
            ))),
            DefTInner::BoolGeneralT | DefTInner::MixedT(_, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonBoolT {
                        from_annot: false,
                        value: true,
                    }),
                )))
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_true(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonBoolT { value: true, .. } => changed_result(empty_t::why(r.dupe())),
            DefTInner::BoolGeneralT => changed_result(Type::new(TypeInner::DefT(
                r.dupe().replace_desc_new(None),
                DefT::new(DefTInner::SingletonBoolT {
                    from_annot: false,
                    value: false,
                }),
            ))),
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn false_(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonBoolT {
                from_annot,
                value: false,
            } => unchanged_result(Type::new(TypeInner::DefT(
                r.dupe().replace_desc_new(None),
                DefT::new(DefTInner::SingletonBoolT {
                    from_annot: *from_annot,
                    value: false,
                }),
            ))),
            DefTInner::BoolGeneralT | DefTInner::MixedT(_, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonBoolT {
                        from_annot: false,
                        value: false,
                    }),
                )))
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_false(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::SingletonBoolT { value: false, .. } => {
                changed_result(empty_t::why(r.dupe()))
            }
            DefTInner::BoolGeneralT => changed_result(Type::new(TypeInner::DefT(
                r.dupe().replace_desc_new(None),
                DefT::new(DefTInner::SingletonBoolT {
                    from_annot: false,
                    value: true,
                }),
            ))),
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn boolean(loc: ALoc, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::SingletonBoolT {
                        from_annot: false,
                        value: true,
                    }),
                )))
            }
            DefTInner::MixedT(_, _) => changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::BoolGeneralT),
            ))),
            DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => unchanged_result(t),
            DefTInner::EnumValueT(ev) => {
                let is_bool_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_bool_enum {
                    unchanged_result(t)
                } else {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => changed_result(Type::new(
            TypeInner::DefT(mk_reason(None, loc), DefT::new(DefTInner::BoolGeneralT)),
        )),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_boolean(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            DefTInner::EnumValueT(ev) => {
                let is_bool_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_bool_enum {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                } else {
                    unchanged_result(t)
                }
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn string(loc: ALoc, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::StrGeneralT(Literal::Truthy)),
                )))
            }
            DefTInner::MixedT(_, _) => changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::StrGeneralT(Literal::AnyLiteral)),
            ))),
            DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. } => unchanged_result(t),
            DefTInner::EnumValueT(ev) => {
                let is_str_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_str_enum {
                    unchanged_result(t)
                } else {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. } => {
            unchanged_result(t)
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::StrGeneralT(Literal::AnyLiteral)),
            )))
        }
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_string(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. } => {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. } => {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            DefTInner::EnumValueT(ev) => {
                let is_str_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_str_enum {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                } else {
                    unchanged_result(t)
                }
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn symbol(loc: ALoc, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d)
            if matches!(&**d, DefTInner::SymbolT | DefTInner::UniqueSymbolT(_)) =>
        {
            unchanged_result(t)
        }
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::MixedT(_, _)) => {
            changed_result(symbol_t::why(mk_reason(None, loc)))
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(symbol_t::why(mk_reason(None, loc)))
        }
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_symbol(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d)
            if matches!(&**d, DefTInner::SymbolT | DefTInner::UniqueSymbolT(_)) =>
        {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        _ => unchanged_result(t),
    }
}

pub fn number(loc: ALoc, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::NumGeneralT(Literal::Truthy)),
                )))
            }
            DefTInner::MixedT(_, _) => changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::NumGeneralT(Literal::AnyLiteral)),
            ))),
            DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. } => unchanged_result(t),
            DefTInner::EnumValueT(ev) => {
                let is_num_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_num_enum {
                    unchanged_result(t)
                } else {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::NumGeneralT(Literal::AnyLiteral)),
            )))
        }
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_number(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. } => {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            DefTInner::EnumValueT(ev) => {
                let is_num_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_num_enum {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                } else {
                    unchanged_result(t)
                }
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn bigint(loc: ALoc, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe().replace_desc_new(None),
                    DefT::new(DefTInner::BigIntGeneralT(Literal::Truthy)),
                )))
            }
            DefTInner::MixedT(_, _) => changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::BigIntGeneralT(Literal::AnyLiteral)),
            ))),
            DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => {
                unchanged_result(t)
            }
            DefTInner::EnumValueT(ev) => {
                let is_bigint_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_bigint_enum {
                    unchanged_result(t)
                } else {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(Type::new(TypeInner::DefT(
                mk_reason(None, loc),
                DefT::new(DefTInner::BigIntGeneralT(Literal::AnyLiteral)),
            )))
        }
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_bigint(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            DefTInner::EnumValueT(ev) => {
                let is_bigint_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                            ),
                            _ => false,
                        }
                    }
                };
                if is_bigint_enum {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                } else {
                    unchanged_result(t)
                }
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn object_<'cx>(cx: &mut Context<'cx>, t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => {
            map_poly(&mut |t| object_(cx, t), t)
        }
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(flavor, _) => {
                let reason = r.dupe().replace_desc_new(None);
                let dict = DictType {
                    key: str_module_t::why(r.dupe()),
                    value: mixed_t::make(r.dupe().replace_desc_new(None)),
                    dict_name: None,
                    dict_polarity: Polarity::Positive,
                    entry_loc: None,
                };
                let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
                let obj = obj_type::mk_with_proto(
                    cx,
                    reason.dupe(),
                    ObjKind::indexed(dict),
                    None,
                    None,
                    None,
                    proto,
                    ObjLiteral::NonLiteral,
                );
                match flavor {
                    MixedFlavor::MixedTruthy
                    | MixedFlavor::MixedNonMaybe
                    | MixedFlavor::MixedNonNull => changed_result(obj),
                    MixedFlavor::MixedFunction => {
                        changed_result(empty_t::why(reason_of_t(&t).dupe()))
                    }
                    MixedFlavor::MixedEverything | MixedFlavor::MixedNonVoid => {
                        let union_reason = reason_of_t(&t).dupe().replace_desc_new(None);
                        changed_result(Type::new(TypeInner::UnionT(
                            union_reason,
                            union_rep::make(
                                None,
                                UnionKind::UnknownKind,
                                null::why(r.dupe()),
                                obj,
                                Rc::from([]),
                            ),
                        )))
                    }
                }
            }
            DefTInner::ObjT(_)
            | DefTInner::ArrT(_)
            | DefTInner::NullT(_)
            | DefTInner::InstanceT(_)
            | DefTInner::EnumObjectT { .. } => unchanged_result(t),
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_object(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => {
            map_poly(&mut not_object, t)
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::ObjT(_)
            | DefTInner::ArrT(_)
            | DefTInner::NullT(_)
            | DefTInner::InstanceT(_)
            | DefTInner::EnumObjectT { .. } => changed_result(empty_t::why(reason_of_t(&t).dupe())),
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn function_(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => map_poly(&mut function_, t),
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(_, _) => changed_result(Type::new(TypeInner::DefT(
                r.dupe().replace_desc_new(None),
                DefT::new(DefTInner::MixedT(
                    MixedFlavor::MixedFunction,
                    flow_typing_type::type_::MixedSource::Normal,
                )),
            ))),
            DefTInner::FunT(_, _) | DefTInner::ClassT(_) => unchanged_result(t),
            // A value with a call or construct signature (`declare var Map: MapConstructor`)
            // is a function at runtime.
            DefTInner::InstanceT(inst)
                if inst.inst.inst_call_t.is_some() || inst.inst.inst_construct_t.is_some() =>
            {
                unchanged_result(t)
            }
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_function(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => {
            map_poly(&mut not_function, t)
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::FunT(_, _) | DefTInner::ClassT(_) => {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            DefTInner::InstanceT(inst)
                if inst.inst.inst_call_t.is_some() || inst.inst.inst_construct_t.is_some() =>
            {
                changed_result(empty_t::why(reason_of_t(&t).dupe()))
            }
            _ => unchanged_result(t),
        },
        _ => unchanged_result(t),
    }
}

pub fn array(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::DefT(r, d) => match d.deref() {
            DefTInner::MixedT(_, _) => {
                let r = r.dupe().replace_desc_new(None);
                changed_result(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                        ROArrayATData {
                            elem_t: mixed_t::make(r),
                            react_dro: None,
                            literal: ArrLiteral::NonLiteral,
                        },
                    ))))),
                )))
            }
            DefTInner::ArrT(_) => unchanged_result(t),
            _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unchanged_result(t),
        _ => changed_result(empty_t::why(reason_of_t(&t).dupe())),
    }
}

pub fn not_array(t: Type) -> FilterResult {
    match t.deref() {
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::ArrT(_)) => {
            changed_result(empty_t::why(reason_of_t(&t).dupe()))
        }
        _ => unchanged_result(t),
    }
}

pub fn array_length(sense: bool, op: &ArrayLengthOp, n: i32, t: Type) -> FilterResult {
    if let TypeInner::DefT(_, d) = t.deref()
        && let DefTInner::ArrT(arr) = d.deref()
    {
        match arr.deref() {
            ArrType::TupleAT(
                deref!(TupleATData {
                    arity: (num_req, num_total),
                    inexact,
                    ..
                }),
            )
            | ArrType::ArrayAT(
                deref!(ArrayATData {
                    tuple_view: Some(TupleView {
                        arity: (num_req, num_total),
                        inexact,
                        ..
                    }),
                    ..
                }),
            ) => {
                // A tuple with a rest element has no maximum length, like an inexact tuple.
                let inexact = *inexact
                    || matches!(
                        arr.deref(),
                        ArrType::TupleAT(deref!(TupleATData { rest: Some(_), .. }))
                            | ArrType::ArrayAT(deref!(ArrayATData {
                                tuple_view: Some(TupleView { rest: Some(_), .. }),
                                ..
                            }))
                    );
                let matches = match op {
                    ArrayLengthOp::ArrLenEqual => {
                        if n == *num_req && n == *num_total && !inexact {
                            Some(true)
                        } else if n >= *num_req && (n <= *num_total || inexact) {
                            None
                        } else {
                            Some(false)
                        }
                    }
                    ArrayLengthOp::ArrLenGreaterThanEqual => {
                        if n <= *num_req {
                            Some(true)
                        } else if n <= *num_total || inexact {
                            None
                        } else {
                            Some(false)
                        }
                    }
                };
                match (matches, sense) {
                    (Some(true), true) | (Some(false), false) | (None, _) => unchanged_result(t),
                    (Some(false), true) | (Some(true), false) => {
                        changed_result(empty_t::why(reason_of_t(&t).dupe()))
                    }
                }
            }
            ArrType::ArrayAT(deref!(ArrayATData { .. }))
            | ArrType::ROArrayAT(deref!(ROArrayATData { .. })) => {
                // [...]` matches every length, so arrays are matched.
                let matches = n == 0 && *op == ArrayLengthOp::ArrLenGreaterThanEqual;
                if matches == sense {
                    unchanged_result(t)
                } else {
                    changed_result(empty_t::why(reason_of_t(&t).dupe()))
                }
            }
        }
    } else {
        unchanged_result(t)
    }
}

pub fn sentinel_refinement_prunes(v: &Type, sense: bool, enum_star: &UnionEnumStar) -> bool {
    fn enum_match(sense: bool, v: &Type, e: &UnionEnum) -> bool {
        match (v.deref(), e) {
            (TypeInner::DefT(_, d), UnionEnum::Str(sentinel)) => match d.deref() {
                DefTInner::SingletonStrT { value, .. } => (*value == *sentinel) != sense,
                _ => false,
            },
            (TypeInner::DefT(_, d), UnionEnum::Num(NumberLiteral(sentinel, _))) => {
                match d.deref() {
                    DefTInner::SingletonNumT {
                        value: NumberLiteral(value, _),
                        ..
                    } => (*value == *sentinel) != sense,
                    _ => false,
                }
            }
            (TypeInner::DefT(_, d), UnionEnum::Bool(sentinel)) => match d.deref() {
                DefTInner::SingletonBoolT { value, .. } => (*value == *sentinel) != sense,
                _ => false,
            },
            (TypeInner::DefT(_, d), UnionEnum::BigInt(BigIntLiteral(sentinel, _))) => {
                match d.deref() {
                    DefTInner::SingletonBigIntT {
                        value: BigIntLiteral(value, _),
                        ..
                    } => (*value == *sentinel) != sense,
                    _ => false,
                }
            }
            (TypeInner::DefT(_, d), UnionEnum::Null) if matches!(&**d, DefTInner::NullT(_)) => {
                !sense
            }
            (TypeInner::DefT(_, d), UnionEnum::Void)
                if matches!(&**d, DefTInner::VoidT(_) | DefTInner::TsVoidT) =>
            {
                !sense
            }
            _ => false,
        }
    }

    fn is_str_or_num_or_bool_or_bigint_or_null_or_void(v: &Type) -> bool {
        match v.deref() {
            TypeInner::DefT(_, d) => matches!(
                d.deref(),
                DefTInner::StrGeneralT(_)
                    | DefTInner::SingletonStrT { .. }
                    | DefTInner::NumGeneralT(_)
                    | DefTInner::SingletonNumT { .. }
                    | DefTInner::BoolGeneralT
                    | DefTInner::SingletonBoolT { .. }
                    | DefTInner::BigIntGeneralT(_)
                    | DefTInner::SingletonBigIntT { .. }
                    | DefTInner::NullT(_)
                    | DefTInner::VoidT(_)
                    | DefTInner::TsVoidT
            ),
            _ => false,
        }
    }

    fn filtered_loop(v: &Type, sense: bool, enum_star: &UnionEnumStar) -> bool {
        match (v.deref(), enum_star) {
            (_, UnionEnumStar::One(e)) if enum_match(sense, v, e) && !sense => true,
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Str(sentinel)))
                if matches!(
                    d.deref(),
                    DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                ) && enum_match(sense, v, &UnionEnum::Str(sentinel.dupe())) =>
            {
                true
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Num(sentinel)))
                if matches!(
                    d.deref(),
                    DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                ) && enum_match(sense, v, &UnionEnum::Num(sentinel.clone())) =>
            {
                true
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Bool(sentinel)))
                if matches!(
                    d.deref(),
                    DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                ) && enum_match(sense, v, &UnionEnum::Bool(*sentinel)) =>
            {
                true
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::BigInt(sentinel)))
                if matches!(
                    d.deref(),
                    DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                ) && enum_match(sense, v, &UnionEnum::BigInt(sentinel.clone())) =>
            {
                true
            }
            (_, UnionEnumStar::Many(enums))
                if sense && is_str_or_num_or_bool_or_bigint_or_null_or_void(v) =>
            {
                enums.iter().all(|enum_val| {
                    if !enum_match(sense, v, enum_val) {
                        filtered_loop(v, sense, &UnionEnumStar::One(enum_val.clone()))
                    } else {
                        true
                    }
                })
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Str(_)))
                if matches!(
                    d.deref(),
                    DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. }
                ) =>
            {
                false
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Num(_)))
                if matches!(
                    d.deref(),
                    DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
                ) =>
            {
                false
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Bool(_)))
                if matches!(
                    d.deref(),
                    DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                ) =>
            {
                false
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::BigInt(_)))
                if matches!(
                    d.deref(),
                    DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. }
                ) =>
            {
                false
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Null))
                if matches!(d.deref(), DefTInner::NullT(_)) =>
            {
                false
            }
            (TypeInner::DefT(_, d), UnionEnumStar::One(UnionEnum::Void))
                if matches!(d.deref(), DefTInner::VoidT(_) | DefTInner::TsVoidT) =>
            {
                false
            }
            (_, UnionEnumStar::Many(_)) if is_str_or_num_or_bool_or_bigint_or_null_or_void(v) => {
                // types don't match (would've been matched above)
                false
            }
            // we don't prune other types like objects or instances, even though
            // a test like `if (ObjT === StrT)` seems obviously unreachable, but
            // we have to be wary of toString and valueOf on objects/instances.
            _ if sense && is_str_or_num_or_bool_or_bigint_or_null_or_void(v) => true,
            // property exists, but is not something we can use for refinement
            _ => false,
        }
    }

    filtered_loop(v, sense, enum_star)
}
