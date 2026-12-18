/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use flow_typing_errors::error_message::EnumInvalidObjectUtilTypeData;
use flow_typing_errors::error_message::EnumReferenceData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_flow_common::dict_key;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::DestructorConditionalTypeData;
use flow_typing_type::type_::DestructorMappedTypeData;
use flow_typing_type::type_::DestructorSpreadTupleTypeData;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::LookupData;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::NullishFilter;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::object::ObjectToolObjectMapData;
use flow_typing_type::type_::type_collector::TypeCollector;

// Disambiguate helpers vs mod re-exports
use super::helpers::mk_typeapp_instance_annot;
use super::helpers::*;
use super::*;
use crate::intersection_kit::Normalization;
use crate::intersection_kit::Normalizer;
use crate::intersection_kit::disjoint;
use crate::object_kit;
use crate::speculation_kit;

pub(super) fn eval_selector<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    annot: bool,
    reason: &Reason,
    curr_t: &Type,
    selector: &Selector,
    tout: &TypeCollector,
    id: i32,
) -> Result<(), FlowJsException> {
    use flow_data_structure_wrapper::ord_set::FlowOrdSet;
    use flow_typing_flow_common::obj_type;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::LookupAction;
    use flow_typing_type::type_::LookupKind;
    use flow_typing_type::type_::ReadPropData;
    use flow_typing_type::type_::hint_unavailable;
    use flow_typing_type::type_util::mk_named_prop;

    match selector {
        Selector::Prop(name_str, has_default) => {
            let name = Name::new(name_str.dupe());
            let lookup = |cx: &mut Context<'cx>| -> Result<(), FlowJsException> {
                let use_op = unknown_use();
                let action = LookupAction::ReadProp(Box::new(ReadPropData {
                    use_op: use_op.dupe(),
                    obj_t: curr_t.dupe(),
                    tout: tout.dupe(),
                }));
                let default_tout = LookupDefaultResult::Collect(tout.dupe());
                let void_reason = reason.dupe().replace_desc(None);
                let lookup_kind = LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
                    Some((
                        flow_typing_type::type_::void::make(void_reason),
                        default_tout,
                    )),
                    None,
                )));
                let data = LookupData {
                    reason: reason.dupe(),
                    lookup_kind: Box::new(lookup_kind),
                    indexer_fallback: None,
                    try_ts_on_failure: Rc::from([]),
                    propref: Box::new(mk_named_prop(reason.dupe(), false, name.dupe())),
                    lookup_action: Box::new(action),
                    method_accessible: false,
                    ids: Some(FlowOrdSet::new()),
                    chain: Chain::new(),
                    ignore_dicts: false,
                    strictness_kind: cx.type_strictness_kind(),
                };
                match trace {
                    Some(trace) => dispatch::lookup(cx, env, trace, curr_t, &data),
                    // A lookup of its own reports reaching the recursion limit as a flow of its
                    // own does.
                    None => {
                        match dispatch::lookup(cx, env, DepthTrace::dummy_trace(), curr_t, &data) {
                            Err(FlowJsException::LimitExceeded) => {
                                let rl = reason_of_t(curr_t).dupe();
                                let ru = flow_js_utils::primary_reason_of_use_op(&use_op)
                                    .unwrap_or_else(|| rl.dupe());
                                let loc = pick_recursion_limit_loc(cx, &rl, &ru);
                                add_recursion_limit_error(cx, env, loc, Some(use_op))
                            }
                            result => result,
                        }
                    }
                }
            };
            let get_prop = |cx: &mut Context<'cx>| {
                let strictness_kind = cx.type_strictness_kind();
                dispatch::get_prop(
                    cx,
                    env,
                    trace,
                    curr_t,
                    &GetPropTData {
                        use_op: unknown_use(),
                        reason: reason.dupe(),
                        id: Some(id),
                        from_annot: annot,
                        skip_optional: false,
                        propref: Box::new(mk_named_prop(reason.dupe(), false, name.dupe())),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                        strictness_kind,
                    },
                )
            };
            if *has_default {
                match curr_t.deref() {
                    TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::NullT(_)) => {
                        get_prop(cx)
                    }
                    TypeInner::DefT(_, def_t) => {
                        if let DefTInner::ObjT(obj) = &**def_t {
                            if matches!(obj.proto_t.deref(), TypeInner::ObjProtoT(_))
                                && obj_type::is_exact(&obj.flags.obj_kind)
                            {
                                lookup(cx)
                            } else {
                                get_prop(cx)
                            }
                        } else {
                            get_prop(cx)
                        }
                    }
                    _ => get_prop(cx),
                }
            } else {
                get_prop(cx)
            }
        }
        Selector::Elem(key_loc, key_t) => dispatch::elem_access(
            cx,
            env,
            trace,
            &unknown_use(),
            reason,
            Some(key_loc),
            key_t,
            curr_t,
            &ElemAction::ReadElem(Box::new(ReadElemData {
                id: None,
                from_annot: annot,
                skip_optional: false,
                access_iterables: false,
                fallback_loc: None,
                tout: tout.dupe(),
                strictness_kind: cx.type_strictness_kind(),
            })),
        ),
        Selector::ObjRest(xs) => obj_rest(
            cx,
            env,
            trace,
            reason,
            curr_t,
            &ObjRest {
                props: xs.dupe(),
                id,
                literal: true,
                strictness_kind: cx.type_strictness_kind(),
            },
            tout,
        ),
        Selector::ArrRest(i) => multi_arg_helpers::arr_rest(
            cx,
            env,
            trace,
            &unknown_use(),
            reason,
            *i,
            true,
            curr_t,
            tout,
        ),
        Selector::Default => filter_nullish(
            cx,
            env,
            trace.map(DepthTrace::rec_trace),
            reason,
            curr_t,
            NullishFilter {
                maybe: false,
                keep_ts_void: false,
            },
            tout,
        ),
    }
}

/// Flows what `collector` collected into the result of a destructor.
pub(super) fn evaluate_type_destructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    match evaluate_type_destructor_(cx, env, trace, use_op.dupe(), reason, t, d, tout) {
        Ok(()) => Ok(()),
        Err(FlowJsException::LimitExceeded) => {
            add_recursion_limit_error(cx, env, reason.loc().dupe(), Some(use_op))?;
            tout.add(any_t::why(AnySource::AnyError(None), reason.dupe()));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn evaluate_type_destructor_<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    // As an optimization, unwrap resolved tvars so that they are only evaluated
    // once to an annotation instead of a tvar that gets a bound on both sides.
    let t = super::helpers::drop_resolved(cx, t);
    let (reason, repos, operand) = match t.deref() {
        TypeInner::EvalT { .. } => (reason, None, t.dupe()),
        TypeInner::GenericT(
            deref!(GenericTData {
                bound,
                reason: g_reason,
                name,
                id,
                no_infer,
            }),
        ) if let TypeInner::AnnotT(r, inner_t, use_desc) = bound.deref() => {
            let generic_t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                reason: g_reason.dupe(),
                name: name.dupe(),
                id: id.clone(),
                bound: inner_t.dupe(),
                no_infer: *no_infer,
            })));
            (g_reason, Some((r, *use_desc)), generic_t)
        }
        TypeInner::AnnotT(r, inner_t, use_desc) => (reason, Some((r, *use_desc)), inner_t.dupe()),
        _ => return eval_destructor(cx, env, trace, use_op, reason, &t, d, tout),
    };
    eval_destructor_on_possible_types(cx, env, trace, use_op, reason, repos, &operand, d, tout)
}

/// Evaluates `d` on each possible type of `t`, repositioned to `repos`. Inlined, as nested
/// evaluations recurse through the concretization.
#[inline(always)]
fn eval_destructor_on_possible_types<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    repos: Option<(&Reason, bool)>,
    t: &Type,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    let ts = possible_concrete_types_for_type_destructor(cx, env, Some(trace), reason, t)?;
    eval_destructor_on_each(
        cx,
        env,
        DepthTrace::rec_trace(trace),
        use_op,
        reason,
        repos,
        ts,
        d,
        tout,
    )
}

/// Evaluates `d` on each of `ts`, repositioned to `repos`. Kept apart from the concretization, so
/// that its frame is not on the stack while nested evaluations recurse.
#[inline(never)]
fn eval_destructor_on_each<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    repos: Option<(&Reason, bool)>,
    ts: Vec<Type>,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    for l in ts {
        match l.deref() {
            // Whether a conditional holds for the bound says nothing about the placeholder.
            // `run_conditional` decides one over a placeholder itself.
            TypeInner::PlaceholderT(placeholder)
                if !matches!(d, Destructor::ConditionalType(_)) =>
            {
                eval_destructor_on_placeholder(
                    cx,
                    env,
                    trace,
                    &use_op,
                    reason,
                    repos,
                    placeholder,
                    d,
                    tout,
                )?;
            }
            _ => {
                let l = match repos {
                    None => l,
                    Some((r, use_desc)) => {
                        reposition_reason(cx, env, Some(trace), r, use_desc, &l)?
                    }
                };
                eval_destructor(cx, env, trace, use_op.dupe(), reason, &l, d, tout)?;
            }
        }
    }
    Ok(())
}

/// What `d` evaluates to on `placeholder`: a placeholder bounded by what `d` evaluates to on the
/// bound of `placeholder`, repositioned to `repos`.
#[cold]
#[inline(never)]
fn eval_destructor_on_placeholder<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    repos: Option<(&Reason, bool)>,
    placeholder: &PlaceholderTData,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    let derived = derive_placeholder(cx, env, trace, placeholder, reason, &|cx, repos_bound| {
        tvar_resolver::collect_and_fully_resolve_where(cx, reason.dupe(), |cx, rigid| {
            speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx, env| {
                    eval_destructor_on_possible_types(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason,
                        repos,
                        &repos_bound,
                        d,
                        rigid,
                    )
                }),
            )
        })
    })?;
    tout.add(derived);
    Ok(())
}

/// The reference to the result of the evaluation `id` of `d` on `t` that types get while the
/// evaluation runs: an undecided type whose upper bound is the evaluation, which is read once it is
/// over.
fn running_evaluation_ref<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: eval::Id,
) -> Type {
    let evaluation = Rc::new((id.dupe(), d.clone()));
    let eval_t = Type::new(TypeInner::EvalT {
        type_: t.dupe(),
        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
            use_op,
            reason.dupe(),
            Rc::new(d.clone()),
        )),
        id,
    });
    let upper_t =
        flow_typing_tvar::mk_fully_resolved_lazy(cx, reason.dupe(), false, move |_| Ok(eval_t));
    Type::new(TypeInner::NominalT {
        reason: reason.dupe(),
        nominal_type: Rc::new(NominalType::new(NominalTypeInner {
            nominal_id: nominal::Id::StuckEval(
                nominal::StuckEvalKind::StuckEvalForRunningEvaluation(evaluation),
            ),
            underlying_t: nominal::UnderlyingT::FullyOpaque,
            lower_t: None,
            upper_t: Some(upper_t),
            nominal_type_args: Rc::from([(
                SubstName::synthetic("0".into(), None, vec![]),
                reason_of_t(t).dupe(),
                t.dupe(),
                Some(Polarity::Neutral),
            )]),
        })),
    })
}

/// Runs `f`, the evaluation `id` of `d` on `t`. While an evaluation with type parameters runs, what
/// refers to its result, such as a recursive generic type, refers to it as an undecided type, and to
/// what it referred to before once it is over, the way TypeScript defers a reference to an
/// instantiation of a generic type. An evaluation without type parameters is not deferred, so a
/// type alias whose resolution needs itself is still a recursive definition.
fn run_evaluation<'cx, R>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: &eval::Id,
    f: impl FnOnce(&mut Context<'cx>) -> R,
) -> R {
    if type_subst::free_var_finder(cx, None, t).is_empty()
        && type_subst::free_var_finder_in_destructor(cx, None, d).is_empty()
    {
        return f(cx);
    }
    let running = running_evaluation_ref(cx, use_op, reason, t, d, id.dupe());
    let previous = cx.get_evaluated(id);
    cx.add_evaluated(id.dupe(), running);
    let result = f(cx);
    match previous {
        Some(previous) => cx.add_evaluated(id.dupe(), previous),
        None => cx.remove_evaluated(id),
    }
    result
}

pub(super) fn mk_type_destructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: eval::Id,
) -> Result<Type, FlowJsException> {
    if let Some(cached_t) = cx.get_evaluated(&id) {
        return Ok(cached_t);
    }
    recursion_check::check(cx, trace)?;
    // The config of a component with only a rest parameter that is the config of a component is
    // that config.
    if let Destructor::ReactCheckComponentConfig { props } = d
        && props.is_empty()
        && type_util::is_component_config(t)
    {
        return Ok(t.dupe());
    }
    if id.from_type_sig()
        && type_subst::free_var_finder(
            cx,
            None,
            &Type::new(TypeInner::EvalT {
                type_: t.dupe(),
                defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                    use_op.dupe(),
                    reason.dupe(),
                    Rc::new(d.clone()),
                )),
                id: id.dupe(),
            }),
        )
        .is_empty()
    {
        let use_op_clone = use_op.dupe();
        let reason_clone = reason.dupe();
        let d_clone = d.clone();
        let trace = DepthTrace::dummy_trace();
        let evaluation_error = Rc::new(RefCell::new(None));
        let evaluation_error_for_map = Rc::clone(&evaluation_error);
        let eval_t_fallback = Type::new(TypeInner::EvalT {
            type_: t.dupe(),
            defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                use_op.dupe(),
                reason.dupe(),
                Rc::new(d.clone()),
            )),
            id: id.dupe(),
        });
        let id_for_map = id.dupe();
        let force_post_component = cx.id() == cx.annot_error_dst();
        let result = flow_js_utils::map_on_resolved_type(
            cx,
            reason.dupe(),
            force_post_component,
            t.dupe(),
            move |cx, t| -> Result<Type, flow_utils_concurrency::job_error::JobError> {
                let env = &FlowJsEnv::entry();
                match crate::tvar_resolver::try_collect_and_fully_resolve_where(
                    cx,
                    reason_clone.dupe(),
                    |cx, tout| {
                        let errors = cx.errors();
                        let cache_snapshot = cx.take_cache_snapshot();
                        let result = run_evaluation(
                            cx,
                            use_op_clone.dupe(),
                            &reason_clone,
                            &t,
                            &d_clone,
                            &id_for_map,
                            |cx| {
                                evaluate_type_destructor(
                                    cx,
                                    env,
                                    trace,
                                    use_op_clone.dupe(),
                                    &reason_clone,
                                    &t,
                                    &d_clone,
                                    tout,
                                )
                            },
                        );
                        cx.restore_cache_snapshot(cache_snapshot);
                        cx.reset_errors(errors);
                        result
                    },
                ) {
                    Ok(result) => Ok(result),
                    Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
                    Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
                    Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
                    Err(err) => {
                        *evaluation_error_for_map.borrow_mut() = Some(err);
                        Ok(eval_t_fallback.dupe())
                    }
                }
            },
        );
        if let Some(err) = evaluation_error.borrow_mut().take() {
            return Err(err);
        }
        cx.add_evaluated(id, result.dupe());
        Ok(result)
    } else {
        let tout = TypeCollector::create();
        let is_canon_cond = is_canon_stuck_cond_eval(cx, t, d, &id);
        let is_canon_eval = is_canon_cond || is_running_eval_type(t);
        // A reference to this evaluation while it runs reads `empty`, and its result once it is
        // done. Canonical stuck-conditional evaluations stay out of `cx.evaluated` until fully
        // resolved with no errors or cutoffs. A type whose index signature keys are examined
        // reads as the type without those index signatures, as TypeScript resolves the
        // properties of a type before its index signatures.
        let result = flow_typing_tvar::mk_resolved(cx, reason.dupe(), empty_t::why(reason.dupe()));
        let error_version_before = if is_canon_eval { cx.error_version() } else { 0 };
        if !is_canon_eval {
            let running = match d {
                Destructor::IgnoreLiteralIndexerKeys(data) => {
                    dict_key::without_undecided_indexers(reason, data, t)
                }
                _ => result.dupe(),
            };
            cx.add_evaluated(id.dupe(), running);
        }
        let eval_result = run_evaluation(cx, use_op.dupe(), reason, t, d, &id, |cx| {
            if matches!(
                d,
                Destructor::SpreadTupleType(data)
                    if !data
                        .unresolved
                        .iter()
                        .any(|u| matches!(u, UnresolvedParam::UnresolvedSpreadArg(_)))
            ) && let Some((op_id, running, replaced_t)) =
                find_recursive_spread_operand(cx, t, Some(&id))
            {
                with_temp_evaluated(cx, op_id, running, |cx| {
                    evaluate_type_destructor(cx, env, trace, use_op, reason, &replaced_t, d, &tout)
                })
            } else if is_canon_cond {
                eval_destructor_inner(cx, env, trace, use_op, reason, t, d, &tout)
            } else {
                evaluate_type_destructor(cx, env, trace, use_op, reason, t, d, &tout)
            }
        });
        if let Err(err) = eval_result {
            cx.remove_evaluated(&id);
            return Err(err);
        }
        crate::tvar_resolver::resolve_collector_into_tvar(cx, reason, &result, &tout);
        if is_canon_eval {
            let can_cache = !env.speculating()
                && !env.in_implicit_instantiation()
                && !env.restrictive_placeholders()
                && cx.stuck_bound_flows().is_empty()
                && cx.running_bound_flows().is_empty()
                && cx.error_version() == error_version_before
                && is_fully_resolved_t(cx, &result)
                && !is_self_running_eval_ref(cx, &result, &id)
                && !matches!(
                    cx.find_resolved_without_forcing(&result)
                        .into_type()
                        .deref(),
                    TypeInner::AnyT(_, AnySource::AnyError(_))
                );
            if can_cache {
                cx.add_evaluated(id, result.dupe());
            }
        } else if is_self_running_eval_ref(cx, &result, &id) {
            cx.remove_evaluated(&id);
        } else {
            // What a reference read while the evaluation ran gives way to its result.
            cx.add_evaluated(id, result.dupe());
        }
        Ok(result)
    }
}

pub(super) fn with_temp_evaluated<'cx, R>(
    cx: &mut Context<'cx>,
    id: eval::Id,
    temp: Type,
    f: impl FnOnce(&mut Context<'cx>) -> R,
) -> R {
    let prev = cx.get_evaluated(&id);
    cx.add_evaluated(id.dupe(), temp);
    let res = f(cx);
    match prev {
        Some(prev) => cx.add_evaluated(id, prev),
        None => cx.remove_evaluated(&id),
    }
    res
}

fn is_deferrable_stuck_conditional_destructor(d: &Destructor) -> bool {
    matches!(
        d,
        Destructor::ReadOnlyType
            | Destructor::PartialType
            | Destructor::RequiredType
            | Destructor::ExactType
            | Destructor::PropertyType { .. }
            | Destructor::ElementType { .. }
            | Destructor::OptionalIndexedAccessNonMaybeType { .. }
            | Destructor::ValuesType
    ) || matches!(
        d,
        Destructor::MappedType(deref!(DestructorMappedTypeData { homomorphic, .. }))
            if !matches!(homomorphic, MappedTypeHomomorphicFlag::Unspecialized)
    )
}

fn is_lazy_property_destructor(d: &Destructor) -> bool {
    matches!(
        d,
        Destructor::PropertyType { .. }
            | Destructor::ElementType { .. }
            | Destructor::OptionalIndexedAccessNonMaybeType { .. }
            | Destructor::ValuesType
    )
}

fn is_self_running_eval_ref(cx: &Context<'_>, t: &Type, id: &eval::Id) -> bool {
    let unwrapped = cx.find_resolved_without_forcing(t).into_type();
    matches!(
        unwrapped.deref(),
        TypeInner::NominalT { nominal_type, .. }
            if matches!(
                &nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(ev))
                    if &ev.0 == id
            )
    )
}

fn is_running_eval_type(t: &Type) -> bool {
    matches!(
        t.deref(),
        TypeInner::NominalT { nominal_type, .. }
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            )
    )
}

fn is_running_eval_in_cx(cx: &Context<'_>, id: &eval::Id) -> bool {
    cx.get_evaluated(id)
        .is_some_and(|ev| is_running_eval_type(&ev))
}

fn is_chained_running_eval_in_cx(cx: &Context<'_>, nominal_type: &NominalType) -> bool {
    let mut cur = nominal_type;
    let mut seen_evals = FlowJsEnv::entry();
    loop {
        let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(ev)) =
            &cur.nominal_id
        else {
            return false;
        };
        let (inner_id, inner_d) = &**ev;
        if !is_deferrable_stuck_conditional_destructor(inner_d) {
            return false;
        }
        if is_running_eval_in_cx(cx, inner_id) {
            return true;
        }
        let Some(next_seen) = seen_evals.push_eval_unless_loop(inner_id) else {
            return false;
        };
        seen_evals = next_seen;
        let Some((_, _, arg_t, _)) = cur.nominal_type_args.first() else {
            return false;
        };
        let TypeInner::NominalT { nominal_type, .. } = arg_t.deref() else {
            return false;
        };
        cur = nominal_type;
    }
}

fn is_fully_resolved_t(cx: &Context<'_>, t: &Type) -> bool {
    match t.deref() {
        TypeInner::OpenT(tvar) => matches!(
            cx.find_constraints(tvar.id() as i32),
            constraint::Constraints::FullyResolved(_)
        ),
        _ => true,
    }
}

fn same_opt_spread_target(
    cx: &Context<'_>,
    a: &Option<Type>,
    b: &Option<Type>,
    visited: &mut HashSet<(usize, usize)>,
) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(t1), Some(t2)) => same_spread_target_rec(cx, t1, t2, visited),
        _ => false,
    }
}

fn same_underlying_t(
    cx: &Context<'_>,
    a: &nominal::UnderlyingT,
    b: &nominal::UnderlyingT,
    visited: &mut HashSet<(usize, usize)>,
) -> bool {
    match (a, b) {
        (nominal::UnderlyingT::FullyOpaque, nominal::UnderlyingT::FullyOpaque) => true,
        (
            nominal::UnderlyingT::OpaqueWithLocal { t: t1 },
            nominal::UnderlyingT::OpaqueWithLocal { t: t2 },
        ) => same_spread_target_rec(cx, t1, t2, visited),
        (nominal::UnderlyingT::CustomError(c1), nominal::UnderlyingT::CustomError(c2)) => {
            c1.custom_error_loc == c2.custom_error_loc
                && same_spread_target_rec(cx, &c1.t, &c2.t, visited)
        }
        _ => false,
    }
}

fn same_spread_target(cx: &Context<'_>, a: &Type, b: &Type) -> bool {
    let mut visited = HashSet::new();
    same_spread_target_rec(cx, a, b, &mut visited)
}

fn same_spread_target_rec(
    cx: &Context<'_>,
    a: &Type,
    b: &Type,
    visited: &mut HashSet<(usize, usize)>,
) -> bool {
    let a = cx.find_resolved_without_forcing(a).into_type();
    let b = cx.find_resolved_without_forcing(b).into_type();
    if a.ptr_eq(&b) {
        return true;
    }
    if let (TypeInner::OpenT(t1), TypeInner::OpenT(t2)) = (a.deref(), b.deref()) {
        return t1.id() == t2.id();
    }
    let pair = (
        std::ptr::from_ref(a.deref()) as usize,
        std::ptr::from_ref(b.deref()) as usize,
    );
    // Coinductive bisimulation: this check is a single top-level conjunction (`&&`), so any
    // previously visited pair either already matched or is an active ancestor whose remaining
    // obligations will still be checked before returning `true`.
    if !visited.insert(pair) {
        return true;
    }
    match (a.deref(), b.deref()) {
        (
            TypeInner::NominalT {
                nominal_type: n1, ..
            },
            TypeInner::NominalT {
                nominal_type: n2, ..
            },
        ) => {
            Rc::ptr_eq(n1, n2)
                || (n1.nominal_id == n2.nominal_id
                    && n1.nominal_type_args.len() == n2.nominal_type_args.len()
                    && n1
                        .nominal_type_args
                        .iter()
                        .zip(n2.nominal_type_args.iter())
                        .all(|((s1, _, t1, p1), (s2, _, t2, p2))| {
                            s1 == s2 && p1 == p2 && same_spread_target_rec(cx, t1, t2, visited)
                        })
                    && same_underlying_t(cx, &n1.underlying_t, &n2.underlying_t, visited)
                    && same_opt_spread_target(cx, &n1.lower_t, &n2.lower_t, visited)
                    && same_opt_spread_target(cx, &n1.upper_t, &n2.upper_t, visited))
        }
        (TypeInner::GenericT(g1), TypeInner::GenericT(g2)) => {
            g1.id == g2.id
                && g1.name == g2.name
                && g1.no_infer == g2.no_infer
                && same_spread_target_rec(cx, &g1.bound, &g2.bound, visited)
        }
        (TypeInner::TypeAppT(d1), TypeInner::TypeAppT(d2)) => {
            d1.from_value == d2.from_value
                && d1.strictness_kind == d2.strictness_kind
                && d1.targs.len() == d2.targs.len()
                && same_spread_target_rec(cx, &d1.type_, &d2.type_, visited)
                && d1
                    .targs
                    .iter()
                    .zip(d2.targs.iter())
                    .all(|(t1, t2)| same_spread_target_rec(cx, t1, t2, visited))
        }
        (TypeInner::OpenT(t1), TypeInner::OpenT(t2)) => t1.id() == t2.id(),
        (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2)) => {
            d1.ptr_eq(d2)
                || match (d1.deref(), d2.deref()) {
                    (DefTInner::TypeT(k1, t1), DefTInner::TypeT(k2, t2)) => {
                        k1 == k2 && same_spread_target_rec(cx, t1, t2, visited)
                    }
                    (DefTInner::ArrT(a1), DefTInner::ArrT(a2)) => match (a1.deref(), a2.deref()) {
                        (ArrType::ROArrayAT(r1), ArrType::ROArrayAT(r2)) => {
                            r1.react_dro == r2.react_dro
                                && r1.literal == r2.literal
                                && same_spread_target_rec(cx, &r1.elem_t, &r2.elem_t, visited)
                        }
                        _ => false,
                    },
                    (DefTInner::MixedT(f1, s1), DefTInner::MixedT(f2, s2)) => f1 == f2 && s1 == s2,
                    (DefTInner::PolyT(p1), DefTInner::PolyT(p2)) => {
                        p1.id == p2.id
                            && p1.kind == p2.kind
                            && p1.strictness_kind == p2.strictness_kind
                            && p1.tparams.len() == p2.tparams.len()
                            && p1.tparams.iter().zip(p2.tparams.iter()).all(|(tp1, tp2)| {
                                tp1.name == tp2.name
                                    && tp1.polarity == tp2.polarity
                                    && tp1.is_this == tp2.is_this
                                    && tp1.is_const == tp2.is_const
                                    && same_spread_target_rec(cx, &tp1.bound, &tp2.bound, visited)
                                    && same_opt_spread_target(
                                        cx,
                                        &tp1.default,
                                        &tp2.default,
                                        visited,
                                    )
                            })
                            && same_spread_target_rec(cx, &p1.t_out, &p2.t_out, visited)
                    }
                    _ => false,
                }
        }
        _ => false,
    }
}

fn eval_operand_matches_lazy_prop(
    cx: &Context<'_>,
    t: &Type,
    op_t: &Type,
    prop_d: &Destructor,
) -> bool {
    let mut cur = cx.find_resolved_without_forcing(t).into_type();
    let mut seen_evals = FlowJsEnv::entry();
    while let TypeInner::EvalT {
        type_,
        defer_use_t,
        id,
    } = cur.deref()
    {
        if defer_use_t.2.deref() == prop_d && same_spread_target(cx, type_, op_t) {
            return true;
        }
        let Some(next_seen) = seen_evals.push_eval_unless_loop(id) else {
            return false;
        };
        seen_evals = next_seen;
        let Some(ev) = cx.get_evaluated(id) else {
            return false;
        };
        cur = cx.find_resolved_without_forcing(&ev).into_type();
    }
    false
}

fn spread_matches_lazy_prop(
    cx: &Context<'_>,
    m_type: &Type,
    m_d: &Destructor,
    op_t: &Type,
    prop_d: &Destructor,
) -> bool {
    let Destructor::SpreadTupleType(data) = m_d else {
        return false;
    };
    eval_operand_matches_lazy_prop(cx, m_type, op_t, prop_d)
        || data.unresolved.iter().any(|u| {
            matches!(
                u,
                UnresolvedParam::UnresolvedSpreadArg(u_t)
                    if eval_operand_matches_lazy_prop(cx, &u_t.0, op_t, prop_d)
            )
        })
}

fn canon_stuck_cond_eval_id<'cx>(
    cx: &mut Context<'cx>,
    nominal_type: &Rc<NominalType>,
    d: &Destructor,
) -> Option<eval::Id> {
    let canon_reason = flow_common::reason::locationless_reason(VirtualReasonDesc::RType(
        flow_data_structure_wrapper::smol_str::FlowSmolStr::new_inline(""),
    ));
    let t_canon = Type::new(TypeInner::NominalT {
        reason: canon_reason.dupe(),
        nominal_type: nominal_type.dupe(),
    });
    let defer_canon = TypeDestructorT::new(TypeDestructorTInner(
        unknown_use(),
        canon_reason,
        Rc::new(d.clone()),
    ));
    let canonical = flow_cache::eval::id(cx, t_canon, defer_canon);
    match canonical.deref() {
        TypeInner::EvalT { id, .. } => Some(id.dupe()),
        _ => None,
    }
}

fn is_canon_stuck_cond_eval<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    d: &Destructor,
    id: &eval::Id,
) -> bool {
    if let TypeInner::NominalT { nominal_type, .. } = t.deref()
        && matches!(
            nominal_type.nominal_id,
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForConditionalType { .. })
        )
        && is_deferrable_stuck_conditional_destructor(d)
    {
        return canon_stuck_cond_eval_id(cx, nominal_type, d).as_ref() == Some(id);
    }
    false
}

/// Detects a recursive lazy property-reading operand of `SpreadTupleType` whose already-evaluated
/// union contains a currently-running `SpreadTupleType` evaluation (`mid != current_spread_id`).
/// Returns `(op_id, running_ref, replaced_operand)` so the caller can temporarily bind
/// `cx.evaluated[op_id] = running_ref` for the duration of the spread and restore it on return.
pub(super) fn find_recursive_spread_operand<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    current_spread_id: Option<&eval::Id>,
) -> Option<(eval::Id, Type, Type)> {
    let mut cur = cx.find_resolved_without_forcing(t).into_type();
    let mut last_prop_eval: Option<(eval::Id, Type, TypeDestructorT)> = None;
    let mut seen_evals = FlowJsEnv::entry();
    loop {
        match cur.deref() {
            TypeInner::EvalT {
                type_,
                defer_use_t,
                id,
            } => {
                seen_evals = seen_evals.push_eval_unless_loop(id)?;
                let ev = cx.get_evaluated(id)?;
                if is_lazy_property_destructor(&defer_use_t.2) {
                    if !is_fully_resolved_t(cx, &ev) {
                        return None;
                    }
                    last_prop_eval = Some((id.dupe(), type_.dupe(), defer_use_t.dupe()));
                }
                cur = cx.find_resolved_without_forcing(&ev).into_type();
            }
            TypeInner::UnionT(union_r, rep) => {
                let (op_id, op_t, op_defer) = last_prop_eval?;
                let mut has_enclosing_spread = false;
                let mut preserved_members = Vec::new();
                for m in rep.members_iter() {
                    let unwrapped = cx.find_resolved_without_forcing(m).into_type();
                    if let TypeInner::EvalT {
                        type_: m_type,
                        id: mid,
                        defer_use_t: m_defer,
                    } = unwrapped.deref()
                    {
                        let is_running_spread = current_spread_id != Some(mid)
                            && cx.get_evaluated(mid).is_some_and(|ev| {
                                matches!(
                                    ev.deref(),
                                    TypeInner::NominalT { nominal_type, .. }
                                        if matches!(
                                            &nominal_type.nominal_id,
                                            nominal::Id::StuckEval(
                                                nominal::StuckEvalKind::StuckEvalForRunningEvaluation(
                                                    ev_data,
                                                )
                                            ) if matches!(ev_data.1, Destructor::SpreadTupleType(_))
                                        )
                                )
                            });
                        if is_running_spread {
                            has_enclosing_spread = true;
                        } else if !spread_matches_lazy_prop(
                            cx,
                            m_type,
                            &m_defer.2,
                            &op_t,
                            &op_defer.2,
                        ) {
                            preserved_members.push(m.dupe());
                        }
                    } else {
                        preserved_members.push(m.dupe());
                    }
                }
                if !has_enclosing_spread {
                    return None;
                }
                let union_r = union_r.dupe();
                let running = running_evaluation_ref(
                    cx,
                    op_defer.0.dupe(),
                    &op_defer.1,
                    &op_t,
                    &op_defer.2,
                    op_id.dupe(),
                );
                let replaced = if preserved_members.is_empty() {
                    running.dupe()
                } else {
                    preserved_members.insert(0, running.dupe());
                    type_util::union_of_ts(union_r, preserved_members, None)
                };
                return Some((op_id, running, replaced));
            }
            _ => return None,
        }
    }
}

#[cold]
#[inline(never)]
fn eval_stuck_cond_destructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    nominal_type: &Rc<NominalType>,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    match &nominal_type.nominal_id {
        nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
            if !matches!(
                d,
                Destructor::NormalizeIntersection { .. }
                    | Destructor::SpreadTupleType(_)
                    | Destructor::Substitution { .. }
            ) =>
        {
            if is_chained_running_eval_in_cx(cx, nominal_type)
                && let Some(deferred_id) = canon_stuck_cond_eval_id(cx, nominal_type, d)
            {
                let deferred = running_evaluation_ref(cx, use_op, reason, t, d, deferred_id);
                tout.add(deferred);
                return Ok(());
            }
        }
        nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForConditionalType { .. })
            if is_deferrable_stuck_conditional_destructor(d) =>
        {
            if let Some(canon_id) = canon_stuck_cond_eval_id(cx, nominal_type, d) {
                if let Some(running) = cx.get_evaluated(&canon_id).filter(is_running_eval_type) {
                    tout.add(running);
                    return Ok(());
                }
                let running =
                    running_evaluation_ref(cx, use_op.dupe(), reason, t, d, canon_id.dupe());
                return with_temp_evaluated(cx, canon_id, running, |cx| {
                    eval_destructor_inner(cx, env, trace, use_op, reason, t, d, tout)
                });
            }
        }
        _ => {}
    }
    eval_destructor_inner(cx, env, trace, use_op, reason, t, d, tout)
}

fn narrow_by_constraint<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    constraint: &Type,
    constraint_ts: &[Type],
) -> Result<Type, FlowJsException> {
    match t.deref() {
        TypeInner::AnyT(..) | TypeInner::DefT(_, deref!(DefTInner::EmptyT)) => return Ok(t.dupe()),
        TypeInner::DefT(_, deref!(DefTInner::MixedT(MixedFlavor::MixedEverything, _))) => {
            return Ok(constraint.dupe());
        }
        _ => {}
    }
    if satisfies_constraint_restrictively(cx, env, reason, t, constraint)? {
        return Ok(t.dupe());
    }
    if let TypeInner::UnionT(_, rep) = t.deref() {
        let trace = DepthTrace::rec_trace(trace);
        recursion_check::check(cx, trace)?;
        let mut kept = Vec::new();
        for member in rep.members_iter() {
            for cm in possible_concrete_types_for_inspection(cx, env, Some(trace), reason, member)?
            {
                let narrowed =
                    narrow_by_constraint(cx, env, trace, reason, &cm, constraint, constraint_ts)?;
                if !matches!(
                    narrowed.deref(),
                    TypeInner::DefT(_, deref!(DefTInner::EmptyT))
                ) {
                    kept.push(narrowed);
                }
            }
        }
        return Ok(type_util::union_of_ts(reason.dupe(), kept, None));
    }
    if let TypeInner::GenericT(g) = t.deref() {
        let trace = DepthTrace::rec_trace(trace);
        recursion_check::check(cx, trace)?;
        let bounds =
            possible_concrete_types_for_inspection(cx, env, Some(trace), reason, &g.bound)?;
        let mut kept = Vec::with_capacity(bounds.len());
        for b in &bounds {
            let narrowed =
                narrow_by_constraint(cx, env, trace, reason, b, constraint, constraint_ts)?;
            if !matches!(
                narrowed.deref(),
                TypeInner::DefT(_, deref!(DefTInner::EmptyT))
            ) {
                kept.push(narrowed);
            }
        }
        if kept.is_empty() {
            return Ok(empty_t::why(reason.dupe()));
        }
        let narrowed_bound = type_util::union_of_ts(reason.dupe(), kept, None);
        return Ok(Type::new(TypeInner::GenericT(Box::new(GenericTData {
            reason: g.reason.dupe(),
            name: g.name.dupe(),
            id: g.id.clone(),
            bound: narrowed_bound,
            no_infer: g.no_infer,
        }))));
    }
    let mut is_disjoint = true;
    for c in constraint_ts {
        if !disjoint::intersection_types_disjoint(cx, env, trace, t, c).map_err(
            |err| match err {
                JobError::Canceled(c) => FlowJsException::WorkerCanceled(c),
                JobError::TimedOut(t) => FlowJsException::TimedOut(t),
                JobError::DebugThrow { loc } => FlowJsException::DebugThrow { loc },
            },
        )? {
            is_disjoint = false;
            break;
        }
    }
    if is_disjoint {
        return Ok(empty_t::why(reason.dupe()));
    }
    let rep = match t.deref() {
        TypeInner::IntersectionT(_, rep) => {
            let mut members = rep.members_iter();
            let first = members
                .next()
                .expect("IntersectionT has >= 2 members")
                .dupe();
            let rest: Rc<[Type]> = members.duped().collect();
            inter_rep::make(constraint.dupe(), first, rest)
        }
        _ => inter_rep::make(constraint.dupe(), t.dupe(), Rc::from([])),
    };
    Ok(Type::new(TypeInner::IntersectionT(reason.dupe(), rep)))
}

/// Evaluates `Destructor::Substitution { constraint }`, matching TypeScript's
/// `SubstitutionType` (`instantiateTypeWorker` / `getSubstitutionIntersection`):
/// returns `t` when `constraint` is `any`/`unknown` or `t` already satisfies `constraint`
/// under restrictive instantiation, and narrows `t` by `constraint` otherwise.
fn eval_substitution<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    constraint: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    if matches!(
        t.deref(),
        TypeInner::AnyT(..) | TypeInner::DefT(_, deref!(DefTInner::EmptyT))
    ) {
        tout.add(t.dupe());
        return Ok(());
    }
    let constraint_ts =
        possible_concrete_types_for_inspection(cx, env, Some(trace), reason, constraint)?;
    if constraint_ts.is_empty() {
        tout.add(empty_t::why(reason.dupe()));
        return Ok(());
    }
    if constraint_ts.iter().any(|c| {
        matches!(
            c.deref(),
            TypeInner::AnyT(..)
                | TypeInner::DefT(
                    _,
                    deref!(DefTInner::MixedT(MixedFlavor::MixedEverything, _))
                )
        )
    }) {
        tout.add(t.dupe());
        return Ok(());
    }
    tout.add(narrow_by_constraint(
        cx,
        env,
        trace,
        reason,
        t,
        constraint,
        &constraint_ts,
    )?);
    Ok(())
}

fn satisfies_constraint_restrictively<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    candidate: &Type,
    constraint: &Type,
) -> Result<bool, FlowJsException> {
    let check_env = env.with_restrictive_placeholders();
    let free_vars = type_subst::free_var_finder(cx, None, candidate)
        .union(type_subst::free_var_finder(cx, None, constraint));
    if free_vars.is_empty() {
        return speculative_subtyping_succeeds(cx, &check_env, candidate, constraint);
    }
    let restrictive_candidate =
        type_subst::restrictive_instantiation(cx, reason, &free_vars, candidate.dupe());
    let restrictive_constraint =
        type_subst::restrictive_instantiation(cx, reason, &free_vars, constraint.dupe());
    if !speculative_subtyping_succeeds(
        cx,
        &check_env,
        &restrictive_candidate,
        &restrictive_constraint,
    )? {
        return Ok(false);
    }
    // Flow narrows bare type parameters in place on `GenericT.bound` rather than via a
    // `Substitution` wrapper, so restrictive instantiation strips that narrowing when both
    // sides share the same `GenericId`; check non-restrictive subtyping too so outer
    // narrowing at any nesting depth is preserved.
    speculative_subtyping_succeeds(cx, &check_env, candidate, constraint)
}

/// The values of the possible types of `t`, for `$Values`.
fn values_of_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    for l in possible_concrete_types_for_values(cx, env, Some(trace), reason, t)? {
        match l.deref() {
            TypeInner::DefT(_, deref!(DefTInner::ObjT(o))) => {
                tout.add(flow_js_utils::get_values_type_of_obj_t(
                    cx,
                    o,
                    reason.dupe(),
                ));
            }
            TypeInner::DefT(_, deref!(DefTInner::InstanceT(instance_t))) => {
                let inst = &instance_t.inst;
                tout.add(flow_js_utils::get_values_type_of_instance_t(
                    cx,
                    inst.own_props.dupe(),
                    &inst.inst_dicts,
                    reason.dupe(),
                ));
            }
            TypeInner::DefT(_, deref!(DefTInner::ArrT(arr))) => {
                let elem_t = elemt_of_arrtype(arr);
                tout.add(type_util::mod_reason_of_t(&|_| reason.dupe(), &elem_t));
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                tout.add(flow_js_utils::any_result(&l, reason.dupe()));
            }
            // The values of an intersection are the values of all its members, as its keys are
            // the keys of all its members.
            TypeInner::IntersectionT(_, rep) => {
                let member_reason = reason
                    .dupe()
                    .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
                let mut member_values = vec![];
                for t in rep.members_iter() {
                    let Some(t) =
                        dispatch::object_part_of_member(cx, env, Some(trace), &member_reason, t)?
                    else {
                        continue;
                    };
                    member_values.push(tvar_resolver::collect_and_fully_resolve_where(
                        cx,
                        member_reason.dupe(),
                        |cx, tout| {
                            values_of_type(
                                cx,
                                env,
                                DepthTrace::rec_trace(trace),
                                &member_reason,
                                &t,
                                tout,
                            )
                        },
                    )?);
                }
                tout.add(type_util::union_of_ts(reason.dupe(), member_values, None));
            }
            TypeInner::DefT(_, deref!(DefTInner::EnumObjectT { enum_info, .. })) => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EEnumError(EnumErrorKind::EnumInvalidObjectUtilType(Box::new(
                        EnumInvalidObjectUtilTypeData {
                            operation_loc: reason.loc().dupe(),
                            operation_name: "Values".into(),
                            enum_: EnumReferenceData {
                                loc: type_util::ref_loc_of_t(&l).dupe(),
                                name: enum_info.enum_name().map(Dupe::dupe),
                            },
                        },
                    ))),
                )?;
                tout.add(any_t::error(reason.dupe()));
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        &l,
                        IncompatibleUpperData {
                            loc: reason.loc().dupe(),
                            kind: UpperKind::IncompatibleGetValuesT,
                        },
                        None,
                    ),
                )?;
                tout.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(&l).loc().dupe(),
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn eval_destructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    if let TypeInner::NominalT { nominal_type, .. } = t.deref()
        && matches!(
            nominal_type.nominal_id,
            nominal::Id::StuckEval(
                nominal::StuckEvalKind::StuckEvalForConditionalType { .. }
                    | nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_)
            )
        )
    {
        return eval_stuck_cond_destructor(
            cx,
            env,
            trace,
            use_op,
            reason,
            t,
            nominal_type,
            d,
            tout,
        );
    }
    eval_destructor_inner(cx, env, trace, use_op, reason, t, d, tout)
}

/// Adds the possible types of `t` to `tout`: evaluations evaluated, a `this` instance fixed and a
/// resolved type variable unwrapped, `empty` included. Inlined, as nested evaluations recurse
/// through the concretization.
#[inline(always)]
fn add_lower_bounds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    for t in possible_concrete_types_for_lower_bounds(cx, env, Some(trace), reason, t)? {
        tout.add_including_empty(t);
    }
    Ok(())
}

fn eval_destructor_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    // Normalization concretizes the members of the intersection itself instead of
    // dispatching on the operand like the rest of this function, so we handle it upfront.
    if let Destructor::NormalizeIntersection { check_exact } = d {
        let normalized =
            match Normalizer::new(env, reason).normalize(cx, t, |cx, member_reason, member| {
                possible_concrete_types_for_inspection(cx, env, Some(trace), member_reason, member)
            })? {
                Normalization::Normalized(normalized) => normalized,
                Normalization::InvalidExact(normalized, invalid) => {
                    if *check_exact {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EInvalidExactObjectIntersection(invalid),
                        )?;
                    }
                    normalized
                }
                Normalization::Unchanged => t.dupe(),
            };
        return add_lower_bounds(cx, env, trace, reason, &normalized, tout);
    }

    if let Destructor::MappedType(
        deref!(DestructorMappedTypeData {
            homomorphic: MappedTypeHomomorphicFlag::Unspecialized,
            mapped_type_flags,
            property_type,
            name_type,
            distributive_tparam_name: _,
            strictness_kind,
        }),
    ) = d
    {
        // Non-homomorphic mapped types have their own special resolution code, so they do not fit well
        // into the structure of the rest of this function. We handle them upfront instead.
        let mapped_t = crate::object_kit::mapped_type_of_keys(
            cx,
            env,
            trace,
            use_op.dupe(),
            reason,
            t,
            property_type,
            name_type.as_ref(),
            mapped_type_flags,
            *strictness_kind,
        );
        let mapped_t = mapped_t?;
        tout.add_including_empty(mapped_t);
        return Ok(());
    }

    let destruct_union = |cx: &mut Context<'cx>,
                          f: Option<Box<dyn Fn(Type) -> Type>>,
                          r: Reason,
                          members: Vec<Type>|
     -> Result<(), FlowJsException> {
        let f: Box<dyn Fn(Type) -> Type> = f.unwrap_or_else(|| Box::new(|t| t));
        let destructor = TypeDestructorT::new(TypeDestructorTInner(
            use_op.dupe(),
            reason.dupe(),
            Rc::new(d.clone()),
        ));
        // `resolve_union` puts each member in front of those resolved before it, so rev_map here
        // so we keep the members in the original order.
        let unresolved: Vec<Type> = members
            .into_iter()
            .rev()
            .map(|t| flow_cache::eval::id(cx, f(t), destructor.dupe()))
            .collect();
        let union_t = resolve_union(cx, env, Some(trace), &r, &unresolved, &[])?;
        add_lower_bounds(cx, env, trace, reason, &union_t, tout)
    };

    let destruct_and_preserve_nominal_t = |cx: &mut Context<'cx>,
                                           r: &Reason,
                                           nominal_type: &Rc<NominalType>|
     -> Result<(), FlowJsException> {
        let eval_t = |cx: &mut Context<'cx>, inner_t: &Type| -> Result<Type, FlowJsException> {
            // We have to eagerly evaluate these destructors when possible because
            // various other systems, like type_filter, expect NominalT underlying_t upper_t,
            // and lower_t to be inspectable
            eagerly_eval_destructor_if_resolved(cx, env, trace, use_op.dupe(), reason, inner_t, d)
        };

        let underlying_t = match &nominal_type.underlying_t {
            nominal::UnderlyingT::FullyOpaque => nominal::UnderlyingT::FullyOpaque,
            nominal::UnderlyingT::CustomError(
                deref!(nominal::CustomErrorData {
                    t: inner_t,
                    custom_error_loc,
                }),
            ) => nominal::UnderlyingT::CustomError(Box::new(nominal::CustomErrorData {
                t: eval_t(cx, inner_t)?,
                custom_error_loc: custom_error_loc.dupe(),
            })),
            nominal::UnderlyingT::OpaqueWithLocal { t: inner_t } => {
                nominal::UnderlyingT::OpaqueWithLocal {
                    t: eval_t(cx, inner_t)?,
                }
            }
        };
        let lower_t = match nominal_type.lower_t.as_ref() {
            Some(lt) => Some(eval_t(cx, lt)?),
            None => None,
        };
        let upper_t = match nominal_type.upper_t.as_ref() {
            Some(ut) => Some(eval_t(cx, ut)?),
            None => None,
        };
        let nominal_t = Type::new(TypeInner::NominalT {
            reason: r.dupe(),
            nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                nominal_id: nominal_type.nominal_id.clone(),
                underlying_t,
                lower_t,
                upper_t,
                nominal_type_args: nominal_type.nominal_type_args.dupe(),
            })),
        });
        tout.add(nominal_t);
        Ok(())
    };

    let should_destruct_union = |cx: &mut Context<'cx>| -> bool {
        match d {
            Destructor::ConditionalType(
                deref!(DestructorConditionalTypeData {
                    distributive_tparam_name,
                    ..
                }),
            ) => distributive_tparam_name.is_some(),
            Destructor::Substitution { .. } => false,
            Destructor::ReactDRO(_) if let TypeInner::UnionT(_, rep) = t.deref() => {
                if !rep.is_optimized_finally() {
                    rep.optimize_enum_only(cx, |cx, members| {
                        flow_typing_visitors::type_mapper::union_flatten(cx, members.duped())
                    });
                }
                rep.check_enum().is_none()
            }
            _ => true,
        }
    };

    // A distributive conditional type without `infer` types distributes over the union that the
    // bound of a type parameter evaluates to, such as an indexed access, as over a union written
    // as its bound. When `infer` types are present, a type parameter check type is kept deferred
    // so its upper bound is computed lazily (preferring the distributive constraint when available,
    // and falling back to the default constraint with `infer` types substituted by their bounds).
    let is_conditional_with_infer = matches!(
        d,
        Destructor::ConditionalType(c) if !c.infer_tparams.is_empty()
    );
    let t = &match (t.deref(), d) {
        (TypeInner::GenericT(g), Destructor::ConditionalType(c))
            if c.distributive_tparam_name.is_some()
                && c.infer_tparams.is_empty()
                && matches!(g.bound.deref(), TypeInner::EvalT { .. }) =>
        {
            match possible_concrete_types_for_inspection(cx, env, Some(trace), reason, &g.bound)?
                .as_slice()
            {
                members @ [_, _, ..] => Type::new(TypeInner::GenericT(Box::new(GenericTData {
                    reason: g.reason.dupe(),
                    bound: type_util::union_of_ts(
                        reason_of_t(&g.bound).dupe(),
                        members.to_vec(),
                        None,
                    ),
                    id: g.id.clone(),
                    name: g.name.dupe(),
                    no_infer: g.no_infer,
                }))),
                _ => t.dupe(),
            }
        }
        _ => t.dupe(),
    };
    match (t.deref(), d) {
        (
            TypeInner::GenericT(
                deref!(GenericTData {
                    bound,
                    reason: r,
                    id: g_id,
                    name,
                    no_infer,
                }),
            ),
            _,
        ) if let TypeInner::NominalT { nominal_type, .. } = bound.deref()
            && let nominal::UnderlyingT::OpaqueWithLocal { t: inner_t } =
                &nominal_type.underlying_t
            && matches!(&nominal_type.nominal_id, nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(aloc_id, _)))
                if aloc_id.0.source() == Some(cx.file())) =>
        {
            let new_generic = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                bound: inner_t.dupe(),
                reason: r.dupe(),
                id: g_id.clone(),
                name: name.dupe(),
                no_infer: *no_infer,
            })));
            eval_destructor(cx, env, trace, use_op, reason, &new_generic, d, tout)
        }
        (
            TypeInner::GenericT(
                deref!(GenericTData {
                    bound,
                    reason: r,
                    id: g_id,
                    name,
                    no_infer,
                }),
            ),
            _,
        ) if let TypeInner::NominalT { nominal_type, .. } = bound.deref()
            && let nominal::UnderlyingT::CustomError(
                deref!(nominal::CustomErrorData {
                    t: inner_t,
                    custom_error_loc: _,
                }),
            ) = &nominal_type.underlying_t =>
        {
            let new_generic = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                bound: inner_t.dupe(),
                reason: r.dupe(),
                id: g_id.clone(),
                name: name.dupe(),
                no_infer: *no_infer,
            })));
            eval_destructor(cx, env, trace, use_op, reason, &new_generic, d, tout)
        }
        (
            TypeInner::NominalT {
                reason: r,
                nominal_type,
            },
            Destructor::ReactDRO(_),
        ) => destruct_and_preserve_nominal_t(cx, r, nominal_type),
        (
            TypeInner::NominalT {
                reason: _,
                nominal_type,
            },
            _,
        ) if matches!(&nominal_type.nominal_id, nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(aloc_id, _)))
                    if aloc_id.0.source() == Some(cx.file()))
            && let nominal::UnderlyingT::OpaqueWithLocal { t: inner_t } =
                &nominal_type.underlying_t =>
        {
            eval_destructor(cx, env, trace, use_op, reason, inner_t, d, tout)
        }
        (
            TypeInner::NominalT {
                reason: _,
                nominal_type,
            },
            _,
        ) if matches!(
            &nominal_type.nominal_id,
            nominal::Id::UserDefinedOpaqueTypeId(_)
        ) && let nominal::UnderlyingT::CustomError(
            deref!(nominal::CustomErrorData {
                t: inner_t,
                custom_error_loc: _,
            }),
        ) = &nominal_type.underlying_t =>
        {
            eval_destructor(cx, env, trace, use_op, reason, inner_t, d, tout)
        }
        // Specialize TypeAppTs before evaluating them so that we can handle special
        // cases. Like the union case below. mk_typeapp_instance will return an AnnotT
        // which will be fully resolved using the AnnotT case above.
        (
            TypeInner::GenericT(
                deref!(GenericTData {
                    bound,
                    reason: reason_tapp,
                    id: g_id,
                    name,
                    no_infer,
                }),
            ),
            _,
        ) if let TypeInner::TypeAppT(
            deref!(TypeAppTData {
                reason: _,
                use_op: use_op_tapp,
                type_: c,
                targs,
                from_value,
                use_desc: _,
                strictness_kind,
            }),
        ) = bound.deref() =>
        {
            // As for a type application below, the bound of a type parameter that keeps expanding
            // within its own evaluation would otherwise be expanded until the recursion limit. The
            // bound cut off there gives nothing, as when its expansion reaches the limit while the
            // type parameter waits for a concrete bound.
            let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                env,
                type_app_expansion::Bound::Destructed,
                c,
                targs,
            ) else {
                return Ok(());
            };
            let env = &env;
            let destructor = TypeDestructorT::new(TypeDestructorTInner(
                use_op.dupe(),
                reason.dupe(),
                Rc::new(d.clone()),
            ));
            let specialized_t = mk_typeapp_instance_annot(
                cx,
                env,
                Some(trace),
                use_op_tapp.dupe(),
                reason,
                reason_tapp,
                *from_value,
                None,
                c,
                targs.dupe(),
                *strictness_kind,
            )?;
            let generic_t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                bound: specialized_t,
                name: name.dupe(),
                id: g_id.clone(),
                reason: reason_tapp.dupe(),
                no_infer: *no_infer,
            })));
            let eval_t = flow_cache::eval::id(cx, generic_t, destructor);
            add_lower_bounds(cx, env, trace, reason, &eval_t, tout)
        }
        (
            TypeInner::TypeAppT(
                deref!(TypeAppTData {
                    reason: reason_tapp,
                    use_op: use_op_tapp,
                    type_: c,
                    targs,
                    from_value,
                    use_desc: _,
                    strictness_kind,
                }),
            ),
            _,
        ) => {
            // A type alias that keeps expanding within its own evaluation, like `FlatArray`
            // whose depth argument stays unresolved in an implicit instantiation, would
            // otherwise be expanded until the recursion limit.
            let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                env,
                type_app_expansion::Bound::Destructed,
                c,
                targs,
            ) else {
                tout.add(any_t::error(reason.dupe()));
                return Ok(());
            };
            let env = &env;
            let destructor = TypeDestructorT::new(TypeDestructorTInner(
                use_op.dupe(),
                reason.dupe(),
                Rc::new(d.clone()),
            ));
            let specialized_t = mk_typeapp_instance_annot(
                cx,
                env,
                Some(trace),
                use_op_tapp.dupe(),
                reason,
                reason_tapp,
                *from_value,
                None,
                c,
                targs.dupe(),
                *strictness_kind,
            )?;
            let eval_t = flow_cache::eval::id(cx, specialized_t, destructor);
            add_lower_bounds(cx, env, trace, reason, &eval_t, tout)
        }

        // If we are destructuring a union, evaluating the destructor on the union
        // itself may have the effect of splitting the union into separate lower
        // bounds, which prevents the speculative match process from working.
        // Instead, we preserve the union by pushing down the destructor onto the
        // branches of the unions.
        (TypeInner::UnionT(_, rep), _) if should_destruct_union(cx) => {
            let members: Vec<Type> = rep.members_iter().duped().collect();
            destruct_union(cx, None, reason.dupe(), members)
        }
        (
            TypeInner::GenericT(
                deref!(GenericTData {
                    reason: _,
                    bound,
                    id: g_id,
                    name,
                    no_infer,
                }),
            ),
            _,
        ) if !is_conditional_with_infer
            && let TypeInner::UnionT(_, rep) = bound.deref()
            && should_destruct_union(cx) =>
        {
            let g_id = g_id.clone();
            let name = name.dupe();
            let no_infer = *no_infer;
            let members: Vec<Type> = rep.members_iter().duped().collect();
            destruct_union(
                cx,
                Some(Box::new(move |bound: Type| {
                    Type::new(TypeInner::GenericT(Box::new(GenericTData {
                        reason: reason_of_t(&bound).dupe(),
                        bound,
                        id: g_id.clone(),
                        name: name.dupe(),
                        no_infer,
                    })))
                })),
                reason.dupe(),
                members,
            )
        }
        (TypeInner::AnnotT(r, inner_t, use_desc), _) => {
            let repos_t = helpers::reposition_reason(cx, env, Some(trace), r, *use_desc, inner_t)?;
            let destructor = TypeDestructorT::new(TypeDestructorTInner(
                use_op.dupe(),
                reason.dupe(),
                Rc::new(d.clone()),
            ));
            let eval_t = flow_cache::eval::id(cx, repos_t, destructor);
            add_lower_bounds(cx, env, trace, reason, &eval_t, tout)
        }
        (
            TypeInner::GenericT(
                deref!(GenericTData {
                    bound,
                    reason: r,
                    id: g_id,
                    name,
                    no_infer,
                }),
            ),
            _,
        ) if let TypeInner::AnnotT(_, inner_t, use_desc) = bound.deref() => {
            let desc = if *use_desc { Some(r.desc(false)) } else { None };
            let repos_t = helpers::reposition(
                cx,
                env,
                Some(trace),
                r.loc().dupe(),
                desc,
                r.annot_loc().map(|l| l.dupe()),
                inner_t.dupe(),
            )?;
            let destructor = TypeDestructorT::new(TypeDestructorTInner(
                use_op.dupe(),
                reason.dupe(),
                Rc::new(d.clone()),
            ));
            let generic_t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                reason: r.dupe(),
                id: g_id.clone(),
                name: name.dupe(),
                bound: repos_t,
                no_infer: *no_infer,
            })));
            let eval_t = flow_cache::eval::id(cx, generic_t, destructor);
            add_lower_bounds(cx, env, trace, reason, &eval_t, tout)
        }
        _ => {
            match d {
                // Already handled at the top of this function.
                Destructor::NormalizeIntersection { .. } => {
                    add_lower_bounds(cx, env, trace, reason, t, tout)
                }
                Destructor::IgnoreLiteralIndexerKeys(data) => {
                    for t in
                        possible_concrete_types_for_inspection(cx, env, Some(trace), reason, t)?
                    {
                        let t = crate::indexer_key_kit::eval(cx, reason, data, t)?;
                        add_lower_bounds(cx, env, trace, reason, &t, tout)?;
                    }
                    Ok(())
                }
                Destructor::Substitution { constraint } => {
                    eval_substitution(cx, env, trace, reason, t, constraint, tout)
                }
                Destructor::NonMaybeType => filter_nullish(
                    cx,
                    env,
                    Some(DepthTrace::rec_trace(trace)),
                    reason,
                    t,
                    NullishFilter {
                        maybe: true,
                        keep_ts_void: false,
                    },
                    tout,
                ),
                Destructor::PropertyType { name } => {
                    let reason_op = reason.dupe().replace_desc(None);
                    dispatch::get_prop(
                        cx,
                        env,
                        Some(trace),
                        t,
                        &GetPropTData {
                            use_op: use_op.dupe(),
                            reason: reason.dupe(),
                            id: None,
                            from_annot: true,
                            skip_optional: false,
                            propref: Box::new(flow_typing_type::type_util::mk_named_prop(
                                reason_op,
                                false,
                                name.dupe(),
                            )),
                            tout: tout.dupe(),
                            hint: hint_unavailable(),
                            strictness_kind: cx.type_strictness_kind(),
                        },
                    )
                }
                Destructor::ElementType { index_type } => dispatch::elem_access(
                    cx,
                    env,
                    Some(trace),
                    &use_op,
                    reason,
                    None,
                    index_type,
                    t,
                    &ElemAction::ReadElem(Box::new(ReadElemData {
                        id: None,
                        from_annot: true,
                        skip_optional: false,
                        access_iterables: false,
                        fallback_loc: element_type_fallback_loc(&use_op, index_type),
                        tout: tout.dupe(),
                        strictness_kind: cx.type_strictness_kind(),
                    })),
                ),
                Destructor::OptionalIndexedAccessNonMaybeType { index } => {
                    eval_optional_indexed_access(cx, env, trace, &use_op, reason, index, t, tout)
                }
                Destructor::OptionalIndexedAccessResultType { void_reason } => {
                    let union_t = resolve_union(
                        cx,
                        env,
                        Some(trace),
                        reason,
                        std::slice::from_ref(t),
                        &[void::why(void_reason.dupe())],
                    )?;
                    tout.add_including_empty(union_t);
                    Ok(())
                }
                Destructor::SpreadType(
                    deref!(DestructorSpreadTypeData(
                        options,
                        todo_rev,
                        head_slice,
                        first_operand_loc,
                    )),
                ) => {
                    use flow_typing_type::type_::object;
                    let (head_slice, todo_rev) = crate::indexer_key_kit::decide_spread_slices(
                        cx,
                        head_slice.as_ref(),
                        todo_rev,
                    )?;
                    let acc: flow_data_structure_wrapper::list::FlowOcamlList<
                        object::spread::AccElement,
                    > = match head_slice {
                        Some(x) => flow_data_structure_wrapper::list::FlowOcamlList::unit(
                            object::spread::AccElement::InlineSlice(x),
                        ),
                        None => flow_data_structure_wrapper::list::FlowOcamlList::new(),
                    };
                    let state = object::spread::State {
                        todo_rev,
                        acc,
                        spread_id: flow_common::reason::mk_id() as i32,
                        union_t: None,
                        curr_resolve_idx: 0,
                        curr_operand_loc: first_operand_loc.dupe(),
                    };
                    object_kit::spread_with_env(
                        cx, env, trace, use_op, reason, options, state, t, tout,
                    )
                }
                Destructor::SpreadTupleType(
                    deref!(DestructorSpreadTupleTypeData {
                        reason_tuple,
                        reason_spread: _,
                        spread_loc,
                        inexact,
                        resolved: resolved_rev,
                        unresolved,
                        strictness_kind,
                    }),
                ) => multi_arg_helpers::resolve_spread(
                    cx,
                    env,
                    Some(trace),
                    &use_op,
                    reason_tuple,
                    t,
                    &ResolveSpreadType {
                        rrt_resolved: resolved_rev.dupe(),
                        rrt_unresolved: unresolved.dupe(),
                        rrt_resolve_to: SpreadResolve::ResolveSpreadsToTupleType {
                            id: flow_common::reason::mk_id() as i32,
                            inexact: *inexact,
                            tout: tout.dupe(),
                            strictness_kind: *strictness_kind,
                        },
                        rrt_spread_loc: spread_loc.dupe(),
                    },
                ),
                Destructor::ReactCheckComponentConfig { props } => {
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::ReactCheckComponentConfig {
                            props: props.clone(),
                        },
                        t,
                        tout,
                    )
                }
                Destructor::RestType(options, t_prime) => {
                    use flow_typing_type::type_::object;
                    let state = object::rest::State::One(t_prime.dupe());
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::Rest(Box::new((options.clone(), state))),
                        t,
                        tout,
                    )
                }
                Destructor::ExactType => {
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::MakeExact,
                        t,
                        tout,
                    )
                }
                Destructor::ReadOnlyType => {
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::ReadOnly,
                        t,
                        tout,
                    )
                }
                Destructor::ReactDRO(deref!(react_dro)) => {
                    deep_read_only(cx, env, trace, reason, t, react_dro, tout)
                }
                Destructor::PartialType => {
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::Partial,
                        t,
                        tout,
                    )
                }
                Destructor::RequiredType => {
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::Required,
                        t,
                        tout,
                    )
                }
                Destructor::ValuesType => values_of_type(cx, env, trace, reason, t, tout),
                Destructor::ConditionalType(conditional) => dispatch::conditional_type(
                    cx,
                    env,
                    trace,
                    &use_op,
                    reason,
                    t,
                    conditional,
                    tout,
                ),
                Destructor::TypeMap(TypeMap::ObjectKeyMirror) => {
                    eval_object_key_mirror(cx, env, trace, &use_op, reason, t, tout)
                }
                Destructor::ReactElementConfigType => dispatch::react_kit(
                    cx,
                    env,
                    Some(trace),
                    &use_op,
                    reason,
                    t,
                    &react::Tool::GetConfig { tout: tout.dupe() },
                ),
                Destructor::MappedType(
                    deref!(DestructorMappedTypeData {
                        property_type,
                        name_type,
                        mapped_type_flags,
                        homomorphic,
                        distributive_tparam_name,
                        strictness_kind,
                    }),
                ) => {
                    let (property_type, name_type, homomorphic) =
                        flow_js_utils::substitute_mapped_type_distributive_tparams(
                            cx,
                            Some(use_op.dupe()),
                            distributive_tparam_name.clone(),
                            property_type.dupe(),
                            name_type.clone(),
                            homomorphic.dupe(),
                            t.dupe(),
                        );
                    let selected_keys_opt = match &homomorphic {
                        MappedTypeHomomorphicFlag::SemiHomomorphic(t) => Some(t.dupe()),
                        _ => None,
                    };
                    use flow_typing_type::type_::object;
                    object_kit_helpers::object_kit(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::ObjectMap(Box::new(ObjectToolObjectMapData {
                            prop_type: property_type,
                            name_type,
                            mapped_type_flags: *mapped_type_flags,
                            selected_keys_opt,
                            strictness_kind: *strictness_kind,
                        })),
                        t,
                        tout,
                    )
                }
                Destructor::EnumType => {
                    for enum_t in eval_enum_type(cx, env, trace, reason, t, t)? {
                        tout.add(enum_t);
                    }
                    Ok(())
                }
            }
        }
    }
}

/// `$Enum<enum_value_t>` for the part `t` of `enum_value_t`: each enum value type that `t`
/// concretizes to becomes its enum object, with the values `enum_value_t`, and each member of an
/// intersection is mapped this way. Other types are kept as they are.
fn eval_enum_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    enum_value_t: &Type,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types_for_enum_exhaustive_check(cx, env, Some(trace), reason, t)?
        .into_iter()
        .map(|concrete_t| match concrete_t.deref() {
            TypeInner::DefT(enum_reason, def_t)
                if let DefTInner::EnumValueT(enum_info) = def_t.deref() =>
            {
                Ok(Type::new(TypeInner::DefT(
                    enum_reason.dupe(),
                    DefT::new(DefTInner::EnumObjectT {
                        enum_value_t: enum_value_t.dupe(),
                        enum_info: enum_info.dupe(),
                    }),
                )))
            }
            TypeInner::IntersectionT(r, rep) => {
                let mut members = rep
                    .members_iter()
                    .map(|member| {
                        let ts = eval_enum_type(cx, env, trace, reason, enum_value_t, member)?;
                        Ok(type_util::union_of_ts(reason_of_t(member).dupe(), ts, None))
                    })
                    .collect::<Result<Vec<_>, FlowJsException>>()?
                    .into_iter();
                Ok(match (members.next(), members.next()) {
                    (Some(t0), Some(t1)) => Type::new(TypeInner::IntersectionT(
                        r.dupe(),
                        rep.with_members(t0, t1, members.collect()),
                    )),
                    _ => concrete_t.dupe(),
                })
            }
            _ => Ok(concrete_t),
        })
        .collect()
}

/// `$KeyMirror<t>`: the object with the properties of `t`, each typed as its own key. An
/// intersection is mirrored by the first of its members that can be. Nothing is added to `tout`
/// unless all of `t` is mirrored, so a failed speculation branch leaves no partial mirror behind.
fn eval_object_key_mirror<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    let mirrors = TypeCollector::create();
    for t in all_possible_concrete_types(cx, env, Some(trace), reason, t)? {
        match t.deref() {
            TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => {
                mirrors.add(flow_js_utils::untyped_any_result(&t, reason.dupe()));
            }
            TypeInner::DefT(_, def_t) if let DefTInner::ObjT(o) = def_t.deref() => {
                mirrors.add(flow_js_utils::obj_key_mirror(cx, env, o, reason));
            }
            TypeInner::IntersectionT(r, rep) => {
                let mirrors = &mirrors;
                let member_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        let member = member.dupe();
                        let member_use_op = member_use_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            eval_object_key_mirror(
                                cx,
                                env,
                                trace,
                                &member_use_op,
                                reason,
                                &member,
                                mirrors,
                            )
                        }) as _
                    })
                    .collect();
                let any_loc = r.loc().dupe();
                speculation_kit::try_custom(
                    cx,
                    env,
                    Some(use_op.dupe()),
                    None,
                    Some(Box::new(move |_: &mut Context<'cx>, _: &FlowJsEnv| {
                        mirrors.add(any_t::at(AnySource::AnyError(None), any_loc));
                        Ok(())
                    })),
                    reason.loc().dupe(),
                    cases,
                )?;
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        &t,
                        IncompatibleUpperData {
                            loc: reason.loc().dupe(),
                            kind: UpperKind::IncompatibleMapTypeTObject,
                        },
                        Some(use_op.dupe()),
                    ),
                )?;
                mirrors.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(&t).loc().dupe(),
                ));
            }
        }
    }
    for t in mirrors.collect_to_vec() {
        tout.add(t);
    }
    Ok(())
}

/// The non-maybe step of an optional indexed access type `T?.[K]`.
fn eval_optional_indexed_access<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    index: &OptionalIndexedAccessIndex,
    t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    for t in possible_concrete_types_for_optional_chain(cx, env, Some(trace), reason, t)? {
        match t.deref() {
            TypeInner::DefT(_, def_t)
                if matches!(
                    def_t.deref(),
                    DefTInner::VoidT(_) | DefTInner::TsVoidT | DefTInner::NullT(_)
                ) => {}
            TypeInner::IntersectionT(r, rep) => {
                let speculation_use_op =
                    VirtualUseOp::op(VirtualRootUseOp::Speculation(Arc::new(use_op.dupe())));
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        let speculation_use_op = speculation_use_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            let member_tout = TypeCollector::create();
                            eval_optional_indexed_access(
                                cx,
                                env,
                                trace,
                                &speculation_use_op,
                                reason,
                                index,
                                member,
                                &member_tout,
                            )?;
                            for t in member_tout.collect_to_vec() {
                                tout.add(t);
                            }
                            Ok(())
                        }) as _
                    })
                    .collect();
                let any = any_t::at(AnySource::AnyError(None), r.loc().dupe());
                speculation_kit::try_custom(
                    cx,
                    env,
                    Some(use_op.dupe()),
                    None,
                    Some(Box::new(move |_, _| {
                        tout.add(any);
                        Ok(())
                    })),
                    reason.loc().dupe(),
                    cases,
                )?;
            }
            _ => match index {
                OptionalIndexedAccessIndex::OptionalIndexedAccessStrLitIndex(name) => {
                    let reason_op = reason.dupe().replace_desc(None);
                    dispatch::get_prop(
                        cx,
                        env,
                        Some(trace),
                        &t,
                        &GetPropTData {
                            use_op: use_op.dupe(),
                            reason: reason.dupe(),
                            id: None,
                            from_annot: true,
                            skip_optional: false,
                            propref: Box::new(mk_named_prop(reason_op, true, name.dupe())),
                            tout: tout.dupe(),
                            hint: hint_unavailable(),
                            strictness_kind: cx.type_strictness_kind(),
                        },
                    )?;
                }
                OptionalIndexedAccessIndex::OptionalIndexedAccessTypeIndex(key_t) => {
                    dispatch::elem_access(
                        cx,
                        env,
                        Some(trace),
                        use_op,
                        reason,
                        None,
                        key_t,
                        &t,
                        &ElemAction::ReadElem(Box::new(ReadElemData {
                            id: None,
                            from_annot: true,
                            skip_optional: false,
                            access_iterables: false,
                            fallback_loc: element_type_fallback_loc(use_op, key_t),
                            tout: tout.dupe(),
                            strictness_kind: cx.type_strictness_kind(),
                        })),
                    )?;
                }
            },
        }
    }
    Ok(())
}

fn element_type_fallback_loc(use_op: &UseOp, index_type: &Type) -> Option<ALoc> {
    let mut cur = index_type;
    while let TypeInner::AnnotT(_, inner, _) = cur.deref() {
        cur = inner;
    }
    if let TypeInner::OpenT(tvar) = cur.deref()
        && let Some(implicit) = tvar.implicit_type_param()
    {
        return implicit.targ_loc.dupe();
    }
    if let TypeInner::AnnotT(r, _, _) = index_type.deref() {
        return Some(r.loc().dupe());
    }
    let mut cur_op = use_op;
    loop {
        match flow_typing_type::type_::root_of_use_op(cur_op) {
            VirtualRootUseOp::Speculation(inner) => cur_op = inner,
            VirtualRootUseOp::IndexedTypeAccess(data) => return Some(data.index_loc.dupe()),
            _ => return None,
        }
    }
}

pub(super) fn eagerly_eval_destructor_if_resolved<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
) -> Result<Type, FlowJsException> {
    let tout = TypeCollector::create();
    eval_destructor(cx, env, trace, use_op.dupe(), reason, t, d, &tout)?;
    let result = tout
        .union_opt(reason.dupe())
        .unwrap_or_else(|| crate::tvar_resolver::default_no_lowers(reason));
    if !type_subst::free_var_finder(cx, None, t).is_empty()
        || !type_subst::free_var_finder_in_destructor(cx, None, d).is_empty()
    {
        Ok(crate::tvar_resolver::mk_fully_resolved_of_type(
            cx,
            reason.dupe(),
            result,
        ))
    } else {
        singleton_concrete_type_for_inspection(cx, env, Some(trace), reason, &result)
    }
}

pub(super) fn mk_possibly_evaluated_destructor_for_annotations<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: eval::Id,
) -> Result<Type, FlowJsException> {
    let eval_t = Type::new(TypeInner::EvalT {
        type_: t.dupe(),
        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
            use_op.dupe(),
            reason.dupe(),
            Rc::new(d.clone()),
        )),
        id: id.dupe(),
    });
    if cx.get_evaluated(&id).is_none() {
        if flow_js_utils::tvar_visitors::has_placeholders(cx, &eval_t) {
            panic!(
                "There are placeholders in the evaluated type from annotations: {}",
                flow_typing_debug::dump_t(Some(3), cx, &eval_t)
            );
        }

        if type_subst::free_var_finder(cx, None, &eval_t).is_empty() {
            let trace = DepthTrace::dummy_trace();
            let use_op_clone = use_op.dupe();
            let reason_clone = reason.dupe();
            let d_clone = d.clone();
            let evaluation_error = Rc::new(RefCell::new(None));
            let evaluation_error_for_map = Rc::clone(&evaluation_error);
            let eval_t_fallback = eval_t.dupe();
            let id_for_map = id.dupe();
            let force_post_component = cx.id() == cx.annot_error_dst();
            let result = flow_js_utils::map_on_resolved_type(
                cx,
                reason.dupe(),
                force_post_component,
                t.dupe(),
                move |cx, t| -> Result<Type, flow_utils_concurrency::job_error::JobError> {
                    let env = &FlowJsEnv::entry();
                    match crate::tvar_resolver::collect_and_fully_resolve_where(
                        cx,
                        reason_clone.dupe(),
                        |cx, tout| {
                            run_evaluation(
                                cx,
                                use_op_clone.dupe(),
                                &reason_clone,
                                &t,
                                &d_clone,
                                &id_for_map,
                                |cx| {
                                    evaluate_type_destructor(
                                        cx,
                                        env,
                                        trace,
                                        use_op_clone.dupe(),
                                        &reason_clone,
                                        &t,
                                        &d_clone,
                                        tout,
                                    )
                                },
                            )
                        },
                    ) {
                        Ok(result) => Ok(result),
                        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
                        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
                        Err(FlowJsException::DebugThrow { loc }) => {
                            Err(JobError::DebugThrow { loc })
                        }
                        Err(err) => {
                            *evaluation_error_for_map.borrow_mut() = Some(err);
                            Ok(eval_t_fallback.dupe())
                        }
                    }
                },
            );
            if evaluation_error.borrow().is_none() {
                cx.add_evaluated(id, result);
            }
        } else {
            let evaluation_error: Rc<RefCell<Option<FlowJsException>>> =
                Rc::new(RefCell::new(None));
            let mut try_evaluate = |stuck_eval_kind: nominal::StuckEvalKind,
                                    stuck_eval_targs: Vec<Type>,
                                    upper_t: Option<Type>| {
                let trace = DepthTrace::dummy_trace();
                let use_op_for_map = use_op.dupe();
                let reason_for_map = reason.dupe();
                let d_for_map = d.clone();
                let stuck_eval_kind_for_map = stuck_eval_kind.clone();
                let stuck_eval_targs_for_map = stuck_eval_targs.clone();
                let upper_t_for_map = upper_t.clone();
                let evaluation_error_for_map = Rc::clone(&evaluation_error);
                let eval_t_fallback = eval_t.dupe();
                let id_for_map = id.dupe();
                let force_post_component = cx.id() == cx.annot_error_dst();
                let result = flow_js_utils::map_on_resolved_type(
                    cx,
                    reason.dupe(),
                    force_post_component,
                    t.dupe(),
                    move |cx, t_resolved| -> Result<
                        Type,
                        flow_utils_concurrency::job_error::JobError,
                    > {
                        let env = &FlowJsEnv::entry();
                        let use_op = use_op_for_map.dupe();
                        let reason = reason_for_map.dupe();
                        let d = d_for_map.clone();
                        let stuck_eval_kind = stuck_eval_kind_for_map.clone();
                        let stuck_eval_targs = stuck_eval_targs_for_map.clone();
                        let upper_t = upper_t_for_map.clone();
                        match crate::tvar_resolver::collect_and_fully_resolve_where(
                            cx,
                            reason.dupe(),
                            |cx, tout| {
                                let use_op_spec = use_op.dupe();
                                let reason_spec = reason.dupe();
                                let t_spec = t_resolved.dupe();
                                let d_spec = d.clone();
                                let tout_spec = tout.dupe();
                                let result = run_evaluation(
                                    cx,
                                    use_op.dupe(),
                                    &reason,
                                    &t_resolved,
                                    &d,
                                    &id_for_map,
                                    |cx| {
                                        crate::speculation_kit::try_singleton_custom_throw_on_failure(
                                            cx, env,
                                            Box::new(move |cx, env: &FlowJsEnv| {
                                                evaluate_type_destructor(
                                                    cx, env,
                                                    trace,
                                                    use_op_spec,
                                                    &reason_spec,
                                                    &t_spec,
                                                    &d_spec,
                                                    &tout_spec,
                                                )?;
                                                Ok(())
                                            }),
                                        )
                                    },
                                );
                                match result {
                                    Ok(()) => Ok(()),
                                    // WorkerCanceled, TimedOut, and DebugThrow
                                    // must escape — re-raise so the outer fn
                                    // surfaces them instead of building a
                                    // stuck nominal fallback. See plan.md
                                    // §"JobError".
                                    Err(FlowJsException::WorkerCanceled(c)) => {
                                        Err(FlowJsException::WorkerCanceled(c))
                                    }
                                    Err(FlowJsException::TimedOut(t)) => {
                                        Err(FlowJsException::TimedOut(t))
                                    }
                                    Err(FlowJsException::DebugThrow { loc }) => {
                                        Err(FlowJsException::DebugThrow { loc })
                                    }
                                    Err(FlowJsException::Speculative(_))
                                    | Err(FlowJsException::SpeculationSingletonError)
                                    | Err(FlowJsException::LimitExceeded) => {
                                        let nominal_type_args: Rc<
                                            [(SubstName, Reason, Type, Option<Polarity>)],
                                        > = stuck_eval_targs
                                            .iter()
                                            .enumerate()
                                            .map(|(i, t_arg)| {
                                                (
                                                    SubstName::synthetic(
                                                        i.to_string().into(),
                                                        None,
                                                        vec![],
                                                    ),
                                                    reason_of_t(t_arg).dupe(),
                                                    t_arg.dupe(),
                                                    Some(Polarity::Neutral),
                                                )
                                            })
                                            .collect();
                                        let stuck = Type::new(TypeInner::NominalT {
                                            reason: reason.dupe(),
                                            nominal_type: Rc::new(NominalType::new(
                                                NominalTypeInner {
                                                    nominal_id: nominal::Id::StuckEval(
                                                        stuck_eval_kind.clone(),
                                                    ),
                                                    underlying_t: nominal::UnderlyingT::FullyOpaque,
                                                    lower_t: None,
                                                    upper_t: upper_t.dupe(),
                                                    nominal_type_args,
                                                },
                                            )),
                                        });
                                        tout.add(stuck);
                                        Ok(())
                                    }
                                }
                            },
                        ) {
                            Ok(result) => Ok(result),
                            Err(FlowJsException::WorkerCanceled(c)) => {
                                Err(JobError::Canceled(c))
                            }
                            Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
                            Err(FlowJsException::DebugThrow { loc }) => {
                                Err(JobError::DebugThrow { loc })
                            }
                            Err(err) => {
                                *evaluation_error_for_map.borrow_mut() = Some(err);
                                Ok(eval_t_fallback.dupe())
                            }
                        }
                    },
                );
                if evaluation_error.borrow().is_none() {
                    cx.add_evaluated(id.dupe(), result);
                }
            };

            match d {
                // For the following generic EvalTs, if they can be successfully
                // evaluated, then we will take that as the eval result. While it's certainly unsafe
                // (See https://fburl.com/flow-generic-indexed-access-unsafe), TS has the same issue, and
                // too much code already depends on the broken behavior.
                //
                //  However, if they cannot be successfully evaluated, we should turn them into the stuck form
                // (e.g. `T['foo']`) where `T` has no upper bound)
                Destructor::NonMaybeType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForNonMaybeType,
                        vec![t.dupe()],
                        Some(t.dupe()),
                    );
                }
                Destructor::PropertyType { name } => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForPropertyType {
                            name: Box::new(name.dupe()),
                        },
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::ElementType { index_type } => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForElementType,
                        vec![t.dupe(), index_type.dupe()],
                        None,
                    );
                }
                Destructor::OptionalIndexedAccessNonMaybeType {
                    index: OptionalIndexedAccessIndex::OptionalIndexedAccessStrLitIndex(name),
                } => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForOptionalIndexedAccessWithStrLitIndexNonMaybeType {
                            name: Box::new(name.dupe()),
                        },
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::OptionalIndexedAccessNonMaybeType {
                    index: OptionalIndexedAccessIndex::OptionalIndexedAccessTypeIndex(index),
                } => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForOptionalIndexedAccessWithTypeIndexNonMaybeType,
                        vec![t.dupe(), index.dupe()],
                        None,
                    );
                }
                Destructor::OptionalIndexedAccessResultType { void_reason: _ } => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForOptionalIndexedAccessResultType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::ExactType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForExactType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::ReadOnlyType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForReadOnlyType,
                        vec![t.dupe()],
                        Some(t.dupe()),
                    );
                }
                Destructor::PartialType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForPartialType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::RequiredType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForRequiredType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::ValuesType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForValuesType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::TypeMap(TypeMap::ObjectKeyMirror) => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForKeyMirrorType,
                        vec![t.dupe()],
                        None,
                    );
                }
                Destructor::ReactDRO(deref!(ReactDro(_loc, dro_type))) => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForReactDRO(dro_type.clone()),
                        vec![t.dupe()],
                        Some(t.dupe()),
                    );
                }
                Destructor::EnumType => {
                    try_evaluate(
                        nominal::StuckEvalKind::StuckEvalForEnumType,
                        vec![t.dupe()],
                        None,
                    );
                }
                _ => {}
            }
        }
    }
    Ok(eval_t)
}
