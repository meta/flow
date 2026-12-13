/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::rc::Rc;

use flow_aloc::ALocId;
use flow_typing_errors::error_message::EConstructSignatureMissingInSubtypingData;
use flow_typing_errors::error_message::EPropNotFoundInSubtypingData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ClassExtendsCheckData;
use flow_typing_type::type_::ClassImplementsCheckData;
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
        let use_op = UseOp::frame(
            VirtualFrameUseOp::TypeArgCompatibility(Box::new(TypeArgCompatibilityData {
                name: x,
                targ: targ_reason,
                lower: lreason.dupe(),
                upper: ureason.dupe(),
                polarity: polarity.unwrap_or(Polarity::Neutral),
            })),
            use_op.dupe(),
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
            PropertyInner::Field(fd) if lit => Property::new(PropertyInner::Field(FieldData {
                preferred_def_locs: fd.preferred_def_locs.dupe(),
                key_loc: fd.key_loc.dupe(),
                type_: fd.type_.dupe(),
                polarity: Polarity::Positive,
                optional: fd.optional,
            })),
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
                Some(trace),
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
                                UseOp::frame(
                                    VirtualFrameUseOp::PropertyCompatibility(Box::new(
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
                                            lower_prop_loc: None,
                                        },
                                    )),
                                    use_op.dupe(),
                                ),
                                true,
                                polarity_lower.dupe(),
                                polarity_upper.dupe(),
                                &PropRef::Computed {
                                    reason: reason_of_t(&dict.key).dupe(),
                                    type_: dict.key.dupe(),
                                },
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
                                        Property::new(PropertyInner::Field(FieldData {
                                            preferred_def_locs: fd.preferred_def_locs.dupe(),
                                            key_loc: fd.key_loc.dupe(),
                                            type_: fd.type_.dupe(),
                                            polarity,
                                            optional: true,
                                        })),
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
            helpers::possible_concrete_types_for_inspection(cx, env, Some(trace), reason_of_t(t), t)
        };
        if !upper_inst_abstract && flow_js_utils::is_class_abstract(cx, &concretize, lower)? {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EAbstractConstructorAssignedToNonAbstract {
                    loc: lreason.loc().dupe(),
                    use_op: use_op.dupe(),
                },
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

/// Checks that `implementor` implements the interface `interface`.
pub(super) fn check_implements<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    interface: &Type,
    implementor: &Type,
) -> Result<(), FlowJsException> {
    check_implements_rec(
        cx,
        env,
        trace,
        use_op,
        interface,
        implementor,
        &mut BTreeSet::new(),
    )
}

/// `checked` holds the interfaces already checked, which the supers of a cyclic interface lead
/// back to.
fn check_implements_rec<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    interface: &Type,
    implementor: &Type,
    checked: &mut BTreeSet<(Type, UseOp)>,
) -> Result<(), FlowJsException> {
    let trace = DepthTrace::rec_trace(trace);
    recursion_check::check(cx, trace)?;
    for l in &possible_concrete_types_for_inspection(
        cx,
        env,
        Some(trace),
        reason_of_t(interface),
        interface,
    )? {
        if !checked.insert((l.dupe(), use_op.dupe())) {
            continue;
        }
        match l.deref() {
            TypeInner::AnyT(..)
            | TypeInner::ObjProtoT(_)
            | TypeInner::FunProtoT(_)
            | TypeInner::NullProtoT(_)
            | TypeInner::DefT(_, deref!(DefTInner::NullT(_))) => {}
            TypeInner::PlaceholderT(_) if !env.restrictive_placeholders() => {}
            // structural subtype multiple inheritance
            TypeInner::IntersectionT(_, rep) => {
                for member in rep.members_iter() {
                    let member_use_op = match use_op.deref() {
                        VirtualUseOpInner::Op(VirtualRootUseOp::ClassImplementsCheck(
                            deref!(ClassImplementsCheckData {
                                def,
                                implements_loc,
                                ..
                            }),
                        )) => VirtualUseOp::op(VirtualRootUseOp::ClassImplementsCheck(Box::new(
                            ClassImplementsCheckData {
                                def: def.dupe(),
                                implements_loc: implements_loc.dupe(),
                                implements: TypeOrTypeDescT::Type(member.dupe()),
                            },
                        ))),
                        _ => use_op.dupe(),
                    };
                    check_implements_rec(
                        cx,
                        env,
                        trace,
                        &member_use_op,
                        member,
                        implementor,
                        checked,
                    )?;
                }
            }
            // Concretization keeps a TS enum namespace, which stands for its values here as any
            // other namespace does.
            TypeInner::NamespaceT(ns) => {
                check_implements_rec(
                    cx,
                    env,
                    trace,
                    use_op,
                    &ns.values_type,
                    implementor,
                    checked,
                )?;
            }
            // Like TypeScript, a class declared in TypeScript can be implemented as an interface.
            TypeInner::DefT(reason_inst, deref!(DefTInner::InstanceT(inst_t)))
                if matches!(&inst_t.inst.inst_kind, InstanceKind::InterfaceKind { .. })
                    || (matches!(&inst_t.inst.inst_kind, InstanceKind::ClassKind)
                        && inst_t.inst.strictness_kind.is_typescript_loose()) =>
            {
                let inst = &inst_t.inst;
                let upper_inst_abstract = inst.inst_abstract;
                let super_ = &inst_t.super_;
                let implementor_strictness_kind = match implementor.deref() {
                    TypeInner::DefT(_, deref!(DefTInner::InstanceT(instance))) => {
                        instance.inst.strictness_kind
                    }
                    TypeInner::DefT(_, deref!(DefTInner::ObjT(obj))) => obj.strictness_kind,
                    _ => TypeStrictnessKind::Flow,
                };
                let strictness_kind = inst.strictness_kind.join(implementor_strictness_kind);
                structural_subtype(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    upper_inst_abstract,
                    strictness_kind,
                    implementor,
                    l,
                    (
                        inst.own_props.dupe(),
                        inst.proto_props.dupe(),
                        inst.inst_call_t,
                        inst.inst_construct_t,
                        &inst.inst_dicts,
                    ),
                )?;
                // An interface can extend a class, as TypeScript's `interface
                // RegExpMatchArray extends Array<string>` does, and then has the
                // class's members. Checking such a super as an interface would
                // report the class as "not an interface", at the class's location, so
                // class supers are checked here instead.
                // Each super carries the member names already checked by more derived
                // declarations on its own chain.
                let checked_names: BTreeSet<Name> =
                    std::iter::once(Name::new(FlowSmolStr::new_inline("constructor")))
                        .chain(cx.find_props(inst.own_props.dupe()).keys().duped())
                        .chain(cx.find_props(inst.proto_props.dupe()).keys().duped())
                        .collect();
                let mut supers = vec![(super_.dupe(), checked_names)];
                let mut seen_classes = BTreeSet::new();
                while let Some((super_, checked_names)) = supers.pop() {
                    for super_t in possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(&super_),
                        &super_,
                    )? {
                        match super_t.deref() {
                            TypeInner::IntersectionT(_, rep) => {
                                supers.extend(
                                    rep.members_iter()
                                        .map(|member| (member.dupe(), checked_names.clone())),
                                );
                            }
                            TypeInner::DefT(_, deref!(DefTInner::InstanceT(super_inst)))
                                if !matches!(
                                    super_inst.inst.inst_kind,
                                    InstanceKind::InterfaceKind { .. }
                                ) =>
                            {
                                if !seen_classes.insert((super_t.dupe(), checked_names.clone())) {
                                    continue;
                                }
                                match implementor.deref() {
                                    // Private (`#`) members are not checked.
                                    TypeInner::DefT(
                                        _,
                                        deref!(DefTInner::InstanceT(_) | DefTInner::ObjT(_)),
                                    ) => {
                                        let mut unchecked = |props: properties::Id| {
                                            properties::PropertiesMap::from_btree_map(
                                                cx.find_props(props)
                                                    .iter()
                                                    .filter(|(name, _)| {
                                                        !checked_names.contains(*name)
                                                    })
                                                    .map(|(name, prop)| (name.dupe(), prop.dupe()))
                                                    .collect(),
                                            )
                                        };
                                        let own_props = unchecked(super_inst.inst.own_props.dupe());
                                        let proto_props =
                                            unchecked(super_inst.inst.proto_props.dupe());
                                        let mut super_checked_names = checked_names.clone();
                                        super_checked_names.extend(own_props.keys().duped());
                                        super_checked_names.extend(proto_props.keys().duped());
                                        let own_props = cx.generate_property_map(own_props);
                                        let proto_props = cx.generate_property_map(proto_props);
                                        structural_subtype(
                                            cx,
                                            env,
                                            trace,
                                            use_op.dupe(),
                                            super_inst.inst.inst_abstract,
                                            super_inst
                                                .inst
                                                .strictness_kind
                                                .join(implementor_strictness_kind),
                                            implementor,
                                            &super_t,
                                            (
                                                own_props,
                                                proto_props,
                                                super_inst.inst.inst_call_t,
                                                super_inst.inst.inst_construct_t,
                                                &super_inst.inst.inst_dicts,
                                            ),
                                        )?;
                                        supers
                                            .push((super_inst.super_.dupe(), super_checked_names));
                                    }
                                    // An array's members come from a builtin instance, so
                                    // compare that instance with the class. A tuple's
                                    // members are those of `ReadonlyArray`.
                                    TypeInner::DefT(r, deref!(DefTInner::ArrT(arr))) => {
                                        let (name, elem_t) = match arr.as_ref() {
                                            ArrType::ArrayAT(
                                                deref!(ArrayATData { elem_t, .. }),
                                            ) => ("Array", elem_t),
                                            ArrType::TupleAT(
                                                deref!(TupleATData { elem_t, .. }),
                                            )
                                            | ArrType::ROArrayAT(
                                                deref!(ROArrayATData { elem_t, .. }),
                                            ) => ("ReadonlyArray", elem_t),
                                        };
                                        let instance = get_builtin_typeapp(
                                            cx,
                                            env,
                                            r,
                                            None,
                                            name,
                                            vec![elem_t.dupe()],
                                        );
                                        rec_flow_t(
                                            cx,
                                            env,
                                            trace,
                                            use_op.dupe(),
                                            (&instance, &super_t),
                                        )?;
                                    }
                                    _ => rec_flow_t(
                                        cx,
                                        env,
                                        trace,
                                        use_op.dupe(),
                                        (implementor, &super_t),
                                    )?,
                                }
                            }
                            _ => {
                                let repos_trace = DepthTrace::rec_trace(trace);
                                let super_t = reposition_reason(
                                    cx,
                                    env,
                                    Some(repos_trace),
                                    reason_inst,
                                    false,
                                    &super_t,
                                )?;
                                check_implements_rec(
                                    cx,
                                    env,
                                    repos_trace,
                                    use_op,
                                    &super_t,
                                    implementor,
                                    checked,
                                )?;
                            }
                        }
                    }
                }
            }
            TypeInner::DefT(_, deref!(DefTInner::ObjT(obj)))
                if obj.strictness_kind.is_typescript_loose()
                    && obj_type::is_indexed(&obj.flags.obj_kind)
                    && matches!(
                        implementor.deref(),
                        TypeInner::DefT(_, deref!(DefTInner::ObjT(_)))
                    ) =>
            {
                // TS-mode: an interface may extend an indexed object type (e.g. an `Omit` of a type
                // with an index signature). The structural check below would skip the indexer, so an
                // object is checked against the object type with ordinary subtyping instead.
                rec_flow_t(cx, env, trace, use_op.dupe(), (implementor, l))?;
            }
            TypeInner::DefT(_, deref!(DefTInner::ObjT(obj)))
                if obj.strictness_kind.is_typescript_loose()
                    && !obj_type::is_indexed(&obj.flags.obj_kind) =>
            {
                // TS-mode: a class may `implements` a resolved object type
                // (e.g. `class C implements Omit<HTMLAttrs, "k">`). Run the same
                // structural check as the InterfaceKind arm above. Indexed ObjTs
                // (e.g. `Record<string, number>`) are excluded: structural_subtype
                // would silently accept indexer-free classes, since
                // inst_structural_subtype only enforces the upper indexer when the
                // lower instance hierarchy carries inst_dicts.
                let ObjType {
                    props_tmap,
                    flags: _,
                    call_t,
                    proto_t: _,
                    strictness_kind: _,
                    literal: _,
                } = obj.as_ref();
                let proto_props = cx.generate_property_map(properties::PropertiesMap::new());
                structural_subtype(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    false,
                    obj.strictness_kind,
                    implementor,
                    l,
                    (props_tmap.dupe(), proto_props, *call_t, None, &[]),
                )?;
            }
            _ => {
                let mut cur = use_op;
                let implements_loc = loop {
                    match root_of_use_op(cur) {
                        VirtualRootUseOp::Speculation(inner) => cur = inner,
                        VirtualRootUseOp::ClassImplementsCheck(data) => {
                            break Some(data.implements_loc.dupe());
                        }
                        _ => break None,
                    }
                };
                let type_ref = match implements_loc {
                    Some(loc) => flow_js_utils::type_reference_at_loc_for_error(l, loc),
                    None => flow_js_utils::type_reference_for_error(l),
                };
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EUnsupportedImplements(type_ref),
                )?;
            }
        }
    }
    Ok(())
}

/// The named member `x` of a derived class or interface, to check with `check_super`.
fn super_prop(lreason: &Reason, x: &Name) -> PropRef {
    let reason_prop = lreason.dupe().replace_desc(None);
    mk_named_prop(reason_prop, false, x.dupe())
}

/// Checks that the members of the derived class or interface `derived` that override members of
/// its super type `super_t` have the same signatures. The lookups of the inherited members are
/// non-strict: they are not required to exist.
pub(super) fn check_super_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    derived: &DerivedType,
    super_t: &Type,
) -> Result<(), FlowJsException> {
    match check_against_super_type(cx, env, &use_op, reason, derived, super_t) {
        Err(FlowJsException::LimitExceeded) => {
            let rl = reason_of_t(super_t).dupe();
            let ru = flow_js_utils::primary_reason_of_use_op(&use_op).unwrap_or_else(|| rl.dupe());
            let loc = pick_recursion_limit_loc(cx, &rl, &ru);
            add_recursion_limit_error(cx, env, loc, Some(use_op))
        }
        result => result,
    }
}

fn check_against_super_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: &UseOp,
    reason: &Reason,
    derived: &DerivedType,
    super_t: &Type,
) -> Result<(), FlowJsException> {
    let trace = DepthTrace::unit_trace();
    let members = type_collector::MemberCollector::create();
    for t in possible_concrete_types_for_super_check(
        cx,
        env,
        Some(trace),
        reason,
        super_t,
        members.dupe(),
    )? {
        check_concrete_super(cx, env, trace, use_op.dupe(), reason, derived, &t)?;
    }
    for (member, ts) in members.collect_to_vec() {
        let use_op = match use_op.deref() {
            VirtualUseOpInner::Op(VirtualRootUseOp::ClassExtendsCheck(
                deref!(ClassExtendsCheckData { def_loc, def, .. }),
            )) => VirtualUseOp::op(VirtualRootUseOp::ClassExtendsCheck(Box::new(
                ClassExtendsCheckData {
                    def_loc: def_loc.dupe(),
                    def: def.clone(),
                    extends_loc: type_util::loc_of_t(&member).dupe(),
                    extends: TypeOrTypeDescT::Type(member.dupe()),
                },
            ))),
            _ => use_op.dupe(),
        };
        for t in ts {
            check_concrete_super(cx, env, trace, use_op.dupe(), reason, derived, &t)?;
        }
    }
    Ok(())
}

fn check_concrete_super<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    derived: &DerivedType,
    l: &Type,
) -> Result<(), FlowJsException> {
    let DerivedType {
        own,
        proto,
        static_: static_props,
        dicts,
        strictness_kind,
        reference,
        instance,
    } = derived;
    match l.deref() {
        TypeInner::DefT(ureason, def_t)
            if let DefTInner::InstanceT(inst_t) = def_t.deref()
                && matches!(
                    &inst_t.inst.inst_kind,
                    InstanceKind::ClassKind | InstanceKind::InterfaceKind { .. }
                ) =>
        {
            for dict in dicts.iter() {
                let p = Property::new(PropertyInner::Field(FieldData {
                    preferred_def_locs: None,
                    key_loc: None,
                    type_: dict.value.dupe(),
                    polarity: dict.dict_polarity,
                    optional: false,
                }));
                check_super(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason,
                    ureason,
                    reference,
                    instance,
                    l,
                    PropRef::Computed {
                        reason: reason_of_t(&dict.key).dupe(),
                        type_: dict.key.dupe(),
                    },
                    &p,
                    *strictness_kind,
                )?;
            }
            for (x, p) in own.iter() {
                check_super(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason,
                    ureason,
                    reference,
                    instance,
                    l,
                    super_prop(reason, x),
                    p,
                    *strictness_kind,
                )?;
            }
            for (x, p) in proto.iter() {
                if inherited_method(x) {
                    check_super(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason,
                        ureason,
                        reference,
                        instance,
                        l,
                        super_prop(reason, x),
                        p,
                        *strictness_kind,
                    )?;
                }
            }
            // TODO: inherited_method logic no longer applies for statics. It used to
            // when call properties were included in the props, but that is no longer
            // the case. All that remains is the "constructor" prop, which has no
            // special meaning on the static object.
            for (x, p) in static_props.iter() {
                if inherited_method(x) {
                    check_super(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason,
                        ureason,
                        reference,
                        instance,
                        &inst_t.static_,
                        super_prop(reason, x),
                        p,
                        *strictness_kind,
                    )?;
                }
            }
        }
        // TS-mode: an interface may extend a resolved object type
        // (e.g. `interface X extends Omit<Y, K>`). Run the same
        // override-consistency check as for an instance; ObjT has
        // no static slot so the static map is dropped.
        TypeInner::DefT(ureason, def_t)
            if let DefTInner::ObjT(obj) = def_t.deref()
                && obj
                    .strictness_kind
                    .join(*strictness_kind)
                    .is_typescript_loose() =>
        {
            for (x, p) in own.iter() {
                check_super(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason,
                    ureason,
                    reference,
                    instance,
                    l,
                    super_prop(reason, x),
                    p,
                    *strictness_kind,
                )?;
            }
            for (x, p) in proto.iter() {
                if inherited_method(x) {
                    check_super(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason,
                        ureason,
                        reference,
                        instance,
                        l,
                        super_prop(reason, x),
                        p,
                        *strictness_kind,
                    )?;
                }
            }
        }
        TypeInner::DefT(_, def_t) if let DefTInner::NullT(_) = def_t.deref() => {}
        TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_) => {}
        _ => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: reason.loc().dupe(),
                        kind: UpperKind::IncompatibleSuperT,
                    },
                    Some(use_op),
                ),
            )?;
        }
    }
    Ok(())
}

/// Checks a derived member, or with a computed `propref` the derived indexer, against what
/// the super type declares for it.
fn check_super<'cx>(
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
    let use_op = UseOp::frame(
        VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
            prop: name_of_propref(&propref),
            lower: lreason.dupe(),
            upper: ureason.dupe(),
            lower_t: flow_js_utils::type_or_type_desc_for_error(instance),
            upper_t: flow_js_utils::type_or_type_desc_for_error(t),
            lower_prop_loc: None,
        })),
        use_op,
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
    let ignore_dicts = matches!(propref, PropRef::Computed { .. });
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
