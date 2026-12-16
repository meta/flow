/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::VecDeque;

use flow_typing_errors::error_message::EFunctionCallExtraArgData;
use flow_typing_errors::error_message::ETupleInvalidTypeSpreadData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::intermediate_error_types::FunctionReferenceData;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ArrayLiteralKind;
use flow_typing_type::type_::FunMissingArgData;
use flow_typing_type::type_::FunParamData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::ImplicitTypeParamLoc;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ResolvedArgData;
use flow_typing_type::type_::ResolvedSpreadArgData;
use flow_typing_type::type_::TupleViewKind;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::ValueReference;
use flow_typing_type::type_::VirtualUseOpInner;
use flow_typing_type::type_::type_collector::TypeCollector;

use super::helpers::*;
use super::*;
use crate::speculation_kit;

// subtyping a sequence of arguments with a sequence of parameters

type FlattenedCallArg = (Type, Option<GenericId>, Option<ALoc>);

fn call_arg_locs<'a>(use_op: &'a UseOp, reason_op: &Reason) -> &'a [ValueReference<ALoc>] {
    let mut op_cur = use_op;
    loop {
        match op_cur.deref() {
            VirtualUseOpInner::Op(VirtualRootUseOp::Speculation(inner)) => {
                op_cur = inner;
            }
            VirtualUseOpInner::Frame(
                VirtualFrameUseOp::ReactDeepReadOnly(..)
                | VirtualFrameUseOp::OpaqueTypeUpperBound { .. }
                | VirtualFrameUseOp::ImplicitTypeParam(..)
                | VirtualFrameUseOp::UnionRepresentative(..),
                inner,
            ) => {
                op_cur = inner;
            }
            VirtualUseOpInner::Op(VirtualRootUseOp::FunCall(d))
                if d.op.loc() == reason_op.loc() =>
            {
                return &d.args;
            }
            VirtualUseOpInner::Op(VirtualRootUseOp::FunCallMethod(d))
                if d.op.loc() == reason_op.loc() =>
            {
                return &d.args;
            }
            _ => return &[],
        }
    }
}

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
    arglist: Vec<FlattenedCallArg>,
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
        rec_flow_t(
            cx,
            env,
            trace,
            use_op,
            (
                &void::why(reason_op.dupe()),
                &type_util::slot_value_t(&param.t, param.optional),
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
    arglist: Vec<FlattenedCallArg>,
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
        mut arglist: VecDeque<FlattenedCallArg>,
        mut parlist: VecDeque<FunParam>,
    ) -> (
        Vec<(Type, UseOp, Type)>,
        VecDeque<FlattenedCallArg>,
        VecDeque<FunParam>,
    ) {
        match (arglist.front(), parlist.front()) {
            (_, None) | (None, _) => (vec![], arglist, parlist),
            (Some(_), Some(_)) => {
                let (tin, _generic, _arg_loc) = arglist.pop_front().unwrap();
                let FunParam {
                    name,
                    t: tout,
                    optional,
                } = parlist.pop_front().unwrap();

                let (tout_use_op, tout_value) = {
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
                    (use_op, type_util::slot_value_t(&tout, optional))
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
                used_pairs.push((tin, tout_use_op, tout_value));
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
                    use_op,
                    type_util::slot_value_t(&param.t, param.optional),
                ));
            }
            (all_pairs, VecDeque::new())
        }
    };

    // If there is a rest parameter, it will consume all the unused arguments
    match rest_param {
        None => {
            if is_strict {
                if let Some((first_unused_arg, _, arg_loc)) = unused_arglist.front() {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EFunctionCallExtraArg(Box::new(EFunctionCallExtraArgData {
                            loc: reason_of_t(first_unused_arg).loc().dupe(),
                            fallback_loc: arg_loc.dupe(),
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
            for (tin, use_op, tout) in &used_pairs {
                rec_flow_t(cx, env, trace, use_op.dupe(), (tin, tout))?;
            }

            Ok(Vec::from(unused_parlist))
        }
        Some(FunRestParam(_, loc, rest_param_t)) => {
            for (tin, use_op, tout) in &used_pairs {
                rec_flow_t(cx, env, trace, use_op.dupe(), (tin, tout))?;
            }
            let rest_reason = reason_of_t(rest_param_t);
            let orig_rest_reason = rest_reason.dupe().reposition(loc.dupe());

            let mut rev_elems: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> =
                flow_data_structure_wrapper::list::FlowOcamlList::new();
            for (arg, generic, arg_loc) in unused_arglist.iter() {
                let reason = flow_common::reason::mk_reason(
                    None,
                    arg_loc
                        .as_ref()
                        .unwrap_or_else(|| reason_of_t(arg).loc())
                        .dupe(),
                );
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
                arr_rest(
                    cx,
                    env,
                    Some(trace),
                    &use_op,
                    &orig_rest_reason,
                    rev_elems.len() as i32,
                    false,
                    rest_param_t,
                    &TypeCollector::create(),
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
                rec_flow_t(cx, env, trace, use_op, (&tout, rest_param_t))?;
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
    let direct_arg_count = args
        .iter()
        .take_while(|a| matches!(&***a, CallArgInner::Arg(_)))
        .count();
    let arg_locs = call_arg_locs(&use_op, reason_op);
    let valid_arg_locs = arg_locs.len() == direct_arg_count;
    let unresolved: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> = args
        .iter()
        .enumerate()
        .map(|(index, arg)| match arg.deref() {
            CallArgInner::Arg(t) => {
                let arg_loc = if valid_arg_locs && index < direct_arg_count {
                    arg_locs[index].loc().dupe()
                } else {
                    loc_of_t(t).dupe()
                };
                let reason = flow_common::reason::mk_reason(None, arg_loc);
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

pub(super) fn strip_spread_anchor(use_op: UseOp) -> UseOp {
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
                let use_op = match &spread_loc {
                    Some(loc) => with_spread_anchor(use_op, loc.dupe()),
                    None => use_op,
                };
                if matches!(resolve_to, SpreadResolve::ResolveSpreadsToTupleType { .. })
                    && !unresolved
                        .iter()
                        .any(|u| matches!(u, UnresolvedParam::UnresolvedSpreadArg(_)))
                    && let Some((op_id, running, replaced_t)) =
                        super::eval_helpers::find_recursive_spread_operand(cx, &next_t, None)
                {
                    return super::eval_helpers::with_temp_evaluated(cx, op_id, running, |cx| {
                        resolve_spread(
                            cx,
                            env,
                            trace,
                            &use_op,
                            reason_op,
                            &replaced_t,
                            &ResolveSpreadType {
                                rrt_resolved: resolved_rev,
                                rrt_unresolved: unresolved,
                                rrt_resolve_to: resolve_to,
                                rrt_spread_loc: spread_loc,
                            },
                        )
                    });
                }
                return resolve_spread(
                    cx,
                    env,
                    trace,
                    &use_op,
                    reason_op,
                    &next_t,
                    &ResolveSpreadType {
                        rrt_resolved: resolved_rev,
                        rrt_unresolved: unresolved,
                        rrt_resolve_to: resolve_to,
                        rrt_spread_loc: spread_loc,
                    },
                );
            }
        }
    }
}

/// Resolves the spread of `t`, the next unresolved element of `resolve_spread_type`, and the
/// elements after it, once for each of the possible types of `t`.
pub(super) fn resolve_spread<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    t: &Type,
    resolve_spread_type: &ResolveSpreadType,
) -> Result<(), FlowJsException> {
    let trace = trace.map(DepthTrace::rec_trace);
    for l in possible_concrete_types_for_spread(cx, env, trace, reason_op, t)? {
        resolve_concrete_spread(cx, env, trace, use_op, reason_op, &l, resolve_spread_type)?;
    }
    Ok(())
}

fn resolve_concrete_spread<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    l: &Type,
    resolve_spread_type: &ResolveSpreadType,
) -> Result<(), FlowJsException> {
    let continue_with = |cx: &mut Context<'cx>, spread: Vec<ResolvedParam>| {
        let mut rrt_resolved = resolve_spread_type.rrt_resolved.dupe();
        spread
            .into_iter()
            .for_each(|param| rrt_resolved.push_front(param));
        resolve_spread_list_rec(
            cx,
            env,
            trace,
            use_op.dupe(),
            reason_op,
            rrt_resolved,
            resolve_spread_type.rrt_unresolved.dupe(),
            resolve_spread_type.rrt_resolve_to.clone(),
        )
    };
    match l.deref() {
        // The use of an implicitly instantiated type argument is under its frame.
        TypeInner::OpenT(tvar) => {
            let use_op = UseOp::frame(
                VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                use_op.dupe(),
            );
            let t = cx.resolve_tvar(tvar.id() as i32);
            return resolve_spread(cx, env, trace, &use_op, reason_op, &t, resolve_spread_type);
        }
        // `any` is obviously fine as a spread element. `Object` is fine because
        // any Iterable can be spread, and `Object` is the any type that covers
        // iterable objects.
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            return continue_with(cx, vec![ResolvedParam::ResolvedAnySpreadArg(l.dupe())]);
        }
        // A union of literals, whose members are all spread the same way, is spread as one of its
        // members, which is reported for all of them if it cannot be spread, and member by member
        // otherwise.
        TypeInner::UnionT(_, rep) => {
            let representative = rep
                .members_iter()
                .next()
                .expect("should have members: a union has at least two")
                .dupe();
            let speculative_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
            let spreadable = match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    resolve_concrete_spread(
                        cx,
                        env,
                        trace,
                        &speculative_use_op,
                        reason_op,
                        &representative,
                        resolve_spread_type,
                    )
                }),
            ) {
                Ok(()) => true,
                Err(FlowJsException::SpeculationSingletonError) => false,
                Err(e) => return Err(e),
            };
            if !spreadable {
                let use_op = flow_js_utils::union_representative_use_op(
                    cx,
                    l,
                    &representative,
                    use_op.dupe(),
                );
                return resolve_concrete_spread(
                    cx,
                    env,
                    trace,
                    &use_op,
                    reason_op,
                    &representative,
                    resolve_spread_type,
                );
            }
            return rep.members_iter().try_for_each(|member| {
                resolve_concrete_spread(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    member,
                    resolve_spread_type,
                )
            });
        }
        // An intersection is spread as the first of its members whose spread, with the elements
        // after it, holds. Each member resolves into a collector of its own, which is committed
        // when the member holds.
        TypeInner::IntersectionT(r, rep) => {
            let tout = match &resolve_spread_type.rrt_resolve_to {
                SpreadResolve::ResolveSpreadsToTupleType { tout, .. }
                | SpreadResolve::ResolveSpreadsToArrayLiteral { tout, .. }
                | SpreadResolve::ResolveSpreadsToArray { tout, .. } => Some(tout),
                SpreadResolve::ResolveSpreadsToMultiflowCallFull(..)
                | SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(..) => None,
            };
            let member_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
            let cases = rep
                .members_iter()
                .map(|member| {
                    let member = member.dupe();
                    let member_use_op = member_use_op.dupe();
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        let member_tout = TypeCollector::create();
                        let member_spread = ResolveSpreadType {
                            rrt_resolve_to: spread_resolve_into(
                                &resolve_spread_type.rrt_resolve_to,
                                &member_tout,
                            ),
                            ..resolve_spread_type.clone()
                        };
                        resolve_spread(
                            cx,
                            env,
                            trace,
                            &member_use_op,
                            reason_op,
                            &member,
                            &member_spread,
                        )?;
                        if let Some(tout) = tout {
                            (member_tout.collect_to_vec().into_iter()).for_each(|t| tout.add(t));
                        }
                        Ok(())
                    }) as _
                })
                .collect();
            let any = any_t::at(AnySource::AnyError(None), r.loc().dupe());
            return speculation_kit::try_custom(
                cx,
                env,
                Some(use_op.dupe()),
                None,
                Some(Box::new(move |_, _| {
                    if let Some(tout) = tout {
                        tout.add(any);
                    }
                    Ok(())
                })),
                reason_op.loc().dupe(),
                cases,
            );
        }
        _ => {}
    }
    let reason = reason_of_t(l);
    let spread_reason = match &resolve_spread_type.rrt_spread_loc {
        Some(loc) => reason.dupe().reposition(loc.dupe()),
        None => {
            match flow_js_utils::primary_reason_of_use_op(&strip_spread_anchor(use_op.dupe())) {
                Some(op_reason) => reason.dupe().reposition(op_reason.loc().dupe()),
                None => reason.dupe(),
            }
        }
    };
    let tuple_type_inexact = match &resolve_spread_type.rrt_resolve_to {
        SpreadResolve::ResolveSpreadsToTupleType { inexact, .. } => Some(*inexact),
        _ => None,
    };
    // A spread in a tuple type of a type of unknown length known only through its bound is
    // kept: the tuple type is generic until the type is known.
    let spread_variadic = |cx: &mut Context<'cx>| {
        continue_with(
            cx,
            vec![ResolvedParam::ResolvedVariadicSpreadArg(Box::new((
                spread_reason.dupe(),
                l.dupe(),
            )))],
        )
    };
    // Continue as if `any` was spread, which makes the tuple type `any`.
    let spread_any_error = |cx: &mut Context<'cx>| {
        continue_with(
            cx,
            vec![ResolvedParam::ResolvedAnySpreadArg(any_t::error(
                reason.dupe(),
            ))],
        )
    };
    // A generalized tuple type spreads its elements, in a tuple type, an array literal or
    // an argument list, as in TypeScript. A spread copies its elements into writable ones,
    // anchored at the spread site so errors on this spread are reported in the current file.
    if tuple_type_inexact != Some(true)
        && let TypeInner::NominalT { nominal_type, .. } = l.deref()
        && let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data)) =
            &nominal_type.nominal_id
    {
        let (strictness_kind, _) = generic_tuple_meta(nominal_type);
        let spread = data
            .elements
            .iter()
            .zip(nominal_type.nominal_type_args.iter())
            .map(|(item, (_, _, t, _))| match item {
                nominal::GenericTupleElement::Element { name, optional, .. } => {
                    ResolvedParam::ResolvedArg(Box::new(ResolvedArgData(
                        TupleElement {
                            reason: spread_reason.dupe(),
                            name: name.dupe(),
                            t: t.dupe(),
                            polarity: Polarity::Neutral,
                            optional: *optional,
                        },
                        None,
                    )))
                }
                nominal::GenericTupleElement::Rest { .. } => {
                    ResolvedParam::ResolvedSpreadArg(Box::new(ResolvedSpreadArgData(
                        spread_reason.dupe(),
                        ArrType::ArrayAT(Box::new(ArrayATData {
                            elem_t: t.dupe(),
                            tuple_view: None,
                            react_dro: None,
                            strictness_kind,
                            literal: ArrLiteral::NonLiteral,
                            fresh: false,
                        })),
                        None,
                    )))
                }
                nominal::GenericTupleElement::Variadic { .. } => {
                    ResolvedParam::ResolvedVariadicSpreadArg(Box::new((
                        spread_reason.dupe(),
                        t.dupe(),
                    )))
                }
            })
            .collect();
        return continue_with(cx, spread);
    }
    // A type known only through its bound. A spread in a tuple type must be an array or a
    // tuple, so a nominal type there, such as a stuck evaluation, is seen as its upper
    // bound.
    let (lt, generic, bounded) = match l.deref() {
        TypeInner::GenericT(
            deref!(GenericTData {
                bound,
                id,
                reason: gen_reason,
                ..
            }),
        ) => {
            let repos = reposition_reason(cx, env, None, gen_reason, false, bound)?;
            (repos, Some(id.clone()), true)
        }
        TypeInner::NominalT { nominal_type, .. }
            if tuple_type_inexact.is_some()
                && let Some(upper_t) = &nominal_type.upper_t =>
        {
            (upper_t.dupe(), None, true)
        }
        _ => (l.dupe(), None, false),
    };
    if bounded
        && tuple_type_inexact.is_some()
        && resolve_spread_type.rrt_resolved.iter().any(is_rest_spread)
    {
        return spread_variadic(cx);
    }
    let arrtype = match lt.deref() {
        TypeInner::DefT(_, deref!(DefTInner::ArrT(arrtype))) => {
            // Arrays
            match (&resolve_spread_type.rrt_resolve_to, arrtype.as_ref()) {
                (
                    SpreadResolve::ResolveSpreadsToTupleType {
                        inexact,
                        strictness_kind,
                        ..
                    },
                    ArrType::ArrayAT(
                        deref!(ArrayATData {
                            tuple_view: None,
                            ..
                        }),
                    )
                    | ArrType::ROArrayAT(deref!(ROArrayATData { .. }))
                    | ArrType::TupleAT(deref!(TupleATData { rest: Some(_), .. })),
                ) if *inexact
                    || bounded
                    || (!resolve_spread_type.rrt_unresolved.is_empty()
                        && *strictness_kind == TypeStrictnessKind::Flow) =>
                {
                    if bounded && !*inexact {
                        return spread_variadic(cx);
                    }
                    // Only the last spread of a tuple type written in Flow can have an
                    // unknown number of elements, which become its rest element. One
                    // written in TypeScript is checked once its spreads are resolved.
                    let error = match arrtype.as_ref() {
                        ArrType::TupleAT(_) => {
                            let loc = match resolve_spread_type.rrt_unresolved.first() {
                                Some(UnresolvedParam::UnresolvedArg(
                                    deref!(UnresolvedArgData(elem, _)),
                                )) => elem.reason.loc().dupe(),
                                Some(UnresolvedParam::UnresolvedSpreadArg(
                                    deref!((t, spread_loc)),
                                )) => spread_loc
                                    .as_ref()
                                    .unwrap_or_else(|| reason_of_t(t).loc())
                                    .dupe(),
                                None => reason_op.loc().dupe(),
                            };
                            ErrorMessage::ETupleElementAfterRestSpread(loc)
                        }
                        _ => ErrorMessage::ETupleInvalidTypeSpread(Box::new(
                            ETupleInvalidTypeSpreadData {
                                spread_loc: reason_op.loc().dupe(),
                                argument: flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    reason.dupe(),
                                ),
                            },
                        )),
                    };
                    flow_js_utils::add_output_with_env(cx, env, error)?;
                    return spread_any_error(cx);
                }
                _ => (**arrtype).clone(),
            }
        }
        // A spread in a tuple type of a type known only through a bound that is not an
        // array type, such as a union of arrays or the branches of a stuck conditional
        // type, is kept when the bound is spreadable, wherever it is in the tuple type. The
        // bound is not taken apart. An inexact tuple type cannot have such a spread, which
        // has an unknown number of elements.
        _ if bounded && let Some(inexact) = tuple_type_inexact => {
            let arr_t = Type::new(TypeInner::DefT(
                reason.dupe().replace_desc_new(None),
                DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                    ROArrayATData {
                        elem_t: mixed_t::why(reason.dupe()),
                        react_dro: None,
                        literal: ArrLiteral::NonLiteral,
                    },
                ))))),
            ));
            let spreadable = !inexact
                && match speculation_kit::try_singleton_throw_on_failure(
                    cx,
                    env,
                    trace.unwrap_or_else(DepthTrace::unit_trace),
                    lt.dupe(),
                    use_op.dupe(),
                    arr_t,
                ) {
                    Ok(()) => true,
                    Err(FlowJsException::SpeculationSingletonError) => false,
                    Err(e) => return Err(e),
                };
            if !spreadable {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::ETupleInvalidTypeSpread(Box::new(ETupleInvalidTypeSpreadData {
                        spread_loc: reason_op.loc().dupe(),
                        argument: flow_js_utils::type_reference_with_reason_for_error(
                            l,
                            reason.dupe(),
                        ),
                    })),
                )?;
                return spread_any_error(cx);
            }
            return spread_variadic(cx);
        }
        _ => {
            // Non-array non-any iterables, opaque arrays, etc
            enum ResolveTo {
                Iterable,
                Array,
            }
            let resolve_to = match &resolve_spread_type.rrt_resolve_to {
                // Spreading iterables in a type context is always OK
                SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(_, _) => ResolveTo::Iterable,
                // Otherwise we're spreading values
                SpreadResolve::ResolveSpreadsToArray { .. }
                | SpreadResolve::ResolveSpreadsToArrayLiteral { .. }
                | SpreadResolve::ResolveSpreadsToMultiflowCallFull(_, _) => {
                    // Babel's "loose mode" array spread transform deviates from
                    // the spec by assuming the spread argument is always an
                    // array. If the babel_loose_array_spread option is set, model
                    // this assumption.
                    if cx.babel_loose_array_spread() {
                        ResolveTo::Array
                    } else {
                        ResolveTo::Iterable
                    }
                }
                SpreadResolve::ResolveSpreadsToTupleType { .. } => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::ETupleInvalidTypeSpread(Box::new(
                            ETupleInvalidTypeSpreadData {
                                spread_loc: reason_op.loc().dupe(),
                                argument: flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    reason.dupe(),
                                ),
                            },
                        )),
                    )?;
                    return spread_any_error(cx);
                }
            };
            let resolve_to_type = |cx: &mut Context<'cx>, elem_t: Type| match resolve_to {
                ResolveTo::Iterable => {
                    let targs = vec![
                        elem_t,
                        unsoundness::why(UnsoundnessKind::ResolveSpread, reason.dupe()),
                        unsoundness::why(UnsoundnessKind::ResolveSpread, reason.dupe()),
                    ];
                    let iterable_reason = reason.dupe().replace_desc_new(None);
                    get_builtin_typeapp(cx, env, &iterable_reason, None, "Iterable", targs)
                }
                ResolveTo::Array => {
                    let arr_reason = reason.dupe().replace_desc_new(None);
                    Type::new(TypeInner::DefT(
                        arr_reason,
                        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                            ROArrayATData {
                                elem_t,
                                react_dro: None,
                                literal: ArrLiteral::NonLiteral,
                            },
                        ))))),
                    ))
                }
            };
            // The element type is the union of the lower bounds the walk finds for it.
            let bounds = implicit_instantiation::bounds_of_subtyping(
                cx,
                env,
                trace,
                reason,
                1,
                |cx, markers| (l.dupe(), resolve_to_type(cx, markers[0].dupe())),
            )?;
            let collector = type_collector::TypeCollector::create();
            for t in
                (bounds.into_iter()).flat_map(implicit_instantiation::MarkerBounds::into_lowers)
            {
                collector.add(t);
            }
            let elem_t =
                tvar_resolver::mk_fully_resolved_of_collector(cx, reason.dupe(), &collector);
            let resolve_to_type = resolve_to_type(cx, elem_t.dupe());
            match trace {
                Some(trace) => rec_flow_t(cx, env, trace, use_op.dupe(), (l, &resolve_to_type))?,
                None => flow_t(cx, env, use_op.dupe(), (l, &resolve_to_type))?,
            }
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
    let guard_t = match lt.deref() {
        TypeInner::DefT(_, deref!(DefTInner::ArrT(_))) => elemt_of_arrtype(&arrtype),
        _ => l.dupe(),
    };
    let continue_with_spread = |cx: &mut Context<'cx>, arrtype: ArrType| {
        continue_with(
            cx,
            vec![ResolvedParam::ResolvedSpreadArg(Box::new(
                ResolvedSpreadArgData(spread_reason.dupe(), arrtype, generic.clone()),
            ))],
        )
    };
    match &resolve_spread_type.rrt_resolve_to {
        // Any ResolveSpreadsTo* which does some sort of constant folding needs to
        // carry an id around to break the infinite recursion that constant
        // constant folding can trigger
        SpreadResolve::ResolveSpreadsToTupleType {
            id: cfe_id, tout, ..
        }
        | SpreadResolve::ResolveSpreadsToArrayLiteral {
            id: cfe_id, tout, ..
        } => {
            // You might come across code like
            //
            // for (let x = 1; x < 3; x++) { foo = [...foo, x]; }
            //
            // where every time you spread foo, you flow another type into foo. So
            // each time `foo` is spread, it might produce a new spread of `foo` with a new
            // type.
            //
            // Here is how we avoid this:
            //
            // 1. We use ConstFoldExpansion to detect when we see a spread multiple times
            // 2. When we see a spread multiple times, we resolve it to a more general type.
            //    This should prevent more distinct lower bounds from flowing in
            let pos = resolve_spread_type.rrt_resolved.len() as i32;
            const_fold_expansion::guard_type(
                cx,
                *cfe_id,
                &guard_t,
                pos,
                |cx, recursion_depth| -> Result<(), FlowJsException> {
                    match recursion_depth {
                        // The first time we see this, we process it normally
                        0 => continue_with_spread(cx, arrtype.clone()),
                        1 => {
                            let (literal, fresh) = match &resolve_spread_type.rrt_resolve_to {
                                SpreadResolve::ResolveSpreadsToArrayLiteral {
                                    literal,
                                    fresh,
                                    ..
                                } => (*literal, *fresh),
                                _ => (ArrLiteral::NonLiteral, false),
                            };
                            // To avoid infinite recursion, let's deconstruct to a simpler case
                            // where we no longer resolve to a tuple but instead just resolve to
                            // an array.
                            resolve_spread(
                                cx,
                                env,
                                trace,
                                use_op,
                                reason_op,
                                l,
                                &ResolveSpreadType {
                                    rrt_resolved: resolve_spread_type.rrt_resolved.dupe(),
                                    rrt_unresolved: resolve_spread_type.rrt_unresolved.dupe(),
                                    rrt_resolve_to: SpreadResolve::ResolveSpreadsToArray {
                                        tout: tout.dupe(),
                                        literal,
                                        fresh,
                                    },
                                    rrt_spread_loc: resolve_spread_type.rrt_spread_loc.dupe(),
                                },
                            )
                        }
                        // We've already deconstructed, so there's nothing left to do
                        _ => Ok(()),
                    }
                },
            )
        }
        SpreadResolve::ResolveSpreadsToMultiflowCallFull(cfe_id, _)
        | SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(cfe_id, _) => {
            let pos = resolve_spread_type.rrt_resolved.len() as i32;
            const_fold_expansion::guard_type(
                cx,
                *cfe_id,
                &guard_t,
                pos,
                |cx, recursion_depth| -> Result<(), FlowJsException> {
                    match recursion_depth {
                        // The first time we see this, we process it normally
                        0 => continue_with_spread(cx, arrtype.clone()),
                        1 => {
                            //  Consider
                            //
                            // function foo(...args) { foo(1, ...args); }
                            //  foo();
                            //
                            // Because args is unannotated, we try to infer it. However, due to
                            // the constant folding we do with spread arguments, we'll first
                            // infer that it is [], then [] | [1], then [] | [1] | [1,1] ...etc
                            //
                            // We can recognize that we're stuck in a constant folding loop. But
                            // how to break it?
                            //
                            // In this case, we are constant folding by recognizing when args is
                            // a tuple or an array literal. We can break the loop by turning
                            // tuples or array literals into simple arrays.
                            let new_arrtype = match &arrtype {
                                // These can get us into constant folding loops
                                ArrType::ArrayAT(
                                    deref!(ArrayATData {
                                        elem_t,
                                        tuple_view: Some(_),
                                        react_dro,
                                        strictness_kind,
                                        ..
                                    }),
                                ) => ArrType::ArrayAT(Box::new(ArrayATData {
                                    elem_t: elem_t.dupe(),
                                    tuple_view: None,
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: arrtype.literal(),
                                    fresh: arrtype.fresh(),
                                })),
                                ArrType::TupleAT(
                                    deref!(TupleATData {
                                        elem_t,
                                        react_dro,
                                        strictness_kind,
                                        ..
                                    }),
                                ) => ArrType::ArrayAT(Box::new(ArrayATData {
                                    elem_t: elem_t.dupe(),
                                    tuple_view: None,
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: arrtype.literal(),
                                    fresh: arrtype.fresh(),
                                })),
                                // These cannot
                                ArrType::ArrayAT(
                                    deref!(ArrayATData {
                                        tuple_view: None,
                                        ..
                                    }),
                                )
                                | ArrType::ROArrayAT(deref!(ROArrayATData { .. })) => {
                                    arrtype.clone()
                                }
                            };
                            continue_with_spread(cx, new_arrtype)
                        }
                        _ => Ok(()),
                    }
                },
            )
        }
        // no caching
        SpreadResolve::ResolveSpreadsToArray { .. } => continue_with_spread(cx, arrtype),
    }
}

/// `resolve_to` with what it resolves to collected in `tout`, if it collects it.
fn spread_resolve_into(resolve_to: &SpreadResolve, tout: &TypeCollector) -> SpreadResolve {
    match resolve_to {
        SpreadResolve::ResolveSpreadsToTupleType {
            id,
            inexact,
            tout: _,
            strictness_kind,
        } => SpreadResolve::ResolveSpreadsToTupleType {
            id: *id,
            inexact: *inexact,
            tout: tout.dupe(),
            strictness_kind: *strictness_kind,
        },
        SpreadResolve::ResolveSpreadsToArrayLiteral {
            id,
            kind,
            literal,
            fresh,
            tout: _,
        } => SpreadResolve::ResolveSpreadsToArrayLiteral {
            id: *id,
            kind: *kind,
            literal: *literal,
            fresh: *fresh,
            tout: tout.dupe(),
        },
        SpreadResolve::ResolveSpreadsToArray {
            tout: _,
            literal,
            fresh,
        } => SpreadResolve::ResolveSpreadsToArray {
            tout: tout.dupe(),
            literal: *literal,
            fresh: *fresh,
        },
        SpreadResolve::ResolveSpreadsToMultiflowCallFull(..)
        | SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(..) => resolve_to.clone(),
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

/// Whether `t` is a generalized tuple type (`StuckEvalForSpreadTupleType`).
pub(crate) fn is_generic_tuple_type(t: &Type) -> bool {
    matches!(
        t.deref(),
        TypeInner::NominalT { nominal_type, .. }
            if matches!(
                nominal_type.nominal_id,
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_))
            )
    )
}

/// Whether a spread of `t` stays generic: `t` is a type parameter or a generalized tuple type.
fn is_generic_spread_operand(t: &Type) -> bool {
    matches!(t.deref(), TypeInner::GenericT(_)) || is_generic_tuple_type(t)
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
        ) if is_rest_spread(param) => ResolvedParam::ResolvedVariadicSpreadArg(Box::new((
            reason.dupe(),
            Type::new(TypeInner::GenericT(Box::new(GenericTData {
                id: id.clone(),
                bound: Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(arrtype.clone()))),
                )),
                reason: reason.dupe(),
                name: id.subst_name(),
                no_infer: false,
            }))),
        ))),
        _ => param.clone(),
    }
}

/// Whether `resolved` contains a spread of unknown length before another element.
fn has_non_last_rest_spread(
    resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
) -> bool {
    let mut seen_rest = false;
    for param in resolved.iter() {
        if seen_rest {
            return true;
        }
        if is_rest_spread(param) {
            seen_rest = true;
        }
    }
    false
}

/// Collapses `first_rest..=last_opt_or_rest` into a single `Rest` element of their union (mirroring
/// TypeScript's `createNormalizedTupleType`), ensuring at most one `Rest` element remains.
pub(crate) fn collapse_spread_tuple_rests<'cx>(
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    items: &mut Vec<(nominal::GenericTupleElement, Type, Option<Reason>)>,
) {
    use nominal::GenericTupleElement as G;
    let first_rest = items
        .iter()
        .position(|(item, _, _)| matches!(item, G::Rest { .. }));
    let last_opt_or_rest = items.iter().rposition(|(item, _, _)| {
        matches!(item, G::Rest { .. } | G::Element { optional: true, .. })
    });
    if let (Some(first), Some(last)) = (first_rest, last_opt_or_rest)
        && first < last
    {
        let mut ts = Vec::new();
        let mut all_readonly = true;
        let reason = reason_of_t(&items[first].1).dupe();
        for (item, t, _) in &items[first..=last] {
            if item.polarity() != Polarity::Positive {
                all_readonly = false;
            }
            match item {
                G::Element { optional, .. } => ts.push(type_util::slot_value_t(t, *optional)),
                G::Rest { .. } => ts.push(t.dupe()),
                G::Variadic { .. } => ts.push(spread_element_type(cx, use_op.dupe(), t)),
            }
        }
        let merged = (
            G::Rest {
                polarity: if all_readonly {
                    Polarity::Positive
                } else {
                    Polarity::Neutral
                },
            },
            type_util::union_of_ts(reason, ts, None),
            None,
        );
        items.splice(first..=last, [merged]);
    }
}

/// Builds a `TupleAT`, `ArrayAT`/`ROArrayAT` (when only a rest element), or
/// `NominalT(StuckEvalForSpreadTupleType)` from `items` (and `bound_items` for the upper bound
/// when variadic bounds were expanded; pass `None` to use `items`).
pub(crate) fn pack_spread_tuple_from_items<'cx>(
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    reason_op: &Reason,
    mut items: Vec<(nominal::GenericTupleElement, Type, Option<Reason>)>,
    bound_items: Option<&[(nominal::GenericTupleElement, Type, Option<Reason>)]>,
    strictness_kind: TypeStrictnessKind,
    literal: ArrLiteral,
) -> Type {
    use flow_common::subst_name::SubstName;
    use nominal::GenericTupleElement as G;
    use type_util::slot_value_t;
    use type_util::union_of_ts;

    collapse_spread_tuple_rests(cx, use_op, &mut items);
    let needs_generic_tuple = items.iter().enumerate().any(|(i, (item, _, _))| {
        matches!(item, G::Variadic { .. })
            || (matches!(item, G::Rest { .. }) && i + 1 < items.len())
    });
    if !needs_generic_tuple {
        let mut elements = Vec::new();
        let mut rest = None;
        for (item, et, elem_reason) in items {
            match item {
                G::Element {
                    name,
                    optional,
                    polarity,
                } => elements.push(TupleElement {
                    reason: elem_reason.unwrap_or_else(|| reason_of_t(&et).dupe()),
                    name,
                    t: et,
                    polarity,
                    optional,
                }),
                G::Rest { polarity } => {
                    rest = Some(TupleElement {
                        reason: reason_of_t(&et).dupe(),
                        name: None,
                        t: et,
                        polarity,
                        optional: false,
                    });
                }
                G::Variadic { .. } => {}
            }
        }
        let ts: Vec<Type> = elements
            .iter()
            .chain(rest.iter())
            .map(|e| slot_value_t(&e.t, e.optional))
            .collect();
        let elem_t = union_of_ts(reason_op.dupe(), ts, None);
        let arrtype = match &rest {
            Some(TupleElement {
                polarity: Polarity::Positive,
                ..
            }) if elements.is_empty() => ArrType::ROArrayAT(Box::new(ROArrayATData {
                elem_t,
                react_dro: None,
                literal,
            })),
            Some(_) if elements.is_empty() => ArrType::ArrayAT(Box::new(ArrayATData {
                elem_t,
                tuple_view: None,
                react_dro: None,
                strictness_kind,
                literal,
                fresh: false,
            })),
            _ => {
                let (num_required, _) = flow_js_utils::tuple_arity(&elements);
                ArrType::TupleAT(Box::new(TupleATData {
                    elem_t,
                    arity: (num_required as i32, elements.len() as i32),
                    elements: elements.into(),
                    inexact: false,
                    rest,
                    react_dro: None,
                    strictness_kind,
                    literal,
                    fresh: false,
                }))
            }
        };
        return Type::new(TypeInner::DefT(
            reason_op.dupe(),
            DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
        ));
    }

    let upper_source = bound_items.unwrap_or(&items);
    let elements: Vec<TupleElement> = upper_source
        .iter()
        .map_while(|(item, et, elem_reason)| match item {
            G::Element {
                name,
                optional,
                polarity,
            } => Some(TupleElement {
                reason: elem_reason
                    .as_ref()
                    .map_or_else(|| reason_of_t(et).dupe(), |r| r.dupe()),
                name: name.dupe(),
                t: et.dupe(),
                polarity: *polarity,
                optional: *optional,
            }),
            G::Rest { .. } | G::Variadic { .. } => None,
        })
        .collect();
    let (num_required, _) = flow_js_utils::tuple_arity(&elements);
    let tail_items = &upper_source[elements.len()..];
    let rest_polarity = if !tail_items.is_empty()
        && tail_items
            .iter()
            .all(|(item, _, _)| item.polarity() == Polarity::Positive)
    {
        Polarity::Positive
    } else {
        Polarity::Neutral
    };
    let rest_ts = tail_items
        .iter()
        .map(|(item, et, _)| match item {
            G::Element { optional, .. } => slot_value_t(et, *optional),
            G::Rest { .. } => et.dupe(),
            G::Variadic { .. } => spread_element_type(cx, use_op.dupe(), et),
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
        if rest_polarity == Polarity::Positive {
            ArrType::ROArrayAT(Box::new(ROArrayATData {
                elem_t,
                react_dro: None,
                literal,
            }))
        } else {
            ArrType::ArrayAT(Box::new(ArrayATData {
                elem_t,
                tuple_view: None,
                react_dro: None,
                strictness_kind,
                literal,
                fresh: false,
            }))
        }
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
                polarity: rest_polarity,
                optional: false,
            }),
            react_dro: None,
            strictness_kind,
            literal,
            fresh: false,
        }))
    };
    let (kinds, nominal_type_args): (Vec<G>, Vec<_>) = items
        .into_iter()
        .enumerate()
        .map(|(i, (kind, t, elem_reason))| {
            let polarity = kind.polarity();
            let arg = (
                SubstName::synthetic(i.to_string().into(), None, vec![]),
                elem_reason.unwrap_or_else(|| reason_of_t(&t).dupe()),
                t,
                Some(polarity),
            );
            (kind, arg)
        })
        .unzip();
    Type::new(TypeInner::NominalT {
        reason: reason_op.dupe(),
        nominal_type: Rc::new(NominalType::new(NominalTypeInner {
            nominal_id: nominal::Id::StuckEval(
                nominal::StuckEvalKind::StuckEvalForSpreadTupleType(Rc::new(
                    nominal::SpreadTupleTypeData {
                        elements: kinds,
                        strictness_kind,
                    },
                )),
            ),
            underlying_t: nominal::UnderlyingT::FullyOpaque,
            lower_t: None,
            upper_t: Some(Type::new(TypeInner::DefT(
                reason_op.dupe(),
                DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
            ))),
            nominal_type_args: nominal_type_args.into(),
        })),
    })
}

/// An element of a tuple being constructed or transformed (`ReadOnly`, `Partial`, `Required`,
/// `arr_rest`, or spread resolution).
pub(super) enum SpreadTupleItem {
    Element(TupleElement),
    Rest { t: Type, polarity: Polarity },
    Variadic { t: Type, polarity: Polarity },
}

/// Extracts the strictness kind and literal flag of a `StuckEvalForSpreadTupleType`.
pub(super) fn generic_tuple_meta(nominal_type: &NominalType) -> (TypeStrictnessKind, ArrLiteral) {
    let strictness_kind = match &nominal_type.nominal_id {
        nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data)) => {
            data.strictness_kind
        }
        _ => TypeStrictnessKind::Flow,
    };
    let literal = match nominal_type.upper_t.as_deref() {
        Some(TypeInner::DefT(
            _,
            deref!(DefTInner::ArrT(deref!(ArrType::TupleAT(deref!(
                TupleATData { literal, .. }
            ))))),
        ))
        | Some(TypeInner::DefT(
            _,
            deref!(DefTInner::ArrT(deref!(ArrType::ArrayAT(deref!(
                ArrayATData { literal, .. }
            ))))),
        ))
        | Some(TypeInner::DefT(
            _,
            deref!(DefTInner::ArrT(deref!(ArrType::ROArrayAT(deref!(
                ROArrayATData { literal, .. }
            ))))),
        )) => *literal,
        _ => ArrLiteral::NonLiteral,
    };
    (strictness_kind, literal)
}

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

/// Builds a normalized tuple type from `items`, validating elements, expanding variadic bounds for
/// `upper_t`, and packing via `pack_spread_tuple_from_items`.
pub(super) fn build_tuple_from_items<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    items: Vec<SpreadTupleItem>,
    strictness_kind: TypeStrictnessKind,
    literal: ArrLiteral,
) -> Result<Type, FlowJsException> {
    use nominal::GenericTupleElement as G;

    // `[...T]` is `T`.
    if let [
        SpreadTupleItem::Variadic {
            t,
            polarity: Polarity::Neutral,
        },
    ] = items.as_slice()
    {
        return Ok(t.dupe());
    }

    let all_elements: Vec<TupleElement> = items
        .iter()
        .filter_map(|item| match item {
            SpreadTupleItem::Element(elem) => Some(elem.clone()),
            SpreadTupleItem::Rest { .. } | SpreadTupleItem::Variadic { .. } => None,
        })
        .collect();
    let (valid, _) = flow_js_utils::validate_tuple_elements(
        cx,
        env,
        reason_op,
        literal == ArrLiteral::NonLiteral,
        &all_elements,
    )?;
    if !valid {
        return Ok(any_t::error(reason_op.dupe()));
    }

    let mut items: Vec<(G, Type, Option<Reason>)> = items
        .into_iter()
        .map(|item| match item {
            SpreadTupleItem::Element(TupleElement {
                reason,
                name,
                optional,
                polarity,
                t,
            }) => (
                G::Element {
                    name,
                    optional,
                    polarity,
                },
                t,
                Some(reason),
            ),
            SpreadTupleItem::Rest { t, polarity, .. } => (G::Rest { polarity }, t, None),
            SpreadTupleItem::Variadic { t, polarity } => (G::Variadic { polarity }, t, None),
        })
        .collect();
    collapse_spread_tuple_rests(cx, use_op, &mut items);

    let mut bound_items = Vec::new();
    for (item, t, elem_reason) in &items {
        let G::Variadic { polarity } = *item else {
            bound_items.push((item.clone(), t.dupe(), elem_reason.dupe()));
            continue;
        };
        let bound = match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { bound, .. })) => Some(bound.dupe()),
            TypeInner::NominalT { nominal_type, .. } => nominal_type.upper_t.dupe(),
            _ => None,
        };
        let expanded = match bound {
            Some(bound) => {
                match possible_concrete_types_for_inspection(
                    cx,
                    env,
                    trace,
                    reason_of_t(&bound),
                    &bound,
                )?
                .as_slice()
                {
                    [TypeInner::DefT(_, deref!(DefTInner::ArrT(arrtype)))] => {
                        let tuple_parts = match arrtype.as_ref() {
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elements,
                                    rest,
                                    inexact: false,
                                    ..
                                }),
                            ) if !elements.is_empty() => Some((elements, rest)),
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: Some(tv),
                                    ..
                                }),
                            ) if !tv.inexact && !tv.elements.is_empty() => {
                                Some((&tv.elements, &tv.rest))
                            }
                            _ => None,
                        };
                        tuple_parts.map(|(elements, rest)| {
                            let mut out: Vec<(G, Type, Option<Reason>)> = elements
                                .iter()
                                .map(|elem| {
                                    (
                                        G::Element {
                                            name: elem.name.dupe(),
                                            optional: elem.optional,
                                            polarity,
                                        },
                                        propagate_dro(cx, elem.t.dupe(), arrtype),
                                        None,
                                    )
                                })
                                .collect();
                            if let Some(rest) = rest {
                                out.push((
                                    G::Rest { polarity },
                                    propagate_dro(cx, rest.t.dupe(), arrtype),
                                    None,
                                ));
                            }
                            out
                        })
                    }
                    [TypeInner::NominalT { nominal_type, .. }]
                        if let nominal::Id::StuckEval(
                            nominal::StuckEvalKind::StuckEvalForSpreadTupleType(inner_data),
                        ) = &nominal_type.nominal_id
                            && inner_data
                                .elements
                                .iter()
                                .any(|i| matches!(i, G::Element { .. })) =>
                    {
                        Some(
                            inner_data
                                .elements
                                .iter()
                                .zip(nominal_type.nominal_type_args.iter())
                                .map(|(inner, (_, _, inner_t, _))| {
                                    let mapped = match inner {
                                        G::Element { name, optional, .. } => G::Element {
                                            name: name.dupe(),
                                            optional: *optional,
                                            polarity,
                                        },
                                        G::Rest { .. } => G::Rest { polarity },
                                        G::Variadic { .. } => G::Variadic { polarity },
                                    };
                                    (mapped, inner_t.dupe(), None)
                                })
                                .collect(),
                        )
                    }
                    _ => None,
                }
            }
            None => None,
        };
        match expanded {
            Some(expanded) => bound_items.extend(expanded),
            None => bound_items.push((item.clone(), t.dupe(), elem_reason.dupe())),
        }
    }
    Ok(pack_spread_tuple_from_items(
        cx,
        use_op,
        reason_op,
        items,
        Some(&bound_items),
        strictness_kind,
        literal,
    ))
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

/// Adds to `tout` the rest of the array `t` from its element `index` on, for an array pattern or a
/// rest parameter.
pub(super) fn arr_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason: &Reason,
    index: i32,
    literal: bool,
    t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    let i = index as usize;
    for l in possible_concrete_types_for_arr_rest(cx, env, trace, reason, t)? {
        match l.deref() {
            TypeInner::NominalT { nominal_type, .. }
                if let nominal::Id::StuckEval(
                    nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data),
                ) = &nominal_type.nominal_id =>
            {
                let items = &data.elements;
                let (strictness_kind, _) = generic_tuple_meta(nominal_type);
                let fixed_len = items
                    .iter()
                    .take_while(|item| matches!(item, nominal::GenericTupleElement::Element { .. }))
                    .count();
                let literal = ArrLiteral::of_literal(literal);
                let result = if i <= fixed_len {
                    let sliced: Vec<SpreadTupleItem> = items[i..]
                        .iter()
                        .zip(nominal_type.nominal_type_args[i..].iter())
                        .map(|(item, (_, r, t, _))| match item {
                            nominal::GenericTupleElement::Element { name, optional, .. } => {
                                SpreadTupleItem::Element(TupleElement {
                                    reason: r.dupe(),
                                    name: name.dupe(),
                                    t: t.dupe(),
                                    polarity: Polarity::Neutral,
                                    optional: *optional,
                                })
                            }
                            nominal::GenericTupleElement::Rest { .. } => SpreadTupleItem::Rest {
                                t: t.dupe(),
                                polarity: Polarity::Neutral,
                            },
                            nominal::GenericTupleElement::Variadic { .. } => {
                                SpreadTupleItem::Variadic {
                                    t: t.dupe(),
                                    polarity: Polarity::Neutral,
                                }
                            }
                        })
                        .collect();
                    build_tuple_from_items(
                        cx,
                        env,
                        trace,
                        use_op,
                        reason,
                        sliced,
                        strictness_kind,
                        literal,
                    )?
                } else {
                    let ts: Vec<Type> = items[fixed_len..]
                        .iter()
                        .zip(nominal_type.nominal_type_args[fixed_len..].iter())
                        .map(|(item, (_, _, t, _))| match item {
                            nominal::GenericTupleElement::Element { optional, .. } => {
                                type_util::slot_value_t(t, *optional)
                            }
                            nominal::GenericTupleElement::Rest { .. } => t.dupe(),
                            nominal::GenericTupleElement::Variadic { .. } => {
                                spread_element_type(cx, use_op.dupe(), t)
                            }
                        })
                        .collect();
                    let elem_t =
                        type_util::union_of_ts(reason.dupe().replace_desc_new(None), ts, None);
                    Type::new(TypeInner::DefT(
                        reason.dupe(),
                        DefT::new(DefTInner::ArrT(Rc::new(ArrType::ArrayAT(Box::new(
                            ArrayATData {
                                elem_t,
                                tuple_view: None,
                                react_dro: None,
                                strictness_kind,
                                literal,
                                fresh: false,
                            },
                        ))))),
                    ))
                };
                tout.add(result);
            }
            TypeInner::DefT(_, deref!(DefTInner::ArrT(arrtype))) => {
                let arrtype = match arrtype.deref() {
                    ArrType::ArrayAT(
                        deref!(ArrayATData {
                            tuple_view: None,
                            ..
                        }),
                    )
                    | ArrType::ROArrayAT(deref!(ROArrayATData { .. })) => arrtype.deref().clone(),
                    ArrType::ArrayAT(
                        deref!(ArrayATData {
                            elem_t,
                            tuple_view: Some(tuple_view),
                            react_dro,
                            strictness_kind,
                            ..
                        }),
                    ) => {
                        let elements =
                            tuple_view.elements[i.min(tuple_view.elements.len())..].to_vec();
                        let (num_req, num_total) = tuple_view.arity;
                        let arity = (
                            (num_req as i64 - i as i64).max(0) as i32,
                            (num_total as i64 - i as i64).max(0) as i32,
                        );
                        // An array with only a rest element has no tuple view.
                        let tuple_view = match &tuple_view.rest {
                            Some(_) if elements.is_empty() => None,
                            _ => Some(TupleView {
                                kind: tuple_view.kind,
                                elements: elements.into(),
                                arity,
                                inexact: tuple_view.inexact,
                                rest: tuple_view.rest.dupe(),
                            }),
                        };
                        ArrType::ArrayAT(Box::new(ArrayATData {
                            elem_t: elem_t.dupe(),
                            tuple_view,
                            react_dro: react_dro.clone(),
                            strictness_kind: *strictness_kind,
                            literal: ArrLiteral::of_literal(literal),
                            fresh: false,
                        }))
                    }
                    ArrType::TupleAT(
                        deref!(TupleATData {
                            elem_t,
                            elements,
                            arity: (num_req, num_total),
                            inexact,
                            rest,
                            react_dro,
                            strictness_kind,
                            ..
                        }),
                    ) => {
                        let elements = &elements[i.min(elements.len())..];
                        // The element type of an exact tuple is the union of its elements.
                        let elem_t = if *inexact {
                            elem_t.dupe()
                        } else {
                            type_util::union_of_ts(
                                reason.dupe().replace_desc(None),
                                elements
                                    .iter()
                                    .chain(rest)
                                    .map(|elem| type_util::slot_value_t(&elem.t, elem.optional))
                                    .collect(),
                                None,
                            )
                        };
                        match rest {
                            // A tuple with only a rest element is an array.
                            Some(_) if elements.is_empty() => {
                                ArrType::ArrayAT(Box::new(ArrayATData {
                                    elem_t,
                                    tuple_view: None,
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: ArrLiteral::of_literal(literal),
                                    fresh: false,
                                }))
                            }
                            _ => ArrType::TupleAT(Box::new(TupleATData {
                                elem_t,
                                elements: elements.to_vec().into(),
                                arity: (
                                    (*num_req as i64 - i as i64).max(0) as i32,
                                    (*num_total as i64 - i as i64).max(0) as i32,
                                ),
                                inexact: *inexact,
                                rest: rest.dupe(),
                                react_dro: react_dro.clone(),
                                strictness_kind: *strictness_kind,
                                literal: ArrLiteral::of_literal(literal),
                                fresh: false,
                            })),
                        }
                    }
                };
                tout.add(Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::ArrT(Rc::new(
                        arrtype.with_literal(ArrLiteral::of_literal(literal), false),
                    ))),
                )));
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                tout.add(flow_js_utils::any_result(&l, reason.dupe()));
            }
            // The rest of an intersection is the rest of the first of its members that has one.
            TypeInner::IntersectionT(r, rep) => {
                let member_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
                let cases = rep
                    .members_iter()
                    .map(|member| {
                        let member = member.dupe();
                        let member_use_op = member_use_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            let member_tout = TypeCollector::create();
                            arr_rest(
                                cx,
                                env,
                                trace,
                                &member_use_op,
                                reason,
                                index,
                                literal,
                                &member,
                                &member_tout,
                            )?;
                            (member_tout.collect_to_vec().into_iter()).for_each(|t| tout.add(t));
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
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        &l,
                        IncompatibleUpperData {
                            loc: reason.loc().dupe(),
                            kind: UpperKind::IncompatibleArrRestT,
                        },
                        Some(use_op.dupe()),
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

    // A tuple type with a spread of a type known only through its bound, or a concrete non-last
    // array spread in TypeScript, is a generalized tuple type: a stuck evaluation whose type
    // arguments are its elements, where tuples spread their elements and arrays give rest
    // elements. It is seen as its elements before the first spread and a rest element of the union
    // of the others.
    fn generic_tuple_type<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason_op: &Reason,
        resolved: &flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
        strictness_kind: TypeStrictnessKind,
        literal: ArrLiteral,
    ) -> Result<Type, FlowJsException> {
        let (elems, _, inexact_spread) = flatten_spread_args(cx, env, resolved)?;
        if inexact_spread {
            if let Some(last) = resolved.iter().last()
                && is_inexact_spread(last)
            {
                let loc = reason_of_resolved_param(last).loc().dupe();
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::ETupleElementAfterRestSpread(loc),
                )?;
            }
            return Ok(any_t::error(reason_op.dupe()));
        }
        let items: Vec<SpreadTupleItem> = elems
            .into_iter()
            .filter_map(|elem| match elem {
                ResolvedParam::ResolvedArg(deref!(ResolvedArgData(elem, _))) => {
                    Some(SpreadTupleItem::Element(elem))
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
                ResolvedParam::ResolvedSpreadArg(deref!(ResolvedSpreadArgData(_, arrtype, _,))) => {
                    Some(SpreadTupleItem::Rest {
                        t: propagate_dro(cx, elemt_of_arrtype(&arrtype), &arrtype),
                        polarity: Polarity::Neutral,
                    })
                }
                ResolvedParam::ResolvedAnySpreadArg(t) => Some(SpreadTupleItem::Rest {
                    t,
                    polarity: Polarity::Neutral,
                }),
                ResolvedParam::ResolvedVariadicSpreadArg(deref!((_, t))) => {
                    Some(SpreadTupleItem::Variadic {
                        t,
                        polarity: Polarity::Neutral,
                    })
                }
            })
            .collect();
        build_tuple_from_items(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            items,
            strictness_kind,
            literal,
        )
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
        let generalized_tuple = generic_tuple
            || matches!(
                resolve_to,
                SpreadArrayResolveTo::ResolveToTupleType { inexact: false, .. }
            ) && has_non_last_rest_spread(resolved);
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
                && generalized_tuple =>
            {
                generic_tuple_type(
                    cx,
                    env,
                    trace,
                    &use_op,
                    reason_op,
                    resolved,
                    strictness_kind,
                    ArrLiteral::NonLiteral,
                )?
            }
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
                            ResolvedParam::ResolvedVariadicSpreadArg(deref!((_, t))) => (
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
        // An array literal in a tuple context with a spread of a type known only through its
        // bound, or a non-last spread of unknown length, is a generalized tuple type, as in
        // TypeScript.
        let result = match resolve_to {
            SpreadArrayResolveTo::ResolveToArrayLiteral {
                kind: ArrayLiteralKind::Tuple,
                ..
            } if (resolved.iter().any(is_generic_spread) || has_non_last_rest_spread(resolved))
                && !resolved.iter().any(is_inexact_spread) =>
            {
                let items = resolved.iter().map(as_variadic).collect();
                generic_tuple_type(
                    cx,
                    env,
                    trace,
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
        direct_arg_locs: &[ValueReference<ALoc>],
        resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
    ) -> Result<
        (
            Vec<FlattenedCallArg>,
            Option<(Reason, ArrType, Option<flow_typing_generics::GenericId>)>,
        ),
        FlowJsException,
    > {
        fn flatten<'cx>(
            cx: &mut Context<'cx>,
            mut args: Vec<FlattenedCallArg>,
            direct_arg_locs: &[ValueReference<ALoc>],
            spread: Option<(type_ex_set::TypeExSet, Option<ArrType>, array_spread::T)>,
            resolved: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam>,
        ) -> (
            Vec<FlattenedCallArg>,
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
                            deref!(ResolvedArgData(
                                TupleElement {
                                    reason,
                                    t,
                                    optional,
                                    ..
                                },
                                generic,
                            )),
                        ) => {
                            let arg_loc =
                                (args.len() < direct_arg_locs.len()).then(|| reason.loc().dupe());
                            args.push((
                                type_util::slot_value_t(t, *optional),
                                generic.clone(),
                                arg_loc,
                            ));
                            let mut rest = resolved.dupe();
                            rest.drop_first();
                            flatten(cx, args, direct_arg_locs, None, rest)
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
                                    None,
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
                            flatten(cx, args, &[], Some((tset, None, generic)), rest)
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
                                        None,
                                    )
                                })
                                .collect();
                            for item in mapped {
                                args.push(item);
                            }
                            if inexact {
                                let spread =
                                    Some((type_ex_set::empty(), None, array_spread::T::Bottom));
                                flatten(cx, args, &[], spread, resolved)
                            } else {
                                let mut rest = resolved.dupe();
                                rest.drop_first();
                                flatten(cx, args, &[], None, rest)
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
                            flatten(cx, args, &[], spread, resolved)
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
                        ResolvedParam::ResolvedVariadicSpreadArg(deref!((_, t))) => {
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
                    flatten(
                        cx,
                        args,
                        &[],
                        Some((tset_new, lit_new, merged_generic)),
                        rest,
                    )
                }
            }
        }

        let (args, spread) = flatten(cx, Vec::new(), direct_arg_locs, None, resolved);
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
                possible_concrete_types_for_inspection(cx, env, Some(trace), reason_of_t(t), t)
            })?;
        // A rest parameter whose spread stays generic, or of a type still to be inferred, receives
        // the generalized tuple type of the arguments after the other parameters when they spread
        // a type parameter — or, for a generalized tuple rest parameter (such as `[A, ...B[], C]`),
        // when they contain any spread of unknown length or `any`, as in TypeScript.
        // Flatten leading fixed-length tuple spreads so a spread covering positional parameters
        // (e.g. `f(...[a], ...rest, z)`) still feeds `parlist` and leaves the rest intact.
        if let Some(FunRestParam(_, _, rest_t)) = &rest_param
            && let rest_t_concrete = possible_concrete_types_for_inspection(
                cx,
                env,
                Some(trace),
                reason_of_t(rest_t),
                rest_t,
            )?
            && let has_generic_tuple_rest = rest_t_concrete.iter().any(is_generic_tuple_type)
            && match rest_t_concrete.as_slice() {
                [] => true,
                [t] => is_generic_spread_operand(t),
                _ => has_generic_tuple_rest,
            }
            && !resolved.iter().any(is_inexact_spread)
        {
            let mut expanded_leading: Vec<ResolvedParam> = Vec::with_capacity(resolved.len());
            let mut all_leading_fixed = true;
            for param in resolved.iter() {
                if expanded_leading.len() >= parlist.len() {
                    expanded_leading.push(param.clone());
                    continue;
                }
                match param {
                    ResolvedParam::ResolvedArg(_) => expanded_leading.push(param.clone()),
                    ResolvedParam::ResolvedSpreadArg(
                        deref!(ResolvedSpreadArgData(_, arrtype, generic)),
                    ) => {
                        let fixed_elems = match arrtype {
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elements,
                                    rest: None,
                                    inexact: false,
                                    ..
                                }),
                            ) => Some(elements),
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: Some(tv),
                                    ..
                                }),
                            ) if tv.rest.is_none() && !tv.inexact => Some(&tv.elements),
                            _ => None,
                        };
                        match fixed_elems {
                            Some(elements) => {
                                for elem in elements.iter() {
                                    expanded_leading.push(ResolvedParam::ResolvedArg(Box::new(
                                        ResolvedArgData(
                                            TupleElement {
                                                t: propagate_dro(cx, elem.t.dupe(), arrtype),
                                                polarity: Polarity::Neutral,
                                                ..elem.clone()
                                            },
                                            generic.clone(),
                                        ),
                                    )));
                                }
                            }
                            None => {
                                all_leading_fixed = false;
                                break;
                            }
                        }
                    }
                    _ => {
                        all_leading_fixed = false;
                        break;
                    }
                }
            }
            let rest_slice = expanded_leading.get(parlist.len()..).unwrap_or(&[]);
            let has_any_spread = rest_slice
                .iter()
                .any(|param| matches!(param, ResolvedParam::ResolvedAnySpreadArg(_)));
            if all_leading_fixed
                && ((!has_any_spread && rest_slice.iter().any(is_generic_spread))
                    || (has_generic_tuple_rest
                        && (has_any_spread || rest_slice.iter().any(is_rest_spread))))
            {
                let fixed = expanded_leading
                    .iter()
                    .take(parlist.len())
                    .cloned()
                    .collect();
                let (args, _) = flatten_call_arg(cx, reason_op, &[], fixed)?;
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
                let rest_args = if let [ResolvedParam::ResolvedAnySpreadArg(any)] = rest_slice {
                    flow_js_utils::any_result(any, reason_op.dupe())
                } else {
                    let rest = rest_slice.iter().map(as_variadic).collect();
                    generic_tuple_type(
                        cx,
                        env,
                        Some(trace),
                        &use_op,
                        reason_op,
                        &rest,
                        ft.strictness_kind,
                        ArrLiteral::Literal,
                    )?
                };
                let use_op = VirtualUseOp::frame(
                    VirtualFrameUseOp::FunRestParam {
                        lower: reason_of_t(&rest_args).dupe(),
                        upper: reason_of_t(rest_t).dupe(),
                    },
                    use_op,
                );
                return rec_flow_t(cx, env, trace, use_op, (&rest_args, rest_t));
            }
        }
        let direct_arg_locs = call_arg_locs(&use_op, reason_op);
        let (args, spread_arg) = flatten_call_arg(cx, reason_op, direct_arg_locs, resolved)?;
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
