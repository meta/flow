/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::error_message::UpperKind;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::map_on_resolved_type;
use flow_typing_flow_common::flow_js_utils::value_to_type_reference_transform;
use flow_typing_flow_js::flow_js;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js::natural_inference;
use flow_typing_flow_js::tvar_resolver;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::GetPropTData;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::InstanceTInner;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::QualifiedMeaning;
use flow_typing_type::type_::RootUseOp;
use flow_typing_type::type_::Specialization;
use flow_typing_type::type_::SpecializeMode;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeApplicationTarget;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeTKind;
use flow_typing_type::type_::TypeofApplicationData;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::poly;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util;
use flow_typing_type::type_util::reason_of_t;
use flow_utils_concurrency::job_error::JobError;
use vec1::Vec1;

use crate::speculation_flow;
use crate::type_operation_utils;

pub fn specialize<'a>(
    cx: &mut Context<'a>,
    c: Type,
    use_op: UseOp,
    reason_op: Reason,
    reason_tapp: Reason,
    targs: Option<Vec<Type>>,
    strictness_kind: TypeStrictnessKind,
    force_post_component: bool,
) -> Type {
    let reason = reason_of_t(&c).dupe();
    let reason_inner = reason.dupe();
    let f = move |cx: &mut Context<'_>, c: Type| -> Result<Type, JobError> {
        let collector = TypeCollector::create();
        flow_js::specialize_non_speculating(
            cx,
            &Specialization {
                use_op,
                reason: reason_op,
                reason2: reason_tapp,
                mode: SpecializeMode::Expand {
                    targs: targs.map(Rc::from),
                    tout: collector.dupe(),
                },
                from_value: true,
                strictness_kind,
            },
            &c,
        )?;
        Ok(collector
            .union_opt(reason_inner.dupe())
            .unwrap_or_else(|| tvar_resolver::default_no_lowers(&reason_inner)))
    };
    map_on_resolved_type(cx, reason, force_post_component, c, f)
}

/// Checks the type arguments of `c<targs>`, a type application written in the source, once
/// inference is done. Expanding a type application does not check them again. `targs` is
/// `None` for a reference to a class without type arguments, as in an `extends` clause. Unless
/// the application stays a value (`from_value`), this also checks that `c` can be used as a type,
/// as turning the expanded application into a type does.
pub fn validate_type_args<'a>(
    cx: &mut Context<'a>,
    use_op: UseOp,
    reason_tapp: Reason,
    c: Type,
    targs: Option<Rc<[(Type, ALoc)]>>,
    from_value: bool,
) {
    let strictness_kind = cx.type_strictness_kind();
    if targs.is_none() && !from_value {
        cx.add_post_inference_validation_callback(Box::new(move |cx: &mut Context<'_>| {
            flow_js::value_to_type_reference_non_speculating(
                cx,
                use_op.dupe(),
                &reason_tapp,
                TypeTKind::InstanceKind,
                strictness_kind,
                &c,
                &TypeCollector::create(),
            )
        }));
        return;
    }
    let reason_op = reason_of_t(&c).dupe();
    cx.add_post_inference_validation_callback(Box::new(move |cx: &mut Context<'_>| {
        flow_js::specialize_non_speculating(
            cx,
            &Specialization {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                reason2: reason_tapp.dupe(),
                mode: SpecializeMode::Validate {
                    targs: targs.dupe(),
                },
                from_value,
                strictness_kind,
            },
            &c,
        )
    }));
}

pub fn mixin<'a>(
    cx: &mut Context<'a>,
    reason: Reason,
    i: Type,
    force_post_component: bool,
) -> Type {
    let reason_inner = reason.dupe();
    let f = move |cx: &mut Context<'_>, i: Type| -> Result<Type, JobError> {
        let collector = TypeCollector::create();
        flow_js_utils::flow_js_result_to_job_error(collect_mixins(
            cx,
            &FlowJsEnv::entry(),
            &reason_inner,
            &i,
            &collector,
        ))?;
        Ok(type_util::union_of_ts_opt(
            reason_inner.dupe(),
            collector.collect_to_vec(),
            Some(UnionKind::ResolvedKind),
        )
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(&reason_inner)))
    };
    map_on_resolved_type(cx, reason, force_post_component, i, f)
}

// TODO: it is conceivable that other things (e.g. functions) could also be
// viewed as mixins (e.g. by extracting properties in their prototypes), but
// such enhancements are left as future work.
fn collect_mixins<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
    collector: &TypeCollector,
) -> Result<(), FlowJsException> {
    for t in FlowJs::possible_concrete_types_for_mixin_with_env(cx, env, reason, t)? {
        match t.deref() {
            #[rustfmt::skip]
            TypeInner::DefT(class_r, deref!(DefTInner::ClassT(deref!(TypeInner::ThisInstanceT(this_instance))))) => {
                collector.add(class_as_mixin(reason, class_r, this_instance));
            }
            #[rustfmt::skip]
            TypeInner::DefT(_, deref!(DefTInner::PolyT(deref!(PolyTData {
                kind: poly_kind,
                tparams_loc,
                tparams: xs,
                t_out: deref!(TypeInner::DefT(class_r, deref!(DefTInner::ClassT(deref!(TypeInner::ThisInstanceT(this_instance)))))),
                strictness_kind,
                ..
            })))) => {
                let class_t = class_as_mixin(reason, class_r, this_instance);
                let poly_t = type_util::poly_type(
                    poly::Id::generate_id(),
                    tparams_loc.dupe(),
                    Vec1::try_from_vec(xs.to_vec()).unwrap(),
                    class_t,
                    *strictness_kind,
                    *poly_kind,
                );
                collector.add(poly_t);
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                collector.add(flow_js_utils::any_result(&t, reason.dupe()));
            }
            TypeInner::IntersectionT(_, rep) => {
                let cases: Vec<_> = rep
                    .members_iter()
                    .map(|member| {
                        let member = member.dupe();
                        let reason = reason.dupe();
                        let collector = collector.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            let member_collector = TypeCollector::create();
                            collect_mixins(cx, env, &reason, &member, &member_collector)?;
                            for t in member_collector.collect_to_vec() {
                                collector.add(t);
                            }
                            Ok(())
                        })
                            as Box<
                                dyn FnOnce(
                                        &mut Context<'cx>,
                                        &FlowJsEnv,
                                    )
                                        -> Result<(), FlowJsException>
                                    + '_,
                            >
                    })
                    .collect();
                let default_resolve = {
                    let any = any_t::at(AnySource::AnyError(None), reason_of_t(&t).loc().dupe());
                    let collector = collector.dupe();
                    Box::new(move |_: &mut Context<'cx>, _: &FlowJsEnv| {
                        collector.add(any);
                        Ok(())
                    })
                        as Box<
                            dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                                + '_,
                        >
                };
                speculation_flow::try_custom(
                    cx,
                    env,
                    None,
                    None,
                    Some(default_resolve),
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
                            kind: UpperKind::IncompatibleMixinT,
                        },
                        None,
                    ),
                )?;
                collector.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(&t).loc().dupe(),
                ));
            }
        }
    }
    Ok(())
}

/// A class can be viewed as a mixin by extracting its immediate properties,
/// and "erasing" its static and super.
fn class_as_mixin(reason: &Reason, class_r: &Reason, this_instance: &ThisInstanceTData) -> Type {
    let ThisInstanceTData {
        instance,
        is_this,
        subst_name,
        ..
    } = this_instance;
    let static_ = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let super_ = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let new_instance = InstanceT::new(InstanceTInner {
        static_,
        super_,
        implements: Rc::from([]),
        inst: instance.inst.clone(),
    });
    let new_this_inst = Type::new(TypeInner::ThisInstanceT(Box::new(ThisInstanceTData {
        reason: reason.dupe(),
        instance: new_instance,
        is_this: *is_this,
        subst_name: subst_name.dupe(),
    })));
    Type::new(TypeInner::DefT(
        class_r.dupe(),
        DefT::new(DefTInner::ClassT(new_this_inst)),
    ))
}

/// The type of the annotation `typeof x` or `typeof x<targs>`, where `t` is the type of `x`.
pub fn typeof_annotation<'a>(
    cx: &mut Context<'a>,
    reason: Reason,
    t: Type,
    targs: Option<(FlowSmolStr, Vec<Type>, TypeStrictnessKind)>,
) -> Type {
    let t = match t.deref() {
        TypeInner::OpenT(_) => map_on_resolved_type(cx, reason.dupe(), false, t, |cx, t| {
            Ok(natural_inference::annotation_of_value(cx, &t))
        }),
        _ => natural_inference::annotation_of_value(cx, &t),
    };
    let Some((name, targs, strictness_kind)) = targs else {
        return t;
    };
    let use_op = UseOp::op(RootUseOp::TypeApplication {
        type_: TypeApplicationTarget::Typeof(Box::new(TypeofApplicationData {
            reason: reason.dupe(),
            name,
        })),
    });
    type_util::typeapp_with_use_op(true, false, reason, use_op, t, targs, strictness_kind)
}

pub fn obj_test_proto<'a>(
    cx: &mut Context<'a>,
    reason: Reason,
    t: Type,
    force_post_component: bool,
) -> Type {
    let reason_inner = reason.dupe();
    let f = move |cx: &mut Context<'_>, t: Type| -> Result<Type, JobError> {
        type_operation_utils::obj_test_proto(cx, &reason_inner, &t)
    };
    map_on_resolved_type(cx, reason, force_post_component, t, f)
}

pub fn get_prop<'a>(
    cx: &mut Context<'a>,
    use_op: UseOp,
    reason: Reason,
    op_reason: Option<Reason>,
    name: Name,
    l: Type,
    strictness_kind: TypeStrictnessKind,
    force_post_component: bool,
) -> Type {
    let op_reason = op_reason.unwrap_or_else(|| reason.dupe());
    let op_reason_inner = op_reason.dupe();
    let f = move |cx: &mut Context<'_>, l: Type| -> Result<Type, JobError> {
        let collector = TypeCollector::create();
        let data = GetPropTData {
            use_op,
            reason: op_reason_inner.dupe(),
            id: None,
            from_annot: false,
            skip_optional: false,
            propref: Box::new(PropRef::Named {
                reason,
                name,
                from_indexed_access: false,
            }),
            tout: collector.dupe(),
            hint: hint_unavailable(),
            strictness_kind,
        };
        flow_js::get_prop_non_speculating(cx, (&l, &data))?;
        tvar_resolver::try_merge_types_for_resolve(cx, &op_reason_inner, collector.collect_to_vec())
    };
    map_on_resolved_type(cx, op_reason, force_post_component, l, f)
}

pub fn qualify_type<'a>(
    cx: &mut Context<'a>,
    use_op: UseOp,
    reason: Reason,
    op_reason: Reason,
    prop_name: Name,
    l: Type,
    meaning: QualifiedMeaning,
    strictness_kind: TypeStrictnessKind,
    force_post_component: bool,
) -> Type {
    let op_reason_inner = op_reason.dupe();
    flow_typing_tvar::mk_fully_resolved_lazy(
        cx,
        op_reason,
        force_post_component,
        move |cx: &mut Context<'_>| {
            cx.run_in_signature_tvar_env(|cx| {
                let collector = TypeCollector::create();
                for t in flow_js_utils::flow_js_result_to_job_error(
                    FlowJs::possible_concrete_types_for_imports_exports(cx, &op_reason_inner, &l),
                )? {
                    if !force_post_component
                        && !(matches!(t.deref(), TypeInner::NamespaceT(_))
                            && meaning != QualifiedMeaning::Typeof)
                    {
                        flow_js_utils::invalid_cyclic_type_validation::validate_type(cx, &t, true)?;
                    }
                    let obj_t = if let TypeInner::NamespaceT(ns) = t.deref() {
                        let type_export = match (
                            flow_js_utils::namespace_member(cx, ns, &prop_name, meaning),
                            meaning,
                        ) {
                            (
                                flow_js_utils::NamespaceMember::TypeExport(prop),
                                QualifiedMeaning::Type | QualifiedMeaning::Alias,
                            ) => Some(prop),
                            // `typeof` reads a type export only if it is a value.
                            (
                                flow_js_utils::NamespaceMember::TypeExport(prop),
                                QualifiedMeaning::Typeof,
                            ) => {
                                let is_type_only = flow_js_utils::flow_js_result_to_job_error(
                                    FlowJs::possible_concrete_types_for_imports_exports(
                                        cx,
                                        &op_reason_inner,
                                        &prop,
                                    ),
                                )?
                                .iter()
                                .any(|t| flow_js_utils::is_type_only_export(cx, t));
                                (!is_type_only).then_some(prop)
                            }
                            (flow_js_utils::NamespaceMember::TypeOnlyValue(prop), _) => Some(prop),
                            (flow_js_utils::NamespaceMember::ValueExport, _) => None,
                        };
                        if let Some(prop) = type_export {
                            collector.add(prop);
                            continue;
                        }
                        match meaning {
                            QualifiedMeaning::Type => ns.values_type.dupe(),
                            // The value export is read through the namespace, as an export.
                            QualifiedMeaning::Typeof | QualifiedMeaning::Alias => t.dupe(),
                        }
                    } else {
                        t
                    };
                    let data = GetPropTData {
                        use_op: use_op.dupe(),
                        reason: op_reason_inner.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: Box::new(PropRef::Named {
                            reason: reason.dupe(),
                            name: prop_name.dupe(),
                            from_indexed_access: false,
                        }),
                        tout: collector.dupe(),
                        hint: hint_unavailable(),
                        strictness_kind,
                    };
                    flow_js::get_prop_non_speculating(cx, (&obj_t, &data))?;
                }
                let result = tvar_resolver::try_merge_types_for_resolve(
                    cx,
                    &op_reason_inner,
                    collector.collect_to_vec(),
                )?;
                flow_js_utils::unwrap_fully_resolved_open_t(cx, &result, !force_post_component)
            })
        },
    )
}

pub fn mk_instance<'a>(
    cx: &mut Context<'a>,
    instance_reason: Reason,
    l: Type,
    type_t_kind: Option<TypeTKind>,
    use_desc: Option<bool>,
    strictness_kind: TypeStrictnessKind,
    force_post_component: bool,
) -> Type {
    let type_t_kind = type_t_kind.unwrap_or(TypeTKind::InstanceKind);
    let use_desc = use_desc.unwrap_or(false);
    let instance_reason_clone = instance_reason.dupe();
    let f = move |cx: &mut Context<'_>, t: Type| -> Result<Type, JobError> {
        let concrete = flow_js_utils::flow_js_result_to_job_error(
            FlowJs::singleton_concrete_type_for_inspection(cx, &instance_reason_clone, &t),
        )?;
        match concrete.deref() {
            TypeInner::DefT(_, def_t)
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams: ids,
                        t_out,
                        ..
                    }),
                ) = def_t.deref()
                    && !matches!(
                        t_out.deref(),
                        TypeInner::DefT(
                            _,
                            deref!(DefTInner::TypeT(TypeTKind::ImportTypeofKind, _))
                        )
                    )
                    && !(type_t_kind == TypeTKind::RenderTypeKind
                        && matches!(
                            t_out.deref(),
                            TypeInner::DefT(_, deref!(DefTInner::ReactAbstractComponentT(_)))
                        ))
                    && !ids.is_empty()
                    && ids.iter().all(|tp| tp.default.is_some()) =>
            {
                // Treat missing type args the same as empty type args (Foo = Foo<>) when all
                // parameters have defaults. Route through `value_to_type_reference`, which
                // applies them. Otherwise, fall through to EMissingTypeArgs.
                let collector = TypeCollector::create();
                flow_js::value_to_type_reference_non_speculating(
                    cx,
                    unknown_use(),
                    &instance_reason_clone,
                    type_t_kind,
                    strictness_kind,
                    &concrete,
                    &collector,
                )?;
                tvar_resolver::try_merge_types_for_resolve(
                    cx,
                    &instance_reason_clone,
                    collector.collect_to_vec(),
                )
            }
            _ => {
                let t = flow_js_utils::flow_js_result_to_job_error(
                    value_to_type_reference_transform::run_on_concrete_type(
                        cx,
                        unknown_use(),
                        &instance_reason_clone,
                        type_t_kind,
                        strictness_kind,
                        concrete,
                    ),
                )?;
                Ok(t)
            }
        }
    };
    let _ = use_desc;
    map_on_resolved_type(cx, instance_reason, force_post_component, l, f)
}
