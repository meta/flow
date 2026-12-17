/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Port of type_filter.rs

use std::collections::BTreeSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocId;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_common::reason::mk_reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js::template_literal_type;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::ArrayLengthOp;
use flow_typing_type::type_::BigIntLiteral;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DictType;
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
use flow_typing_type::type_::eval;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::null;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::symbol_t;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_::void;
use flow_typing_type::type_util::is_falsy;
use flow_typing_type::type_util::reason_of_t;
use flow_utils_concurrency::job_error::JobError;

pub struct FilterResult {
    pub type_: Type,
    pub changed: bool,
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

const MAX_FILTER_DEPTH: usize = 64;

struct FilterEnv<'a> {
    env: &'a FlowJsEnv,
    active_types: Vec<usize>,
    active_evals: Vec<eval::Id>,
    active_nominal_ptrs: Vec<usize>,
    active_opaque_ids: Vec<ALocId>,
    depth: usize,
}

impl<'a> FilterEnv<'a> {
    fn new(env: &'a FlowJsEnv) -> Self {
        Self {
            env,
            active_types: Vec::new(),
            active_evals: Vec::new(),
            active_nominal_ptrs: Vec::new(),
            active_opaque_ids: Vec::new(),
            depth: 0,
        }
    }
}

type FilterFn<'cx> =
    dyn Fn(&mut Context<'cx>, &mut FilterEnv<'_>, Type) -> Result<FilterResult, JobError>;

/// Filters see the members of an optimized union and the bounds of opaque or stuck-conditional
/// types as they are, not concretized. Resolve through type variables, annotations, and type
/// destructors so nested evaluations (such as conditional branches inside a stuck conditional's
/// upper bound) are filtered.
fn resolved<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: &Type,
) -> Result<Type, JobError> {
    let mut t = t.dupe();
    let mut seen_tvars = BTreeSet::new();
    loop {
        t = match t.deref() {
            TypeInner::AnnotT(_, inner, _) => inner.dupe(),
            TypeInner::EvalT {
                type_: root,
                defer_use_t,
                id,
            } => {
                if fenv.depth >= MAX_FILTER_DEPTH || fenv.active_evals.contains(id) {
                    break;
                }
                match FlowJs::try_eval_destructor(
                    cx,
                    fenv.env,
                    flow_typing_type::type_::DepthTrace::dummy_trace(),
                    root,
                    defer_use_t,
                    id,
                )? {
                    flow_typing_flow_js::flow_js::TryEvalDestructor::Evaluated(evaluated, _) => {
                        fenv.active_evals.push(id.dupe());
                        fenv.depth += 1;
                        evaluated
                    }
                    _ => break,
                }
            }
            TypeInner::OpenT(tvar) if seen_tvars.insert(tvar.id()) => {
                cx.resolve_tvar(tvar.id() as i32)
            }
            _ => break,
        };
    }
    Ok(t)
}

fn recurse_into_union<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    filter_fn: &FilterFn<'cx>,
    outer: &Type,
    r: Reason,
    ts: Vec<Type>,
) -> Result<FilterResult, JobError> {
    let type_ptr = std::ptr::from_ref(outer.deref()) as usize;
    if fenv.depth >= MAX_FILTER_DEPTH || fenv.active_types.contains(&type_ptr) {
        return Ok(unchanged_result(outer.dupe()));
    }
    fenv.active_types.push(type_ptr);
    fenv.depth += 1;
    let saved_depth = fenv.depth;
    let saved_evals = fenv.active_evals.len();
    let mut new_ts = Vec::new();
    let mut changed_acc = false;
    let mut err = None;
    for t in ts {
        let member_res = resolved(cx, fenv, &t).and_then(|t| filter_fn(cx, fenv, t));
        fenv.active_evals.truncate(saved_evals);
        fenv.depth = saved_depth;
        match member_res {
            Ok(FilterResult { type_, changed }) => {
                changed_acc = changed_acc || changed;
                if !matches!(type_.deref(), TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT))
                {
                    new_ts.push(type_);
                }
            }
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    fenv.depth -= 1;
    fenv.active_types.pop();
    if let Some(e) = err {
        return Err(e);
    }
    Ok(match new_ts.len() {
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
    })
}

fn recurse_into_intersection<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    filter_fn: &FilterFn<'cx>,
    outer: &Type,
    r: Reason,
    ts: Vec<Type>,
) -> Result<FilterResult, JobError> {
    let type_ptr = std::ptr::from_ref(outer.deref()) as usize;
    if fenv.depth >= MAX_FILTER_DEPTH || fenv.active_types.contains(&type_ptr) {
        return Ok(unchanged_result(outer.dupe()));
    }
    fenv.active_types.push(type_ptr);
    fenv.depth += 1;
    let saved_depth = fenv.depth;
    let saved_evals = fenv.active_evals.len();
    let mut result = Vec::new();
    let mut changed_acc = false;
    let mut err = None;
    for t in ts {
        let member_res = resolved(cx, fenv, &t).and_then(|t| filter_fn(cx, fenv, t));
        fenv.active_evals.truncate(saved_evals);
        fenv.depth = saved_depth;
        match member_res {
            Ok(FilterResult { type_, changed }) => {
                changed_acc = changed_acc || changed;
                if matches!(type_.deref(), TypeInner::DefT(_, d) if matches!(&**d, DefTInner::EmptyT))
                {
                    result.clear();
                    break;
                }
                result.push(type_);
            }
            Err(e) => {
                err = Some(e);
                break;
            }
        }
    }
    fenv.depth -= 1;
    fenv.active_types.pop();
    if let Some(e) = err {
        return Err(e);
    }
    Ok(match result.len() {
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
    })
}

fn filter_opaque<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    filter_fn: &FilterFn<'cx>,
    t: &Type,
    reason: Reason,
    nominal_type: &NominalType,
) -> Result<FilterResult, JobError> {
    if matches!(
        nominal_type.nominal_id,
        nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
    ) {
        return Ok(unchanged_result(t.dupe()));
    }
    let nominal_ptr = std::ptr::from_ref(nominal_type) as usize;
    if fenv.depth >= MAX_FILTER_DEPTH || fenv.active_nominal_ptrs.contains(&nominal_ptr) {
        return Ok(unchanged_result(t.dupe()));
    }
    let opaque_id = match &nominal_type.nominal_id {
        nominal::Id::UserDefinedOpaqueTypeId(
            deref!(nominal::UserDefinedOpaqueTypeIdData(aloc_id, _,)),
        ) => {
            let limit = usize::try_from(cx.type_expansion_recursion_limit()).unwrap_or(0);
            if fenv
                .active_opaque_ids
                .iter()
                .filter(|id| *id == aloc_id)
                .count()
                >= limit
            {
                return Ok(unchanged_result(t.dupe()));
            }
            Some(aloc_id.dupe())
        }
        _ => None,
    };
    let saved_depth = fenv.depth;
    let saved_evals = fenv.active_evals.len();
    fenv.active_nominal_ptrs.push(nominal_ptr);
    if let Some(id) = opaque_id.as_ref() {
        fenv.active_opaque_ids.push(id.dupe());
    }
    fenv.depth += 1;
    let result = filter_opaque_inner(cx, fenv, filter_fn, reason, nominal_type);
    fenv.active_evals.truncate(saved_evals);
    fenv.depth = saved_depth;
    if opaque_id.is_some() {
        fenv.active_opaque_ids.pop();
    }
    fenv.active_nominal_ptrs.pop();
    result
}

fn filter_opaque_inner<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    filter_fn: &FilterFn<'cx>,
    reason: Reason,
    nominal_type: &NominalType,
) -> Result<FilterResult, JobError> {
    match (
        flow_js_utils::visible_underlying_t(cx, nominal_type).duped(),
        &nominal_type.underlying_t,
    ) {
        (Some(t), nominal::UnderlyingT::OpaqueWithLocal { .. }) => {
            let t = resolved(cx, fenv, &t)?;
            let FilterResult { type_, changed } = filter_fn(cx, fenv, t)?;
            Ok(match type_.deref() {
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
            })
        }
        (
            Some(t),
            nominal::UnderlyingT::CustomError(
                deref!(nominal::CustomErrorData {
                    custom_error_loc,
                    ..
                }),
            ),
        ) => {
            let t = resolved(cx, fenv, &t)?;
            let FilterResult { type_, changed } = filter_fn(cx, fenv, t)?;
            Ok(match type_.deref() {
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
            })
        }
        _ => {
            let upper_t = nominal_type
                .upper_t
                .clone()
                .unwrap_or_else(|| mixed_t::make(reason.dupe()));
            let upper_t = resolved(cx, fenv, &upper_t)?;
            let FilterResult { type_, changed } = filter_fn(cx, fenv, upper_t)?;
            Ok(match type_.deref() {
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
            })
        }
    }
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
    truthy_rec(cx, &mut FilterEnv::new(env), t)
}

fn truthy_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    if is_falsy(&t) {
        return Ok(changed_result(empty_t::why(reason_of_t(&t).dupe())));
    }
    match t.deref() {
        // unknown things become truthy
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &truthy_rec, &t, reason.dupe(), nominal_type),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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
            fenv,
            &truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
        ),
        _ => Ok(unchanged_result(t)),
    }
}

pub fn not_truthy<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
) -> Result<FilterResult, JobError> {
    not_truthy_rec(cx, &mut FilterEnv::new(env), t)
}

fn not_truthy_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    if is_falsy(&t) {
        // falsy things pass through
        return Ok(unchanged_result(t));
    }
    match t.deref() {
        TypeInner::DefT(_, d) if matches!(&**d, DefTInner::PolyT(_)) => {
            try_map_poly(&mut |t| not_truthy_rec(cx, fenv, t), t)
        }
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &not_truthy_rec, &t, reason.dupe(), nominal_type),
        TypeInner::AnyT(r, _)
        | TypeInner::PlaceholderT(deref!(PlaceholderTData { reason: r, .. })) => {
            Ok(changed_result(empty_t::why(r.dupe())))
        }
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &not_truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
        ),
        // truthy things get removed
        TypeInner::DefT(r, d) => Ok(match d.deref() {
            DefTInner::SingletonBoolT { .. }
            | DefTInner::SingletonStrT { .. }
            | DefTInner::NumericStrKeyT(_)
            | DefTInner::StrGeneralT(Literal::Truthy)
            | DefTInner::ArrT(_)
            | DefTInner::ObjT(_)
            | DefTInner::InstanceT(_)
            | DefTInner::EnumObjectT { .. }
            | DefTInner::FunT(_, _)
            | DefTInner::ReactAbstractComponentT(_)
            | DefTInner::SingletonNumT { .. }
            | DefTInner::NumGeneralT(Literal::Truthy)
            | DefTInner::MixedT(MixedFlavor::MixedTruthy, _) => {
                changed_result(empty_t::why(r.dupe()))
            }
            DefTInner::EnumValueT(ev) => {
                let is_truthy_enum = match &***ev {
                    flow_typing_type::type_::EnumInfoInner::ConcreteEnum(info) => {
                        match info.representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::SingletonBoolT { .. }
                                    | DefTInner::StrGeneralT(Literal::Truthy)
                                    | DefTInner::NumGeneralT(Literal::Truthy)
                                    | DefTInner::BigIntGeneralT(Literal::Truthy)
                            ),
                            _ => false,
                        }
                    }
                    flow_typing_type::type_::EnumInfoInner::AbstractEnum { representation_t } => {
                        match representation_t.deref() {
                            TypeInner::DefT(_, rd) => matches!(
                                rd.deref(),
                                DefTInner::SingletonBoolT { .. }
                                    | DefTInner::StrGeneralT(Literal::Truthy)
                                    | DefTInner::NumGeneralT(Literal::Truthy)
                                    | DefTInner::BigIntGeneralT(Literal::Truthy)
                            ),
                            _ => false,
                        }
                    }
                };
                if is_truthy_enum {
                    changed_result(empty_t::why(r.dupe()))
                } else {
                    unchanged_result(t)
                }
            }
            DefTInner::ClassT(_) => changed_result(empty_t::why(r.dupe())),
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
            fenv,
            &not_truthy_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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
    maybe_rec(cx, &mut FilterEnv::new(env), t)
}

fn maybe_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &maybe_rec, &t, reason.dupe(), nominal_type),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &maybe_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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
    not_maybe_rec(cx, &mut FilterEnv::new(env), t)
}

fn not_maybe_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &not_maybe_rec, &t, reason.dupe(), nominal_type),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &not_maybe_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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
    null_filter_rec(cx, &mut FilterEnv::new(env), t)
}

fn null_filter_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &null_filter_rec, &t, reason.dupe(), nominal_type),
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
    not_null_rec(cx, &mut FilterEnv::new(env), t)
}

fn not_null_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &not_null_rec, &t, reason.dupe(), nominal_type),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &not_null_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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
    undefined_rec(cx, &mut FilterEnv::new(env), t)
}

fn undefined_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(cx, fenv, &undefined_rec, &t, reason.dupe(), nominal_type),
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
    not_undefined_rec(cx, &mut FilterEnv::new(env), t)
}

fn not_undefined_rec<'cx>(
    cx: &mut Context<'cx>,
    fenv: &mut FilterEnv<'_>,
    t: Type,
) -> Result<FilterResult, JobError> {
    match t.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => filter_opaque(
            cx,
            fenv,
            &not_undefined_rec,
            &t,
            reason.dupe(),
            nominal_type,
        ),
        TypeInner::UnionT(r, rep) => recurse_into_union(
            cx,
            fenv,
            &not_undefined_rec,
            &t,
            r.dupe(),
            rep.members_iter().duped().collect(),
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

pub fn sentinel_refinement(
    v: &Type,
    reason: Reason,
    l: Type,
    sense: bool,
    enum_star: &UnionEnumStar,
) -> FilterResult {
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

    if filtered_loop(v, sense, enum_star) {
        changed_result(empty_t::why(reason))
    } else {
        unchanged_result(l)
    }
}
