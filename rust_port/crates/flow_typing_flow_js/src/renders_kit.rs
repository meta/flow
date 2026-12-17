/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_typing_context::Context;
use flow_typing_errors::error_message::EIncompatibleTypesWithUseOpData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::intermediate_error_types::ExpectedModulePurpose;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::ComponentKind;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactAbstractComponentTData;
use flow_typing_type::type_::ReactElementOrigin;
use flow_typing_type::type_::RendersVariant;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleElement;
use flow_typing_type::type_::TupleView;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::VirtualUseOp;
use flow_typing_type::type_::type_collector;
use flow_typing_type::type_::type_or_type_desc::ErrorTypeDesc;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util;
use flow_typing_visitors::type_mapper;

use crate::flow_js::FlowJs;

fn reconstruct_render_type(
    reason: &Reason,
    form: &CanonicalRendersForm,
    react_element: Option<&ReactElementOrigin>,
) -> Type {
    Type::new(TypeInner::DefT(
        reason.dupe(),
        DefT::new(DefTInner::RendersT(
            Rc::new(form.clone()),
            react_element.duped(),
        )),
    ))
}

fn frame_renders_compat(use_op: UseOp) -> UseOp {
    VirtualUseOp::frame(VirtualFrameUseOp::RendersCompatibility(None), use_op)
}

fn frame_renders_super(reasonl: &Reason, use_op: UseOp) -> UseOp {
    VirtualUseOp::frame(
        VirtualFrameUseOp::RendersCompatibility(Some(Box::new(reasonl.loc().dupe()))),
        use_op,
    )
}

fn is_default_renders<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
) -> Result<bool, FlowJsException> {
    let ts = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        type_util::reason_of_t(t),
        t,
    )?;
    Ok(matches!(
        ts.as_slice(),
        [t] if matches!(
            t.deref(),
            TypeInner::DefT(
                _,
                deref!(DefTInner::RendersT(deref!(CanonicalRendersForm::DefaultRenders), _))
            )
        )
    ))
}

fn incompatible_renders_error(lower: &Type, upper: &Type, use_op: UseOp) -> ErrorMessage<ALoc> {
    ErrorMessage::EIncompatibleTypesWithUseOp(Box::new(EIncompatibleTypesWithUseOpData {
        lower_loc: type_util::loc_of_t(lower).dupe(),
        lower_def_loc: type_util::ref_loc_of_t(lower).dupe(),
        upper_loc: type_util::loc_of_t(upper).dupe(),
        upper_def_loc: type_util::ref_loc_of_t(upper).dupe(),
        lower_desc: flow_js_utils::type_or_type_desc_for_error(lower),
        upper_desc: flow_js_utils::type_or_type_desc_for_error(upper),
        use_op,
        explanation: None,
        example: None,
        branches: vec![],
    }))
}

pub fn rec_renders_to_renders<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (reasonl, l, elem_l): (&Reason, &CanonicalRendersForm, Option<&ReactElementOrigin>),
    (reasonu, u, elem_u): (&Reason, &CanonicalRendersForm, Option<&ReactElementOrigin>),
) -> Result<(), FlowJsException> {
    match (l, u) {
        (
            CanonicalRendersForm::IntrinsicRenders(n1),
            CanonicalRendersForm::IntrinsicRenders(n2),
        ) => {
            if n1 == n2 {
                Ok(())
            } else {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    incompatible_renders_error(
                        &reconstruct_render_type(reasonl, l, elem_l),
                        &reconstruct_render_type(reasonu, u, elem_u),
                        frame_renders_compat(use_op),
                    ),
                )
            }
        }
        (
            CanonicalRendersForm::IntrinsicRenders(_),
            CanonicalRendersForm::StructuralRenders {
                renders_variant: _,
                renders_structural_type: t,
            },
        ) => {
            if !FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                cx,
                env,
                &reconstruct_render_type(reasonl, l, elem_l),
                t,
            )? {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    incompatible_renders_error(
                        &reconstruct_render_type(reasonl, l, elem_l),
                        &reconstruct_render_type(reasonu, u, elem_u),
                        frame_renders_compat(use_op),
                    ),
                )
            } else {
                Ok(())
            }
        }
        (
            CanonicalRendersForm::IntrinsicRenders(_),
            CanonicalRendersForm::NominalRenders { .. },
        )
        | (_, CanonicalRendersForm::IntrinsicRenders(_)) => flow_js_utils::add_output_with_env(
            cx,
            env,
            incompatible_renders_error(
                &reconstruct_render_type(reasonl, l, elem_l),
                &reconstruct_render_type(reasonu, u, elem_u),
                frame_renders_compat(use_op),
            ),
        ),
        (
            CanonicalRendersForm::NominalRenders {
                renders_id: id1,
                renders_name: name_1,
                renders_super,
            },
            CanonicalRendersForm::NominalRenders {
                renders_id: id2,
                renders_name: name_2,
                renders_super: _,
            },
        ) => {
            if id1 == id2
                || type_util::nominal_id_have_same_logical_module(
                    &cx.file_options(),
                    cx.projects_options(),
                    (id1, Some(name_1.as_ref())),
                    (id2, Some(name_2.as_ref())),
                )
            {
                Ok(())
            } else {
                let (use_op, super_t) = if is_default_renders(cx, env, trace, renders_super)? {
                    (
                        frame_renders_compat(use_op),
                        reconstruct_render_type(
                            reasonl,
                            &CanonicalRendersForm::DefaultRenders,
                            elem_l,
                        ),
                    )
                } else {
                    (frame_renders_super(reasonl, use_op), renders_super.dupe())
                };
                FlowJs::rec_flow_t_with_env(
                    cx,
                    env,
                    trace,
                    use_op,
                    &super_t,
                    &reconstruct_render_type(reasonu, u, elem_u),
                )?;
                Ok(())
            }
        }
        (
            CanonicalRendersForm::NominalRenders {
                renders_id: _,
                renders_name: _,
                renders_super,
            },
            CanonicalRendersForm::StructuralRenders {
                renders_variant:
                    RendersVariant::RendersNormal
                    | RendersVariant::RendersMaybe
                    | RendersVariant::RendersStar,
                renders_structural_type: t,
            },
        ) => {
            if !FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                cx,
                env,
                &reconstruct_render_type(reasonl, l, elem_l),
                t,
            )? {
                let u_type = reconstruct_render_type(reasonu, u, elem_u);
                let (use_op, super_t) = if is_default_renders(cx, env, trace, renders_super)? {
                    (
                        frame_renders_compat(use_op),
                        reconstruct_render_type(
                            reasonl,
                            &CanonicalRendersForm::DefaultRenders,
                            elem_l,
                        ),
                    )
                } else {
                    (frame_renders_super(reasonl, use_op), renders_super.dupe())
                };
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &super_t, &u_type)?;
            }
            Ok(())
        }
        (
            CanonicalRendersForm::DefaultRenders,
            CanonicalRendersForm::StructuralRenders {
                renders_variant: _,
                renders_structural_type: t,
            },
        ) => {
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                frame_renders_compat(use_op),
                &reconstruct_render_type(reasonl, l, elem_l),
                t,
            )?;
            Ok(())
        }
        (
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersMaybe | RendersVariant::RendersStar,
                renders_structural_type: _,
            }
            | CanonicalRendersForm::DefaultRenders,
            CanonicalRendersForm::NominalRenders { .. },
        ) => flow_js_utils::add_output_with_env(
            cx,
            env,
            incompatible_renders_error(
                &reconstruct_render_type(reasonl, l, elem_l),
                &reconstruct_render_type(reasonu, u, elem_u),
                frame_renders_compat(use_op),
            ),
        ),
        (
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersNormal,
                renders_structural_type,
            },
            _,
        ) => {
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                use_op,
                renders_structural_type,
                &reconstruct_render_type(reasonu, u, elem_u),
            )?;
            Ok(())
        }
        (
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersMaybe,
                renders_structural_type,
            },
            CanonicalRendersForm::StructuralRenders {
                renders_variant,
                renders_structural_type: u_structural,
            },
        ) => {
            match renders_variant {
                RendersVariant::RendersNormal => {
                    let u_type = reconstruct_render_type(reasonu, u, elem_u);
                    let reason = reasonl.dupe().replace_desc(None);
                    let null_t = flow_typing_type::type_::null::make(reason.dupe());
                    let void_t = flow_typing_type::type_::void::make(reason.dupe());
                    let false_t = Type::new(TypeInner::DefT(
                        reason,
                        DefT::new(DefTInner::SingletonBoolT {
                            value: false,
                            from_annot: false,
                        }),
                    ));
                    if !(FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx, env, &null_t, &u_type,
                    )? && FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx, env, &void_t, &u_type,
                    )? && FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx, env, &false_t, &u_type,
                    )?) {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EIncompatibleTypesWithUseOp(Box::new(
                                EIncompatibleTypesWithUseOpData {
                                    lower_loc: reasonl.loc().dupe(),
                                    lower_def_loc: reasonl
                                        .annot_loc()
                                        .unwrap_or_else(|| reasonl.def_loc())
                                        .dupe(),
                                    upper_loc: type_util::loc_of_t(u_structural).dupe(),
                                    upper_def_loc: type_util::ref_loc_of_t(u_structural).dupe(),
                                    lower_desc: TypeOrTypeDescT::TypeDesc(
                                        ErrorTypeDesc::RendersNothing,
                                    ),
                                    upper_desc: flow_js_utils::type_or_type_desc_for_error(
                                        u_structural,
                                    ),
                                    use_op: frame_renders_compat(use_op.dupe()),
                                    explanation: None,
                                    example: None,
                                    branches: vec![],
                                },
                            )),
                        )?;
                    }
                }
                RendersVariant::RendersMaybe => {}
                RendersVariant::RendersStar => {}
            }
            rec_renders_to_renders(
                cx,
                env,
                trace,
                use_op,
                (
                    reasonl,
                    &CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type: renders_structural_type.dupe(),
                    },
                    elem_l,
                ),
                (reasonu, u, elem_u),
            )
        }
        (
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersStar,
                renders_structural_type: t,
            },
            CanonicalRendersForm::StructuralRenders {
                renders_variant,
                renders_structural_type: _,
            },
        ) => {
            match renders_variant {
                RendersVariant::RendersNormal | RendersVariant::RendersMaybe => {
                    let renders_star = reconstruct_render_type(reasonl, l, elem_l);
                    let roa = FlowJs::get_builtin_typeapp_with_env(
                        cx,
                        env,
                        reasonl,
                        None,
                        "ReadonlyArray",
                        vec![renders_star],
                    );
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        &roa,
                        &reconstruct_render_type(reasonu, u, elem_u),
                    )?;
                }
                RendersVariant::RendersStar => {}
            }
            rec_renders_to_renders(
                cx,
                env,
                trace,
                use_op,
                (
                    reasonl,
                    &CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersMaybe,
                        renders_structural_type: t.dupe(),
                    },
                    elem_l,
                ),
                (reasonu, u, elem_u),
            )
        }
        (
            CanonicalRendersForm::IntrinsicRenders(_)
            | CanonicalRendersForm::NominalRenders { .. }
            | CanonicalRendersForm::StructuralRenders { .. }
            | CanonicalRendersForm::DefaultRenders,
            CanonicalRendersForm::DefaultRenders,
        ) => Ok(()),
    }
}

fn possibly_promoted_render_types_of_react_element_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    elem_reason: &Reason,
    opq: &NominalType,
) -> Result<(Vec<Type>, bool), FlowJsException> {
    let on_concretized_types = |ts: Vec<Type>| -> (Vec<Type>, bool) {
        let mut result_ts: Vec<Type> = Vec::new();
        let mut has_failed = false;
        for t in ts {
            match t.deref() {
                TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => {
                    result_ts.push(t);
                }
                TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::RendersT(_, _)) => {
                    result_ts.push(t);
                }
                _ => {
                    has_failed = true;
                }
            }
        }
        (result_ts, has_failed)
    };

    let concretize_component_renders_and_check =
        |cx: &mut Context<'cx>, component_t: &Type| -> Result<(Vec<Type>, bool), FlowJsException> {
            let extracted = FlowJs::run_render_extractor_with_env(
                cx,
                env,
                unknown_use(),
                elem_reason,
                component_t,
            )?;
            let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                env,
                trace,
                elem_reason,
                &extracted,
            )?;
            Ok(on_concretized_types(concrete))
        };

    if let (Some(upper_t), [(_, _, component_t, _), ..]) =
        (&opq.upper_t, &opq.nominal_type_args[..])
        && let TypeInner::DefT(_, def_t) = upper_t.deref()
        && matches!(def_t.deref(), DefTInner::ObjT(_))
    {
        // We only want to promote if this is actually a React of a component, otherwise we want
        // to flow the original object to the tout.
        //
        // We perform a speculative subtyping check and then use ComponentRenders to
        // extract the render type of the component. This type gets concretized, and we continue
        // with renders subtyping if we get a RendersT from ComponentRenders, otherwise we error,
        // as we've already checked for structural compatibility in subtyping kit.
        let top_abstract_component = {
            let config = Type::new(TypeInner::DefT(
                elem_reason.dupe(),
                DefT::new(DefTInner::EmptyT),
            ));
            let renders = FlowJs::get_builtin_react_type_with_env(
                cx,
                env,
                None,
                elem_reason,
                None,
                ExpectedModulePurpose::ReactModuleForReactNodeType,
            )?;
            Type::new(TypeInner::DefT(
                elem_reason.dupe(),
                DefT::new(DefTInner::ReactAbstractComponentT(Box::new(
                    ReactAbstractComponentTData {
                        config,
                        renders,
                        component_kind: ComponentKind::Structural,
                    },
                ))),
            ))
        };
        if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
            cx,
            env,
            component_t,
            &top_abstract_component,
        )? {
            concretize_component_renders_and_check(cx, component_t)
        } else if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
            cx,
            env,
            component_t,
            &Type::new(TypeInner::DefT(
                elem_reason.dupe(),
                DefT::new(DefTInner::SingletonStrT {
                    from_annot: true,
                    value: "svg".into(),
                }),
            )),
        )? {
            Ok((
                vec![Type::new(TypeInner::DefT(
                    elem_reason.dupe(),
                    DefT::new(DefTInner::RendersT(
                        Rc::new(CanonicalRendersForm::IntrinsicRenders("svg".into())),
                        None,
                    )),
                ))],
                false,
            ))
        } else {
            Ok((vec![], true))
        }
    } else {
        Ok((vec![], true))
    }
}

fn try_promote_render_type_from_react_element_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    elem_t: &Type,
    elem_reason: &Reason,
    opq: &NominalType,
    renders_r: &Reason,
    upper_renders: &CanonicalRendersForm,
    elem_u: Option<&ReactElementOrigin>,
) -> Result<(), FlowJsException> {
    let (promoted_ts, has_failed) = possibly_promoted_render_types_of_react_element_type(
        cx,
        env,
        Some(trace),
        elem_reason,
        opq,
    )?;
    let use_op = frame_renders_compat(use_op);
    if has_failed {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            incompatible_renders_error(
                elem_t,
                &reconstruct_render_type(renders_r, upper_renders, elem_u),
                use_op.dupe(),
            ),
        )?;
    }
    for promoted_l in promoted_ts {
        let repositioned =
            FlowJs::reposition_reason(cx, env, Some(trace), elem_reason, Some(true), &promoted_l)?;
        FlowJs::rec_flow_t_with_env(
            cx,
            env,
            trace,
            use_op.dupe(),
            &repositioned,
            &reconstruct_render_type(renders_r, upper_renders, elem_u),
        )?;
    }
    Ok(())
}

fn add_flattened_to_type_ex_set(t: &Type, set: &mut type_util::type_ex_set::TypeExSet) {
    type_util::type_ex_set::add(t.dupe(), set);
    if let TypeInner::UnionT(_, rep) = t.deref() {
        for m in rep.members_iter() {
            add_flattened_to_type_ex_set(m, set);
        }
    }
}

fn flow_array_elems_to_renders<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    elements: &[TupleElement],
    rest: Option<&TupleElement>,
    elem_t: &Type,
    target: &Type,
) -> Result<(), FlowJsException> {
    let elem_t_resolved = match elem_t.deref() {
        TypeInner::OpenT(tvar) => flow_js_utils::merge_tvar_opt(cx, tvar.id() as i32),
        _ => Some(elem_t.dupe()),
    };
    let Some(elem_t_resolved) = elem_t_resolved else {
        return FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, elem_t, target);
    };
    if let TypeInner::UnionT(_, rep) = elem_t_resolved.deref() {
        if !rep.is_optimized_finally() {
            rep.optimize_enum_only(cx, |cx, t| type_mapper::union_flatten(cx, t.duped()));
        }
        if rep
            .check_enum_with_tag()
            .is_some_and(|(_, tag)| tag.is_some())
        {
            return FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, elem_t, target);
        }
    }
    let covered_direct = rest.is_none()
        && ((elements.len() == 1
            && !elements[0].optional
            && Type::ptr_eq(&elem_t_resolved, &elements[0].t))
            || match elem_t_resolved.deref() {
                TypeInner::UnionT(_, rep) => {
                    let mut members = rep.members_iter();
                    elements.iter().all(|elem| {
                        !elem.optional && members.next().is_some_and(|m| Type::ptr_eq(m, &elem.t))
                    }) && members.next().is_none()
                }
                _ => false,
            });
    if covered_direct {
        for elem in elements {
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                type_util::with_branch_loc(use_op.dupe(), Some(elem.reason.loc())),
                &elem.t,
                target,
            )?;
        }
        return Ok(());
    }
    let mut items: Vec<(Type, Option<&ALoc>)> =
        Vec::with_capacity(elements.len() + usize::from(rest.is_some()));
    let mut seen = type_util::type_ex_set::empty();
    for elem in elements {
        let t = type_util::slot_value_t(&elem.t, elem.optional);
        if seen.insert(type_util::type_ex_set::TypeEx(t.dupe())) {
            items.push((t, Some(elem.reason.loc())));
        }
    }
    if let Some(rest_elem) = rest {
        let t = type_util::slot_value_t(&rest_elem.t, rest_elem.optional);
        if seen.insert(type_util::type_ex_set::TypeEx(t.dupe())) {
            items.push((t, None));
        }
    }
    let is_covered = |set: &type_util::type_ex_set::TypeExSet| {
        type_util::type_ex_set::mem(&elem_t_resolved, set)
            || matches!(
                elem_t_resolved.deref(),
                TypeInner::UnionT(_, rep)
                    if rep.members_iter().all(|m| type_util::type_ex_set::mem(m, set))
            )
    };
    if !is_covered(&seen) {
        let mut item_lowers = Vec::new();
        flow_js_utils::collect_lowers(
            true,
            cx,
            &mut BTreeSet::new(),
            &mut item_lowers,
            items.iter().map(|(t, _)| t.dupe()).collect(),
        );
        let mut lower_seen = seen;
        for t in &item_lowers {
            add_flattened_to_type_ex_set(t, &mut lower_seen);
        }
        if !is_covered(&lower_seen) {
            return FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, elem_t, target);
        }
    }
    for (t, elem_loc) in &items {
        FlowJs::rec_flow_t_with_env(
            cx,
            env,
            trace,
            type_util::with_branch_loc(use_op.dupe(), *elem_loc),
            t,
            target,
        )?;
    }
    Ok(())
}

pub fn non_renders_to_renders<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    renders_r: &Reason,
    upper_renders: &CanonicalRendersForm,
    elem_u: Option<&ReactElementOrigin>,
) -> Result<(), FlowJsException> {
    match (l.deref(), upper_renders) {
        (
            TypeInner::DefT(_, def_t),
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersMaybe | RendersVariant::RendersStar,
                renders_structural_type: _,
            }
            | CanonicalRendersForm::DefaultRenders,
        ) if matches!(
            def_t.deref(),
            DefTInner::NullT(_)
                | DefTInner::VoidT(_)
                | DefTInner::SingletonBoolT { value: false, .. }
        ) =>
        {
            return Ok(());
        }
        (
            TypeInner::DefT(_, def_t),
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersStar,
                renders_structural_type: _,
            }
            | CanonicalRendersForm::DefaultRenders,
        ) if matches!(
            &**def_t,
            DefTInner::ArrT(arr) if matches!(arr.deref(),
                ArrType::ArrayAT(deref!(ArrayATData { .. }))
                | ArrType::TupleAT(deref!(TupleATData { .. }))
                | ArrType::ROArrayAT(deref!(ROArrayATData { .. })))
        ) =>
        {
            if let DefTInner::ArrT(arr) = def_t.deref() {
                let target = reconstruct_render_type(renders_r, upper_renders, elem_u);
                match arr.deref() {
                    ArrType::ArrayAT(
                        deref!(ArrayATData {
                            elem_t,
                            tuple_view: Some(TupleView {
                                elements,
                                inexact: false,
                                rest,
                                ..
                            }),
                            literal,
                            ..
                        }),
                    )
                    | ArrType::TupleAT(
                        deref!(TupleATData {
                            elem_t,
                            elements,
                            inexact: false,
                            rest,
                            literal,
                            ..
                        }),
                    ) if literal.is_literal() && !elements.is_empty() => {
                        flow_array_elems_to_renders(
                            cx,
                            env,
                            trace,
                            use_op,
                            elements,
                            rest.as_ref(),
                            elem_t,
                            &target,
                        )?;
                    }
                    ArrType::ArrayAT(deref!(ArrayATData { elem_t: t, .. }))
                    | ArrType::TupleAT(deref!(TupleATData { elem_t: t, .. }))
                    | ArrType::ROArrayAT(deref!(ROArrayATData { elem_t: t, .. })) => {
                        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t, &target)?;
                    }
                }
                return Ok(());
            }
        }
        // Try to do structural subtyping. If that fails promote to a render type
        (
            TypeInner::NominalT {
                reason: reason_opaque,
                nominal_type: opq,
            },
            CanonicalRendersForm::IntrinsicRenders(_) | CanonicalRendersForm::NominalRenders { .. },
        ) if Some(&opq.nominal_id)
            == flow_js_utils::builtin_react_element_nominal_id(cx).as_ref() =>
        {
            try_promote_render_type_from_react_element_type(
                cx,
                env,
                trace,
                use_op,
                l,
                reason_opaque,
                opq,
                renders_r,
                upper_renders,
                elem_u,
            )?;
            return Ok(());
        }
        (
            TypeInner::NominalT {
                reason: reason_opaque,
                nominal_type: opq,
            },
            CanonicalRendersForm::StructuralRenders {
                renders_variant: _,
                renders_structural_type: t,
            },
        ) if Some(&opq.nominal_id)
            == flow_js_utils::builtin_react_element_nominal_id(cx).as_ref() =>
        {
            if !FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, l, t)? {
                try_promote_render_type_from_react_element_type(
                    cx,
                    env,
                    trace,
                    use_op,
                    l,
                    reason_opaque,
                    opq,
                    renders_r,
                    upper_renders,
                    elem_u,
                )?;
            }
            return Ok(());
        }
        // given x <: y, x <: renders y. The only case in which this is not true is when `x` is a component reference,
        // Foo <: renders Foo fails in that case. Since the RHS is in its canonical form we know that we're safe
        // to Flow the LHS to the structural type on the RHS
        (
            _,
            CanonicalRendersForm::StructuralRenders {
                renders_variant: _,
                renders_structural_type: t,
            },
        ) => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, frame_renders_compat(use_op), l, t)?;
            return Ok(());
        }
        (_, CanonicalRendersForm::DefaultRenders) => {
            let react_node = FlowJs::get_builtin_react_type_with_env(
                cx,
                env,
                None,
                renders_r,
                Some(true),
                ExpectedModulePurpose::ReactModuleForReactNodeType,
            )?;
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                frame_renders_compat(use_op),
                l,
                &react_node,
            )?;
            return Ok(());
        }
        (TypeInner::AnyT(..) | TypeInner::PlaceholderT(_), _) => return Ok(()),
        (_, _) => {}
    }
    flow_js_utils::add_output_with_env(
        cx,
        env,
        incompatible_renders_error(
            l,
            &reconstruct_render_type(renders_r, upper_renders, elem_u),
            frame_renders_compat(use_op),
        ),
    )
}

enum RenderTypeSynthesisState {
    IntermediateSynthesisState {
        normalized_render_type_collector: type_collector::TypeCollector,
        renders_variant: RendersVariant,
    },
    // If we encounter anything that we can't turn into render type.
    // e.g. arbitrary stuff in React.Node
    FailedSynthesisState,
}

pub(super) fn try_synthesize_render_type_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    drop_renders_any: bool,
    t: &Type,
) -> Result<Option<(RendersVariant, Vec<Type>)>, FlowJsException> {
    fn merge_renders_variant(v1: RendersVariant, v2: RendersVariant) -> RendersVariant {
        match (v1, v2) {
            (RendersVariant::RendersNormal, RendersVariant::RendersNormal) => {
                RendersVariant::RendersNormal
            }
            (RendersVariant::RendersNormal, RendersVariant::RendersMaybe) => {
                RendersVariant::RendersMaybe
            }
            (RendersVariant::RendersNormal, RendersVariant::RendersStar) => {
                RendersVariant::RendersStar
            }
            (RendersVariant::RendersMaybe, RendersVariant::RendersNormal) => {
                RendersVariant::RendersMaybe
            }
            (RendersVariant::RendersStar, RendersVariant::RendersNormal) => {
                RendersVariant::RendersStar
            }
            (RendersVariant::RendersMaybe, RendersVariant::RendersMaybe) => {
                RendersVariant::RendersMaybe
            }
            (RendersVariant::RendersMaybe, RendersVariant::RendersStar) => {
                RendersVariant::RendersStar
            }
            (RendersVariant::RendersStar, RendersVariant::RendersMaybe) => {
                RendersVariant::RendersStar
            }
            (RendersVariant::RendersStar, RendersVariant::RendersStar) => {
                RendersVariant::RendersStar
            }
        }
    }

    fn on_concretized_react_node_types<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        ts: Vec<Type>,
        ancestors: &mut BTreeSet<Type>,
        drop_renders_any: bool,
        mut state: RenderTypeSynthesisState,
    ) -> Result<RenderTypeSynthesisState, FlowJsException> {
        for t in ts {
            let (normalized_render_type_collector, renders_variant) = match &state {
                RenderTypeSynthesisState::FailedSynthesisState => {
                    return Ok(RenderTypeSynthesisState::FailedSynthesisState);
                }
                RenderTypeSynthesisState::IntermediateSynthesisState {
                    normalized_render_type_collector,
                    renders_variant,
                } => (normalized_render_type_collector, renders_variant),
            };
            if !ancestors.insert(t.dupe()) {
                return Ok(RenderTypeSynthesisState::FailedSynthesisState);
            }
            match t.deref() {
                TypeInner::GenericT(_) => {
                    normalized_render_type_collector.add(t.dupe());
                }
                TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => {
                    if !drop_renders_any {
                        normalized_render_type_collector.add(t.dupe());
                    }
                }
                TypeInner::NominalT {
                    reason: nominal_elem_reason,
                    nominal_type: opq,
                } if Some(&opq.nominal_id)
                    == flow_js_utils::builtin_react_element_nominal_id(cx).as_ref() =>
                {
                    let (promoted_ts, has_failed) =
                        possibly_promoted_render_types_of_react_element_type(
                            cx,
                            env,
                            trace,
                            nominal_elem_reason,
                            opq,
                        )?;
                    if has_failed {
                        state = RenderTypeSynthesisState::FailedSynthesisState;
                    } else {
                        let current_state = std::mem::replace(
                            &mut state,
                            RenderTypeSynthesisState::FailedSynthesisState,
                        );
                        state = on_concretized_react_node_types(
                            cx,
                            env,
                            trace,
                            promoted_ts,
                            ancestors,
                            drop_renders_any,
                            current_state,
                        )?;
                    }
                }
                TypeInner::DefT(_, def_t) => match def_t.deref() {
                    DefTInner::RendersT(renders, _) => match renders.as_ref() {
                        CanonicalRendersForm::IntrinsicRenders(_)
                        | CanonicalRendersForm::NominalRenders { .. } => {
                            normalized_render_type_collector.add(t.dupe());
                        }
                        CanonicalRendersForm::DefaultRenders => {
                            state = RenderTypeSynthesisState::FailedSynthesisState;
                        }
                        CanonicalRendersForm::StructuralRenders {
                            renders_variant: renders_variant_prime,
                            renders_structural_type,
                        } => {
                            let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                                cx,
                                env,
                                trace,
                                type_util::reason_of_t(renders_structural_type),
                                renders_structural_type,
                            )?;
                            let new_variant =
                                merge_renders_variant(*renders_variant, *renders_variant_prime);
                            let collector = match std::mem::replace(
                                &mut state,
                                RenderTypeSynthesisState::FailedSynthesisState,
                            ) {
                                RenderTypeSynthesisState::IntermediateSynthesisState {
                                    normalized_render_type_collector,
                                    ..
                                } => normalized_render_type_collector,
                                _ => unreachable!(),
                            };
                            state = on_concretized_react_node_types(
                                cx,
                                env,
                                trace,
                                concrete,
                                ancestors,
                                drop_renders_any,
                                RenderTypeSynthesisState::IntermediateSynthesisState {
                                    normalized_render_type_collector: collector,
                                    renders_variant: new_variant,
                                },
                            )?;
                        }
                    },
                    DefTInner::NullT(_)
                    | DefTInner::VoidT(_)
                    | DefTInner::SingletonBoolT { value: false, .. } => {
                        let new_variant =
                            merge_renders_variant(*renders_variant, RendersVariant::RendersMaybe);
                        let collector = match std::mem::replace(
                            &mut state,
                            RenderTypeSynthesisState::FailedSynthesisState,
                        ) {
                            RenderTypeSynthesisState::IntermediateSynthesisState {
                                normalized_render_type_collector,
                                ..
                            } => normalized_render_type_collector,
                            _ => unreachable!(),
                        };
                        state = RenderTypeSynthesisState::IntermediateSynthesisState {
                            normalized_render_type_collector: collector,
                            renders_variant: new_variant,
                        };
                    }
                    DefTInner::ArrT(arr) => {
                        let arr_elem_t = match arr.deref() {
                            ArrType::ArrayAT(deref!(ArrayATData { elem_t, .. })) => elem_t,
                            ArrType::TupleAT(deref!(TupleATData { elem_t, .. })) => elem_t,
                            ArrType::ROArrayAT(deref!(ROArrayATData { elem_t: t, .. })) => t,
                        };
                        let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                            cx,
                            env,
                            trace,
                            type_util::reason_of_t(arr_elem_t),
                            arr_elem_t,
                        )?;
                        let new_variant =
                            merge_renders_variant(*renders_variant, RendersVariant::RendersStar);
                        let collector = match std::mem::replace(
                            &mut state,
                            RenderTypeSynthesisState::FailedSynthesisState,
                        ) {
                            RenderTypeSynthesisState::IntermediateSynthesisState {
                                normalized_render_type_collector,
                                ..
                            } => normalized_render_type_collector,
                            _ => unreachable!(),
                        };
                        state = on_concretized_react_node_types(
                            cx,
                            env,
                            trace,
                            concrete,
                            ancestors,
                            drop_renders_any,
                            RenderTypeSynthesisState::IntermediateSynthesisState {
                                normalized_render_type_collector: collector,
                                renders_variant: new_variant,
                            },
                        )?;
                    }
                    _ => {
                        state = RenderTypeSynthesisState::FailedSynthesisState;
                    }
                },
                _ => {
                    state = RenderTypeSynthesisState::FailedSynthesisState;
                }
            }
            ancestors.remove(&t);
        }
        Ok(state)
    }

    let state = RenderTypeSynthesisState::IntermediateSynthesisState {
        normalized_render_type_collector: type_collector::TypeCollector::create(),
        renders_variant: RendersVariant::RendersNormal,
    };
    let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        trace,
        type_util::reason_of_t(t),
        t,
    )?;
    match on_concretized_react_node_types(
        cx,
        env,
        trace,
        concrete,
        &mut BTreeSet::new(),
        drop_renders_any,
        state,
    )? {
        RenderTypeSynthesisState::FailedSynthesisState => Ok(None),
        RenderTypeSynthesisState::IntermediateSynthesisState {
            normalized_render_type_collector,
            renders_variant,
        } => Ok(Some((
            renders_variant,
            normalized_render_type_collector
                .collect()
                .into_iter()
                .collect(),
        ))),
    }
}

pub fn try_synthesize_render_type<'cx>(
    cx: &mut Context<'cx>,
    drop_renders_any: bool,
    t: &Type,
) -> Result<Option<(RendersVariant, Vec<Type>)>, FlowJsException> {
    try_synthesize_render_type_with_env(cx, &FlowJsEnv::entry(), None, drop_renders_any, t)
}
