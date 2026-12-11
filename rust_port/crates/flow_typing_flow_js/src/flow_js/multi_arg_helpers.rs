/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::VecDeque;

use flow_typing_errors::error_message::EFunctionCallExtraArgData;
use flow_typing_errors::error_message::ETupleInvalidTypeSpreadData;
use flow_typing_errors::intermediate_error_types::FunctionReferenceData;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ArrRestTData;
use flow_typing_type::type_::ArrayLiteralKind;
use flow_typing_type::type_::FunMissingArgData;
use flow_typing_type::type_::FunParamData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ResolveSpreadTData;
use flow_typing_type::type_::ResolvedArgData;
use flow_typing_type::type_::ResolvedSpreadArgData;
use flow_typing_type::type_::TupleViewKind;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::type_collector::TypeCollector;

use super::helpers::*;
use super::*;

// subtyping a sequence of arguments with a sequence of parameters

pub(super) fn multiflow_call<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    args: &[CallArg],
    ft: &FunType,
) -> Result<(), FlowJsException> {
    let resolve_to = SpreadResolve::ResolveSpreadsToMultiflowCallFull(
        flow_common::reason::mk_id() as i32,
        Box::new(ft.clone()),
    );
    resolve_call_list(
        cx,
        env,
        Some(trace),
        use_op,
        reason_op,
        args.to_vec(),
        resolve_to,
    )
}

pub(super) fn multiflow_subtype<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: VirtualUseOp<ALoc>,
    reason: &Reason,
    call_args: &[CallArg],
    funtype: &FunType,
) -> Result<(), FlowJsException> {
    let resolve_to = SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(
        flow_common::reason::mk_id() as i32,
        Box::new(funtype.clone()),
    );
    resolve_call_list(
        cx,
        env,
        Some(trace),
        use_op,
        reason,
        call_args.to_vec(),
        resolve_to,
    )
}

pub(super) fn multiflow_full<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    is_strict: bool,
    def_reason: &Reason,
    ft: &FunType,
    spread_arg: &Option<(Reason, ArrType, Option<GenericId>)>,
    rest_param: &Option<FunRestParam>,
    arglist: Vec<(Type, Option<GenericId>)>,
    parlist: Vec<FunParam>,
) -> Result<(), FlowJsException> {
    let parlist_len = parlist.len();
    let unused_parameters = multiflow_args(
        cx,
        env,
        trace,
        use_op.dupe(),
        reason_op,
        is_strict,
        def_reason,
        ft,
        spread_arg,
        rest_param,
        arglist,
        parlist,
    )?;
    if unused_parameters.is_empty() {
        return Ok(());
    }
    let def_t = flow_js_utils::type_or_type_desc_for_error(&Type::new(TypeInner::DefT(
        def_reason.dupe(),
        DefT::new(DefTInner::FunT(
            dummy_static(def_reason.dupe()),
            Rc::new(ft.clone()),
        )),
    )));
    for (n, param) in ((parlist_len as i32) - (unused_parameters.len() as i32) + 1..)
        .zip(unused_parameters.iter())
    {
        let use_op = VirtualUseOp::frame(
            VirtualFrameUseOp::FunMissingArg(Box::new(FunMissingArgData {
                n,
                op: reason_op.dupe(),
                def: def_reason.dupe(),
                def_t: def_t.clone(),
            })),
            use_op.dupe(),
        );
        rec_flow(
            cx,
            env,
            trace,
            (
                &void::why(reason_op.dupe()),
                &type_util::slot_use_t(use_op, param.t.dupe(), param.optional),
            ),
        )?;
    }
    Ok(())
}

fn multiflow_args<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    is_strict: bool,
    def_reason: &Reason,
    ft: &FunType,
    spread_arg: &Option<(Reason, ArrType, Option<GenericId>)>,
    rest_param: &Option<FunRestParam>,
    arglist: Vec<(Type, Option<GenericId>)>,
    parlist: Vec<FunParam>,
) -> Result<Vec<FunParam>, FlowJsException> {
    use flow_common::error_ref::FunctionReferenceKind;
    use flow_typing_type::type_::elemt_of_arrtype;

    let is_record_constructor =
        ft.function_reference_kind == FunctionReferenceKind::RecordConstructor;

    fn multiflow_non_spreads<'cx>(
        cx: &mut Context<'cx>,
        use_op: &UseOp,
        is_record_constructor: bool,
        n: i32,
        mut arglist: VecDeque<(Type, Option<GenericId>)>,
        mut parlist: VecDeque<FunParam>,
    ) -> (
        Vec<(Type, UseT<Cx>)>,
        VecDeque<(Type, Option<GenericId>)>,
        VecDeque<FunParam>,
    ) {
        match (arglist.front(), parlist.front()) {
            (_, None) | (None, _) => (vec![], arglist, parlist),
            (Some(_), Some(_)) => {
                let (tin, _generic) = arglist.pop_front().unwrap();
                let FunParam {
                    name,
                    t: tout,
                    optional,
                } = parlist.pop_front().unwrap();

                let tout_use = {
                    let mut use_op = VirtualUseOp::frame(
                        VirtualFrameUseOp::FunParam(Box::new(FunParamData {
                            n,
                            name: name.dupe(),
                            lower: reason_of_t(&tin).dupe(),
                            upper: reason_of_t(&tout).dupe(),
                            lower_t: flow_js_utils::type_or_type_desc_for_error(&tin),
                            upper_t: flow_js_utils::type_or_type_desc_for_error(
                                &type_util::slot_value_t(&tout, optional),
                            ),
                        })),
                        use_op.dupe(),
                    );
                    if is_record_constructor {
                        use_op = VirtualUseOp::frame(VirtualFrameUseOp::RecordConstructor, use_op);
                    }
                    type_util::slot_use_t(use_op, tout.dupe(), optional)
                };
                let (mut used_pairs, unused_arglist, unused_parlist) = multiflow_non_spreads(
                    cx,
                    use_op,
                    is_record_constructor,
                    n + 1,
                    arglist,
                    parlist,
                );
                let par_def_loc = reason_of_t(&tout).def_loc().dupe();
                cx.add_missing_local_annot_lower_bound(par_def_loc, tin.dupe());
                used_pairs.push((tin, tout_use));
                (used_pairs, unused_arglist, unused_parlist)
            }
        }
    }

    // Handle all the non-spread arguments and all the non-rest parameters
    let original_parlist_len = parlist.len();
    let (mut used_pairs, unused_arglist, unused_parlist) = multiflow_non_spreads(
        cx,
        &use_op,
        is_record_constructor,
        1,
        VecDeque::from(arglist),
        VecDeque::from(parlist),
    );
    used_pairs.reverse();
    // If there is a spread argument, it will consume all the unused parameters
    let (used_pairs, unused_parlist) = match spread_arg {
        None => (used_pairs, unused_parlist),
        Some((reason, arrtype, _)) => {
            let spread_arg_elemt = elemt_of_arrtype(arrtype);
            let mut all_pairs = used_pairs;
            for param in &unused_parlist {
                let mut use_op = VirtualUseOp::frame(
                    VirtualFrameUseOp::FunRestParam {
                        lower: reason.dupe(),
                        upper: reason_of_t(&param.t).dupe(),
                    },
                    use_op.dupe(),
                );
                if is_record_constructor {
                    use_op = VirtualUseOp::frame(VirtualFrameUseOp::RecordConstructor, use_op);
                }
                all_pairs.push((
                    spread_arg_elemt.dupe(),
                    type_util::slot_use_t(use_op, param.t.dupe(), param.optional),
                ));
            }
            (all_pairs, VecDeque::new())
        }
    };

    // If there is a rest parameter, it will consume all the unused arguments
    match rest_param {
        None => {
            if is_strict {
                if let Some((first_unused_arg, _)) = unused_arglist.front() {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EFunctionCallExtraArg(Box::new(EFunctionCallExtraArgData {
                            loc: reason_of_t(first_unused_arg).loc().dupe(),
                            function_reference: FunctionReferenceData {
                                loc: def_reason.loc().dupe(),
                                kind: ft.function_reference_kind,
                            },
                            param_count: original_parlist_len as i32,
                            use_op: use_op.dupe(),
                        })),
                    )?;
                }
            }

            // Flow the args and params after we add the EFunctionCallExtraArg error.
            // This improves speculation error reporting.
            for (tin, tout) in &used_pairs {
                rec_flow(cx, env, trace, (tin, tout))?;
            }

            Ok(Vec::from(unused_parlist))
        }
        Some(FunRestParam(_, loc, rest_param_t)) => {
            for (tin, tout) in &used_pairs {
                rec_flow(cx, env, trace, (tin, tout))?;
            }
            let rest_reason = reason_of_t(rest_param_t);
            let orig_rest_reason = rest_reason.dupe().reposition(loc.dupe());

            let mut rev_elems: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> =
                flow_data_structure_wrapper::list::FlowOcamlList::new();
            for (arg, generic) in unused_arglist.iter() {
                let reason = flow_common::reason::mk_reason(None, reason_of_t(arg).loc().dupe());
                rev_elems.push_front(UnresolvedParam::UnresolvedArg(Box::new(UnresolvedArgData(
                    flow_typing_type::type_util::mk_tuple_element(
                        reason,
                        arg.dupe(),
                        None,
                        false,
                        Polarity::Neutral,
                    ),
                    generic.clone(),
                ))));
            }

            if spread_arg.is_none() {
                let i = rev_elems.len() as i32;
                let rest_param_t = rest_param_t.dupe();
                let use_op = use_op.dupe();
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        &rest_param_t,
                        &UseT::new(UseTInner::ArrRestT(Box::new(ArrRestTData {
                            literal: false,
                            use_op: use_op.dupe(),
                            reason: orig_rest_reason.dupe(),
                            index: i,
                            tout: TypeCollector::create(),
                        }))),
                    ),
                )?;
            }
            let elems: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> =
                match spread_arg {
                    None => {
                        let mut e = rev_elems;
                        e.reverse();
                        e
                    }
                    Some((reason, arrtype, generic)) => {
                        let mut spread_array = Type::new(TypeInner::DefT(
                            reason.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(arrtype.clone()))),
                        ));
                        if let Some(id) = generic {
                            spread_array = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                                id: id.clone(),
                                bound: spread_array,
                                reason: reason.dupe(),
                                name: id.subst_name(),
                                no_infer: false,
                            })));
                        }
                        let mut result = flow_data_structure_wrapper::list::FlowOcamlList::unit(
                            UnresolvedParam::UnresolvedSpreadArg(Box::new((spread_array, None))),
                        );
                        for elem in rev_elems.iter() {
                            result.push_front(elem.clone());
                        }
                        result
                    }
                };
            {
                let tout = resolve_spread_list(
                    cx,
                    env,
                    use_op.dupe(),
                    reason_op,
                    elems.dupe(),
                    ArrLiteral::Literal,
                    true,
                    ArrayLiteralKind::RestArguments,
                )?;
                let use_op = VirtualUseOp::frame(
                    VirtualFrameUseOp::FunRestParam {
                        lower: reason_of_t(&tout).dupe(),
                        upper: reason_of_t(rest_param_t).dupe(),
                    },
                    use_op.dupe(),
                );
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        &tout,
                        &UseT::new(UseTInner::UseT(use_op, rest_param_t.dupe())),
                    ),
                )?;
            }
            Ok(Vec::from(unused_parlist))
        }
    }
}

pub(super) fn resolve_call_list<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason_op: &Reason,
    args: Vec<CallArg>,
    resolve_to: SpreadResolve,
) -> Result<(), FlowJsException> {
    let unresolved: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> = args
        .iter()
        .map(|arg| match arg.deref() {
            CallArgInner::Arg(t) => {
                let reason = flow_common::reason::mk_reason(None, loc_of_t(t).dupe());
                UnresolvedParam::UnresolvedArg(Box::new(UnresolvedArgData(
                    flow_typing_type::type_util::mk_tuple_element(
                        reason,
                        t.dupe(),
                        None,
                        false,
                        Polarity::Neutral,
                    ),
                    None,
                )))
            }
            CallArgInner::SpreadArg(deref!((t, loc))) => {
                UnresolvedParam::UnresolvedSpreadArg(Box::new((t.dupe(), loc.dupe())))
            }
        })
        .collect();
    resolve_spread_list_rec(
        cx,
        env,
        trace,
        use_op,
        reason_op,
        flow_data_structure_wrapper::list::FlowOcamlList::new(),
        unresolved,
        resolve_to,
    )
}

fn merge_spread_array_elems<'cx>(cx: &mut Context<'cx>, reason_op: &Reason, types: &mut [Type]) {
    let elem_ts: Vec<Type> = types
        .iter()
        .filter_map(|t| match t.deref() {
            TypeInner::DefT(_, deref!(DefTInner::ArrT(deref!(ArrType::ArrayAT(d))))) => {
                Some(d.elem_t.dupe())
            }
            TypeInner::GenericT(deref!(GenericTData { bound, .. })) => match bound.deref() {
                TypeInner::DefT(_, deref!(DefTInner::ArrT(deref!(ArrType::ArrayAT(d))))) => {
                    Some(d.elem_t.dupe())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    if elem_ts.len() < 2 {
        return;
    }
    let mut lowers = Vec::new();
    flow_js_utils::collect_lowers(true, cx, &mut BTreeSet::new(), &mut lowers, elem_ts);
    let mut tset = type_util::type_ex_set::empty();
    for t in lowers {
        if let TypeInner::UnionT(_, rep) = t.deref() {
            for m in rep.members_iter() {
                type_util::type_ex_set::add(m.dupe(), &mut tset);
            }
        } else {
            type_util::type_ex_set::add(t, &mut tset);
        }
    }
    let elem_t = tvar_resolver::mk_fully_resolved_of_types(
        cx,
        reason_op.dupe().replace_desc(None),
        tset.into_iter().map(|type_ex| type_ex.0).collect(),
    );
    let replace_array = |r: &Reason, d: &ArrayATData| {
        let mut data = d.clone();
        data.elem_t = elem_t.dupe();
        Type::new(TypeInner::DefT(
            r.dupe(),
            DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(data))))),
        ))
    };
    for t in types.iter_mut() {
        match t.deref() {
            TypeInner::DefT(r, deref!(DefTInner::ArrT(deref!(ArrType::ArrayAT(d))))) => {
                *t = replace_array(r, d);
            }
            TypeInner::GenericT(g) => {
                if let TypeInner::DefT(r, deref!(DefTInner::ArrT(deref!(ArrType::ArrayAT(d))))) =
                    g.bound.deref()
                {
                    let mut g = (**g).clone();
                    g.bound = replace_array(r, d);
                    *t = Type::new(TypeInner::GenericT(Box::new(g)));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn resolve_spread_list<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason_op: &Reason,
    list: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam>,
    literal: ArrLiteral,
    fresh: bool,
    kind: ArrayLiteralKind,
) -> Result<Type, FlowJsException> {
    let tout = TypeCollector::create();
    let resolve_to = SpreadResolve::ResolveSpreadsToArrayLiteral {
        id: flow_common::reason::mk_id() as i32,
        kind,
        literal,
        fresh,
        tout: tout.dupe(),
    };
    resolve_spread_list_rec(
        cx,
        env,
        None,
        use_op,
        reason_op,
        flow_data_structure_wrapper::list::FlowOcamlList::new(),
        list,
        resolve_to,
    )?;
    let mut types = tout.collect_to_vec();
    merge_spread_array_elems(cx, reason_op, &mut types);
    Ok(tvar_resolver::mk_fully_resolved_of_types(
        cx,
        reason_op.dupe(),
        types,
    ))
}

fn strip_spread_anchor(use_op: UseOp) -> UseOp {
    match use_op.deref() {
        VirtualUseOpInner::Op(VirtualRootUseOp::ArraySpread(_)) => unknown_use(),
        VirtualUseOpInner::Op(VirtualRootUseOp::Speculation(inner)) => {
            let stripped = strip_spread_anchor(inner.as_ref().dupe());
            if stripped.ptr_eq(inner) {
                use_op
            } else {
                UseOp::op(RootUseOp::Speculation(Arc::new(stripped)))
            }
        }
        VirtualUseOpInner::Frame(VirtualFrameUseOp::SpreadArg(_), inner) => inner.dupe(),
        VirtualUseOpInner::Frame(frame, inner) => {
            let stripped = strip_spread_anchor(inner.dupe());
            if stripped.ptr_eq(inner) {
                use_op
            } else {
                UseOp::frame(frame.clone(), stripped)
            }
        }
        VirtualUseOpInner::Op(_) => use_op,
    }
}

fn with_spread_anchor(use_op: UseOp, loc: ALoc) -> UseOp {
    match use_op.deref() {
        VirtualUseOpInner::Op(VirtualRootUseOp::UnknownUse) => {
            UseOp::op(RootUseOp::ArraySpread(Box::new(loc)))
        }
        VirtualUseOpInner::Op(VirtualRootUseOp::Speculation(inner)) => UseOp::op(
            RootUseOp::Speculation(Arc::new(with_spread_anchor(inner.as_ref().dupe(), loc))),
        ),
        _ => UseOp::frame(FrameUseOp::SpreadArg(Box::new(loc)), use_op),
    }
}

pub(super) fn resolve_spread_list_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason_op: &Reason,
    mut resolved_rev: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    mut unresolved: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam>,
    resolve_to: SpreadResolve,
) -> Result<(), FlowJsException> {
    let use_op = strip_spread_anchor(use_op);
    loop {
        let next = match unresolved.first() {
            None => {
                resolved_rev.reverse();
                return finish_resolve_spread_list(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    resolved_rev,
                    resolve_to,
                );
            }
            Some(n) => n.clone(),
        };
        unresolved.drop_first();
        match next {
            UnresolvedParam::UnresolvedArg(deref!(UnresolvedArgData(next_elem, generic))) => {
                resolved_rev.push_front(ResolvedParam::ResolvedArg(Box::new(ResolvedArgData(
                    next_elem, generic,
                ))));
            }
            UnresolvedParam::UnresolvedSpreadArg(deref!((next_t, spread_loc))) => {
                let use_op = match spread_loc {
                    Some(loc) => with_spread_anchor(use_op, loc),
                    None => use_op,
                };
                return flow_opt(
                    cx,
                    env,
                    trace,
                    (
                        &next_t,
                        &UseT::new(UseTInner::ResolveSpreadT(Box::new(ResolveSpreadTData {
                            use_op,
                            reason: reason_op.dupe(),
                            resolve_spread_type: Box::new(ResolveSpreadType {
                                rrt_resolved: resolved_rev,
                                rrt_unresolved: unresolved,
                                rrt_resolve_to: resolve_to,
                            }),
                        }))),
                    ),
                );
            }
        }
    }
}

/// Whether `param` is a spread of an unknown number of elements.
pub(super) fn is_rest_spread(param: &ResolvedParam) -> bool {
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::ArrayATData;
    use flow_typing_type::type_::TupleATData;

    match param {
        ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(_, arrtype, _))) => {
            match arrtype {
                ArrType::ArrayAT(deref!(ArrayATData { tuple_view, .. })) => {
                    tuple_view.as_ref().is_none_or(|tv| tv.rest.is_some())
                }
                ArrType::TupleAT(deref!(TupleATData { rest, .. })) => rest.is_some(),
                ArrType::ROArrayAT(_) => true,
            }
        }
        ResolvedParam::ResolvedArg(_) | ResolvedParam::ResolvedAnySpreadArg(_) => false,
        ResolvedParam::ResolvedVariadicSpreadArg(_) => true,
    }
}

/// Whether a spread of `t` stays generic: `t` is a type parameter or a generic tuple type.
fn is_generic_spread_operand(t: &Type) -> bool {
    match t.deref() {
        TypeInner::GenericT(_) => true,
        TypeInner::NominalT { nominal_type, .. } => matches!(
            nominal_type.nominal_id,
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_))
        ),
        _ => false,
    }
}

/// Whether `param` is a spread of an inexact tuple, which a generic tuple type cannot hold.
fn is_inexact_spread(param: &ResolvedParam) -> bool {
    match param {
        ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(_, arrtype, _))) => {
            match arrtype {
                ArrType::TupleAT(deref!(TupleATData { inexact, .. })) => *inexact,
                ArrType::ArrayAT(
                    deref!(ArrayATData {
                        tuple_view: Some(TupleView { inexact, .. }),
                        ..
                    }),
                ) => *inexact,
                ArrType::ArrayAT(_) | ArrType::ROArrayAT(_) => false,
            }
        }
        ResolvedParam::ResolvedArg(_)
        | ResolvedParam::ResolvedAnySpreadArg(_)
        | ResolvedParam::ResolvedVariadicSpreadArg(_) => false,
    }
}

/// Whether `param` is a spread of an unknown number of elements of a type known only through its
/// bound.
fn is_generic_spread(param: &ResolvedParam) -> bool {
    match param {
        ResolvedParam::ResolvedVariadicSpreadArg(_) => true,
        ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(_, _, Some(_)))) => {
            is_rest_spread(param)
        }
        ResolvedParam::ResolvedSpreadArg(_)
        | ResolvedParam::ResolvedArg(_)
        | ResolvedParam::ResolvedAnySpreadArg(_) => false,
    }
}

/// `param`, with a spread of an unknown number of elements of a generic as a variadic element of a
/// generic tuple type.
fn as_variadic(param: &ResolvedParam) -> ResolvedParam {
    match param {
        ResolvedParam::ResolvedSpreadArg(
            deref!(ResolvedSpreadArgData(reason, arrtype, Some(id),)),
        ) if is_rest_spread(param) => ResolvedParam::ResolvedVariadicSpreadArg(Type::new(
            TypeInner::GenericT(Box::new(GenericTData {
                id: id.clone(),
                bound: Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(arrtype.clone()))),
                )),
                reason: reason.dupe(),
                name: id.subst_name(),
                no_infer: false,
            })),
        )),
        _ => param.clone(),
    }
}

/// The error for `param`, a spread of an unknown number of elements in the tuple type of
/// `reason_op`, followed by an element at `next_loc`, as it is reported when the spread is
/// resolved.
pub(super) fn rest_spread_error(
    reason_op: &Reason,
    param: &ResolvedParam,
    next_loc: ALoc,
) -> Option<ErrorMessage<ALoc>> {
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::ArrayATData;
    use flow_typing_type::type_::DefT;

    let ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(reason, arrtype, generic))) =
        param
    else {
        return None;
    };
    Some(match arrtype {
        ArrType::TupleAT(_)
        | ArrType::ArrayAT(
            deref!(ArrayATData {
                tuple_view: Some(_),
                ..
            }),
        ) => ErrorMessage::ETupleElementAfterRestSpread(next_loc),
        ArrType::ArrayAT(_) | ArrType::ROArrayAT(_) => {
            let arr = Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ArrT(Rc::new(arrtype.clone()))),
            ));
            let spread_t = match generic {
                Some(id) => Type::new(TypeInner::GenericT(Box::new(GenericTData {
                    reason: reason.dupe(),
                    name: id.subst_name(),
                    bound: arr,
                    no_infer: false,
                    id: id.clone(),
                }))),
                None => arr,
            };
            ErrorMessage::ETupleInvalidTypeSpread(Box::new(ETupleInvalidTypeSpreadData {
                spread_loc: reason_op.loc().dupe(),
                argument: flow_js_utils::type_reference_with_reason_for_error(
                    &spread_t,
                    reason.dupe(),
                ),
            }))
        }
    })
}

/// The type of the elements of `t`, a type known only through its bound that a tuple type spreads.
pub(super) fn spread_element_type<'cx>(cx: &mut Context<'cx>, use_op: UseOp, t: &Type) -> Type {
    let reason = reason_of_t(t);
    flow_cache::eval::id(
        cx,
        t.dupe(),
        TypeDestructorT::new(TypeDestructorTInner(
            use_op,
            reason.dupe(),
            Rc::new(Destructor::ElementType {
                index_type: num_module_t::why(reason.dupe()),
            }),
        )),
    )
}

// Now that everything is resolved, we can construct whatever type we're trying to resolve to.
pub(super) fn finish_resolve_spread_list<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason_op: &Reason,
    resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    resolve_to: SpreadResolve,
) -> Result<(), FlowJsException> {
    use ResolvedParam;
    use flow_typing_generics::array_spread;
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::ArrayATData;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::SpreadArrayResolveTo;
    use flow_typing_type::type_::TupleATData;
    use flow_typing_type::type_::TupleElement;
    use flow_typing_type::type_::TupleView;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::elemt_of_arrtype;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_::ro_of_arrtype;
    use flow_typing_type::type_util::reason_of_resolved_param;
    use flow_typing_type::type_util::type_ex_set;

    fn propagate_dro<'cx>(cx: &mut Context<'cx>, elem: Type, arrtype: &ArrType) -> Type {
        match arrtype {
            ArrType::ROArrayAT(
                deref!(ROArrayATData {
                    react_dro: Some(l),
                    ..
                }),
            )
            | ArrType::ArrayAT(
                deref!(ArrayATData {
                    react_dro: Some(l),
                    ..
                }),
            )
            | ArrType::TupleAT(
                deref!(TupleATData {
                    react_dro: Some(l),
                    ..
                }),
            ) => mk_react_dro(cx, unknown_use(), l.clone(), elem),
            _ => elem,
        }
    }

    // Turn tuple rest params into single params
    fn flatten_spread_args<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        args: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Result<(Vec<ResolvedParam>, bool, bool), FlowJsException> {
        let (args, spread_after_opt, _seen_opt, inexact_spread) = args.iter().try_fold(
            (Vec::<ResolvedParam>::new(), false, false, false),
            |acc, arg| -> Result<_, FlowJsException> {
                let (mut args, spread_after_opt, seen_opt, inexact_spread) = acc;
                if inexact_spread {
                    // We have an element after an inexact spread
                    let reason = reason_of_resolved_param(arg);
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::ETupleElementAfterInexactSpread(reason.loc().dupe()),
                    )?;
                }
                match arg {
                    ResolvedParam::ResolvedSpreadArg(
                        deref!(ResolvedSpreadArgData(_, arrtype, generic,)),
                    ) => {
                        let spread_after_opt = spread_after_opt || seen_opt;
                        let (args, seen_opt, inexact_spread) = match arrtype {
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: None,
                                    ..
                                }),
                            ) => {
                                args.push(arg.clone());
                                (args, seen_opt, inexact_spread)
                            }
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: Some(tv),
                                    ..
                                }),
                            ) if tv.elements.is_empty() && tv.rest.is_none() => {
                                // The latter two cases corresponds to the empty array.
                                let inexact = tv.inexact;
                                args.push(arg.clone());
                                (args, seen_opt, inexact_spread || inexact)
                            }
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elements,
                                    inexact,
                                    rest: None,
                                    ..
                                }),
                            ) if elements.is_empty() => {
                                args.push(arg.clone());
                                (args, seen_opt, inexact_spread || *inexact)
                            }
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: Some(tv),
                                    strictness_kind,
                                    ..
                                }),
                            ) => {
                                let elements = &tv.elements;
                                let inexact = tv.inexact;
                                let (mut args, seen_opt) = elements.iter().fold(
                                    (args, seen_opt),
                                    |(mut args, seen_opt), elem| {
                                        // A spread copies its elements into writable ones.
                                        let new_elem = TupleElement {
                                            t: propagate_dro(cx, elem.t.dupe(), arrtype),
                                            polarity: Polarity::Neutral,
                                            ..elem.clone()
                                        };
                                        args.push(ResolvedParam::ResolvedArg(Box::new(
                                            ResolvedArgData(new_elem, generic.clone()),
                                        )));
                                        (args, seen_opt || elem.optional)
                                    },
                                );
                                // The rest element is spread as an array.
                                if let Some(rest) = &tv.rest {
                                    args.push(ResolvedParam::ResolvedSpreadArg(Box::new(
                                        ResolvedSpreadArgData(
                                            rest.reason.dupe(),
                                            ArrType::ArrayAT(Box::new(ArrayATData {
                                                elem_t: propagate_dro(cx, rest.t.dupe(), arrtype),
                                                tuple_view: None,
                                                react_dro: None,
                                                strictness_kind: *strictness_kind,
                                                literal: ArrLiteral::NonLiteral,
                                                fresh: false,
                                            })),
                                            generic.clone(),
                                        ),
                                    )));
                                }
                                (args, seen_opt, inexact_spread || inexact)
                            }
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elements,
                                    inexact,
                                    rest,
                                    strictness_kind,
                                    ..
                                }),
                            ) => {
                                let (mut args, seen_opt) = elements.iter().fold(
                                    (args, seen_opt),
                                    |(mut args, seen_opt), elem| {
                                        let new_elem = TupleElement {
                                            t: propagate_dro(cx, elem.t.dupe(), arrtype),
                                            polarity: Polarity::Neutral,
                                            ..elem.clone()
                                        };
                                        args.push(ResolvedParam::ResolvedArg(Box::new(
                                            ResolvedArgData(new_elem, generic.clone()),
                                        )));
                                        (args, seen_opt || elem.optional)
                                    },
                                );
                                // The rest element is spread as an array.
                                if let Some(rest) = rest {
                                    let elem_t = propagate_dro(cx, rest.t.dupe(), arrtype);
                                    let rest_arrtype = if rest.polarity == Polarity::Positive {
                                        ArrType::ROArrayAT(Box::new(ROArrayATData {
                                            elem_t,
                                            react_dro: None,
                                            literal: ArrLiteral::NonLiteral,
                                        }))
                                    } else {
                                        ArrType::ArrayAT(Box::new(ArrayATData {
                                            elem_t,
                                            tuple_view: None,
                                            react_dro: None,
                                            strictness_kind: *strictness_kind,
                                            literal: ArrLiteral::NonLiteral,
                                            fresh: false,
                                        }))
                                    };
                                    args.push(ResolvedParam::ResolvedSpreadArg(Box::new(
                                        ResolvedSpreadArgData(
                                            rest.reason.dupe(),
                                            rest_arrtype,
                                            generic.clone(),
                                        ),
                                    )));
                                }
                                (args, seen_opt, inexact_spread || *inexact)
                            }
                            ArrType::ROArrayAT(deref!(ROArrayATData { .. })) => {
                                args.push(arg.clone());
                                (args, seen_opt, inexact_spread)
                            }
                        };
                        Ok((args, spread_after_opt, seen_opt, inexact_spread))
                    }
                    ResolvedParam::ResolvedAnySpreadArg(_)
                    | ResolvedParam::ResolvedVariadicSpreadArg(_) => {
                        args.push(arg.clone());
                        Ok((args, spread_after_opt, seen_opt, inexact_spread))
                    }
                    ResolvedParam::ResolvedArg(
                        deref!(ResolvedArgData(TupleElement { optional, .. }, _,)),
                    ) => {
                        let optional = *optional;
                        args.push(arg.clone());
                        Ok((args, spread_after_opt, seen_opt || optional, inexact_spread))
                    }
                }
            },
        )?;
        Ok((args, spread_after_opt, inexact_spread))
    }

    fn spread_resolved_to_any(
        resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Option<&Type> {
        resolved.iter().find_map(|arg| match arg {
            ResolvedParam::ResolvedAnySpreadArg(any) => Some(any),
            ResolvedParam::ResolvedArg(deref!(ResolvedArgData(_, _)))
            | ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(_, _, _)))
            | ResolvedParam::ResolvedVariadicSpreadArg(_) => None,
        })
    }

    // A tuple type written in TypeScript can have spreads of unknown length before other spreads
    // of unknown length and optional elements, which all go to its rest element, but a required
    // element after them would make a leading rest element, which a tuple type cannot have.
    // Reports that, for the last spread of unknown length, as it is reported for a tuple type
    // written in Flow, and returns whether it did.
    fn report_required_after_rest<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Result<bool, FlowJsException> {
        // Where `param` has what cannot follow a rest element: a required element, or the unknown
        // elements of an inexact tuple.
        fn required_loc(param: &ResolvedParam) -> Option<ALoc> {
            match param {
                ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) => {
                    (!elem.optional).then(|| elem.reason.loc().dupe())
                }
                ResolvedParam::ResolvedSpreadArg(
                    deref!(ResolvedSpreadArgData(reason, arrtype, _)),
                ) => {
                    let (elements, inexact) = match arrtype {
                        ArrType::ArrayAT(
                            deref!(ArrayATData {
                                tuple_view: Some(tv),
                                ..
                            }),
                        ) => (&tv.elements, tv.inexact),
                        ArrType::TupleAT(
                            deref!(TupleATData {
                                elements,
                                inexact,
                                ..
                            }),
                        ) => (elements, *inexact),
                        ArrType::ArrayAT(_) | ArrType::ROArrayAT(_) => return None,
                    };
                    (inexact || elements.iter().any(|elem| !elem.optional))
                        .then(|| reason.loc().dupe())
                }
                ResolvedParam::ResolvedAnySpreadArg(_)
                | ResolvedParam::ResolvedVariadicSpreadArg(_) => None,
            }
        }
        let params: Vec<&ResolvedParam> = resolved.iter().collect();
        let Some(last_rest) = params.iter().rposition(|param| is_rest_spread(param)) else {
            return Ok(false);
        };
        let Some(loc) = params[last_rest + 1..].iter().find_map(|p| required_loc(p)) else {
            return Ok(false);
        };
        let Some(error) = rest_spread_error(reason_op, params[last_rest], loc) else {
            return Ok(false);
        };
        flow_js_utils::add_output_with_env(cx, env, error)?;
        Ok(true)
    }

    // A tuple type with a spread of a type known only through its bound that cannot be its rest
    // element is a generic tuple type, as in TypeScript: a stuck evaluation whose type arguments
    // are its elements, where tuples spread their elements and arrays give rest elements. It is
    // seen as its elements before the first spread and a rest element of the union of the others.
    fn generic_tuple_type<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: &UseOp,
        reason_op: &Reason,
        resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
        strictness_kind: TypeStrictnessKind,
        literal: ArrLiteral,
    ) -> Result<Type, FlowJsException> {
        use flow_common::subst_name::SubstName;
        use flow_typing_type::type_::nominal;
        use flow_typing_type::type_::nominal::GenericTupleElement;
        use flow_typing_type::type_util::slot_value_t;
        use flow_typing_type::type_util::union_of_ts;

        enum Item {
            Element(TupleElement),
            Rest(Type),
            Variadic(Type),
        }

        let (elems, _, inexact_spread) = flatten_spread_args(cx, env, resolved)?;
        // An element after an inexact spread was reported by `flatten_spread_args`.
        if inexact_spread {
            return Ok(any_t::error(reason_op.dupe()));
        }
        let items_of = |cx: &mut Context<'cx>, elems: &[ResolvedParam]| -> Vec<Item> {
            elems
                .iter()
                .filter_map(|elem| match elem {
                    ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) => {
                        Some(Item::Element(elem.clone()))
                    }
                    // Spreads of empty tuples: `flatten_spread_args` spread the others.
                    ResolvedParam::ResolvedSpreadArg(
                        deref!(ResolvedSpreadArgData(
                            _,
                            ArrType::TupleAT(_)
                                | ArrType::ArrayAT(deref!(ArrayATData {
                                    tuple_view: Some(_),
                                    ..
                                })),
                            _,
                        )),
                    ) => None,
                    ResolvedParam::ResolvedSpreadArg(
                        deref!(ResolvedSpreadArgData(_, arrtype, _,)),
                    ) => Some(Item::Rest(propagate_dro(
                        cx,
                        elemt_of_arrtype(arrtype),
                        arrtype,
                    ))),
                    ResolvedParam::ResolvedAnySpreadArg(t) => Some(Item::Rest(t.dupe())),
                    ResolvedParam::ResolvedVariadicSpreadArg(t) => Some(Item::Variadic(t.dupe())),
                })
                .collect()
        };
        let items = items_of(cx, &elems);

        // `[...T]` is `T`.
        if let [Item::Variadic(t)] = items.as_slice() {
            return Ok(t.dupe());
        }

        let leading_elements = |items: &[Item]| -> Vec<TupleElement> {
            items
                .iter()
                .map_while(|item| match item {
                    Item::Element(elem) => Some(elem.clone()),
                    Item::Rest(_) | Item::Variadic(_) => None,
                })
                .collect()
        };
        let (valid, _) = flow_js_utils::validate_tuple_elements(
            cx,
            env,
            reason_op,
            literal == ArrLiteral::NonLiteral,
            &leading_elements(&items),
        )?;
        if !valid {
            return Ok(any_t::error(reason_op.dupe()));
        }
        // The upper bound is the tuple with the elements each variadic element's bound is known to
        // have in its place, as TypeScript's constraint of a generic tuple type: the bound is spread
        // as any spread is, and a variadic element whose bound has no known elements stays.
        let mut bound_elems = Vec::new();
        for param in &elems {
            let ResolvedParam::ResolvedVariadicSpreadArg(t) = param else {
                bound_elems.push(param.clone());
                continue;
            };
            let bound = match t.deref() {
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => Some(bound.dupe()),
                TypeInner::NominalT { nominal_type, .. } => nominal_type.upper_t.dupe(),
                _ => None,
            };
            let spread = match bound {
                Some(bound) => {
                    match possible_concrete_types_for_inspection(
                        cx,
                        env,
                        reason_of_t(&bound),
                        &bound,
                    )?
                    .as_slice()
                    {
                        [TypeInner::DefT(reason, deref!(DefTInner::ArrT(arrtype)))] => {
                            let spread = ResolvedParam::ResolvedSpreadArg(Box::new(
                                ResolvedSpreadArgData(reason.dupe(), (**arrtype).clone(), None),
                            ));
                            let (spread, _, _) =
                                flatten_spread_args(cx, env, &[spread].into_iter().collect())?;
                            Some(spread)
                        }
                        _ => None,
                    }
                }
                None => None,
            };
            match spread {
                Some(spread)
                    if spread
                        .iter()
                        .any(|param| matches!(param, ResolvedParam::ResolvedArg(_))) =>
                {
                    bound_elems.extend(spread)
                }
                _ => bound_elems.push(param.clone()),
            }
        }
        let bound_items = items_of(cx, &bound_elems);
        let elements = leading_elements(&bound_items);
        // The written elements were checked above; the bound only needs its arity.
        let (num_required, _) = flow_js_utils::tuple_arity(&elements);
        let rest_ts = bound_items[elements.len()..]
            .iter()
            .map(|item| match item {
                Item::Element(TupleElement { t, optional, .. }) => slot_value_t(t, *optional),
                Item::Rest(t) => t.dupe(),
                Item::Variadic(t) => spread_element_type(cx, use_op.dupe(), t),
            })
            .collect();
        let rest_t = union_of_ts(reason_op.dupe(), rest_ts, None);
        let elem_t = union_of_ts(
            reason_op.dupe().replace_desc_new(None),
            elements
                .iter()
                .map(|elem| slot_value_t(&elem.t, elem.optional))
                .chain([rest_t.dupe()])
                .collect(),
            None,
        );
        let arrtype = if elements.is_empty() {
            ArrType::ArrayAT(Box::new(ArrayATData {
                elem_t,
                tuple_view: None,
                react_dro: None,
                strictness_kind,
                literal,
                fresh: false,
            }))
        } else {
            ArrType::TupleAT(Box::new(TupleATData {
                elem_t,
                arity: (num_required as i32, elements.len() as i32),
                elements: elements.into(),
                inexact: false,
                rest: Some(TupleElement {
                    reason: reason_op.dupe(),
                    name: None,
                    t: rest_t,
                    polarity: Polarity::Neutral,
                    optional: false,
                }),
                react_dro: None,
                strictness_kind,
                literal,
                fresh: false,
            }))
        };
        let (kinds, nominal_type_args): (Vec<GenericTupleElement>, Vec<_>) = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let (kind, t, polarity) = match item {
                    Item::Element(TupleElement {
                        name,
                        optional,
                        polarity,
                        t,
                        ..
                    }) => (
                        GenericTupleElement::Element {
                            name,
                            optional,
                            polarity,
                        },
                        t,
                        polarity,
                    ),
                    Item::Rest(t) => (GenericTupleElement::Rest, t, Polarity::Neutral),
                    Item::Variadic(t) => (GenericTupleElement::Variadic, t, Polarity::Neutral),
                };
                let arg = (
                    SubstName::synthetic(i.to_string().into(), None, vec![]),
                    reason_of_t(&t).dupe(),
                    t,
                    Some(polarity),
                );
                (kind, arg)
            })
            .unzip();
        Ok(Type::new(TypeInner::NominalT {
            reason: reason_op.dupe(),
            nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                nominal_id: nominal::Id::StuckEval(
                    nominal::StuckEvalKind::StuckEvalForSpreadTupleType(Rc::new(kinds)),
                ),
                underlying_t: nominal::UnderlyingT::FullyOpaque,
                lower_t: None,
                upper_t: Some(Type::new(TypeInner::DefT(
                    reason_op.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
                ))),
                nominal_type_args: nominal_type_args.into(),
            })),
        }))
    }

    fn finish_array<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        trace: Option<DepthTrace>,
        reason_op: &Reason,
        resolve_to: SpreadArrayResolveTo,
        resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
        tout: &TypeCollector,
    ) -> Result<(), FlowJsException> {
        let (literal, fresh) = match resolve_to {
            SpreadArrayResolveTo::ResolveToArrayLiteral { literal, fresh, .. }
            | SpreadArrayResolveTo::ResolveToArray { literal, fresh } => (literal, fresh),
            SpreadArrayResolveTo::ResolveToTupleType { .. } => (ArrLiteral::NonLiteral, false),
        };
        let generic_tuple = resolved
            .iter()
            .any(|param| matches!(param, ResolvedParam::ResolvedVariadicSpreadArg(_)));
        let required_after_rest = match resolve_to {
            SpreadArrayResolveTo::ResolveToTupleType {
                strictness_kind: TypeStrictnessKind::TypeScriptLoose,
                ..
            } if spread_resolved_to_any(resolved).is_none() && !generic_tuple => {
                report_required_after_rest(cx, env, reason_op, resolved)?
            }
            SpreadArrayResolveTo::ResolveToTupleType { .. }
            | SpreadArrayResolveTo::ResolveToArrayLiteral { .. }
            | SpreadArrayResolveTo::ResolveToArray { .. } => false,
        };
        let result = match spread_resolved_to_any(resolved) {
            Some(any) => match resolve_to {
                // Array<any> is a good enough any type for arrays
                SpreadArrayResolveTo::ResolveToArray { .. } => Type::new(TypeInner::DefT(
                    reason_op.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                        ArrayATData {
                            elem_t: flow_js_utils::any_result(any, reason_op.dupe()),
                            tuple_view: None,
                            react_dro: None,
                            strictness_kind: cx.type_strictness_kind(),
                            literal,
                            fresh,
                        },
                    ))))),
                )),
                // Array literals can flow to a tuple. Arrays can't. So if the presence
                // of an `any` forces us to degrade an array literal to Array<any> then
                // we might get a new error. Since introducing `any`'s shouldn't cause
                // errors, this is bad. Instead, let's degrade array literals to `any`
                SpreadArrayResolveTo::ResolveToArrayLiteral { .. } => {
                    flow_js_utils::any_result(any, reason_op.dupe())
                }
                // There is no AnyTupleT type, so let's degrade to `any`.
                SpreadArrayResolveTo::ResolveToTupleType { .. } => {
                    flow_js_utils::any_result(any, reason_op.dupe())
                }
            },
            None if let SpreadArrayResolveTo::ResolveToTupleType {
                strictness_kind, ..
            } = resolve_to
                && generic_tuple =>
            {
                generic_tuple_type(
                    cx,
                    env,
                    &use_op,
                    reason_op,
                    resolved,
                    strictness_kind,
                    ArrLiteral::NonLiteral,
                )?
            }
            None if required_after_rest => any_t::error(reason_op.dupe()),
            None => {
                let (elems, spread_after_opt, inexact_spread) =
                    flatten_spread_args(cx, env, resolved)?;
                let as_const = matches!(
                    resolve_to,
                    SpreadArrayResolveTo::ResolveToArrayLiteral {
                        kind: ArrayLiteralKind::Const,
                        ..
                    }
                );
                let mut rest = None;
                let tuple_elements: Option<Vec<TupleElement>> = match resolve_to {
                    SpreadArrayResolveTo::ResolveToArrayLiteral { .. }
                    | SpreadArrayResolveTo::ResolveToTupleType { .. } => {
                        let mut early_break = false;
                        let mut tuple_elements = Vec::new();
                        for (index, elem) in elems.iter().enumerate() {
                            match elem {
                                ResolvedParam::ResolvedSpreadArg(
                                    deref!(ResolvedSpreadArgData(
                                        _,
                                        ArrType::ArrayAT(deref!(ArrayATData {
                                            tuple_view: Some(TupleView {
                                                elements,
                                                rest: None,
                                                ..
                                            }),
                                            ..
                                        })),
                                        _,
                                    )),
                                )
                                | ResolvedParam::ResolvedSpreadArg(
                                    deref!(ResolvedSpreadArgData(
                                        _,
                                        ArrType::TupleAT(deref!(TupleATData {
                                            elements,
                                            rest: None,
                                            ..
                                        })),
                                        _,
                                    )),
                                ) if elements.is_empty() => {
                                    // Spread of empty array/tuple results
                                    // in same tuple elements as before.
                                }
                                // In a tuple type written in TypeScript, as in TypeScript, a
                                // spread of unknown length and what follows it, the spreads of
                                // unknown length and optional elements that
                                // `report_required_after_rest` allows, are one rest element of
                                // their union.
                                ResolvedParam::ResolvedSpreadArg(
                                    deref!(ResolvedSpreadArgData(
                                        reason,
                                        ArrType::ArrayAT(deref!(ArrayATData {
                                            tuple_view: None,
                                            ..
                                        })) | ArrType::ROArrayAT(_),
                                        _,
                                    )),
                                ) if matches!(
                                    resolve_to,
                                    SpreadArrayResolveTo::ResolveToTupleType {
                                        strictness_kind: TypeStrictnessKind::TypeScriptLoose,
                                        ..
                                    }
                                ) =>
                                {
                                    let rest_elems = &elems[index..];
                                    // As for a single spread, the rest element is read-only
                                    // with a spread of a generic with a read-only bound.
                                    let read_only = rest_elems.iter().any(|elem| {
                                        matches!(
                                            elem,
                                            ResolvedParam::ResolvedSpreadArg(deref!(
                                                ResolvedSpreadArgData(
                                                    _,
                                                    ArrType::ROArrayAT(_),
                                                    Some(_)
                                                )
                                            ))
                                        )
                                    });
                                    let ts = rest_elems
                                        .iter()
                                        .filter_map(|elem| match elem {
                                            ResolvedParam::ResolvedSpreadArg(
                                                deref!(
                                                    ResolvedSpreadArgData(
                                                        _,
                                                        arrtype @ (ArrType::ArrayAT(
                                                            deref!(ArrayATData {
                                                                tuple_view: None,
                                                                ..
                                                            }),
                                                        )
                                                        | ArrType::ROArrayAT(_)),
                                                        _,
                                                    )
                                                ),
                                            ) => Some(propagate_dro(
                                                cx,
                                                elemt_of_arrtype(arrtype),
                                                arrtype,
                                            )),
                                            ResolvedParam::ResolvedArg(
                                                deref!(ResolvedArgData(
                                                    TupleElement { t, optional, .. },
                                                    _
                                                )),
                                            ) => Some(type_util::slot_value_t(t, *optional)),
                                            // Spreads of empty tuples
                                            ResolvedParam::ResolvedSpreadArg(_)
                                            | ResolvedParam::ResolvedAnySpreadArg(_)
                                            | ResolvedParam::ResolvedVariadicSpreadArg(_) => None,
                                        })
                                        .collect();
                                    rest = Some(TupleElement {
                                        t: type_util::union_of_ts(reason.dupe(), ts, None),
                                        name: None,
                                        polarity: if read_only {
                                            Polarity::Positive
                                        } else {
                                            Polarity::Neutral
                                        },
                                        optional: false,
                                        reason: reason.dupe(),
                                    });
                                    break;
                                }
                                // The last spread of a tuple type, or of an array literal that is
                                // not `as const`, can be an array, which becomes the rest element.
                                ResolvedParam::ResolvedSpreadArg(
                                    deref!(
                                        ResolvedSpreadArgData(
                                            reason,
                                            arrtype @ (ArrType::ArrayAT(
                                                deref!(ArrayATData {
                                                    tuple_view: None,
                                                    ..
                                                }),
                                            )
                                            | ArrType::ROArrayAT(_)),
                                            generic,
                                        )
                                    ),
                                ) if index == elems.len() - 1
                                    && matches!(
                                        resolve_to,
                                        SpreadArrayResolveTo::ResolveToTupleType { .. }
                                            | SpreadArrayResolveTo::ResolveToArrayLiteral {
                                                kind: ArrayLiteralKind::Mutable
                                                    | ArrayLiteralKind::Tuple
                                                    | ArrayLiteralKind::RestArguments,
                                                ..
                                            }
                                    ) =>
                                {
                                    // Like the generic itself, the rest element of a spread of a
                                    // generic with a read-only bound is read-only in a tuple type.
                                    // An array literal is a copy.
                                    let polarity = if generic.is_some()
                                        && matches!(arrtype, ArrType::ROArrayAT(_))
                                        && matches!(
                                            resolve_to,
                                            SpreadArrayResolveTo::ResolveToTupleType { .. }
                                        ) {
                                        Polarity::Positive
                                    } else {
                                        Polarity::Neutral
                                    };
                                    rest = Some(TupleElement {
                                        t: propagate_dro(cx, elemt_of_arrtype(arrtype), arrtype),
                                        name: None,
                                        polarity,
                                        optional: false,
                                        reason: reason.dupe(),
                                    });
                                }
                                ResolvedParam::ResolvedSpreadArg(
                                    deref!(ResolvedSpreadArgData(_, _, _,)),
                                )
                                | ResolvedParam::ResolvedVariadicSpreadArg(_) => {
                                    early_break = true;
                                    break;
                                }
                                ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) => {
                                    let TupleElement {
                                        t,
                                        optional,
                                        name,
                                        reason,
                                        polarity,
                                    } = elem;
                                    let polarity = Polarity::apply_const(as_const, *polarity);
                                    let new_elem = TupleElement {
                                        t: t.dupe(),
                                        optional: *optional,
                                        name: name.dupe(),
                                        reason: reason.dupe(),
                                        polarity,
                                    };
                                    tuple_elements.push(new_elem);
                                }
                                ResolvedParam::ResolvedAnySpreadArg(_) => {
                                    panic!("Should not be hit")
                                }
                            }
                        }
                        if early_break {
                            None
                        } else {
                            Some(tuple_elements)
                        }
                    }
                    SpreadArrayResolveTo::ResolveToArray { .. } => None,
                };

                // We infer the array's general element type by looking at the type of
                // every element in the array
                let (tset, generic) = elems.iter().fold(
                    (type_ex_set::empty(), array_spread::T::Bottom),
                    |(mut tset, generic_state), elem| {
                        let (elem_t_val, generic_id, ro) = match elem {
                            ResolvedParam::ResolvedSpreadArg(
                                deref!(ResolvedSpreadArgData(_, arrtype, generic,)),
                            ) => (
                                propagate_dro(cx, elemt_of_arrtype(arrtype), arrtype),
                                generic.as_ref(),
                                ro_of_arrtype(arrtype),
                            ),
                            ResolvedParam::ResolvedArg(
                                deref!(ResolvedArgData(
                                    TupleElement {
                                        t: et,
                                        optional,
                                        ..
                                    },
                                    generic,
                                )),
                            ) => (
                                type_util::slot_value_t(et, *optional),
                                generic.as_ref(),
                                array_spread::RoStatus::NonROSpread,
                            ),
                            ResolvedParam::ResolvedVariadicSpreadArg(t) => (
                                spread_element_type(cx, use_op.dupe(), t),
                                None,
                                array_spread::RoStatus::NonROSpread,
                            ),
                            ResolvedParam::ResolvedAnySpreadArg(_) => {
                                panic!("Should not be hit")
                            }
                        };
                        type_ex_set::add(elem_t_val, &mut tset);
                        let merged = array_spread::merge(
                            &|msgs: &[String]| {
                                flow_typing_debug::verbose::print_if_verbose_lazy(
                                    cx,
                                    trace.as_ref(),
                                    None,
                                    None,
                                    || msgs.to_vec(),
                                );
                            },
                            generic_state,
                            generic_id,
                            ro,
                        );
                        (tset, merged)
                    },
                );
                let generic = array_spread::to_option(&generic);

                // The general element type of the array is the union of the types of its elements.
                let elem_t = {
                    let elems = if inexact_spread {
                        vec![mixed_t::make_with_source(
                            reason_op.dupe().replace_desc(None),
                            flow_typing_type::type_::MixedSource::TupleUnknownElementFromInexact,
                        )]
                    } else {
                        tset.iter().map(|type_ex| type_ex.0.dupe()).collect()
                    };
                    let reason = match resolve_to {
                        SpreadArrayResolveTo::ResolveToTupleType { .. } => reason_op.dupe(),
                        SpreadArrayResolveTo::ResolveToArrayLiteral { .. }
                        | SpreadArrayResolveTo::ResolveToArray { .. } => {
                            reason_op.dupe().replace_desc(None)
                        }
                    };
                    tvar_resolver::mk_fully_resolved_of_types(cx, reason, elems)
                };

                let create_tuple_type = |cx: &mut Context<'cx>,
                                         inexact: bool,
                                         strictness_kind: TypeStrictnessKind,
                                         elements: Vec<TupleElement>|
                 -> Result<Type, FlowJsException> {
                    let (valid, arity) = flow_js_utils::validate_tuple_elements(
                        cx, env, reason_op, true, &elements,
                    )?;
                    let arity = (arity.0 as i32, arity.1 as i32);
                    let inexact = inexact || inexact_spread;
                    // A tuple with a rest element after an inexact spread was reported by
                    // `flatten_spread_args`.
                    Ok(if valid && !(inexact && rest.is_some()) {
                        let arrtype = match &rest {
                            // A tuple type with only a rest element is an array.
                            Some(TupleElement {
                                polarity: Polarity::Positive,
                                ..
                            }) if elements.is_empty() => {
                                ArrType::ROArrayAT(Box::new(ROArrayATData {
                                    elem_t: elem_t.dupe(),
                                    react_dro: None,
                                    literal,
                                }))
                            }
                            Some(_) if elements.is_empty() => {
                                ArrType::ArrayAT(Box::new(ArrayATData {
                                    elem_t: elem_t.dupe(),
                                    tuple_view: None,
                                    react_dro: None,
                                    strictness_kind,
                                    literal,
                                    fresh,
                                }))
                            }
                            _ => ArrType::TupleAT(Box::new(TupleATData {
                                elem_t: elem_t.dupe(),
                                elements: elements.into(),
                                arity,
                                inexact,
                                rest: rest.dupe(),
                                react_dro: None,
                                strictness_kind,
                                literal,
                                fresh,
                            })),
                        };
                        Type::new(TypeInner::DefT(
                            reason_op.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
                        ))
                    } else {
                        any_t::error(reason_op.dupe())
                    })
                };
                let t = match (resolve_to, &tuple_elements, spread_after_opt) {
                    (SpreadArrayResolveTo::ResolveToArray { .. }, _, _)
                    | (SpreadArrayResolveTo::ResolveToArrayLiteral { .. }, None, _)
                    | (SpreadArrayResolveTo::ResolveToArrayLiteral { .. }, _, true) => {
                        let arrtype = if as_const {
                            ArrType::ROArrayAT(Box::new(ROArrayATData {
                                elem_t: elem_t.dupe(),
                                react_dro: None,
                                literal,
                            }))
                        } else {
                            ArrType::ArrayAT(Box::new(ArrayATData {
                                elem_t: elem_t.dupe(),
                                tuple_view: None,
                                react_dro: None,
                                strictness_kind: cx.type_strictness_kind(),
                                literal,
                                fresh,
                            }))
                        };
                        Type::new(TypeInner::DefT(
                            reason_op.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
                        ))
                    }
                    (
                        SpreadArrayResolveTo::ResolveToArrayLiteral {
                            kind:
                                kind @ (ArrayLiteralKind::Mutable
                                | ArrayLiteralKind::Tuple
                                | ArrayLiteralKind::RestArguments),
                            ..
                        },
                        Some(elements),
                        _,
                    ) => {
                        let (valid, arity) = flow_js_utils::validate_tuple_elements(
                            cx, env, reason_op, false, elements,
                        )?;
                        let arity = (arity.0 as i32, arity.1 as i32);
                        if valid {
                            // An array with only a rest element has no tuple view, nor does one
                            // with an inexact spread before the rest element, which was reported.
                            let tuple_view = match &rest {
                                Some(_) if elements.is_empty() || inexact_spread => None,
                                _ => Some(TupleView {
                                    kind: if kind == ArrayLiteralKind::RestArguments {
                                        TupleViewKind::RestArguments
                                    } else {
                                        TupleViewKind::ArrayLiteral
                                    },
                                    elements: elements.clone().into(),
                                    arity,
                                    inexact: inexact_spread,
                                    rest: rest.dupe(),
                                }),
                            };
                            Type::new(TypeInner::DefT(
                                reason_op.dupe(),
                                DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                                    ArrayATData {
                                        elem_t: elem_t.dupe(),
                                        tuple_view,
                                        react_dro: None,
                                        strictness_kind: cx.type_strictness_kind(),
                                        literal,
                                        fresh,
                                    },
                                ))))),
                            ))
                        } else {
                            Type::new(TypeInner::DefT(
                                reason_op.dupe(),
                                DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                                    ArrayATData {
                                        elem_t: elem_t.dupe(),
                                        tuple_view: None,
                                        react_dro: None,
                                        strictness_kind: cx.type_strictness_kind(),
                                        literal,
                                        fresh,
                                    },
                                ))))),
                            ))
                        }
                    }
                    (
                        SpreadArrayResolveTo::ResolveToTupleType {
                            inexact,
                            strictness_kind,
                        },
                        Some(elements),
                        _,
                    ) => create_tuple_type(cx, inexact, strictness_kind, elements.clone())?,
                    (
                        SpreadArrayResolveTo::ResolveToArrayLiteral {
                            kind: ArrayLiteralKind::Const,
                            ..
                        },
                        Some(elements),
                        _,
                    ) => {
                        let strictness_kind = cx.type_strictness_kind();
                        create_tuple_type(cx, false, strictness_kind, elements.clone())?
                    }
                    (SpreadArrayResolveTo::ResolveToTupleType { .. }, None, _) => {
                        any_t::error(reason_op.dupe())
                    }
                };
                match generic {
                    Some(id) => Type::new(TypeInner::GenericT(Box::new(GenericTData {
                        reason: reason_of_t(&t).dupe(),
                        name: id.subst_name(),
                        bound: t,
                        no_infer: false,
                        id: id.clone(),
                    }))),
                    None => t,
                }
            }
        };
        // An array literal in a tuple context with a spread of a type known only through its bound
        // is the generic tuple type of its elements, as in TypeScript.
        let result = match resolve_to {
            SpreadArrayResolveTo::ResolveToArrayLiteral {
                kind: ArrayLiteralKind::Tuple,
                ..
            } if resolved.iter().any(is_generic_spread)
                && !resolved.iter().any(is_inexact_spread) =>
            {
                let items = resolved.iter().map(as_variadic).collect();
                generic_tuple_type(
                    cx,
                    env,
                    &use_op,
                    reason_op,
                    &items,
                    cx.type_strictness_kind(),
                    literal,
                )?
            }
            _ => result,
        };
        tout.add(result);
        Ok(())
    }

    // If there are no spread elements or if all the spread elements resolved to
    // tuples or array literals, then this is easy. We just flatten them all.
    //
    // However, if we have a spread that resolved to any or to an array of
    // unknown length, then we're in trouble. Basically, any remaining argument
    // might flow to any remaining parameter.
    fn flatten_call_arg<'cx>(
        cx: &mut Context<'cx>,
        r: &Reason,
        resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Result<
        (
            Vec<(Type, Option<flow_typing_generics::GenericId>)>,
            Option<(Reason, ArrType, Option<flow_typing_generics::GenericId>)>,
        ),
        FlowJsException,
    > {
        fn flatten<'cx>(
            cx: &mut Context<'cx>,
            mut args: Vec<(Type, Option<flow_typing_generics::GenericId>)>,
            spread: Option<(type_ex_set::TypeExSet, Option<ArrType>, array_spread::T)>,
            resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
        ) -> (
            Vec<(Type, Option<flow_typing_generics::GenericId>)>,
            Option<(type_ex_set::TypeExSet, Option<ArrType>, array_spread::T)>,
        ) {
            if resolved.is_empty() {
                return (args, spread);
            }
            match spread {
                None => {
                    let head = resolved.first().expect("non-empty");
                    match head {
                        ResolvedParam::ResolvedArg(
                            deref!(ResolvedArgData(TupleElement { t, optional, .. }, generic,)),
                        ) => {
                            args.push((type_util::slot_value_t(t, *optional), generic.clone()));
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            flatten(cx, args, None, rest)
                        }
                        // The fixed elements of a tuple with a rest element are arguments, and the
                        // remaining arguments have the rest element's type.
                        ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(
                                _,
                                ArrType::TupleAT(deref!(TupleATData {
                                    elements,
                                    rest: Some(rest_elem),
                                    ..
                                })) | ArrType::ArrayAT(deref!(ArrayATData {
                                    tuple_view: Some(TupleView {
                                        elements,
                                        rest: Some(rest_elem),
                                        ..
                                    }),
                                    ..
                                })),
                                generic,
                            )),
                        ) => {
                            args.extend(elements.iter().map(|elem| {
                                (
                                    type_util::slot_value_t(&elem.t, elem.optional),
                                    generic.clone(),
                                )
                            }));
                            let mut tset = type_ex_set::empty();
                            type_ex_set::add(rest_elem.t.dupe(), &mut tset);
                            let ro = if rest_elem.polarity == Polarity::Positive {
                                array_spread::RoStatus::ROSpread
                            } else {
                                array_spread::RoStatus::NonROSpread
                            };
                            let generic = array_spread::merge(
                                &|msgs: &[String]| {
                                    flow_typing_debug::verbose::print_if_verbose_lazy(
                                        cx,
                                        None,
                                        None,
                                        None,
                                        || msgs.to_vec(),
                                    );
                                },
                                array_spread::T::Bottom,
                                generic.as_ref(),
                                ro,
                            );
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            flatten(cx, args, Some((tset, None, generic)), rest)
                        }
                        ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(
                                _,
                                ArrType::ArrayAT(deref!(ArrayATData {
                                    tuple_view: Some(TupleView {
                                        elements,
                                        arity: _,
                                        inexact,
                                        rest: None,
                                        ..
                                    }),
                                    ..
                                })),
                                generic,
                            )),
                        )
                        | ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(
                                _,
                                ArrType::TupleAT(deref!(TupleATData {
                                    elements,
                                    inexact,
                                    ..
                                })),
                                generic,
                            )),
                        ) => {
                            let inexact = *inexact;
                            let mapped: Vec<_> = elements
                                .iter()
                                .map(|elem| {
                                    (
                                        type_util::slot_value_t(&elem.t, elem.optional),
                                        generic.clone(),
                                    )
                                })
                                .collect();
                            for item in mapped {
                                args.push(item);
                            }
                            if inexact {
                                let spread =
                                    Some((type_ex_set::empty(), None, array_spread::T::Bottom));
                                flatten(cx, args, spread, resolved)
                            } else {
                                let mut rest = resolved.dupe();
                                rest.drop_first();
                                flatten(cx, args, None, rest)
                            }
                        }
                        ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(_, _, _)),
                        )
                        | ResolvedParam::ResolvedAnySpreadArg(_)
                        | ResolvedParam::ResolvedVariadicSpreadArg(_) => {
                            // We weren't able to flatten the call argument list to remove all
                            // spreads. This means we need to build a spread argument, with
                            // unknown arity.
                            let spread =
                                Some((type_ex_set::empty(), None, array_spread::T::Bottom));
                            flatten(cx, args, spread, resolved)
                        }
                    }
                }
                Some((mut tset, last_inexact_tuple, generic)) => {
                    let resolved_len = resolved.len();
                    let head = resolved.first().expect("non-empty");
                    let (tset_new, lit_new, g_prime, ro, rest) = match head {
                        ResolvedParam::ResolvedArg(
                            deref!(ResolvedArgData(TupleElement { t, optional, .. }, generic,)),
                        ) => {
                            type_ex_set::add(type_util::slot_value_t(t, *optional), &mut tset);
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            (
                                tset,
                                last_inexact_tuple,
                                generic.as_ref(),
                                array_spread::RoStatus::NonROSpread,
                                rest,
                            )
                        }
                        ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(_, arrtype, generic_val,)),
                        ) if resolved_len == 1
                            && matches!(
                                arrtype,
                                ArrType::TupleAT(deref!(TupleATData { inexact: true, .. }))
                            )
                            && tset.is_empty() =>
                        {
                            (
                                tset,
                                Some(arrtype.clone()),
                                generic_val.as_ref(),
                                ro_of_arrtype(arrtype),
                                flow_data_structure_wrapper::list::FlowOcamlList::new(),
                            )
                        }
                        ResolvedParam::ResolvedSpreadArg(
                            deref!(ResolvedSpreadArgData(_, arrtype, generic_val,)),
                        ) => {
                            type_ex_set::add(elemt_of_arrtype(arrtype), &mut tset);
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            (
                                tset,
                                last_inexact_tuple,
                                generic_val.as_ref(),
                                ro_of_arrtype(arrtype),
                                rest,
                            )
                        }
                        ResolvedParam::ResolvedVariadicSpreadArg(t) => {
                            type_ex_set::add(spread_element_type(cx, unknown_use(), t), &mut tset);
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            (
                                tset,
                                last_inexact_tuple,
                                None,
                                array_spread::RoStatus::NonROSpread,
                                rest,
                            )
                        }
                        ResolvedParam::ResolvedAnySpreadArg(any) => {
                            type_ex_set::add(
                                flow_js_utils::any_result(any, reason_of_t(any).dupe()),
                                &mut tset,
                            );
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            (
                                tset,
                                last_inexact_tuple,
                                None,
                                array_spread::RoStatus::NonROSpread,
                                rest,
                            )
                        }
                    };
                    let merged_generic = array_spread::merge(
                        &|msgs: &[String]| {
                            flow_typing_debug::verbose::print_if_verbose_lazy(
                                cx,
                                None,
                                None,
                                None,
                                || msgs.to_vec(),
                            );
                        },
                        generic,
                        g_prime,
                        ro,
                    );
                    flatten(cx, args, Some((tset_new, lit_new, merged_generic)), rest)
                }
            }
        }

        let (args, spread) = flatten(cx, Vec::new(), None, resolved);
        let spread = if let Some((tset, last_inexact_tuple, generic)) = spread {
            let generic = array_spread::to_option(&generic).cloned();
            let r = flow_common::reason::mk_reason(None, r.loc().dupe());
            let arrtype = match last_inexact_tuple {
                Some(arrtype) => arrtype,
                None => {
                    let elems = tset.iter().map(|type_ex| type_ex.0.dupe()).collect();
                    let elem_t = tvar_resolver::mk_fully_resolved_of_types(cx, r.dupe(), elems);
                    ArrType::ArrayAT(Box::new(ArrayATData {
                        elem_t,
                        tuple_view: None,
                        react_dro: None,
                        strictness_kind: cx.type_strictness_kind(),
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
            };
            Some((r, arrtype, generic))
        } else {
            None
        };
        Ok((args, spread))
    }

    // This is used for things like function application, where all the arguments
    // are applied to a function
    fn finish_multiflow_full<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        reason_op: &Reason,
        is_strict: bool,
        ft: &FunType,
        resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Result<(), FlowJsException> {
        // Multiflows always come out of a flow
        let trace = trace.expect("All multiflows show have a trace");
        let def_reason = &ft.def_reason;
        let (parlist, rest_param) =
            subtyping_kit::subtyping_params(cx, &ft.params, ft.rest_param.as_ref(), |cx, t| {
                possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
            })?;
        // A rest parameter whose spread stays generic, or of a type still to be inferred, receives
        // the generic tuple type of the arguments after the other parameters, as in TypeScript.
        if let Some(FunRestParam(_, _, rest_t)) = &rest_param
            && let rest_t_concrete =
                possible_concrete_types_for_inspection(cx, env, reason_of_t(rest_t), rest_t)?
            && match rest_t_concrete.as_slice() {
                [] => true,
                [t] => is_generic_spread_operand(t),
                _ => false,
            }
            && resolved
                .iter()
                .take(parlist.len())
                .all(|param| matches!(param, ResolvedParam::ResolvedArg(_)))
            && resolved.iter().skip(parlist.len()).any(is_generic_spread)
            && !resolved.iter().any(is_inexact_spread)
        {
            let fixed = resolved.iter().take(parlist.len()).cloned().collect();
            let rest = resolved
                .iter()
                .skip(parlist.len())
                .map(as_variadic)
                .collect();
            let (args, _) = flatten_call_arg(cx, reason_op, fixed)?;
            multiflow_full(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason_op,
                false,
                def_reason,
                ft,
                &None,
                &None,
                args,
                parlist,
            )?;
            let rest_args = generic_tuple_type(
                cx,
                env,
                &use_op,
                reason_op,
                &rest,
                ft.strictness_kind,
                ArrLiteral::Literal,
            )?;
            let use_op = VirtualUseOp::frame(
                VirtualFrameUseOp::FunRestParam {
                    lower: reason_of_t(&rest_args).dupe(),
                    upper: reason_of_t(rest_t).dupe(),
                },
                use_op,
            );
            return rec_flow(
                cx,
                env,
                trace,
                (
                    &rest_args,
                    &UseT::new(UseTInner::UseT(use_op, rest_t.dupe())),
                ),
            );
        }
        let (args, spread_arg) = flatten_call_arg(cx, reason_op, resolved)?;
        multiflow_full(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            is_strict,
            def_reason,
            ft,
            &spread_arg,
            &rest_param,
            args,
            parlist,
        )
    }

    match resolve_to {
        SpreadResolve::ResolveSpreadsToTupleType {
            id: _,
            inexact,
            tout,
            strictness_kind,
        } => finish_array(
            cx,
            env,
            use_op,
            trace,
            reason_op,
            SpreadArrayResolveTo::ResolveToTupleType {
                inexact,
                strictness_kind,
            },
            &resolved,
            &tout,
        ),
        SpreadResolve::ResolveSpreadsToArrayLiteral {
            id: _,
            kind,
            literal,
            fresh,
            tout,
        } => finish_array(
            cx,
            env,
            use_op,
            trace,
            reason_op,
            SpreadArrayResolveTo::ResolveToArrayLiteral {
                kind,
                literal,
                fresh,
            },
            &resolved,
            &tout,
        ),
        SpreadResolve::ResolveSpreadsToArray {
            tout,
            literal,
            fresh,
        } => finish_array(
            cx,
            env,
            use_op,
            trace,
            reason_op,
            SpreadArrayResolveTo::ResolveToArray { literal, fresh },
            &resolved,
            &tout,
        ),
        SpreadResolve::ResolveSpreadsToMultiflowCallFull(_, ft) => {
            finish_multiflow_full(cx, env, trace, use_op, reason_op, true, &ft, resolved)
        }
        SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(_, ft) => {
            finish_multiflow_full(cx, env, trace, use_op, reason_op, false, &ft, resolved)
        }
    }
}
