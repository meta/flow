/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::reason::mk_reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_errors::error_message::ENotAReactComponentData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::intermediate_error_types::ExpectedModulePurpose;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::callee_recorder;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ComponentKind;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::FieldData;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::HasOwnPropTData;
use flow_typing_type::type_::LookupAction;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::LookupKind;
use flow_typing_type::type_::LookupPropsForSubtypingData;
use flow_typing_type::type_::LookupTData;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::MethodCallType;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::PlaceholderTData;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::ReactAbstractComponentTData;
use flow_typing_type::type_::ReactEffectType;
use flow_typing_type::type_::RendersVariant;
use flow_typing_type::type_::SpecializedCallee;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnifyCause;
use flow_typing_type::type_::UnsoundnessKind;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::UseT;
use flow_typing_type::type_::UseTInner;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::VirtualRootUseOp;
use flow_typing_type::type_::VirtualUseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::drop_generic;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::object;
use flow_typing_type::type_::object::ObjectToolReactConfigData;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::react;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::unsoundness;
use flow_typing_type::type_util;
use flow_typing_type::type_util::mk_named_prop;

use crate::flow_js::FlowJs;
use crate::implicit_instantiation::generalize_singletons;
use crate::natural_inference::has_ast_syntactic_hint;
use crate::renders_kit;
use crate::subtyping_kit;
use crate::tvar_resolver;

pub fn err_incompatible<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    component: &Type,
    reason: &Reason,
) -> Result<(), FlowJsException> {
    let err = ErrorMessage::ENotAReactComponent(Box::new(ENotAReactComponentData {
        component: flow_js_utils::type_reference_with_reason_for_error(component, reason.dupe()),
        use_op,
    }));
    flow_js_utils::add_output_with_env(cx, env, err)
}

pub fn component_class<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    props: &Type,
) -> Result<Type, FlowJsException> {
    let state = unsoundness::why(UnsoundnessKind::ReactComponentState, reason.dupe());
    Ok(Type::new(TypeInner::DefT(
        reason.dupe(),
        DefT::new(DefTInner::ClassT(
            FlowJs::get_builtin_react_typeapp_with_env(
                cx,
                env,
                reason,
                None,
                ExpectedModulePurpose::ReactModuleForReactClassComponent,
                vec![props.dupe(), state],
            )?,
        )),
    )))
}

/// Applies an annotation operation, such as `I['props']`, under the id of the operation on the
/// same type, so that the config of a class is the same type each time.
fn eval_annot_op<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    type_: Type,
    destructor: Destructor,
) -> Result<Type, FlowJsException> {
    let defer_use_t = TypeDestructorT::new(TypeDestructorTInner(
        unknown_use(),
        reason.dupe(),
        Rc::new(destructor.clone()),
    ));
    let id = match flow_cache::eval::id(cx, type_.dupe(), defer_use_t).deref() {
        TypeInner::EvalT { id, .. } => id.dupe(),
        _ => eval::Id::generate_id(),
    };
    FlowJs::mk_type_destructor_with_env(
        cx,
        env,
        trace,
        unknown_use(),
        reason,
        &type_,
        &destructor,
        id,
    )
}

fn get_intrinsic_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    component: &Type,
) -> Result<Type, FlowJsException> {
    let reason = type_util::reason_of_t(component);
    let intrinsics_reason = mk_reason(
        VirtualReasonDesc::RType("React.JSX.IntrinsicElements".into()),
        reason.loc().dupe(),
    );
    let intrinsics = FlowJs::get_builtin_type_with_env(
        cx,
        env,
        None,
        &intrinsics_reason,
        None,
        "React$JSXIntrinsicElements",
    )?;
    let use_op = VirtualUseOp::Op(Arc::new(VirtualRootUseOp::ReactGetIntrinsic {
        literal: if let TypeInner::DefT(_, def_t) = component.deref()
            && let DefTInner::SingletonStrT { value: name, .. } = def_t.deref()
        {
            flow_typing_type::type_::ValueReference::Reason(
                reason
                    .dupe()
                    .replace_desc(VirtualReasonDesc::RIdentifier(name.dupe())),
            )
        } else {
            flow_typing_type::type_::ValueReference::Type(Box::new(
                flow_typing_type::type_::ValueTypeReferenceData {
                    loc: reason.loc().dupe(),
                    type_desc: flow_js_utils::type_or_type_desc_for_error(component),
                },
            ))
        },
    }));
    if let TypeInner::DefT(_, def_t) = component.deref()
        && let DefTInner::StrGeneralT(_) = def_t.deref()
    {
        FlowJs::rec_flow_with_env(
            cx,
            env,
            trace,
            &intrinsics,
            &UseT::new(UseTInner::HasOwnPropT(Box::new(HasOwnPropTData {
                use_op: use_op.dupe(),
                reason: reason.dupe(),
                type_: component.dupe(),
            }))),
        )?;
    }
    FlowJs::mk_type_destructor_with_env(
        cx,
        env,
        trace,
        use_op,
        reason,
        &intrinsics,
        &Destructor::ElementType {
            index_type: component.dupe(),
        },
        eval::Id::generate_id(),
    )
}

pub fn subtype_class_component_render<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    class_component_instance: &Type,
    reason_op: &Reason,
    upper_render: &Type,
) -> Result<(), FlowJsException> {
    let name = FlowSmolStr::new_inline("render");
    let reason_prop = reason_op.dupe().replace_desc(None);
    let propref = mk_named_prop(reason_prop, false, Name::new(name));
    let collector = TypeCollector::create();
    let action = MethodAction::CallM(Box::new(CallMData {
        methodcalltype: MethodCallType {
            meth_generic_this: None,
            meth_targs: None,
            meth_args_tlist: vec![].into(),
            meth_tout: collector.dupe(),
            meth_strict_arity: true,
        },
        return_hint: hint_unavailable(),
        specialized_callee: None,
    }));
    // Call the `render` method.
    FlowJs::rec_flow_with_env(
        cx,
        env,
        trace,
        class_component_instance,
        &UseT::new(UseTInner::MethodT(Box::new(MethodTData {
            use_op: unknown_use(),
            reason: reason_op.dupe(),
            prop_reason: reason_op.dupe(),
            propref: Box::new(propref),
            method_action: Box::new(action),
        }))),
    )?;
    let render_t = tvar_resolver::mk_fully_resolved_of_collector(cx, reason_op.dupe(), &collector);
    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &render_t, upper_render)
}

// Lookup the defaultProps of a component and flow with upper depending
// on the given polarity.
fn lookup_defaults<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    component: &Type,
    reason_op: &Reason,
    upper: &Type,
    pole: Polarity,
) -> Result<(), FlowJsException> {
    let name = Name::new("defaultProps");
    let reason_missing = type_util::reason_of_t(component).dupe().replace_desc(None);
    let reason_prop = reason_op
        .dupe()
        .replace_desc(VirtualReasonDesc::RProperty(Some(name.dupe())));
    let lookup_kind = LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
        Some((
            flow_typing_type::type_::void::make(reason_missing),
            LookupDefaultResult::Unify(upper.dupe()),
        )),
        None,
    )));
    let propref = mk_named_prop(reason_prop, false, name);
    let action = LookupAction::LookupPropForTvarPopulation {
        tout: upper.dupe(),
        polarity: pole,
    };
    // Lookup the `defaultProps` property.
    FlowJs::rec_flow_with_env(
        cx,
        env,
        trace,
        component,
        &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
            reason: reason_op.dupe(),
            lookup_kind: Box::new(lookup_kind),
            indexer_fallback: None,
            try_ts_on_failure: vec![].into(),
            propref: Box::new(propref),
            lookup_action: Box::new(action),
            method_accessible: true,
            ids: Some(properties::Set::new()),
            chain: Chain::new(),
            ignore_dicts: false,
        }))),
    )?;
    Ok(())
}

// Get a type for the default props of a component. If a component has no
// default props then either the type will be Some {||} or we will
// return None.
fn get_defaults<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    component: &Type,
    reason_op: &Reason,
) -> Result<Option<Type>, FlowJsException> {
    let component_non_generic = drop_generic(component.dupe());
    let TypeInner::DefT(_, def_t) = component_non_generic.deref() else {
        // Everything else will not have default props we should diff out.
        return Ok(None);
    };
    let DefTInner::ClassT(_) = def_t.deref() else {
        // Everything else will not have default props we should diff out.
        return Ok(None);
    };
    let tvar = flow_typing_tvar::mk(cx, reason_op.dupe());
    lookup_defaults(
        cx,
        env,
        trace,
        component,
        reason_op,
        &tvar,
        Polarity::Positive,
    )?;
    tvar_resolver::resolve(cx, tvar_resolver::default_no_lowers, true, &tvar);
    Ok(Some(tvar))
}

fn add_optional_ref_prop_to_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    props: &Type,
    reason_op: &Reason,
    instance: &Type,
    tout: Type,
) -> Result<(), FlowJsException> {
    let ref_setter_type = FlowJs::get_builtin_react_typeapp_with_env(
        cx,
        env,
        reason_op,
        None,
        ExpectedModulePurpose::ReactModuleForReactRefSetterType,
        vec![instance.dupe()],
    )?;
    let collector = TypeCollector::create();
    FlowJs::rec_flow_with_env(
        cx,
        env,
        trace,
        props,
        &UseT::new(UseTInner::ObjKitT(
            unknown_use(),
            reason_op.dupe(),
            Box::new(object::ResolveTool::Resolve(object::Resolve::Next)),
            Box::new(object::Tool::ReactConfig(Box::new(
                ObjectToolReactConfigData {
                    state: object::react_config::State::Config {
                        component_default_props: None,
                    },
                    ref_manipulation: object::react_config::RefManipulation::AddRef(
                        ref_setter_type,
                    ),
                    literal: false,
                },
            ))),
            collector.dupe(),
        )),
    )?;
    collector
        .collect_to_vec()
        .iter()
        .try_for_each(|t| FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), t, &tout))
}

// The props of a function component: the first argument it receives, which is
// its first param or the first element of its rest param, and whether that
// param is optional. A function that takes no arguments takes an exact empty
// object.
fn function_component_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    ft: &FunType,
) -> Result<(Type, bool), FlowJsException> {
    let (params, rest_param) =
        subtyping_kit::subtyping_params(cx, &ft.params, ft.rest_param.as_ref(), |cx, t| {
            FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                env,
                type_util::reason_of_t(t),
                t,
            )
        })?;
    match (params.first(), rest_param) {
        (Some(param), _) => Ok((param.t.dupe(), param.optional)),
        (None, Some(FunRestParam(_, _, rest_t))) => {
            let t =
                subtyping_kit::rest_type_at_position(cx, env, trace, &unknown_use(), &rest_t, 0)?;
            Ok((t, false))
        }
        (None, None) => {
            let t = obj_type::mk(
                ObjKind::Exact,
                cx,
                reason.dupe(),
                ObjLiteral::of_literal(ft.literal),
            );
            Ok((t, false))
        }
    }
}

fn props_to_tout<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    component: &Type,
    use_op: &UseOp,
    reason_op: &Reason,
    tout: Type,
) -> Result<(), FlowJsException> {
    let dropped = drop_generic(component.dupe());
    match dropped.deref() {
        TypeInner::DefT(r, def_t) => match def_t.deref() {
            // Class components or legacy components.
            DefTInner::ClassT(i) => {
                // type Props = I['props'];
                let props = eval_annot_op(
                    cx,
                    env,
                    trace,
                    reason_op,
                    i.dupe(),
                    Destructor::PropertyType {
                        name: Name::new("props"),
                    },
                )?;
                let class = component_class(cx, env, r, &props)?;
                FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), component, &class)?;
                add_optional_ref_prop_to_props(cx, env, trace, &props, reason_op, i, tout.dupe())?;
                Ok(())
            }
            //  Functional components.
            DefTInner::FunT(_, fun_t) => {
                match fun_t.deref() {
                    ft if match &ft.type_guard {
                        None => true,
                        Some(tg) => tg.inferred,
                    } && matches!(
                        ft.effect_,
                        ReactEffectType::ArbitraryEffect | ReactEffectType::AnyEffect
                    ) =>
                    {
                        // Contravariance
                        let (t, optional) = function_component_props(cx, env, trace, r, ft)?;
                        let t = type_util::slot_value_t(&t, optional);
                        FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), &t, &tout)?;
                    }
                    _ => {
                        err_incompatible(cx, env, unknown_use(), component, r)?;
                        FlowJs::rec_flow_t_with_env(
                            cx,
                            env,
                            trace,
                            unknown_use(),
                            &any_t::error(reason_op.dupe()),
                            &tout,
                        )?;
                    }
                }
                Ok(())
            }
            // Functional components represented by a callable object or interface.
            def if let Some(id) = def.callable_object_signature() => {
                let call_t = cx.find_call(id);
                if let TypeInner::DefT(_, inner_def_t) = call_t.deref()
                    && let DefTInner::FunT(_, ft) = inner_def_t.deref()
                    && match &ft.type_guard {
                        None => true,
                        Some(tg) => tg.inferred,
                    }
                {
                    // Keep the object's reason for better error reporting
                    let modified = type_util::mod_reason_of_t(&|_| r.dupe(), &call_t);
                    props_to_tout(cx, env, trace, &modified, use_op, reason_op, tout)?;
                } else {
                    err_incompatible(cx, env, unknown_use(), component, r)?;
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        unknown_use(),
                        &any_t::error(reason_op.dupe()),
                        &tout,
                    )?;
                }
                Ok(())
            }
            // Special case for intrinsic components.
            DefTInner::SingletonStrT { .. } | DefTInner::StrGeneralT(_) => {
                let props = get_intrinsic_props(cx, env, trace, component)?;
                FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), &props, &tout)
            }
            DefTInner::ReactAbstractComponentT(
                deref!(ReactAbstractComponentTData { config, .. }),
            ) => {
                let collector = TypeCollector::create();
                FlowJs::rec_flow_with_env(
                    cx,
                    env,
                    trace,
                    config,
                    &UseT::new(UseTInner::ConvertEmptyPropsToMixedT(
                        r.loc().dupe(),
                        collector.dupe(),
                    )),
                )?;
                for t in collector.collect_to_vec() {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), &t, &tout)?;
                }
                Ok(())
            }
            // ...otherwise, error.
            _ => {
                err_incompatible(
                    cx,
                    env,
                    use_op.dupe(),
                    component,
                    type_util::reason_of_t(component),
                )?;
                FlowJs::rec_flow_t_with_env(
                    cx,
                    env,
                    trace,
                    unknown_use(),
                    &any_t::error(reason_op.dupe()),
                    &tout,
                )?;
                Ok(())
            }
        },
        TypeInner::TemplateLiteralT { .. } => {
            let props = get_intrinsic_props(cx, env, trace, component)?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), &props, &tout)
        }
        // Any and any specializations
        TypeInner::AnyT(reason, _)
        | TypeInner::PlaceholderT(deref!(PlaceholderTData { reason, .. })) => {
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                unknown_use(),
                &flow_js_utils::any_result(&dropped, reason.dupe()),
                &tout,
            )?;
            Ok(())
        }
        _ => {
            // ...otherwise, error.
            err_incompatible(
                cx,
                env,
                use_op.dupe(),
                component,
                type_util::reason_of_t(component),
            )?;
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                unknown_use(),
                &any_t::error(reason_op.dupe()),
                &tout,
            )?;
            Ok(())
        }
    }
}

// Creates the type that we expect for a React config. For class components,
// the default props are merged in with `React.ReactManagedAttributes`. The
// config does not include types for `key` or `ref`.
//
// There is some duplication between the logic used here to get a config type
// and ObjKitT(ReactConfig). In create_element, we want to produce a props
// object from the config object and the defaultProps object. This way we can
// add a lower bound to components who have a type variable for props. e.g.
//
//     const MyComponent = props => null;
//     <MyComponent foo={42} />;
//
// Here, MyComponent has no annotation for props so Flow must infer a type.
// However, get_config must produce a valid type from only the component type.
//
// This approach may stall if props never gets a lower bound. Using the result
// of get_config as an upper bound won't give props a lower bound. However,
// the places in which this approach stalls are the same places as other type
// destructor annotations. Like object spread, $Diff, and $Rest.
pub fn get_config<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    component: &Type,
    use_op: UseOp,
    reason_op: &Reason,
    pole: Polarity,
    tout: &Type,
) -> Result<(), FlowJsException> {
    let dropped = drop_generic(component.dupe());
    if let TypeInner::DefT(_, def_t) = dropped.deref()
        && let DefTInner::ReactAbstractComponentT(
            deref!(ReactAbstractComponentTData { config, .. }),
        ) = def_t.deref()
    {
        let use_op = VirtualUseOp::Frame(
            Arc::new(VirtualFrameUseOp::ReactGetConfig { polarity: pole }),
            Arc::new(use_op),
        );
        match pole {
            Polarity::Positive => {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, config, tout)?;
            }
            Polarity::Negative => {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, tout, config)?;
            }
            Polarity::Neutral => {
                FlowJs::rec_unify_with_env(
                    cx,
                    env,
                    trace,
                    use_op,
                    UnifyCause::Uncategorized,
                    None,
                    tout,
                    config,
                )?;
            }
        }
        return Ok(());
    }
    let reason_component = type_util::reason_of_t(component);
    if let TypeInner::DefT(reason_class, def_t) = dropped.deref()
        && let DefTInner::ClassT(instance) = def_t.deref()
    {
        let reason_props = reason_component.dupe().replace_desc(None);
        let eval = |cx: &mut Context<'cx>, type_: Type, destructor: Destructor| {
            eval_annot_op(cx, env, trace, &reason_props, type_, destructor)
        };
        // type Props = I['props'];
        let props = eval(
            cx,
            instance.dupe(),
            Destructor::PropertyType {
                name: Name::new("props"),
            },
        )?;
        // The class must be a React class component.
        let class = component_class(cx, env, reason_class, &props)?;
        FlowJs::rec_flow_t_with_env(cx, env, trace, unknown_use(), component, &class)?;
        // Same fields as {...Props, ref?: Ref}, with exactness inherited from Props.
        let props = {
            // The inline object annotation {ref?: Ref}.
            let ref_slice = {
                // type Ref = React.RefSetter<I>;
                let ref_setter = FlowJs::get_builtin_react_typeapp_with_env(
                    cx,
                    env,
                    reason_op,
                    None,
                    ExpectedModulePurpose::ReactModuleForReactRefSetterType,
                    vec![instance.dupe()],
                )?;
                // The property annotation ref?: Ref.
                let ref_prop = Property::new(PropertyInner::Field(Box::new(FieldData {
                    preferred_def_locs: None,
                    key_loc: None,
                    type_: ref_setter,
                    polarity: Polarity::Neutral,
                    optional: true,
                })));
                object::spread::OperandSlice::new(object::spread::OperandSliceInner {
                    reason: reason_props.dupe(),
                    prop_map: [(Name::new("ref"), ref_prop)].into_iter().collect(),
                    generics: flow_typing_generics::spread_empty(),
                    dicts: Rc::from([]),
                    reachable_targs: Rc::from([]),
                })
            };
            let strictness_kind = cx.type_strictness_kind();
            eval(
                cx,
                props,
                Destructor::SpreadType(Box::new(DestructorSpreadTypeData(
                    object::spread::Target::Value {
                        make_seal: object::spread::SealType::Sealed,
                        strictness_kind,
                        literal: ObjLiteral::NonLiteral,
                    },
                    Default::default(),
                    Some(ref_slice),
                ))),
            )?
        };
        let config = FlowJs::get_builtin_react_typeapp_with_env(
            cx,
            env,
            // References to the config point at the class, not into the libdef.
            &reason_op.dupe().annotate(reason_component.def_loc().dupe()),
            None,
            ExpectedModulePurpose::ReactModuleForReactManagedAttributesType,
            vec![component.dupe(), props],
        )?;
        let use_op = VirtualUseOp::Frame(
            Arc::new(VirtualFrameUseOp::ReactGetConfig { polarity: pole }),
            Arc::new(use_op),
        );
        match pole {
            Polarity::Positive => {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &config, tout)?;
            }
            Polarity::Negative => {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, tout, &config)?;
            }
            Polarity::Neutral => {
                FlowJs::rec_unify_with_env(
                    cx,
                    env,
                    trace,
                    use_op,
                    UnifyCause::Uncategorized,
                    None,
                    tout,
                    &config,
                )?;
            }
        }
        return Ok(());
    }
    let props = {
        let reason = reason_component.dupe().replace_desc(None);
        let use_op_clone = use_op.dupe();
        tvar_resolver::mk_tvar_and_fully_resolve_where(cx, reason.dupe(), |cx, tout_t| {
            props_to_tout(
                cx,
                env,
                trace,
                component,
                &use_op_clone,
                &reason,
                tout_t.dupe(),
            )
        })?
    };
    FlowJs::rec_flow_with_env(
        cx,
        env,
        trace,
        &props,
        &UseT::new(UseTInner::UseT(use_op, tout.dupe())),
    )?;
    Ok(())
}

pub fn run<'cx>(
    cx: &mut Context<'cx>,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    l: &Type,
    u: &react::Tool<Cx>,
) -> Result<(), FlowJsException> {
    run_with_env(cx, &FlowJsEnv::entry(), trace, use_op, reason_op, l, u)
}

pub(super) fn run_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    l: &Type,
    u: &react::Tool<Cx>,
) -> Result<(), FlowJsException> {
    // The props type of a component, which the config of an element must be a subtype of: any
    // when the component is any or invalid.
    fn props_of_component<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        reason_op: &Reason,
        l: &Type,
    ) -> Result<Type, FlowJsException> {
        let component = l;
        let dropped = drop_generic(component.dupe());
        let intrinsic_to_props = |cx: &mut Context<'cx>, component: &Type| {
            // type Config = Readonly<React$JSXIntrinsicElements[T]>, where T is the intrinsic tag
            // type, e.g. 'div'. Anchor errors for the synthesized annotation to T's source location.
            let reason_props = type_util::reason_of_t(component).dupe().replace_desc(None);
            let props = get_intrinsic_props(cx, env, trace, component)?;
            let props = FlowJs::mk_type_destructor_with_env(
                cx,
                env,
                trace,
                unknown_use(),
                &reason_props,
                &props,
                &Destructor::ReadOnlyType,
                eval::Id::generate_id(),
            )?;
            Ok(props)
        };
        match dropped.deref() {
            TypeInner::DefT(r, def_t) => match &**def_t {
                // Class components or legacy components.
                DefTInner::ClassT(_) => {
                    let c = &dropped;
                    let props = Type::new(TypeInner::EvalT {
                        type_: c.dupe(),
                        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                            unknown_use(),
                            reason_op.dupe(),
                            Rc::new(Destructor::ReactElementConfigType),
                        )),
                        id: eval::Id::generate_id(),
                    });
                    Ok(props)
                }
                // Stateless functional components.
                DefTInner::FunT(_, fun_t) => {
                    match fun_t.deref() {
                        ft if matches!(
                            ft.effect_,
                            ReactEffectType::ArbitraryEffect | ReactEffectType::AnyEffect
                        ) =>
                        {
                            // Contravariance
                            let (t, optional) = function_component_props(cx, env, trace, r, ft)?;
                            if !env.in_implicit_instantiation() {
                                let react_node = FlowJs::get_builtin_react_type_with_env(
                                    cx,
                                    env,
                                    None,
                                    reason_op,
                                    None,
                                    ExpectedModulePurpose::ReactModuleForReactNodeType,
                                )?;
                                FlowJs::rec_flow_t_with_env(
                                    cx,
                                    env,
                                    trace,
                                    unknown_use(),
                                    &ft.return_t,
                                    &react_node,
                                )?;
                            }
                            Ok(type_util::slot_value_t(&t, optional))
                        }
                        _ => {
                            err_incompatible(cx, env, unknown_use(), component, r)?;
                            let any = any_t::error(reason_op.dupe());
                            Ok(any)
                        }
                    }
                }
                // Functional components represented by a callable object or interface.
                def if let Some(id) = def.callable_object_signature() => {
                    let call_t = cx.find_call(id);
                    if let TypeInner::DefT(_, inner_def_t) = call_t.deref()
                        && let DefTInner::FunT(_, ft) = inner_def_t.deref()
                        && match &ft.type_guard {
                            None => true,
                            Some(tg) => tg.inferred,
                        }
                    {
                        // Keep the object's reason for better error reporting
                        let modified = type_util::mod_reason_of_t(&|_| r.dupe(), &call_t);
                        return props_of_component(cx, env, trace, use_op, reason_op, &modified);
                    }
                    err_incompatible(cx, env, unknown_use(), component, r)?;
                    let any = any_t::error(reason_op.dupe());
                    Ok(any)
                }
                // Abstract components.
                DefTInner::ReactAbstractComponentT(_) => {
                    let mixed = mixed_t::why(r.dupe());
                    Ok(mixed)
                }
                // Intrinsic components.
                DefTInner::SingletonStrT { .. } | DefTInner::StrGeneralT(_) => {
                    intrinsic_to_props(cx, &dropped)
                }
                // ...otherwise, error.
                _ => {
                    let reason = type_util::reason_of_t(component);
                    err_incompatible(cx, env, use_op.dupe(), component, reason)?;
                    let any = any_t::error(reason.dupe());
                    Ok(any)
                }
            },
            TypeInner::TemplateLiteralT { .. } => intrinsic_to_props(cx, &dropped),
            TypeInner::AnyT(reason, _)
            | TypeInner::PlaceholderT(deref!(PlaceholderTData { reason, .. })) => {
                let any = flow_js_utils::any_result(&dropped, reason.dupe());
                Ok(any)
            }
            // ...otherwise, error.
            _ => {
                let reason = type_util::reason_of_t(component);
                err_incompatible(cx, env, use_op.dupe(), component, reason)?;
                let any = any_t::error(reason.dupe());
                Ok(any)
            }
        }
    }

    fn config_check<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        l: &Type,
        jsx_props: &Type,
    ) -> Result<Type, FlowJsException> {
        let dropped = drop_generic(l.dupe());
        let (component_props, component_default_props, component_config) =
            if let TypeInner::DefT(_, def_t) = dropped.deref()
                && let DefTInner::ReactAbstractComponentT(
                    deref!(ReactAbstractComponentTData { config, .. }),
                ) = def_t.deref()
            {
                (config.dupe(), None, config.dupe())
            } else {
                let props = props_of_component(cx, env, trace, &use_op, reason_op, l)?;
                // For class components and function components we want to lookup the
                // static default props property so that we may add it to our config input.
                let defaults = get_defaults(cx, env, trace, l, reason_op)?;
                (props.dupe(), defaults, props)
            };
        let ref_manipulation = object::react_config::RefManipulation::KeepRef;

        // Use object spread to add children to config (if we have children)
        // and remove key and ref since we already checked key and ref. Finally in
        // this block we will flow the final config to our props type.
        //
        // NOTE: We don't eagerly run this check so that create_element can constrain the
        // ref and key pseudoprops before we run the config check.

        let reason = type_util::reason_of_t(jsx_props)
            .dupe()
            .replace_desc_new(None);
        let use_op = VirtualUseOp::Frame(
            Arc::new(VirtualFrameUseOp::ReactConfigCheck),
            Arc::new(use_op),
        );
        // Create the final config object using the ReactConfig object kit tool
        // and flow it to our type for props.
        //
        // We wrap our use_op in a ReactConfigCheck frame to increment the
        // speculation error message score. Usually we will already have a
        // ReactCreateElementCall use_op, but we want errors after this point to
        // win when picking the best errors speculation discovered.
        let collector = TypeCollector::create();
        FlowJs::rec_flow_with_env(
            cx,
            env,
            trace,
            jsx_props,
            &UseT::new(UseTInner::ObjKitT(
                use_op.dupe(),
                reason,
                Box::new(object::ResolveTool::Resolve(object::Resolve::Next)),
                Box::new(object::Tool::ReactConfig(Box::new(
                    ObjectToolReactConfigData {
                        state: object::react_config::State::Config {
                            component_default_props,
                        },
                        ref_manipulation,
                        literal: true,
                    },
                ))),
                collector.dupe(),
            )),
        )?;
        for t in collector.collect_to_vec() {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &t, &component_props)?;
        }
        Ok(component_config)
    }

    fn create_element<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        original_use_op: UseOp,
        reason_op: &Reason,
        l: &Type,
        component: &Type,
        jsx_props: &Type,
        inferred_targs: &Option<Rc<[(Type, flow_common::subst_name::SubstName)]>>,
        specialized_component: &Option<SpecializedCallee>,
        specialized_props: &Option<SpecializedCallee>,
        tout: &TypeCollector,
    ) -> Result<(), FlowJsException> {
        // Why do we try to remove the OpaqueTypeUpperBound frame here?
        // The frame will be added when we unwrap the opaque type bound of `React$CreateElement`.
        // The error printing logic will unconditionally use the reason of `React$CreateElement`
        // tracked here to replace the actual lower bound.
        // TODO: generate reasons in a more principled way everywhere, so we don't need this hack.
        fn unwrap(use_op: UseOp) -> UseOp {
            match use_op {
                VirtualUseOp::Frame(f, inner)
                    if matches!(&*f, VirtualFrameUseOp::OpaqueTypeUpperBound { .. }) =>
                {
                    unwrap((*inner).dupe())
                }
                VirtualUseOp::Frame(f, inner) => {
                    VirtualUseOp::Frame(f, Arc::new(unwrap((*inner).dupe())))
                }
                VirtualUseOp::Op(_) => use_op,
            }
        }
        let use_op = unwrap(original_use_op);
        let component_config =
            config_check(cx, env, trace, use_op.dupe(), reason_op, l, jsx_props)?;
        callee_recorder::add_callee(
            env,
            callee_recorder::Kind::Tast,
            component_config,
            specialized_props.as_ref(),
        );

        // If our jsx props is void or null then we want to replace it with an
        // empty object.
        //
        // NOTE: We only need the normalized config to look up the key
        // and ref.
        let normalized_jsx_props = {
            let use_op_clone = use_op.dupe();
            tvar_resolver::collect_and_fully_resolve_where(
                cx,
                type_util::reason_of_t(jsx_props).dupe(),
                |cx, normalized_config| {
                    let reason = type_util::reason_of_t(jsx_props).dupe();
                    FlowJs::rec_flow_with_env(
                        cx,
                        env,
                        trace,
                        jsx_props,
                        &UseT::new(UseTInner::ObjKitT(
                            use_op_clone.dupe(),
                            reason,
                            Box::new(object::ResolveTool::Resolve(object::Resolve::Next)),
                            Box::new(object::Tool::ObjectRep),
                            normalized_config.dupe(),
                        )),
                    )
                },
            )?
        };

        // Check the type of React keys in the config input.
        //
        // NOTE: We are intentionally being unsound here. If config is inexact
        // and we can't find a key prop in config then the sound thing to do
        // would be to assume that the type of key is mixed. Instead we are unsound
        // and don't check a type for key. Otherwise we would cause a lot of issues
        // in existing React code.
        {
            let reason_key = type_util::reason_of_t(&normalized_jsx_props)
                .dupe()
                .replace_desc(None);
            // Create the key type.
            let key_t = type_util::maybe(FlowJs::get_builtin_type_with_env(
                cx,
                env,
                None,
                &reason_key,
                None,
                "React$Key",
            )?);
            let lookup_kind =
                LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(None, None)));
            let prop_name = Name::new("key");
            let propref = mk_named_prop(reason_key.dupe(), false, prop_name.dupe());
            let key_prop = flow_typing_type::type_::Property::new(
                flow_typing_type::type_::PropertyInner::Field(Box::new(
                    flow_typing_type::type_::FieldData {
                        preferred_def_locs: None,
                        key_loc: None,
                        type_: key_t.dupe(),
                        polarity: Polarity::Positive,
                        optional: true,
                    },
                )),
            );
            let action =
                LookupAction::LookupPropsForSubtyping(Box::new(LookupPropsForSubtypingData {
                    use_op: use_op.dupe(),
                    props: Rc::from([(propref.clone(), key_prop)]),
                    strictness_kind: TypeStrictnessKind::Flow,
                    lower: normalized_jsx_props.dupe(),
                    upper: type_util::slot_value_t(&key_t, true),
                }));
            FlowJs::rec_flow_with_env(
                cx,
                env,
                trace,
                &normalized_jsx_props,
                &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                    reason: reason_key,
                    lookup_kind: Box::new(lookup_kind),
                    indexer_fallback: None,
                    try_ts_on_failure: vec![].into(),
                    propref: Box::new(propref),
                    lookup_action: Box::new(action),
                    method_accessible: true,
                    ids: Some(properties::Set::new()),
                    chain: Chain::new(),
                    ignore_dicts: false,
                }))),
            )?;
        }

        let annot_loc = reason_op.loc().dupe();
        let react_elem_origin = {
            let dropped = drop_generic(l.dupe());
            let name_opt = match dropped.deref() {
                TypeInner::DefT(_, def_t)
                    if let DefTInner::ReactAbstractComponentT(
                        deref!(ReactAbstractComponentTData {
                            component_kind: ComponentKind::Nominal(_, name, _),
                            ..
                        }),
                    ) = def_t.deref() =>
                {
                    Some(name.dupe())
                }
                _ => None,
            };
            flow_typing_type::type_::ReactElementOrigin(name_opt)
        };
        let elem_reason = reason_op
            .dupe()
            .replace_desc(None)
            .annotate(annot_loc.dupe());
        // Record the instantiated type for hover types.
        {
            let component = l;
            let dropped = drop_generic(component.dupe());
            if let TypeInner::DefT(r, def_t) = dropped.deref() {
                match (def_t.deref(), inferred_targs) {
                    (
                        DefTInner::ReactAbstractComponentT(
                            deref!(ReactAbstractComponentTData {
                                config,
                                renders,
                                component_kind: ComponentKind::Nominal(loc, name, _),
                            }),
                        ),
                        Some(inferred_targs_val),
                    ) => {
                        let ts = Some(
                            inferred_targs_val
                                .iter()
                                .map(|(t, _)| t.dupe())
                                .collect::<Rc<[_]>>(),
                        );
                        let inst_component = Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ReactAbstractComponentT(Box::new(
                                ReactAbstractComponentTData {
                                    config: config.dupe(),
                                    renders: renders.dupe(),
                                    component_kind: ComponentKind::Nominal(
                                        loc.dupe(),
                                        name.dupe(),
                                        ts,
                                    ),
                                },
                            ))),
                        ));
                        // The recorded component is only used for hover
                        // display. When the element has a hint that does not
                        // originate from a user-written type annotation (e.g.
                        // the default `React.Node` hint on `return` expressions
                        // in components without a `renders` annotation),
                        // generalize literals for display so hover types don't
                        // expose overly precise types (e.g. `Bar<1>` instead of
                        // `Bar<number>`). Checking itself is unaffected.
                        let inst_component = if has_ast_syntactic_hint(cx, reason_op.loc()) {
                            inst_component
                        } else {
                            generalize_singletons(cx, reason_op.loc(), false, inst_component)
                        };
                        callee_recorder::add_callee(
                            env,
                            callee_recorder::Kind::Tast,
                            inst_component,
                            specialized_component.as_ref(),
                        );
                    }
                    (DefTInner::FunT(..), _) => {
                        let fn_t = dropped.dupe();
                        callee_recorder::add_callee(
                            env,
                            callee_recorder::Kind::Tast,
                            fn_t,
                            specialized_component.as_ref(),
                        );
                    }
                    _ => {}
                }
            }
        }

        let component_renders =
            FlowJs::run_render_extractor_with_env(cx, env, unknown_use(), &elem_reason, component)?;
        let concrete_renders = FlowJs::possible_concrete_types_for_inspection_with_env(
            cx,
            env,
            &elem_reason,
            &component_renders,
        )?;
        let synthesized_render = if !concrete_renders.is_empty()
            && concrete_renders.iter().all(|t| match t.deref() {
                TypeInner::AnyT(..) | TypeInner::PlaceholderT(_) => true,
                TypeInner::DefT(_, def_t) => matches!(def_t.deref(), DefTInner::RendersT(_, _)),
                _ => false,
            }) {
            renders_kit::try_synthesize_render_type_with_env(cx, env, false, &component_renders)?
        } else if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
            cx,
            env,
            component,
            &Type::new(TypeInner::DefT(
                elem_reason.dupe(),
                DefT::new(DefTInner::SingletonStrT {
                    from_annot: true,
                    value: "svg".into(),
                }),
            )),
        )? {
            Some((
                RendersVariant::RendersNormal,
                vec![Type::new(TypeInner::DefT(
                    elem_reason.dupe(),
                    DefT::new(DefTInner::RendersT(
                        Rc::new(CanonicalRendersForm::IntrinsicRenders("svg".into())),
                        Some(react_elem_origin.dupe()),
                    )),
                ))],
            ))
        } else {
            None
        };
        let elem = match synthesized_render {
            None => {
                let mixed_elem_reason =
                    elem_reason
                        .dupe()
                        .replace_desc(VirtualReasonDesc::RReactElement {
                            name_opt: react_elem_origin.0.as_ref().map(|n| Name::new(n.dupe())),
                        });
                FlowJs::get_builtin_react_type_with_env(
                    cx,
                    env,
                    Some(trace),
                    &mixed_elem_reason,
                    Some(true),
                    ExpectedModulePurpose::ReactModuleForReactMixedElementType,
                )?
            }
            Some((renders_variant, ts)) => Type::new(TypeInner::DefT(
                elem_reason.dupe(),
                DefT::new(DefTInner::RendersT(
                    Rc::new(CanonicalRendersForm::StructuralRenders {
                        renders_variant,
                        renders_structural_type: type_util::union_of_ts(
                            elem_reason.dupe(),
                            ts,
                            None,
                        ),
                    }),
                    Some(react_elem_origin),
                )),
            )),
        };
        tout.add(elem);
        Ok(())
    }

    match u {
        react::Tool::CreateElement(
            deref!(react::CreateElementData {
                component,
                jsx_props,
                tout,
                targs: _,
                return_hint: _,
                inferred_targs,
                specialized_component,
                specialized_props,
            }),
        ) => create_element(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            l,
            component,
            jsx_props,
            inferred_targs,
            specialized_component,
            specialized_props,
            tout,
        ),
        react::Tool::ConfigCheck { props: jsx_props } => {
            config_check(cx, env, trace, use_op, reason_op, l, jsx_props)?;
            Ok(())
        }
        react::Tool::GetConfig { tout } => get_config(
            cx,
            env,
            trace,
            l,
            use_op,
            reason_op,
            Polarity::Positive,
            tout,
        ),
    }
}
