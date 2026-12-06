/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use flow_aloc::ALocId;
use flow_typing_errors::error_message::EConstructSignatureMissingInSubtypingData;
use flow_typing_errors::error_message::EPropNotFoundInSubtypingData;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::DerivedReference;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::LookupTData;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::PropertyCompatibilityData;
use flow_typing_type::type_::TypeStrictnessKind;

use super::helpers::*;
use super::*;

// inheritance utils

pub(super) fn flow_type_args<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lreason: &Reason,
    ureason: &Reason,
    targs1: Rc<[(SubstName, Reason, Type, Option<Polarity>)]>,
    targs2: Rc<[(SubstName, Reason, Type, Option<Polarity>)]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    use flow_typing_type::type_::TypeArgCompatibilityData;
    use flow_typing_type::type_::VirtualFrameUseOp;
    assert_eq!(
        targs1.len(),
        targs2.len(),
        "flow_type_args: mismatched type argument lengths"
    );
    for ((x, targ_reason, t1, polarity), (_, _, t2, _)) in
        targs1.iter().cloned().zip(targs2.iter().cloned())
    {
        let use_op = UseOp::Frame(
            std::sync::Arc::new(VirtualFrameUseOp::TypeArgCompatibility(Box::new(
                TypeArgCompatibilityData {
                    name: x,
                    targ: targ_reason,
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                    polarity: polarity.unwrap_or(Polarity::Neutral),
                },
            ))),
            std::sync::Arc::new(use_op.dupe()),
        );
        match polarity {
            Some(Polarity::Negative) => {
                rec_flow(
                    cx,
                    env,
                    trace,
                    (&t2, &UseT::new(UseTInner::UseT(use_op, t1))),
                )?;
            }
            Some(Polarity::Positive) => {
                rec_flow(
                    cx,
                    env,
                    trace,
                    (&t1, &UseT::new(UseTInner::UseT(use_op, t2))),
                )?;
            }
            // As in `type_app_variance_check`, TS treats unannotated tparam slots as covariant
            // in instantiation, not invariant.
            None if strictness_kind.is_typescript_loose() => {
                rec_flow(
                    cx,
                    env,
                    trace,
                    (&t1, &UseT::new(UseTInner::UseT(use_op, t2))),
                )?;
            }
            None | Some(Polarity::Neutral) => {
                rec_unify(
                    cx,
                    env,
                    trace,
                    use_op,
                    UnifyCause::Uncategorized,
                    None,
                    &t1,
                    &t2,
                )?;
            }
        }
    }
    Ok(())
}

pub(super) fn inst_type_to_obj_type<'cx>(
    cx: &mut Context<'cx>,
    reason_struct: Reason,
    own_props_id: properties::Id,
    proto_props_id: properties::Id,
    call_id: Option<i32>,
    inst_dicts: &[DictType],
    strictness_kind: TypeStrictnessKind,
) -> Type {
    let own_props = cx.find_props(own_props_id);
    let proto_props = cx.find_props(proto_props_id);
    let props_tmap = properties::Id::generate_id();
    let mut merged = own_props.dupe();
    for (k, v) in proto_props.iter() {
        if !merged.contains_key(k) {
            merged.insert(k.dupe(), v.dupe());
        }
    }
    cx.add_property_map(props_tmap.dupe(), merged);
    // Interfaces with an indexer type are indexed, all others are inexact
    let obj_kind = obj_type::obj_kind_from_dicts(inst_dicts.to_vec(), ObjKind::Inexact);
    let o = ObjType {
        flags: Flags {
            obj_kind,
            react_dro: None,
        },
        props_tmap,
        // Interfaces have no prototype
        proto_t: Type::new(TypeInner::ObjProtoT(reason_struct.dupe())),
        call_t: call_id,
        reachable_targs: Rc::from([]),
        strictness_kind,
        literal: ObjLiteral::NonLiteral,
    };
    Type::new(TypeInner::DefT(
        reason_struct,
        DefT::new(DefTInner::ObjT(Rc::new(o))),
    ))
}

// dispatch checks to verify that lower satisfies the structural
// requirements given in the tuple.
// TODO: own_props/proto_props is misleading, since they come from interfaces,
// which don't have an own/proto distinction.
pub(super) fn structural_subtype<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    upper_inst_abstract: bool,
    strictness_kind: TypeStrictnessKind,
    lower: &Type,
    upper: &Type,
    (own_props_id, proto_props_id, call_id, construct_id, inst_dicts): (
        properties::Id,
        properties::Id,
        Option<i32>,
        Option<i32>,
        &[DictType],
    ),
) -> Result<(), FlowJsException> {
    match lower.deref() {
        // Object <: Interface subtyping creates an object out of the interface to dispatch to the
        // existing object <: object logic
        TypeInner::DefT(lreason, def_t)
            if let DefTInner::ObjT(l_obj) = def_t.deref()
                && construct_id.is_none() =>
        {
            let lkind = &l_obj.flags.obj_kind;
            let lprops = l_obj.props_tmap.dupe();
            let lproto = &l_obj.proto_t;
            let lcall = l_obj.call_t;
            let lreachable_targs = &l_obj.reachable_targs;
            let o = inst_type_to_obj_type(
                cx,
                reason_of_t(upper).dupe(),
                own_props_id,
                proto_props_id,
                call_id,
                inst_dicts,
                strictness_kind,
            );
            let lower = Type::new(TypeInner::DefT(
                lreason.dupe(),
                DefT::new(DefTInner::ObjT(Rc::new(ObjType {
                    flags: Flags {
                        obj_kind: lkind.clone(),
                        react_dro: None,
                    },
                    props_tmap: lprops,
                    proto_t: lproto.dupe(),
                    call_t: lcall,
                    reachable_targs: lreachable_targs.dupe(),
                    strictness_kind: l_obj.strictness_kind,
                    literal: l_obj.literal,
                }))),
            ));
            rec_flow_t(cx, env, trace, use_op, (&lower, &o))?;
        }
        _ => {
            inst_structural_subtype(
                cx,
                env,
                trace,
                use_op,
                upper_inst_abstract,
                strictness_kind,
                lower,
                upper,
                (
                    own_props_id,
                    proto_props_id,
                    call_id,
                    construct_id,
                    inst_dicts,
                ),
            )?;
        }
    }
    Ok(())
}

pub(super) fn inst_structural_subtype<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    upper_inst_abstract: bool,
    strictness_kind: TypeStrictnessKind,
    lower: &Type,
    upper: &Type,
    (own_props_id, proto_props_id, call_id, construct_id, inst_dicts): (
        properties::Id,
        properties::Id,
        Option<i32>,
        Option<i32>,
        &[DictType],
    ),
) -> Result<(), FlowJsException> {
    let lreason = reason_of_t(lower);
    let reason_struct = reason_of_t(upper);
    let lit = match lower.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::ObjT(o) => o.literal.is_literal(),
            DefTInner::FunT(_, ft) => ft.literal,
            _ => false,
        },
        _ => false,
    };
    let own_props = cx.find_props(own_props_id);
    let proto_props = cx.find_props(proto_props_id);
    let call_t = call_id.map(|id| cx.find_call(id));
    let read_only_if_lit = |p: &Property| -> Property {
        match p.deref() {
            PropertyInner::Field(fd) if lit => {
                Property::new(PropertyInner::Field(Box::new(FieldData {
                    preferred_def_locs: fd.preferred_def_locs.clone(),
                    key_loc: fd.key_loc.dupe(),
                    type_: fd.type_.dupe(),
                    polarity: Polarity::Positive,
                    optional: fd.optional,
                })))
            }
            _ => p.dupe(),
        }
    };
    if !inst_dicts.is_empty() {
        let indexer_subtyping = subtyping_kit::PropsToIndexerContext {
            env,
            trace,
            use_op: use_op.dupe(),
            lower: lower.dupe(),
            upper: upper.dupe(),
            strictness_kind,
            upper_strictness_kind: strictness_kind,
            lit: false,
            lower_upper_subtyping_obj_ts: None,
        };
        let polarity_lower = PropPolarityMismatchObject::Type(lower);
        let polarity_upper = PropPolarityMismatchObject::Type(upper);
        let mut lowers: Vec<(Type, bool, Rc<[Type]>, Rc<[ALocId]>)> =
            vec![(lower.dupe(), true, Rc::from([]), Rc::from([]))];
        let mut seen_own_props = BTreeSet::new();
        // Maps each visited `class_id` to `(type_args, inst_dicts, shadowed_keys)` entries per
        // distinct generic instantiation, where `shadowed_keys` is the intersection of
        // `descendant_keys` across all paths reaching that instantiation so far. Distinguishing
        // instantiations by `type_args` and `inst_dicts` ensures sibling generic instantiations
        // like `M<string> & M<number>` are both collected, while `on_path` breaks cyclic
        // inheritance (including polymorphic recursion) and narrowing `shadowed_keys` keeps
        // diamond/intersection collection order-independent.
        let mut seen_shadowed: BTreeMap<_, Vec<(Rc<[Type]>, Rc<[DictType]>, Vec<Type>)>> =
            BTreeMap::new();
        let mut collected_lower_dicts: Vec<DictType> = Vec::new();
        while let Some((lower, check_own_props, descendant_keys, on_path)) = lowers.pop() {
            for lower in helpers::possible_concrete_types_for_inspection(
                cx,
                env,
                reason_of_t(&lower),
                &lower,
            )? {
                if let TypeInner::DefT(_, def_t) = lower.deref()
                    && let DefTInner::ArrT(arr) = def_t.deref()
                {
                    let polarity = if matches!(arr.deref(), ArrType::ArrayAT(_)) {
                        Polarity::Neutral
                    } else {
                        Polarity::Positive
                    };
                    for dict in inst_dicts {
                        if matches!(dict.key.deref(), TypeInner::DefT(_, key_def) if matches!(key_def.deref(), DefTInner::NumGeneralT(_)))
                        {
                            subtyping_kit::rec_flow_p(
                                cx,
                                env,
                                Some(trace),
                                UseOp::Frame(
                                    Arc::new(VirtualFrameUseOp::PropertyCompatibility(Box::new(
                                        PropertyCompatibilityData {
                                            prop: None,
                                            lower: lreason.dupe(),
                                            upper: reason_struct.dupe(),
                                            lower_t: flow_js_utils::type_or_type_desc_for_error(
                                                &indexer_subtyping.lower,
                                            ),
                                            upper_t: flow_js_utils::type_or_type_desc_for_error(
                                                &indexer_subtyping.upper,
                                            ),
                                        },
                                    ))),
                                    Arc::new(use_op.dupe()),
                                ),
                                true,
                                polarity_lower.dupe(),
                                polarity_upper.dupe(),
                                &PropRef::Computed(dict.key.dupe()),
                                &PropertyType::OrdinaryField {
                                    type_: elemt_of_arrtype(arr),
                                    polarity,
                                    optional: false,
                                },
                                &PropertyType::OrdinaryField {
                                    type_: dict.value.dupe(),
                                    polarity: dict.dict_polarity,
                                    optional: false,
                                },
                            )?;
                        }
                    }
                }
                if let TypeInner::IntersectionT(_, rep) = lower.deref() {
                    for member in rep.members_iter() {
                        lowers.push((member.dupe(), false, descendant_keys.dupe(), on_path.dupe()));
                    }
                    continue;
                }
                if let TypeInner::DefT(_, def_t) = lower.deref()
                    && let DefTInner::InstanceT(inst_t) = def_t.deref()
                {
                    let class_id = &inst_t.inst.class_id;
                    if on_path.contains(class_id) {
                        continue;
                    }
                    let is_shadowed = |cx: &mut Context<'cx>, keys: &[Type], k: &Type| -> bool {
                        keys.iter().any(|desc_key| {
                            flow_typing_flow_common::concrete_type_eq::eq_with_env(
                                cx, env, desc_key, k,
                            )
                        })
                    };
                    let inst_type_args: Rc<[Type]> = inst_t
                        .inst
                        .type_args
                        .iter()
                        .map(|(_, _, t, _)| t.dupe())
                        .collect();
                    let inst_dicts_rc: Rc<[DictType]> =
                        inst_t.inst.inst_dicts.iter().duped().collect();
                    let entries = seen_shadowed.entry(class_id.dupe()).or_default();
                    let existing_idx = entries.iter().position(|(prev_targs, prev_dicts, _)| {
                        prev_targs.len() == inst_type_args.len()
                            && prev_dicts.len() == inst_dicts_rc.len()
                            && prev_targs.iter().zip(inst_type_args.iter()).all(|(a, b)| {
                                flow_typing_flow_common::concrete_type_eq::eq_with_env(
                                    cx, env, a, b,
                                )
                            })
                            && prev_dicts.iter().zip(inst_dicts_rc.iter()).all(|(a, b)| {
                                a.dict_polarity == b.dict_polarity
                                    && flow_typing_flow_common::concrete_type_eq::eq_with_env(
                                        cx, env, &a.key, &b.key,
                                    )
                                    && flow_typing_flow_common::concrete_type_eq::eq_with_env(
                                        cx, env, &a.value, &b.value,
                                    )
                            })
                    });
                    let effective_shadowed: Option<Vec<Type>> = match existing_idx {
                        None => {
                            let shadowed = descendant_keys.to_vec();
                            for l_dict in inst_t.inst.inst_dicts.iter() {
                                if !is_shadowed(cx, &shadowed, &l_dict.key) {
                                    collected_lower_dicts.push(l_dict.dupe());
                                }
                            }
                            entries.push((inst_type_args, inst_dicts_rc, shadowed.clone()));
                            Some(shadowed)
                        }
                        Some(idx) => {
                            let prev_shadowed = entries[idx].2.clone();
                            let narrowed: Vec<Type> = prev_shadowed
                                .iter()
                                .filter(|pk| is_shadowed(cx, &descendant_keys, pk))
                                .duped()
                                .collect();
                            if narrowed.len() == prev_shadowed.len() {
                                None
                            } else {
                                for l_dict in inst_t.inst.inst_dicts.iter() {
                                    if is_shadowed(cx, &prev_shadowed, &l_dict.key)
                                        && !is_shadowed(cx, &narrowed, &l_dict.key)
                                    {
                                        collected_lower_dicts.push(l_dict.dupe());
                                    }
                                }
                                entries[idx].2 = narrowed.clone();
                                Some(narrowed)
                            }
                        }
                    };
                    if check_own_props && seen_own_props.insert(inst_t.inst.own_props.dupe()) {
                        let lower_props = cx.find_props(inst_t.inst.own_props.dupe());
                        let matching_props = lower_props.iter().try_fold(
                            BTreeMap::new(),
                            |mut matching_props, (name, prop)| {
                                let key_type = flow_js_utils::type_of_key_name_with_env(
                                    env,
                                    name.dupe(),
                                    lreason,
                                );
                                for dict in inst_dicts {
                                    if helpers::speculative_subtyping_succeeds(
                                        cx, env, &key_type, &dict.key,
                                    )? {
                                        matching_props.insert(name.dupe(), prop.dupe());
                                        break;
                                    }
                                }
                                Ok::<_, FlowJsException>(matching_props)
                            },
                        )?;
                        let lower_props = properties::PropertiesMap::from_btree_map(matching_props);
                        indexer_subtyping.flow_props_to_indexers(
                            cx,
                            &lower_props,
                            &[&own_props, &proto_props],
                            inst_dicts,
                        )?;
                    }
                    if let Some(shadowed) = effective_shadowed {
                        let next_descendant_keys: Rc<[Type]> = shadowed
                            .into_iter()
                            .chain(inst_t.inst.inst_dicts.iter().map(|d| d.key.dupe()))
                            .collect();
                        let next_on_path: Rc<[ALocId]> = on_path
                            .iter()
                            .duped()
                            .chain(std::iter::once(class_id.dupe()))
                            .collect();
                        lowers.push((
                            inst_t.super_.dupe(),
                            check_own_props,
                            next_descendant_keys,
                            next_on_path,
                        ));
                    }
                }
            }
        }
        if !collected_lower_dicts.is_empty() {
            subtyping_kit::DictsSubtypingContext {
                env,
                trace,
                use_op: use_op.dupe(),
                lower: lower.dupe(),
                upper: upper.dupe(),
                strictness_kind,
                lit: false,
                check_extra_lower_dicts: false,
                allow_flow_covariant_sub_dicts: !strictness_kind.is_typescript_loose(),
                lower_upper_subtyping_obj_ts: None,
            }
            .check_dicts(cx, &collected_lower_dicts, inst_dicts)?;
        }
    }
    for (name, p) in own_props.iter() {
        match p.deref() {
            PropertyInner::Field(fd) if fd.optional => {
                let t = type_util::slot_value_t(&fd.type_, true);
                let reason = reason_struct.dupe().replace_desc(None);
                let propref = mk_named_prop(reason.dupe(), false, name.dupe());
                let polarity = if lit { Polarity::Positive } else { fd.polarity };
                let nonstrict_returning = match inst_dicts {
                    [] => None,
                    [d] => Some((d.value.dupe(), LookupDefaultResult::Unify(t.dupe()))),
                    dicts => {
                        let key_type =
                            flow_js_utils::type_of_key_name_with_env(env, name.dupe(), &reason);
                        let mut matching = Vec::new();
                        for d in dicts {
                            if helpers::speculative_subtyping_succeeds(cx, env, &key_type, &d.key)?
                            {
                                matching.push(d);
                            }
                        }
                        let specific = flow_js_utils::most_specific_dicts(matching, |a, b| {
                            helpers::speculative_subtyping_succeeds(cx, env, a, b)
                        })?;
                        if specific.is_empty() {
                            None
                        } else {
                            let val = flow_js_utils::get_prop_t_kit::intersect_unique_types(
                                cx,
                                env,
                                &reason,
                                specific.iter().map(|d| d.value.dupe()).collect(),
                            );
                            Some((val, LookupDefaultResult::Unify(t.dupe())))
                        }
                    }
                };
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        lower,
                        &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                            reason: reason_struct.dupe(),
                            lookup_kind: Box::new(LookupKind::NonstrictReturning(Box::new(
                                NonstrictReturningData(nonstrict_returning, None),
                            ))),
                            indexer_fallback: None,
                            try_ts_on_failure: vec![].into(),
                            propref: Box::new(propref.clone()),
                            lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(
                                Box::new(LookupPropsForSubtypingData {
                                    use_op: use_op.dupe(),
                                    props: Rc::from([(
                                        propref,
                                        Property::new(PropertyInner::Field(Box::new(FieldData {
                                            preferred_def_locs: fd.preferred_def_locs.clone(),
                                            key_loc: fd.key_loc.dupe(),
                                            type_: fd.type_.dupe(),
                                            polarity,
                                            optional: true,
                                        }))),
                                    )]),
                                    strictness_kind,
                                    lower: lower.dupe(),
                                    upper: upper.dupe(),
                                }),
                            )),
                            method_accessible: true,
                            ids: Some(properties::Set::new()),
                            chain: Chain::new(),
                            ignore_dicts: false,
                        }))),
                    ),
                )?;
            }
            _ => {
                let reason = reason_struct.dupe().replace_desc(None);
                let propref = mk_named_prop(reason.dupe(), false, name.dupe());
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        lower,
                        &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                            reason: reason_struct.dupe(),
                            lookup_kind: Box::new(LookupKind::Strict(lower.dupe())),
                            indexer_fallback: None,
                            try_ts_on_failure: vec![].into(),
                            propref: Box::new(propref.clone()),
                            lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(
                                Box::new(LookupPropsForSubtypingData {
                                    use_op: use_op.dupe(),
                                    props: Rc::from([(propref, read_only_if_lit(p))]),
                                    strictness_kind,
                                    lower: lower.dupe(),
                                    upper: upper.dupe(),
                                }),
                            )),
                            method_accessible: true,
                            ids: Some(properties::Set::new()),
                            chain: Chain::new(),
                            ignore_dicts: false,
                        }))),
                    ),
                )?;
            }
        }
    }
    for (name, p) in proto_props.iter() {
        let reason = reason_struct.dupe().replace_desc(None);
        let propref = mk_named_prop(reason.dupe(), false, name.dupe());
        rec_flow(
            cx,
            env,
            trace,
            (
                lower,
                &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                    reason: reason_struct.dupe(),
                    lookup_kind: Box::new(LookupKind::Strict(lower.dupe())),
                    indexer_fallback: None,
                    try_ts_on_failure: vec![].into(),
                    propref: Box::new(propref.clone()),
                    lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(Box::new(
                        LookupPropsForSubtypingData {
                            use_op: use_op.dupe(),
                            props: Rc::from([(propref, read_only_if_lit(p))]),
                            strictness_kind,
                            lower: lower.dupe(),
                            upper: upper.dupe(),
                        },
                    ))),
                    method_accessible: true,
                    ids: Some(properties::Set::new()),
                    chain: Chain::new(),
                    ignore_dicts: false,
                }))),
            ),
        )?;
    }
    if let Some(ut) = call_t {
        let prop_name = Some(Name::new("$call"));
        match lower.deref() {
            TypeInner::DefT(_, def_t) => {
                let lid = match &**def_t {
                    DefTInner::ObjT(obj) => obj.call_t,
                    DefTInner::InstanceT(inst_t) => inst_t.inst.inst_call_t,
                    _ => None,
                };
                match lid {
                    Some(lid) => {
                        let lt = cx.find_call(lid);
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (&lt, &UseT::new(UseTInner::UseT(use_op.dupe(), ut))),
                        )?;
                    }
                    None => {
                        let error_message = ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                            EPropNotFoundInSubtypingData {
                                lower: flow_js_utils::type_reference_with_reason_for_error(
                                    lower,
                                    lreason.dupe(),
                                ),
                                upper: flow_js_utils::type_reference_with_reason_for_error(
                                    upper,
                                    reason_struct.dupe(),
                                ),
                                prop_name,
                                use_op: use_op.dupe(),
                                suggestion: None,
                            },
                        ));
                        add_output_with_env(cx, env, error_message)?;
                    }
                }
            }
            _ => {
                let error_message = ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                    EPropNotFoundInSubtypingData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            lower,
                            lreason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            upper,
                            reason_struct.dupe(),
                        ),
                        prop_name,
                        use_op: use_op.dupe(),
                        suggestion: None,
                    },
                ));
                add_output_with_env(cx, env, error_message)?;
            }
        }
    }
    if let Some(construct_id) = construct_id {
        let ut = flow_js_utils::read_construct_t(cx, construct_id);
        // Lower has no construct sig where the upper interface expects
        // one. Dedicated error variant rather than [EInvalidConstructor]
        // (which reads as "the user tried to use [new] on a non-class"
        // — confusing when the failure is actually structural subtyping)
        // and rather than reusing [EPropNotFoundInSubtyping] with a
        // synthetic prop name (which can't be made collision-proof).
        let not_a_constructor = |cx: &mut Context<'cx>| -> Result<(), FlowJsException> {
            let error_message = ErrorMessage::EConstructSignatureMissingInSubtyping(Box::new(
                EConstructSignatureMissingInSubtypingData {
                    lower: flow_js_utils::type_reference_with_reason_for_error(
                        lower,
                        lreason.dupe(),
                    ),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        upper,
                        reason_struct.dupe(),
                    ),
                    use_op: use_op.dupe(),
                },
            ));
            add_output_with_env(cx, env, error_message)
        };
        // Diamond inheritance (e.g. [B extends X], [C extends X],
        // [D extends B, C]) collects [X]'s sig multiple times via
        // [collect_construct_ts] — overload resolution picks the first
        // match either way, so duplicates are harmless at type-check time.
        // Detect abstract-vs-non-abstract assignment: lower carries an
        // abstract bit (either an abstract class via [ClassT] or an
        // [abstract new () => T] interface) and upper does not.
        let concretize = |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
            helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
        };
        if !upper_inst_abstract && flow_js_utils::is_class_abstract(cx, &concretize, lower)? {
            add_output_with_env(
                cx, env,
                ErrorMessage::EAbstractClass(Box::new(
                    flow_typing_errors::error_message::EAbstractClassData {
                        kind: flow_typing_errors::intermediate_error_types::AbstractErrorKind::AbstractConstructorAssignedToNonAbstract,
                        loc: reason_struct.loc().dupe(),
                    },
                )),
            )?;
        }
        for lower in concretize(cx, lower)? {
            match lower.deref() {
                // Interface: own + inherited via [super], in derived-first
                // order.
                TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(_) = def_t.deref() => {
                    match flow_js_utils::combine_construct_ts(flow_js_utils::collect_construct_ts(
                        &concretize,
                        cx,
                        &lower,
                    )?) {
                        Some(lt) => rec_flow(
                            cx,
                            env,
                            trace,
                            (&lt, &UseT::new(UseTInner::UseT(use_op.dupe(), ut.dupe()))),
                        )?,
                        None => not_a_constructor(cx)?,
                    }
                }
                TypeInner::DefT(_, def_t) if let DefTInner::ClassT(this) = def_t.deref() => {
                    match flow_js_utils::extract_class_ctor_t(&concretize, cx, this)? {
                        Some(lt) => rec_flow(
                            cx,
                            env,
                            trace,
                            (&lt, &UseT::new(UseTInner::UseT(use_op.dupe(), ut.dupe()))),
                        )?,
                        None => not_a_constructor(cx)?,
                    }
                }
                TypeInner::DefT(_, def_t)
                    if matches!(def_t.deref(), DefTInner::ObjT(_) | DefTInner::FunT(_, _)) =>
                {
                    not_a_constructor(cx)?;
                }
                // Other lowers (AnyT, NullT, ObjProtoT, FunProtoT, etc.) —
                // silently skip; other rules will produce errors as
                // needed.
                _ => {}
            }
        }
    }
    Ok(())
}

/// The named member `x` of a derived class or interface, to check with `check_super`.
pub(super) fn super_prop(lreason: &Reason, x: &Name) -> PropRef {
    let reason_prop = lreason
        .dupe()
        .replace_desc(VirtualReasonDesc::RProperty(Some(x.dupe())));
    mk_named_prop(reason_prop, false, x.dupe())
}

/// Checks a derived member, or with a computed `propref` the derived indexer, against what
/// the super type declares for it.
pub(super) fn check_super<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lreason: &Reason,
    ureason: &Reason,
    reference: &DerivedReference,
    instance: &Type,
    t: &Type,
    propref: PropRef,
    p: &Property,
    strictness_kind: TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    let use_op = UseOp::Frame(
        Arc::new(VirtualFrameUseOp::PropertyCompatibility(Box::new(
            PropertyCompatibilityData {
                prop: name_of_propref(&propref),
                lower: lreason.dupe(),
                upper: ureason.dupe(),
                lower_t: flow_js_utils::type_or_type_desc_for_error(instance),
                upper_t: flow_js_utils::type_or_type_desc_for_error(t),
            },
        ))),
        Arc::new(use_op),
    );
    let action = LookupAction::SuperProp(Box::new((
        use_op.dupe(),
        p.dupe(),
        strictness_kind,
        reference.dupe(),
    )));
    let t = match &propref {
        // munge names beginning with single _
        PropRef::Named { name, .. } if flow_js_utils::is_munged_prop_name(cx, name) => {
            Type::new(TypeInner::ObjProtoT(reason_of_t(t).dupe()))
        }
        _ => t.dupe(),
    };
    // Only an inherited indexer whose key overlaps the derived indexer is compared with it.
    let ignore_dicts = matches!(propref, PropRef::Computed(_));
    rec_flow(
        cx,
        env,
        trace,
        (
            &t,
            &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                reason: lreason.dupe(),
                lookup_kind: Box::new(LookupKind::NonstrictReturning(Box::new(
                    NonstrictReturningData(None, None),
                ))),
                indexer_fallback: None,
                try_ts_on_failure: vec![].into(),
                propref: Box::new(propref),
                lookup_action: Box::new(action),
                ids: Some(properties::Set::new()),
                chain: Chain::new(),
                method_accessible: true,
                ignore_dicts,
            }))),
        ),
    )
}
