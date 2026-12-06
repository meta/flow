/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::sync::Arc;

use flow_typing_errors::error_message::EPropNotFoundInSubtypingData;
use flow_typing_errors::error_message::EPropPolarityMismatchData;
use flow_typing_errors::error_message::ETupleArityMismatchData;
use flow_typing_errors::error_message::ETupleElementPolarityMismatchData;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::IndexerKeyCompatibilityData;
use flow_typing_type::type_::PropertyCompatibilityData;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeStrictnessKind;

use super::constraint_helpers::*;
use super::helpers::*;
use super::*;

// Unification of two types

// It is potentially dangerous to unify a type variable to a type that "forgets"
// constraints during propagation. These types are "any-like": the canonical
// example of such a type is any. Overall, we want unification to be a sound
// "optimization," in the sense that replacing bidirectional flows with
// unification should not miss errors. But consider a scenario where we have a
// type variable with two incoming flows, string and any, and two outgoing
// flows, number and any. If we replace the flows from/to any with an
// unification with any, we will miss the string/number incompatibility error.
//
// However, unifying with any-like types is sometimes desirable / intentional.
pub(super) fn ok_unify(unify_any: bool, t: &Type) -> bool {
    match t.deref() {
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => unify_any,
        _ => true,
    }
}

pub(super) fn __unify<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    unify_cause: UnifyCause,
    unify_any: bool,
    t1: &Type,
    t2: &Type,
    trace: DepthTrace,
) -> Result<(), FlowJsException> {
    flow_typing_debug::verbose::print_unify_types_if_verbose(cx, &trace, None, t1, t2);
    // If the type is the same type or we have already seen this type pair in our
    // cache then do not continue.
    if t1 == t2 {
        return Ok(());
    }
    // limit recursion depth
    recursion_check::check(cx, trace)?;

    if reports_invariance(cx, env, &unify_cause, t1, t2) {
        match crate::speculation_kit::try_unify(cx, env, trace, t1.dupe(), use_op.dupe(), t2.dupe())
        {
            Ok(()) => Ok(()),
            Err(FlowJsException::SpeculationSingletonError) => {
                add_invariant_subtyping_error(cx, env, use_op, unify_cause, t1, t2)
            }
            Err(other) => Err(other),
        }
    } else {
        __unify_inner(cx, env, use_op, unify_any, t1, t2, trace)
    }
}

/// Whether a failed unification is reported as a whole, with the two types not being exactly the
/// same, rather than by the flows that fail.
fn reports_invariance<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    unify_cause: &UnifyCause,
    t1: &Type,
    t2: &Type,
) -> bool {
    !matches!(unify_cause, UnifyCause::Uncategorized)
        && !env.speculating()
        && !tvar_visitors::has_unresolved_tvars(cx, t1)
        && !tvar_visitors::has_unresolved_tvars(cx, t2)
}

fn add_invariant_subtyping_error<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    unify_cause: UnifyCause,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    let explanation = {
        match &unify_cause {
            UnifyCause::MutableArray {
                lower_array_t,
                upper_array_t,
            } => {
                let lower_array_desc = TypeOrTypeDescT::Type(lower_array_t.dupe());
                let upper_array_desc = TypeOrTypeDescT::Type(upper_array_t.dupe());
                let lower_array_loc = reason_of_t(lower_array_t).def_loc().dupe();
                let upper_array_loc = reason_of_t(upper_array_t).def_loc().dupe();
                let upper_array_reference_loc = type_util::ref_loc_of_t(upper_array_t).dupe();
                Some(
                    ExplanationWithLazyParts::LazyExplanationInvariantSubtypingDueToMutableArray {
                        lower_array_loc,
                        upper_array_loc,
                        lower_array_desc,
                        upper_array_desc,
                        upper_array_reference_loc,
                    },
                )
            }
            UnifyCause::MutableProperty {
                lower_obj_t,
                upper_obj_t,
                property_name,
            } => {
                let lower_obj_desc = TypeOrTypeDescT::Type(lower_obj_t.dupe());
                let upper_obj_desc = TypeOrTypeDescT::Type(upper_obj_t.dupe());
                let lower_obj_loc = reason_of_t(lower_obj_t).def_loc().dupe();
                let upper_obj_loc = reason_of_t(upper_obj_t).def_loc().dupe();
                let upper_object_loc = type_util::ref_loc_of_t(upper_obj_t).dupe();
                Some(
                    ExplanationWithLazyParts::LazyExplanationInvariantSubtypingDueToMutableProperty {
                        lower_obj_loc,
                        upper_obj_loc,
                        lower_obj_desc,
                        upper_obj_desc,
                        upper_object_loc,
                        property_name: property_name.dupe(),
                    },
                )
            }
            UnifyCause::Uncategorized => None,
        }
    };
    let lower_desc = TypeOrTypeDescT::Type(t1.dupe());
    let upper_desc = TypeOrTypeDescT::Type(t2.dupe());
    let lower_loc = {
        match t1.deref() {
            _ if let Some(node) = constraint_node_id(t1) => {
                let r = reason_of_t(t1);
                match flow_js_utils::merge_tvar_opt(
                    cx,
                    false,
                    union_rep::UnionKind::ResolvedKind,
                    r,
                    node.id(),
                ) {
                    Some(t) => loc_of_t(&t).dupe(),
                    None => r.loc().dupe(),
                }
            }
            _ => loc_of_t(t1).dupe(),
        }
    };
    let upper_loc = loc_of_t(t2).dupe();
    add_output_with_env(
        cx,
        env,
        ErrorMessage::EInvariantSubtypingWithUseOp(Box::new(EInvariantSubtypingWithUseOpData {
            sub_component: None,
            lower_loc,
            upper_loc,
            lower_desc,
            upper_desc,
            use_op,
            explanation,
        })),
    )
}

/// Unifies two slots, either of which may be optional. Two required slots unify their types.
/// Otherwise each slot's values must fit the other slot, both ways, which is how two types that
/// may be `undefined` are unified, with `undefined` passing into an optional slot.
pub(super) fn unify_slots<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    unify_cause: UnifyCause,
    (t1, optional1): (&Type, bool),
    (t2, optional2): (&Type, bool),
) -> Result<(), FlowJsException> {
    if !optional1 && !optional2 {
        return rec_unify(cx, env, trace, use_op, unify_cause, None, t1, t2);
    }
    // As in `__unify`, a slot unifies with the same slot.
    if optional1 == optional2 && t1 == t2 {
        return Ok(());
    }
    let v1 = type_util::slot_value_t(t1, optional1);
    let v2 = type_util::slot_value_t(t2, optional2);
    if reports_invariance(cx, env, &unify_cause, &v1, &v2) {
        match try_unify_slots(
            cx,
            env,
            trace,
            (t1, optional1),
            use_op.dupe(),
            (t2, optional2),
        ) {
            Ok(()) => Ok(()),
            Err(FlowJsException::SpeculationSingletonError) => {
                add_invariant_subtyping_error(cx, env, use_op, unify_cause, &v1, &v2)
            }
            Err(other) => Err(other),
        }
    } else {
        flow_slots_both_ways(cx, env, trace, use_op, (t1, optional1), (t2, optional2))
    }
}

/// Speculatively unifies two slots, failing with `SpeculationSingletonError`.
pub(super) fn try_unify_slots<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    (t1, optional1): (&Type, bool),
    use_op: UseOp,
    (t2, optional2): (&Type, bool),
) -> Result<(), FlowJsException> {
    if !optional1 && !optional2 {
        return crate::speculation_kit::try_unify(cx, env, trace, t1.dupe(), use_op, t2.dupe());
    }
    // As in `__unify`, a slot unifies with the same slot.
    if optional1 == optional2 && t1 == t2 {
        return Ok(());
    }
    let (t1, t2) = (t1.dupe(), t2.dupe());
    crate::speculation_kit::try_singleton_custom_throw_on_failure(
        cx,
        env,
        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
            flow_slots_both_ways(cx, env, trace, use_op, (&t1, optional1), (&t2, optional2))
        }),
    )
}

fn flow_slots_both_ways<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (t1, optional1): (&Type, bool),
    (t2, optional2): (&Type, bool),
) -> Result<(), FlowJsException> {
    helpers::flow_slot(
        cx,
        env,
        Some(trace),
        use_op.dupe(),
        (t1, optional1),
        (t2, optional2),
    )?;
    helpers::flow_slot(
        cx,
        env,
        Some(trace),
        unify_flip(use_op),
        (t2, optional2),
        (t1, optional1),
    )
}

// Should only be called by __unify
fn __unify_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    unify_any: bool,
    t1: &Type,
    t2: &Type,
    trace: DepthTrace,
) -> Result<(), FlowJsException> {
    match (t1.deref(), t2.deref()) {
        (_, _)
            if let Some(node1) = constraint_node_id(t1)
                && let Some(node2) = constraint_node_id(t2) =>
        {
            merge_constraint_nodes(cx, env, trace, use_op, node1, node2)?;
        }
        (_, _)
            if let Some(node) = constraint_node_id(t1)
                && ok_unify(unify_any, t2) =>
        {
            resolve_constraint_node(cx, env, trace, use_op, node, t2)?;
        }
        (_, _)
            if let Some(node) = constraint_node_id(t2)
                && ok_unify(unify_any, t1) =>
        {
            resolve_constraint_node(cx, env, trace, unify_flip(use_op), node, t1)?;
        }
        (TypeInner::DefT(r1, def1), TypeInner::DefT(r2, def2)) => {
            match (def1.deref(), def2.deref()) {
                (
                    DefTInner::PolyT(deref!(PolyTData { id: id1, .. })),
                    DefTInner::PolyT(deref!(PolyTData { id: id2, .. })),
                ) if id1 == id2 => {
                    return Ok(());
                }
                (DefTInner::ArrT(arr1), DefTInner::ArrT(arr2)) => {
                    match (arr1.deref(), arr2.deref()) {
                        (
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    elem_t: elem_t1,
                                    tuple_view: tv1,
                                    ..
                                }),
                            ),
                            ArrType::ArrayAT(
                                deref!(ArrayATData {
                                    elem_t: elem_t2,
                                    tuple_view: tv2,
                                    ..
                                }),
                            ),
                        ) => {
                            let ts1 = tv1
                                .as_ref()
                                .map(|tv| tuple_ts_of_elements(&tv.elements))
                                .unwrap_or_default();
                            let ts2 = tv2
                                .as_ref()
                                .map(|tv| tuple_ts_of_elements(&tv.elements))
                                .unwrap_or_default();
                            array_unify(cx, env, trace, use_op, (&ts1, elem_t1, &ts2, elem_t2))?;
                            return Ok(());
                        }
                        (
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elem_t: _,
                                    elements: elements1,
                                    arity: lower_arity,
                                    inexact: lower_inexact,
                                    rest: rest1,
                                    react_dro: _,
                                    strictness_kind: lower_strictness_kind,
                                    ..
                                }),
                            ),
                            ArrType::TupleAT(
                                deref!(TupleATData {
                                    elem_t: _,
                                    elements: elements2,
                                    arity: upper_arity,
                                    inexact: upper_inexact,
                                    rest: rest2,
                                    react_dro: _,
                                    strictness_kind: upper_strictness_kind,
                                    ..
                                }),
                            ),
                        ) => {
                            let (num_req1, num_total1) = lower_arity;
                            let (num_req2, num_total2) = upper_arity;
                            if lower_inexact != upper_inexact
                                || rest1.is_some() != rest2.is_some()
                                || num_req1 != num_req2
                                || num_total1 != num_total2
                            {
                                add_output_with_env(
                                    cx,
                                    env,
                                    ErrorMessage::ETupleArityMismatch(Box::new(
                                        ETupleArityMismatchData {
                                            use_op: use_op.dupe(),
                                            lower:
                                                flow_js_utils::type_reference_with_reason_for_error(
                                                    t1,
                                                    r1.dupe(),
                                                ),
                                            lower_arity: *lower_arity,
                                            lower_inexact: *lower_inexact,
                                            lower_rest: rest1.is_some(),
                                            upper:
                                                flow_js_utils::type_reference_with_reason_for_error(
                                                    t2,
                                                    r2.dupe(),
                                                ),
                                            upper_arity: *upper_arity,
                                            upper_inexact: *upper_inexact,
                                            upper_rest: rest2.is_some(),
                                            unify: true,
                                        },
                                    )),
                                )?;
                            }
                            let mut n: i32 = 0;
                            {
                                let mut iter1 = elements1.iter().chain(rest1);
                                let mut iter2 = elements2.iter().chain(rest2);
                                loop {
                                    let e1 = iter1.next();
                                    let e2 = iter2.next();
                                    match (e1, e2) {
                                        (Some(te1), Some(te2)) => {
                                            let p1 = te1.polarity;
                                            let p2 = te2.polarity;
                                            let ts_safe_direction =
                                                Polarity::equal(p1, Polarity::Neutral)
                                                    && Polarity::equal(p2, Polarity::Positive);
                                            if !(Polarity::equal(p1, p2)
                                                || (lower_strictness_kind
                                                    .join(*upper_strictness_kind)
                                                    .is_typescript_loose()
                                                    && ts_safe_direction))
                                            {
                                                add_output_with_env(
                                                    cx,
                                                    env,
                                                    ErrorMessage::ETupleElementPolarityMismatch(
                                                        Box::new(
                                                            ETupleElementPolarityMismatchData {
                                                                index: n,
                                                                lower: flow_js_utils::type_reference_with_reason_for_error(
                                                                    t1,
                                                                    r1.dupe(),
                                                                ),
                                                                polarity_lower: p1,
                                                                upper: flow_js_utils::type_reference_with_reason_for_error(
                                                                    t2,
                                                                    r2.dupe(),
                                                                ),
                                                                polarity_upper: p2,
                                                                use_op: use_op.dupe(),
                                                            },
                                                        ),
                                                    ),
                                                )?;
                                            }
                                            unify_slots(
                                                cx,
                                                env,
                                                trace,
                                                use_op.dupe(),
                                                UnifyCause::Uncategorized,
                                                (&te1.t, te1.optional),
                                                (&te2.t, te2.optional),
                                            )?;
                                            n += 1;
                                        }
                                        (None, None) => break,
                                        _ => break,
                                    }
                                }
                            }
                            return Ok(());
                        }
                        _ => {
                            naive_unify(cx, env, trace, use_op, t1, t2)?;
                            return Ok(());
                        }
                    }
                }
                (DefTInner::ObjT(l_obj), DefTInner::ObjT(u_obj)) => {
                    let lreason = r1;
                    let ureason = r2;
                    let lflds = l_obj.props_tmap.dupe();
                    let uflds = u_obj.props_tmap.dupe();
                    let lflags = &l_obj.flags;
                    let uflags = &u_obj.flags;

                    if !obj_type::is_exact(&lflags.obj_kind)
                        && !u_obj.literal.is_literal()
                        && obj_type::is_exact(&uflags.obj_kind)
                    {
                        flow_js_utils::exact_obj_error(
                            cx,
                            env,
                            &lflags.obj_kind,
                            use_op.dupe(),
                            t2,
                            t1,
                        )?;
                    }
                    if !obj_type::is_exact(&uflags.obj_kind)
                        && !l_obj.literal.is_literal()
                        && obj_type::is_exact(&lflags.obj_kind)
                    {
                        flow_js_utils::exact_obj_error(
                            cx,
                            env,
                            &uflags.obj_kind,
                            use_op.dupe(),
                            t1,
                            t2,
                        )?;
                    }
                    // ensure the keys and values are compatible with each other.
                    let ldicts = obj_type::get_dicts(&lflags.obj_kind);
                    let udicts = obj_type::get_dicts(&uflags.obj_kind);
                    unify_dicts(
                        cx,
                        env,
                        trace,
                        &use_op,
                        (t1, lreason, ldicts),
                        (t2, ureason, udicts),
                    )?;

                    let lpmap = cx.find_props(lflds);
                    let upmap = cx.find_props(uflds);
                    {
                        let mut all_keys: BTreeSet<Name> = BTreeSet::new();
                        for (k, _) in lpmap.iter() {
                            all_keys.insert(k.dupe());
                        }
                        for (k, _) in upmap.iter() {
                            all_keys.insert(k.dupe());
                        }
                        // OCaml's Map.merge uses concat_or_join whose arguments are
                        // evaluated right-to-left (ocamlopt), processing the right
                        // (larger) subtree before the left (smaller) subtree. During
                        // speculation, the first failing property raises an exception
                        // and exits. To match OCaml's de facto behavior, iterate in
                        // reverse (descending) order.
                        for x in all_keys.into_iter().rev() {
                            if !flow_js_utils::is_dictionary_exempt(&x) {
                                let lp = lpmap.get(&x);
                                let up = upmap.get(&x);
                                match (lp, up) {
                                    (Some(p1), Some(p2)) => {
                                        unify_props(
                                            cx,
                                            env,
                                            trace,
                                            use_op.dupe(),
                                            &x,
                                            t1,
                                            t2,
                                            p1,
                                            p2,
                                            l_obj.strictness_kind.join(u_obj.strictness_kind),
                                        )?;
                                    }
                                    (Some(p1), None) => {
                                        unify_prop_with_dicts(
                                            cx,
                                            env,
                                            trace,
                                            use_op.dupe(),
                                            &x,
                                            p1,
                                            t1,
                                            t2,
                                            udicts,
                                            l_obj.strictness_kind.join(u_obj.strictness_kind),
                                        )?;
                                    }
                                    (None, Some(p2)) => {
                                        unify_prop_with_dicts(
                                            cx,
                                            env,
                                            trace,
                                            use_op.dupe(),
                                            &x,
                                            p2,
                                            t2,
                                            t1,
                                            ldicts,
                                            l_obj.strictness_kind.join(u_obj.strictness_kind),
                                        )?;
                                    }
                                    (None, None) => {}
                                }
                            }
                        }
                    }
                    return Ok(());
                }
                (DefTInner::FunT(_, funtype1), DefTInner::FunT(_, funtype2))
                    if funtype1.type_guard.is_none()
                        && funtype2.type_guard.is_none()
                        && funtype1.params.len() == funtype2.params.len() =>
                {
                    let this1 = this_for_unification(funtype1);
                    let this2 = this_for_unification(funtype2);
                    rec_unify(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        UnifyCause::Uncategorized,
                        None,
                        &this1,
                        &this2,
                    )?;
                    for (param1, param2) in funtype1.params.iter().zip(funtype2.params.iter()) {
                        unify_slots(
                            cx,
                            env,
                            trace,
                            use_op.dupe(),
                            UnifyCause::Uncategorized,
                            (&param1.t, param1.optional),
                            (&param2.t, param2.optional),
                        )?;
                    }
                    return rec_unify(
                        cx,
                        env,
                        trace,
                        use_op,
                        UnifyCause::Uncategorized,
                        None,
                        &funtype1.return_t,
                        &funtype2.return_t,
                    );
                }
                // Fall through to the outer match for remaining DefT cases
                _ => return naive_unify(cx, env, trace, use_op, t1, t2),
            }
        }
        (
            TypeInner::TypeAppT(
                deref!(TypeAppTData {
                    reason: _,
                    use_op: _,
                    type_: c1,
                    targs: ts1,
                    from_value: fv1,
                    use_desc: _,
                    strictness_kind: _,
                }),
            ),
            TypeInner::TypeAppT(
                deref!(TypeAppTData {
                    reason: _,
                    use_op: _,
                    type_: c2,
                    targs: ts2,
                    from_value: fv2,
                    use_desc: _,
                    strictness_kind: _,
                }),
            ),
        ) if c1 == c2 && ts1.len() == ts2.len() && fv1 == fv2 => {
            for (t1_elem, t2_elem) in ts1.iter().zip(ts2.iter()) {
                rec_unify(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    UnifyCause::Uncategorized,
                    None,
                    t1_elem,
                    t2_elem,
                )?;
            }
        }
        (TypeInner::AnnotT(_, inner_t1, _), TypeInner::AnnotT(_, inner_t2, _))
            if let (TypeInner::OpenT(tvar1), TypeInner::OpenT(tvar2)) =
                (inner_t1.deref(), inner_t2.deref()) =>
        {
            let id1 = tvar1.id() as i32;
            let id2 = tvar2.id() as i32;

            // It is tempting to unify the tvars here, but that would be problematic. These tvars should
            // eventually resolve to the type definitions that these annotations reference. By unifying
            // them, we might accidentally resolve one of the tvars to the type definition of the other,
            // which would lead to confusing behavior.
            //
            // On the other hand, if the tvars are already resolved, then we can do something
            // interesting...
            match (cx.find_graph(id1), cx.find_graph(id2)) {
                (
                    constraint::Constraints::Resolved(rt1),
                    constraint::Constraints::Resolved(rt2),
                ) if reason_of_t(&rt1).concretize_equal(reason_of_t(&rt2), cx.aloc_tables()) => {
                    naive_unify(cx, env, trace, use_op, &rt1, &rt2)?;
                }
                (
                    constraint::Constraints::Resolved(rt1),
                    constraint::Constraints::FullyResolved(s2),
                ) if let rt2 = cx.force_fully_resolved_tvar(&s2)
                    && reason_of_t(&rt1).concretize_equal(reason_of_t(&rt2), cx.aloc_tables()) =>
                {
                    naive_unify(cx, env, trace, use_op, &rt1, &rt2)?;
                }
                (
                    constraint::Constraints::FullyResolved(s1),
                    constraint::Constraints::Resolved(rt2),
                ) if let rt1 = cx.force_fully_resolved_tvar(&s1)
                    && reason_of_t(&rt1).concretize_equal(reason_of_t(&rt2), cx.aloc_tables()) =>
                {
                    naive_unify(cx, env, trace, use_op, &rt1, &rt2)?;
                }
                (
                    constraint::Constraints::FullyResolved(s1),
                    constraint::Constraints::FullyResolved(s2),
                ) if let rt1 = cx.force_fully_resolved_tvar(&s1)
                    && let rt2 = cx.force_fully_resolved_tvar(&s2)
                    && reason_of_t(&rt1).concretize_equal(reason_of_t(&rt2), cx.aloc_tables()) =>
                {
                    // Can we unify these types? Tempting, again, but annotations can refer to recursive type
                    // definitions, and we might get into an infinite loop (which could perhaps be avoided by
                    // a unification cache, but we'd rather not cache if we can get away with it).
                    //
                    // The alternative is to do naive unification, but we must be careful. In particular, it
                    // could cause confusing errors: recall that the naive unification of annotations goes
                    // through repositioning over these types.
                    //
                    // But if we simulate the same repositioning here, we won't really save anything. For
                    // example, these types could be essentially the same union, and repositioning them would
                    // introduce differences in their representations that would kill other
                    // optimizations. Thus, we focus on the special case where these types have the same
                    // reason, and then do naive unification.
                    naive_unify(cx, env, trace, use_op, &rt1, &rt2)?;
                }
                _ => {
                    naive_unify(cx, env, trace, use_op, t1, t2)?;
                }
            }
        }
        _ => {
            naive_unify(cx, env, trace, use_op, t1, t2)?;
        }
    }
    Ok(())
}

pub(super) fn unify_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    x: &Name,
    t1: &Type,
    t2: &Type,
    p1: &Property,
    p2: &Property,
    strictness_kind: TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    let use_op = UseOp::Frame(
        Arc::new(VirtualFrameUseOp::PropertyCompatibility(Box::new(
            PropertyCompatibilityData {
                prop: Some(x.dupe()),
                lower: reason_of_t(t1).dupe(),
                upper: reason_of_t(t2).dupe(),
                lower_t: flow_js_utils::type_or_type_desc_for_error(t1),
                upper_t: flow_js_utils::type_or_type_desc_for_error(t2),
            },
        ))),
        Arc::new(use_op),
    );
    // If both sides are neutral fields, we can just unify once
    match (p1.deref(), p2.deref()) {
        (PropertyInner::Field(fd1), PropertyInner::Field(fd2))
            if fd1.polarity == Polarity::Neutral && fd2.polarity == Polarity::Neutral =>
        {
            unify_slots(
                cx,
                env,
                trace,
                use_op,
                UnifyCause::Uncategorized,
                (&fd1.type_, fd1.optional),
                (&fd2.type_, fd2.optional),
            )
        }
        _ => {
            // Otherwise, unify read/write sides separately.
            match (property::read_t(p1), property::read_t(p2)) {
                (Some(t1), Some(t2)) => {
                    rec_unify(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        UnifyCause::Uncategorized,
                        None,
                        &t1,
                        &t2,
                    )?;
                }
                _ => {}
            }
            match (property::write_t(p1), property::write_t(p2)) {
                (Some(t1), Some(t2)) => {
                    rec_unify(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        UnifyCause::Uncategorized,
                        None,
                        &t1,
                        &t2,
                    )?;
                }
                _ => {}
            }

            // Error if polarity is not compatible both ways.
            let polarity1 = property::polarity(p1);
            let polarity2 = property::polarity(p2);
            if !strictness_kind.is_typescript_loose() && !Polarity::equal(polarity1, polarity2) {
                add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropPolarityMismatch(Box::new(EPropPolarityMismatchData {
                        lower: PropPolarityMismatchObject::Type(
                            flow_js_utils::type_reference_with_reason_for_error(
                                t1,
                                reason_of_t(t1).dupe(),
                            ),
                        ),
                        upper: PropPolarityMismatchObject::Type(
                            flow_js_utils::type_reference_with_reason_for_error(
                                t2,
                                reason_of_t(t2).dupe(),
                            ),
                        ),
                        props: Vec1::new((Some(x.dupe()), (polarity1, polarity2))),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
    }
}

fn unify_dicts<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    (t1, lreason, ldicts): (&Type, &Reason, &[DictType]),
    (t2, ureason, udicts): (&Type, &Reason, &[DictType]),
) -> Result<(), FlowJsException> {
    let report_missing = |cx: &mut Context<'cx>,
                          lower: (&Type, &Reason),
                          upper: (&Type, &Reason),
                          use_op: UseOp|
     -> Result<(), FlowJsException> {
        add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropNotFoundInSubtyping(Box::new(EPropNotFoundInSubtypingData {
                prop_name: None,
                lower: flow_js_utils::type_reference_with_reason_for_error(lower.0, lower.1.dupe()),
                upper: flow_js_utils::type_reference_with_reason_for_error(upper.0, upper.1.dupe()),
                use_op,
                suggestion: None,
            })),
        )
    };
    let unify_pair =
        |cx: &mut Context<'cx>, ld: &DictType, ud: &DictType| -> Result<(), FlowJsException> {
            let lower_t = flow_js_utils::type_or_type_desc_for_error(t1);
            let upper_t = flow_js_utils::type_or_type_desc_for_error(t2);
            rec_unify(
                cx,
                env,
                trace,
                UseOp::Frame(
                    Arc::new(VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(
                        IndexerKeyCompatibilityData {
                            lower: lreason.dupe(),
                            upper: ureason.dupe(),
                            lower_t: lower_t.clone(),
                            upper_t: upper_t.clone(),
                        },
                    ))),
                    Arc::new(use_op.dupe()),
                ),
                UnifyCause::Uncategorized,
                None,
                &ld.key,
                &ud.key,
            )?;
            rec_unify(
                cx,
                env,
                trace,
                UseOp::Frame(
                    Arc::new(VirtualFrameUseOp::PropertyCompatibility(Box::new(
                        PropertyCompatibilityData {
                            prop: None,
                            lower: lreason.dupe(),
                            upper: ureason.dupe(),
                            lower_t,
                            upper_t,
                        },
                    ))),
                    Arc::new(use_op.dupe()),
                ),
                UnifyCause::Uncategorized,
                None,
                &ld.value,
                &ud.value,
            )
        };
    match (ldicts, udicts) {
        ([], []) => return Ok(()),
        ([ld], [ud]) => return unify_pair(cx, ld, ud),
        ([_, ..], []) => return report_missing(cx, (t2, ureason), (t1, lreason), use_op.dupe()),
        ([], [_, ..]) => {
            return report_missing(cx, (t1, lreason), (t2, ureason), unify_flip(use_op.dupe()));
        }
        _ => {}
    }
    let mut matched_l = vec![false; ldicts.len()];
    let mut matched_u = vec![false; udicts.len()];
    let classify_one =
        |cx: &mut Context<'cx>, d: &DictType| -> Result<(bool, bool), FlowJsException> {
            let unresolved = flow_js_utils::tvar_visitors::has_unresolved_tvars(cx, &d.key);
            let is_any = !unresolved
                && flow_js_utils::is_any_indexer_key(&d.key, |a, b| {
                    helpers::speculative_subtyping_succeeds(cx, env, a, b)
                })?;
            Ok((unresolved, is_any))
        };
    let mut l_info = Vec::with_capacity(ldicts.len());
    for d in ldicts {
        l_info.push(classify_one(cx, d)?);
    }
    let mut u_info = Vec::with_capacity(udicts.len());
    for d in udicts {
        u_info.push(classify_one(cx, d)?);
    }
    let exact_keys_eq = |cx: &mut Context<'cx>,
                         lk: &Type,
                         la: bool,
                         uk: &Type,
                         ua: bool|
     -> Result<bool, FlowJsException> {
        if la != ua {
            return Ok(false);
        }
        Ok((la && ua)
            || (helpers::speculative_subtyping_succeeds(cx, env, lk, uk)?
                && helpers::speculative_subtyping_succeeds(cx, env, uk, lk)?))
    };
    // Pair indexers one at a time, reclassifying previously-unresolved keys after each
    // `unify_pair` so tvars bound during an earlier pair immediately qualify for Pass 1.
    let vals_compat =
        |cx: &mut Context<'cx>, v1: &Type, v2: &Type| -> Result<bool, FlowJsException> {
            Ok(!flow_js_utils::tvar_visitors::has_unresolved_tvars(cx, v1)
                && !flow_js_utils::tvar_visitors::has_unresolved_tvars(cx, v2)
                && helpers::speculative_subtyping_succeeds(cx, env, v1, v2)?
                && helpers::speculative_subtyping_succeeds(cx, env, v2, v1)?)
        };
    loop {
        let mut next_pair: Option<(usize, usize)> = None;
        // Pass 1: exact resolved keys with matching `any`-ness (without `number -> string`
        // coercion, matching `rec_unify`).
        'exact: for (i, ld) in ldicts.iter().enumerate() {
            let (lu, la) = l_info[i];
            if matched_l[i] || lu {
                continue;
            }
            for (j, ud) in udicts.iter().enumerate() {
                let (uu, ua) = u_info[j];
                if matched_u[j] || uu {
                    continue;
                }
                if exact_keys_eq(cx, &ld.key, la, &ud.key, ua)? {
                    next_pair = Some((i, j));
                    break 'exact;
                }
            }
        }
        // Pass 2: flexible keys (`any` or unresolved tvar on either side), preferring resolved
        // mutually compatible values (non-`any` before `any`), then declaration order.
        if next_pair.is_none() {
            'val_compat: for require_non_any_value in [true, false] {
                for (i, ld) in ldicts.iter().enumerate() {
                    if matched_l[i] {
                        continue;
                    }
                    let l_val_any = matches!(ld.value.deref(), TypeInner::AnyT(_, _));
                    for (j, ud) in udicts.iter().enumerate() {
                        let flexible = l_info[i].0 || l_info[i].1 || u_info[j].0 || u_info[j].1;
                        if matched_u[j] || !flexible {
                            continue;
                        }
                        let u_val_any = matches!(ud.value.deref(), TypeInner::AnyT(_, _));
                        if require_non_any_value && (l_val_any || u_val_any) {
                            continue;
                        }
                        if vals_compat(cx, &ld.value, &ud.value)? {
                            next_pair = Some((i, j));
                            break 'val_compat;
                        }
                    }
                }
            }
        }
        if next_pair.is_none() {
            'fallback: for i in 0..ldicts.len() {
                if matched_l[i] {
                    continue;
                }
                for j in 0..udicts.len() {
                    let flexible = l_info[i].0 || l_info[i].1 || u_info[j].0 || u_info[j].1;
                    if !matched_u[j] && flexible {
                        next_pair = Some((i, j));
                        break 'fallback;
                    }
                }
            }
        }
        let Some((i, j)) = next_pair else {
            break;
        };
        matched_l[i] = true;
        matched_u[j] = true;
        unify_pair(cx, &ldicts[i], &udicts[j])?;
        for (k, d) in ldicts.iter().enumerate() {
            if !matched_l[k] && l_info[k].0 {
                l_info[k] = classify_one(cx, d)?;
            }
        }
        for (k, d) in udicts.iter().enumerate() {
            if !matched_u[k] && u_info[k].0 {
                u_info[k] = classify_one(cx, d)?;
            }
        }
    }
    // Duplicate identical-key indexers (e.g. from generic instantiation `{[K]: V, [string]: V}`
    // with `K = string`, resolved or still unresolved) unify against an already-matched partner.
    for (i, ld) in ldicts.iter().enumerate() {
        if matched_l[i] {
            continue;
        }
        let mut partner = None;
        if l_info[i].0 {
            for ud in udicts {
                if vals_compat(cx, &ld.value, &ud.value)? {
                    partner = Some(ud);
                    break;
                }
            }
            if partner.is_none() {
                partner = udicts.first();
            }
        } else {
            for (j, ud) in udicts.iter().enumerate() {
                if !u_info[j].0 && exact_keys_eq(cx, &ld.key, l_info[i].1, &ud.key, u_info[j].1)? {
                    partner = Some(ud);
                    break;
                }
            }
        }
        if let Some(ud) = partner {
            matched_l[i] = true;
            unify_pair(cx, ld, ud)?;
        }
    }
    for (j, ud) in udicts.iter().enumerate() {
        if matched_u[j] {
            continue;
        }
        let mut partner = None;
        if u_info[j].0 {
            for ld in ldicts {
                if vals_compat(cx, &ld.value, &ud.value)? {
                    partner = Some(ld);
                    break;
                }
            }
            if partner.is_none() {
                partner = ldicts.first();
            }
        } else {
            for (i, ld) in ldicts.iter().enumerate() {
                if !l_info[i].0 && exact_keys_eq(cx, &ld.key, l_info[i].1, &ud.key, u_info[j].1)? {
                    partner = Some(ld);
                    break;
                }
            }
        }
        if let Some(ld) = partner {
            matched_u[j] = true;
            unify_pair(cx, ld, ud)?;
        }
    }
    if matched_l.iter().any(|&m| !m) {
        report_missing(cx, (t2, ureason), (t1, lreason), use_op.dupe())?;
    }
    if matched_u.iter().any(|&m| !m) {
        report_missing(cx, (t1, lreason), (t2, ureason), unify_flip(use_op.dupe()))?;
    }
    Ok(())
}

// If some property `x` exists in one object but not another, ensure the
// property is compatible with a dictionary, or error if none.
pub(super) fn unify_prop_with_dicts<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    x: &Name,
    p: &Property,
    prop_obj: &Type,
    dict_obj: &Type,
    dicts: &[DictType],
    strictness_kind: TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    // prop_obj: the object containing the prop
    // dict_obj: the object potentially containing a dictionary
    // prop_reason: reason of the prop itself
    let prop_obj_reason = reason_of_t(prop_obj);
    let dict_reason = reason_of_t(dict_obj);
    let prop_reason = prop_obj_reason
        .dupe()
        .replace_desc(VirtualReasonDesc::RProperty(Some(x.dupe())));
    let key_t = || match x.as_smol_str_opt() {
        Some(s) => flow_js_utils::string_key(s.dupe(), &prop_reason),
        None => flow_js_utils::type_of_key_name_with_env(env, x.dupe(), &prop_reason),
    };
    let mk_indexer_use_op = || {
        UseOp::Frame(
            Arc::new(VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(
                IndexerKeyCompatibilityData {
                    lower: dict_reason.dupe(),
                    upper: prop_obj_reason.dupe(),
                    lower_t: flow_js_utils::type_or_type_desc_for_error(dict_obj),
                    upper_t: flow_js_utils::type_or_type_desc_for_error(prop_obj),
                },
            ))),
            Arc::new(use_op.dupe()),
        )
    };
    match dicts {
        [dict_t] => {
            // A symbol-typed key must be checked against the dict key as a
            // `unique symbol` type, not as a `SingletonStrT` placeholder.
            let key_t = key_t();
            let indexer_use_op = mk_indexer_use_op();
            rec_flow(
                cx,
                env,
                trace,
                (
                    &key_t,
                    &UseT::new(UseTInner::UseT(indexer_use_op, dict_t.key.dupe())),
                ),
            )?;
            let p2 = Property::new(PropertyInner::Field(Box::new(FieldData {
                preferred_def_locs: None,
                key_loc: None,
                type_: dict_t.value.dupe(),
                polarity: dict_t.dict_polarity,
                optional: false,
            })));
            unify_props(
                cx,
                env,
                trace,
                use_op,
                x,
                prop_obj,
                dict_obj,
                p,
                &p2,
                strictness_kind,
            )
        }
        [] => add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropNotFoundInSubtyping(Box::new(EPropNotFoundInSubtypingData {
                prop_name: Some(x.dupe()),
                lower: flow_js_utils::type_reference_with_reason_for_error(
                    dict_obj,
                    dict_reason.dupe(),
                ),
                upper: flow_js_utils::type_reference_with_reason_for_error(
                    prop_obj,
                    prop_obj_reason.dupe(),
                ),
                use_op,
                suggestion: None,
            })),
        ),
        dicts => {
            // Preserve `NumericStrKeyT` for string names so numeric property names like `0`
            // route to `[index: number]`, while using `type_of_key_name_with_env` for symbol
            // keys so they route as `unique symbol`.
            let routing_key = match x.as_smol_str_opt() {
                Some(_) => flow_js_utils::type_of_key_name(x.dupe(), &prop_reason),
                None => flow_js_utils::type_of_key_name_with_env(env, x.dupe(), &prop_reason),
            };
            let mut matching = Vec::new();
            let mut unresolved = Vec::new();
            for d in dicts {
                if flow_js_utils::tvar_visitors::has_unresolved_tvars(cx, &d.key) {
                    unresolved.push(d);
                } else if helpers::speculative_subtyping_succeeds(cx, env, &routing_key, &d.key)? {
                    matching.push(d);
                }
            }
            if !matching.is_empty() {
                let mut concrete_non_any = Vec::new();
                for &d in &matching {
                    if !flow_js_utils::is_any_indexer_key(&d.key, |a, b| {
                        helpers::speculative_subtyping_succeeds(cx, env, a, b)
                    })? {
                        concrete_non_any.push(d);
                    }
                }
                let candidates = if concrete_non_any.is_empty() {
                    matching
                } else {
                    concrete_non_any
                };
                let specific = flow_js_utils::most_specific_dicts(candidates, |a, b| {
                    helpers::speculative_subtyping_succeeds(cx, env, a, b)
                })?;
                let p2 = flow_js_utils::get_prop_t_kit::property_of_dicts(
                    cx,
                    env,
                    &prop_reason,
                    &specific,
                    |t| t,
                );
                unify_props(
                    cx,
                    env,
                    trace,
                    use_op,
                    x,
                    prop_obj,
                    dict_obj,
                    p,
                    &p2,
                    strictness_kind,
                )
            } else if !unresolved.is_empty() {
                let key_t = key_t();
                let expected = if let [d] = unresolved.as_slice() {
                    d.key.dupe()
                } else {
                    let unresolved_dicts: Vec<DictType> =
                        unresolved.iter().map(|d| (*d).dupe()).collect();
                    flow_js_utils::union_of_dict_keys(dict_reason.dupe(), &unresolved_dicts)
                };
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        &key_t,
                        &UseT::new(UseTInner::UseT(mk_indexer_use_op(), expected)),
                    ),
                )?;
                if let [d] = unresolved.as_slice() {
                    let p2 = flow_js_utils::get_prop_t_kit::property_of_dicts(
                        cx,
                        env,
                        &prop_reason,
                        &[d],
                        |t| t,
                    );
                    unify_props(
                        cx,
                        env,
                        trace,
                        use_op,
                        x,
                        prop_obj,
                        dict_obj,
                        p,
                        &p2,
                        strictness_kind,
                    )
                } else {
                    // With multiple unresolved-key indexers, `p` must match at least one of them:
                    // check its read type against the union of their values and the intersection
                    // of their values against its write type.
                    let prop_use_op = UseOp::Frame(
                        Arc::new(VirtualFrameUseOp::PropertyCompatibility(Box::new(
                            PropertyCompatibilityData {
                                prop: Some(x.dupe()),
                                lower: prop_obj_reason.dupe(),
                                upper: dict_reason.dupe(),
                                lower_t: flow_js_utils::type_or_type_desc_for_error(prop_obj),
                                upper_t: flow_js_utils::type_or_type_desc_for_error(dict_obj),
                            },
                        ))),
                        Arc::new(use_op.dupe()),
                    );
                    if let Some(rt) = property::read_t(p) {
                        let vals: Vec<Type> = unresolved.iter().map(|d| d.value.dupe()).collect();
                        let union_vals = type_util::union_of_ts(dict_reason.dupe(), vals, None);
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (
                                &rt,
                                &UseT::new(UseTInner::UseT(prop_use_op.dupe(), union_vals)),
                            ),
                        )?;
                    }
                    if let Some(wt) = property::write_t(p)
                        && let [d0, d1, rest @ ..] = unresolved.as_slice()
                    {
                        let inter_vals = Type::new(TypeInner::IntersectionT(
                            dict_reason.dupe(),
                            inter_rep::make(
                                d0.value.dupe(),
                                d1.value.dupe(),
                                rest.iter().map(|d| d.value.dupe()).collect(),
                            ),
                        ));
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (&inter_vals, &UseT::new(UseTInner::UseT(prop_use_op, wt))),
                        )?;
                    }
                    Ok(())
                }
            } else {
                let key_t = key_t();
                let expected = flow_js_utils::union_of_dict_keys(dict_reason.dupe(), dicts);
                let indexer_use_op = mk_indexer_use_op();
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        &key_t,
                        &UseT::new(UseTInner::UseT(indexer_use_op, expected)),
                    ),
                )
            }
        }
    }
}

// TODO: Unification between concrete types is still implemented as
// bidirectional flows. This means that the destructuring work is duplicated,
// and we're missing some opportunities for nested unification.
pub(super) fn naive_unify<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    rec_flow_t(cx, env, trace, use_op.dupe(), (t1, t2))?;
    rec_flow_t(cx, env, trace, unify_flip(use_op), (t2, t1))
}

// TODO: either ensure that array_unify is the same as array_flow both ways, or
// document why not.
pub(super) fn array_unify<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (ts1, e1, ts2, e2): (&[Type], &Type, &[Type], &Type),
) -> Result<(), FlowJsException> {
    let mut iter1 = ts1.iter();
    let mut iter2 = ts2.iter();
    loop {
        match (iter1.next(), iter2.next()) {
            (Some(t1), Some(t2)) => {
                // specific element1 = specific element2
                rec_unify(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    UnifyCause::Uncategorized,
                    None,
                    t1,
                    t2,
                )?;
            }
            (Some(t1), None) => {
                rec_unify(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    UnifyCause::Uncategorized,
                    None,
                    t1,
                    e2,
                )?;
                for t in iter1 {
                    rec_unify(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        UnifyCause::Uncategorized,
                        None,
                        t,
                        e2,
                    )?;
                }
                return Ok(());
            }
            (None, Some(t2)) => {
                rec_unify(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    UnifyCause::Uncategorized,
                    None,
                    t2,
                    e1,
                )?;
                for t in iter2 {
                    rec_unify(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        UnifyCause::Uncategorized,
                        None,
                        t,
                        e1,
                    )?;
                }
                return Ok(());
            }
            (None, None) => {
                // general element1 = general element2
                return rec_unify(
                    cx,
                    env,
                    trace,
                    use_op,
                    UnifyCause::Uncategorized,
                    None,
                    e1,
                    e2,
                );
            }
        }
    }
}
