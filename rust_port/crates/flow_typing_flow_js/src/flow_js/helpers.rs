/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::Cell;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use dupe::OptionDupedExt;
use flow_common::reason::Name;
use flow_common_utils::option_utils;
use flow_typing_context::Narrowing;
use flow_typing_context::TypingMode;
use flow_typing_errors::error_message::EPropNotReadableData;
use flow_typing_errors::error_message::EPropNotWritableData;
use flow_typing_errors::error_message::ERecursionLimitWithUseOpData;
use flow_typing_errors::error_message::ETooFewTypeArgsData;
use flow_typing_errors::error_message::ETooManyTypeArgsData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::intermediate_error_types::NamedReferenceData;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_js_env::DeferredUnion;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_flow_js_env::ReachedItem;
use flow_typing_flow_js_env::ReachedList;
use flow_typing_type::type_::AssertionFunctionConsistencyData;
use flow_typing_type::type_::AssignVarInit;
use flow_typing_type::type_::BoundedId;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ChainMData;
use flow_typing_type::type_::ChainUpper;
use flow_typing_type::type_::ClassExtendsCheckData;
use flow_typing_type::type_::ClassImplementsCheckData;
use flow_typing_type::type_::ClassMethodDefinitionData;
use flow_typing_type::type_::ClassOwnProtoCheckData;
use flow_typing_type::type_::CoercionData;
use flow_typing_type::type_::ComponentRestParamCompatibilityData;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::ConformToCommonInterfaceData;
use flow_typing_type::type_::DerivedReference;
use flow_typing_type::type_::EvalMappedTypeData;
use flow_typing_type::type_::FunCallData;
use flow_typing_type::type_::FunCallMethodData;
use flow_typing_type::type_::FunImplicitReturnData;
use flow_typing_type::type_::FunParamData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::ImplicitTypeParamLoc;
use flow_typing_type::type_::IndexedTypeAccessData;
use flow_typing_type::type_::InitFieldData;
use flow_typing_type::type_::JSXCreateElementData;
use flow_typing_type::type_::LookupActionMatchPropData;
use flow_typing_type::type_::LookupData;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::LookupPropsForSubtypingData;
use flow_typing_type::type_::MatchArgIntersections;
use flow_typing_type::type_::MergedDeclarationData;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::NullishFilter;
use flow_typing_type::type_::ObjRestGuardKey;
use flow_typing_type::type_::ObjectRestData;
use flow_typing_type::type_::PlaceholderTData;
use flow_typing_type::type_::PositiveTypeGuardConsistencyData;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyCompatibilityData;
use flow_typing_type::type_::PropertyOpData;
use flow_typing_type::type_::ReactCreateElementCallData;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::ReadPropData;
use flow_typing_type::type_::RecordCreateData;
use flow_typing_type::type_::SetPropertyData;
use flow_typing_type::type_::Specialization;
use flow_typing_type::type_::SpecializeMode;
use flow_typing_type::type_::SwitchRefinementCheckData;
use flow_typing_type::type_::TypeApplicationTarget;
use flow_typing_type::type_::TypeArgCompatibilityData;
use flow_typing_type::type_::TypeGuardIncompatibilityData;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeofApplicationData;
use flow_typing_type::type_::ValueReference;
use flow_typing_type::type_::ValueTypeReferenceData;
use flow_typing_type::type_::VirtualUseOpInner;
use flow_typing_type::type_::WriteElemData;
use flow_typing_type::type_::WritePropData;
use flow_typing_type::type_::concretize_seen::ConcretizeSeen;
use flow_typing_type::type_::symbol_t;

use super::any_helpers::any_short_circuits;
use super::any_helpers::any_short_circuits_into;
use super::dispatch::__flow;
use super::dispatch::sub_t;
use super::unification_helpers::__unify;
use super::*;
use crate::intersection_kit::Normalizer;
use crate::speculation_kit;
use crate::tvar_resolver;

thread_local! {
    static CHECK_CANCELED_COUNT: Cell<i32> = const { Cell::new(0) };
}

thread_local! {
    /// The collector that the uses in the keys of the narrowing cache write into. A key stands for
    /// the use, not for where its result goes, so every key shares it and nothing reads it.
    pub(super) static NARROWING_KEY_COLLECTOR: type_collector::TypeCollector =
        type_collector::TypeCollector::create();
}

pub(super) fn check_canceled<'cx>(
    cx: &mut Context<'cx>,
) -> Result<(), flow_utils_concurrency::job_error::JobError> {
    CHECK_CANCELED_COUNT.with(|count| {
        let n = (count.get() + 1) % 128;
        count.set(n);
        if n == 0 { cx.check_budget() } else { Ok(()) }
    })
}

pub(super) fn inherited_method(name: &Name) -> bool {
    !name.matches_str("constructor")
}

/// The nearest field named `constructor` on the instance `t` or its supers, as in TypeScript's
/// `['constructor']: KlassConstructor<typeof Node>`.
pub(super) fn constructor_field<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
) -> Result<Option<Property>, FlowJsException> {
    let name = Name::new(FlowSmolStr::new_inline("constructor"));
    let mut seen_classes = BTreeSet::new();
    let mut ts = VecDeque::from([t.dupe()]);
    while let Some(t) = ts.pop_front() {
        for t in possible_concrete_types_for_inspection(cx, env, Some(trace), reason_of_t(&t), &t)?
        {
            match t.deref() {
                TypeInner::IntersectionT(_, rep) => ts.extend(rep.members_iter().duped()),
                TypeInner::DefT(_, def_t)
                    if let DefTInner::InstanceT(inst_t) = def_t.deref()
                        && seen_classes.insert(inst_t.inst.class_id.dupe()) =>
                {
                    if let Some(p) = cx.get_prop(inst_t.inst.own_props.dupe(), &name) {
                        return Ok(Some(p));
                    }
                    ts.push_back(inst_t.super_.dupe());
                }
                _ => {}
            }
        }
    }
    Ok(None)
}

pub(super) fn speculative_subtyping_succeeds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    l: &Type,
    u: &Type,
) -> Result<bool, FlowJsException> {
    match speculation_kit::try_singleton_throw_on_failure(
        cx,
        env,
        DepthTrace::dummy_trace(),
        l.dupe(),
        unknown_use(),
        u.dupe(),
    ) {
        Ok(()) => Ok(true),
        Err(FlowJsException::SpeculationSingletonError) => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn speculative_subtyping_succeeds_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    l: &Type,
    u: &Type,
) -> Result<bool, flow_utils_concurrency::job_error::JobError> {
    match speculative_subtyping_succeeds(cx, env, l, u) {
        Ok(result) => Ok(result),
        Err(FlowJsException::SpeculationSingletonError) => Ok(false),
        Err(FlowJsException::WorkerCanceled(c)) => {
            Err(flow_utils_concurrency::job_error::JobError::Canceled(c))
        }
        Err(FlowJsException::TimedOut(t)) => {
            Err(flow_utils_concurrency::job_error::JobError::TimedOut(t))
        }
        Err(FlowJsException::DebugThrow { loc }) => {
            Err(flow_utils_concurrency::job_error::JobError::DebugThrow { loc })
        }
        // JobError intentionally only carries cancellation-style failures. Preserve the existing
        // compatibility behavior for callers that cannot propagate FlowJsException.
        Err(FlowJsException::Speculative(_)) | Err(FlowJsException::LimitExceeded) => Ok(false),
    }
}

// get prop

/// `prop` is the property the lookup found, with the language of the type that
/// declares it.
///
/// `up` is the upper property `propref` was looked up for. Only
/// [`LookupAction::LookupPropsForSubtyping`] needs it, since it carries several
/// upper properties at once; `dispatch::lookup_targets` pairs each of them with
/// the reference it is looked up under.
pub(super) fn perform_lookup_action<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    propref: &PropRef,
    p: &PropertyType,
    prop: Option<(&Property, TypeStrictnessKind)>,
    target_kind: PropertySource,
    l: &Type,
    ureason: &Reason,
    action: &LookupAction,
    up: Option<&Property>,
) -> Result<(), FlowJsException> {
    match action {
        LookupAction::LookupPropsForSubtyping(
            deref!(LookupPropsForSubtypingData {
                use_op,
                props: _,
                strictness_kind,
                lower,
                upper,
            }),
        ) => {
            if let Some(up) = up {
                let up_type = property::property_type(up);
                let use_op = UseOp::frame(
                    VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                        prop: name_of_propref(propref),
                        lower: reason_of_t(lower).dupe(),
                        upper: reason_of_t(upper).dupe(),
                        lower_t: flow_js_utils::type_or_type_desc_for_error(lower),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(upper),
                        lower_prop_loc: if subtyping_kit::is_inline_obj_t(l)
                            && (subtyping_kit::is_inline_obj_t(lower)
                                || matches!(lower.deref(), TypeInner::OpenT(_)))
                        {
                            prop.and_then(|(lp, _)| {
                                subtyping_kit::lower_prop_loc_for_compat(false, lp, p, &up_type)
                            })
                        } else {
                            None
                        },
                    })),
                    use_op.dupe(),
                );
                subtyping_kit::rec_flow_p_with_lower_upper_property(
                    cx,
                    env,
                    Some(trace),
                    use_op,
                    prop.map(|(lp, _)| (lp, up)),
                    *strictness_kind,
                    true,
                    PropPolarityMismatchObject::Type(l),
                    PropPolarityMismatchObject::Type(upper),
                    propref,
                    p,
                    &up_type,
                )?;
            }
        }
        LookupAction::SuperProp(deref!((use_op, lp, strictness_kind, derived))) => {
            // As in object subtyping, an indexer checks an optional field by its declared type.
            let lp_type = match (target_kind, property::property_type(lp)) {
                (
                    PropertySource::IndexerProperty,
                    PropertyType::OrdinaryField {
                        type_, polarity, ..
                    },
                ) => PropertyType::OrdinaryField {
                    type_,
                    polarity,
                    optional: false,
                },
                (_, lp_type) => lp_type,
            };
            let strictness_kind = match prop {
                Some((_, declared_strictness_kind)) => {
                    strictness_kind.join(declared_strictness_kind)
                }
                None => *strictness_kind,
            };
            let derived = match derived {
                DerivedReference::Named(name) => {
                    PropPolarityMismatchObject::Class(NamedReferenceData {
                        loc: ureason.loc().dupe(),
                        name: name.dupe(),
                    })
                }
                DerivedReference::Unnamed(t) => PropPolarityMismatchObject::Type(t),
            };
            subtyping_kit::rec_flow_p_with_lower_upper_property(
                cx,
                env,
                Some(trace),
                use_op.dupe(),
                prop.map(|(up, _)| (lp, up)),
                strictness_kind,
                true,
                derived,
                PropPolarityMismatchObject::Type(l),
                propref,
                &lp_type,
                p,
            )?;
        }
        LookupAction::ReadProp(
            deref!(ReadPropData {
                use_op,
                obj_t,
                tout,
            }),
        ) => {
            let react_dro = match obj_t.deref() {
                TypeInner::OpenT(_) => panic!("Expected concrete type"),
                TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst) = def_t.deref() => {
                    inst.inst.inst_react_dro.clone()
                }
                TypeInner::DefT(_, def_t) if let DefTInner::ObjT(o) = def_t.deref() => {
                    o.flags.react_dro.clone()
                }
                _ => None,
            };
            let dro = react_dro.map(|ReactDro(loc, dro_type)| (loc, dro_type));
            FlowJs::perform_read_prop_action(
                cx,
                env,
                trace,
                use_op.dupe(),
                propref,
                p,
                ureason,
                dro,
                tout,
            )?;
        }
        LookupAction::WriteProp(
            deref!(WritePropData {
                use_op,
                obj_t: _,
                tin,
                write_ctx,
                prop_tout,
                mode,
            }),
        ) => {
            let write_slot = match prop {
                Some((p_prop, _))
                    if let PropertyInner::Method {
                        type_,
                        optional,
                        writable: true,
                        ..
                    } = p_prop.deref() =>
                {
                    Some((type_.dupe(), *optional))
                }
                _ => property::write_slot_of_property_type(p, Some(*write_ctx)),
            };
            match (write_slot, target_kind, mode) {
                (Some((t, _)), PropertySource::IndexerProperty, SetMode::Delete) => {
                    // Always OK to delete a property we found via an indexer
                    let void = void::why(reason_of_t(&t).dupe());
                    if let Some(prop_tout) = prop_tout {
                        prop_tout.add(void);
                    }
                }
                (Some((t, optional)), _, _) => {
                    rec_flow_t(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        (tin, &type_util::slot_value_t(&t, optional)),
                    )?;
                    if let Some(prop_tout) = prop_tout {
                        prop_tout.add(type_util::slot_value_t(&t, optional));
                    }
                }
                (None, _, _) => {
                    let reason_prop = reason_of_propref(propref);
                    let prop_name = name_of_propref(propref);
                    let msg = ErrorMessage::EPropNotWritable(Box::new(EPropNotWritableData {
                        prop_loc: reason_prop.loc().dupe(),
                        prop_name,
                        use_op: use_op.dupe(),
                    }));
                    flow_js_utils::add_output_with_env(cx, env, msg)?;
                }
            }
        }
        LookupAction::MatchProp(
            deref!(LookupActionMatchPropData {
                use_op,
                drop_generic: drop_generic_,
                prop_t: tin,
            }),
        ) => match property::read_t_of_property_type(p) {
            Some(t) => {
                let t = if *drop_generic_ { drop_generic(t) } else { t };
                rec_flow_t(cx, env, trace, use_op.dupe(), (tin, &t))?;
            }
            None => {
                let reason_prop = reason_of_propref(propref);
                let prop_name = name_of_propref(propref);
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                        prop_loc: reason_prop.loc().dupe(),
                        prop_name,
                        use_op: use_op.dupe(),
                    })),
                )?;
            }
        },
    }
    Ok(())
}

pub(crate) fn mk_react_dro<'cx>(
    _cx: &mut Context<'cx>,
    use_op: UseOp,
    dro: ReactDro,
    t: Type,
) -> Type {
    let id = eval::Id::generate_id();
    let reason = type_util::reason_of_t(&t).dupe();
    Type::new(TypeInner::EvalT {
        type_: t,
        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
            use_op,
            reason,
            Rc::new(Destructor::ReactDRO(Box::new(dro))),
        )),
        id,
    })
}

/// Look up a key's value type directly in a property map. Returns Some type_ if the
/// key is a string literal, the property exists, and is readable; None otherwise.
/// Applies react_dro wrapping if needed.
pub(super) fn lookup_prop_type_direct<'cx>(
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    react_dro: &Option<ReactDro>,
    props: &properties::PropertiesMap,
    key_type: &Type,
) -> Option<Type> {
    let name = type_util::string_of_singleton_string_type(key_type)?;
    let prop = props.get(&Name::new(name.dupe()))?;
    match property::property_type(prop) {
        PropertyType::OrdinaryField {
            type_,
            polarity,
            optional,
        } if Polarity::compat(polarity, Polarity::Positive) => {
            let type_ = match react_dro {
                Some(dro) => {
                    let frame_use_op = VirtualUseOp::frame(
                        FrameUseOp::ReactDeepReadOnly(Box::new((dro.0.dupe(), dro.1.clone()))),
                        use_op.dupe(),
                    );
                    mk_react_dro(cx, frame_use_op, dro.clone(), type_)
                }
                None => type_,
            };
            Some(type_util::slot_value_t(&type_, optional))
        }
        _ => None,
    }
}

/// Returns true when a check of EmptyT against `u` should succeed immediately.
pub(super) fn empty_success_sub_t(u: &Type) -> bool {
    match u.deref() {
        TypeInner::OpenT(_) => false,
        TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::TypeT(..)) => false,
        _ => true,
    }
}

/// Returns true when __flow should succeed immediately if EmptyT flows into u.
pub(super) fn empty_success(u: &UseT) -> bool {
    match u.deref() {
        // Work has to happen when Empty flows to these types
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForLowerBounds
                    | ConcretizationKind::ConcretizeForDefaultProps { .. }
                    | ConcretizationKind::ConcretizeForUnionResolution
                    | ConcretizationKind::ConcretizeForTypeDestructor
                    | ConcretizationKind::ConcretizeForObjectKit
                    | ConcretizationKind::ConcretizeForConditional { .. },
                ..
            }),
        ) => false,
        UseTInner::UseT(_, t) => empty_success_sub_t(t),
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForNullishFilter(NullishFilter {
                    maybe: true,
                    ..
                }) | ConcretizationKind::ConcretizeForHooklike
                    | ConcretizationKind::ConcretizeForValueToTypeReference
                    | ConcretizationKind::ConcretizeForSealGeneric
                    | ConcretizationKind::ConcretizeForReposLower
                    | ConcretizationKind::ConcretizeForReposUse
                    | ConcretizationKind::ConcretizeForSpecialize(_),
                ..
            }),
        ) => false,
        _ => true,
    }
}

pub(super) fn is_concrete(t: &Type) -> bool {
    match t.deref() {
        TypeInner::OpenT(_)
        | TypeInner::EvalT { .. }
        | TypeInner::AnnotT(..)
        | TypeInner::TypeAppT(..)
        | TypeInner::ThisTypeAppT(..) => false,
        _ => true,
    }
}

/// `keyof t` when `t` is a type parameter whose bound cannot stand for its keys: a bound that is
/// not an object, or one that refers to the parameter, whose keys it is made from. As in
/// TypeScript, a generic of its own, bounded by `string | number | symbol`.
pub(super) fn keys_of_type_param<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    keys_reason: &Reason,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let t = match t.deref() {
        TypeInner::GenericT(_) => t.dupe(),
        // Concretizing would add an upper bound to the placeholders of the type arguments being
        // inferred.
        _ if env.in_implicit_instantiation() => return Ok(None),
        _ => match &possible_concrete_types_for_inspection(cx, env, trace, keys_reason, t)?[..] {
            [t] => t.dupe(),
            _ => return Ok(None),
        },
    };
    let TypeInner::GenericT(
        deref!(GenericTData {
            id: GenericId::Bound(param),
            name,
            no_infer,
            ..
        }),
    ) = t.deref()
    else {
        return Ok(None);
    };
    let Some(id) = GenericId::make_op_id(subst_name::OpKind::Keys, vec![param.clone()]) else {
        return Ok(None);
    };
    if !param.generic.recursive && !dispatch::is_not_object(cx, env, trace, keys_reason, &t)? {
        return Ok(None);
    }
    let name = SubstName::name(format!("keyof {}", name.string_of_subst_name()).into());
    let bound = type_util::union_of_ts(
        keys_reason.dupe(),
        vec![
            str_module_t::why(keys_reason.dupe()),
            num_module_t::why(keys_reason.dupe()),
            symbol_t::why(keys_reason.dupe()),
        ],
        None,
    );
    Ok(Some(Type::new(TypeInner::GenericT(Box::new(
        GenericTData {
            reason: keys_reason.dupe(),
            id,
            name,
            bound,
            no_infer: *no_infer,
        },
    )))))
}

/// Whether `handle_bounded` leaves the type with the bound `bound` and the identity `bounded_id`
/// to go on as it is. A bound that is a type argument being inferred (the upper bound of an opaque
/// type applied to it) is not narrowed: that would flow the operation into the type argument and
/// constrain it by the operation instead of by the use. Nor is a reference to a running
/// evaluation.
fn leaves_bounded(bound: &Type, bounded_id: &BoundedId) -> bool {
    matches!(bound.deref(), TypeInner::PlaceholderT(_))
        || matches!(
            bounded_id,
            BoundedId::Nominal(nt)
                if matches!(
                    nt.nominal_id,
                    nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_))
                )
        )
}

/// Whether `t`, a possible type of a type concretized for an operation that `handle_bounded`
/// narrows bounds for, is a bounded type, which then comes with its bound narrowed. A bounded type
/// that `handle_bounded` leaves as it is went on like any other type.
pub(super) fn is_narrowed_bounded(cx: &Context<'_>, t: &Type) -> bool {
    flow_js_utils::as_bounded(cx, t)
        .is_some_and(|(_, bound, bounded_id)| !leaves_bounded(&bound, &bounded_id))
}

/// Whether the type with the bound `bound` and the identity `bounded_id`, a possible type of the
/// class of a construction, comes with its bound constructed: a class or an instance bound, which
/// `handle_bounded` would not leave as it is.
pub(super) fn construction_narrows_bound(bound: &Type, bounded_id: &BoundedId) -> bool {
    !leaves_bounded(bound, bounded_id)
        && matches!(
            bound.deref(),
            TypeInner::DefT(_, def_t)
                if matches!(&**def_t, DefTInner::ClassT(_) | DefTInner::InstanceT(_))
        )
}

/// Gives each possible type of `t` the identity `bounded_id`, as the bound of a type with that
/// identity, and goes on with `cont` from the result where that type was reached: under the type
/// application expansions that produced it, which cut off a type that expands back into `t`.
pub(super) fn seal_generic<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bounded_id: &BoundedId,
    t: &Type,
    mut cont: impl FnMut(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &Type,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForSealGeneric,
        cx,
        env,
        trace,
        reason,
        t,
        |cx, Reached { t, env, trace, .. }| {
            // A narrowed union holds the type variables the narrowing fills for its members. What
            // flows into a narrowed bounded type through its lower bound is checked against its
            // bound, so it is sealed with their concrete types.
            let bound = match t.deref() {
                TypeInner::UnionT(union_reason, rep)
                    if bounded_id.lower_t().is_some()
                        && rep
                            .members_iter()
                            .any(|member| matches!(member.deref(), TypeInner::OpenT(_))) =>
                {
                    let ts = possible_concrete_types_for_inspection(
                        cx,
                        &env,
                        Some(trace),
                        union_reason,
                        &t,
                    )?;
                    type_util::union_of_ts(union_reason.dupe(), ts, None)
                }
                _ => t.dupe(),
            };
            let sealed = bounded_id.with_bound(reason_of_t(&t).dupe(), bound);
            cont(cx, &env, trace, &sealed)
        },
    )
}

/// Narrows the bound `bound` of the type with the identity `bounded_id`, known only through that
/// bound, by `narrow`, which collects the narrowing of the bound repositioned to `reason` under
/// the env that records it. The narrowing is sealed with the type's identity and goes on to
/// `cont`. `narrowing` is what narrows the bound, for the narrowing cache.
pub(super) fn narrow_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    narrowing: &dyn Fn() -> Narrowing,
    narrow: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Type,
        &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException>,
    cont: Cont,
) -> Result<(), FlowJsException> {
    // An opaque type that is a member of its own upper bound, reached again inside its own
    // narrowing, goes on unnarrowed.
    let Some(bound_env) =
        instantiation_utils::type_app_expansion::push_bound_unless_loop(cx, env, bounded_id)
    else {
        let t = bounded_id.with_bound(reason.dupe(), bound.dupe());
        return continue_(cx, env, trace, &t, &cont);
    };
    // The narrowing of a type by a use is the same wherever the type is met, such as in both
    // bounds of another opaque type. A narrowing in a speculation branch may miss the flows
    // the branch defers, so it is not reused.
    let cache_key = (!env.speculating()).then(narrowing);
    let t = match &cache_key {
        Some(key) => flow_cache::narrowing::find(cx, bounded_id, bound, key),
        None => None,
    };
    let t = match t {
        Some(t) => reposition_reason(cx, env, Some(trace), reason, false, &t)?,
        None => {
            let narrowed = type_collector::TypeCollector::create();
            let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
            narrow(cx, &bound_env, &repos_bound, &narrowed)?;
            let t = tvar_resolver::mk_fully_resolved_of_collector(cx, reason.dupe(), &narrowed);
            if let Some(key) = cache_key {
                flow_cache::narrowing::add(cx, bounded_id.clone(), bound.dupe(), key, t.dupe());
            }
            t
        }
    };
    seal_generic(
        cx,
        env,
        trace,
        reason,
        bounded_id,
        &t,
        |cx, env, trace, sealed| continue_(cx, env, trace, sealed, &cont),
    )
}

/// `action` calling the method with `l` as `this`, as for a method of a type known only through
/// its bound.
pub(super) fn with_meth_generic_this(l: Type, action: &MethodAction<Cx>) -> MethodAction<Cx> {
    match action {
        MethodAction::CallM(
            deref!(CallMData {
                methodcalltype,
                return_hint,
                specialized_callee,
            }),
        ) => MethodAction::CallM(Box::new(CallMData {
            methodcalltype: MethodCallType {
                meth_generic_this: Some(l),
                ..methodcalltype.clone()
            },
            return_hint: return_hint.clone(),
            specialized_callee: specialized_callee.clone(),
        })),
        MethodAction::ChainM(
            deref!(ChainMData {
                exp_reason,
                lhs_reason,
                lhs_expression,
                methodcalltype,
                voided_out_collector,
                return_hint,
                specialized_callee,
            }),
        ) => MethodAction::ChainM(Box::new(ChainMData {
            exp_reason: exp_reason.dupe(),
            lhs_reason: lhs_reason.dupe(),
            lhs_expression: lhs_expression.dupe(),
            methodcalltype: MethodCallType {
                meth_generic_this: Some(l),
                ..methodcalltype.clone()
            },
            voided_out_collector: voided_out_collector.dupe(),
            return_hint: return_hint.clone(),
            specialized_callee: specialized_callee.clone(),
        })),
        MethodAction::NoMethodAction(t) => MethodAction::NoMethodAction(t.dupe()),
    }
}

/// The method call `data` on the intersection `l` with `l` as `this`, as TypeScript calls a method
/// with the type of its receiver, unless the call already has its `this`, such as the generic `l`
/// bounds.
pub(crate) fn with_intersection_this(l: &Type, data: &MethodTData<Cx>) -> MethodTData<Cx> {
    match data.method_action.as_ref() {
        MethodAction::CallM(deref!(CallMData { methodcalltype, .. }))
        | MethodAction::ChainM(deref!(ChainMData { methodcalltype, .. }))
            if methodcalltype.meth_generic_this.is_none() =>
        {
            MethodTData {
                method_action: Box::new(with_meth_generic_this(l.dupe(), &data.method_action)),
                ..data.clone()
            }
        }
        _ => data.clone(),
    }
}

/// The type with the identity `bounded_id` and the bound `bound` distributed over a union bound,
/// or over the union an intersection bound is (`Normalizer::distribute`), as a union of types with
/// that identity. `None` for any other bound.
pub(super) fn distribute_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
) -> Result<Option<Type>, FlowJsException> {
    let make_generic = |t: Type| -> Type { bounded_id.with_bound(reason.dupe(), t) };
    match bound.deref() {
        TypeInner::UnionT(_, rep) => {
            let mut members = rep.members_iter();
            let t1 = members.next().unwrap();
            let t2 = members.next().unwrap();
            let ts: Vec<Type> = members.duped().collect();
            let union_of_generics = union_rep::make(
                None,
                rep.union_kind(),
                make_generic(t1.dupe()),
                make_generic(t2.dupe()),
                ts.into_iter().map(make_generic).collect::<Rc<[_]>>(),
            );
            Ok(Some(Type::new(TypeInner::UnionT(
                reason.dupe(),
                union_of_generics,
            ))))
        }
        // Concretizing the members would add an upper bound to the placeholders of the type
        // arguments being inferred.
        TypeInner::IntersectionT(..) if !env.in_implicit_instantiation() => {
            let Some(members) = Normalizer::new(env, reason).distribute(
                cx,
                bound,
                |cx, member_reason, member| {
                    possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        member_reason,
                        member,
                    )
                },
            )?
            else {
                return Ok(None);
            };
            Ok(Some(type_util::union_of_ts(
                reason.dupe(),
                members.into_iter().map(make_generic).collect(),
                None,
            )))
        }
        _ => Ok(None),
    }
}

/// Flows `t` into the use that a type known only through its bound flows into.
type BoundedCont<'cx, 'a> =
    dyn Fn(&mut Context<'cx>, &FlowJsEnv, DepthTrace, &Type) -> Result<(), FlowJsException> + 'a;

/// The type with the identity `bounded_id` whose bound, once concrete, goes on to `cont`, under
/// the type application expansions that produced it.
pub(super) fn wait_for_concrete_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    cont: &BoundedCont<'cx, '_>,
) -> Result<bool, FlowJsException> {
    let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
    seal_generic(
        cx,
        env,
        trace,
        reason,
        bounded_id,
        &repos_bound,
        |cx, env, trace, sealed| cont(cx, env, trace, sealed),
    )?;
    Ok(true)
}

/// The type with the identity `bounded_id` distributed over its union bound, if it has one, going
/// on to `cont`. Returns whether it was distributed.
fn distribute_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    cont: &BoundedCont<'cx, '_>,
) -> Result<bool, FlowJsException> {
    match distribute_bound(cx, env, trace, reason, bound, bounded_id)? {
        Some(union_t) => {
            cont(cx, env, trace, &union_t)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Runs an operation on the type with the identity `bounded_id`, known only through its bound
/// `bound`, by `op` on the bound: distributed over a union bound, or over the union an
/// intersection bound is (`distribute_bound`), or the bound itself. A bound that is not concrete
/// yet is waited for (`wait_for_concrete_bound`): `op` starts the operation over on the type
/// sealed with each possible type of the bound.
pub(super) fn on_distributed_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    op: &BoundedCont<'cx, '_>,
) -> Result<(), FlowJsException> {
    if !is_concrete(bound) {
        wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, op)?;
    } else if !distribute_union(cx, env, trace, reason, bound, bounded_id, op)? {
        let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
        op(cx, env, trace, &repos_bound)?;
    }
    Ok(())
}

/// The cases of `handle_bounded` that the bound decides on its own: a bound that is itself a
/// bounded type, a class, a key set or `empty`. `empty_handled` is whether the use would be
/// handled by `empty`, and `keys_handled` whether the use is a key set the bound's keys are
/// already known to be part of. Everything else goes on to `cont` with the bound it gives.
fn handle_bounded_head<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    empty_handled: bool,
    keys_handled: &dyn Fn(&mut Context<'cx>, &Type) -> Result<bool, FlowJsException>,
    cont: &BoundedCont<'cx, '_>,
) -> Result<bool, FlowJsException> {
    match bound.deref() {
        TypeInner::GenericT(
            deref!(GenericTData {
                bound: inner_bound,
                id: id_prime,
                no_infer: inner_no_infer,
                ..
            }),
        ) if let Some((id, name)) = bounded_id.as_generic() => match id.collapse(id_prime) {
            Some(collapsed_id) => {
                let generic_t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
                    reason: reason.dupe(),
                    name: name.dupe(),
                    bound: inner_bound.dupe(),
                    id: collapsed_id,
                    no_infer: *inner_no_infer,
                })));
                cont(cx, env, trace, &generic_t)?;
                Ok(true)
            }
            None => Ok(false),
        },
        // The ClassT operation should commute with GenericT;
        // that is, GenericT(ClassT(x)) = ClassT(GenericT(x))
        TypeInner::DefT(r, def_t)
            if let DefTInner::ClassT(class_bound) = def_t.deref()
                && bounded_id.as_generic().is_some() =>
        {
            let inner_generic =
                bounded_id.with_bound(reason_of_t(class_bound).dupe(), class_bound.dupe());
            let class_t = Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::ClassT(inner_generic)),
            ));
            cont(cx, env, trace, &class_t)?;
            Ok(true)
        }
        TypeInner::KeysT(_, o1) => {
            if keys_handled(cx, o1)? {
                return Ok(true);
            }
            wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, cont)
        }
        TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::EmptyT) => Ok(empty_handled),
        _ => Ok(false),
    }
}

/// A type `l` that is known only through its bound `bound` and has the identity `bounded_id`,
/// such as a type parameter, is checked against `u` for the use `use_op`. Uses that can narrow the
/// bound give the type with the same identity and the narrowed bound; uses that distribute over a
/// union see the type distributed over a union bound, or over the union an intersection bound is
/// (`Normalizer::distribute`). As in TypeScript, an intersection bound is not distributed over its
/// members: no member of it is the type's whole bound. Returns whether the check was done here;
/// every other check sees the bound.
pub(super) fn handle_bounded_sub_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    use_op: &UseOp,
    u: &Type,
) -> Result<bool, FlowJsException> {
    if leaves_bounded(bound, bounded_id) {
        return Ok(false);
    }
    let make_generic = |t: Type| -> Type { bounded_id.with_bound(reason.dupe(), t) };
    let cont = |cx: &mut Context<'cx>, env: &FlowJsEnv, trace: DepthTrace, t: &Type| {
        rec_flow_t(cx, env, trace, use_op.dupe(), (t, u))
    };
    let filter_generic = |cx: &mut Context<'cx>,
                          filter_reason: &Reason,
                          filter: NullishFilter,
                          cont: Cont|
     -> Result<(), FlowJsException> {
        narrow_bound(
            cx,
            env,
            trace,
            reason,
            bound,
            bounded_id,
            &|| Narrowing::NullishFilter(filter_reason.dupe(), filter),
            &|cx, bound_env, repos_bound, narrowed| {
                filter_nullish(
                    cx,
                    bound_env,
                    Some(DepthTrace::rec_trace(trace)),
                    filter_reason,
                    repos_bound,
                    filter,
                    narrowed,
                )
            },
            cont,
        )
    };

    if handle_bounded_head(
        cx,
        env,
        trace,
        reason,
        bound,
        bounded_id,
        empty_success_sub_t(u),
        &|cx, o1| match u.deref() {
            TypeInner::KeysT(_, o2) => crate::subtyping_kit::has_keys_of(cx, env, trace, o1, o2),
            _ => Ok(false),
        },
        &cont,
    )? {
        return Ok(true);
    }

    match u.deref() {
        _ if matches!(
            use_op.deref(),
            VirtualUseOpInner::Op(RootUseOp::Coercion(_))
        ) && matches!(
            u.deref(),
            TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. })
        ) =>
        {
            let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
            cont(cx, env, trace, &repos_bound)?;
            Ok(true)
        }
        _ if let Some(t_out) = type_util::non_maybe_members(u) => {
            filter_generic(
                cx,
                type_util::reason_of_t(u),
                NullishFilter {
                    maybe: true,
                    keep_ts_void: true,
                },
                Cont::Upper(use_op.dupe(), t_out),
            )?;
            Ok(true)
        }
        _ if let Some(t_out) = type_util::optional_slot_type(u) => {
            filter_generic(
                cx,
                type_util::reason_of_t(u),
                NullishFilter {
                    maybe: false,
                    keep_ts_void: true,
                },
                Cont::Upper(use_op.dupe(), t_out),
            )?;
            Ok(true)
        }
        // A generic whose bound is not a union is compared as a whole against an intersection: no
        // member of an intersection bound is the generic's whole bound.
        TypeInner::IntersectionT(..) => {
            if matches!(bound.deref(), TypeInner::UnionT(..)) {
                distribute_union(cx, env, trace, reason, bound, bounded_id, &cont)
            } else if is_concrete(bound) {
                Ok(false)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        TypeInner::UnionT(..) => {
            if matches!(
                flow_js_utils::union_optimization_guard(
                    cx,
                    |t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                    bound,
                    u,
                ),
                UnionOptimizationGuardResult::True
            ) {
                if cx.is_verbose() {
                    eprintln!("UnionT ~> UnionT fast path (via a generic)");
                }
                Ok(true)
            } else if matches!(bound.deref(), TypeInner::UnionT(..)) {
                distribute_union(cx, env, trace, reason, bound, bounded_id, &cont)
            } else if is_concrete(bound) {
                Ok(false)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        TypeInner::KeysT(keys_reason, o)
            if let Some(keys) = keys_of_type_param(cx, env, Some(trace), keys_reason, o)? =>
        {
            let l = make_generic(bound.dupe());
            rec_flow_t(cx, env, trace, use_op.dupe(), (&l, &keys))?;
            Ok(true)
        }
        TypeInner::KeysT(..) => {
            if is_concrete(bound) {
                Ok(false)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        _ => Ok(false),
    }
}

/// A type `l` that is known only through its bound `bound` and has the identity `bounded_id`,
/// such as a type parameter, is concretized for `u`. Concretizations that can narrow the bound
/// give the type with the same identity and the narrowed bound; concretizations that distribute
/// over a union see the type distributed over a union bound, or over the union an intersection
/// bound is (`Normalizer::distribute`). As in TypeScript, an intersection bound is not distributed
/// over its members: no member of it is the type's whole bound. Returns whether `u` was handled
/// here; every other concretization sees the bound.
pub(super) fn handle_bounded<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    bound: &Type,
    bounded_id: &BoundedId,
    u: &UseT,
) -> Result<bool, FlowJsException> {
    if leaves_bounded(bound, bounded_id) {
        return Ok(false);
    }
    let make_generic = |t: Type| -> Type { bounded_id.with_bound(reason.dupe(), t) };
    let cont = |cx: &mut Context<'cx>, env: &FlowJsEnv, trace: DepthTrace, t: &Type| {
        rec_flow(cx, env, trace, (t, u))
    };
    let filter_generic = |cx: &mut Context<'cx>,
                          filter_reason: &Reason,
                          filter: NullishFilter,
                          cont: Cont|
     -> Result<(), FlowJsException> {
        narrow_bound(
            cx,
            env,
            trace,
            reason,
            bound,
            bounded_id,
            &|| Narrowing::NullishFilter(filter_reason.dupe(), filter),
            &|cx, bound_env, repos_bound, narrowed| {
                filter_nullish(
                    cx,
                    bound_env,
                    Some(DepthTrace::rec_trace(trace)),
                    filter_reason,
                    repos_bound,
                    filter,
                    narrowed,
                )
            },
            cont,
        )
    };

    if handle_bounded_head(
        cx,
        env,
        trace,
        reason,
        bound,
        bounded_id,
        empty_success(u),
        &|_, _| Ok(false),
        &cont,
    )? {
        return Ok(true);
    }

    match u.deref() {
        // In this set of cases, we flow the generic's upper bound to u. This is what we normally would do
        // in the catch-all generic case anyways, but these rules are to avoid wildcards elsewhere in __flow.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForOperatorsChecking,
                ..
            }),
        )
        | UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForOptionalChain
                    | ConcretizationKind::ConcretizeForTestProp(_),
                ..
            }),
        ) => {
            let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
            rec_flow(cx, env, trace, (&repos_bound, u))?;
            Ok(true)
        }
        // A computed object key keeps its identity, over each member of a union bound.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForComputedObjectKeys,
                ..
            }),
        ) => {
            if matches!(bound.deref(), TypeInner::UnionT(..)) {
                distribute_union(cx, env, trace, reason, bound, bounded_id, &cont)
            } else if is_concrete(bound) {
                Ok(false)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        // A match argument keeps its identity. The exhaustiveness check takes its bound apart and
        // puts the identity back on what the patterns leave of it.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForMatchArg {
                    keep_bounded: true,
                    ..
                },
                collector,
                ..
            }),
        ) => {
            collector.add(make_generic(bound.dupe()));
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForReactKit
                    | ConcretizationKind::ConcretizeForObjectKit,
                ..
            }),
        ) => {
            if is_concrete(bound) {
                distribute_union(cx, env, trace, reason, bound, bounded_id, &cont)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        // A generic or opaque type converted to a string keeps its identity, with its bound
        // converted.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: to_string_reason,
                kind: ConcretizationKind::ConcretizeForToString(orig_t),
                collector,
                ..
            }),
        ) => {
            narrow_bound(
                cx,
                env,
                trace,
                reason,
                bound,
                bounded_id,
                &|| Narrowing::ToString(to_string_reason.dupe(), orig_t.dupe()),
                &|cx, bound_env, repos_bound, narrowed| {
                    dispatch::to_string(
                        cx,
                        bound_env,
                        Some(trace),
                        to_string_reason,
                        orig_t.as_ref(),
                        repos_bound,
                        None,
                        &|_, _, _, _, t| {
                            narrowed.add_including_empty(t.dupe());
                            Ok(())
                        },
                    )
                },
                Cont::Collect(collector.dupe()),
            )?;
            Ok(true)
        }
        // A generic indexer key stays generic in the key set, the same way it does where a
        // non-symbol key is converted to a string.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: keys_reason,
                kind: ConcretizationKind::ConcretizeForDictKey { include_symbols },
                collector,
                ..
            }),
        ) => {
            narrow_bound(
                cx,
                env,
                trace,
                reason,
                bound,
                bounded_id,
                &|| Narrowing::DictKey(keys_reason.dupe(), *include_symbols),
                &|cx, bound_env, repos_bound, narrowed| {
                    dispatch::flow_dict_key_to_keys(
                        cx,
                        bound_env,
                        Some(trace),
                        repos_bound,
                        keys_reason,
                        None,
                        &|_, _, _, _, t| {
                            narrowed.add_including_empty(t.dupe());
                            Ok(())
                        },
                        *include_symbols,
                    )
                },
                Cont::Collect(collector.dupe()),
            )?;
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: dro_reason,
                kind: ConcretizationKind::ConcretizeForDeepReadOnly(dro),
                collector,
                ..
            }),
        ) => {
            narrow_bound(
                cx,
                env,
                trace,
                reason,
                bound,
                bounded_id,
                &|| Narrowing::DeepReadOnly(dro_reason.dupe(), dro.dupe()),
                &|cx, bound_env, repos_bound, narrowed| {
                    deep_read_only(cx, bound_env, trace, dro_reason, repos_bound, dro, narrowed)
                },
                Cont::Collect(collector.dupe()),
            )?;
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: hooklike_reason,
                kind: ConcretizationKind::ConcretizeForHooklike,
                collector,
                ..
            }),
        ) => {
            narrow_bound(
                cx,
                env,
                trace,
                reason,
                bound,
                bounded_id,
                &|| Narrowing::Hooklike(hooklike_reason.dupe()),
                &|cx, bound_env, repos_bound, narrowed| {
                    make_hooklike(
                        cx,
                        bound_env,
                        Some(trace),
                        hooklike_reason,
                        repos_bound,
                        narrowed,
                    )
                },
                Cont::Collect(collector.dupe()),
            )?;
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: filter_reason,
                kind: ConcretizationKind::ConcretizeForNullishFilter(filter),
                collector,
                ..
            }),
        ) => {
            filter_generic(cx, filter_reason, *filter, Cont::Collect(collector.dupe()))?;
            Ok(true)
        }
        // `obj_rest` narrows the bound itself, where it runs.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForObjRest(_),
                collector,
                ..
            }),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            Ok(true)
        }
        // Support `new this.constructor ()`: the read goes on with the bounded type itself where
        // it runs (see `get_prop`).
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetProp {
                    propref: PropRef::Named {
                        name: prop_name,
                        ..
                    },
                    ..
                },
                collector,
                ..
            }),
        ) if prop_name.matches_str("constructor")
            && (!is_concrete(bound)
                || matches!(bound.deref(), TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::InstanceT(_)))) =>
        {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForConstructor(_),
                collector,
                ..
            }),
        ) => {
            if is_concrete(bound) {
                // `construct` narrows the bound itself, where it runs.
                if construction_narrows_bound(bound, bounded_id) {
                    env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
                    Ok(true)
                } else {
                    Ok(false)
                }
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForElem { .. },
                ..
            }),
        ) => {
            if is_concrete(bound) {
                distribute_union(cx, env, trace, reason, bound, bounded_id, &cont)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        // A method call takes the bounded type as `this`, and goes on with the bound itself where
        // it runs (see `method`).
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForMethod { .. },
                collector,
                ..
            }),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            Ok(true)
        }
        // A private method call takes the bounded type as `this`, and narrows the bound itself,
        // where it runs.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForPrivateMethod(_),
                collector,
                ..
            }),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            Ok(true)
        }
        // `get_keys` takes the keys of a generic whose keys are a generic of their own from the
        // generic itself.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                reason: keys_reason,
                kind: ConcretizationKind::ConcretizeForKeys {
                    include_symbols: true,
                    ..
                },
                collector,
                ..
            }),
        ) if keys_of_type_param(
            cx,
            env,
            Some(trace),
            keys_reason,
            &make_generic(bound.dupe()),
        )?
        .is_some() =>
        {
            collector.add(make_generic(bound.dupe()));
            Ok(true)
        }
        // A generic whose keys are a generic of their own stays itself: `has_own_prop` checks the
        // key against those keys.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForHasOwnProp(_),
                collector,
                ..
            }),
        ) if keys_of_type_param(cx, env, Some(trace), reason, &make_generic(bound.dupe()))?
            .is_some() =>
        {
            collector.add(make_generic(bound.dupe()));
            Ok(true)
        }
        // Reading one of the keys of a generic bounded by `mixed` gives a value of it, which can be
        // anything: an element read takes the generic itself, where it was reached.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetElem(_),
                collector,
                ..
            }),
        ) if let TypeInner::DefT(_, def_t) = bound.deref()
            && let DefTInner::MixedT(..) = def_t.deref()
            && keys_of_type_param(cx, env, Some(trace), reason, &make_generic(bound.dupe()))?
                .is_some() =>
        {
            env.add_reached_type(
                collector,
                make_generic(bound.dupe()),
                trace,
                type_util::use_op_of_use_t(u),
            );
            Ok(true)
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForTypeDestructor,
                ..
            }),
        ) => {
            if is_concrete(bound) {
                Ok(false)
            } else {
                wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
            }
        }
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForSpread,
                ..
            }),
        ) if !is_concrete(bound) => {
            wait_for_concrete_bound(cx, env, trace, reason, bound, bounded_id, &cont)
        }
        _ => Ok(false),
    }
}

/// A placeholder derived from `tvar` by a use with the reason `use_reason`. The derived
/// placeholder is bounded by what the use computes from the bound, `bound_of`. Whether the use
/// holds for the placeholder is left to the final check, so a use that fails on the bound computes
/// a placeholder bounded by `mixed`.
pub(super) fn derive_placeholder<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    tvar: &PlaceholderTData,
    use_reason: &Reason,
    bound_of: &dyn Fn(&mut Context<'cx>, Type) -> Result<Type, FlowJsException>,
) -> Result<Type, FlowJsException> {
    let PlaceholderTData { reason, bound, .. } = tvar;
    let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, bound)?;
    let bound = match bound_of(cx, repos_bound) {
        Ok(t) => t,
        Err(FlowJsException::SpeculationSingletonError) => mixed_t::make(use_reason.dupe()),
        Err(e) => return Err(e),
    };
    Ok(cx.mk_placeholder(use_reason.dupe(), bound, tvar.reached))
}

/// A placeholder is frozen in every solve. Every check against a type sees it as its permissive
/// instantiation, as it would see `any`; a restrictive check sees it as `mixed`, which the cases
/// for `any` in `sub_t` would otherwise catch. Returns whether the check was done here.
pub(super) fn handle_placeholder_sub_t(env: &FlowJsEnv, u: &Type) -> bool {
    !env.restrictive_placeholders() && any_short_circuits_into(u)
}

/// A placeholder is frozen in every solve. What a type destructor or the object kit computes from
/// it is a placeholder too (`derive_placeholder`), and every other use sees it as its permissive
/// instantiation, as it would see `any`.
pub(super) fn handle_placeholder<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    tvar: &PlaceholderTData,
    u: &UseT,
) -> Result<bool, FlowJsException> {
    let PlaceholderTData { reason, .. } = tvar;
    match u.deref() {
        _ if !env.restrictive_placeholders() => Ok(any_short_circuits(u)),
        // A restrictive check sees a placeholder as `mixed`. A property read would otherwise be
        // caught by the cases for `any` in __flow.
        // These would otherwise be caught by wildcard cases in __flow. A generic
        // is seen through its bound here too, either by `handle_bounded` or by
        // the react kit itself.
        UseTInner::ConcretizeT(
            deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetProp { .. }
                    | ConcretizationKind::ConcretizeForSpecialize(_)
                    | ConcretizationKind::ConcretizeForOperatorsChecking
                    | ConcretizationKind::ConcretizeForReactKit
                    | ConcretizationKind::ConcretizeForConstructor(_)
                    | ConcretizationKind::ConcretizeForComputedObjectKeys
                    | ConcretizationKind::ConcretizeForOptionalChain
                    | ConcretizationKind::ConcretizeForStatics
                    | ConcretizationKind::ConcretizeAll
                    | ConcretizationKind::ConcretizeForGetProto
                    | ConcretizationKind::ConcretizeForThisSpecialize
                    | ConcretizationKind::ConcretizeForValues
                    | ConcretizationKind::ConcretizeForKeys { .. }
                    | ConcretizationKind::ConcretizeForHasOwnProp(_)
                    | ConcretizationKind::ConcretizeForArrRest
                    | ConcretizationKind::ConcretizeForExtends
                    | ConcretizationKind::ConcretizeForSpread
                    | ConcretizationKind::ConcretizeForElem { .. }
                    | ConcretizationKind::ConcretizeForGetElem(_)
                    | ConcretizationKind::ConcretizeForSetElem(_)
                    | ConcretizationKind::ConcretizeForCallElem
                    | ConcretizationKind::ConcretizeForGetPrivateProp(_)
                    | ConcretizationKind::ConcretizeForPrivateMethod(_)
                    | ConcretizationKind::ConcretizeForObjRest(_)
                    | ConcretizationKind::ConcretizeForTestProp(_)
                    | ConcretizationKind::ConcretizeForSetProp(_)
                    | ConcretizationKind::ConcretizeForCall(_)
                    | ConcretizationKind::ConcretizeForLookup
                    | ConcretizationKind::ConcretizeForMethod { .. },
                ..
            }),
        ) => {
            let bound = env.placeholder_bound(tvar);
            let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
            rec_flow(cx, env, trace, (&repos_bound, u))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// The union of the possible types of `unresolved` and of `resolved`: members such as evaluations
/// and key sets are resolved before the union flows on, so that union optimizations see what they
/// give. The members of `unresolved` are resolved in order, each in front of those before it.
pub(super) fn resolve_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    unresolved: &[Type],
    resolved: &[Type],
) -> Result<Type, FlowJsException> {
    let mut ts: VecDeque<Type> = resolved.iter().duped().collect();
    for t in unresolved {
        for t in possible_concrete_types_for_union_resolution(cx, env, trace, reason, t)? {
            ts.push_front(t);
        }
    }
    Ok(type_util::union_of_ts(reason.dupe(), ts.into(), None))
}

pub(super) fn resolve_union_rep<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    rep: &union_rep::UnionRep,
) -> Result<(Type, Option<ALoc>), FlowJsException> {
    let (unresolved, resolved): (Vec<_>, Vec<_>) = rep
        .members_with_branch_locs()
        .map(|(m, l)| (m.dupe(), l.duped()))
        .partition(|(m, _)| flow_js_utils::is_union_resolvable(m));
    let mut ts: VecDeque<_> = resolved.into();
    for (t, loc) in unresolved {
        for r in possible_concrete_types_for_union_resolution(cx, env, trace, reason, &t)? {
            ts.push_front((r, loc.dupe()));
        }
    }
    if rep.branch_locs().is_some() {
        let items = ts.into_iter().map(|(t, l)| (t, l.unwrap())).collect();
        let u = type_util::union_of_ts_with_branch_locs(reason.dupe(), items, rep.union_kind());
        Ok(u.unwrap_or_else(|| (empty_t::why(reason.dupe()), None)))
    } else {
        let ts = ts.into_iter().map(|(t, _)| t).collect();
        Ok((type_util::union_of_ts(reason.dupe(), ts, None), None))
    }
}

// filter out undefined from a type
pub(super) fn filter_optional<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    opt_t: &Type,
) -> Result<Type, FlowJsException> {
    let collector = type_collector::TypeCollector::create();
    filter_nullish(
        cx,
        env,
        trace.map(DepthTrace::rec_trace),
        reason,
        opt_t,
        NullishFilter {
            maybe: false,
            keep_ts_void: false,
        },
        &collector,
    )?;
    Ok(tvar_resolver::mk_fully_resolved_of_collector(
        cx,
        reason.dupe(),
        &collector,
    ))
}

/// Adds to `tout` the possible types of `t` without the nullish values that `filter` filters out.
/// A type known only through its bound keeps its identity, with its bound filtered. `trace` is that
/// of the flow the filter runs in, if any.
pub(super) fn filter_nullish<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    filter: NullishFilter,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    if let Some(trace) = trace {
        recursion_check::check(cx, trace)?;
    }
    for l in possible_concrete_types_for_nullish_filter(cx, env, trace, reason, t, filter)? {
        match l.deref() {
            // A union comes whole only to a maybe filter. The values of an optional slot:
            // dropping `undefined` leaves the slot's type.
            TypeInner::UnionT(..) if let Some(t) = type_util::optional_slot_type(&l) => {
                filter_nullish(
                    cx,
                    env,
                    trace.map(DepthTrace::rec_trace),
                    reason,
                    &t,
                    filter,
                    tout,
                )?;
            }
            TypeInner::UnionT(union_reason, rep) => {
                let void_t = void::why(union_reason.dupe());
                let null_t = null::why(union_reason.dupe());
                let filter_null_and_void = |t: &Type| -> bool {
                    type_util::quick_subtype(None::<&mut fn(&Type)>, t, &void_t)
                        || type_util::quick_subtype(None::<&mut fn(&Type)>, t, &null_t)
                };
                if !rep.is_optimized_finally() {
                    rep.optimize_enum_only(cx, |cx, ts| {
                        flow_typing_visitors::type_mapper::union_flatten(cx, ts.duped())
                    });
                }
                match rep.check_enum() {
                    Some(_) => tout.add(
                        flow_js_utils::remove_predicate_from_union(
                            union_reason.dupe(),
                            cx,
                            filter_null_and_void,
                            rep,
                        )
                        .0,
                    ),
                    None => {
                        let members = rep
                            .members_iter()
                            .map(|member| {
                                tvar_resolver::collect_and_fully_resolve_where(
                                    cx,
                                    type_util::reason_of_t(member).dupe(),
                                    |cx, member_out| {
                                        filter_nullish(
                                            cx,
                                            env,
                                            trace.map(DepthTrace::rec_trace),
                                            reason,
                                            member,
                                            filter,
                                            member_out,
                                        )
                                    },
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        tout.add(type_util::union_of_ts(union_reason.dupe(), members, None));
                    }
                }
            }
            TypeInner::DefT(_, def_t)
                if match def_t.deref() {
                    DefTInner::VoidT(_) => true,
                    DefTInner::NullT(_) => filter.maybe,
                    DefTInner::TsVoidT => !filter.keep_ts_void,
                    _ => false,
                } => {}
            TypeInner::DefT(r, def_t)
                if filter.maybe
                    && let DefTInner::MixedT(MixedFlavor::MixedEverything, source) =
                        def_t.deref() =>
            {
                tout.add(Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::MixedT(MixedFlavor::MixedNonMaybe, *source)),
                )));
            }
            _ => tout.add(l.dupe()),
        }
    }
    Ok(())
}

/// Adds to `tout` the possible types of `t` made deep read-only by `dro`: objects, arrays and
/// instances are marked read-only, unions and intersections member by member, and other types stay
/// as they are. A type known only through its bound keeps its identity, with its bound made deep
/// read-only. `trace` is that of the flow it runs in.
pub(super) fn deep_read_only<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    dro: &ReactDro,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    let member = |cx: &mut Context<'cx>, trace: &DepthTrace, t: &Type| {
        tvar_resolver::collect_and_fully_resolve_where(
            cx,
            type_util::reason_of_t(t).dupe(),
            |cx, member_out| deep_read_only(cx, env, *trace, reason, t, dro, member_out),
        )
    };
    let kind = ConcretizationKind::ConcretizeForDeepReadOnly(dro.dupe());
    for l in possible_concrete_types(kind, cx, env, Some(trace), reason, t)? {
        let new_l = match l.deref() {
            // A union comes whole. The values of an optional slot: only its type is made deep
            // read-only.
            TypeInner::UnionT(..) if let Some(t) = type_util::optional_slot_type(&l) => {
                let new_t = tvar_resolver::collect_and_fully_resolve_where(
                    cx,
                    reason.dupe(),
                    |cx, slot_out| {
                        deep_read_only(
                            cx,
                            env,
                            DepthTrace::rec_trace(trace),
                            reason,
                            &t,
                            dro,
                            slot_out,
                        )
                    },
                )?;
                type_util::slot_value_t(&new_t, true)
            }
            TypeInner::UnionT(union_reason, rep) => {
                if !rep.is_optimized_finally() {
                    rep.optimize_enum_only(cx, |cx, ts| {
                        flow_typing_visitors::type_mapper::union_flatten(cx, ts.duped())
                    });
                }
                if rep.check_enum().is_some() {
                    l.dupe()
                } else {
                    flow_js_utils::map_union(
                        member,
                        cx,
                        &DepthTrace::rec_trace(trace),
                        rep,
                        union_reason.dupe(),
                    )?
                }
            }
            // An intersection comes whole, with its members concretized where it stands.
            TypeInner::IntersectionT(inter_reason, rep) => flow_js_utils::map_inter(
                member,
                cx,
                &DepthTrace::rec_trace(trace),
                rep,
                inter_reason.dupe(),
            )?,
            TypeInner::DefT(r, deref!(DefTInner::ObjT(o))) => Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::ObjT(Rc::new(ObjType {
                    flags: Flags {
                        react_dro: Some(dro.dupe()),
                        ..o.flags.clone()
                    },
                    ..(**o).clone()
                }))),
            )),
            TypeInner::DefT(r, deref!(DefTInner::ArrT(arr))) => Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::ArrT(Rc::new(match arr.deref() {
                    ArrType::TupleAT(data) => ArrType::TupleAT(Box::new(TupleATData {
                        react_dro: Some(dro.dupe()),
                        ..(**data).clone()
                    })),
                    ArrType::ArrayAT(data) => ArrType::ArrayAT(Box::new(ArrayATData {
                        react_dro: Some(dro.dupe()),
                        ..(**data).clone()
                    })),
                    ArrType::ROArrayAT(data) => ArrType::ROArrayAT(Box::new(ROArrayATData {
                        react_dro: Some(dro.dupe()),
                        ..(**data).clone()
                    })),
                }))),
            )),
            TypeInner::DefT(r, deref!(DefTInner::InstanceT(instance))) => {
                Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::InstanceT(Rc::new(InstanceT::new(
                        InstanceTInner {
                            inst: InstType::new(InstTypeInner {
                                inst_react_dro: Some(dro.dupe()),
                                ..instance.inst.deref().clone()
                            }),
                            ..instance.deref().deref().clone()
                        },
                    )))),
                ))
            }
            _ => l.dupe(),
        };
        tout.add(new_l);
    }
    Ok(())
}

/// Adds to `tout` the possible types of `t` made hook-like: a function that may have arbitrary
/// effects, or an object whose call is one, may be a hook, so it may be called where hooks are.
/// A type known only through its bound keeps its identity, with its bound made hook-like. `trace`
/// is that of the flow this runs in, if any.
pub(super) fn make_hooklike<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    for l in possible_concrete_types_for_hooklike(cx, env, trace, reason, t)? {
        let hooklike = hooklike_of_concrete(cx, env, trace, reason, &l)?;
        tout.add(hooklike);
    }
    Ok(())
}

/// A possible type of what `make_hooklike` makes hook-like, made hook-like. A union is made
/// hook-like member by member, as its members come concretized. The type of an optional slot,
/// which comes as it is, is made hook-like on its own, and the slot keeps its `undefined`.
fn hooklike_of_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    l: &Type,
) -> Result<Type, FlowJsException> {
    Ok(match l.deref() {
        TypeInner::UnionT(..) if let Some(t) = type_util::optional_slot_type(l) => {
            let t =
                tvar_resolver::collect_and_fully_resolve_where(cx, reason.dupe(), |cx, tout| {
                    make_hooklike(cx, env, trace.map(DepthTrace::rec_trace), reason, &t, tout)
                })?;
            type_util::slot_value_t(&t, true)
        }
        TypeInner::UnionT(_, rep) if rep.check_enum().is_some() => l.dupe(),
        TypeInner::UnionT(union_reason, rep) => {
            let members = rep
                .members_iter()
                .map(|member| {
                    let member_reason = type_util::reason_of_t(member);
                    let hooklike = hooklike_of_concrete(cx, env, trace, member_reason, member)?;
                    Ok(tvar_resolver::mk_fully_resolved_of_types(
                        cx,
                        member_reason.dupe(),
                        vec![hooklike],
                    ))
                })
                .collect::<Result<Vec<_>, FlowJsException>>()?;
            type_util::union_of_ts(union_reason.dupe(), members, None)
        }
        TypeInner::DefT(r, def_t)
            if let DefTInner::ObjT(obj) = def_t.deref()
                && let Some(id) = obj.call_t =>
        {
            match hooklike_function(&cx.find_call(id)) {
                Some(call) => {
                    let call_t = Some(cx.make_call_prop(call));
                    Type::new(TypeInner::DefT(
                        r.dupe(),
                        DefT::new(DefTInner::ObjT(Rc::new(ObjType {
                            call_t,
                            ..(**obj).clone()
                        }))),
                    ))
                }
                None => l.dupe(),
            }
        }
        _ => hooklike_function(l).unwrap_or_else(|| l.dupe()),
    })
}

/// The function `t`, possibly polymorphic, as a function that may be a hook, if it may have
/// arbitrary effects.
fn hooklike_function(t: &Type) -> Option<Type> {
    let TypeInner::DefT(r, def_t) = t.deref() else {
        return None;
    };
    match def_t.deref() {
        DefTInner::FunT(s, funtype) if funtype.effect_ == ReactEffectType::ArbitraryEffect => {
            Some(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::FunT(
                    s.dupe(),
                    Rc::new(FunType {
                        effect_: ReactEffectType::AnyEffect,
                        ..(**funtype).clone()
                    }),
                )),
            )))
        }
        DefTInner::PolyT(poly) => {
            let t_out = hooklike_function(&poly.t_out)?;
            Some(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                    t_out,
                    ..(**poly).clone()
                }))),
            )))
        }
        _ => None,
    }
}

pub(super) fn pick_use_op(env: &FlowJsEnv, op1: &UseOp, op2: &UseOp) -> UseOp {
    use flow_typing_type::type_::FrameUseOp;
    use flow_typing_type::type_::FunCallData;
    use flow_typing_type::type_::FunCallMethodData;
    use flow_typing_type::type_::RootUseOp;
    use flow_typing_type::type_::VirtualFrameUseOp;
    use flow_typing_type::type_::VirtualRootUseOp;
    use flow_typing_type::type_::fold_use_op;
    use flow_typing_type::type_::root_of_use_op;

    let ignore_root_virtual = |root: &RootUseOp| -> bool {
        match root {
            VirtualRootUseOp::UnknownUse => true,
            VirtualRootUseOp::Speculation { .. } => {
                // If we are speculating then a Speculation use_op should be considered
                // "opaque". If we are not speculating then Speculation use_ops that escaped
                // (through benign tvars) should be ignored.
                //
                // Ideally we could replace the Speculation use_ops on benign tvars with their
                // underlying use_op after speculation ends.
                !env.speculating()
            }
            _ => false,
        }
    };
    let ignore_root = |op: &UseOp| -> bool { ignore_root_virtual(root_of_use_op(op)) };
    if ignore_root(op1) {
        return op2.dupe();
    }

    let root_of_op2 = root_of_use_op(op2);
    let should_replace = fold_use_op(
        op2,
        // If the root of the previous use_op is UnknownUse and our alternate
        // use_op does not have an UnknownUse root then we use our
        // alternate use_op.
        |root| ignore_root_virtual(root),
        &|should_replace: bool, frame: &FrameUseOp| -> bool {
            match frame {
                // If the use was added to an implicit type param then we want to use
                // our alternate if the implicit type param use_op chain is inside
                // the implicit type param instantiation. Since we can't directly compare
                // abstract locations, we determine whether to do this using a heuristic
                // based on the 'locality' of the use_op root.
                VirtualFrameUseOp::ImplicitTypeParam(..) if !should_replace => match root_of_op2 {
                    VirtualRootUseOp::FunCall(deref!(FunCallData { local, .. }))
                    | VirtualRootUseOp::FunCallMethod(deref!(FunCallMethodData { local, .. })) => {
                        *local
                    }
                    VirtualRootUseOp::AssignVar { .. }
                    | VirtualRootUseOp::Coercion(_)
                    | VirtualRootUseOp::DeleteVar { .. }
                    | VirtualRootUseOp::DeleteProperty(..)
                    | VirtualRootUseOp::FunImplicitReturn(..)
                    | VirtualRootUseOp::FunReturnStatement { .. }
                    | VirtualRootUseOp::GetExport(..)
                    | VirtualRootUseOp::GetProperty(..)
                    | VirtualRootUseOp::IndexedTypeAccess(..)
                    | VirtualRootUseOp::InferBoundCompatibilityCheck { .. }
                    | VirtualRootUseOp::EvalMappedType(..)
                    | VirtualRootUseOp::SetProperty(..)
                    | VirtualRootUseOp::UpdateProperty(..)
                    | VirtualRootUseOp::JSXCreateElement(..)
                    | VirtualRootUseOp::ObjectAddComputedProperty { .. }
                    | VirtualRootUseOp::ObjectSpread { .. }
                    | VirtualRootUseOp::ObjectRest { .. }
                    | VirtualRootUseOp::ObjectChain { .. }
                    | VirtualRootUseOp::TypeApplication { .. }
                    | VirtualRootUseOp::MakeReadOnly { .. }
                    | VirtualRootUseOp::Speculation(..)
                    | VirtualRootUseOp::InitField { .. } => true,
                    VirtualRootUseOp::Cast { .. }
                    | VirtualRootUseOp::SwitchRefinementCheck(..)
                    | VirtualRootUseOp::ClassExtendsCheck(..)
                    | VirtualRootUseOp::ClassMethodDefinition { .. }
                    | VirtualRootUseOp::ClassImplementsCheck(
                        deref!(ClassImplementsCheckData { .. }),
                    )
                    | VirtualRootUseOp::ClassOwnProtoCheck(..)
                    | VirtualRootUseOp::ConformToCommonInterface(..)
                    | VirtualRootUseOp::MergedDeclaration(..)
                    | VirtualRootUseOp::DeclareComponentRef { .. }
                    | VirtualRootUseOp::GeneratorYield { .. }
                    | VirtualRootUseOp::ReactCreateElementCall(..)
                    | VirtualRootUseOp::ReactGetIntrinsic { .. }
                    | VirtualRootUseOp::RecordCreate(..)
                    | VirtualRootUseOp::TypeGuardIncompatibility(..)
                    | VirtualRootUseOp::RenderTypeInstantiation { .. }
                    | VirtualRootUseOp::ComponentRestParamCompatibility(..)
                    | VirtualRootUseOp::PositiveTypeGuardConsistency(..)
                    | VirtualRootUseOp::AssertionFunctionConsistency(..)
                    | VirtualRootUseOp::ArraySpread(..)
                    | VirtualRootUseOp::GeneratorReturn(..)
                    | VirtualRootUseOp::ConditionalType(..)
                    | VirtualRootUseOp::OpaqueTypeBound(..)
                    | VirtualRootUseOp::TypeParamDefault(..)
                    | VirtualRootUseOp::ForOf(..)
                    | VirtualRootUseOp::UnknownUse => false,
                },
                VirtualFrameUseOp::UnifyFlip if !should_replace => match root_of_op2 {
                    VirtualRootUseOp::TypeApplication { .. }
                    | VirtualRootUseOp::MakeReadOnly { .. } => true,
                    _ => should_replace,
                },
                _ => should_replace,
            }
        },
    );
    if should_replace {
        op1.dupe()
    } else {
        op2.dupe()
    }
}

pub(super) fn flow_use_op(env: &FlowJsEnv, op1: UseOp, u: UseT) -> UseT {
    use flow_typing_type::type_::VirtualRootUseOp;
    use flow_typing_type::type_::root_of_use_op;

    match root_of_use_op(&op1) {
        VirtualRootUseOp::UnknownUse => return u,
        VirtualRootUseOp::Speculation { .. } if !env.speculating() => return u,
        _ => {}
    }
    type_util::mod_use_op_of_use_t(|op2| pick_use_op(env, &op1, op2), &u)
}

pub(super) fn apply_method_action<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    use_op: UseOp,
    reason_call: Reason,
    this_arg: Type,
    action: &MethodAction<Cx>,
) -> Result<(), FlowJsException> {
    match action {
        MethodAction::CallM(
            deref!(CallMData {
                methodcalltype: app,
                return_hint,
                specialized_callee,
            }),
        ) => {
            let call = CallTData {
                use_op,
                reason: reason_call,
                call_action: Box::new(CallAction::Funcalltype(Box::new(call_of_method_app(
                    this_arg,
                    specialized_callee.clone(),
                    app.clone(),
                )))),
                return_hint: return_hint.clone(),
            };
            dispatch::call(cx, env, Some(trace), &call, l)
        }
        MethodAction::ChainM(
            deref!(ChainMData {
                exp_reason,
                lhs_reason,
                lhs_expression,
                methodcalltype: app,
                voided_out_collector,
                return_hint,
                specialized_callee,
            }),
        ) => crate::optional_chain_kit::run_with_env(
            cx,
            env,
            Some(trace),
            l,
            exp_reason,
            lhs_reason,
            lhs_expression,
            &ChainUpper::Call(Box::new(CallTData {
                use_op,
                reason: reason_call,
                call_action: Box::new(CallAction::Funcalltype(Box::new(call_of_method_app(
                    this_arg,
                    specialized_callee.clone(),
                    app.clone(),
                )))),
                return_hint: return_hint.clone(),
            })),
            voided_out_collector,
        ),
        MethodAction::NoMethodAction(prop_t) => {
            prop_t.add(l.dupe());
            Ok(())
        }
    }
}

/// Evaluates top-level `EvalT`s (including through non-implicit resolved
/// `OpenT`s) and unwraps non-implicit resolved `OpenT`s produced by those
/// evaluations. Used by `GetPropHelper::return_`, `perform_elem_action`,
/// `(AnnotT, ConcretizeT)`, and `(AnnotT, _)` so property/element reads and
/// annotated aliases do not rely on `reposition_inner` to force destructors.
/// When `concretize_seen` is given, stops at any tvar already in it and
/// records unwrapped tvars into it once an `EvalT` is evaluated. When no
/// `EvalT` is reached, returns `t` unchanged so callers preserve `OpenT`
/// wrappers such as cyclic tvars or `OpenT(EmptyT)`.
#[inline]
pub(super) fn eval_top_level_eval_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    concretize_seen: Option<&ConcretizeSeen>,
    t: Type,
) -> Result<Type, FlowJsException> {
    match t.deref() {
        TypeInner::EvalT { .. } => eval_top_level_eval_t_slow(cx, env, trace, concretize_seen, t),
        TypeInner::OpenT(tvar) if tvar.implicit_type_param().is_none() => {
            eval_top_level_eval_t_slow(cx, env, trace, concretize_seen, t)
        }
        _ => Ok(t),
    }
}

#[inline(never)]
fn eval_top_level_eval_t_slow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    concretize_seen: Option<&ConcretizeSeen>,
    t: Type,
) -> Result<Type, FlowJsException> {
    let mut inline_seen = [0i32; 8];
    let mut inline_len = 0usize;
    let mut overflow_seen: Option<flow_data_structure_wrapper::int_map::IntHashSet<i32>> = None;
    let unwrap_non_implicit =
        |cx: &mut Context<'cx>,
         t: &Type,
         inline_seen: &mut [i32; 8],
         inline_len: &mut usize,
         overflow_seen: &mut Option<flow_data_structure_wrapper::int_map::IntHashSet<i32>>|
         -> Type {
            let Some(seen) = concretize_seen else {
                return cx.find_resolved_non_implicit(t).into_type();
            };
            let mut cur = t.dupe();
            while let TypeInner::OpenT(tvar) = cur.deref()
                && tvar.implicit_type_param().is_none()
            {
                let id = tvar.id() as i32;
                if seen.contains(&id) {
                    break;
                }
                if let Some(set) = overflow_seen {
                    if !set.insert(id) {
                        break;
                    }
                } else if inline_seen[..*inline_len].contains(&id) {
                    break;
                } else if *inline_len < inline_seen.len() {
                    inline_seen[*inline_len] = id;
                    *inline_len += 1;
                } else {
                    let mut set: flow_data_structure_wrapper::int_map::IntHashSet<i32> =
                        inline_seen[..*inline_len].iter().copied().collect();
                    set.insert(id);
                    *overflow_seen = Some(set);
                }
                cur = cx.resolve_tvar(id);
            }
            cur
        };

    let mut cur = unwrap_non_implicit(
        cx,
        &t,
        &mut inline_seen,
        &mut inline_len,
        &mut overflow_seen,
    );
    if !matches!(cur.deref(), TypeInner::EvalT { .. }) {
        return Ok(t);
    }
    let orig = t;
    let mut evaluated = false;
    let mut eval_env = env.dupe();
    let mut eval_trace = trace;
    while let TypeInner::EvalT {
        type_: root,
        defer_use_t,
        id: eval_id,
    } = cur.deref()
    {
        let Some(next_env) = eval_env.push_eval_unless_loop(eval_id) else {
            if !evaluated && let Some(cached) = cx.get_evaluated(eval_id) {
                let unwrapped = unwrap_non_implicit(
                    cx,
                    &cached,
                    &mut inline_seen,
                    &mut inline_len,
                    &mut overflow_seen,
                );
                if !matches!(unwrapped.deref(), TypeInner::EvalT { .. }) {
                    cur = unwrapped;
                    evaluated = true;
                }
            }
            break;
        };
        eval_env = next_env;
        let TypeDestructorTInner(use_op_prime, orig_reason, d) = defer_use_t.deref();
        eval_trace = DepthTrace::rec_trace(eval_trace);
        let next = eval_helpers::mk_type_destructor(
            cx,
            &eval_env,
            eval_trace,
            use_op_prime.dupe(),
            orig_reason,
            root,
            d,
            eval_id.dupe(),
        )?;
        evaluated = true;
        cur = unwrap_non_implicit(
            cx,
            &next,
            &mut inline_seen,
            &mut inline_len,
            &mut overflow_seen,
        );
    }
    if evaluated {
        if let Some(seen) = concretize_seen {
            if let Some(set) = overflow_seen {
                for id in set {
                    seen.insert(id);
                }
            } else {
                for &id in &inline_seen[..inline_len] {
                    seen.insert(id);
                }
            }
        }
        Ok(cur)
    } else {
        Ok(orig)
    }
}

pub(super) fn perform_elem_action<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    restrict_deletes: bool,
    reason_op: &Reason,
    l: &Type,
    value: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    match (action, restrict_deletes) {
        (ElemAction::ReadElem(deref!(ReadElemData { tout, .. })), _) => {
            let loc = reason_op.loc().dupe();
            let value = reposition(cx, env, Some(trace), loc, None, None, value.dupe())?;
            let value = eval_top_level_eval_t(cx, env, trace, None, value)?;
            tout.add(value);
        }
        (
            ElemAction::WriteElem(
                deref!(WriteElemData {
                    tin,
                    mode: SetMode::Assign,
                    ..
                }),
            ),
            _,
        )
        | (
            ElemAction::WriteElem(
                deref!(WriteElemData {
                    tin,
                    mode: SetMode::Delete,
                    ..
                }),
            ),
            true,
        ) => {
            rec_flow_t(cx, env, trace, use_op.dupe(), (tin, value))?;
        }
        (
            ElemAction::WriteElem(
                deref!(WriteElemData {
                    tin,
                    mode: SetMode::Delete,
                    ..
                }),
            ),
            false,
        ) => {
            // Ok to delete arbitrary elements on arrays, not OK for tuples
            rec_flow_t(
                cx,
                env,
                trace,
                use_op.dupe(),
                (tin, &void::make(reason_of_t(value).dupe())),
            )?;
        }
        (ElemAction::CallElem(reason_call, action), _) => {
            apply_method_action(
                cx,
                env,
                trace,
                value,
                use_op,
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
    }
    Ok(())
}

// builtins, contd.

pub(super) fn get_builtin_typeapp<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    use_desc: Option<bool>,
    x: &str,
    targs: Vec<Type>,
) -> Type {
    let t = flow_js_utils::lookup_builtin_type_with_env(cx, env, x, reason.dupe());
    let use_desc = use_desc.unwrap_or(false);
    // The code being checked applies the builtin.
    let strictness_kind = cx.type_strictness_kind();
    type_util::typeapp(false, use_desc, reason.dupe(), t, targs, strictness_kind)
}

pub(super) fn get_builtin_react_typeapp<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    use_desc: Option<bool>,
    purpose: ExpectedModulePurpose,
    targs: Vec<Type>,
) -> Result<Type, FlowJsException> {
    let t = flow_js_utils::import_export_utils::get_implicitly_imported_react_type_with_env(
        cx,
        env,
        reason.loc().dupe(),
        &|cx, reason, t| {
            singleton_concrete_type(
                ConcretizationKind::ConcretizeForImportsExports,
                cx,
                env,
                trace,
                &reason,
                &t,
            )
        },
        purpose,
    )?;
    let use_desc = use_desc.unwrap_or(false);
    // The code being checked applies the React type.
    let strictness_kind = cx.type_strictness_kind();
    Ok(type_util::typeapp(
        false,
        use_desc,
        reason.dupe(),
        t,
        targs,
        strictness_kind,
    ))
}

/// Specialize a polymorphic class, make an instance of the specialized class.
pub(super) fn mk_typeapp_instance_annot<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    from_value: bool,
    use_desc: Option<bool>,
    c: &Type,
    ts: Rc<[Type]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    let use_desc = use_desc.unwrap_or(false);
    let collector = type_collector::TypeCollector::create();
    dispatch::specialize(
        cx,
        env,
        trace.clone(),
        &Specialization {
            use_op,
            reason: reason_op.dupe(),
            reason2: reason_tapp.dupe(),
            mode: SpecializeMode::Expand {
                targs: Some(ts),
                tout: collector.dupe(),
            },
            from_value,
            strictness_kind,
        },
        c,
    )?;
    let t = collector
        .union_opt(reason_tapp.dupe())
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason_tapp));
    if from_value {
        Ok(t)
    } else {
        let reason_type = type_util::reason_of_t(c);
        mk_instance_raw(
            cx,
            env,
            None,
            trace,
            reason_tapp,
            use_desc,
            reason_type,
            true,
            &t,
            strictness_kind,
        )
    }
}

pub(super) fn mk_typeapp_instance<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    from_value: bool,
    c: &Type,
    ts: Rc<[Type]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    let collector = type_collector::TypeCollector::create();
    dispatch::specialize(
        cx,
        env,
        trace.clone(),
        &Specialization {
            use_op,
            reason: reason_op.dupe(),
            reason2: reason_tapp.dupe(),
            mode: SpecializeMode::Expand {
                targs: Some(ts),
                tout: collector.dupe(),
            },
            from_value,
            strictness_kind,
        },
        c,
    )?;
    let t = collector
        .union_opt(reason_tapp.dupe())
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason_tapp));
    if from_value {
        Ok(t)
    } else {
        let reason_type = type_util::reason_of_t(c);
        mk_instance_source(
            cx,
            env,
            TypeTKind::InstanceKind,
            trace,
            reason_tapp,
            reason_type,
            true,
            &t,
            strictness_kind,
        )
    }
}

pub(super) fn mk_typeapp_instance_of_poly<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    from_value: bool,
    id: poly::Id,
    tparams_loc: ALoc,
    xs: Vec1<TypeParam>,
    t: &Type,
    ts: Rc<[Type]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    let t = FlowJs::mk_typeapp_of_poly_with_env(
        cx,
        env,
        trace,
        use_op,
        reason_op,
        reason_tapp,
        id,
        tparams_loc,
        xs,
        t,
        ts,
        strictness_kind,
    )?;
    if from_value {
        Ok(t)
    } else {
        mk_instance_raw(
            cx,
            env,
            None,
            Some(trace),
            reason_tapp,
            false,
            reason_tapp,
            true,
            &t,
            strictness_kind,
        )
    }
}

pub(super) fn mk_instance<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    type_t_kind: Option<TypeTKind>,
    trace: Option<DepthTrace>,
    instance_reason: &Reason,
    use_desc: bool,
    c: &Type,
) -> Result<Type, FlowJsException> {
    // The code being checked writes the reference.
    let strictness_kind = cx.type_strictness_kind();
    mk_instance_raw(
        cx,
        env,
        type_t_kind,
        trace,
        instance_reason,
        use_desc,
        instance_reason,
        false,
        c,
        strictness_kind,
    )
}

pub(super) fn mk_instance_source<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    type_t_kind: TypeTKind,
    trace: Option<DepthTrace>,
    instance_reason: &Reason,
    reason_type: &Reason,
    from_typeapp: bool,
    c: &Type,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    // this part is similar to making a runtime value
    let instances = type_collector::TypeCollector::create();
    value_to_type_reference(
        cx,
        env,
        trace,
        &unknown_use(),
        reason_type,
        type_t_kind,
        from_typeapp,
        strictness_kind,
        None,
        c,
        &instances,
    )?;
    let t = instances
        .union_opt(instance_reason.dupe())
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(instance_reason));
    Ok(tvar_resolver::mk_fully_resolved_of_type(
        cx,
        instance_reason.dupe(),
        t,
    ))
}

/// Adds to `tout` the types that the value `t` stands for where it is referenced as a type
/// ([value_to_type_reference_transform]): a class value stands for its instances, a type alias for
/// its type, and so on. A reference without type arguments to a definition whose type parameters
/// all have defaults applies it to them, under `strictness_kind`, the strictness of the code that
/// writes the reference. Where `from_typeapp`, the value is an expanded type application, whose
/// definition is checked where the application is written, so it is not reported again. Where
/// `this_t` is set, a this-abstracted class or interface binds `this` to it instead of fixing
/// `this` to itself (used for interface `extends` and class/record `implements`). `trace` is that
/// of the flow this runs in, if any.
pub(super) fn value_to_type_reference<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    kind: TypeTKind,
    from_typeapp: bool,
    strictness_kind: TypeStrictnessKind,
    this_t: Option<&Type>,
    t: &Type,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    for l in possible_concrete_types_for_value_to_type_reference(cx, env, trace, reason_op, t)? {
        match l.deref() {
            TypeInner::DefT(reason_tapp, def_t)
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams_loc,
                        tparams,
                        t_out,
                        id,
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
                    && !(kind == TypeTKind::RenderTypeKind
                        && matches!(
                            t_out.deref(),
                            TypeInner::DefT(_, deref!(DefTInner::ReactAbstractComponentT(_)))
                        ))
                    && let Ok(tparams) = Vec1::try_from_vec(tparams.to_vec())
                    && tparams.iter().all(|tp| tp.default.is_some()) =>
            {
                // Treat missing type args the same as empty type args (Foo = Foo<>) when all
                // parameters have defaults. Otherwise, fall through to EMissingTypeArgs.
                let trace = trace.map_or_else(DepthTrace::unit_trace, DepthTrace::rec_trace);
                let t = FlowJs::mk_typeapp_of_poly_with_env(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason_op,
                    reason_tapp,
                    id.dupe(),
                    tparams_loc.dupe(),
                    tparams,
                    t_out,
                    Rc::from([]),
                    strictness_kind,
                )?;
                value_to_type_reference(
                    cx,
                    env,
                    Some(trace),
                    use_op,
                    reason_op,
                    kind,
                    from_typeapp,
                    strictness_kind,
                    this_t,
                    &t,
                    tout,
                )?;
            }
            _ => {
                tout.add(
                    flow_js_utils::value_to_type_reference_transform::run_on_concrete_type_with_env(
                        cx,
                        env,
                        use_op.dupe(),
                        reason_op,
                        kind,
                        from_typeapp,
                        this_t,
                        l,
                    )?,
                );
            }
        }
    }
    Ok(())
}

pub(super) fn mk_instance_raw<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    type_t_kind: Option<TypeTKind>,
    trace: Option<DepthTrace>,
    instance_reason: &Reason,
    use_desc: bool,
    reason_type: &Reason,
    from_typeapp: bool,
    c: &Type,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    // Make an annotation
    let type_t_kind = type_t_kind.unwrap_or(TypeTKind::InstanceKind);
    let source = mk_instance_source(
        cx,
        env,
        type_t_kind,
        trace,
        instance_reason,
        reason_type,
        from_typeapp,
        c,
        strictness_kind,
    )?;
    Ok(Type::new(TypeInner::AnnotT(
        instance_reason.dupe(),
        source,
        use_desc,
    )))
}

pub(super) fn instance_lookup_kind<'cx>(
    cx: &mut Context<'cx>,
    reason_op: &Reason,
    method_accessible: bool,
    instance_t: &Type,
    propref: &PropRef,
    lookup_action: LookupAction,
    strictness_kind: TypeStrictnessKind,
) -> LookupKind {
    match propref {
        PropRef::Named {
            name,
            from_indexed_access,
            ..
        } if !from_indexed_access || flow_js_utils::is_munged_prop_name(cx, name) => {
            LookupKind::Strict(instance_t.dupe())
        }
        _ => {
            let propref = propref.clone();
            let reason_op = reason_op.dupe();
            let lookup_default_second = LookupDefaultResult::Lookup(Box::new(LookupData {
                reason: reason_op.dupe(),
                lookup_kind: Box::new(LookupKind::Strict(instance_t.dupe())),
                indexer_fallback: None,
                try_ts_on_failure: Rc::from([]),
                propref: Box::new(propref.clone()),
                lookup_action: Box::new(lookup_action),
                ids: None,
                chain: Chain::new(),
                method_accessible,
                ignore_dicts: false,
                strictness_kind,
            }));
            let lookup_default = (instance_t.dupe(), lookup_default_second);
            LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
                Some(lookup_default),
                None,
            )))
        }
    }
}

/// The statics of the classes whose instance type is `instance`.
pub(super) fn get_statics<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    instance: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    let statics = type_collector::TypeCollector::create();
    let instances = possible_concrete_types(
        ConcretizationKind::ConcretizeForStatics,
        cx,
        env,
        trace,
        reason_op,
        instance,
    )?;
    for l in &instances {
        match l.deref() {
            TypeInner::DefT(_, deref!(DefTInner::InstanceT(inst_t))) => {
                statics.add(reposition_reason(
                    cx,
                    env,
                    trace,
                    reason_op,
                    false,
                    &inst_t.static_,
                )?);
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                statics.add(flow_js_utils::any_result(l, reason_op.dupe()));
            }
            TypeInner::ObjProtoT(_) => {
                statics.add(reposition_reason(cx, env, trace, reason_op, false, l)?);
            }
            TypeInner::IntersectionT(_, rep) => {
                let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        let statics = statics.dupe();
                        let spec_use_op = spec_use_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            get_statics(cx, env, trace, &spec_use_op, reason_op, member)?
                                .into_iter()
                                .for_each(|t| statics.add(t));
                            Ok(())
                        }) as _
                    })
                    .collect();
                let no_match_statics = statics.dupe();
                let any = any_t::at(AnySource::AnyError(None), reason_of_t(l).loc().dupe());
                speculation_kit::try_custom(
                    cx,
                    env,
                    Some(use_op.dupe()),
                    None,
                    Some(Box::new(move |_, _| {
                        no_match_statics.add(any);
                        Ok(())
                    })),
                    reason_op.loc().dupe(),
                    cases,
                )?;
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        l,
                        IncompatibleUpperData {
                            loc: reason_op.loc().dupe(),
                            kind: UpperKind::IncompatibleGetStaticsT,
                        },
                        Some(use_op.dupe()),
                    ),
                )?;
                statics.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(l).loc().dupe(),
                ));
            }
        }
    }
    Ok(statics.collect_to_vec())
}

/// Reposition `t` to `reason` for immediate flow/concretization, unwrapping top-level `OpenT`
/// wrappers (except implicit type parameters and cycles).
pub(super) fn reposition_reason<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    use_desc: bool,
    t: &Type,
) -> Result<Type, FlowJsException> {
    let loc = reason.loc().dupe();
    let desc = if use_desc {
        Some(reason.desc(false))
    } else {
        None
    };
    let annot_loc = reason.annot_loc().map(|l| l.dupe());
    reposition_inner(cx, env, trace, loc, desc, annot_loc, true, t.dupe())
}

/// Set the position of `t`, preserving top-level `OpenT` wrappers for value/binding callers.
pub(super) fn reposition<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    loc: ALoc,
    desc: Option<Option<&ReasonDesc>>,
    annot_loc: Option<ALoc>,
    t: Type,
) -> Result<Type, FlowJsException> {
    reposition_inner(cx, env, trace, loc, desc, annot_loc, false, t)
}

pub(super) fn reposition_for_flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    loc: ALoc,
    desc: Option<Option<&ReasonDesc>>,
    annot_loc: Option<ALoc>,
    t: Type,
) -> Result<Type, FlowJsException> {
    reposition_inner(cx, env, trace, loc, desc, annot_loc, true, t)
}

fn reposition_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    loc: ALoc,
    desc: Option<Option<&ReasonDesc>>,
    annot_loc: Option<ALoc>,
    unwrap_open: bool,
    t: Type,
) -> Result<Type, FlowJsException> {
    if cx.no_reposition() {
        return Ok(t);
    }
    use std::ops::Deref;
    use std::rc::Rc;

    use flow_data_structure_wrapper::int_map::IntHashMap;
    use flow_typing_type::type_::CanonicalRendersForm;
    use flow_typing_type::type_::DefT as DefTType;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::NominalType;
    use flow_typing_type::type_::NominalTypeInner;
    use flow_typing_type::type_::constraint::Constraints;
    use flow_typing_type::type_::constraint::forcing_state::ForcingState;
    use flow_typing_type::type_::empty_t;
    use flow_typing_type::type_::nominal;
    use flow_typing_type::type_::open_tvar;
    use flow_typing_type::type_util::mod_reason_of_t;

    let mod_reason = |reason: Reason| -> Reason {
        match desc {
            Some(d) => Reason::new(d.cloned(), loc.dupe()),
            None => reason.reposition_and_opt_annotate(loc.dupe(), annot_loc.dupe()),
        }
    };

    fn recurse<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        desc: Option<Option<&ReasonDesc>>,
        unwrap_open: bool,
        mod_reason: &dyn Fn(Reason) -> Reason,
        seen: &mut IntHashMap<i32, Option<Type>>,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let r = tvar.reason();
                let id = tvar.id() as i32;
                let implicit = if !matches!(desc, Some(Some(_))) {
                    tvar.implicit_type_param().duped()
                } else {
                    None
                };
                let with_implicit = |t: Type| -> Type {
                    if let Some(implicit) = implicit.dupe()
                        && let TypeInner::OpenT(tv) = t.deref()
                    {
                        Type::new(TypeInner::OpenT(
                            tv.with_implicit_type_param(Some(implicit)),
                        ))
                    } else {
                        t
                    }
                };
                if let Some(slot) = seen.get_mut(&id) {
                    return Ok(slot
                        .get_or_insert_with(|| {
                            let reason = mod_reason(r.dupe());
                            with_implicit(flow_typing_tvar::mk_resolved(
                                cx,
                                reason.dupe(),
                                empty_t::why(reason),
                            ))
                        })
                        .dupe());
                }
                let known_placeholder_free =
                    matches!(cx.find_constraints(id), Constraints::FullyResolved(_))
                        && matches!(*cx.typing_mode(), TypingMode::CheckingMode)
                        && !env.in_implicit_instantiation()
                        && !env.speculating();
                let inner_t = cx.resolve_tvar(id);
                seen.insert(id, None);
                let t_prime = recurse(
                    cx,
                    env,
                    trace,
                    desc,
                    unwrap_open,
                    mod_reason,
                    seen,
                    &inner_t,
                );
                let cycle = seen.remove(&id).flatten();
                let t_prime = t_prime?;
                match cycle {
                    Some(tvar) => {
                        let constraints = if !known_placeholder_free
                            && flow_js_utils::tvar_visitors::has_placeholders(cx, &t_prime)
                        {
                            Constraints::Resolved(t_prime)
                        } else {
                            Constraints::FullyResolved(ForcingState::of_non_lazy_t(t_prime))
                        };
                        cx.set_constraints(open_tvar(&tvar).id() as i32, constraints);
                        Ok(tvar)
                    }
                    None => {
                        if unwrap_open && implicit.is_none() {
                            return Ok(t_prime);
                        }
                        let reason = mod_reason(r.dupe());
                        Ok(with_implicit(if known_placeholder_free {
                            flow_typing_tvar::mk_fully_resolved(cx, reason, t_prime)
                        } else {
                            tvar_resolver::mk_fully_resolved_of_type(cx, reason, t_prime)
                        }))
                    }
                }
            }
            TypeInner::EvalT {
                type_: root,
                defer_use_t,
                id: eval_id,
            } => {
                let TypeDestructorTInner(use_op_prime, orig_reason, d) = defer_use_t.deref();
                let eval_trace = match trace {
                    None => DepthTrace::unit_trace(),
                    Some(t) => DepthTrace::rec_trace(t),
                };
                recursion_check::check(cx, eval_trace)?;
                let evaluated = eval_helpers::mk_type_destructor(
                    cx,
                    env,
                    eval_trace,
                    use_op_prime.dupe(),
                    orig_reason,
                    root,
                    d,
                    eval_id.dupe(),
                )?;
                recurse(
                    cx,
                    env,
                    Some(eval_trace),
                    desc,
                    unwrap_open,
                    mod_reason,
                    seen,
                    &evaluated,
                )
            }
            TypeInner::UnionT(r, rep) => {
                let r = mod_reason(r.dupe());
                let rep = rep.try_ident_map_reasons(|inner_t| {
                    recurse(cx, env, trace, desc, false, mod_reason, seen, inner_t)
                })?;
                Ok(Type::new(TypeInner::UnionT(r, rep)))
            }
            TypeInner::NominalT {
                reason: r,
                nominal_type,
            } => {
                let r = mod_reason(r.dupe());
                let underlying_t = match &nominal_type.underlying_t {
                    nominal::UnderlyingT::FullyOpaque => nominal_type.underlying_t.clone(),
                    nominal::UnderlyingT::OpaqueWithLocal { t: inner_t } => {
                        let t_prime =
                            recurse(cx, env, trace, desc, false, mod_reason, seen, inner_t)?;
                        if Type::ptr_eq(inner_t, &t_prime) {
                            nominal_type.underlying_t.clone()
                        } else {
                            nominal::UnderlyingT::OpaqueWithLocal { t: t_prime }
                        }
                    }
                    nominal::UnderlyingT::CustomError(
                        deref!(nominal::CustomErrorData {
                            t: inner_t,
                            custom_error_loc,
                        }),
                    ) => {
                        let t_prime =
                            recurse(cx, env, trace, desc, false, mod_reason, seen, inner_t)?;
                        if Type::ptr_eq(inner_t, &t_prime) {
                            nominal_type.underlying_t.clone()
                        } else {
                            nominal::UnderlyingT::CustomError(Box::new(nominal::CustomErrorData {
                                t: t_prime,
                                custom_error_loc: custom_error_loc.dupe(),
                            }))
                        }
                    }
                };
                let lower_t = option_utils::try_ident_map(
                    |lt| recurse(cx, env, trace, desc, false, mod_reason, seen, lt),
                    Type::ptr_eq,
                    nominal_type.lower_t.dupe(),
                )?;
                let upper_t = if matches!(
                    nominal_type.nominal_id,
                    nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(
                        _
                    ))
                ) {
                    nominal_type.upper_t.dupe()
                } else {
                    option_utils::try_ident_map(
                        |ut| recurse(cx, env, trace, desc, false, mod_reason, seen, ut),
                        Type::ptr_eq,
                        nominal_type.upper_t.dupe(),
                    )?
                };
                Ok(Type::new(TypeInner::NominalT {
                    reason: r,
                    nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                        nominal_id: nominal_type.nominal_id.clone(),
                        underlying_t,
                        lower_t,
                        upper_t,
                        nominal_type_args: nominal_type.nominal_type_args.dupe(),
                    })),
                }))
            }
            TypeInner::DefT(r, def_t)
                if let DefTInner::RendersT(renders_form, existing_elem) = def_t.deref()
                    && let CanonicalRendersForm::StructuralRenders {
                        renders_variant,
                        renders_structural_type: inner_t,
                    } = renders_form.deref() =>
            {
                let r = mod_reason(r.dupe());
                let new_form = Rc::new(CanonicalRendersForm::StructuralRenders {
                    renders_variant: *renders_variant,
                    renders_structural_type: recurse(
                        cx, env, trace, desc, false, mod_reason, seen, inner_t,
                    )?,
                });
                Ok(Type::new(TypeInner::DefT(
                    r,
                    DefTType::new(DefTInner::RendersT(new_form, existing_elem.dupe())),
                )))
            }
            _ => Ok(mod_reason_of_t(mod_reason, t)),
        }
    }

    recurse(
        cx,
        env,
        trace,
        desc,
        unwrap_open,
        &mod_reason,
        &mut IntHashMap::default(),
        &t,
    )
}

pub(super) fn get_builtin_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    use_desc: Option<bool>,
    x: &str,
) -> Result<Type, FlowJsException> {
    let t = flow_js_utils::lookup_builtin_type_with_env(cx, env, x, reason.dupe());
    let use_desc = use_desc.unwrap_or(false);
    mk_instance(cx, env, None, trace, reason, use_desc, &t)
}

pub(super) fn get_builtin_react_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    use_desc: Option<bool>,
    purpose: ExpectedModulePurpose,
) -> Result<Type, FlowJsException> {
    let t = flow_js_utils::import_export_utils::get_implicitly_imported_react_type_with_env(
        cx,
        env,
        reason.loc().dupe(),
        &|cx, reason, t| {
            singleton_concrete_type(
                ConcretizationKind::ConcretizeForImportsExports,
                cx,
                env,
                trace,
                &reason,
                &t,
            )
        },
        purpose,
    )?;
    let use_desc = use_desc.unwrap_or(false);
    mk_instance(cx, env, None, trace, reason, use_desc, &t)
}

/// Flows with `flow` what a render type of structural type `t` renders, out of the renders world:
/// a `React.MixedElement` for the render type of a component or an intrinsic, and a `React.Node`
/// for anything else. `any` flows nothing where `short_circuits_any` says it fits trivially.
pub(super) fn exit_renders<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    renders_reason: &Reason,
    t: &Type,
    short_circuits_any: bool,
    flow: impl Fn(&mut Context<'cx>, &FlowJsEnv, DepthTrace, &Type) -> Result<(), FlowJsException>
    + Copy,
) -> Result<(), FlowJsException> {
    // Render types and intersections come out of this concretization whole.
    for l in
        possible_concrete_types_for_enum_exhaustive_check(cx, env, Some(trace), renders_reason, t)?
    {
        match l.deref() {
            TypeInner::DefT(
                _,
                deref!(DefTInner::RendersT(
                    deref!(
                        CanonicalRendersForm::IntrinsicRenders(_)
                            | CanonicalRendersForm::NominalRenders { .. }
                    ),
                    _
                )),
            ) => {
                let mixed_element = get_builtin_react_type(
                    cx,
                    env,
                    Some(trace),
                    renders_reason,
                    None,
                    ExpectedModulePurpose::ReactModuleForReactMixedElementType,
                )?;
                flow(cx, env, trace, &mixed_element)?;
            }
            TypeInner::DefT(
                r,
                deref!(DefTInner::RendersT(
                    deref!(CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type,
                    }),
                    _
                )),
            ) => {
                exit_renders(
                    cx,
                    env,
                    DepthTrace::rec_trace(trace),
                    r,
                    renders_structural_type,
                    short_circuits_any,
                    flow,
                )?;
            }
            TypeInner::IntersectionT(_, rep) => {
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            exit_renders(
                                cx,
                                env,
                                DepthTrace::rec_trace(trace),
                                renders_reason,
                                member,
                                short_circuits_any,
                                flow,
                            )
                        }) as _
                    })
                    .collect();
                speculation_kit::try_custom(
                    cx,
                    env,
                    None,
                    None,
                    None,
                    renders_reason.loc().dupe(),
                    cases,
                )?;
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) if short_circuits_any => {}
            _ => {
                let node = get_builtin_react_type(
                    cx,
                    env,
                    Some(trace),
                    renders_reason,
                    None,
                    ExpectedModulePurpose::ReactModuleForReactNodeType,
                )?;
                flow(cx, env, trace, &node)?;
            }
        }
    }
    Ok(())
}

/// Flows each member of the union `rep` into `u`. A concretization whose caller goes on with the
/// types it reaches leaves the members to its caller instead, where the union stands among them
/// (see `DeferredUnion`).
pub(super) fn flow_all_in_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    rep: &union_rep::UnionRep,
    u: &UseT,
) -> Result<(), FlowJsException> {
    if let UseTInner::ConcretizeT(data) = u.deref()
        && env.defer_union(&data.collector, |env| DeferredUnion {
            rep: rep.dupe(),
            u: u.dupe(),
            env,
            trace,
            stuck_bound_flows: cx.stuck_bound_flows().to_vec(),
            running_bound_flows: cx.running_bound_flows().clone(),
            expanding_type_apps: data.seen.expanding_type_apps(),
        })
    {
        return Ok(());
    }
    flow_js_utils::iter_union(
        |cx, trace, (t, u)| rec_flow(cx, env, *trace, (t, u)),
        (),
        |_, _| (),
        cx,
        &trace,
        rep,
        u,
    )
}

pub(super) fn call_args_iter<E, F: FnMut(&Type) -> Result<(), E>>(
    mut f: F,
    args: &[CallArg],
) -> Result<(), E> {
    for arg in args {
        match arg.deref() {
            CallArgInner::Arg(t) | CallArgInner::SpreadArg(deref!((t, _))) => f(t)?,
        }
    }
    Ok(())
}

// Wrapper functions around __flow that manage traces. Use these functions for
// all recursive calls in the implementation of __flow.

// Call __flow while embedding traces. Typically this is used in code that
// simplifies a constraint to generate subconstraints: the current trace is
// "pushed" when recursing into the subconstraints, so that when we finally hit
// an error and walk back, we can know why the particular constraints that
// caused the immediate error were generated.
pub(super) fn rec_flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    (t1, t2): (&Type, &UseT),
) -> Result<(), FlowJsException> {
    __flow(cx, env, (t1, t2), DepthTrace::rec_trace(trace))
}

pub(super) fn rec_flow_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (t1, t2): (&Type, &Type),
) -> Result<(), FlowJsException> {
    sub_t(cx, env, DepthTrace::rec_trace(trace), use_op, t1, t2)
}

// Ideally this function would not be required: either we call `flow` from
// outside without a trace (see below), or we call one of the functions above
// with a trace. However, there are some functions that need to call __flow,
// which are themselves called both from outside and inside (with or without
// traces), so they call this function instead.
pub(super) fn flow_opt<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    (t1, t2): (&Type, &UseT),
) -> Result<(), FlowJsException> {
    let trace = match trace {
        None => DepthTrace::unit_trace(),
        Some(trace) => DepthTrace::rec_trace(trace),
    };
    __flow(cx, env, (t1, t2), trace)
}

/// Flows the values of one slot into another. An optional slot holds `undefined` anyway, so only
/// the type of the first slot is checked against it, and a slot of the same type fits.
pub(super) fn flow_slot<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    (t1, optional1): (&Type, bool),
    (t2, optional2): (&Type, bool),
) -> Result<(), FlowJsException> {
    if optional2 && t1.ptr_eq(t2) {
        return Ok(());
    }
    let values = if optional2 {
        t1.dupe()
    } else {
        type_util::slot_value_t(t1, optional1)
    };
    flow_opt(
        cx,
        env,
        trace,
        (
            &values,
            &type_util::slot_use_t(use_op, t2.dupe(), optional2),
        ),
    )
}

enum RecursionLimitUseOpPlacement {
    Keep,
    LocOnly(ALoc),
    Drop,
}

fn value_ref_loc(value: &ValueReference<ALoc>) -> &ALoc {
    match value {
        ValueReference::Expression(expression) => &expression.loc,
        ValueReference::Type(type_ref) => &type_ref.loc,
    }
}

fn strip_frames_for_recursion_limit(use_op: &UseOp) -> Option<UseOp> {
    let mut cur = use_op;
    loop {
        match cur.deref() {
            VirtualUseOpInner::Frame(frame, inner)
                if matches!(
                    frame,
                    VirtualFrameUseOp::FunParam(deref!(FunParamData { n, .. })) if *n >= 1
                ) && matches!(
                    inner.deref(),
                    VirtualUseOpInner::Op(
                        VirtualRootUseOp::FunCall(..) | VirtualRootUseOp::FunCallMethod(..)
                    )
                ) =>
            {
                return Some(cur.dupe());
            }
            VirtualUseOpInner::Frame(_, inner) => {
                cur = inner;
            }
            VirtualUseOpInner::Op(root) => match root {
                VirtualRootUseOp::UnknownUse => return None,
                VirtualRootUseOp::Speculation(inner) => {
                    cur = inner;
                }
                _ => return Some(cur.dupe()),
            },
        }
    }
}

/// Checks that every location `unwrap_use_ops` can report for `use_op` belongs to
/// `cx.file()`. Cross-file `EvalT` destructors and locationless roots are dropped so
/// they cannot misplace errors, drop errors in `[declarations]`, or panic with
/// `NoSource`. Roots whose messages/explanations assume a type incompatibility are
/// reduced to their location in `cx.file()`.
fn recursion_limit_use_op_placement(
    cx: &Context<'_>,
    use_op: &UseOp,
) -> RecursionLimitUseOpPlacement {
    let in_current_file = |loc: &ALoc| loc.source() == Some(cx.file());
    let keep_if_current = |loc: &ALoc| {
        if in_current_file(loc) {
            RecursionLimitUseOpPlacement::Keep
        } else {
            RecursionLimitUseOpPlacement::Drop
        }
    };
    let loc_only_if_current = |loc: &ALoc| {
        if in_current_file(loc) {
            RecursionLimitUseOpPlacement::LocOnly(loc.dupe())
        } else {
            RecursionLimitUseOpPlacement::Drop
        }
    };

    match use_op.deref() {
        VirtualUseOpInner::Frame(frame, inner) => match (frame, inner.deref()) {
            (
                VirtualFrameUseOp::FunParam(deref!(FunParamData { n, .. })),
                VirtualUseOpInner::Op(root),
            ) => match root {
                VirtualRootUseOp::FunCall(deref!(FunCallData { op, fn_, args, .. })) => {
                    let arg_loc = if (*n as usize) >= 1 && (*n as usize) <= args.len() {
                        value_ref_loc(&args[(*n as usize) - 1])
                    } else {
                        op.loc()
                    };
                    if in_current_file(arg_loc)
                        && in_current_file(op.loc())
                        && in_current_file(value_ref_loc(fn_))
                    {
                        RecursionLimitUseOpPlacement::Keep
                    } else {
                        RecursionLimitUseOpPlacement::Drop
                    }
                }
                VirtualRootUseOp::FunCallMethod(
                    deref!(FunCallMethodData { op, prop, args, .. }),
                ) => {
                    let arg_loc = if (*n as usize) >= 1 && (*n as usize) <= args.len() {
                        value_ref_loc(&args[(*n as usize) - 1])
                    } else {
                        op.loc()
                    };
                    if in_current_file(arg_loc)
                        && in_current_file(op.loc())
                        && in_current_file(prop.loc())
                    {
                        RecursionLimitUseOpPlacement::Keep
                    } else {
                        RecursionLimitUseOpPlacement::Drop
                    }
                }
                _ => RecursionLimitUseOpPlacement::Drop,
            },
            _ => RecursionLimitUseOpPlacement::Drop,
        },
        VirtualUseOpInner::Op(root) => match root {
            VirtualRootUseOp::UnknownUse | VirtualRootUseOp::Speculation(_) => {
                RecursionLimitUseOpPlacement::Drop
            }
            VirtualRootUseOp::ObjectAddComputedProperty { op }
            | VirtualRootUseOp::ObjectChain { op }
            | VirtualRootUseOp::DeclareComponentRef { op } => keep_if_current(op.loc()),
            VirtualRootUseOp::ObjectRest(data) => keep_if_current(&data.op_loc),
            VirtualRootUseOp::ObjectSpread { op }
            | VirtualRootUseOp::FunReturnStatement { value: op }
            | VirtualRootUseOp::GeneratorYield { value: op }
            | VirtualRootUseOp::GetExport(op)
            | VirtualRootUseOp::GetProperty(op)
            | VirtualRootUseOp::ReactGetIntrinsic { literal: op } => {
                keep_if_current(value_ref_loc(op))
            }
            VirtualRootUseOp::AssignVar { init, .. } => {
                let init_loc = match init {
                    AssignVarInit::Expression(expression) => &expression.loc,
                    AssignVarInit::Type(deref!(ValueTypeReferenceData { loc, .. })) => loc,
                };
                keep_if_current(init_loc)
            }
            VirtualRootUseOp::DeleteVar { var } => keep_if_current(&var.loc),
            VirtualRootUseOp::InitField(deref!(InitFieldData { op, .. })) => {
                keep_if_current(op.loc())
            }
            VirtualRootUseOp::Cast { lower, .. } => keep_if_current(&lower.loc),
            VirtualRootUseOp::ClassExtendsCheck(deref!(ClassExtendsCheckData { def_loc, .. }))
            | VirtualRootUseOp::ClassMethodDefinition(
                deref!(ClassMethodDefinitionData { def_loc, .. }),
            ) => keep_if_current(def_loc),
            VirtualRootUseOp::ClassImplementsCheck(
                deref!(ClassImplementsCheckData { def, .. }),
            ) => keep_if_current(&def.loc),
            VirtualRootUseOp::ClassOwnProtoCheck(
                deref!(ClassOwnProtoCheckData {
                    own_loc,
                    proto_loc,
                    ..
                }),
            ) => match (own_loc, proto_loc) {
                (Some(loc), _) | (None, Some(loc)) => keep_if_current(loc),
                (None, None) => RecursionLimitUseOpPlacement::Drop,
            },
            VirtualRootUseOp::Coercion(deref!(CoercionData { from, .. })) => {
                keep_if_current(&from.loc)
            }
            VirtualRootUseOp::ConformToCommonInterface(
                deref!(ConformToCommonInterfaceData { self_sig_loc, .. }),
            ) => loc_only_if_current(self_sig_loc),
            VirtualRootUseOp::MergedDeclaration(
                deref!(MergedDeclarationData { current_decl, .. }),
            ) => loc_only_if_current(current_decl.loc()),
            VirtualRootUseOp::FunCall(deref!(FunCallData { op, fn_, .. })) => {
                if in_current_file(op.loc()) && in_current_file(value_ref_loc(fn_)) {
                    RecursionLimitUseOpPlacement::Keep
                } else {
                    RecursionLimitUseOpPlacement::Drop
                }
            }
            VirtualRootUseOp::FunCallMethod(deref!(FunCallMethodData { op, prop, .. })) => {
                if in_current_file(op.loc()) && in_current_file(prop.loc()) {
                    RecursionLimitUseOpPlacement::Keep
                } else {
                    RecursionLimitUseOpPlacement::Drop
                }
            }
            VirtualRootUseOp::RenderTypeInstantiation { render_type } => {
                keep_if_current(render_type.loc())
            }
            VirtualRootUseOp::FunImplicitReturn(deref!(FunImplicitReturnData { upper, .. })) => {
                keep_if_current(upper.loc())
            }
            VirtualRootUseOp::IndexedTypeAccess(
                deref!(IndexedTypeAccessData { index_loc, .. }),
            ) => keep_if_current(index_loc),
            VirtualRootUseOp::InferBoundCompatibilityCheck { bound, .. } => {
                keep_if_current(bound.loc())
            }
            VirtualRootUseOp::JSXCreateElement(
                deref!(JSXCreateElementData { op, component, .. }),
            )
            | VirtualRootUseOp::ReactCreateElementCall(
                deref!(ReactCreateElementCallData { op, component, .. }),
            ) => {
                if in_current_file(op.loc()) && in_current_file(component.loc()) {
                    RecursionLimitUseOpPlacement::Keep
                } else {
                    RecursionLimitUseOpPlacement::Drop
                }
            }
            VirtualRootUseOp::RecordCreate(
                deref!(RecordCreateData {
                    op,
                    constructor,
                    ..
                }),
            ) => {
                if in_current_file(op.loc()) && in_current_file(&constructor.loc) {
                    RecursionLimitUseOpPlacement::Keep
                } else {
                    RecursionLimitUseOpPlacement::Drop
                }
            }
            VirtualRootUseOp::TypeApplication { type_ } => {
                let type_loc = match type_ {
                    TypeApplicationTarget::Reason(reason) => reason.loc(),
                    TypeApplicationTarget::Typeof(deref!(TypeofApplicationData { reason, .. })) => {
                        reason.loc()
                    }
                };
                keep_if_current(type_loc)
            }
            VirtualRootUseOp::MakeReadOnly { loc } => keep_if_current(loc.as_ref()),
            VirtualRootUseOp::SetProperty(deref!(SetPropertyData { lhs, value, .. })) => {
                if in_current_file(lhs.loc()) && in_current_file(&value.loc) {
                    RecursionLimitUseOpPlacement::Keep
                } else {
                    RecursionLimitUseOpPlacement::Drop
                }
            }
            VirtualRootUseOp::UpdateProperty(deref!(PropertyOpData { lhs, .. }))
            | VirtualRootUseOp::DeleteProperty(deref!(PropertyOpData { lhs, .. })) => {
                keep_if_current(lhs.loc())
            }
            VirtualRootUseOp::SwitchRefinementCheck(
                deref!(SwitchRefinementCheckData { test, .. }),
            ) => keep_if_current(test),
            VirtualRootUseOp::EvalMappedType(
                deref!(EvalMappedTypeData {
                    mapped_type_loc,
                    ..
                }),
            ) => keep_if_current(mapped_type_loc),
            VirtualRootUseOp::TypeGuardIncompatibility(
                deref!(TypeGuardIncompatibilityData { guard_type_loc, .. }),
            ) => keep_if_current(guard_type_loc),
            VirtualRootUseOp::ComponentRestParamCompatibility(
                deref!(ComponentRestParamCompatibilityData { rest_param_loc, .. }),
            ) => loc_only_if_current(rest_param_loc),
            VirtualRootUseOp::PositiveTypeGuardConsistency(
                deref!(PositiveTypeGuardConsistencyData {
                    return_expression,
                    ..
                }),
            ) => loc_only_if_current(&return_expression.loc),
            VirtualRootUseOp::AssertionFunctionConsistency(
                deref!(AssertionFunctionConsistencyData { exit_reason, .. }),
            ) => loc_only_if_current(exit_reason.loc()),
            VirtualRootUseOp::OpaqueTypeBound(deref!((lower_loc, _))) => {
                loc_only_if_current(lower_loc)
            }
            VirtualRootUseOp::ArraySpread(loc)
            | VirtualRootUseOp::GeneratorReturn(loc)
            | VirtualRootUseOp::ForOf(loc)
            | VirtualRootUseOp::ConditionalType(loc) => loc_only_if_current(loc),
            VirtualRootUseOp::TypeParamDefault(deref!((default_loc, _))) => {
                loc_only_if_current(default_loc)
            }
        },
    }
}

pub(super) fn pick_recursion_limit_loc(cx: &Context<'_>, first: &Reason, second: &Reason) -> ALoc {
    let (primary, fallback) = flow_js_utils::ordered_reasons(cx, (first.dupe(), second.dupe()));
    if primary.loc().source().is_some() {
        primary.loc().dupe()
    } else {
        fallback.loc().dupe()
    }
}

pub(super) fn add_recursion_limit_error<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    loc: ALoc,
    use_op: Option<UseOp>,
) -> Result<(), FlowJsException> {
    let msg = match use_op.and_then(|op| strip_frames_for_recursion_limit(&op)) {
        Some(op) => match recursion_limit_use_op_placement(cx, &op) {
            RecursionLimitUseOpPlacement::Keep => {
                ErrorMessage::ERecursionLimitWithUseOp(Box::new(ERecursionLimitWithUseOpData {
                    loc,
                    use_op: op,
                }))
            }
            RecursionLimitUseOpPlacement::LocOnly(override_loc) => {
                ErrorMessage::ERecursionLimit(override_loc)
            }
            RecursionLimitUseOpPlacement::Drop => ErrorMessage::ERecursionLimit(loc),
        },
        None => ErrorMessage::ERecursionLimit(loc),
    };
    flow_js_utils::add_output_with_env(cx, env, msg)
}

/// Externally visible function for subtyping.
/// Calls internal entry point and traps runaway recursion.
pub(super) fn flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (lower, upper): (&Type, &UseT),
) -> Result<(), FlowJsException> {
    if let UseTInner::UseT(use_op, t) = upper.deref() {
        return flow_t(cx, env, use_op.dupe(), (lower, t));
    }
    match flow_opt(cx, env, None, (lower, upper)) {
        Ok(()) => Ok(()),
        Err(FlowJsException::LimitExceeded) => {
            let rl = reason_of_t(lower).dupe();
            let use_op = type_util::use_op_of_use_t(upper);
            let ru = match use_op
                .as_ref()
                .and_then(flow_js_utils::primary_reason_of_use_op)
            {
                Some(reason) => reason,
                None => rl.dupe(),
            };
            let loc = pick_recursion_limit_loc(cx, &rl, &ru);
            add_recursion_limit_error(cx, env, loc, use_op)
        }
        Err(e) => Err(e),
    }
}

/// Checks that `t1` is a subtype of `t2` for the use `use_op` from outside the constraint system,
/// and traps runaway recursion.
pub(super) fn flow_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    (t1, t2): (&Type, &Type),
) -> Result<(), FlowJsException> {
    match sub_t(cx, env, DepthTrace::unit_trace(), use_op.dupe(), t1, t2) {
        Ok(()) => Ok(()),
        Err(FlowJsException::LimitExceeded) => {
            let rl = reason_of_t(t1).dupe();
            let ru = match flow_js_utils::primary_reason_of_use_op(&use_op) {
                Some(reason) => reason,
                None => reason_of_t(t2).dupe(),
            };
            let loc = pick_recursion_limit_loc(cx, &ru, &rl);
            add_recursion_limit_error(cx, env, loc, Some(use_op))
        }
        Err(e) => Err(e),
    }
}

pub(super) fn flow_p<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    lower: PropPolarityMismatchObject<&Type, ALoc>,
    upper: PropPolarityMismatchObject<&Type, ALoc>,
    propref: &PropRef,
    (prop1, prop2): (&PropertyType, &PropertyType),
) -> Result<(), FlowJsException> {
    subtyping_kit::rec_flow_p(
        cx, env, None, use_op, true, lower, upper, propref, prop1, prop2,
    )
}

// Wrapper functions around __unify that manage traces. Use these functions for
// all recursive calls in the implementation of __unify.
pub(super) fn rec_unify<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    unify_cause: UnifyCause,
    unify_any: Option<bool>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    let unify_any = unify_any.unwrap_or(false);
    __unify(
        cx,
        env,
        use_op,
        unify_cause,
        unify_any,
        t1,
        t2,
        DepthTrace::rec_trace(trace),
    )
}

pub(super) fn unify_opt<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    unify_cause: UnifyCause,
    unify_any: Option<bool>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    let trace = match trace {
        None => DepthTrace::unit_trace(),
        Some(trace) => DepthTrace::rec_trace(trace),
    };
    let unify_any = unify_any.unwrap_or(false);
    __unify(cx, env, use_op, unify_cause, unify_any, t1, t2, trace)
}

// Externally visible function for unification.
// Calls internal entry point and traps runaway recursion.
pub(super) fn unify<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: Option<UseOp>,
    unify_cause: UnifyCause,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    let use_op = use_op.unwrap_or_else(unknown_use);
    match unify_opt(
        cx,
        env,
        None,
        use_op.dupe(),
        unify_cause,
        Some(true),
        t1,
        t2,
    ) {
        Ok(()) => Ok(()),
        Err(FlowJsException::LimitExceeded) => {
            let loc = pick_recursion_limit_loc(cx, reason_of_t(t1), reason_of_t(t2));
            add_recursion_limit_error(cx, env, loc, Some(use_op))
        }
        Err(e) => Err(e),
    }
}

pub(super) fn continue_<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
    cont: &Cont,
) -> Result<(), FlowJsException> {
    match cont {
        Cont::Lower(use_op, l) => rec_flow_t(cx, env, trace, use_op.dupe(), (l, t)),
        Cont::Upper(use_op, u) => rec_flow_t(cx, env, trace, use_op.dupe(), (t, u)),
        Cont::Collect(collector) => {
            collector.add(t.dupe());
            Ok(())
        }
        Cont::Concretize(u) => rec_flow(cx, env, trace, (t, u)),
    }
}

pub(super) fn continue_repos<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    use_desc: bool,
    t: &Type,
    cont: &Cont,
) -> Result<(), FlowJsException> {
    match cont {
        Cont::Lower(use_op, l) => {
            let repos_t = reposition_reason(cx, env, Some(trace), reason, use_desc, t)?;
            rec_flow_t(cx, env, trace, use_op.dupe(), (l, &repos_t))
        }
        Cont::Upper(use_op, u) => {
            let repos_t = reposition_reason(cx, env, Some(trace), reason, use_desc, t)?;
            rec_flow_t(cx, env, trace, use_op.dupe(), (&repos_t, u))
        }
        Cont::Collect(collector) => {
            collector.add(reposition_reason(
                cx,
                env,
                Some(trace),
                reason,
                use_desc,
                t,
            )?);
            Ok(())
        }
        Cont::Concretize(u) => {
            let repos_t = reposition_reason(cx, env, Some(trace), reason, use_desc, t)?;
            rec_flow(cx, env, trace, (&repos_t, u))
        }
    }
}

pub(super) fn type_app_variance_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    t_out: Option<&Type>,
    targs: Vec<(Type, Type)>,
    tparams_loc: ALoc,
    tparams: &Vec1<TypeParam>,
    strictness_kind: flow_typing_type::type_::TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    let minimum_arity = flow_js_utils::poly_minimum_arity(tparams);
    let maximum_arity = tparams.len();
    let arity_loc = tparams_loc;
    if targs.len() > maximum_arity {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::ETooManyTypeArgs(Box::new(ETooManyTypeArgsData {
                reason_tapp: flow_js_utils::instantiation_kit::type_arg_arity_target(
                    reason_tapp,
                    t_out,
                ),
                arity_loc,
                maximum_arity: maximum_arity as i32,
            })),
        )?;
    } else {
        let mut targs = VecDeque::from(targs);
        let mut map1 = FlowOrdMap::<SubstName, Type>::new();
        let mut map2 = FlowOrdMap::<SubstName, Type>::new();
        for tparam in tparams.iter() {
            let name = tparam.name.dupe();
            let default = &tparam.default;
            let polarity = tparam.polarity;
            let reason = &tparam.reason;
            let flow_targs = |cx: &mut Context<'cx>,
                              t1: &Type,
                              t2: &Type|
             -> Result<(), FlowJsException> {
                let use_op = UseOp::frame(
                    VirtualFrameUseOp::TypeArgCompatibility(Box::new(TypeArgCompatibilityData {
                        name: name.dupe(),
                        targ: reason.dupe(),
                        lower: reason_op.dupe(),
                        upper: reason_tapp.dupe(),
                        polarity: polarity.unwrap_or(Polarity::Neutral),
                    })),
                    use_op.dupe(),
                );
                match polarity {
                    Some(Polarity::Positive) => rec_flow_t(cx, env, trace, use_op, (t1, t2)),
                    Some(Polarity::Negative) => rec_flow_t(cx, env, trace, use_op, (t2, t1)),
                    None if strictness_kind.is_typescript_loose() => {
                        // TS treats unannotated tparam slots as covariant in instantiation,
                        // not invariant. Match that by doing a covariant subtype check in .ts
                        // instead of unification. An explicit `in out` stays invariant. The
                        // slots of a TypeScript alias only get here when they occur
                        // covariantly in it (`check_polarity::ts_alias_noncovariant_type_params`).
                        rec_flow_t(cx, env, trace, use_op, (t1, t2))
                    }
                    None | Some(Polarity::Neutral) => rec_unify(
                        cx,
                        env,
                        trace,
                        use_op,
                        UnifyCause::Uncategorized,
                        None,
                        t1,
                        t2,
                    ),
                }
            };
            match (default, targs.pop_front()) {
                (None, None) => {
                    // fewer arguments than params but no default
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::ETooFewTypeArgs(Box::new(ETooFewTypeArgsData {
                            reason_tapp: flow_js_utils::instantiation_kit::type_arg_arity_target(
                                reason_tapp,
                                t_out,
                            ),
                            arity_loc: arity_loc.dupe(),
                            minimum_arity: minimum_arity as i32,
                        })),
                    )?;
                }
                (Some(default), None) => {
                    let t1 = subst(cx, Some(use_op.dupe()), None, None, &map1, default.dupe());
                    let t2 = subst(cx, Some(use_op.dupe()), None, None, &map2, default.dupe());
                    flow_targs(cx, &t1, &t2)?;
                    map1.insert(name.dupe(), t1);
                    map2.insert(name.dupe(), t2);
                }
                (_, Some((t1, t2))) => {
                    flow_targs(cx, &t1, &t2)?;
                    map1.insert(name.dupe(), t1);
                    map2.insert(name.dupe(), t2);
                }
            }
        }
        assert!(targs.is_empty());
    }
    Ok(())
}

pub(super) fn possible_concrete_types<'cx>(
    kind: ConcretizationKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    let collector = type_collector::TypeCollector::create();
    let u = concretization_use(kind, reason, &collector);
    match trace {
        Some(trace) => rec_flow(cx, env, trace, (t, &u))?,
        None => flow(cx, env, (t, &u))?,
    }
    Ok(collector.collect_to_vec())
}

/// The use that concretizes what flows into it for `kind` into `collector`. Kept out of line, so
/// that the frame of `possible_concrete_types` does not hold it while nested concretizations recurse.
#[inline(never)]
fn concretization_use(
    kind: ConcretizationKind,
    reason: &Reason,
    collector: &type_collector::TypeCollector,
) -> UseT {
    UseT::new(UseTInner::ConcretizeT(Box::new(ConcretizeTData {
        reason: reason.dupe(),
        kind,
        seen: concretize_seen::ConcretizeSeen::new(),
        collector: collector.dupe(),
    })))
}

/// Goes on with `f` from each possible type of `t` for `kind`, in the order reached, under the env
/// and at the depth of the flow that reached it, as a use flowing in its place would have. When the
/// concretization fails, the types it reached before failing are gone on with first. A union the
/// concretization met is gone through one member at a time, each member gone on with before the
/// next flows into the concretization, as a use flowing in its place goes through a union and
/// stops at the first member it fails on in speculation. Once going on fails a speculation branch,
/// nothing more is concretized. After any other failure, the members left are still concretized
/// for the errors they report, but not gone on with, as when every type was reached before any was
/// gone on with.
pub(super) fn for_each_reached_concrete_type<'cx>(
    kind: ConcretizationKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    mut f: impl FnMut(&mut Context<'cx>, Reached) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let (reached, result) = reach_concrete_types(kind, cx, env, trace, reason, t);
    let mut items = reached.into_iter();
    let mut deferred = vec![];
    let mut gone_on = Ok(());
    loop {
        let reached = if deferred.is_empty() {
            match items.next() {
                Some(ReachedItem::Type(reached)) => reached,
                Some(ReachedItem::Union(union)) => {
                    deferred.push(DeferredLevel::Members(union, 0));
                    continue;
                }
                None => return gone_on.and(result),
            }
        } else {
            match next_deferred(cx, &mut deferred) {
                Some(Ok(reached)) => reached,
                Some(Err(e)) => return gone_on.and(Err(e)),
                None => continue,
            }
        };
        if gone_on.is_ok() {
            gone_on = f(cx, reached);
            if matches!(
                gone_on,
                Err(FlowJsException::Speculative(_) | FlowJsException::SpeculationSingletonError)
            ) {
                return gone_on;
            }
        }
    }
}

/// A union deferred by the concretization `for_each_reached_concrete_type` goes on from, or by the
/// flow of one of its members, with the index of its next member to flow; or what a member flowed
/// so far reached and is yet to be gone on with, with how its flow ended.
enum DeferredLevel {
    Members(Box<DeferredUnion>, usize),
    Items(
        <ReachedList as IntoIterator>::IntoIter,
        Result<(), FlowJsException>,
    ),
}

/// The next type reached by the members of the deferred unions in `deferred`, innermost last,
/// flowing them into their concretization as needed; the failure of a member's flow, which ends
/// the concretization; or `None` once they are all gone through. The unions a member reaches are
/// gone through on `deferred` rather than on the native stack, and this returns before the type is
/// gone on with, so that going on from deferred unions takes no more native stack than going on
/// from the types reached at once. Kept out of line, as the common walk defers no union.
#[cold]
#[inline(never)]
fn next_deferred<'cx>(
    cx: &mut Context<'cx>,
    deferred: &mut Vec<DeferredLevel>,
) -> Option<Result<Reached, FlowJsException>> {
    loop {
        let next = match deferred.last_mut()? {
            DeferredLevel::Members(union, next) => {
                let member = union.rep.members_iter().nth(*next).duped();
                match member {
                    Some(member) => {
                        *next += 1;
                        let (reached, result) = reach_deferred_member(cx, union, &member);
                        DeferredLevel::Items(reached.into_iter(), result)
                    }
                    None => {
                        deferred.pop();
                        continue;
                    }
                }
            }
            DeferredLevel::Items(items, _) => match items.next() {
                Some(ReachedItem::Type(reached)) => return Some(Ok(reached)),
                Some(ReachedItem::Union(union)) => DeferredLevel::Members(union, 0),
                None => {
                    if let Some(DeferredLevel::Items(_, Err(e))) = deferred.pop() {
                        return Some(Err(e));
                    }
                    continue;
                }
            },
        };
        deferred.push(next);
    }
}

/// The possible types of `t` for `kind` that `for_each_reached_concrete_type` goes on from, and
/// whether the concretization succeeded. Kept out of line, so that the frame of the concretization
/// is not on the stack while the caller goes on.
#[inline(never)]
fn reach_concrete_types<'cx>(
    kind: ConcretizationKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
) -> (ReachedList, Result<(), FlowJsException>) {
    let collector = type_collector::TypeCollector::create();
    let u = UseT::new(UseTInner::ConcretizeT(Box::new(ConcretizeTData {
        reason: reason.dupe(),
        kind,
        seen: concretize_seen::ConcretizeSeen::new(),
        collector: collector.dupe(),
    })));
    let env = env.reaching_types(&collector, true);
    let result = rec_flow(cx, &env, trace, (t, &u));
    (env.take_reached_types(), result)
}

/// What `member` of the union `deferred` reaches, flowing into the concretization that deferred it
/// in the windows open where the union was met, and whether its flow succeeded. Kept out of line,
/// as `reach_concrete_types` is.
#[inline(never)]
fn reach_deferred_member<'cx>(
    cx: &mut Context<'cx>,
    deferred: &DeferredUnion,
    member: &Type,
) -> (ReachedList, Result<(), FlowJsException>) {
    let env = &deferred.env;
    let seen = match deferred.u.deref() {
        UseTInner::ConcretizeT(data) => Some(&data.seen),
        _ => None,
    };
    let stuck_depth = cx.stuck_bound_flows().len();
    if let Some(entered) = deferred.stuck_bound_flows.get(stuck_depth..) {
        cx.stuck_bound_flows_mut().extend(entered.iter().cloned());
    }
    let running = std::mem::replace(
        cx.running_bound_flows_mut(),
        deferred.running_bound_flows.clone(),
    );
    let expanding_depth = seen.map_or(0, |seen| seen.expanding_type_app_depth());
    let expanding = deferred
        .expanding_type_apps
        .get(expanding_depth..)
        .unwrap_or_default();
    if let Some(seen) = seen {
        for app in expanding {
            seen.push_expanding_type_app(app.dupe());
        }
    }
    let result = rec_flow(cx, env, deferred.trace, (member, &deferred.u));
    if let Some(seen) = seen {
        for _ in expanding {
            seen.pop_expanding_type_app();
        }
    }
    *cx.running_bound_flows_mut() = running;
    cx.stuck_bound_flows_mut().truncate(stuck_depth);
    (env.take_reached_types(), result)
}

/// Repositions each possible type of `t` to `reason`, where it is used, and flows it into `u`
/// where it was reached, as a use flowing in its place would have.
pub(super) fn flow_repositioned_lower<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    u: &UseT,
) -> Result<(), FlowJsException> {
    for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForReposLower,
        cx,
        env,
        trace,
        reason,
        t,
        |cx, Reached { t, env, trace, .. }| match t.deref() {
            // The use of an implicitly instantiated type argument is under its frame.
            TypeInner::OpenT(tvar) => {
                let u = type_util::mod_use_op_of_use_t(
                    |op| {
                        UseOp::frame(
                            VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                            op.dupe(),
                        )
                    },
                    u,
                );
                let t = cx.resolve_tvar(tvar.id() as i32);
                flow_repositioned_lower(cx, &env, trace, reason, &t, &u)
            }
            _ => {
                let repos = reposition_reason(cx, &env, Some(trace), reason, false, &t)?;
                rec_flow(cx, &env, trace, (&repos, u))
            }
        },
    )
}

/// Flows `l` into each possible type of `t`, an upper bound, repositioned to `reason`, where it is
/// used, where that type was reached. The members of a union keep their own positions, each to be
/// repositioned as an annotation when `l` flows into it.
pub(super) fn flow_to_repositioned_upper<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    use_desc: bool,
    use_op: UseOp,
    l: &Type,
    t: &Type,
) -> Result<(), FlowJsException> {
    for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForReposUse,
        cx,
        env,
        trace,
        reason,
        t,
        |cx, Reached { t, env, trace, .. }| match t.deref() {
            // The use of an implicitly instantiated type argument is under its frame.
            TypeInner::OpenT(tvar) => {
                let use_op = UseOp::frame(
                    VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                    use_op.dupe(),
                );
                let t = cx.resolve_tvar(tvar.id() as i32);
                flow_to_repositioned_upper(cx, &env, trace, reason, use_desc, use_op, l, &t)
            }
            _ => {
                let u = repositioned_upper(cx, &env, trace, reason, use_desc, &t)?;
                rec_flow_t(cx, &env, trace, use_op.dupe(), (l, &u))
            }
        },
    )
}

/// `t`, a possible type of an upper bound, repositioned to `reason` as `flow_to_repositioned_upper`
/// does. Kept out of line, so that its frame is not on the stack while the lower bound flows into
/// the result.
#[inline(never)]
fn repositioned_upper<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    use_desc: bool,
    t: &Type,
) -> Result<Type, FlowJsException> {
    let repos_union = |r: &Reason, rep: &union_rep::UnionRep| {
        let in_implicit = env.in_implicit_instantiation();
        let rep = rep.ident_map(false, |t| annot(in_implicit, use_desc, t));
        let r = r
            .dupe()
            .reposition_and_opt_annotate(reason.loc().dupe(), reason.annot_loc().map(|l| l.dupe()));
        let r = if use_desc {
            r.replace_desc(reason.desc(true).cloned())
        } else {
            r
        };
        (r, rep)
    };
    match t.deref() {
        TypeInner::UnionT(r, rep) => {
            let (r, rep) = repos_union(r, rep);
            Ok(Type::new(TypeInner::UnionT(r, rep)))
        }
        TypeInner::DefT(r, def_t)
            if let DefTInner::RendersT(form, elem) = def_t.deref()
                && let CanonicalRendersForm::StructuralRenders {
                    renders_variant,
                    renders_structural_type,
                } = form.deref()
                && let TypeInner::UnionT(_, rep) = renders_structural_type.deref() =>
        {
            let (r, rep) = repos_union(r, rep);
            Ok(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::RendersT(
                    Rc::new(CanonicalRendersForm::StructuralRenders {
                        renders_variant: *renders_variant,
                        renders_structural_type: Type::new(TypeInner::UnionT(r, rep)),
                    }),
                    elem.dupe(),
                )),
            )))
        }
        _ => reposition_reason(cx, env, Some(trace), reason, use_desc, t),
    }
}

pub(super) fn singleton_concrete_type<'cx>(
    kind: ConcretizationKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    let types = possible_concrete_types(kind, cx, env, trace, reason, t)?;
    match types.len() {
        0 => Ok(empty_t::make(reason.dupe())),
        1 => Ok(types.into_iter().next().unwrap()),
        _ => {
            let mut iter = types.into_iter();
            let t1 = iter.next().unwrap();
            let t2 = iter.next().unwrap();
            let ts: Rc<[Type]> = iter.collect();
            Ok(Type::new(TypeInner::UnionT(
                reason.dupe(),
                union_rep::make(None, union_rep::UnionKind::UnknownKind, t1, t2, ts),
            )))
        }
    }
}

// Unwrap resolved tvars (and resolved [GenericT] bounds) to their solution
// without otherwise concretizing. Used as a local optimization by
// [evaluate_type_destructor_] so a resolved tvar is evaluated once to an
// annotation rather than getting a bound on both sides.
pub(super) fn drop_resolved<'cx>(cx: &mut Context<'cx>, t: &Type) -> Type {
    match t.deref() {
        TypeInner::OpenT(tvar) => {
            let resolved_t = cx.resolve_tvar(tvar.id() as i32);
            drop_resolved(cx, &resolved_t)
        }
        TypeInner::GenericT(
            deref!(GenericTData {
                reason,
                name,
                id: g_id,
                bound,
                no_infer,
            }),
        ) if let TypeInner::OpenT(tvar) = bound.deref() => {
            let resolved_t = cx.resolve_tvar(tvar.id() as i32);
            Type::new(TypeInner::GenericT(Box::new(GenericTData {
                reason: reason.dupe(),
                name: name.dupe(),
                id: g_id.clone(),
                bound: drop_resolved(cx, &resolved_t),
                no_infer: *no_infer,
            })))
        }
        _ => t.dupe(),
    }
}

pub(super) fn possible_concrete_types_for_optional_chain<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForOptionalChain,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_inspection<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForInspection,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn reached_concrete_types_for_inspection<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
    reached_concrete_types(
        ConcretizationKind::ConcretizeForInspection,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

fn reached_concrete_types<'cx>(
    kind: ConcretizationKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
    let collector = type_collector::TypeCollector::create();
    let u = UseT::new(UseTInner::ConcretizeT(Box::new(ConcretizeTData {
        reason: reason.dupe(),
        kind,
        seen: concretize_seen::ConcretizeSeen::new(),
        collector: collector.dupe(),
    })));
    let env = env.reaching_types(&collector, false);
    match trace {
        Some(trace) => rec_flow(cx, &env, trace, (t, &u))?,
        None => flow(cx, &env, (t, &u))?,
    }
    Ok(env
        .take_reached_types()
        .into_iter()
        .filter_map(|item| match item {
            ReachedItem::Type(reached) => Some(reached),
            ReachedItem::Union(_) => None,
        })
        .collect())
}

pub(super) fn possible_concrete_types_for_walk<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    markers: Arc<BTreeSet<SubstName>>,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForWalk(markers),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn reached_concrete_types_for_walk<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    markers: Arc<BTreeSet<SubstName>>,
) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
    reached_concrete_types(
        ConcretizationKind::ConcretizeForWalk(markers),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_class_extends<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    this_t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForClassExtends(this_t.dupe()),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_nullish_filter<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    filter: NullishFilter,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForNullishFilter(filter),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_react_kit<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForReactKit,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_hooklike<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForHooklike,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_enum_exhaustive_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForEnumExhaustiveCheck,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concrete_type_for_cjs_extract_named_exports_and_type_exports<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForCJSExtractNamedExportsAndTypeExports,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concretize_type_for_imports_exports<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForImportsExports,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_imports_exports<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForImportsExports,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concrete_type_for_inspection<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForInspection,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concrete_type_for_type_cast<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForTypeCast,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn add_specialized_callee_method_action(
    env: &FlowJsEnv,
    l: &Type,
    action: &MethodAction<Cx>,
) -> Result<(), FlowJsException> {
    match action {
        MethodAction::CallM(
            deref!(CallMData {
                specialized_callee,
                ..
            }),
        )
        | MethodAction::ChainM(
            deref!(ChainMData {
                specialized_callee,
                ..
            }),
        ) => {
            callee_recorder::add_callee(
                env,
                callee_recorder::Kind::All,
                l.dupe(),
                specialized_callee.as_ref(),
            );
            Ok(())
        }
        MethodAction::NoMethodAction(prop_t) => {
            prop_t.add(l.dupe());
            Ok(())
        }
    }
}

pub(super) fn possible_concrete_types_for_predicate<'cx>(
    predicate_concretizer_variant: PredicateConcretetizerVariant,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForPredicate(predicate_concretizer_variant),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_sentinel_prop_test<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForSentinelPropTest,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn all_possible_concrete_types<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(ConcretizationKind::ConcretizeAll, cx, env, trace, reason, t)
}

pub(super) fn possible_concrete_types_for_values<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForValues,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_constructor_return<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForConstructorReturn,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_mixin<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForMixin,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_get_proto<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForGetProto,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_arr_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForArrRest,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_this_specialize<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForThisSpecialize,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_value_to_type_reference<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForValueToTypeReference,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

/// Adds to `tout` the rest of the object `t` without the props of `rest`, for an object pattern
/// (`{a, ...rest}`) or a hint for one.
pub(super) fn obj_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason_op: &Reason,
    t: &Type,
    rest: &ObjRest,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    // At the top level, the depth of the supers of an instance is counted from here, and the
    // recursion limit is reported as a top-level flow reports it.
    let Some(trace) = trace else {
        return match obj_rest(
            cx,
            env,
            Some(DepthTrace::dummy_trace()),
            reason_op,
            t,
            rest,
            tout,
        ) {
            Err(FlowJsException::LimitExceeded) => {
                let reason = reason_of_t(t);
                let loc = pick_recursion_limit_loc(cx, reason, reason);
                add_recursion_limit_error(cx, env, loc, None)
            }
            result => result,
        };
    };
    for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForObjRest(rest.dupe()),
        cx,
        env,
        trace,
        reason_op,
        t,
        |cx,
         Reached {
             t: l, env, trace, ..
         }| { obj_rest_of_concrete(cx, &env, trace, reason_op, &l, rest, tout) },
    )
}

/// Adds to `tout` the rest of `l`, which the concretization for an object rest reached, under the
/// env where it was reached. The super of an instance and the members of an intersection are
/// concretized from there, so a super that expands into a growing type application is cut off.
fn obj_rest_of_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason_op: &Reason,
    l: &Type,
    rest: &ObjRest,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    match l.deref() {
        // Objects can be copied.
        TypeInner::DefT(reason_obj, deref!(DefTInner::ObjT(o))) => {
            let props_tmap = o.props_tmap.dupe();
            let obj_kind = &o.flags.obj_kind;
            let guard_key = ObjRestGuardKey {
                loc: reason_obj.loc().dupe(),
                def_loc: reason_obj.def_loc().dupe(),
                annot_loc: reason_obj.annot_loc().map(Dupe::dupe),
                props: cx.find_props(props_tmap.dupe()),
                obj_kind: obj_kind.clone(),
            };
            const_fold_expansion::guard_obj_rest(cx, rest.id, guard_key, |cx, count| {
                match count {
                    0 => {
                        let rest_obj = flow_js_utils::objt_to_obj_rest(
                            cx,
                            env,
                            props_tmap.dupe(),
                            obj_kind.clone(),
                            reason_op,
                            reason_obj,
                            &rest.props,
                            rest.literal,
                            rest.strictness_kind,
                        )?;
                        tout.add(rest_obj);
                    }
                    _ => {}
                }
                Ok::<(), FlowJsException>(())
            })?;
        }
        TypeInner::DefT(reason, deref!(DefTInner::InstanceT(inst_t))) => {
            let inst = &inst_t.inst;
            // Spread fields from super into an object
            let super_ = reposition_reason(cx, env, Some(trace), reason, false, &inst_t.super_)?;
            let obj_super = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_op.dupe(),
                |cx, tvar| {
                    obj_rest(
                        cx,
                        env,
                        Some(trace),
                        reason_op,
                        &super_,
                        &ObjRest {
                            props: rest.props.dupe(),
                            id: flow_common::reason::mk_id() as i32,
                            literal: rest.literal,
                            strictness_kind: rest.strictness_kind,
                        },
                        tvar,
                    )
                },
            )?;
            let o = flow_js_utils::objt_to_obj_rest(
                cx,
                env,
                inst.own_props.dupe(),
                ObjKind::Exact,
                reason_op,
                reason,
                &rest.props,
                rest.literal,
                rest.strictness_kind,
            )?;
            // Combine super and own props.
            let obj_name = match reason.desc(true) {
                Some(VirtualReasonDesc::RType(name) | VirtualReasonDesc::RIdentifier(name)) => {
                    Some(name.dupe())
                }
                _ => None,
            };
            let use_op = UseOp::op(VirtualRootUseOp::ObjectRest(Box::new(ObjectRestData {
                op_loc: reason_op.loc().dupe(),
                obj_name,
            })));
            let spread_target = object::spread::Target::Value {
                make_seal: obj_type::mk_seal(false, false),
                strictness_kind: rest.strictness_kind,
                literal: ObjLiteral::of_literal(rest.literal),
            };
            let spread_state = object::spread::State {
                todo_rev: flow_data_structure_wrapper::list::FlowOcamlList::unit(
                    object::spread::Operand::Type(o, None),
                ),
                acc: flow_data_structure_wrapper::list::FlowOcamlList::new(),
                spread_id: flow_common::reason::mk_id() as i32,
                union_t: None,
                curr_resolve_idx: 0,
                curr_operand_loc: None,
            };
            object_kit::spread_with_env(
                cx,
                env,
                trace,
                use_op,
                reason_op,
                &spread_target,
                spread_state,
                &obj_super,
                tout,
            )?;
        }
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            tout.add(flow_js_utils::any_result(l, reason_op.dupe()));
        }
        TypeInner::ObjProtoT(_) => {
            tout.add(obj_type::mk_with_proto_and_strictness(
                cx,
                reason_op.dupe(),
                ObjKind::Exact,
                None,
                None,
                None,
                l.dupe(),
                rest.strictness_kind,
                ObjLiteral::of_literal(rest.literal),
            ));
        }
        TypeInner::DefT(
            _,
            deref!(DefTInner::NullT(_) | DefTInner::VoidT(_) | DefTInner::TsVoidT),
        ) => {
            tout.add(obj_type::mk_with_proto_and_strictness(
                cx,
                reason_op.dupe(),
                ObjKind::Exact,
                None,
                None,
                None,
                Type::new(TypeInner::ObjProtoT(reason_op.dupe())),
                rest.strictness_kind,
                ObjLiteral::of_literal(rest.literal),
            ));
        }
        // A type known only through its bound keeps its identity, with the rest of its bound.
        _ if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l) => {
            narrow_bound(
                cx,
                env,
                trace,
                reason,
                &bound,
                &bounded_id,
                &|| Narrowing::ObjRest(reason_op.dupe(), rest.dupe()),
                &|cx, bound_env, repos_bound, narrowed| {
                    obj_rest(
                        cx,
                        bound_env,
                        Some(trace),
                        reason_op,
                        repos_bound,
                        &ObjRest {
                            props: rest.props.dupe(),
                            id: flow_common::reason::mk_id() as i32,
                            literal: rest.literal,
                            strictness_kind: rest.strictness_kind,
                        },
                        narrowed,
                    )
                },
                Cont::Collect(tout.dupe()),
            )?;
        }
        // The rest of an intersection is the rest of the first of its members that has one.
        TypeInner::IntersectionT(r, rep) => {
            let cases = rep
                .members_iter()
                .map(|member| {
                    let member = member.dupe();
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        let member_tout = type_collector::TypeCollector::create();
                        // Each member takes its own rest, so the expansion guard of a member that
                        // failed does not stop the next one.
                        let member_rest = ObjRest {
                            props: rest.props.dupe(),
                            id: flow_common::reason::mk_id() as i32,
                            literal: rest.literal,
                            strictness_kind: rest.strictness_kind,
                        };
                        obj_rest(
                            cx,
                            env,
                            Some(trace),
                            reason_op,
                            &member,
                            &member_rest,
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
                None,
                None,
                Some(Box::new(move |_, _| {
                    tout.add(any);
                    Ok(())
                })),
                reason_op.loc().dupe(),
                cases,
            )?;
        }
        _ => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: reason_op.loc().dupe(),
                        kind: UpperKind::IncompatibleObjRestT,
                    },
                    None,
                ),
            )?;
            tout.add(any_t::at(
                AnySource::AnyError(None),
                reason_of_t(l).loc().dupe(),
            ));
        }
    }
    Ok(())
}

/// Adds to `protos` the prototype of `t`, as `Object.getPrototypeOf` or the `__proto__` getter
/// returns it.
pub(super) fn get_proto<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason_op: &Reason,
    t: &Type,
    protos: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    let add_repositioned = |cx: &mut Context<'cx>, proto_t: &Type| -> Result<(), FlowJsException> {
        protos.add(reposition_for_flow(
            cx,
            env,
            trace,
            reason_op.loc().dupe(),
            None,
            None,
            proto_t.dupe(),
        )?);
        Ok(())
    };
    for l in possible_concrete_types_for_get_proto(cx, env, trace, reason_op, t)? {
        match l.deref() {
            // TODO: Fix for InstanceT (and ClassT).
            // The __proto__ object of an instance is an ObjT having the properties in
            // insttype.methods_tmap, not the super instance.
            TypeInner::DefT(_, deref!(DefTInner::InstanceT(inst_t))) => {
                add_repositioned(cx, &inst_t.super_)?;
            }
            TypeInner::DefT(_, deref!(DefTInner::ObjT(obj))) => {
                add_repositioned(cx, &obj.proto_t)?;
            }
            TypeInner::ObjProtoT(_) => protos.add(null::why(reason_op.dupe())),
            TypeInner::FunProtoT(reason) => protos.add(Type::new(TypeInner::ObjProtoT(
                reason.dupe().reposition(reason_op.loc().dupe()),
            ))),
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                protos.add(flow_js_utils::untyped_any_result(&l, reason_op.dupe()));
            }
            TypeInner::IntersectionT(reason, rep) => {
                let cases = rep
                    .members_iter()
                    .map(|member| {
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            let member_protos = type_collector::TypeCollector::create();
                            get_proto(cx, env, trace, reason_op, member, &member_protos)?;
                            (member_protos.collect_to_vec().into_iter())
                                .for_each(|proto| protos.add(proto));
                            Ok(())
                        }) as _
                    })
                    .collect();
                let any = any_t::at(AnySource::AnyError(None), reason.loc().dupe());
                speculation_kit::try_custom(
                    cx,
                    env,
                    None,
                    None,
                    Some(Box::new(move |_, _| {
                        protos.add(any);
                        Ok(())
                    })),
                    reason_op.loc().dupe(),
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
                            loc: reason_op.loc().dupe(),
                            kind: UpperKind::IncompatibleUnclassified(FlowSmolStr::new_inline(
                                "GetProtoT",
                            )),
                        },
                        None,
                    ),
                )?;
                protos.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(&l).loc().dupe(),
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn possible_concrete_types_for_unused_promise_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForUnusedPromiseCheck,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_super_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    members: type_collector::MemberCollector,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForSuperCheck(members),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_extends<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForExtends,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_operators_checking<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForOperatorsChecking,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concrete_type_for_operators_checking<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForOperatorsChecking,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_spread<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForSpread,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_union_resolution<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForUnionResolution,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_type_destructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForTypeDestructor,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_lower_bounds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForLowerBounds,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_object_assign<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForObjectAssign,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_object_values<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForObjectValues(use_op),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    include_symbols: bool,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForKeys {
            use_op,
            include_symbols,
        },
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_has_own_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForHasOwnProp(use_op),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_elem<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    indexer_key: Option<Type>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForElem {
            use_op,
            indexer_key,
        },
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_dict_key<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    include_symbols: bool,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForDictKey { include_symbols },
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_to_string<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    orig_t: Option<&Type>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForToString(orig_t.duped()),
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_destructuring<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForDestructuring,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_default_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
    keep_opaque: bool,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForDefaultProps { keep_opaque },
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_computed_object_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForComputedObjectKeys,
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn singleton_concrete_type_for_match_arg<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    keep_bounded: bool,
    reason: &Reason,
    t: &Type,
) -> Result<Type, FlowJsException> {
    singleton_concrete_type(
        ConcretizationKind::ConcretizeForMatchArg {
            unions: None,
            keep_bounded,
            intersections: MatchArgIntersections::Reduce,
        },
        cx,
        env,
        trace,
        reason,
        t,
    )
}

pub(super) fn possible_concrete_types_for_match_arg<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    unions: Option<type_collector::TypeCollector>,
    keep_bounded: bool,
    intersections: MatchArgIntersections,
    reason: &Reason,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    possible_concrete_types(
        ConcretizationKind::ConcretizeForMatchArg {
            unions,
            keep_bounded,
            intersections,
        },
        cx,
        env,
        trace,
        reason,
        t,
    )
}
