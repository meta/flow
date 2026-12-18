/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_context::Narrowing;
use flow_typing_errors::error_message::EClassToObjectData;
use flow_typing_errors::error_message::EConstructSignatureMissingInSubtypingData;
use flow_typing_errors::error_message::EExpectedBigIntLitData;
use flow_typing_errors::error_message::EExpectedBooleanLitData;
use flow_typing_errors::error_message::EExpectedNumberLitData;
use flow_typing_errors::error_message::EExpectedStringLitData;
use flow_typing_errors::error_message::EHookIncompatibleData;
use flow_typing_errors::error_message::EHookUniqueIncompatibleData;
use flow_typing_errors::error_message::EIndexerCheckFailedData;
use flow_typing_errors::error_message::EInvariantSubtypingWithUseOpData;
use flow_typing_errors::error_message::EPrimitiveAsInterfaceData;
use flow_typing_errors::error_message::EPropNotFoundInSubtypingData;
use flow_typing_errors::error_message::EPropPolarityMismatchData;
use flow_typing_errors::error_message::EPropsExtraAgainstExactObjectData;
use flow_typing_errors::error_message::EPropsIncompatibleInSubtypingData;
use flow_typing_errors::error_message::EPropsNotFoundInInvariantSubtypingData;
use flow_typing_errors::error_message::EPropsNotFoundInSubtypingData;
use flow_typing_errors::error_message::ETupleArityMismatchData;
use flow_typing_errors::error_message::ETupleElementPolarityMismatchData;
use flow_typing_errors::error_message::ETypeParamConstIncompatibilityData;
use flow_typing_errors::error_message::EUnionOptimizationOnNonUnionData;
use flow_typing_errors::error_message::EnumErrorKind;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::error_message::InternalError;
use flow_typing_errors::error_message::TypeGuardFuncReference;
use flow_typing_errors::error_message::TypeGuardParameterData;
use flow_typing_errors::intermediate_error_types;
use flow_typing_errors::intermediate_error_types::NamedReferenceData;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_errors::intermediate_error_types::TypeGuardReferenceData;
use flow_typing_errors::intermediate_error_types::TypeGuardReferenceKind;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::instantiation_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_common::string_case_transform;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::type_app_expansion;
use flow_typing_generics::GenericId;
use flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck;
use flow_typing_implicit_instantiation_check::Operation;
use flow_typing_type::type_::AnyErrorKind;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::ArrType::*;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::ArrayElementCompatibilityData;
use flow_typing_type::type_::CallArg;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::ChainLink;
use flow_typing_type::type_::ComponentKind;
use flow_typing_type::type_::Cont;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner::*;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::EnumInfoInner;
use flow_typing_type::type_::FieldData;
use flow_typing_type::type_::FromCallProp;
use flow_typing_type::type_::FunParam;
use flow_typing_type::type_::FunParamData;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::FunReturnData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::IndexerKeyCompatibilityData;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstTypeInner;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::InstanceTInner;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::LookupAction;
use flow_typing_type::type_::LookupData;
use flow_typing_type::type_::LookupKind;
use flow_typing_type::type_::LookupPropsForSubtypingData;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::NullSource;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjType;
use flow_typing_type::type_::OpaqueTypeCustomErrorCompatibilityData;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyCompatibilityData;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::PropertyType;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactAbstractComponentTData;
use flow_typing_type::type_::ReactEffectType;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisStatus;
use flow_typing_type::type_::ThisTypeAppTData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleElement;
use flow_typing_type::type_::TupleElementCompatibilityData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeGuard;
use flow_typing_type::type_::TypeInner::*;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnifyCause;
use flow_typing_type::type_::UnionEnum;
use flow_typing_type::type_::UnionEnumSet;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::UseT;
use flow_typing_type::type_::UseTInner::*;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::VirtualRootUseOp;
use flow_typing_type::type_::VirtualUseOp;
use flow_typing_type::type_::VirtualUseOpInner;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::dummy_prototype;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::mk_functiontype;
use flow_typing_type::type_::name_of_propref;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::nominal::GenericTupleElement;
use flow_typing_type::type_::num_module_t;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::react;
use flow_typing_type::type_::root_of_use_op;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::type_or_type_desc;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::void;
use flow_typing_type::type_util;
use flow_typing_visitors::type_mapper;
use vec1::Vec1;

use crate::flow_js::FlowJs;
use crate::flow_js::prop_typo_suggestion_for_name;
use crate::implicit_instantiation;
use crate::renders_kit;
use crate::speculation_kit;
use crate::template_literal_type;
use crate::type_inference_hooks_js;

pub(crate) fn is_inline_obj_t(t: &Type) -> bool {
    matches!(
        t.deref(),
        DefT(_, def_t) if matches!(def_t.deref(), ObjT(o) if o.literal.is_inline())
    )
}

fn lower_prop_loc_for_compat_loc(
    lit: bool,
    read_loc: impl FnOnce() -> Option<ALoc>,
    lp_type: &PropertyType,
    up_type: &PropertyType,
) -> Option<ALoc> {
    let uses_read_loc = lit
        || property::write_slot_of_property_type(lp_type, None).is_none()
        || property::write_slot_of_property_type(up_type, None).is_none()
        || matches!(
            (lp_type, up_type),
            (
                PropertyType::OrdinaryField {
                    polarity: Polarity::Neutral,
                    ..
                },
                PropertyType::OrdinaryField {
                    polarity: Polarity::Neutral,
                    ..
                },
            )
        );
    uses_read_loc.then(read_loc).flatten()
}

/// Return the lower property's key location for `PropertyCompatibility` when the property's read
/// location identifies the offending lower property (covariant-only checks and neutral-to-neutral
/// field checks). Write-only and `GetSet` write checks return `None` so getter/write-only
/// locations are not misattributed.
pub(crate) fn lower_prop_loc_for_compat(
    lit: bool,
    lp: &Property,
    lp_type: &PropertyType,
    up_type: &PropertyType,
) -> Option<ALoc> {
    lower_prop_loc_for_compat_loc(
        lit,
        || property::read_value_loc_or_key_loc(lp),
        lp_type,
        up_type,
    )
}

pub(crate) fn lower_prop_loc_for_dict_compat(
    lit: bool,
    dict: &DictType,
    up_type: &PropertyType,
) -> Option<ALoc> {
    let entry_loc = dict.entry_loc.as_ref()?;
    let lp_type = PropertyType::OrdinaryField {
        type_: dict.value.dupe(),
        polarity: dict.dict_polarity,
        optional: false,
    };
    lower_prop_loc_for_compat_loc(lit, || Some(entry_loc.dupe()), &lp_type, up_type)
}

pub(crate) fn lower_prop_loc_for_dict_pair_compat(
    lit: bool,
    ld: &DictType,
    ud: &DictType,
) -> Option<ALoc> {
    let entry_loc = ld.entry_loc.as_ref()?;
    let lp_type = PropertyType::OrdinaryField {
        type_: ld.value.dupe(),
        polarity: ld.dict_polarity,
        optional: false,
    };
    let up_type = PropertyType::OrdinaryField {
        type_: ud.value.dupe(),
        polarity: ud.dict_polarity,
        optional: false,
    };
    lower_prop_loc_for_compat_loc(lit, || Some(entry_loc.dupe()), &lp_type, &up_type)
}

/// Whether `keyof o1` and `keyof o2` are the same keys, which needs no enumerating them: `o1`
/// and `o2` are the same type parameter, or the same object or instance type.
pub(crate) fn has_keys_of<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    o1: &Type,
    o2: &Type,
) -> Result<bool, FlowJsException> {
    use flow_typing_generics::GenericBound;
    use flow_typing_generics::GenericId;

    // The id of a type parameter also records the type parameters that bound it, which do not
    // change what it is.
    fn is_same_type_parameter(g1: &GenericTData, g2: &GenericTData) -> bool {
        match (&g1.id, &g2.id) {
            (
                GenericId::Bound(GenericBound { generic: p1, .. }),
                GenericId::Bound(GenericBound { generic: p2, .. }),
            ) => p1 == p2,
            _ => false,
        }
    }

    if let (GenericT(g1), GenericT(g2)) = (o1.deref(), o2.deref()) {
        return Ok(is_same_type_parameter(g1, g2));
    }
    // Concretizing would add an upper bound to the placeholders of the type arguments being
    // inferred.
    if env.in_implicit_instantiation() {
        return Ok(false);
    }
    let ts1 = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        type_util::reason_of_t(o1),
        o1,
    )?;
    let ts2 = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        type_util::reason_of_t(o2),
        o2,
    )?;
    let ([t1], [t2]) = (&ts1[..], &ts2[..]) else {
        return Ok(false);
    };
    Ok(match (t1.deref(), t2.deref()) {
        (GenericT(g1), GenericT(g2)) => is_same_type_parameter(g1, g2),
        (DefT(_, deref!(ObjT(obj1))), DefT(_, deref!(ObjT(obj2)))) => {
            obj1.props_tmap == obj2.props_tmap && obj1.flags.obj_kind == obj2.flags.obj_kind
        }
        (DefT(_, deref!(InstanceT(i1))), DefT(_, deref!(InstanceT(i2)))) => {
            flow_js_utils::is_same_instance_type(i1, i2)
                && i1.inst.type_args.is_empty()
                && i2.inst.type_args.is_empty()
        }
        _ => t1.ptr_eq(t2),
    })
}

fn flow_all_in_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: &DepthTrace,
    rep: &union_rep::UnionRep,
    u: &UseT,
) -> Result<(), FlowJsException> {
    for (t, loc) in rep.members_with_branch_locs() {
        match (loc, u.deref()) {
            (Some(loc), UseT(use_op, u_type)) => FlowJs::rec_flow_t_with_env(
                cx,
                env,
                *trace,
                type_util::with_branch_loc(use_op.dupe(), Some(loc)),
                t,
                u_type,
            )?,
            _ => FlowJs::rec_flow_with_env(cx, env, *trace, t, u)?,
        }
    }
    Ok(())
}

/// `l` flows into `rest`, the members of a union with `null` and `void` members other than those:
/// `mixed` without its `null` and `void`.
fn flow_to_non_maybe_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    rest: &Type,
) -> Result<(), FlowJsException> {
    let l = match l.deref() {
        DefT(r, deref!(MixedT(MixedFlavor::MixedEverything, source))) => Type::new(DefT(
            r.dupe(),
            DefT::new(MixedT(MixedFlavor::MixedNonMaybe, *source)),
        )),
        _ => l.dupe(),
    };
    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &l, rest)
}

fn add_output_prop_polarity_mismatch<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    lower: PropPolarityMismatchObject<&Type, ALoc>,
    upper: PropPolarityMismatchObject<&Type, ALoc>,
    props: Vec<(Option<Name>, (Polarity, Polarity))>,
    strictness_kind: flow_typing_type::type_::TypeStrictnessKind,
) -> Result<(), FlowJsException> {
    if strictness_kind.is_typescript_loose() {
        Ok(())
    } else if let Ok(props) = Vec1::try_from_vec(props) {
        let error_object = |object| match object {
            PropPolarityMismatchObject::Type(t) => PropPolarityMismatchObject::Type(
                flow_js_utils::type_reference_with_reason_for_error(
                    t,
                    type_util::reason_of_t(t).dupe(),
                ),
            ),
            PropPolarityMismatchObject::Class(class) => PropPolarityMismatchObject::Class(class),
        };
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropPolarityMismatch(Box::new(EPropPolarityMismatchData {
                lower: error_object(lower),
                upper: error_object(upper),
                props,
                use_op,
            })),
        )?;
        Ok(())
    } else {
        Ok(())
    }
}

pub(crate) fn property_is_missing_from_lookup_terminal(terminal: &Type, name: &Name) -> bool {
    match terminal.deref() {
        ObjProtoT(_) => !flow_js_utils::is_object_prototype_method(name),
        FunProtoT(_) => !flow_js_utils::is_function_prototype(name),
        DefT(_, deref!(NullT(_))) => true,
        _ => false,
    }
}

fn polarity_error_content(
    propref: &Option<Name>,
    lp: &PropertyType,
    up: &PropertyType,
) -> (Option<Name>, (Polarity, Polarity)) {
    let lpol = property::polarity_of_property_type(lp);
    let upol = property::polarity_of_property_type(up);
    (propref.dupe(), (lpol, upol))
}

fn property_type_for_subtyping(
    prop: &Property,
    strictness_kind: TypeStrictnessKind,
) -> PropertyType {
    match prop.deref() {
        PropertyInner::Method {
            type_,
            optional: false,
            ..
        } if strictness_kind.is_typescript_loose() => PropertyType::SyntheticField {
            get_type: Some(properties::method_to_function_for_subtyping(type_)),
            set_type: None,
        },
        PropertyInner::Method {
            type_,
            optional: true,
            ..
        } if strictness_kind.is_typescript_loose() => PropertyType::OrdinaryField {
            type_: properties::method_to_function_for_subtyping(type_),
            polarity: Polarity::Positive,
            optional: true,
        },
        _ => property::property_type(prop),
    }
}

fn try_property_method_bivariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lower_property: &Property,
    upper_property: &Property,
) -> Result<bool, FlowJsException> {
    fn is_method(t: &Type) -> bool {
        match t.deref() {
            DefT(_, deref!(FunT(_, ft))) => ft.this_t.1.is_method(),
            DefT(_, deref!(PolyT(poly))) => is_method(&poly.t_out),
            IntersectionT(_, rep) => rep.members_iter().all(is_method),
            _ => false,
        }
    }
    let (ut, upper_optional) = match upper_property.deref() {
        PropertyInner::Method {
            type_, optional, ..
        } => (type_, *optional),
        PropertyInner::Field(field) => (&field.type_, field.optional),
        _ => return Ok(false),
    };
    let ut = cx.find_resolved(ut);
    if !matches!(upper_property.deref(), PropertyInner::Method { .. }) && !is_method(&ut) {
        return Ok(false);
    }
    let lt = match lower_property.deref() {
        PropertyInner::Field(_) | PropertyInner::Method { .. } => type_util::slot_value_t(
            property::type_(lower_property),
            property::is_optional(lower_property) && !upper_optional,
        ),
        _ => return Ok(false),
    };
    let lt = cx.find_resolved(&lt);
    // A lower method is seen as `property_type_for_subtyping` sees it, without its implicit
    // receiver.
    let lt = if property::is_method(lower_property) {
        properties::method_to_function_for_subtyping(&lt)
    } else {
        lt
    };
    try_method_bivariant(cx, env, trace, use_op, &lt, &ut)
}

fn rec_flow_p_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    lower_upper_property: Option<(&Property, &Property)>,
    lower_upper_subtyping_obj_ts: Option<(&Type, &Type)>,
    strictness_kind: TypeStrictnessKind,
    report_polarity: bool,
    propref: &PropRef,
    lp: &PropertyType,
    up: &PropertyType,
) -> Result<Vec<(Option<Name>, (Polarity, Polarity))>, FlowJsException> {
    if let Some((lower_property, upper_property)) = lower_upper_property
        && strictness_kind.is_typescript_loose()
        && try_property_method_bivariant(
            cx,
            env,
            trace.unwrap_or_else(DepthTrace::dummy_trace),
            use_op.dupe(),
            lower_property,
            upper_property,
        )?
    {
        return Ok(vec![]);
    }
    let normalized_lp = if strictness_kind.is_typescript_loose() {
        lower_upper_property
            .map(|(lower_property, _)| property_type_for_subtyping(lower_property, strictness_kind))
    } else {
        None
    };
    let lp = normalized_lp.as_ref().unwrap_or(lp);
    match (lp, up) {
        // unification cases
        (
            PropertyType::OrdinaryField {
                type_: lt,
                polarity: Polarity::Neutral,
                optional: lower_optional,
            },
            PropertyType::OrdinaryField {
                type_: ut,
                polarity: Polarity::Neutral,
                optional: upper_optional,
            },
        ) if strictness_kind.is_typescript_loose() => {
            // TS treats read-write-on-both-sides property type mismatch in
            // extends/implements/instantiation contexts as covariant, not invariant.
            // Match that by skipping unification and doing a covariant subtype check.
            FlowJs::flow_slot_with_env(
                cx,
                env,
                trace,
                use_op,
                (lt, *lower_optional),
                (ut, *upper_optional),
            )?;
            Ok(vec![])
        }
        (
            PropertyType::OrdinaryField {
                type_: lt,
                polarity: Polarity::Neutral,
                optional: lower_optional,
            },
            PropertyType::OrdinaryField {
                type_: ut,
                polarity: Polarity::Neutral,
                optional: upper_optional,
            },
        ) => {
            let unify_cause = match lower_upper_subtyping_obj_ts {
                None => UnifyCause::Uncategorized,
                Some((lower_obj_t, upper_obj_t)) => {
                    let property_name =
                        name_of_propref(propref).map(|name| name.display_smol_str());
                    UnifyCause::MutableProperty {
                        lower_obj_t: lower_obj_t.dupe(),
                        upper_obj_t: upper_obj_t.dupe(),
                        property_name,
                    }
                }
            };
            FlowJs::unify_slots_with_env(
                cx,
                env,
                trace,
                use_op,
                unify_cause,
                (lt, *lower_optional),
                (ut, *upper_optional),
            )?;
            Ok(vec![])
        }
        // directional cases
        (lp, up) => {
            let propref_error = name_of_propref(propref);
            let errs1 = match (
                property::read_slot_of_property_type(lp),
                property::read_slot_of_property_type(up),
            ) {
                (Some(lower), Some((ut, upper_optional))) => {
                    FlowJs::flow_slot_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        (&lower.0, lower.1),
                        (&ut, upper_optional),
                    )?;
                    vec![]
                }
                (None, Some(_)) if report_polarity => {
                    vec![polarity_error_content(&propref_error, lp, up)]
                }
                _ => vec![],
            };
            let errs2 = match (
                property::write_slot_of_property_type(lp, None),
                property::write_slot_of_property_type(up, None),
            ) {
                (Some((lt, lower_optional)), Some(upper)) => {
                    FlowJs::flow_slot_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        (&upper.0, upper.1),
                        (&lt, lower_optional),
                    )?;
                    vec![]
                }
                (None, Some(_)) if report_polarity => {
                    vec![polarity_error_content(&propref_error, lp, up)]
                }
                _ => vec![],
            };
            let mut result = errs1;
            result.extend(errs2);
            Ok(result)
        }
    }
}

fn index_of_param(params: &[(Option<Name>, Type)], x: &Name) -> Option<usize> {
    params.iter().enumerate().find_map(|(i, p)| match &p.0 {
        Some(x_prime) if x == x_prime => Some(i),
        _ => None,
    })
}

fn func_type_guard_compat<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    grd1: (
        &TypeGuard,
        &[(Option<Name>, Type)],
        bool,
        (&ALoc, &Name),
        Option<&Type>,
    ),
    grd2: (
        &TypeGuard,
        &[(Option<Name>, Type)],
        bool,
        (&ALoc, &Name),
        Option<&Type>,
    ),
) -> Result<(), FlowJsException> {
    let (tg1, params1, impl1, (loc1, x1), t1) = grd1;
    let (tg2, params2, impl2, (loc2, x2), t2) = grd2;
    if impl1 && !impl2 {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::ETypeGuardImpliesMismatch {
                use_op: use_op.dupe(),
                lower: flow_js_utils::type_guard_reference_for_error(tg1),
                upper: flow_js_utils::type_guard_reference_for_error(tg2),
            },
        )?;
    }
    let idx1 = index_of_param(params1, x1);
    let idx2 = index_of_param(params2, x2);
    let use_op = VirtualUseOp::frame(VirtualFrameUseOp::TypeGuardCompatibility, use_op);
    if idx1 != idx2 {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::ETypeGuardIndexMismatch {
                use_op: use_op.dupe(),
                parameters: (
                    TypeGuardParameterData {
                        loc: loc1.dupe(),
                        name: x1.display_smol_str(),
                    },
                    TypeGuardParameterData {
                        loc: loc2.dupe(),
                        name: x2.display_smol_str(),
                    },
                ),
            },
        )?;
    }
    match (t1, t2) {
        (Some(t1), Some(t2)) if impl2 => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t1, t2)
        }
        (Some(t1), Some(t2)) => FlowJs::rec_unify_with_env(
            cx,
            env,
            trace,
            use_op,
            UnifyCause::Uncategorized,
            None,
            t1,
            t2,
        ),
        (None, None) => Ok(()),
        _ => {
            let reference = |t: Option<&Type>, reason: &Reason| match t {
                Some(t) => TypeGuardFuncReference::Type(
                    flow_js_utils::type_reference_with_reason_for_error(t, reason.dupe()),
                ),
                None => TypeGuardFuncReference::TypeGuard(TypeGuardReferenceData {
                    loc: reason.loc().dupe(),
                    kind: TypeGuardReferenceKind::TypeGuard,
                }),
            };
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ETypeGuardFuncIncompatibility {
                    use_op,
                    lower: reference(t1, &tg1.reason),
                    upper: reference(t2, &tg2.reason),
                },
            )?;
            Ok(())
        }
    }
}

fn funt_to_funt_check_this_contravariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    lower: &Type,
    upper: &Type,
    lreason: &Reason,
    ft1: &flow_typing_type::type_::FunType,
    ureason: &Reason,
    ft2: &flow_typing_type::type_::FunType,
    use_op: &UseOp,
) -> Result<(), FlowJsException> {
    let use_op = VirtualUseOp::frame(
        VirtualFrameUseOp::FunParam(Box::new(FunParamData {
            n: 0,
            name: Some(FlowSmolStr::new_inline("this")),
            lower: lreason.dupe(),
            upper: ureason.dupe(),
            lower_t: flow_js_utils::type_or_type_desc_for_error(lower),
            upper_t: flow_js_utils::type_or_type_desc_for_error(upper),
        })),
        use_op.dupe(),
    );
    let (this_param1, this_status_1) = &ft1.this_t;
    let (this_param2, this_status_2) = &ft2.this_t;
    match (this_status_1, this_status_2) {
        // Method receivers are deliberately not compared: `class C implements I`
        // needs `C.m`'s `this: C` to be compatible with `I.m`'s `this: I`, which
        // a contravariant check would reject.
        // It would not compromise safety since after unbinding method,
        // ThisMethod is turned into ThisFunction.
        (lower, upper) if lower.is_method() && upper.is_method() => {}
        _ => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, this_param2, this_param1)?;
        }
    }
    Ok(())
}

fn funt_to_funt_check_this_ignore(_use_op: &UseOp) -> Result<(), FlowJsException> {
    Ok(())
}

// As in TypeScript, a function type returning `void` accepts functions with
// any return type. `concretize` gives the types the upper return type stands for.
pub(crate) fn ignores_return<'cx>(
    cx: &mut Context<'cx>,
    upper: &flow_typing_type::type_::FunType,
    concretize: impl FnOnce(&mut Context<'cx>, &Type) -> Result<Vec<Type>, FlowJsException>,
) -> Result<bool, FlowJsException> {
    let ts = concretize(cx, &upper.return_t)?;
    Ok(!ts.is_empty()
        && ts
            .iter()
            .all(|t| matches!(t.deref(), DefT(_, deref!(TsVoidT)))))
}

// The params of a function as a call or function subtyping matches arguments
// to them, and its rest param. As in TypeScript (`getParameterCount`), a rest
// param of a tuple type of fixed length stands for a param per element, so it
// receives no more arguments than that. `concretize` gives the types the rest
// param's type stands for.
pub fn subtyping_params<'cx>(
    cx: &mut Context<'cx>,
    params: &[FunParam],
    rest_param: Option<&FunRestParam>,
    concretize: impl FnOnce(&mut Context<'cx>, &Type) -> Result<Vec<Type>, FlowJsException>,
) -> Result<(Vec<FunParam>, Option<FunRestParam>), FlowJsException> {
    let Some(FunRestParam(_, _, rest_t)) = rest_param else {
        return Ok((params.to_vec(), None));
    };
    match concretize(cx, rest_t)?.as_slice() {
        [t] if let DefT(
            _,
            deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                elements,
                inexact: false,
                rest: None,
                ..
            }))))),
        ) = t.deref() =>
        {
            let elements = elements.iter().map(|elem| FunParam {
                name: elem.name.dupe(),
                t: elem.t.dupe(),
                optional: elem.optional,
            });
            Ok((params.iter().cloned().chain(elements).collect(), None))
        }
        _ => Ok((params.to_vec(), rest_param.cloned())),
    }
}

// Shared FunT ~> FunT subtyping driver. The effect, return, and type-guard
// checks are identical across callers; the differences are how `this` and
// regular params are flowed. `check_params` receives the FunCompatibility-
// rewritten use_op and is responsible for the param-flow step (e.g.
// `multiflow_subtype` for the standard path, a bivariant pairwise walk for
// the TS-mode path).
fn funt_to_funt_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lower: &Type,
    upper: &Type,
    lreason: &Reason,
    ft1: &flow_typing_type::type_::FunType,
    ureason: &Reason,
    ft2: &flow_typing_type::type_::FunType,
    check_this: &dyn Fn(&mut Context<'cx>, &UseOp) -> Result<(), FlowJsException>,
    check_params: &dyn Fn(&mut Context<'cx>, &UseOp) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let (inner_use_op, from_call_prop) = if let VirtualUseOpInner::Frame(
        VirtualFrameUseOp::PropertyCompatibility(
            deref!(PropertyCompatibilityData {
                prop: Some(name),
                ..
            }),
        ),
        inner,
    ) = use_op.deref()
        && name.matches_str("$call")
    {
        // The $call PropertyCompatibility is redundant when we have a
        // FunCompatibility use_op.
        (inner.dupe(), true)
    } else {
        (use_op, false)
    };
    let use_op = VirtualUseOp::frame(
        VirtualFrameUseOp::FunCompatibility {
            lower: lreason.dupe(),
            upper: ureason.dupe(),
            from_call_prop: FromCallProp(from_call_prop),
        },
        inner_use_op,
    );

    check_this(cx, &use_op)?;
    check_params(cx, &use_op)?;
    match (&ft1.effect_, &ft2.effect_) {
        (ReactEffectType::AnyEffect, _)
        | (_, ReactEffectType::AnyEffect)
        | (ReactEffectType::ArbitraryEffect, ReactEffectType::ArbitraryEffect)
        | (ReactEffectType::HookDecl(_) | ReactEffectType::HookAnnot, ReactEffectType::HookAnnot) =>
            {}
        (ReactEffectType::HookDecl(a), ReactEffectType::HookDecl(b)) if a == b => {}
        (
            ReactEffectType::HookDecl(_) | ReactEffectType::HookAnnot,
            ReactEffectType::ArbitraryEffect,
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EHookIncompatible(Box::new(EHookIncompatibleData {
                    use_op: use_op.dupe(),
                    lower: flow_js_utils::type_reference_with_reason_for_error(
                        lower,
                        lreason.dupe(),
                    ),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        upper,
                        ureason.dupe(),
                    ),
                    lower_is_hook: true,
                    hook_is_annot: ft1.effect_ == ReactEffectType::HookAnnot,
                })),
            )?;
        }
        (
            ReactEffectType::ArbitraryEffect,
            ReactEffectType::HookDecl(_) | ReactEffectType::HookAnnot,
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EHookIncompatible(Box::new(EHookIncompatibleData {
                    use_op: use_op.dupe(),
                    lower: flow_js_utils::type_reference_with_reason_for_error(
                        lower,
                        lreason.dupe(),
                    ),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        upper,
                        ureason.dupe(),
                    ),
                    lower_is_hook: false,
                    hook_is_annot: ft2.effect_ == ReactEffectType::HookAnnot,
                })),
            )?;
        }
        (
            ReactEffectType::HookDecl(_) | ReactEffectType::HookAnnot,
            ReactEffectType::HookDecl(_),
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EHookUniqueIncompatible(Box::new(EHookUniqueIncompatibleData {
                    use_op: use_op.dupe(),
                    lower: flow_js_utils::type_reference_with_reason_for_error(
                        lower,
                        lreason.dupe(),
                    ),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        upper,
                        ureason.dupe(),
                    ),
                })),
            )?;
        }
    }
    let is_asserts = |guard: &Option<flow_typing_type::type_::TypeGuard>| {
        guard.as_deref().is_some_and(|guard| guard.is_asserts())
    };
    if ft1
        .strictness_kind
        .join(ft2.strictness_kind)
        .is_typescript_loose()
        && is_asserts(&ft2.type_guard)
    {
        return Ok(());
    }
    let assertion_kind_mismatch =
        is_asserts(&ft1.type_guard) != is_asserts(&ft2.type_guard) && ft2.type_guard.is_some();
    let ignores_return = ignores_return(cx, ft2, |cx, t| {
        FlowJs::possible_concrete_types_for_inspection_with_env(
            cx,
            env,
            Some(trace),
            type_util::reason_of_t(t),
            t,
        )
    })?;
    if !assertion_kind_mismatch && !ignores_return {
        let ret_use_op = VirtualUseOp::frame(
            VirtualFrameUseOp::FunReturn(Box::new(FunReturnData {
                lower: type_util::reason_of_t(&ft1.return_t).clone(),
                upper: type_util::reason_of_t(&ft2.return_t).clone(),
                lower_t: flow_js_utils::type_or_type_desc_for_error(&ft1.return_t),
                upper_t: flow_js_utils::type_or_type_desc_for_error(&ft2.return_t),
                return_loc: ft1.inferred_return_loc.0.dupe(),
            })),
            use_op.dupe(),
        );
        FlowJs::rec_flow_t_with_env(cx, env, trace, ret_use_op, &ft1.return_t, &ft2.return_t)?;
    }
    match (&ft1.type_guard, &ft2.type_guard) {
        (None, Some(_)) => {
            // Non-predicate functions are incompatible with predicate ones
            // TODO: somehow the original flow needs to be propagated as well
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ETypeGuardFuncIncompatibility {
                    use_op: use_op.dupe(),
                    lower: TypeGuardFuncReference::Type(
                        flow_js_utils::type_reference_with_reason_for_error(lower, lreason.dupe()),
                    ),
                    upper: TypeGuardFuncReference::Type(
                        flow_js_utils::type_reference_with_reason_for_error(upper, ureason.dupe()),
                    ),
                },
            )?;
        }
        (Some(tg1), Some(tg2)) => {
            if tg1.is_asserts() != tg2.is_asserts() {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::ETypeGuardFuncIncompatibility {
                        use_op: use_op.dupe(),
                        lower: TypeGuardFuncReference::Type(
                            flow_js_utils::type_reference_with_reason_for_error(
                                lower,
                                lreason.dupe(),
                            ),
                        ),
                        upper: TypeGuardFuncReference::Type(
                            flow_js_utils::type_reference_with_reason_for_error(
                                upper,
                                ureason.dupe(),
                            ),
                        ),
                    },
                )?;
                return Ok(());
            }
            let params1: Vec<(Option<Name>, Type)> = ft1
                .params
                .iter()
                .map(|p| (p.name.as_ref().map(|s| Name::new(s.dupe())), p.t.dupe()))
                .collect();
            let params2: Vec<(Option<Name>, Type)> = ft2
                .params
                .iter()
                .map(|p| (p.name.as_ref().map(|s| Name::new(s.dupe())), p.t.dupe()))
                .collect();
            let name1 = Name::new(tg1.param_name.1.dupe());
            let name2 = Name::new(tg2.param_name.1.dupe());
            func_type_guard_compat(
                cx,
                env,
                trace,
                use_op.dupe(),
                (
                    tg1,
                    &params1,
                    tg1.one_sided(),
                    (&tg1.param_name.0, &name1),
                    tg1.type_guard.as_ref(),
                ),
                (
                    tg2,
                    &params2,
                    tg2.one_sided(),
                    (&tg2.param_name.0, &name2),
                    tg2.type_guard.as_ref(),
                ),
            )?;
        }
        (Some(_), None) | (None, None) => {}
    }
    Ok(())
}

// TS-mode bivariant param flow for method signatures: try the
// contravariant direction (target -> source, the standard subtyping
// direction) first via speculation; on failure, fall back to the covariant
// direction (source -> target). Mirrors TS's bivariance for methods, which
// accepts assignability whenever either direction holds.
//
// If the method parameter is itself a callback function with an explicit
// `this` parameter, do not recursively reject on that callback `this`.
// TypeScript's DOM libraries rely on this when a subinterface narrows
// listener context from `GlobalEventHandlers` to `Document`, `HTMLElement`,
// and similar subtypes. The regular callback argument and return checks still
// run in the chosen direction.
fn bivariant_param_flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    source: (&Type, bool),
    target: (&Type, bool),
) -> Result<(), FlowJsException> {
    // The value of the `lower` slot flows into the `upper` slot.
    fn flow_param<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        (lower, lower_optional): (&Type, bool),
        (upper, upper_optional): (&Type, bool),
    ) -> Result<(), FlowJsException> {
        let lower_value = type_util::slot_value_t(lower, lower_optional);
        let upper_value = type_util::slot_value_t(upper, upper_optional);
        let lower_resolved = cx.find_resolved(lower);
        let upper_resolved = cx.find_resolved(upper);
        if !lower_optional
            && !upper_optional
            && let (DefT(lreason, deref!(FunT(_, ft1))), DefT(ureason, deref!(FunT(_, ft2)))) =
                (lower_resolved.deref(), upper_resolved.deref())
        {
            funt_to_funt_check(
                cx,
                env,
                trace,
                use_op.dupe(),
                &lower_resolved,
                &upper_resolved,
                lreason,
                ft1,
                ureason,
                ft2,
                &|_, use_op| funt_to_funt_check_this_ignore(use_op),
                &|cx, use_op| {
                    funt_to_funt_check_params_contravariant(
                        cx, env, trace, ureason, ft1, ft2, use_op,
                    )
                },
            )
        } else {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &lower_value, &upper_value)
        }
    }

    let (source_t, source_optional) = source;
    let (target_t, target_optional) = target;
    let source_spec = source_t.dupe();
    let target_spec = target_t.dupe();
    let use_op_spec = use_op.dupe();
    match speculation_kit::try_singleton_custom_throw_on_failure(
        cx,
        env,
        Box::new(move |cx, env: &FlowJsEnv| {
            flow_param(
                cx,
                env,
                trace,
                &use_op_spec,
                (&target_spec, target_optional),
                (&source_spec, source_optional),
            )
        }),
    ) {
        Ok(()) => Ok(()),
        Err(FlowJsException::SpeculationSingletonError) => {
            flow_param(cx, env, trace, &use_op, source, target)
        }
        Err(other) => Err(other),
    }
}

// The standard (contravariant) param-flow check: builds an arglist from
// ft2's params + rest, then routes it through `multiflow_subtype` so it
// flows into ft1's params.
fn funt_to_funt_check_params_contravariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    ureason: &Reason,
    ft1: &flow_typing_type::type_::FunType,
    ft2: &flow_typing_type::type_::FunType,
    use_op: &UseOp,
) -> Result<(), FlowJsException> {
    let mut args: Vec<CallArg> = ft2
        .params
        .iter()
        .map(|p| CallArg::arg(type_util::slot_value_t(&p.t, p.optional)))
        .collect();
    if let Some(FunRestParam(_, _, rest)) = &ft2.rest_param {
        args.push(CallArg::spread_arg(rest.dupe(), None));
    }
    FlowJs::multiflow_subtype_with_env(cx, env, trace, use_op.dupe(), ureason, &args, ft1)
}

// Whether a rest param of these concrete types is an array or `any`, unlike
// what TypeScript's `getNonArrayRestType` returns.
fn is_array_rest(ts: &[Type]) -> bool {
    matches!(
        ts,
        [t] if matches!(
            t.deref(),
            DefT(_, deref!(ArrT(deref!(ArrayAT(_) | ROArrayAT(_))))) | AnyT(_, _)
        )
    )
}

// The type of the argument at `index` that a rest param of type `rest_t`
// receives, as a destructor of `rest_t`.
pub(crate) fn rest_element_at(rest_t: &Type, index: usize) -> Destructor {
    let index_t = Type::new(DefT(
        type_util::reason_of_t(rest_t).dupe().replace_desc(None),
        DefT::new(SingletonNumT {
            from_annot: true,
            value: NumberLiteral(index as f64, index.to_string().into()),
        }),
    ));
    Destructor::ElementType {
        index_type: index_t,
    }
}

// The type of the argument at `index` that a rest param of type `rest_t`
// receives.
pub(crate) fn rest_type_at_position<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    rest_t: &Type,
    index: usize,
) -> Result<Type, FlowJsException> {
    FlowJs::mk_type_destructor_with_env(
        cx,
        env,
        trace,
        use_op.dupe(),
        type_util::reason_of_t(rest_t),
        rest_t,
        &rest_element_at(rest_t, index),
        eval::Id::generate_id(),
    )
}

// TS-mode bivariant param-flow check used for method signatures: a
// pairwise walk over their `subtyping_params` with `bivariant_param_flow`,
// plus arity enforcement. Trailing ft1 params not provided by ft2 are
// filled with VoidT so optional params (whose type unions in void) accept
// and required ones produce a `FunMissingArg` error -- the same mechanism
// `multiflow_full` uses. When ft2 has more fixed params than ft1, the
// extras flow into `ft1.rest_param` (if present) so callers of the upper
// signature cannot smuggle the wrong type into the lower's rest -- this
// mirrors what `multiflow_subtype` does in the standard path. As in
// TypeScript's `getTypeAtPosition`, a fixed param is compared with the rest
// param's type at its position. As in TypeScript's `compareSignaturesRelated`,
// a rest param that is not an array, such as `[] | [T]`, is instead compared
// with the remaining params as a tuple (`getRestTypeAtPosition`). Like
// TypeScript's tuples, that tuple's elements compare covariantly, even when a
// libdef method with Flow strictness reaches this walk.
fn funt_to_funt_check_params_bivariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    lower: &Type,
    upper: &Type,
    lreason: &Reason,
    ureason: &Reason,
    ft1: &flow_typing_type::type_::FunType,
    ft2: &flow_typing_type::type_::FunType,
    use_op: &UseOp,
) -> Result<(), FlowJsException> {
    let is_record_constructor = ft2.function_reference_kind
        == flow_common::error_ref::FunctionReferenceKind::RecordConstructor;
    let wrap_record = |op: UseOp| {
        if is_record_constructor {
            VirtualUseOp::frame(VirtualFrameUseOp::RecordConstructor, op)
        } else {
            op
        }
    };
    let lower_t = flow_js_utils::type_or_type_desc_for_error(lower);
    let upper_t = flow_js_utils::type_or_type_desc_for_error(upper);
    let concretize = |cx: &mut Context<'cx>, t: &Type| {
        FlowJs::possible_concrete_types_for_inspection_with_env(
            cx,
            env,
            Some(trace),
            type_util::reason_of_t(t),
            t,
        )
    };
    let (positional1, rest_param1) =
        subtyping_params(cx, &ft1.params, ft1.rest_param.as_ref(), concretize)?;
    let (positional2, rest_param2) =
        subtyping_params(cx, &ft2.params, ft2.rest_param.as_ref(), concretize)?;
    let mut n: i32 = 1;
    let mut params1: &[FunParam] = &positional1;
    let mut params2: &[FunParam] = &positional2;
    loop {
        match (params1.split_first(), params2.split_first()) {
            (None, None) => break,
            (None, Some((p2, rest2))) => {
                match &rest_param1 {
                    Some(FunRestParam(_, _, t1_rest))
                        if !is_array_rest(&concretize(cx, t1_rest)?) =>
                    {
                        let use_op = VirtualUseOp::frame(
                            VirtualFrameUseOp::FunRestParam {
                                lower: lreason.dupe(),
                                upper: ureason.dupe(),
                            },
                            use_op.dupe(),
                        );
                        let t2 = implicit_instantiation::reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                            cx,
                            type_util::reason_of_t(&p2.t),
                            params2,
                            &rest_param2,
                            TypeStrictnessKind::TypeScriptLoose,
                        )?;
                        return bivariant_param_flow(
                            cx,
                            env,
                            trace,
                            use_op,
                            (t1_rest, false),
                            (&t2, false),
                        );
                    }
                    Some(FunRestParam(_, _, t1_rest)) => {
                        let inner_use_op = VirtualUseOp::frame(
                            VirtualFrameUseOp::FunRestParam {
                                lower: lreason.dupe(),
                                upper: ureason.dupe(),
                            },
                            use_op.dupe(),
                        );
                        let t1 = rest_type_at_position(
                            cx,
                            env,
                            trace,
                            &inner_use_op,
                            t1_rest,
                            (n - 1) as usize - positional1.len(),
                        )?;
                        bivariant_param_flow(
                            cx,
                            env,
                            trace,
                            wrap_record(inner_use_op),
                            (&t1, false),
                            (&p2.t, p2.optional),
                        )?;
                        n += 1;
                        params2 = rest2;
                    }
                    None => {
                        // ft1 has no slot for the extra; JS drops the arg at runtime, sound.
                        break;
                    }
                }
            }
            (Some((p1, rest1)), None) => {
                let name1 = &p1.name;
                match &rest_param2 {
                    Some(FunRestParam(_, _, rest_t))
                        if !is_array_rest(&concretize(cx, rest_t)?) =>
                    {
                        let use_op = VirtualUseOp::frame(
                            VirtualFrameUseOp::FunRestParam {
                                lower: lreason.dupe(),
                                upper: ureason.dupe(),
                            },
                            use_op.dupe(),
                        );
                        let t1 = implicit_instantiation::reverse_resolve_spread_multiflow_subtype_full_no_resolution(
                            cx,
                            type_util::reason_of_t(&p1.t),
                            params1,
                            &rest_param1,
                            TypeStrictnessKind::TypeScriptLoose,
                        )?;
                        return bivariant_param_flow(
                            cx,
                            env,
                            trace,
                            use_op,
                            (&t1, false),
                            (rest_t, false),
                        );
                    }
                    Some(FunRestParam(_, _, rest_t)) => {
                        let inner_use_op = VirtualUseOp::frame(
                            VirtualFrameUseOp::FunParam(Box::new(FunParamData {
                                n,
                                name: name1.dupe(),
                                lower: lreason.dupe(),
                                upper: ureason.dupe(),
                                lower_t: lower_t.clone(),
                                upper_t: upper_t.clone(),
                            })),
                            use_op.dupe(),
                        );
                        let t2 = rest_type_at_position(
                            cx,
                            env,
                            trace,
                            &inner_use_op,
                            rest_t,
                            (n - 1) as usize - positional2.len(),
                        )?;
                        bivariant_param_flow(
                            cx,
                            env,
                            trace,
                            inner_use_op,
                            (&p1.t, p1.optional),
                            (&t2, false),
                        )?;
                        n += 1;
                        params1 = rest1;
                    }
                    None => {
                        let inner_use_op = VirtualUseOp::frame(
                            VirtualFrameUseOp::FunMissingArg(Box::new(
                                flow_typing_type::type_::FunMissingArgData {
                                    n,
                                    op: ureason.dupe(),
                                    def: lreason.dupe(),
                                    def_t: lower_t.clone(),
                                },
                            )),
                            use_op.dupe(),
                        );
                        let void = void::make(ureason.dupe());
                        FlowJs::rec_flow_t_with_env(
                            cx,
                            env,
                            trace,
                            inner_use_op,
                            &void,
                            &type_util::slot_value_t(&p1.t, p1.optional),
                        )?;
                        n += 1;
                        params1 = rest1;
                    }
                }
            }
            (Some((p1, rest1)), Some((p2, rest2))) => {
                let name2 = &p2.name;
                let inner_use_op = VirtualUseOp::frame(
                    VirtualFrameUseOp::FunParam(Box::new(FunParamData {
                        n,
                        name: name2.dupe(),
                        lower: lreason.dupe(),
                        upper: ureason.dupe(),
                        lower_t: lower_t.clone(),
                        upper_t: upper_t.clone(),
                    })),
                    use_op.dupe(),
                );
                bivariant_param_flow(
                    cx,
                    env,
                    trace,
                    wrap_record(inner_use_op),
                    (&p1.t, p1.optional),
                    (&p2.t, p2.optional),
                )?;
                n += 1;
                params1 = rest1;
                params2 = rest2;
            }
        }
    }
    match (&rest_param1, &rest_param2) {
        (Some(FunRestParam(_, _, t1_rest)), Some(FunRestParam(_, _, t2_rest))) => {
            let use_op = VirtualUseOp::frame(
                VirtualFrameUseOp::FunRestParam {
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                },
                use_op.dupe(),
            );
            bivariant_param_flow(cx, env, trace, use_op, (t1_rest, false), (t2_rest, false))
        }
        _ => Ok(()),
    }
}

fn funt_to_funt_method_bivariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lower: &Type,
    upper: &Type,
    lreason: &Reason,
    ft1: &flow_typing_type::type_::FunType,
    ureason: &Reason,
    ft2: &flow_typing_type::type_::FunType,
) -> Result<(), FlowJsException> {
    funt_to_funt_check(
        cx,
        env,
        trace,
        use_op,
        lower,
        upper,
        lreason,
        ft1,
        ureason,
        ft2,
        &|cx, use_op| {
            funt_to_funt_check_this_contravariant(
                cx, env, trace, lower, upper, lreason, ft1, ureason, ft2, use_op,
            )
        },
        &|cx, use_op| {
            funt_to_funt_check_params_bivariant(
                cx, env, trace, lower, upper, lreason, ureason, ft1, ft2, use_op,
            )
        },
    )
}

// Returns true if (lt, ut) is a method-shape pair (FunT/FunT, compatible
// PolyT/PolyT, or overload intersections of those shapes) and the bivariant
// subtyping was applied. Returns false to signal the caller to fall back to
// the standard subtyping path. The PolyT case mirrors the `PolyT ~> PolyT`
// instantiation logic (see flow_obj_to_obj callers below) so generic methods
// get the same TS-style bivariance treatment as monomorphic ones.
//
// For overloaded methods, preserve Flow's existing intersection semantics:
// every target overload must be covered, while a source overload set may
// satisfy a target signature with any compatible overload. The per-signature
// compatibility predicate is TS's: bivariant method params instead of
// contravariant ones, with the type parameters of generic signatures erased to
// `any`.
fn try_method_bivariant<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lt: &Type,
    ut: &Type,
) -> Result<bool, FlowJsException> {
    fn erase_type_params<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason: &Reason,
        poly: &PolyTData,
    ) -> Result<Type, FlowJsException> {
        let tparams = Vec1::try_from_vec(poly.tparams.to_vec())
            .expect("a polymorphic type should have type parameters");
        let targs = tparams
            .iter()
            .map(|tparam| (any_t::untyped(tparam.reason.dupe()), None))
            .collect();
        let (t, _) = FlowJs::instantiate_poly_with_targs_with_env(
            cx,
            env,
            trace,
            use_op,
            reason,
            reason,
            None,
            (poly.tparams_loc.dupe(), tparams, poly.t_out.dupe()),
            targs,
        )?;
        Ok(t)
    }

    fn direct_method_bivariant<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        erase: bool,
        lt: &Type,
        ut: &Type,
    ) -> Result<bool, FlowJsException> {
        match (lt.deref(), ut.deref()) {
            (DefT(lreason_f, deref!(FunT(_, ft1))), DefT(ureason_f, deref!(FunT(_, ft2)))) => {
                funt_to_funt_method_bivariant(
                    cx, env, trace, use_op, lt, ut, lreason_f, ft1, ureason_f, ft2,
                )?;
                Ok(true)
            }
            // Like TypeScript's `signaturesRelatedTo`, compare the signatures of an overload set
            // with their type parameters erased to `any`.
            #[rustfmt::skip]
            (
                DefT(lreason, deref!(PolyT(poly1 @ deref!(PolyTData {
                    tparams: ps1,
                    t_out: deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
                DefT(ureason, deref!(PolyT(poly2 @ deref!(PolyTData {
                    tparams: ps2,
                    t_out: deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
            ) if erase && ps1.len() == ps2.len() => {
                let erased1 = erase_type_params(cx, env, trace, use_op.dupe(), lreason, poly1)?;
                let erased2 = erase_type_params(cx, env, trace, use_op.dupe(), ureason, poly2)?;
                if !direct_method_bivariant(cx, env, trace, use_op, false, &erased1, &erased2)? {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EInternal(Box::new((
                            type_util::loc_of_t(lt).dupe(),
                            InternalError::MethodBivariantInvariant(FlowSmolStr::from(
                                "PolyT with FunT inner produced non-FunT after erasure",
                            )),
                        ))),
                    )?;
                }
                Ok(true)
            }
            #[rustfmt::skip]
            (
                DefT(_, deref!(PolyT(deref!(PolyTData {
                    tparams: ps1,
                    t_out: inner1 @ deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
                DefT(_, deref!(PolyT(deref!(PolyTData {
                    tparams: ps2,
                    t_out: inner2 @ deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
            ) if ps1.len() == ps2.len() => {
                // Like TypeScript, compare the methods at the type arguments a caller of the
                // upper method passes, which are within its bounds, rather than within the
                // bounds of the lower method.
                let (map2, generics) = flow_js_utils::mk_tparams(cx, ps2);
                let map1 = ps1.iter().zip(generics).fold(
                    flow_data_structure_wrapper::ord_map::FlowOrdMap::new(),
                    |mut map, (param, generic)| {
                        map.insert(param.name.dupe(), generic);
                        map
                    },
                );
                for (p1, p2) in ps1.iter().zip(ps2.iter()) {
                    let bound1 = flow_typing_flow_common::type_subst::subst(
                        cx,
                        Some(use_op.dupe()),
                        true,
                        false,
                        flow_typing_flow_common::type_subst::Purpose::Normal,
                        &map1,
                        p1.bound.dupe(),
                    );
                    let bound2 = flow_typing_flow_common::type_subst::subst(
                        cx,
                        Some(use_op.dupe()),
                        true,
                        false,
                        flow_typing_flow_common::type_subst::Purpose::Normal,
                        &map2,
                        p2.bound.dupe(),
                    );
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        &bound2,
                        &bound1,
                    )?;
                    if p1.is_const != p2.is_const {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::ETypeParamConstIncompatibility(Box::new(
                                ETypeParamConstIncompatibilityData {
                                    use_op: use_op.dupe(),
                                    lower: NamedReferenceData {
                                        loc: p1.reason.loc().dupe(),
                                        name: p1.name.string_of_subst_name().dupe(),
                                    },
                                    upper: NamedReferenceData {
                                        loc: p2.reason.loc().dupe(),
                                        name: p2.name.string_of_subst_name().dupe(),
                                    },
                                },
                            )),
                        )?;
                    }
                }
                // Substitution preserves the outer DefT/FunT constructor (the pattern
                // guard above requires t_out is FunT, and Type_subst only rewrites
                // tparam references inside), so the assertive match is exhaustive in
                // practice. If it ever falls through, report an internal error rather
                // than crashing — matches the OCaml behavior of reporting an `EInternal`
                // `MethodBivariantInvariant` error.
                let inner1_subst = flow_typing_flow_common::type_subst::subst(
                    cx,
                    Some(use_op.dupe()),
                    true,
                    false,
                    flow_typing_flow_common::type_subst::Purpose::Normal,
                    &map1,
                    inner1.dupe(),
                );
                let inner2_subst = flow_typing_flow_common::type_subst::subst(
                    cx,
                    Some(use_op.dupe()),
                    true,
                    false,
                    flow_typing_flow_common::type_subst::Purpose::Normal,
                    &map2,
                    inner2.dupe(),
                );
                match (inner1_subst.deref(), inner2_subst.deref()) {
                    (DefT(lreason_f, deref!(FunT(_, ft1))), DefT(ureason_f, deref!(FunT(_, ft2)))) => {
                        funt_to_funt_method_bivariant(
                            cx,
                            env,
                            trace,
                            use_op,
                            &inner1_subst,
                            &inner2_subst,
                            lreason_f,
                            ft1,
                            ureason_f,
                            ft2,
                        )?;
                    }
                    _ => {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EInternal(Box::new((
                                type_util::loc_of_t(lt).dupe(),
                                InternalError::MethodBivariantInvariant(FlowSmolStr::from(
                                    "PolyT with FunT inner produced non-FunT after subst",
                                )),
                            ))),
                        )?;
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn can_try_method_bivariant(lt: &Type, ut: &Type) -> bool {
        match (lt.deref(), ut.deref()) {
            (_, IntersectionT(_, rep)) => rep
                .members_iter()
                .all(|ut| can_try_method_bivariant(lt, ut)),
            (IntersectionT(_, rep), _) => rep
                .members_iter()
                .any(|lt| can_try_method_bivariant(lt, ut)),
            (DefT(_, deref!(FunT(_, _))), DefT(_, deref!(FunT(_, _)))) => true,
            #[rustfmt::skip]
            (
                DefT(_, deref!(PolyT(deref!(PolyTData {
                    tparams: ps1,
                    t_out: deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
                DefT(_, deref!(PolyT(deref!(PolyTData {
                    tparams: ps2,
                    t_out: deref!(DefT(_, deref!(FunT(_, _)))),
                    ..
                })))),
            ) if ps1.len() == ps2.len() => true,
            _ => false,
        }
    }

    fn apply_method_bivariant<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        erase: bool,
        lt: &Type,
        ut: &Type,
    ) -> Result<(), FlowJsException> {
        match (lt.deref(), ut.deref()) {
            (_, IntersectionT(_, rep)) => {
                for ut in rep.members_iter() {
                    apply_method_bivariant(cx, env, trace, use_op.dupe(), erase, lt, ut)?;
                }
                Ok(())
            }
            (IntersectionT(_, rep), _) => {
                let mut cases: Vec<
                    Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>>,
                > = vec![];
                for lt in rep
                    .members_iter()
                    .filter(|lt| can_try_method_bivariant(lt, ut))
                {
                    let lt = lt.dupe();
                    let ut = ut.dupe();
                    let use_op = use_op.dupe();
                    cases.push(Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        apply_method_bivariant(cx, env, trace, use_op, erase, &lt, &ut)
                    }));
                }
                speculation_kit::try_custom(
                    cx,
                    env,
                    Some(use_op),
                    None,
                    None,
                    type_util::loc_of_t(lt).dupe(),
                    cases,
                )
            }
            _ => direct_method_bivariant(cx, env, trace, use_op, erase, lt, ut).map(|_| ()),
        }
    }

    fn signature_count(t: &Type) -> usize {
        match t.deref() {
            IntersectionT(_, rep) => rep.members_iter().map(signature_count).sum(),
            DefT(_, deref!(FunT(_, _))) => 1,
            #[rustfmt::skip]
            DefT(_, deref!(PolyT(deref!(PolyTData {
                t_out: deref!(DefT(_, deref!(FunT(_, _)))),
                ..
            })))) => 1,
            _ => 0,
        }
    }

    if can_try_method_bivariant(lt, ut) {
        let erase = signature_count(lt) > 1 || signature_count(ut) > 1;
        apply_method_bivariant(cx, env, trace, use_op, erase, lt, ut)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn recover_missing_props<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason_upper: &Reason,
    strictness_kind: TypeStrictnessKind,
    missing_props: &[Property],
) -> Result<(), FlowJsException> {
    for up in missing_props {
        let any = any_t::error_of_kind(AnyErrorKind::UnresolvedName, reason_upper.dupe());
        match property::property_type(up) {
            PropertyType::OrdinaryField {
                type_: ut,
                polarity: Polarity::Neutral,
                optional,
            } if strictness_kind.is_typescript_loose() => {
                // This no-op flow intentionally avoids the invariant constraint used for Flow
                // object subtyping while preserving the missing-property recovery path.
                FlowJs::rec_flow_t_with_env(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    &any,
                    &type_util::slot_value_t(&ut, optional),
                )?;
            }
            PropertyType::OrdinaryField {
                type_: ut,
                polarity: Polarity::Neutral,
                optional,
            } => {
                FlowJs::unify_slots_with_env(
                    cx,
                    env,
                    Some(trace),
                    use_op.dupe(),
                    UnifyCause::Uncategorized,
                    (&any, false),
                    (&ut, optional),
                )?;
            }
            up_pt => {
                if let Some((ut, optional)) = property::read_slot_of_property_type(&up_pt) {
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        &any,
                        &type_util::slot_value_t(&ut, optional),
                    )?;
                }
                if let Some(ut) = property::write_t_of_property_type(&up_pt, None) {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &ut, &any)?;
                }
            }
        }
    }
    Ok(())
}

/// Report the upper properties a subtyping lookup found nowhere in the lower
/// type or its prototype chain. Properties that look like a typo of an existing
/// one get their own error carrying the suggestion; the rest are named together
/// in a single error.
pub(crate) fn add_output_missing_props_from_lookup<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    data: &LookupPropsForSubtypingData,
    ids: Option<&properties::Set>,
) -> Result<(), FlowJsException> {
    let ids = ids.map(|ids| ids.iter().duped().collect::<Vec<_>>());
    let mut missing = vec![];
    let add_output_one = |cx: &mut Context<'cx>,
                          prop_name: Option<Name>,
                          suggestion: Option<FlowSmolStr>|
     -> Result<(), FlowJsException> {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropNotFoundInSubtyping(Box::new(EPropNotFoundInSubtypingData {
                lower: flow_js_utils::type_reference_with_reason_for_error(
                    &data.lower,
                    type_util::reason_of_t(&data.lower).dupe(),
                ),
                upper: flow_js_utils::type_reference_with_reason_for_error(
                    &data.upper,
                    type_util::reason_of_t(&data.upper).dupe(),
                ),
                prop_name,
                use_op: data.use_op.dupe(),
                suggestion,
            })),
        )
    };
    for (propref, _) in data.props.iter() {
        let name = name_of_propref(propref);
        let suggestion = name
            .as_ref()
            .zip(ids.as_ref())
            .and_then(|(name, ids)| prop_typo_suggestion_for_name(cx, ids, name));
        match (&name, suggestion) {
            (Some(name), None) => missing.push(name.dupe()),
            (_, suggestion) => add_output_one(cx, name.dupe(), suggestion)?,
        }
    }
    match Vec1::try_from_vec(missing) {
        Err(_) => Ok(()),
        // A lone missing property reads better as its own error, and that is all
        // an unbatched lookup ever has.
        Ok(prop_names) if prop_names.len() == 1 => {
            add_output_one(cx, Some(prop_names.first().dupe()), None)
        }
        Ok(prop_names) => flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropsNotFoundInSubtyping(Box::new(EPropsNotFoundInSubtypingData {
                prop_names,
                lower: flow_js_utils::type_reference_with_reason_for_error(
                    &data.lower,
                    type_util::reason_of_t(&data.lower).dupe(),
                ),
                upper: flow_js_utils::type_reference_with_reason_for_error(
                    &data.upper,
                    type_util::reason_of_t(&data.upper).dupe(),
                ),
                use_op: data.use_op.dupe(),
            })),
        ),
    }
}

pub(super) struct PropsToIndexerContext<'a> {
    pub(super) env: &'a FlowJsEnv,
    pub(super) trace: DepthTrace,
    pub(super) use_op: UseOp,
    pub(super) lower: Type,
    pub(super) upper: Type,
    pub(super) strictness_kind: TypeStrictnessKind,
    pub(super) upper_strictness_kind: TypeStrictnessKind,
    pub(super) lit: bool,
    pub(super) lower_upper_subtyping_obj_ts: Option<(Type, Type)>,
}

impl PropsToIndexerContext<'_> {
    pub(crate) fn flow_props_to_indexers<'cx>(
        &self,
        cx: &mut Context<'cx>,
        lower_props: &properties::PropertiesMap,
        upper_props: &[&properties::PropertiesMap],
        upper_dicts: &[DictType],
    ) -> Result<(), FlowJsException> {
        let [first_dict, rest_dicts @ ..] = upper_dicts else {
            return Ok(());
        };
        let env = self.env;
        let trace = self.trace;
        let use_op = &self.use_op;
        let lreason = type_util::reason_of_t(&self.lower);
        let ureason = type_util::reason_of_t(&self.upper);
        let strictness_kind = self.strictness_kind;
        let lit = self.lit;
        let is_inline_obj = is_inline_obj_t(&self.lower);
        let flow_prop_to_indexer = |cx: &mut Context<'cx>,
                                    lp: &Property,
                                    name: &Name,
                                    upper_dict: &DictType|
         -> Result<(), FlowJsException> {
            let DictType {
                value,
                dict_polarity,
                ..
            } = upper_dict;
            let lp_type = match lp.deref() {
                PropertyInner::Field(FieldData {
                    type_: lt,
                    polarity,
                    ..
                }) => PropertyType::OrdinaryField {
                    type_: lt.dupe(),
                    polarity: *polarity,
                    optional: false,
                },
                PropertyInner::Method {
                    type_: lt,
                    optional: true,
                    ..
                } => PropertyType::OrdinaryField {
                    type_: if strictness_kind.is_typescript_loose() {
                        properties::method_to_function_for_subtyping(lt)
                    } else {
                        lt.dupe()
                    },
                    polarity: Polarity::Positive,
                    optional: false,
                },
                _ => property_type_for_subtyping(lp, strictness_kind),
            };
            let up_type = PropertyType::OrdinaryField {
                type_: value.dupe(),
                polarity: *dict_polarity,
                optional: false,
            };
            let use_op = VirtualUseOp::frame(
                VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                    prop: Some(name.dupe()),
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                    lower_t: flow_js_utils::type_or_type_desc_for_error(&self.lower),
                    upper_t: flow_js_utils::type_or_type_desc_for_error(&self.upper),
                    lower_prop_loc: if is_inline_obj {
                        lower_prop_loc_for_compat(lit, lp, &lp_type, &up_type)
                    } else {
                        None
                    },
                })),
                use_op.dupe(),
            );
            if lit {
                match (
                    property::read_t_of_property_type(&lp_type),
                    property::read_t_of_property_type(&up_type),
                ) {
                    (Some(lt), Some(ut)) => {
                        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &lt, &ut)?;
                    }
                    _ => {}
                }
            } else {
                let propref =
                    type_util::mk_named_prop(lreason.dupe().replace_desc(None), false, name.dupe());
                let lower_upper_subtyping_obj_ts = self
                    .lower_upper_subtyping_obj_ts
                    .as_ref()
                    .map(|(lower, upper)| (lower, upper));
                let errs = rec_flow_p_inner(
                    cx,
                    env,
                    Some(trace),
                    use_op.dupe(),
                    None,
                    lower_upper_subtyping_obj_ts,
                    strictness_kind,
                    true,
                    &propref,
                    &lp_type,
                    &up_type,
                )?;
                add_output_prop_polarity_mismatch(
                    cx,
                    env,
                    use_op,
                    PropPolarityMismatchObject::Type(&self.lower),
                    PropPolarityMismatchObject::Type(&self.upper),
                    errs,
                    strictness_kind,
                )?;
            }
            Ok(())
        };
        if !env.in_implicit_instantiation() {
            for (name, lp) in lower_props.iter() {
                if upper_props.iter().any(|props| props.contains_key(name)) {
                    continue;
                }
                let key_type = flow_js_utils::type_of_key_name_with_env(env, name.dupe(), lreason);
                let mut matching = Vec::new();
                for ud in upper_dicts {
                    if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx, env, &key_type, &ud.key,
                    )? {
                        matching.push(ud);
                    }
                }
                if !matching.is_empty() {
                    let specific = flow_js_utils::most_specific_dicts(matching, |a, b| {
                        FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, a, b)
                    })?;
                    for ud in specific {
                        flow_prop_to_indexer(cx, lp, name, ud)?;
                    }
                    continue;
                }
                if self.upper_strictness_kind.is_typescript_loose() {
                    // A TypeScript index signature only constrains the properties whose key it
                    // applies to.
                    continue;
                }
                // Without object types (`inst_structural_subtype`), the caller only passes
                // props whose key already passed this check.
                let Some((lower_obj_t, upper_obj_t)) = &self.lower_upper_subtyping_obj_ts else {
                    continue;
                };
                let expected = flow_js_utils::union_of_dict_keys(ureason.dupe(), upper_dicts);
                let indexer_loc = type_util::ref_loc_of_t(&first_dict.key).dupe();
                let indexer_desc = flow_js_utils::type_or_type_desc_for_error(&expected);
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EIndexerCheckFailed(Box::new(EIndexerCheckFailedData {
                        prop_name: name.dupe(),
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            upper_obj_t,
                            ureason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            lower_obj_t,
                            lreason.dupe(),
                        ),
                        indexer_loc,
                        indexer_desc,
                        use_op: use_op.dupe(),
                    })),
                )?;
            }
        } else {
            let mut keys_list = Vec::new();
            for (name, lp) in lower_props.iter() {
                if upper_props.iter().any(|props| props.contains_key(name)) {
                    continue;
                }
                let key_type = flow_js_utils::type_of_key_name_with_env(env, name.dupe(), lreason);
                if rest_dicts.is_empty() {
                    flow_prop_to_indexer(cx, lp, name, first_dict)?;
                    keys_list.push(key_type);
                } else {
                    // Use `type_of_key_name` (which keeps `NumericStrKeyT`) when routing a prop
                    // among multiple indexers so numeric keys match `[index: number]` even during
                    // implicit instantiation.
                    let routing_key = flow_js_utils::type_of_key_name(name.dupe(), lreason);
                    let mut matching = Vec::new();
                    for ud in upper_dicts {
                        if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                            cx,
                            env,
                            &routing_key,
                            &ud.key,
                        )? {
                            matching.push(ud);
                        }
                    }
                    let matched_concrete = !matching.is_empty();
                    // Disjoint indexers already fail via the union key check below without
                    // spurious value errors.
                    let targets = flow_js_utils::most_specific_dicts(matching, |a, b| {
                        FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, a, b)
                    })?;
                    for ud in targets {
                        flow_prop_to_indexer(cx, lp, name, ud)?;
                    }
                    // Props already covered by an indexer are checked above and do not need to
                    // flow into `target_key` again; omitting them prevents `NumericStrKeyT`
                    // leakage.
                    if !matched_concrete {
                        keys_list.push(key_type);
                    }
                }
            }
            let keys = type_util::union_of_ts(lreason.dupe(), keys_list, None);
            let target_key = flow_js_utils::union_of_dict_keys(ureason.dupe(), upper_dicts);
            FlowJs::rec_flow_t_with_env(
                cx,
                env,
                trace,
                VirtualUseOp::frame(
                    VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(
                        IndexerKeyCompatibilityData {
                            lower: lreason.dupe(),
                            upper: ureason.dupe(),
                            lower_t: flow_js_utils::type_or_type_desc_for_error(&self.lower),
                            upper_t: flow_js_utils::type_or_type_desc_for_error(&self.upper),
                        },
                    )),
                    use_op.dupe(),
                ),
                &keys,
                &target_key,
            )?;
        }
        Ok(())
    }
}

pub(crate) struct DictsSubtypingContext<'a> {
    pub(crate) env: &'a FlowJsEnv,
    pub(crate) trace: DepthTrace,
    pub(crate) use_op: UseOp,
    pub(crate) lower: Type,
    pub(crate) upper: Type,
    pub(crate) strictness_kind: TypeStrictnessKind,
    pub(crate) lit: bool,
    pub(crate) check_extra_lower_dicts: bool,
    /// Whether the upper index signatures are related as TypeScript relates them.
    pub(crate) typescript_upper: bool,
    pub(crate) lower_upper_subtyping_obj_ts: Option<(Type, Type)>,
}

impl DictsSubtypingContext<'_> {
    pub(crate) fn check_dicts<'cx>(
        &self,
        cx: &mut Context<'cx>,
        ldicts: &[DictType],
        udicts: &[DictType],
    ) -> Result<(), FlowJsException> {
        if ldicts.is_empty() || udicts.is_empty() {
            return Ok(());
        }
        let env = self.env;
        let trace = self.trace;
        let use_op = &self.use_op;
        let l = &self.lower;
        let u = &self.upper;
        let lreason = type_util::reason_of_t(l);
        let ureason = type_util::reason_of_t(u);
        let strictness_kind = self.strictness_kind;
        let lit = self.lit;
        let lower_upper_subtyping_obj_ts = self
            .lower_upper_subtyping_obj_ts
            .as_ref()
            .map(|(lo, uo)| (lo, uo));

        let mk_key_use_op = || {
            VirtualUseOp::frame(
                VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(IndexerKeyCompatibilityData {
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                    lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                    upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                })),
                use_op.dupe(),
            )
        };

        let check_key = |cx: &mut Context<'cx>,
                         lk: &Type,
                         lpolarity: Polarity,
                         uk: &Type,
                         upolarity: Polarity,
                         report_polarity: bool|
         -> Result<(), FlowJsException> {
            let use_op_k = mk_key_use_op();
            if lit {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op_k, lk, uk)?;
            } else {
                let errs = rec_flow_p_inner(
                    cx,
                    env,
                    Some(trace),
                    use_op_k.dupe(),
                    None,
                    lower_upper_subtyping_obj_ts,
                    strictness_kind,
                    report_polarity,
                    &PropRef::Computed {
                        reason: type_util::reason_of_t(uk).dupe(),
                        type_: uk.dupe(),
                        fallback_loc: None,
                    },
                    &PropertyType::OrdinaryField {
                        type_: lk.dupe(),
                        polarity: lpolarity,
                        optional: false,
                    },
                    &PropertyType::OrdinaryField {
                        type_: uk.dupe(),
                        polarity: upolarity,
                        optional: false,
                    },
                )?;
                add_output_prop_polarity_mismatch(
                    cx,
                    env,
                    use_op_k,
                    PropPolarityMismatchObject::Type(l),
                    PropPolarityMismatchObject::Type(u),
                    errs,
                    strictness_kind,
                )?;
            }
            Ok(())
        };

        let check_prop_against_ud = |cx: &mut Context<'cx>,
                                     lp_type: &PropertyType,
                                     lower_prop_loc: Option<ALoc>,
                                     ud: &DictType|
         -> Result<(), FlowJsException> {
            let use_op_v = VirtualUseOp::frame(
                VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                    prop: None,
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                    lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                    upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                    lower_prop_loc,
                })),
                use_op.dupe(),
            );
            let up_type = PropertyType::OrdinaryField {
                type_: ud.value.dupe(),
                polarity: ud.dict_polarity,
                optional: false,
            };
            if lit {
                if let Some(lt) = property::read_t_of_property_type(lp_type)
                    .or_else(|| property::write_t_of_property_type(lp_type, None))
                {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op_v, &lt, &ud.value)?;
                }
            } else {
                let errs = rec_flow_p_inner(
                    cx,
                    env,
                    Some(trace),
                    use_op_v.dupe(),
                    None,
                    lower_upper_subtyping_obj_ts,
                    strictness_kind,
                    true,
                    &PropRef::Computed {
                        reason: type_util::reason_of_t(&ud.value).dupe(),
                        type_: ud.value.dupe(),
                        fallback_loc: None,
                    },
                    lp_type,
                    &up_type,
                )?;
                add_output_prop_polarity_mismatch(
                    cx,
                    env,
                    use_op_v,
                    PropPolarityMismatchObject::Type(l),
                    PropPolarityMismatchObject::Type(u),
                    errs,
                    strictness_kind,
                )?;
            }
            Ok(())
        };

        let check_value =
            |cx: &mut Context<'cx>, ld: &DictType, ud: &DictType| -> Result<(), FlowJsException> {
                let lp_type = PropertyType::OrdinaryField {
                    type_: ld.value.dupe(),
                    polarity: ld.dict_polarity,
                    optional: false,
                };
                let lower_prop_loc = if is_inline_obj_t(l) {
                    lower_prop_loc_for_dict_pair_compat(lit, ld, ud)
                } else {
                    None
                };
                check_prop_against_ud(cx, &lp_type, lower_prop_loc, ud)
            };

        let key_sub = |cx: &mut Context<'cx>, a: &Type, b: &Type| {
            flow_js_utils::indexer_key_subtype(a, b, |x, y| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, x, y)
            })
        };

        // A TypeScript upper index signature is related as TypeScript relates it
        // (`indexSignaturesRelatedTo`): one whose key is generic as a mapped type over that key,
        // which the lower keys must be keys of; one whose value is `any` beside a `string` one
        // always holds; and otherwise, for each member of its key, its value is related to those
        // of the lower index signatures that apply to the member, or, when none does and the lower
        // type is an object type without call signatures, whose index signatures TypeScript
        // infers, to those of each lower one whose key applies to the member. A member that no
        // lower index signature applies to is missing. A key applies to an index signature whose
        // key it is a subtype of, a number also to one that covers every string, and a numeric
        // string also to one that covers every number (`isApplicableIndexType`).
        if self.typescript_upper {
            let is_sub = |cx: &mut Context<'cx>, a: &Type, b: &Type| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, a, b)
            };
            let str_t = str_module_t::make(lreason.dupe());
            let num_t = num_module_t::make(lreason.dupe());
            let num_str_t = Type::new(TemplateLiteralT {
                reason: lreason.dupe(),
                from_annot: false,
                quasis: vec![FlowSmolStr::new_inline(""), FlowSmolStr::new_inline("")],
                types: vec![num_t.dupe()],
            });
            let applies = |cx: &mut Context<'cx>, k: &Type, target: &Type| {
                Ok::<_, FlowJsException>(
                    is_sub(cx, k, target)?
                        || (is_sub(cx, &str_t, target)? && is_sub(cx, k, &num_t)?)
                        || (is_sub(cx, &num_t, target)? && is_sub(cx, k, &num_str_t)?),
                )
            };
            let inferable = matches!(
                l.deref(),
                DefT(_, d) if matches!(d.deref(), ObjT(o) if o.call_t.is_none())
            );
            let mut has_string_index = None;
            for ud in udicts {
                if !type_subst::free_var_finder(cx, None, &ud.key).is_empty() {
                    for ld in ldicts {
                        check_key(
                            cx,
                            &ld.key,
                            ld.dict_polarity,
                            &ud.key,
                            ud.dict_polarity,
                            false,
                        )?;
                        check_value(cx, ld, ud)?;
                    }
                    continue;
                }
                let values = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx,
                    env,
                    Some(trace),
                    type_util::reason_of_t(&ud.value),
                    &ud.value,
                )?;
                if values.iter().any(|t| matches!(t.deref(), AnyT(..))) {
                    let has = match has_string_index {
                        Some(has) => has,
                        None => {
                            let mut has = false;
                            for d in udicts {
                                if is_sub(cx, &str_t, &d.key)? {
                                    has = true;
                                    break;
                                }
                            }
                            has_string_index = Some(has);
                            has
                        }
                    };
                    if has {
                        continue;
                    }
                }
                let members = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx,
                    env,
                    Some(trace),
                    type_util::reason_of_t(&ud.key),
                    &ud.key,
                )?;
                for member in &members {
                    let mut applicable = Vec::new();
                    for ld in ldicts {
                        if applies(cx, member, &ld.key)? {
                            applicable.push(ld);
                        }
                    }
                    if !applicable.is_empty() {
                        let specific = flow_js_utils::most_specific_dicts(applicable, |a, b| {
                            is_sub(cx, a, b)
                        })?;
                        if let [ld] = specific.as_slice() {
                            check_value(cx, ld, ud)?;
                        } else {
                            let combined_prop = flow_js_utils::get_prop_t_kit::property_of_dicts(
                                cx,
                                env,
                                lreason,
                                &specific,
                                |t| t,
                            );
                            let lp_type = property::property_type(&combined_prop);
                            check_prop_against_ud(cx, &lp_type, None, ud)?;
                        }
                    } else if inferable {
                        for ld in ldicts {
                            if applies(cx, &ld.key, member)? {
                                check_value(cx, ld, ud)?;
                            }
                        }
                    } else {
                        let all_lkeys = flow_js_utils::union_of_dict_keys(lreason.dupe(), ldicts);
                        FlowJs::rec_flow_t_with_env(
                            cx,
                            env,
                            trace,
                            mk_key_use_op(),
                            member,
                            &all_lkeys,
                        )?;
                    }
                }
            }
            return Ok(());
        }

        if let ([ld], [ud]) = (ldicts, udicts) {
            // Don't report polarity errors on keys when check_value immediately checks them.
            check_key(
                cx,
                &ld.key,
                ld.dict_polarity,
                &ud.key,
                ud.dict_polarity,
                false,
            )?;
            check_value(cx, ld, ud)?;
            return Ok(());
        }

        let is_any_key = |cx: &mut Context<'cx>, k: &Type| {
            flow_js_utils::is_any_indexer_key(k, |x, y| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, x, y)
            })
        };
        let keys_overlap = |cx: &mut Context<'cx>, a: &Type, b: &Type| {
            flow_js_utils::indexer_keys_overlap(a, b, |x, y| {
                FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, x, y)
            })
        };
        let combined_polarity = |dicts: &[DictType]| {
            if dicts.iter().all(|d| d.dict_polarity == Polarity::Positive) {
                Polarity::Positive
            } else if dicts.iter().all(|d| d.dict_polarity == Polarity::Negative) {
                Polarity::Negative
            } else {
                Polarity::Neutral
            }
        };

        for (u_idx, ud) in udicts.iter().enumerate() {
            // An `any`-keyed upper indexer covers lower indexers not shadowed by a more specific
            // non-`any` upper indexer in `udicts`.
            if is_any_key(cx, &ud.key)? {
                for ld in ldicts {
                    let mut shadowed = false;
                    if !is_any_key(cx, &ld.key)? {
                        for (other_idx, other_ud) in udicts.iter().enumerate() {
                            if other_idx != u_idx
                                && !is_any_key(cx, &other_ud.key)?
                                && key_sub(cx, &ld.key, &other_ud.key)?
                            {
                                shadowed = true;
                                break;
                            }
                        }
                    }
                    if !shadowed {
                        check_value(cx, ld, ud)?;
                    }
                }
                continue;
            }
            let mut covering = Vec::new();
            let mut partially_overlapping = Vec::new();
            let mut sub_dicts = Vec::new();
            let mut ordinary_sub_dicts = Vec::new();
            for ld in ldicts {
                if key_sub(cx, &ud.key, &ld.key)? {
                    covering.push(ld);
                } else {
                    if key_sub(cx, &ld.key, &ud.key)? {
                        sub_dicts.push(ld);
                    } else if keys_overlap(cx, &ld.key, &ud.key)? {
                        partially_overlapping.push(ld);
                    }
                    if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx, env, &ld.key, &ud.key,
                    )? {
                        ordinary_sub_dicts.push(ld);
                    }
                }
            }
            // Keep any lower indexer strictly more specific than `ud` unless `udicts` itself has
            // a strictly-more-specific indexer covering that lower indexer's key.
            let mut unshadowed_sub_dicts = Vec::new();
            for &ld in &sub_dicts {
                let mut shadowed = false;
                for (other_idx, other_ud) in udicts.iter().enumerate() {
                    if other_idx != u_idx
                        && key_sub(cx, &other_ud.key, &ud.key)?
                        && !key_sub(cx, &ud.key, &other_ud.key)?
                        && key_sub(cx, &ld.key, &other_ud.key)?
                    {
                        shadowed = true;
                        break;
                    }
                }
                if !shadowed {
                    unshadowed_sub_dicts.push(ld);
                }
            }
            // Keep any partially overlapping lower indexer unless every overlapping member of
            // `ld.key` is covered by another upper indexer in `udicts`.
            let mut unshadowed_partial = Vec::new();
            for ld in partially_overlapping {
                let mut unshadowed_overlap = false;
                if let UnionT(_, rep) = ld.key.deref() {
                    for m in rep.members_iter() {
                        if keys_overlap(cx, m, &ud.key)? {
                            let mut covered_by_other = false;
                            for (other_idx, other_ud) in udicts.iter().enumerate() {
                                if other_idx != u_idx && key_sub(cx, m, &other_ud.key)? {
                                    covered_by_other = true;
                                    break;
                                }
                            }
                            if !covered_by_other {
                                unshadowed_overlap = true;
                                break;
                            }
                        }
                    }
                } else {
                    unshadowed_overlap = true;
                }
                if unshadowed_overlap {
                    unshadowed_partial.push(ld);
                }
            }
            if !covering.is_empty() {
                let specific = flow_js_utils::most_specific_dicts(covering, |a, b| {
                    FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, a, b)
                })?;
                if let [ld] = specific.as_slice() {
                    check_value(cx, ld, ud)?;
                } else {
                    // Combine incomparable overlapping lower indexers into a single intersected
                    // property so `{[k: boolean | symbol]: A, [k: symbol | bigint]: B}` satisfies
                    // `{readonly [k: symbol]: A & B}`.
                    let combined_prop = flow_js_utils::get_prop_t_kit::property_of_dicts(
                        cx,
                        env,
                        lreason,
                        &specific,
                        |t| t,
                    );
                    let lp_type = property::property_type(&combined_prop);
                    check_prop_against_ud(cx, &lp_type, None, ud)?;
                }
                for ld in unshadowed_sub_dicts.into_iter().chain(unshadowed_partial) {
                    check_value(cx, ld, ud)?;
                }
            } else if (!sub_dicts.is_empty() || !unshadowed_partial.is_empty()) && {
                let overlap_keys: Vec<Type> = sub_dicts
                    .iter()
                    .chain(unshadowed_partial.iter())
                    .map(|d| d.key.dupe())
                    .collect();
                let overlap_union = type_util::union_of_ts(lreason.dupe(), overlap_keys, None);
                key_sub(cx, &ud.key, &overlap_union)?
            } {
                for ld in unshadowed_sub_dicts.into_iter().chain(unshadowed_partial) {
                    check_value(cx, ld, ud)?;
                }
            } else if (lit || ud.dict_polarity == Polarity::Positive)
                && !ordinary_sub_dicts.is_empty()
            {
                // Check all unshadowed sub-dicts (including numeric sub-indexers like `[number]`)
                // and partially overlapping lower dicts so e.g.
                // `{readonly [k: `a${string}`]: number, readonly [index: number]: string}`
                // cannot slip past `{readonly [k: string]: number}`.
                for ld in unshadowed_sub_dicts.into_iter().chain(unshadowed_partial) {
                    check_value(cx, ld, ud)?;
                }
            } else {
                let all_lkeys = flow_js_utils::union_of_dict_keys(lreason.dupe(), ldicts);
                let lpolarity = combined_polarity(ldicts);
                // Only report polarity errors on keys when no `check_value` runs below.
                check_key(
                    cx,
                    &all_lkeys,
                    lpolarity,
                    &ud.key,
                    ud.dict_polarity,
                    unshadowed_sub_dicts.is_empty() && unshadowed_partial.is_empty(),
                )?;
                for ld in unshadowed_sub_dicts.into_iter().chain(unshadowed_partial) {
                    check_value(cx, ld, ud)?;
                }
            }
        }

        if self.check_extra_lower_dicts {
            let all_ukeys = flow_js_utils::union_of_dict_keys(ureason.dupe(), udicts);
            let upolarity = combined_polarity(udicts);
            for ld in ldicts {
                let mut covered = false;
                for ud in udicts {
                    if key_sub(cx, &ld.key, &ud.key)? {
                        covered = true;
                        break;
                    }
                }
                if !covered && !key_sub(cx, &ld.key, &all_ukeys)? {
                    check_key(cx, &ld.key, ld.dict_polarity, &all_ukeys, upolarity, true)?;
                }
            }
        }

        Ok(())
    }
}

fn flow_obj_to_obj<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (l, u): (&Type, &Type),
    lreason: &Reason,
    l_obj: &Rc<ObjType>,
    ureason: &Reason,
    u_obj: &Rc<ObjType>,
) -> Result<(), FlowJsException> {
    let ObjType {
        flags: lflags,
        call_t: lcall,
        props_tmap: lflds,
        proto_t: lproto,
        strictness_kind: lstrictness_kind,
        literal: _,
    } = &**l_obj;
    let ObjType {
        flags: rflags,
        call_t: ucall,
        props_tmap: uflds,
        proto_t: uproto,
        strictness_kind: ustrictness_kind,
        literal: _,
    } = &**u_obj;
    let strictness_kind = lstrictness_kind.join(*ustrictness_kind);

    // if inflowing type is literal (thus guaranteed to be
    // unaliased), propertywise subtyping is sound
    let lit = l_obj.literal.is_literal();
    let is_inline_obj = l_obj.literal.is_inline();
    // If both are dictionaries, ensure the keys and values are compatible
    // with each other.
    let ldicts = obj_type::get_dicts(&lflags.obj_kind);
    let udicts = obj_type::get_dicts(&rflags.obj_kind);

    if !ldicts.is_empty() && !udicts.is_empty() {
        let l_t = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
        let u_t = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
        DictsSubtypingContext {
            env,
            trace,
            use_op: use_op.dupe(),
            lower: l.dupe(),
            upper: u.dupe(),
            strictness_kind,
            lit,
            check_extra_lower_dicts: !ustrictness_kind.is_typescript_loose(),
            typescript_upper: ustrictness_kind.is_typescript_loose(),
            lower_upper_subtyping_obj_ts: Some((l_t, u_t)),
        }
        .check_dicts(cx, ldicts, udicts)?;
    }

    // TS consumers need exact object types to behave structurally for non-literal
    // values, but this also suppresses Flow's usual excess-property check for
    // object literals like `{a: 1, b: 2} as {a: number}`. TypeScript still
    // reports those as excess properties, so this is a known compatibility gap.
    if rflags.obj_kind == ObjKind::Exact
        && !u_obj.literal.is_literal()
        && !strictness_kind.is_typescript_loose()
    {
        if !obj_type::is_exact(&lflags.obj_kind) {
            let l_t = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
            flow_js_utils::exact_obj_error(cx, env, &lflags.obj_kind, use_op.dupe(), u, &l_t)?;
        }
        let missing_props: Vec<Name> = cx
            .find_props(lflds.dupe())
            .keys()
            .filter(|name| !cx.has_prop(uflds.dupe(), name))
            .map(Dupe::dupe)
            .collect();
        if let Ok(missing_props) = Vec1::try_from_vec(missing_props) {
            let l_t = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
            let u_t = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropsExtraAgainstExactObject(Box::new(
                    EPropsExtraAgainstExactObjectData {
                        prop_names: missing_props,
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            &l_t,
                            lreason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            &u_t,
                            ureason.dupe(),
                        ),
                        use_op: use_op.dupe(),
                    },
                )),
            )?;
        }
        if let Some(_lcall) = lcall {
            if ucall.is_none() {
                let prop = Some(Name::new("$call"));
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                        EPropNotFoundInSubtypingData {
                            prop_name: prop,
                            lower: flow_js_utils::type_reference_with_reason_for_error(
                                u,
                                ureason.dupe(),
                            ),
                            upper: flow_js_utils::type_reference_with_reason_for_error(
                                l,
                                lreason.dupe(),
                            ),
                            use_op: use_op.dupe(),
                            suggestion: None,
                        },
                    )),
                )?;
            }
        }
    }

    match ucall {
        Some(ucall_id) => {
            let prop_name = Some(Name::new("$call"));
            match lcall {
                Some(lcall_id) => {
                    let call_use_op = type_util::strip_top_call_results(use_op.dupe());
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        call_use_op,
                        &cx.find_call(*lcall_id),
                        &cx.find_call(*ucall_id),
                    )?;
                }
                None => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                            EPropNotFoundInSubtypingData {
                                lower: flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    lreason.dupe(),
                                ),
                                upper: flow_js_utils::type_reference_with_reason_for_error(
                                    u,
                                    ureason.dupe(),
                                ),
                                prop_name,
                                use_op: use_op.dupe(),
                                suggestion: None,
                            },
                        )),
                    )?;
                }
            }
        }
        None => {}
    }

    // Properties in u must either exist in l, or match l's indexer.
    type InvSubFailed = Vec<(Name, Type, Type)>;
    type DeferredCovariantProp = (Name, UseOp, Type, bool, Type, bool);
    type LhsMissing = Vec<(Name, Property)>;
    type PolMismatchErrs = Vec<(Option<Name>, (Polarity, Polarity))>;
    let root_op = {
        let mut cur = &use_op;
        loop {
            match root_of_use_op(cur) {
                VirtualRootUseOp::Speculation(inner) => cur = inner,
                root => break root,
            }
        }
    };
    let is_common_interface = matches!(root_op, VirtualRootUseOp::ConformToCommonInterface(_));
    let (
        invariant_subtyping_failed_prop_names,
        deferred_covariant_props,
        lhs_missing_props,
        polarity_mismatch_errs,
    ): (
        InvSubFailed,
        Vec<DeferredCovariantProp>,
        LhsMissing,
        PolMismatchErrs,
    ) = {
        let mut invariant_subtyping_failed_prop_names: InvSubFailed = Vec::new();
        let mut deferred_covariant_props: Vec<DeferredCovariantProp> = Vec::new();
        let mut lhs_missing_props: LhsMissing = Vec::new();
        let mut polarity_mismatch_errs: PolMismatchErrs = Vec::new();
        let u_props = cx.find_props(uflds.dupe());
        let l_props = cx.find_props(lflds.dupe());
        let can_group_covariant = !env.speculating()
            && !env.in_implicit_instantiation()
            && !is_common_interface
            && u_props.len() > 1;
        let inline_key_loc_counts: HashMap<Option<ALoc>, usize> =
            if can_group_covariant && is_inline_obj {
                let mut counts: HashMap<Option<ALoc>, usize> = HashMap::new();
                for name in u_props.keys() {
                    if let Some(lp) = l_props.get(name) {
                        *counts.entry(property::first_loc(lp)).or_insert(0) += 1;
                    }
                }
                counts
            } else {
                HashMap::new()
            };
        let is_grouped_covariant_prop = |lp: &Property| -> bool {
            if !can_group_covariant {
                return false;
            }
            if !is_inline_obj {
                return true;
            }
            let key_loc = property::first_loc(lp);
            inline_key_loc_counts.get(&key_loc).copied().unwrap_or(0) > 1
        };
        let mut check_covariant_slot = |cx: &mut Context<'cx>,
                                        name: &Name,
                                        prop_use_op: UseOp,
                                        lower_slot: (&Type, bool),
                                        upper_slot: (&Type, bool),
                                        defer_for_grouping: bool|
         -> Result<(), FlowJsException> {
            if defer_for_grouping {
                deferred_covariant_props.push((
                    name.dupe(),
                    prop_use_op,
                    lower_slot.0.dupe(),
                    lower_slot.1,
                    upper_slot.0.dupe(),
                    upper_slot.1,
                ));
                Ok(())
            } else {
                FlowJs::flow_slot_with_env(
                    cx,
                    env,
                    Some(trace),
                    prop_use_op,
                    lower_slot,
                    upper_slot,
                )
            }
        };
        for (name, up) in u_props.iter() {
            // Lazily construct reason_prop and propref - only needed in non-literal
            // and non-invariant-subtyping branches.
            let mk_propref = || {
                let reason_prop = ureason.dupe().replace_desc(None);
                type_util::mk_named_prop(reason_prop, false, name.dupe())
            };
            // Lazily construct the Frame use_op - two Arc allocations per property.
            // In the literal case where read_t returns None, this avoids wasted work.
            let mk_use_op_with_loc = |lower_prop_loc: Option<ALoc>| {
                VirtualUseOp::frame(
                    VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                        prop: Some(name.dupe()),
                        lower: lreason.dupe(),
                        upper: ureason.dupe(),
                        lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                        lower_prop_loc,
                    })),
                    use_op.dupe(),
                )
            };
            let mk_use_op = || mk_use_op_with_loc(None);
            match (l_props.get(name), ldicts) {
                (Some(lp), _) => {
                    let mk_prop_use_op = || {
                        mk_use_op_with_loc(
                            is_inline_obj
                                .then(|| property::read_value_loc_or_key_loc(lp))
                                .flatten(),
                        )
                    };
                    if lit {
                        // prop from unaliased LB: check <:
                        let bivariant_handled = if strictness_kind.is_typescript_loose() {
                            try_property_method_bivariant(cx, env, trace, mk_prop_use_op(), lp, up)?
                        } else {
                            false
                        };
                        if !bivariant_handled {
                            match (
                                property::read_slot_of_property_type(&property_type_for_subtyping(
                                    lp,
                                    strictness_kind,
                                )),
                                property::read_slot_of_property_type(&property::property_type(up)),
                            ) {
                                (Some((lt, lower_optional)), Some((ut, upper_optional))) => {
                                    check_covariant_slot(
                                        cx,
                                        name,
                                        mk_prop_use_op(),
                                        (&lt, lower_optional),
                                        (&ut, upper_optional),
                                        is_grouped_covariant_prop(lp),
                                    )?;
                                }
                                _ => {}
                            }
                        }
                    } else {
                        // prop from aliased LB
                        let bivariant_handled = if strictness_kind.is_typescript_loose() {
                            try_property_method_bivariant(cx, env, trace, mk_prop_use_op(), lp, up)?
                        } else {
                            false
                        };
                        let additional_polarity_mismatch_errs = if bivariant_handled {
                            vec![]
                        } else {
                            match (
                                property_type_for_subtyping(lp, strictness_kind),
                                property::property_type(up),
                            ) {
                                (
                                    PropertyType::OrdinaryField {
                                        type_: ref lt,
                                        polarity: Polarity::Neutral,
                                        optional: lower_optional,
                                    },
                                    PropertyType::OrdinaryField {
                                        type_: ref ut,
                                        polarity: Polarity::Neutral,
                                        optional: upper_optional,
                                    },
                                ) if strictness_kind.is_typescript_loose() => {
                                    // TS treats read-write-on-both-sides property type mismatch
                                    // in extends/implements/instantiation as covariant, not
                                    // invariant. Skip the try_unify path and do a covariant
                                    // subtype check; do not record this property as an
                                    // invariant-subtyping failure.
                                    check_covariant_slot(
                                        cx,
                                        name,
                                        mk_prop_use_op(),
                                        (lt, lower_optional),
                                        (ut, upper_optional),
                                        is_grouped_covariant_prop(lp),
                                    )?;
                                    vec![]
                                }
                                (
                                    PropertyType::OrdinaryField {
                                        type_: ref lt,
                                        polarity: Polarity::Positive | Polarity::Neutral,
                                        optional: lower_optional,
                                    },
                                    PropertyType::OrdinaryField {
                                        type_: ref ut,
                                        polarity: Polarity::Positive,
                                        optional: upper_optional,
                                    },
                                ) if is_grouped_covariant_prop(lp) => {
                                    check_covariant_slot(
                                        cx,
                                        name,
                                        mk_prop_use_op(),
                                        (lt, lower_optional),
                                        (ut, upper_optional),
                                        true,
                                    )?;
                                    vec![]
                                }
                                (
                                    PropertyType::OrdinaryField {
                                        type_: ref lt,
                                        polarity: Polarity::Neutral,
                                        optional: lower_optional,
                                    },
                                    PropertyType::OrdinaryField {
                                        type_: ref ut,
                                        polarity: Polarity::Neutral,
                                        optional: upper_optional,
                                    },
                                ) if !env.speculating() => {
                                    let failed = match FlowJs::try_unify_slots_with_env(
                                        cx,
                                        env,
                                        trace,
                                        (lt, lower_optional),
                                        mk_use_op(),
                                        (ut, upper_optional),
                                    ) {
                                        Ok(()) => false,
                                        Err(FlowJsException::SpeculationSingletonError) => true,
                                        Err(other) => return Err(other),
                                    };
                                    if failed {
                                        invariant_subtyping_failed_prop_names.push((
                                            name.dupe(),
                                            type_util::slot_value_t(lt, lower_optional),
                                            type_util::slot_value_t(ut, upper_optional),
                                        ));
                                    }
                                    vec![]
                                }
                                (lp_type, up_type) => {
                                    let l_t = Type::new(DefT(
                                        lreason.dupe(),
                                        DefT::new(ObjT(l_obj.dupe())),
                                    ));
                                    let u_t = Type::new(DefT(
                                        ureason.dupe(),
                                        DefT::new(ObjT(u_obj.dupe())),
                                    ));
                                    let prop_use_op = mk_use_op_with_loc(if is_inline_obj {
                                        lower_prop_loc_for_compat(false, lp, &lp_type, &up_type)
                                    } else {
                                        None
                                    });
                                    rec_flow_p_inner(
                                        cx,
                                        env,
                                        Some(trace),
                                        prop_use_op,
                                        None,
                                        Some((&l_t, &u_t)),
                                        strictness_kind,
                                        true,
                                        &mk_propref(),
                                        &lp_type,
                                        &up_type,
                                    )?
                                }
                            }
                        };
                        polarity_mismatch_errs.extend(additional_polarity_mismatch_errs);
                    }
                }
                // TypeScript never checks a source index signature against an optional target
                // property that the source does not declare.
                (None, _)
                    if !ldicts.is_empty()
                        && ustrictness_kind.is_typescript_loose()
                        && property::is_optional(up) => {}
                (None, _) if !ldicts.is_empty() && !flow_js_utils::is_dictionary_exempt(name) => {
                    let up_for_idx = match up.deref() {
                        PropertyInner::Field(FieldData {
                            type_: ut,
                            polarity,
                            ..
                        }) => PropertyType::OrdinaryField {
                            type_: ut.dupe(),
                            polarity: *polarity,
                            optional: false,
                        },
                        PropertyInner::Method {
                            type_: ut,
                            optional: true,
                            ..
                        } => PropertyType::OrdinaryField {
                            type_: ut.dupe(),
                            polarity: Polarity::Positive,
                            optional: false,
                        },
                        _ => property::property_type(up),
                    };
                    let subtype_prop_against_upper =
                        |cx: &mut Context<'cx>,
                         lp_for_idx: &PropertyType,
                         lower_prop_loc: Option<ALoc>,
                         polarity_mismatch_errs: &mut PolMismatchErrs|
                         -> Result<(), FlowJsException> {
                            if lit {
                                if let (Some(lt), Some(ut)) = (
                                    property::read_t_of_property_type(lp_for_idx),
                                    property::read_t_of_property_type(&up_for_idx),
                                ) {
                                    FlowJs::rec_flow_t_with_env(
                                        cx,
                                        env,
                                        trace,
                                        mk_use_op_with_loc(lower_prop_loc),
                                        &lt,
                                        &ut,
                                    )?;
                                }
                            } else {
                                let l_t =
                                    Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
                                let u_t =
                                    Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
                                let additional = rec_flow_p_inner(
                                    cx,
                                    env,
                                    Some(trace),
                                    mk_use_op_with_loc(lower_prop_loc),
                                    None,
                                    Some((&l_t, &u_t)),
                                    strictness_kind,
                                    true,
                                    &mk_propref(),
                                    lp_for_idx,
                                    &up_for_idx,
                                )?;
                                polarity_mismatch_errs.extend(additional);
                            }
                            Ok(())
                        };
                    let subtype_against_indexer =
                        |cx: &mut Context<'cx>,
                         dict: &DictType,
                         polarity_mismatch_errs: &mut PolMismatchErrs|
                         -> Result<(), FlowJsException> {
                            let lp_for_idx = PropertyType::OrdinaryField {
                                type_: dict.value.dupe(),
                                polarity: dict.dict_polarity,
                                optional: false,
                            };
                            let lower_prop_loc = if is_inline_obj {
                                lower_prop_loc_for_dict_compat(lit, dict, &up_for_idx)
                            } else {
                                None
                            };
                            subtype_prop_against_upper(
                                cx,
                                &lp_for_idx,
                                lower_prop_loc,
                                polarity_mismatch_errs,
                            )
                        };
                    let key_type = flow_js_utils::type_of_key_name_with_env(
                        env,
                        name.dupe(),
                        &ureason.dupe().replace_desc(None),
                    );
                    let is_optional_readonly = property::is_optional(up)
                        && (lit || property::polarity(up) == Polarity::Positive)
                        && !env.in_implicit_instantiation();
                    if let [dict] = ldicts {
                        if is_optional_readonly {
                            // If the upper property is optional and readonly (or this is a lit check)
                            // then we only need to check the lower indexer type against the upper
                            // property type if the upper property key is covered by the lower property's
                            // indexer, otherwise we can omit the check. We already check elsewhere that
                            // the upper dictionary is compatible with the lower dictionary, so we are
                            // not risking any issues with exactness here.
                            //
                            // We only do this outside of implicit instantiation to avoid accidentally
                            // underconstraining tvars by avoiding flows.
                            if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                                cx, env, &key_type, &dict.key,
                            )? {
                                subtype_against_indexer(cx, dict, &mut polarity_mismatch_errs)?;
                            }
                        } else {
                            FlowJs::rec_flow_t_with_env(
                                cx,
                                env,
                                trace,
                                VirtualUseOp::frame(
                                    VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(
                                        IndexerKeyCompatibilityData {
                                            lower: lreason.dupe(),
                                            upper: ureason.dupe(),
                                            lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                                            upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                                        },
                                    )),
                                    use_op.dupe(),
                                ),
                                &key_type,
                                &dict.key,
                            )?;
                            subtype_against_indexer(cx, dict, &mut polarity_mismatch_errs)?;
                        }
                    } else {
                        let routing_key = flow_js_utils::type_of_key_name(
                            name.dupe(),
                            &ureason.dupe().replace_desc(None),
                        );
                        let mut matching = Vec::new();
                        for ld in ldicts {
                            if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                                cx,
                                env,
                                &routing_key,
                                &ld.key,
                            )? {
                                matching.push(ld);
                            }
                        }
                        if !matching.is_empty() {
                            let specific = flow_js_utils::most_specific_dicts(matching, |a, b| {
                                FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                                    cx, env, a, b,
                                )
                            })?;
                            if let [ld] = specific.as_slice() {
                                subtype_against_indexer(cx, ld, &mut polarity_mismatch_errs)?;
                            } else {
                                let combined_prop =
                                    flow_js_utils::get_prop_t_kit::property_of_dicts(
                                        cx,
                                        env,
                                        lreason,
                                        &specific,
                                        |t| t,
                                    );
                                let lp_for_idx = property::property_type(&combined_prop);
                                subtype_prop_against_upper(
                                    cx,
                                    &lp_for_idx,
                                    None,
                                    &mut polarity_mismatch_errs,
                                )?;
                            }
                        } else if !is_optional_readonly {
                            let expected =
                                flow_js_utils::union_of_dict_keys(lreason.dupe(), ldicts);
                            FlowJs::rec_flow_t_with_env(
                                cx,
                                env,
                                trace,
                                VirtualUseOp::frame(
                                    VirtualFrameUseOp::IndexerKeyCompatibility(Box::new(
                                        IndexerKeyCompatibilityData {
                                            lower: lreason.dupe(),
                                            upper: ureason.dupe(),
                                            lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                                            upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                                        },
                                    )),
                                    use_op.dupe(),
                                ),
                                &key_type,
                                &expected,
                            )?;
                        }
                    }
                }
                _ => {
                    // property doesn't exist in inflowing type
                    if property::is_optional(up) && lit {
                    } else if property::is_optional(up)
                        && property::polarity(up) == Polarity::Positive
                        && obj_type::is_exact(&lflags.obj_kind)
                    {
                        let propref = mk_propref();
                        FlowJs::lookup_with_env(
                            cx,
                            env,
                            trace,
                            lproto,
                            &LookupData {
                                reason: ureason.dupe(),
                                lookup_kind: Box::new(LookupKind::NonstrictReturning(Box::new(
                                    NonstrictReturningData(None, None),
                                ))),
                                indexer_fallback: None,
                                try_ts_on_failure: vec![].into(),
                                propref: Box::new(propref.clone()),
                                lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(
                                    Box::new(LookupPropsForSubtypingData {
                                        use_op: use_op.dupe(),
                                        props: Rc::from([(propref, up.dupe())]),
                                        strictness_kind,
                                        lower: l.dupe(),
                                        upper: u.dupe(),
                                    }),
                                )),
                                method_accessible: true,
                                ids: None,
                                chain: [ChainLink::of_object(lflds)].into_iter().collect(),
                                ignore_dicts: false,
                                strictness_kind,
                            },
                        )?;
                    } else {
                        match ldicts.is_empty() {
                            true if property_is_missing_from_lookup_terminal(lproto, name) => {
                                lhs_missing_props.push((name.dupe(), up.dupe()));
                            }
                            _ => {
                                let lookup_kind = if ldicts.is_empty() {
                                    LookupKind::Strict(l.dupe())
                                } else {
                                    LookupKind::NonstrictReturning(Box::new(
                                        NonstrictReturningData(None, None),
                                    ))
                                };
                                let propref = mk_propref();
                                FlowJs::lookup_with_env(
                                    cx,
                                    env,
                                    trace,
                                    lproto,
                                    &LookupData {
                                        reason: ureason.dupe(),
                                        lookup_kind: Box::new(lookup_kind),
                                        indexer_fallback: None,
                                        try_ts_on_failure: vec![].into(),
                                        propref: Box::new(propref.clone()),
                                        lookup_action: Box::new(
                                            LookupAction::LookupPropsForSubtyping(Box::new(
                                                LookupPropsForSubtypingData {
                                                    use_op: use_op.dupe(),
                                                    props: Rc::from([(propref, up.dupe())]),
                                                    strictness_kind,
                                                    lower: l.dupe(),
                                                    upper: u.dupe(),
                                                },
                                            )),
                                        ),
                                        method_accessible: true,
                                        ids: None,
                                        chain: [ChainLink::of_object(lflds)].into_iter().collect(),
                                        ignore_dicts: false,
                                        strictness_kind,
                                    },
                                )?;
                            }
                        }
                    }
                }
            }
        }
        (
            invariant_subtyping_failed_prop_names,
            deferred_covariant_props,
            lhs_missing_props,
            polarity_mismatch_errs,
        )
    };

    if deferred_covariant_props.len() <= 1 {
        for (_, prop_use_op, lt, lower_optional, ut, upper_optional) in deferred_covariant_props {
            FlowJs::flow_slot_with_env(
                cx,
                env,
                Some(trace),
                prop_use_op,
                (&lt, lower_optional),
                (&ut, upper_optional),
            )?;
        }
    } else {
        let errors_before_grouped = cx.errors();
        let mut failed_props: Vec<Name> = Vec::new();
        for (name, prop_use_op, lt, lower_optional, ut, upper_optional) in deferred_covariant_props
        {
            if failed_props.len() <= 1 {
                let before_prop = cx.errors();
                FlowJs::flow_slot_with_env(
                    cx,
                    env,
                    Some(trace),
                    prop_use_op,
                    (&lt, lower_optional),
                    (&ut, upper_optional),
                )?;
                if cx.errors().len() > before_prop.len() {
                    failed_props.push(name);
                    if failed_props.len() > 1 {
                        cx.reset_errors(errors_before_grouped.dupe());
                    }
                }
            } else if speculation_kit::try_singleton_custom_with_error(
                cx,
                env,
                Box::new(move |cx, env| {
                    FlowJs::flow_slot_with_env(
                        cx,
                        env,
                        Some(trace),
                        prop_use_op,
                        (&lt, lower_optional),
                        (&ut, upper_optional),
                    )
                }),
            )?
            .is_some()
            {
                failed_props.push(name);
            }
        }
        if failed_props.len() > 1 {
            let prop_names = Vec1::try_from_vec(failed_props).expect("failed_props is non-empty");
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropsIncompatibleInSubtyping(Box::new(
                    EPropsIncompatibleInSubtypingData {
                        prop_names,
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            l,
                            lreason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            u,
                            ureason.dupe(),
                        ),
                        use_op: use_op.dupe(),
                    },
                )),
            )?;
        }
    }

    match invariant_subtyping_failed_prop_names.as_slice() {
        [] => {}
        [(name, l_prop_t, u_prop_t)] => {
            let lower_loc = match l_prop_t.deref() {
                OpenT(tvar) if tvar.is_call_result() => tvar.reason().loc().dupe(),
                OpenT(tvar) => match flow_js_utils::merge_tvar_opt(cx, tvar.id() as i32) {
                    Some(t) => type_util::loc_of_t(&t).dupe(),
                    None => tvar.reason().loc().dupe(),
                },
                _ => type_util::loc_of_t(l_prop_t).dupe(),
            };
            let upper_loc = type_util::loc_of_t(u_prop_t).dupe();
            let explanation = Some(
                intermediate_error_types::ExplanationWithLazyParts::LazyExplanationInvariantSubtypingDueToMutableProperty {
                    lower_obj_loc: lreason.def_loc().dupe(),
                    upper_obj_loc: ureason.def_loc().dupe(),
                    lower_obj_desc: type_or_type_desc::TypeOrTypeDescT::Type(
                        Type::new(DefT(
                            lreason.dupe(),
                            DefT::new(ObjT(l_obj.dupe())),
                        )),
                    ),
                    upper_obj_desc: type_or_type_desc::TypeOrTypeDescT::Type(
                        Type::new(DefT(
                            ureason.dupe(),
                            DefT::new(ObjT(u_obj.dupe())),
                        )),
                    ),
                    upper_object_loc: ureason.annot_loc().unwrap_or(ureason.def_loc()).dupe(),
                    property_name: Some(name.display_smol_str()),
                },
            );
            let use_op = VirtualUseOp::frame(
                VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                    prop: Some(name.dupe()),
                    lower: lreason.dupe(),
                    upper: ureason.dupe(),
                    lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                    upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                    lower_prop_loc: if is_inline_obj {
                        cx.get_prop(lflds.dupe(), name)
                            .zip(cx.get_prop(uflds.dupe(), name))
                            .and_then(|(lp, up)| {
                                let lp_type = property_type_for_subtyping(&lp, strictness_kind);
                                let up_type = property::property_type(&up);
                                lower_prop_loc_for_compat(false, &lp, &lp_type, &up_type)
                            })
                    } else {
                        None
                    },
                })),
                use_op.dupe(),
            );
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EInvariantSubtypingWithUseOp(Box::new(
                    EInvariantSubtypingWithUseOpData {
                        sub_component: None,
                        lower_loc,
                        upper_loc,
                        lower_desc: type_or_type_desc::TypeOrTypeDescT::Type(l_prop_t.dupe()),
                        upper_desc: type_or_type_desc::TypeOrTypeDescT::Type(u_prop_t.dupe()),
                        use_op,
                        explanation,
                    },
                )),
            )?;
        }
        properties => {
            let t1 = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
            let t2 = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
            let lower_loc = type_util::loc_of_t(&t1).dupe();
            let upper_loc = type_util::loc_of_t(&t2).dupe();
            let properties: Vec<Name> = properties.iter().map(|(p, _, _)| p.dupe()).collect();
            let explanation =
                intermediate_error_types::ExplanationWithLazyParts::LazyExplanationInvariantSubtypingDueToMutableProperties {
                    lower_obj_loc: lreason.def_loc().dupe(),
                    upper_obj_loc: ureason.def_loc().dupe(),
                    lower_obj_desc: type_or_type_desc::TypeOrTypeDescT::Type(t1.dupe()),
                    upper_obj_desc: type_or_type_desc::TypeOrTypeDescT::Type(t2.dupe()),
                    upper_object_loc: type_util::ref_loc_of_t(&t2).dupe(),
                    properties: properties.clone(),
                };
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EInvariantSubtypingWithUseOp(Box::new(EInvariantSubtypingWithUseOpData {
                    sub_component: Some(
                        intermediate_error_types::SubComponentOfInvariantSubtypingError::ObjectProps(
                            properties,
                        ),
                    ),
                    lower_loc,
                    upper_loc,
                    lower_desc: type_or_type_desc::TypeOrTypeDescT::Type(t1),
                    upper_desc: type_or_type_desc::TypeOrTypeDescT::Type(t2),
                    use_op: use_op.dupe(),
                    explanation: Some(explanation),
                })),
            )
            ?;
        }
    }

    let (regular_missing, rhs_neutral_optional, ups_to_flow_any) =
        lhs_missing_props.into_iter().fold(
            (vec![], vec![], vec![]),
            |(mut regular_missing, mut rhs_neutral_optional, mut ups_to_flow_any): (
                Vec<Name>,
                Vec<Name>,
                Vec<Property>,
            ),
             (name, up)| {
                match up.deref() {
                    PropertyInner::Field(fd) if fd.polarity == Polarity::Neutral && fd.optional => {
                        rhs_neutral_optional.push(name);
                        ups_to_flow_any.push(up);
                    }
                    PropertyInner::Method {
                        optional: true,
                        writable: true,
                        ..
                    } => {
                        rhs_neutral_optional.push(name);
                        ups_to_flow_any.push(up);
                    }
                    _ => {
                        regular_missing.push(name);
                        ups_to_flow_any.push(up);
                    }
                }
                (regular_missing, rhs_neutral_optional, ups_to_flow_any)
            },
        );
    if let Ok(props) = Vec1::try_from_vec(regular_missing) {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPropsNotFoundInSubtyping(Box::new(EPropsNotFoundInSubtypingData {
                prop_names: props,
                lower: flow_js_utils::type_reference_with_reason_for_error(l, lreason.dupe()),
                upper: flow_js_utils::type_reference_with_reason_for_error(u, ureason.dupe()),
                use_op: use_op.dupe(),
            })),
        )?;
    }
    if !strictness_kind.is_typescript_loose() {
        if let Ok(props) = Vec1::try_from_vec(rhs_neutral_optional) {
            let t1 = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
            let t2 = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropsNotFoundInInvariantSubtyping(Box::new(
                    EPropsNotFoundInInvariantSubtypingData {
                        prop_names: props,
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            &t1,
                            lreason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            &t2,
                            ureason.dupe(),
                        ),
                        use_op: use_op.dupe(),
                    },
                )),
            )?;
        }
    }
    recover_missing_props(
        cx,
        env,
        trace,
        &use_op,
        ureason,
        strictness_kind,
        &ups_to_flow_any,
    )?;
    add_output_prop_polarity_mismatch(
        cx,
        env,
        use_op.dupe(),
        PropPolarityMismatchObject::Type(l),
        PropPolarityMismatchObject::Type(u),
        polarity_mismatch_errs,
        strictness_kind,
    )?;

    // Any properties in l but not u must match indexer
    if !udicts.is_empty() {
        let lower = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
        let upper = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
        let lower_props = cx.find_props(lflds.dupe());
        let upper_props = cx.find_props(uflds.dupe());
        PropsToIndexerContext {
            env,
            trace,
            use_op: use_op.dupe(),
            lower: l.dupe(),
            upper: u.dupe(),
            strictness_kind,
            upper_strictness_kind: *ustrictness_kind,
            lit,
            lower_upper_subtyping_obj_ts: Some((lower, upper)),
        }
        .flow_props_to_indexers(cx, &lower_props, &[&upper_props], udicts)?;
        // If the left is inexact and the right is indexed, Flow mixed to the indexer
        // value. Mixed represents the possibly unknown properties on the inexact object
        match &lflags.obj_kind {
            ObjKind::Inexact => {
                let r = flow_common::reason::mk_reason(None, lreason.loc().dupe());
                let mixed = mixed_t::make_with_source(
                    r,
                    flow_typing_type::type_::MixedSource::UnknownUnspecifiedProperty,
                );
                for ud in udicts {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &mixed, &ud.value)?;
                }
            }
            _ => {}
        }
        // Previously, call properties were stored in the props map, and were
        // checked against dictionary upper bounds. This is wrong, but useful for
        // distinguishing between thunk-like types found in graphql-js.
        //
        // Now that call properties are stored separately, it is particularly
        // egregious to emit this constraint. This only serves to maintain buggy
        // behavior, which should be fixed, and this code removed.
        if let (Some(lcall_id), None) = (lcall, ucall) {
            let name = Name::new("$call");
            let call_key_t = flow_js_utils::type_of_key_name(name.dupe(), lreason);
            let call_targets: Vec<&DictType> = if udicts.len() == 1 {
                udicts.iter().collect()
            } else {
                let mut matching = Vec::new();
                for ud in udicts {
                    if FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                        cx,
                        env,
                        &call_key_t,
                        &ud.key,
                    )? {
                        matching.push(ud);
                    }
                }
                flow_js_utils::most_specific_dicts(matching, |a, b| {
                    FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, a, b)
                })?
            };
            for ud in call_targets {
                let name = name.dupe();
                let use_op = VirtualUseOp::frame(
                    VirtualFrameUseOp::PropertyCompatibility(Box::new(PropertyCompatibilityData {
                        prop: Some(name.dupe()),
                        lower: lreason.dupe(),
                        upper: ureason.dupe(),
                        lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                        lower_prop_loc: None,
                    })),
                    use_op.dupe(),
                );
                let lp_type = PropertyType::OrdinaryField {
                    type_: cx.find_call(*lcall_id),
                    polarity: Polarity::Positive,
                    optional: false,
                };
                let up_type = PropertyType::OrdinaryField {
                    type_: ud.value.dupe(),
                    polarity: ud.dict_polarity,
                    optional: false,
                };
                if lit {
                    match (
                        property::read_t_of_property_type(&lp_type),
                        property::read_t_of_property_type(&up_type),
                    ) {
                        (Some(lt), Some(ut)) => {
                            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &lt, &ut)?;
                        }
                        _ => {}
                    }
                } else {
                    let reason_prop = lreason.dupe().replace_desc(None);
                    let propref = type_util::mk_named_prop(reason_prop, false, name);
                    let l_t = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
                    let u_t = Type::new(DefT(ureason.dupe(), DefT::new(ObjT(u_obj.dupe()))));
                    let errs = rec_flow_p_inner(
                        cx,
                        env,
                        Some(trace),
                        use_op.dupe(),
                        None,
                        Some((&l_t, &u_t)),
                        strictness_kind,
                        true,
                        &propref,
                        &lp_type,
                        &up_type,
                    )?;
                    add_output_prop_polarity_mismatch(
                        cx,
                        env,
                        use_op,
                        PropPolarityMismatchObject::Type(l),
                        PropPolarityMismatchObject::Type(u),
                        errs,
                        l_obj.strictness_kind.join(u_obj.strictness_kind),
                    )?;
                }
            }
        }
    }

    // `Function.prototype` is the prototype of a callable object type. The call signature
    // checked above is all it asks of the lower bound: as in TypeScript, the members of
    // `Function` are apparent members of the upper bound, not requirements on the lower one.
    if matches!(uproto.deref(), FunProtoT(_)) {
        return Ok(());
    }
    let l_t = Type::new(DefT(lreason.dupe(), DefT::new(ObjT(l_obj.dupe()))));
    FlowJs::flow_to_repositioned_upper_with_env(
        cx, env, trace, ureason, false, use_op, &l_t, uproto,
    )?;
    Ok(())
}

// mutable sites on parent values (i.e. object properties,
// array elements) must be typed invariantly when a value
// flows to the parent, unless the incoming value is fresh,
// in which case covariant typing is sound (since no alias
// will break if the subtyped child value is replaced by a
// non-subtyped value
fn flow_to_mutable_child<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    unify_cause: UnifyCause,
    fresh: bool,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    if fresh {
        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t1, t2)?;
    } else {
        FlowJs::rec_unify_with_env(cx, env, trace, use_op, unify_cause, None, t1, t2)?;
    }
    Ok(())
}

// Subtyping of arrays is complicated by tuples. Currently, there are three
// different kinds of types, all encoded by arrays:
//
//    1. Array<T> (array type)
//    2. [T1, T2] (tuple type)
//    3. "internal" Array<X>[T1, T2] where T1 | T2 ~> X (array literal type)
//
// We have the following rules:
//
// (1) When checking types against Array<U>, the rules are not surprising. Array
// literal types behave like array types in these checks.
//
//    * Array<T> ~> Array<U> checks T <~> U
//    * [T1, T2] ~> Array<U> checks T1 | T2 ~> U
//    * Array<X>[T1, T2] ~> Array<U> checks Array<X> ~> Array<U>
//
// (2) When checking types against [T1, T2], the rules are again not
// surprising. Array literal types behave like tuple types in these checks. We
// consider missing tuple elements to be undefined, following common usage (and
// consistency with missing call arguments).
//
//    * Array<T> ~> [U1, U2] checks T ~> U1, T ~> U2
//    * [T1, T2] ~> [U1, U2] checks T1 ~> U1 and T2 ~> U2
//    * [T1, T2] ~> [U1] checks T1 ~> U1
//    * [T1] ~> [U1, U2] checks T1 ~> U1 and void ~> U2
//    * Array<X>[T1, T2] ~> [U1, U2] checks [T1, T2] ~> [U1, U2]
//
// (3) When checking types against Array<Y>[U1, U2], the rules are a bit
// unsound. Array literal types were not designed to appear as upper bounds. In
// particular, their summary element types are often overly precise. Checking
// individual element types of one array literal type against the summary
// element type of another array literal type can lead to crazy errors, so we
// currently drop such checks.
//
// TODO: Make these rules great again by computing more reasonable summary
// element types for array literal types.
//
//    * Array<T> ~> Array<Y>[U1, U2] checks Array<T> ~> Array<Y>
//    * [T1, T2] ~> Array<Y>[U1, U2] checks T1 ~> U1, T2 ~> U2
//    * [T1, T2] ~> Array<Y>[U1] checks T1 ~> U1
//    * [T1] ~> Array<Y>[U1, U2] checks T1 ~> U1
//    * Array<X>[T1, T2] ~> Array<Y>[U1, U2] checks [T1, T2] ~> Array<Y>[U1, U2]
fn array_elem_compat_use_op(
    r1: &Reason,
    r2: &Reason,
    lower_t: flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT,
    upper_t: flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT,
    elem_loc: Option<ALoc>,
    use_op: UseOp,
) -> UseOp {
    VirtualUseOp::frame(
        VirtualFrameUseOp::ArrayElementCompatibility(Box::new(ArrayElementCompatibilityData {
            lower: r1.dupe(),
            upper: r2.dupe(),
            lower_t,
            upper_t,
            elem_loc,
        })),
        use_op,
    )
}

fn elem_with_branch_locs<'cx>(
    cx: &mut Context<'cx>,
    arr_loc: &ALoc,
    items: &[(Type, Option<ALoc>)],
    e1: &Type,
) -> Type {
    let Some(e1_resolved) = (match e1.deref() {
        OpenT(tvar) => flow_js_utils::merge_tvar_opt(cx, tvar.id() as i32),
        _ => Some(e1.dupe()),
    }) else {
        return e1.dupe();
    };
    let UnionT(r_e1, rep) = e1_resolved.deref() else {
        return e1.dupe();
    };
    if rep.has_source() {
        return e1.dupe();
    }
    let rep_has_open = rep.members_iter().any(|m| matches!(m.deref(), OpenT(_)));
    let mut loc_map: BTreeMap<Type, ALoc> = BTreeMap::new();
    let mut rest_set: BTreeSet<Type> = BTreeSet::new();
    for (t1_elem, elem_loc) in items {
        let mut record = |t: Type| match elem_loc {
            Some(loc) => {
                loc_map.entry(t).or_insert_with(|| loc.dupe());
            }
            None => {
                rest_set.insert(t);
            }
        };
        match t1_elem.deref() {
            OpenT(tvar) => {
                if rep_has_open {
                    record(t1_elem.dupe());
                }
                if let Some(resolved) = flow_js_utils::merge_tvar_opt(cx, tvar.id() as i32) {
                    record(resolved);
                }
            }
            _ => record(t1_elem.dupe()),
        }
    }
    let mut any_matched = false;
    let mut branch_locs: Vec<ALoc> = Vec::with_capacity(rep.members_iter().count());
    for m in rep.members_iter() {
        if let Some(loc) = loc_map.get(m) {
            any_matched = true;
            branch_locs.push(loc.dupe());
        } else if rest_set.contains(m) {
            branch_locs.push(arr_loc.dupe());
        } else {
            // Member came from another spread branch (`merge_spread_array_elems`);
            // attaching per-branch locs here would collide on `FlowCache` / `FailedSet`.
            return e1.dupe();
        }
    }
    if !any_matched {
        return e1.dupe();
    }
    Type::new(UnionT(
        r_e1.dupe(),
        rep.with_branch_locs(branch_locs.into()),
    ))
}

fn flow_array_elems_to_elem_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    mk_use_op: &dyn Fn(Option<ALoc>) -> UseOp,
    arr_loc: &ALoc,
    is_lit: bool,
    elements: &[TupleElement],
    inexact: bool,
    rest: Option<&TupleElement>,
    e1: &Type,
    e2: &Type,
) -> Result<(), FlowJsException> {
    if !is_lit || inexact || elements.is_empty() {
        return FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(None), e1, e2);
    }
    if rest.is_none() && elements.len() == 1 {
        return FlowJs::rec_flow_t_with_env(
            cx,
            env,
            trace,
            mk_use_op(Some(elements[0].reason.loc().dupe())),
            e1,
            e2,
        );
    }
    let mut seen = type_util::type_ex_set::empty();
    let mut items: Vec<(Type, Option<ALoc>)> =
        Vec::with_capacity(elements.len() + usize::from(rest.is_some()));
    for elem in elements {
        let t1_elem = type_util::slot_value_t(&elem.t, elem.optional);
        if seen.insert(type_util::type_ex_set::TypeEx(t1_elem.dupe())) {
            items.push((t1_elem, Some(elem.reason.loc().dupe())));
        }
    }
    if let Some(rest_elem) = rest
        && seen.insert(type_util::type_ex_set::TypeEx(rest_elem.t.dupe()))
    {
        items.push((rest_elem.t.dupe(), None));
    }
    if let [(_, elem_loc)] = items.as_slice() {
        return FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(elem_loc.dupe()), e1, e2);
    }
    let is_typeapp_or_nominal = |cx: &mut Context<'cx>, t: &Type| {
        matches!(cx.find_resolved(t).deref(), TypeAppT(_) | NominalT { .. })
    };
    if is_typeapp_or_nominal(cx, e2) && items.iter().any(|(t, _)| is_typeapp_or_nominal(cx, t)) {
        let e1_flow = elem_with_branch_locs(cx, arr_loc, &items, e1);
        return FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(None), &e1_flow, e2);
    }
    let e1_resolved = match e1.deref() {
        OpenT(tvar) => flow_js_utils::merge_tvar_opt(cx, tvar.id() as i32),
        _ => Some(e1.dupe()),
    };
    if let Some(e1_resolved) = e1_resolved
        && let UnionT(_, rep) = e1_resolved.deref()
    {
        if !rep.is_optimized_finally() {
            rep.optimize_enum_only(cx, |cx, t| type_mapper::union_flatten(cx, t.duped()));
        }
        if rep
            .check_enum_with_tag()
            .is_some_and(|(_, tag)| tag.is_some())
        {
            return FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(None), e1, e2);
        }
        if rep
            .members_iter()
            .any(|m| !type_util::type_ex_set::mem(m, &seen))
        {
            let mut item_lowers = Vec::new();
            flow_js_utils::collect_lowers(
                true,
                cx,
                &mut BTreeSet::new(),
                &mut item_lowers,
                items.iter().map(|(t, _)| t.dupe()).collect(),
            );
            let mut lower_seen = type_util::type_ex_set::empty();
            for t in item_lowers {
                type_util::type_ex_set::add(t, &mut lower_seen);
            }
            if rep
                .members_iter()
                .any(|m| !type_util::type_ex_set::mem(m, &lower_seen))
            {
                return FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(None), e1, e2);
            }
        }
    }
    for (t1_elem, elem_loc) in &items {
        FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(elem_loc.dupe()), t1_elem, e2)?;
    }
    Ok(())
}

fn array_flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    lit1: bool,
    strictness_kind: TypeStrictnessKind,
    r1: &Reason,
    r2: &Reason,
    l: &Type,
    u: &Type,
    elements1: &[TupleElement],
    inexact1: bool,
    rest1: Option<&TupleElement>,
    e1: &Type,
    ts2: &[Type],
    rest2: Option<&TupleElement>,
    e2: &Type,
) -> Result<(), FlowJsException> {
    let lower_t = flow_js_utils::type_or_type_desc_for_error(l);
    let upper_t = flow_js_utils::type_or_type_desc_for_error(u);
    let default_use_op = array_elem_compat_use_op(
        r1,
        r2,
        lower_t.clone(),
        upper_t.clone(),
        None,
        use_op.dupe(),
    );
    let mk_elem_use_op = |elem_loc: Option<ALoc>| match elem_loc {
        None => default_use_op.dupe(),
        Some(_) => array_elem_compat_use_op(
            r1,
            r2,
            lower_t.clone(),
            upper_t.clone(),
            elem_loc,
            use_op.dupe(),
        ),
    };
    let lit = lit1 || strictness_kind.is_typescript_loose();
    // Against an upper rest element, the unknown elements of an inexact lower view are like a
    // rest element of its element type.
    let lower_rest_t = rest1
        .map(|rest| &rest.t)
        .or_else(|| (inexact1 && rest2.is_some()).then_some(e1));
    let mut iter1 = elements1.iter();
    let mut iter2 = ts2.iter();
    let mut index = 0usize;
    loop {
        match (iter1.next(), iter2.next()) {
            // The lower rest element fills the remaining upper elements.
            (None, t2_elem) if let Some(rest1_t) = lower_rest_t => {
                match rest2 {
                    Some(TupleElement { t: rest2_t, .. }) => {
                        for t2_elem in t2_elem.into_iter().chain(iter2).chain([rest2_t]) {
                            let cause = UnifyCause::Uncategorized;
                            flow_to_mutable_child(
                                cx,
                                env,
                                trace,
                                default_use_op.dupe(),
                                cause,
                                lit,
                                rest1_t,
                                t2_elem,
                            )?;
                        }
                    }
                    None => {
                        let cause = UnifyCause::MutableArray {
                            lower_array_t: l.dupe(),
                            upper_array_t: u.dupe(),
                        };
                        flow_to_mutable_child(
                            cx,
                            env,
                            trace,
                            default_use_op,
                            cause,
                            lit,
                            rest1_t,
                            e2,
                        )?;
                    }
                }
                break;
            }
            // The remaining lower elements go to the upper rest element.
            (Some(elem1), None) if let Some(TupleElement { t: rest2_t, .. }) = rest2 => {
                for (t1_elem, elem_loc) in std::iter::once(elem1)
                    .chain(iter1)
                    .map(|e| {
                        (
                            type_util::slot_value_t(&e.t, e.optional),
                            lit1.then(|| e.reason.loc().dupe()),
                        )
                    })
                    .chain(lower_rest_t.map(|t| (t.dupe(), None)))
                {
                    let cause = UnifyCause::Uncategorized;
                    flow_to_mutable_child(
                        cx,
                        env,
                        trace,
                        mk_elem_use_op(elem_loc),
                        cause,
                        lit,
                        &t1_elem,
                        rest2_t,
                    )?;
                }
                break;
            }
            (None, _) => {
                if index == 0 {
                    flow_to_mutable_child(
                        cx,
                        env,
                        trace,
                        default_use_op,
                        UnifyCause::MutableArray {
                            lower_array_t: l.dupe(),
                            upper_array_t: u.dupe(),
                        },
                        lit1 || strictness_kind.is_typescript_loose(),
                        e1,
                        e2,
                    )?;
                }
                // otherwise, lower bound is an empty tuple (nothing to do)
                break;
            }
            (_, None) => {
                if lit1 {
                    flow_array_elems_to_elem_t(
                        cx,
                        env,
                        trace,
                        &mk_elem_use_op,
                        r1.loc(),
                        true,
                        elements1,
                        inexact1,
                        rest1,
                        e1,
                        e2,
                    )?;
                } else {
                    flow_to_mutable_child(
                        cx,
                        env,
                        trace,
                        default_use_op,
                        UnifyCause::MutableArray {
                            lower_array_t: l.dupe(),
                            upper_array_t: u.dupe(),
                        },
                        strictness_kind.is_typescript_loose(),
                        e1,
                        e2,
                    )?;
                }
                break;
            }
            (Some(elem1), Some(t2_elem)) => {
                let t1_elem = type_util::slot_value_t(&elem1.t, elem1.optional);
                flow_to_mutable_child(
                    cx,
                    env,
                    trace,
                    mk_elem_use_op(lit1.then(|| elem1.reason.loc().dupe())),
                    UnifyCause::Uncategorized,
                    lit1 || strictness_kind.is_typescript_loose(),
                    &t1_elem,
                    t2_elem,
                )?;
                index += 1;
            }
        }
    }
    Ok(())
}

fn take_n_from_set(n: usize, set: &UnionEnumSet) -> Vec<UnionEnum> {
    set.iter().take(n).cloned().collect()
}

/// Flows `l` into a bounded type through its lower bound `lower`. A type narrowed by an operation
/// has the type it narrows as its lower bound, whose values may not fit its narrowed bound
/// `upper`, so `l` is checked against that too.
fn flow_to_lower_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    lower: &Type,
    upper: Option<&Type>,
) -> Result<(), FlowJsException> {
    let Some(upper) = upper else {
        return FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, lower);
    };
    // In a speculation branch an error ends the check. Elsewhere `l` is first tried against the
    // lower bound, so that a value fitting neither bound gets one error.
    if env.speculating() {
        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), l, lower)?;
    } else {
        match speculation_kit::try_singleton_throw_on_failure(
            cx,
            env,
            trace,
            l.dupe(),
            use_op.dupe(),
            lower.dupe(),
        ) {
            Ok(()) => {}
            Err(FlowJsException::SpeculationSingletonError) => {
                return FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, lower);
            }
            Err(e) => return Err(e),
        }
    }
    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, upper)
}

/// The bound that a type flows as when nothing more specific applies: the bound of a type
/// parameter, or the upper bound of a nominal type.
fn bound_to_flow_as(l: &Type) -> Option<(&Reason, &Type)> {
    match l.deref() {
        GenericT(deref!(GenericTData { reason, bound, .. })) => Some((reason, bound)),
        NominalT {
            reason,
            nominal_type,
        } => nominal_type.upper_t.as_ref().map(|t| (reason, t)),
        _ => None,
    }
}

/// Whether a nominal type with the single upper bound `t`, which is `upper_t` concretized, is a
/// subtype of the union `u` as a whole, tried as its innermost such bound where that adds nothing
/// to inference. Kept out of line, as few flows of a nominal type into a union reach it.
#[inline(never)]
fn innermost_bound_subtype_of_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    upper_t: &Type,
    t: &Type,
    u: &Type,
) -> Result<bool, FlowJsException> {
    if flow_js_utils::tvar_visitors::has_placeholders(cx, upper_t)
        || flow_js_utils::tvar_visitors::has_placeholders(cx, u)
    {
        return Ok(false);
    }
    let t = innermost_bound_to_flow_as(cx, env, trace, t)?;
    Ok(!flow_js_utils::tvar_visitors::has_placeholders(cx, &t)
        && FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &t, u)?)
}

/// The innermost type reached from `t` through nominal types whose upper bound is a single type
/// that flows as its bound. A union it is a subtype of as a whole is one that each type on the way
/// is, so trying it once tries them all. The walk ends at a nominal type met again, as the
/// recursion guard identifies them.
fn innermost_bound_to_flow_as<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
) -> Result<Type, FlowJsException> {
    let mut t = t.dupe();
    let mut seen: Vec<Rc<NominalType>> = Vec::new();
    loop {
        let upper = match t.deref() {
            NominalT { nominal_type, .. }
                if let Some(upper) = &nominal_type.upper_t
                    && !seen.iter().any(|prev| {
                        prev.nominal_id == nominal_type.nominal_id
                            && FlowJs::same_nominal_type_args(cx, env, prev, nominal_type)
                    }) =>
            {
                seen.push(nominal_type.dupe());
                upper.dupe()
            }
            _ => return Ok(t),
        };
        match FlowJs::possible_concrete_types_for_inspection_with_env(
            cx,
            env,
            Some(trace),
            type_util::reason_of_t(&upper),
            &upper,
        )?
        .as_slice()
        {
            [inner] if bound_to_flow_as(inner).is_some() => t = inner.dupe(),
            _ => return Ok(t),
        }
    }
}

/// An object type without a call property or a custom prototype: it can only flow into
/// the targets that `plain_obj_may_subtype` lists.
fn is_plain_obj(t: &Type) -> bool {
    matches!(
        t.deref(),
        DefT(_, deref!(ObjT(obj)))
            if obj.call_t.is_none() && matches!(obj.proto_t.deref(), ObjProtoT(_))
    )
}

fn plain_obj_may_subtype(u: &Type) -> bool {
    matches!(
        u.deref(),
        DefT(
            _,
            deref!(
                ObjT(_)
                    | InstanceT(_)
                    | MixedT(
                        MixedFlavor::MixedEverything
                            | MixedFlavor::MixedTruthy
                            | MixedFlavor::MixedNonMaybe
                            | MixedFlavor::MixedNonNull
                            | MixedFlavor::MixedNonVoid,
                        _,
                    )
            ),
        ) | ObjProtoT(_)
            | NullProtoT(_)
            | FunProtoT(_)
            | KeysT(_, _)
    ) || matches!(
        u.deref(),
        NominalT { nominal_type, .. }
            if nominal_type.nominal_id == nominal::Id::ExactObjectType
                || nominal_type.lower_t.is_some()
    )
}

/// Flows a bounded type `l`, with reason `reason`, into `u` as its bound `bound`.
fn flow_as_bound<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    reason: &Reason,
    bound: &Type,
    u: &Type,
) -> Result<(), FlowJsException> {
    match l.deref() {
        GenericT(_) => {
            let t = FlowJs::reposition_reason(cx, env, Some(trace), reason, None, bound)?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t, u)
        }
        _ => {
            let mk_u = || Narrowing::Use(use_op.dupe(), u.dupe());
            let framed_use_op = VirtualUseOp::frame(
                VirtualFrameUseOp::OpaqueTypeUpperBound {
                    opaque_t_reason: reason.dupe(),
                },
                use_op.dupe(),
            );
            FlowJs::flow_upper_bound_unless_cycle(cx, env, l, mk_u, |cx| {
                if matches!(l.deref(), NominalT { .. })
                    && is_plain_obj(bound)
                    && !plain_obj_may_subtype(u)
                {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::incompatible_types_error(l, u, framed_use_op, None),
                    )?;
                    if let DefT(reason_op, deref!(FunT(_, _))) = u.deref() {
                        FlowJs::rec_flow_t_with_env(
                            cx,
                            env,
                            trace,
                            unknown_use(),
                            &any_t::error(reason_op.dupe()),
                            u,
                        )?;
                    }
                    Ok(())
                } else {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, framed_use_op, bound, u)
                }
            })
        }
    }
}

/// How elements of the tuple `lower` are checked against elements of the tuple `upper`.
struct TupleElementCompat<'a> {
    lower: (&'a Type, &'a Reason),
    upper: (&'a Type, &'a Reason),
    use_op: &'a UseOp,
    literal: bool,
    strictness_kind: TypeStrictnessKind,
}

impl TupleElementCompat<'_> {
    /// Checks element `n` of `lower`, which is missing past its end if `missing1`, against element
    /// `n` of `upper`.
    fn check<'cx>(
        &self,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        n: i32,
        elem_loc: Option<ALoc>,
        (t1, p1, optional1): (&Type, Polarity, bool),
        (t2, p2, optional2): (&Type, Polarity, bool),
        missing1: bool,
    ) -> Result<(), FlowJsException> {
        let (l, r1) = self.lower;
        let (u, r2) = self.upper;
        let use_op = self.use_op;
        if !(self.literal || Polarity::compat(p1, p2)) {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ETupleElementPolarityMismatch(Box::new(
                    ETupleElementPolarityMismatchData {
                        index: n,
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, r1.dupe()),
                        polarity_lower: p1,
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, r2.dupe()),
                        polarity_upper: p2,
                        use_op: use_op.dupe(),
                    },
                )),
            )?;
        }
        let elem_use_op = VirtualUseOp::frame(
            VirtualFrameUseOp::TupleElementCompatibility(Box::new(TupleElementCompatibilityData {
                n,
                lower: r1.dupe(),
                upper: r2.dupe(),
                lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                elem_loc: if self.literal { elem_loc } else { None },
            })),
            use_op.dupe(),
        );
        // We don't want to allow `undefined` when an element is marked as optional:
        //
        // ```js
        // type T = [number, b?: string];
        // ([0, undefined]: T); // Should error
        // ([0]: T); // Should be ok
        // ([0, 's']: T); // Should be ok
        // ```
        //
        // A user can always add `| void` to the element type if they want to denote this.
        // So the upper element takes `undefined` only from a lower element that may be
        // missing as well.
        let optional2 = optional2 && (optional1 || missing1);
        match (self.literal, p2) {
            (true, _) | (_, Polarity::Positive) => FlowJs::flow_slot_with_env(
                cx,
                env,
                Some(trace),
                elem_use_op,
                (t1, optional1),
                (t2, optional2),
            ),
            // TypeScript compares read-write tuple elements covariantly, as it does
            // the elements of arrays.
            (_, Polarity::Neutral) if self.strictness_kind.is_typescript_loose() => {
                FlowJs::flow_slot_with_env(
                    cx,
                    env,
                    Some(trace),
                    elem_use_op,
                    (t1, optional1),
                    (t2, optional2),
                )
            }
            (_, Polarity::Negative) => FlowJs::flow_slot_with_env(
                cx,
                env,
                Some(trace),
                elem_use_op,
                (t2, optional2),
                (t1, optional1),
            ),
            (_, Polarity::Neutral) => FlowJs::unify_slots_with_env(
                cx,
                env,
                Some(trace),
                elem_use_op,
                UnifyCause::Uncategorized,
                (t1, optional1),
                (t2, optional2),
            ),
        }
    }
}

/// The elements of `t`, a generalized tuple type, its strictness, and whether it is a literal.
pub(crate) fn generic_tuple_elements(
    t: &Type,
) -> Option<(Vec<(GenericTupleElement, Type)>, TypeStrictnessKind, bool)> {
    let NominalT { nominal_type, .. } = t.deref() else {
        return None;
    };
    let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data)) =
        &nominal_type.nominal_id
    else {
        return None;
    };
    let literal = match nominal_type.upper_t.as_deref() {
        Some(DefT(_, deref!(ArrT(deref!(TupleAT(deref!(TupleATData { literal, .. })))))))
        | Some(DefT(_, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData { literal, .. })))))))
        | Some(DefT(
            _,
            deref!(ArrT(deref!(ROArrayAT(deref!(ROArrayATData {
                literal,
                ..
            }))))),
        )) => literal.is_literal(),
        _ => false,
    };
    let elements = data
        .elements
        .iter()
        .cloned()
        .zip(
            nominal_type
                .nominal_type_args
                .iter()
                .map(|(_, _, t, _)| t.dupe()),
        )
        .collect();
    Some((elements, data.strictness_kind, literal))
}

/// The elements of a concrete tuple or array literal with a tuple view, its strictness (if a tuple
/// type; an array literal adopts the upper tuple's strictness, as in `ArrayAT ~> TupleAT`), and
/// whether it is a literal.
pub(crate) fn arr_tuple_elements(
    t: &Type,
) -> Option<(
    Vec<(GenericTupleElement, Type)>,
    Option<TypeStrictnessKind>,
    bool,
)> {
    use GenericTupleElement as G;
    let DefT(r, deref!(ArrT(arrtype))) = t.deref() else {
        return None;
    };
    let (elements, rest, inexact, strictness, literal) = match arrtype.deref() {
        TupleAT(
            deref!(TupleATData {
                elements,
                rest,
                inexact,
                strictness_kind,
                literal,
                ..
            }),
        ) => (
            elements,
            rest.as_ref(),
            *inexact,
            Some(*strictness_kind),
            literal.is_literal(),
        ),
        ArrayAT(
            deref!(ArrayATData {
                tuple_view: Some(tv),
                literal,
                ..
            }),
        ) => (
            &tv.elements,
            tv.rest.as_ref(),
            tv.inexact,
            None,
            literal.is_literal(),
        ),
        ArrayAT(_) | ROArrayAT(_) => return None,
    };
    let mut out: Vec<(G, Type)> = elements
        .iter()
        .map(|elem| {
            (
                G::Element {
                    name: elem.name.dupe(),
                    optional: elem.optional,
                    polarity: elem.polarity,
                },
                elem.t.dupe(),
            )
        })
        .collect();
    if let Some(rest) = rest {
        out.push((
            G::Rest {
                polarity: rest.polarity,
            },
            rest.t.dupe(),
        ));
    } else if inexact {
        out.push((
            G::Rest {
                polarity: Polarity::Positive,
            },
            mixed_t::make_with_source(
                r.dupe().replace_desc(None),
                flow_typing_type::type_::MixedSource::TupleUnknownElementFromInexact,
            ),
        ));
    }
    Some((out, strictness, literal))
}

/// What a generic tuple type is checked against in `u`.
enum GenericTupleTarget {
    /// The elements of a generic tuple type, with the strictness of both.
    Tuple(Vec<(GenericTupleElement, Type)>, TypeStrictnessKind),
    /// The element type of an array type that tuple types flow into element by element: a
    /// read-only array (`readonly == true`), or a mutable one (`readonly == false`) that
    /// TypeScript treats covariantly.
    Array {
        reason: Reason,
        elem_t: Type,
        readonly: bool,
    },
}

/// `u` as what a generic tuple type of strictness `lower_strictness` is checked against.
fn generic_tuple_target(
    u: &Type,
    lower_strictness: TypeStrictnessKind,
) -> Option<GenericTupleTarget> {
    match u.deref() {
        NominalT { .. } => generic_tuple_elements(u).map(|(upper, upper_strictness, _)| {
            GenericTupleTarget::Tuple(upper, lower_strictness.join(upper_strictness))
        }),
        DefT(
            r,
            deref!(ArrT(deref!(ROArrayAT(deref!(ROArrayATData {
                elem_t,
                ..
            }))))),
        ) => Some(GenericTupleTarget::Array {
            reason: r.dupe(),
            elem_t: elem_t.dupe(),
            readonly: true,
        }),
        DefT(
            r,
            deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t,
                strictness_kind,
                ..
            }))))),
        ) if lower_strictness
            .join(*strictness_kind)
            .is_typescript_loose() =>
        {
            Some(GenericTupleTarget::Array {
                reason: r.dupe(),
                elem_t: elem_t.dupe(),
                readonly: false,
            })
        }
        _ => None,
    }
}

fn collapsible_rest_range<T>(
    items: &[T],
    get: impl Fn(&T) -> (&GenericTupleElement, &Type),
) -> Option<(usize, usize, GenericTupleElement, Type)> {
    use GenericTupleElement as G;
    let first = items
        .iter()
        .position(|x| matches!(get(x).0, G::Rest { .. }))?;
    let last = items
        .iter()
        .rposition(|x| matches!(get(x).0, G::Rest { .. } | G::Element { optional: true, .. }))?;
    if first >= last
        || items[first..=last]
            .iter()
            .any(|x| matches!(get(x).0, G::Variadic { .. }))
    {
        return None;
    }
    let mut ts = Vec::new();
    let mut all_readonly = true;
    let reason = type_util::reason_of_t(get(&items[first]).1).dupe();
    for x in &items[first..=last] {
        let (item, t) = get(x);
        if item.polarity() != Polarity::Positive {
            all_readonly = false;
        }
        match item {
            G::Element { optional, .. } => ts.push(type_util::slot_value_t(t, *optional)),
            G::Rest { .. } => ts.push(t.dupe()),
            G::Variadic { .. } => {}
        }
    }
    let polarity = if all_readonly {
        Polarity::Positive
    } else {
        Polarity::Neutral
    };
    Some((
        first,
        last,
        G::Rest { polarity },
        type_util::union_of_ts(reason, ts, None),
    ))
}

/// Collapses `first_rest..=last_opt_or_rest` into a single `Rest` element of their union when no
/// `Variadic` lies inside that range.
pub(crate) fn collapse_generic_tuple_rests(items: &mut Vec<(GenericTupleElement, Type)>) {
    if let Some((first, last, rest, t)) = collapsible_rest_range(items, |(g, t)| (g, t)) {
        items.splice(first..=last, [(rest, t)]);
    }
}

/// When a generalized tuple with variadic spreads flows into a concrete generalized tuple (one
/// with no variadic spreads), recursively expand each variadic element through its concrete
/// array/tuple bound (as TypeScript's `getBaseConstraintOfType`), preserving the outer variadic
/// element's polarity and collapsing adjacent rest/optional elements.
fn expand_variadics_for_concrete_target<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    lower: &[(GenericTupleElement, Type, Option<ALoc>)],
) -> Result<Vec<(GenericTupleElement, Type, Option<ALoc>)>, FlowJsException> {
    use GenericTupleElement as G;
    fn expand_one<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: &Type,
        polarity: Polarity,
        seen: &mut Vec<GenericId>,
        out: &mut Vec<(G, Type, Option<ALoc>)>,
    ) -> Result<(), FlowJsException> {
        let mut cur = match t.deref() {
            GenericT(deref!(GenericTData { id, bound, .. })) => {
                if seen.contains(id) {
                    out.push((G::Variadic { polarity }, t.dupe(), None));
                    return Ok(());
                }
                seen.push(id.clone());
                Some((bound.dupe(), true))
            }
            NominalT { nominal_type, .. } => {
                nominal_type.upper_t.as_ref().map(|b| (b.dupe(), false))
            }
            _ => None,
        };
        let mut pushed = if matches!(&cur, Some((_, true))) {
            1
        } else {
            0
        };
        while let Some((b, _)) = &cur {
            if let GenericT(deref!(GenericTData { id, bound, .. })) = b.deref() {
                if seen.contains(id) {
                    cur = None;
                    break;
                }
                seen.push(id.clone());
                pushed += 1;
                cur = Some((bound.dupe(), true));
            } else {
                break;
            }
        }
        let did_expand = if let Some((bound, _)) = cur {
            let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                env,
                Some(trace),
                type_util::reason_of_t(&bound),
                &bound,
            )?;
            match concrete.as_slice() {
                [DefT(_, deref!(ArrT(arrtype)))] => match arrtype.as_ref() {
                    TupleAT(
                        deref!(TupleATData {
                            elements,
                            rest,
                            inexact: false,
                            ..
                        }),
                    ) => {
                        for elem in elements.iter() {
                            out.push((
                                G::Element {
                                    name: elem.name.dupe(),
                                    optional: elem.optional,
                                    polarity,
                                },
                                elem.t.dupe(),
                                None,
                            ));
                        }
                        if let Some(rest) = rest {
                            out.push((G::Rest { polarity }, rest.t.dupe(), None));
                        }
                        true
                    }
                    ArrayAT(
                        deref!(ArrayATData {
                            tuple_view: Some(tv),
                            ..
                        }),
                    ) if !tv.inexact => {
                        for elem in tv.elements.iter() {
                            out.push((
                                G::Element {
                                    name: elem.name.dupe(),
                                    optional: elem.optional,
                                    polarity,
                                },
                                elem.t.dupe(),
                                None,
                            ));
                        }
                        if let Some(rest) = &tv.rest {
                            out.push((G::Rest { polarity }, rest.t.dupe(), None));
                        }
                        true
                    }
                    ArrayAT(
                        deref!(ArrayATData {
                            elem_t,
                            tuple_view: None,
                            ..
                        }),
                    )
                    | ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                        out.push((G::Rest { polarity }, elem_t.dupe(), None));
                        true
                    }
                    _ => false,
                },
                [bound_t @ deref!(NominalT { .. })]
                    if let Some((inner, _, _)) = generic_tuple_elements(bound_t) =>
                {
                    for (inner_item, inner_t) in inner {
                        match inner_item {
                            G::Element { name, optional, .. } => out.push((
                                G::Element {
                                    name,
                                    optional,
                                    polarity,
                                },
                                inner_t,
                                None,
                            )),
                            G::Rest { .. } => out.push((G::Rest { polarity }, inner_t, None)),
                            G::Variadic { .. } => {
                                expand_one(cx, env, trace, &inner_t, polarity, seen, out)?;
                            }
                        }
                    }
                    true
                }
                _ => false,
            }
        } else {
            false
        };
        seen.truncate(seen.len() - pushed);
        if !did_expand {
            out.push((G::Variadic { polarity }, t.dupe(), None));
        }
        Ok(())
    }

    let mut expanded: Vec<(G, Type, Option<ALoc>)> = Vec::with_capacity(lower.len());
    let mut seen = Vec::new();
    for (item, t, elem_loc) in lower {
        match *item {
            G::Variadic { polarity } => {
                expand_one(cx, env, trace, t, polarity, &mut seen, &mut expanded)?
            }
            _ => expanded.push((item.clone(), t.dupe(), elem_loc.dupe())),
        }
    }
    if let Some((first, last, rest, t)) = collapsible_rest_range(&expanded, |(g, t, _)| (g, t)) {
        expanded.splice(first..=last, [(rest, t, None)]);
    }
    Ok(expanded)
}

/// `l`, a tuple type, flows into `u`, as in TypeScript. Into an array type, each element, and the
/// elements of each rest or variadic element, flow into the array's element type. Into a
/// generalized tuple type, an element is checked against the one at the same position in `u`,
/// counted from the end after the elements of `u` before its rest element; a variadic element only
/// against a variadic element, or against the rest element as the array of its elements.
fn generic_tuple_subtype<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (l, lower, lower_literal): (&Type, &[(GenericTupleElement, Type, Option<ALoc>)], bool),
    (u, target): (&Type, GenericTupleTarget),
) -> Result<(), FlowJsException> {
    use GenericTupleElement as G;
    let incompatible = |cx: &mut Context<'cx>| {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            flow_js_utils::incompatible_types_error(l, u, use_op.dupe(), None),
        )
    };
    let (upper, strictness_kind) = match target {
        GenericTupleTarget::Tuple(upper, strictness_kind) => (upper, strictness_kind),
        GenericTupleTarget::Array {
            reason: r2,
            elem_t,
            readonly,
        } => {
            if !readonly
                && !lower_literal
                && lower
                    .iter()
                    .any(|(item, _, _)| !Polarity::compat(item.polarity(), Polarity::Neutral))
            {
                return incompatible(cx);
            }
            let r1 = type_util::reason_of_t(l);
            let lower_t = flow_js_utils::type_or_type_desc_for_error(l);
            let upper_t = flow_js_utils::type_or_type_desc_for_error(u);
            let default_use_op = array_elem_compat_use_op(
                r1,
                &r2,
                lower_t.clone(),
                upper_t.clone(),
                None,
                use_op.dupe(),
            );
            let mk_elem_use_op = |elem_loc: Option<ALoc>| match elem_loc {
                None => default_use_op.dupe(),
                Some(_) => array_elem_compat_use_op(
                    r1,
                    &r2,
                    lower_t.clone(),
                    upper_t.clone(),
                    elem_loc,
                    use_op.dupe(),
                ),
            };
            // The elements of a variadic element, as a read-only array of the array's element type.
            let elems_t = Type::new(DefT(
                r2.dupe(),
                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                    elem_t: elem_t.dupe(),
                    react_dro: None,
                    literal: ArrLiteral::NonLiteral,
                }))))),
            ));
            for (item, t, elem_loc) in lower {
                match item {
                    G::Element { optional, .. } => FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        mk_elem_use_op(if lower_literal { elem_loc.dupe() } else { None }),
                        &type_util::slot_value_t(t, *optional),
                        &elem_t,
                    )?,
                    G::Rest { .. } => FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        trace,
                        default_use_op.dupe(),
                        t,
                        &elem_t,
                    )?,
                    G::Variadic { .. } => {
                        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), t, &elems_t)?
                    }
                }
            }
            return Ok(());
        }
    };
    let upper = upper.as_slice();
    let is_rest = |item: &G| matches!(item, G::Rest { .. });
    let is_required = |item: &G| {
        matches!(
            item,
            G::Element {
                optional: false,
                ..
            }
        )
    };
    let slot = |item: &G| match item {
        G::Element {
            polarity, optional, ..
        } => Some((*polarity, *optional)),
        G::Rest { polarity } => Some((*polarity, false)),
        G::Variadic { .. } => None,
    };
    let expanded_lower;
    let lower = if lower.iter().any(|(item, _, _)| slot(item).is_none())
        && !upper.iter().any(|(item, _)| slot(item).is_none())
    {
        expanded_lower = expand_variadics_for_concrete_target(cx, env, trace, lower)?;
        expanded_lower.as_slice()
    } else {
        lower
    };
    let lower_rest = lower.iter().any(|(item, _, _)| is_rest(item));
    let upper_variable = upper
        .iter()
        .any(|(item, _)| slot(item).is_none() || is_rest(item));
    let upper_min_length = upper
        .iter()
        .filter(|(item, _)| slot(item).is_none() || is_required(item))
        .count();
    if !((lower_rest || lower.len() >= upper_min_length)
        && (upper_variable || (!lower_rest && lower.len() <= upper.len())))
    {
        return incompatible(cx);
    }
    let num_start = upper
        .iter()
        .position(|(item, _)| is_rest(item))
        .unwrap_or(upper.len());
    let num_end = upper.len()
        - upper
            .iter()
            .rposition(|(item, _)| is_rest(item))
            .map_or(0, |i| i + 1);
    let compat = TupleElementCompat {
        lower: (l, type_util::reason_of_t(l)),
        upper: (u, type_util::reason_of_t(u)),
        use_op: &use_op,
        literal: lower_literal,
        strictness_kind,
    };
    let check_variadic_polarity = |cx: &mut Context<'cx>,
                                   n: i32,
                                   p1: Polarity,
                                   p2: Polarity|
     -> Result<(), FlowJsException> {
        if !(lower_literal || Polarity::compat(p1, p2)) {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ETupleElementPolarityMismatch(Box::new(
                    ETupleElementPolarityMismatchData {
                        index: n,
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            l,
                            type_util::reason_of_t(l).dupe(),
                        ),
                        polarity_lower: p1,
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            u,
                            type_util::reason_of_t(u).dupe(),
                        ),
                        polarity_upper: p2,
                        use_op: use_op.dupe(),
                    },
                )),
            )?;
        }
        Ok(())
    };
    for (n, (lower_item, t1, elem_loc)) in lower.iter().enumerate() {
        let position = if upper_variable && n >= num_start {
            (upper.len() - 1).checked_sub((lower.len() - 1 - n).min(num_end))
        } else {
            Some(n)
        };
        let Some((upper_item, t2)) = position.and_then(|i| upper.get(i)) else {
            return incompatible(cx);
        };
        match (slot(lower_item), slot(upper_item)) {
            _ if is_required(upper_item) && !is_required(lower_item) => return incompatible(cx),
            (Some((p1, optional1)), Some((p2, optional2))) => compat.check(
                cx,
                env,
                trace,
                n as i32,
                elem_loc.dupe(),
                (t1, p1, optional1),
                (t2, p2, optional2),
                false,
            )?,
            (None, None) => {
                check_variadic_polarity(
                    cx,
                    n as i32,
                    lower_item.polarity(),
                    upper_item.polarity(),
                )?;
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), t1, t2)?
            }
            (None, Some((p2, _))) if is_rest(upper_item) => {
                check_variadic_polarity(cx, n as i32, lower_item.polarity(), p2)?;
                let arr = Type::new(DefT(
                    type_util::reason_of_t(t2).dupe(),
                    DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                        elem_t: t2.dupe(),
                        tuple_view: None,
                        react_dro: None,
                        strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))))),
                ));
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), t1, &arr)?
            }
            (None, Some(_)) | (Some(_), None) => return incompatible(cx),
        }
    }
    Ok(())
}

fn flow_union_with_enum_representative<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    rep: &union_rep::UnionRep,
    u: &Type,
) -> Result<(), FlowJsException> {
    if !rep.is_optimized_finally() {
        rep.optimize_enum_only(cx, |cx, t| type_mapper::union_flatten(cx, t.duped()));
    }
    match rep.check_enum_with_tag() {
        Some((enums, Some(tag))) => {
            let representative = rep.members_iter().next().duped();
            if let Some(representative) = representative {
                match speculation_kit::try_singleton_throw_on_failure(
                    cx,
                    env,
                    trace,
                    representative.dupe(),
                    use_op.dupe(),
                    u.dupe(),
                ) {
                    Err(FlowJsException::SpeculationSingletonError) => {
                        let use_op = flow_js_utils::union_representative_use_op(
                            cx,
                            l,
                            &representative,
                            use_op,
                        );
                        let use_op = type_util::with_branch_loc(
                            use_op,
                            rep.branch_locs().and_then(|l| l.first()),
                        );
                        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &representative, u)?;
                    }
                    Ok(()) => {
                        let singleton_check =
                            |cx: &mut Context<'cx>,
                             elt: UnionEnum|
                             -> Result<(), FlowJsException> {
                                if Some(tag) == union_rep::tag_of_member(u) {
                                    if !enums.iter().all(|e| *e == elt) {
                                        flow_js_utils::add_output_with_env(
                                            cx,
                                            env,
                                            flow_js_utils::incompatible_types_error(
                                                l,
                                                u,
                                                use_op.dupe(),
                                                None,
                                            ),
                                        )?;
                                    }
                                } else {
                                    flow_all_in_union(
                                        cx,
                                        env,
                                        &trace,
                                        rep,
                                        &UseT::new(UseT(use_op.dupe(), u.dupe())),
                                    )?;
                                }
                                Ok(())
                            };
                        match u.deref() {
                            DefT(_, deref!(SingletonStrT { value: x, .. })) => {
                                singleton_check(cx, UnionEnum::Str(x.dupe()))?;
                            }
                            DefT(_, deref!(SingletonBoolT { value: x, .. })) => {
                                singleton_check(cx, UnionEnum::Bool(*x))?;
                            }
                            DefT(_, deref!(SingletonNumT { value: x, .. })) => {
                                singleton_check(cx, UnionEnum::Num(x.dupe()))?;
                            }
                            _ => {
                                flow_all_in_union(
                                    cx,
                                    env,
                                    &trace,
                                    rep,
                                    &UseT::new(UseT(use_op, u.dupe())),
                                )?;
                            }
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
        _ => flow_all_in_union(cx, env, &trace, rep, &UseT::new(UseT(use_op, u.dupe()))),
    }
}

pub fn union_to_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    rep: &union_rep::UnionRep,
    u: &Type,
) -> Result<(), FlowJsException> {
    let guard_result = flow_js_utils::union_optimization_guard(
        cx,
        |t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
        l,
        u,
    );
    match guard_result {
        flow_js_utils::UnionOptimizationGuardResult::True => {
            if cx.is_verbose() {
                eprintln!("UnionT ~> UnionT fast path (True)");
            }
        }
        flow_js_utils::UnionOptimizationGuardResult::Maybe => {
            flow_union_with_enum_representative(cx, env, trace, use_op, l, rep, u)?;
        }
        flow_js_utils::UnionOptimizationGuardResult::False { diff } => {
            if cx.is_verbose() {
                eprintln!("UnionT ~> UnionT fast path (False)");
            }
            let members: Vec<flow_data_structure_wrapper::smol_str::FlowSmolStr> =
                take_n_from_set(3, &diff)
                    .iter()
                    .map(|e| e.to_string().into())
                    .collect();
            let extra_number = std::cmp::max(0, diff.len() as i32 - 3);
            let explanation = Some(
                intermediate_error_types::Explanation::ExplanationAdditionalUnionMembers(Box::new(
                    intermediate_error_types::ExplanationAdditionalUnionMembersData {
                        left_loc: type_util::ref_loc_of_t(l).dupe(),
                        left_desc: flow_js_utils::type_or_type_desc_for_error(l),
                        right_loc: type_util::ref_loc_of_t(u).dupe(),
                        right_desc: flow_js_utils::type_or_type_desc_for_error(u),
                        members,
                        extra_number,
                    },
                )),
            );
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_types_error(l, u, use_op, explanation),
            )?;
        }
    }
    Ok(())
}

pub fn rec_sub_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    l: &Type,
    u: &Type,
    trace: DepthTrace,
) -> Result<(), FlowJsException> {
    match (l.deref(), u.deref()) {
        // The sink component of an annotation constrains values flowing
        // into the annotated site.
        (_, AnnotT(r, t, use_desc)) => FlowJs::flow_to_repositioned_upper_with_env(
            cx, env,
            trace,
            r,
            *use_desc,
            use_op,
            l,
            t,
        ),
        (AnnotT(r, t, use_desc), _) => {
            let t = FlowJs::reposition_reason(cx, env, Some(trace), r, Some(*use_desc), t)?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t, u)
        }
        // A this-abstracted instance is fixed before any rule looks at it.
        (
            _,
            ThisInstanceT(deref!(ThisInstanceTData {
                reason: r,
                instance: i,
                is_this: this,
                subst_name: this_name,
            })),
        ) => {
            let reason = type_util::reason_of_t(l);
            let fixed = flow_js_utils::fix_this_instance(
                cx,
                reason.dupe(),
                r.dupe(),
                i,
                *this,
                this_name.dupe(),
            );
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &fixed)
        }
        (
            ThisInstanceT(deref!(ThisInstanceTData {
                reason: r,
                instance: i,
                is_this: this,
                subst_name: this_name,
            })),
            _,
        ) => {
            let reason = type_util::reason_of_t(u);
            let fixed = flow_js_utils::fix_this_instance(
                cx,
                reason.dupe(),
                r.dupe(),
                i,
                *this,
                this_name.dupe(),
            );
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &fixed, u)
        }

        // *******************************
        // * common implicit conversions *
        // *******************************
        (DefT(_, deref!(NumGeneralT(_) | SingletonNumT { .. })), DefT(_, deref!(NumGeneralT(_)))) => {
            Ok(())
        }
        // `null` and `void` fit `?T`; `T` gets `empty`.
        (DefT(r, deref!(NullT(_) | VoidT(_))), UnionT(..)) if let Some(t) = type_util::maybe_inner(u) => {
            let empty = Type::new(DefT(r.dupe(), DefT::new(EmptyT)));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &empty, &t)
        }
        (
            ThisTypeAppT(deref!(ThisTypeAppTData {
                reason,
                type_: c,
                this_t,
                targs,
                kind,
            })),
            _,
        ) => {
            let reason_op = type_util::reason_of_t(u);
            FlowJs::instantiate_this_class_with_env(
                cx, env,
                trace,
                reason_op,
                reason,
                c,
                targs.dupe(),
                this_t,
                *kind,
                &Cont::Upper(use_op, u.dupe()),
            )?;
            Ok(())
        }
        (
            _,
            ThisTypeAppT(deref!(ThisTypeAppTData {
                reason,
                type_: c,
                this_t,
                targs,
                kind,
            })),
        ) => {
            let reason_op = type_util::reason_of_t(l);
            FlowJs::instantiate_this_class_with_env(
                cx, env,
                trace,
                reason_op,
                reason,
                c,
                targs.dupe(),
                this_t,
                *kind,
                &Cont::Lower(use_op, l.dupe()),
            )?;
            Ok(())
        }

        // When a subtyping question involves a union appearing on the right or an
        // intersection appearing on the left, the simplification rules are
        // imprecise: we split the union / intersection into cases and try to prove
        // that the subtyping question holds for one of the cases, but each of those
        // cases may be unprovable, which might lead to spurious errors. In
        // particular, obvious assertions such as (A | B) & C is a subtype of A | B
        // cannot be proved if we choose to split the union first (discharging
        // unprovable subgoals of (A | B) & C being a subtype of either A or B);
        // dually, obvious assertions such as A & B is a subtype of (A & B) | C
        // cannot be proved if we choose to simplify the intersection first
        // (discharging unprovable subgoals of either A or B being a subtype of (A &
        // B) | C). So instead, we try inclusion rules to handle such cases.
        //
        // An orthogonal benefit is that for large unions or intersections, checking
        // inclusion is significantly faster that splitting for proving simple
        // inequalities (O(n) instead of O(n^2) for n cases).
        (IntersectionT(_, rep), _)
            if rep
                .members_iter()
                .any(|member| flow_typing_flow_common::concrete_type_eq::eq_with_env(cx,env,  member, u)) =>
        {
            Ok(())
        }

        // If we have a TypeAppT ~> TypeAppT then we want to concretize both type
        // constructors (c, the `type_` field) to PolyTs so that we may
        // referentially compare them.
        // We cannot compare the non-concretized versions since they may have been
        // reposition, they may be two OpenTs from different locations, or any other
        // way you can access the same PolyT via different means that results in a
        // different c being passed to TypeAppT. See `compare_type_apps`.
        (
            TypeAppT(
                lower @ deref!(TypeAppTData {
                    type_: c1,
                    targs: ts1,
                    ..
                }),
            ),
            TypeAppT(
                upper @ deref!(TypeAppTData {
                    type_: c2,
                    targs: ts2,
                    ..
                }),
            ),
        ) => {
            if let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                env,
                type_app_expansion::Bound::Lower,
                c1,
                ts1,
            ) && let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                &env,
                type_app_expansion::Bound::Upper,
                c2,
                ts2,
            ) {
                FlowJs::compare_type_apps_with_env(cx, &env, trace, &use_op, lower, upper)?;
            }
            Ok(())
        }
        (
            TypeAppT(deref!(TypeAppTData {
                reason: reason_tapp,
                use_op: use_op_tapp,
                type_,
                targs,
                from_value,
                use_desc: type_app_use_desc,
                strictness_kind,
            })),
            _,
        ) => {
            let reason_op = type_util::reason_of_t(u);
            if let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                env,
                type_app_expansion::Bound::Lower,
                type_,
                targs,
            ) {
                let env = &env;
                let inst = FlowJs::mk_typeapp_instance_with_env(
                    cx, env,
                    Some(trace),
                    use_op_tapp.dupe(),
                    reason_op,
                    reason_tapp,
                    *from_value,
                    type_,
                    targs.dupe(),
                    *strictness_kind,
                )?;
                let t = FlowJs::reposition_reason(
                    cx, env,
                    Some(trace),
                    reason_tapp,
                    Some(*type_app_use_desc),
                    &inst,
                )?;
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t, u)?;
            }
            Ok(())
        }
        (
            _,
            TypeAppT(deref!(TypeAppTData {
                reason: reason_tapp,
                use_op: use_op_tapp,
                type_,
                targs,
                from_value,
                use_desc: type_app_use_desc,
                strictness_kind,
            })),
        ) => {
            let reason_op = type_util::reason_of_t(l);
            if let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                cx,
                env,
                type_app_expansion::Bound::Upper,
                type_,
                targs,
            ) {
                let env = &env;
                let t = FlowJs::mk_typeapp_instance_with_env(
                    cx, env,
                    Some(trace),
                    use_op_tapp.dupe(),
                    reason_op,
                    reason_tapp,
                    *from_value,
                    type_,
                    targs.dupe(),
                    *strictness_kind,
                )?;
                // We do the slingshot trick here so that we flow l to the results of making the typeapp
                // instead of adding another lower bound to t. We can't use an Annot here, which would do
                // that for us, because ts may not be 0->1, so using them to make an Annot would break
                // invariants that we rely on. In particular, it would force us to traverse AnnotTs to
                // do any propagation, which is extremely costly.
                FlowJs::flow_to_repositioned_upper_with_env(
                    cx, env,
                    trace,
                    reason_tapp,
                    *type_app_use_desc,
                    use_op,
                    l,
                    &t,
                )?;
            }
            Ok(())
        }

        // *********************
        //    opaque types
        // *********************

        // A generalized tuple type flows into a generalized tuple type element by element, and
        // into an array type as a tuple type does, its elements into the array's element type.
        (NominalT { nominal_type, .. }, _)
            if let Some((lower, lower_strictness, lower_literal)) = generic_tuple_elements(l)
                && let Some(target) = generic_tuple_target(u, lower_strictness) =>
        {
            let lower: Vec<(GenericTupleElement, Type, Option<ALoc>)> = lower
                .into_iter()
                .zip(nominal_type.nominal_type_args.iter())
                .map(|((item, t), (_, r, _, _))| {
                    let loc = matches!(item, GenericTupleElement::Element { .. })
                        .then(|| r.loc().dupe());
                    (item, t, loc)
                })
                .collect();
            generic_tuple_subtype(
                cx,
                env,
                trace,
                use_op,
                (l, &lower, lower_literal),
                (u, target),
            )
        }
        // A concrete tuple or array literal with a tuple view flows into a generalized tuple type
        // element by element, counted from the end after its rest element.
        (DefT(_, deref!(ArrT(arr1))), NominalT { .. })
            if let Some((lower, lower_strictness, lower_literal)) = arr_tuple_elements(l)
                && let Some((upper, upper_strictness, _)) = generic_tuple_elements(u) =>
        {
            let elem_locs: &[TupleElement] = match arr1.deref() {
                TupleAT(deref!(TupleATData { elements, .. })) => elements,
                ArrayAT(
                    deref!(ArrayATData {
                        tuple_view: Some(tv),
                        ..
                    }),
                ) => &tv.elements,
                _ => &[],
            };
            let lower: Vec<(GenericTupleElement, Type, Option<ALoc>)> = lower
                .into_iter()
                .enumerate()
                .map(|(i, (item, t))| {
                    let loc = matches!(item, GenericTupleElement::Element { .. })
                        .then(|| elem_locs.get(i).map(|e| e.reason.loc().dupe()))
                        .flatten();
                    (item, t, loc)
                })
                .collect();
            let strictness_kind =
                lower_strictness.map_or(upper_strictness, |s| s.join(upper_strictness));
            generic_tuple_subtype(
                cx,
                env,
                trace,
                use_op,
                (l, &lower, lower_literal),
                (u, GenericTupleTarget::Tuple(upper, strictness_kind)),
            )
        }
        // Two occurrences of the same nominal type are compared like two occurrences of the same
        // generic: their type arguments, and their upper bounds, which refinements narrow.
        (
            NominalT {
                reason: lreason,
                nominal_type: lnom,
            },
            NominalT {
                reason: ureason,
                nominal_type: unom,
            },
        ) if lnom.nominal_id == unom.nominal_id => {
            match &lnom.nominal_id {
                // When we are subtyping between two stuck EvalT, we just want to give a simple yes/no answer.
                // Complex subtyping on these stuck EvalTs is not supported
                nominal::Id::StuckEval(_) if !env.in_implicit_instantiation() => {
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx, env,
                        Box::new({
                            let use_op = use_op.dupe();
                            let lreason = lreason.dupe();
                            let ureason = ureason.dupe();
                            let ltargs = lnom.nominal_type_args.dupe();
                            let utargs = unom.nominal_type_args.dupe();
                            move |cx: &mut Context, env: &FlowJsEnv| {
                                FlowJs::flow_type_args_with_env(
                                    cx,
                                    env,
                                    trace,
                                    use_op,
                                    &lreason,
                                    &ureason,
                                    ltargs,
                                    utargs,
                                    TypeStrictnessKind::Flow,
                                )
                            }
                        }),
                    ) {
                        Ok(()) => {}
                        // A stuck evaluation that is not the same one is related through its upper
                        // bound, as TypeScript relates a conditional type that is not the same
                        // conditional type through its constraint.
                        Err(FlowJsException::SpeculationSingletonError) => {
                            return match &lnom.upper_t {
                                Some(upper) => {
                                    flow_as_bound(cx, env, trace, use_op, l, lreason, upper, u)
                                }
                                None => flow_js_utils::add_output_with_env(
                                    cx,
                                    env,
                                    flow_js_utils::incompatible_types_error(l, u, use_op.dupe(), None),
                                ),
                            };
                        }
                        Err(other) => return Err(other),
                    }
                }
                _ => {
                    FlowJs::flow_type_args_with_env(
                        cx, env,
                        trace,
                        use_op.dupe(),
                        lreason,
                        ureason,
                        lnom.nominal_type_args.dupe(),
                        unom.nominal_type_args.dupe(),
                        TypeStrictnessKind::Flow,
                    )?;
                }
            }
            // A nominal type identified by its type arguments has its bounds compared only when
            // an operation narrowed the bound of the one flowed into.
            if (!lnom.identified_by_type_args() || unom.narrowed_upper_t().is_some())
                && let (Some((_, lupper, _)), Some((_, uupper, _))) =
                    (flow_js_utils::as_bounded(cx, l), flow_js_utils::as_bounded(cx, u))
            {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &lupper, &uupper)?;
            }
            Ok(())
        }
        // If the opaque type are from the same logical module, we need to do some structural validation
        // in additional to type_args check.
        (
            NominalT {
                reason: lreason,
                nominal_type: lnom,
            },
            NominalT {
                reason: ureason,
                nominal_type: unom,
            },
        ) if let (
            nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                id1,
                name1,
            ))),
            nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                id2,
                name2,
            ))),
        ) = (&lnom.nominal_id, &unom.nominal_id)
            && type_util::nominal_id_have_same_logical_module(
                &cx.file_options(),
                cx.projects_options(),
                (id1, Some(name1.as_str())),
                (id2, Some(name2.as_str())),
            )
            && lnom.nominal_type_args.len() == unom.nominal_type_args.len() =>
        {
            // Check super
            if type_util::is_in_common_interface_conformance_check(&use_op) {
                let lower_1 = lnom.lower_t.as_ref().duped().unwrap_or_else(|| {
                    Type::new(DefT(
                        lreason.dupe(),
                        DefT::new(EmptyT),
                    ))
                });
                let lower_2 = unom.lower_t.as_ref().duped().unwrap_or_else(|| {
                    Type::new(DefT(
                        ureason.dupe(),
                        DefT::new(EmptyT),
                    ))
                });
                let lower_1_reason = type_util::reason_of_t(&lower_1).dupe();
                FlowJs::rec_unify_with_env(
                    cx, env,
                    trace,
                    VirtualUseOp::frame(VirtualFrameUseOp::OpaqueTypeLowerBoundCompatibility {
                            lower: lower_1_reason.dupe(),
                            upper: lower_1_reason,
                        }, use_op.dupe()),
                    UnifyCause::Uncategorized,
                    None,
                    &lower_1,
                    &lower_2,
                )?;
                let upper_1 = lnom
                    .upper_t
                    .as_ref()
                    .duped()
                    .unwrap_or_else(|| mixed_t::make(lreason.dupe()));
                let upper_2 = unom
                    .upper_t
                    .as_ref()
                    .duped()
                    .unwrap_or_else(|| mixed_t::make(ureason.dupe()));
                FlowJs::rec_unify_with_env(
                    cx, env,
                    trace,
                    VirtualUseOp::frame(VirtualFrameUseOp::OpaqueTypeUpperBoundCompatibility {
                            lower: type_util::reason_of_t(&upper_1).dupe(),
                            upper: type_util::reason_of_t(&upper_2).dupe(),
                        }, use_op.dupe()),
                    UnifyCause::Uncategorized,
                    None,
                    &upper_1,
                    &upper_2,
                )?;
            }
            // Do not check underlying type even if we have access to them, because underlying types
            // are not visible across module boundaries.
            FlowJs::flow_type_args_with_env(
                cx, env,
                trace,
                use_op,
                lreason,
                ureason,
                lnom.nominal_type_args.dupe(),
                unom.nominal_type_args.dupe(),
                TypeStrictnessKind::Flow,
            )
        }
        // If the type is still in the same file it was defined, we allow it to
        // expose its underlying type information
        (
            NominalT {
                nominal_type: lnom, ..
            },
            _,
        ) if matches!(
            (&lnom.nominal_id, &lnom.underlying_t),
            (
                nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                    _,
                    _,
                ))),
                nominal::UnderlyingT::OpaqueWithLocal { .. },
            )
        ) && {
            if let nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                nominal_id,
                _,
            ))) = &lnom.nominal_id
            {
                nominal_id.0.source() == Some(cx.file())
            } else {
                false
            }
        } =>
        {
            if let nominal::UnderlyingT::OpaqueWithLocal { t } = &lnom.underlying_t {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t, u)?;
            }
            Ok(())
        }
        // If the lower bound is in the same file as where the opaque type was defined,
        // we expose the underlying type information
        (
            _,
            NominalT {
                nominal_type: unom, ..
            },
        ) if matches!(
            (&unom.nominal_id, &unom.underlying_t),
            (
                nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                    _,
                    _,
                ))),
                nominal::UnderlyingT::OpaqueWithLocal { .. },
            )
        ) && {
            if let nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(
                nominal_id,
                _,
            ))) = &unom.nominal_id
            {
                nominal_id.0.source() == Some(cx.file())
            } else {
                false
            }
        } =>
        {
            if let nominal::UnderlyingT::OpaqueWithLocal { t } = &unom.underlying_t {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, t)?;
            }
            Ok(())
        }
        // Opaque type for custom error types are always fully transparent
        (
            NominalT {
                nominal_type: lnom, ..
            },
            _,
        ) if let nominal::UnderlyingT::CustomError(deref!(nominal::CustomErrorData { t, .. })) =
            &lnom.underlying_t =>
        {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t, u)
        }
        (
            _,
            NominalT {
                reason: ru,
                nominal_type: unom,
            },
        ) if let (
            nominal::Id::UserDefinedOpaqueTypeId(deref!(nominal::UserDefinedOpaqueTypeIdData(_, name))),
            nominal::UnderlyingT::CustomError(deref!(nominal::CustomErrorData {
                t,
                custom_error_loc,
            })),
        ) = (&unom.nominal_id, &unom.underlying_t) =>
        {
            let use_op = VirtualUseOp::frame(VirtualFrameUseOp::OpaqueTypeCustomErrorCompatibility(
                    Box::new(OpaqueTypeCustomErrorCompatibilityData {
                        lower: type_util::reason_of_t(l).dupe(),
                        upper: ru.dupe(),
                        lower_t: type_or_type_desc::TypeOrTypeDescT::Type(l.dupe()),
                        upper_t: type_or_type_desc::TypeOrTypeDescT::Type(u.dupe()),
                        name: name.dupe(),
                        custom_error_loc: custom_error_loc.dupe(),
                    }),
                ), use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, t)
        }

        // **********************
        // Numeric string keys
        // **********************

        // This type is only to be used to represent numeric-like object keys in
        // the context of object-to-object subtyping.
        // It is a subtype of both string and number, so both of these are OK:
        // ```js
        // const o = {1: true};
        // o as {[number]: boolean}: // OK
        // o as {[string]: boolean}: // OK
        // ```
        (
            DefT(rl, deref!(NumericStrKeyT(actual_lit))),
            DefT(ru, deref!(SingletonNumT { value: expected_lit, .. })),
        ) => {
            if actual_lit.0 != expected_lit.0 {
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedNumberLit(Box::new(EExpectedNumberLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl.dupe()),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru.dupe()),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (
            DefT(rl, deref!(NumericStrKeyT(actual_lit))),
            DefT(ru, deref!(SingletonStrT { value: expected, .. })),
        ) => {
            if actual_lit.1 != *expected {
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedStringLit(Box::new(EExpectedStringLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl.dupe()),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru.dupe()),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (_, DefT(r, deref!(NumericStrKeyT(num_lit)))) => {
            let u_new = Type::new(DefT(
                r.dupe(),
                DefT::new(SingletonStrT {
                    value: num_lit.1.dupe(),
                    from_annot: false,
                }),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &u_new)
        }

        // **********************
        // Singletons and keys
        // **********************

        // Finite keysets over arbitrary objects can be represented by KeysT. While
        // it is possible to also represent singleton string types using KeysT (by
        // taking the keyset of an object with a single property whose key is that
        // string and whose value is ignored), we can model them more directly
        // using SingletonStrT. Specifically, SingletonStrT models a type
        // annotation that looks like a string literal, which describes a singleton
        // set containing that string literal. Going further, other uses of KeysT
        // where the underlying object is created solely for the purpose of
        // describing a keyset can be modeled using unions of singleton strings.
        //
        // One may also legitimately wonder why a SingletonStrT with value `key`
        // cannot always be replaced by the literal string type of `key`. The
        // reason is that types of the latter form (string literal types) are
        // inferred to be the type of string
        // literals appearing as values, and we don't want to prematurely narrow
        // down the type of the location where such values may appear, since that
        // would preclude other strings to be stored in that location. Thus, by
        // necessity we allow all string types to flow to SingletonStrT (whereas only
        // exactly matching string literal types may flow to SingletonStrT).
        (
            DefT(rl, deref!(SingletonStrT { value: actual, .. })),
            DefT(ru, deref!(SingletonStrT { value: expected, .. })),
        ) => {
            if expected == actual {
                flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            } else {
                // TODO: ordered_reasons should not be necessary
                let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedStringLit(Box::new(EExpectedStringLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (DefT(rl, deref!(StrGeneralT(_))), DefT(ru, deref!(SingletonStrT { .. }))) => {
            // TODO: ordered_reasons should not be necessary
            let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EExpectedStringLit(Box::new(EExpectedStringLitData {
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                    upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                    use_op,
                })),
            )?;
            Ok(())
        }
        (
            DefT(rl, deref!(SingletonNumT { value: actual, .. })),
            DefT(ru, deref!(SingletonNumT { value: expected, .. })),
        ) => {
            if expected.0 == actual.0 {
                flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            } else {
                // TODO: ordered_reasons should not be necessary
                let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedNumberLit(Box::new(EExpectedNumberLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (DefT(rl, deref!(NumGeneralT(_))), DefT(ru, deref!(SingletonNumT { .. }))) => {
            // TODO: ordered_reasons should not be necessary
            let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EExpectedNumberLit(Box::new(EExpectedNumberLitData {
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                    upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                    use_op,
                })),
            )?;
            Ok(())
        }
        (
            DefT(rl, deref!(SingletonBoolT { value: actual, .. })),
            DefT(ru, deref!(SingletonBoolT { value: expected, .. })),
        ) => {
            if expected != actual {
                // TODO: ordered_reasons should not be necessary
                let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedBooleanLit(Box::new(EExpectedBooleanLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (DefT(rl, deref!(BoolGeneralT)), DefT(ru, deref!(SingletonBoolT { .. }))) => {
            // TODO: ordered_reasons should not be necessary
            let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EExpectedBooleanLit(Box::new(EExpectedBooleanLitData {
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                    upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                    use_op,
                })),
            )
        }
        (
            DefT(rl, deref!(SingletonBigIntT { value: actual, .. })),
            DefT(ru, deref!(SingletonBigIntT { value: expected, .. })),
        ) => {
            if expected.0 != actual.0 {
                // TODO: ordered_reasons should not be necessary
                let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EExpectedBigIntLit(Box::new(EExpectedBigIntLitData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                        use_op,
                    })),
                )?;
            }
            Ok(())
        }
        (DefT(rl, deref!(BigIntGeneralT(_))), DefT(ru, deref!(SingletonBigIntT { .. }))) => {
            // TODO: ordered_reasons should not be necessary
            let (rl, ru) = flow_js_utils::ordered_reasons(cx, (rl.dupe(), ru.dupe()));
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EExpectedBigIntLit(Box::new(EExpectedBigIntLitData {
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, rl),
                    upper: flow_js_utils::type_reference_with_reason_for_error(u, ru),
                    use_op,
                })),
            )
        }

        // **********************************
        // * unique symbol ~> unique symbol *
        // **********************************
        (DefT(_, deref!(UniqueSymbolT(data1))), DefT(_, deref!(UniqueSymbolT(data2))))
            if data1.symbol == data2.symbol =>
        {
            Ok(())
        }
        (DefT(_, deref!(UniqueSymbolT(_))), DefT(_, deref!(UniqueSymbolT(_)))) => {
            flow_js_utils::add_output_with_env(
                cx,env,
                flow_js_utils::incompatible_types_error(l, u, use_op, None),
            )
        }
        // symbol ~> unique symbol: ERROR
        (DefT(_, deref!(SymbolT)), DefT(_, deref!(UniqueSymbolT(_)))) => {
            flow_js_utils::add_output_with_env(
                cx,env,
                flow_js_utils::incompatible_types_error(l, u, use_op, None),
            )
        }
        // ****************************************************
        // keys
        // ****************************************************
        (DefT(reason_s, deref!(SingletonStrT { .. })), KeysT(reason_op, o)) => {
            flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            let reason_next = reason_s
                .dupe()
                .replace_desc_new(None);
            // check that o has key x
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                l,
            )
        }
        (DefT(reason_s, deref!(UniqueSymbolT(_) | SymbolT)), KeysT(reason_op, o)) => {
            // A `unique symbol` names one property, so `has_own_prop` can find it
            // by nominal identity. A general `symbol` names none, so it holds
            // only where an indexer accepts a symbol key.
            let reason_next = reason_s.dupe().replace_desc_new(None);
            // check that o has the symbol key
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                l,
            )
        }
        (
            GenericT(deref!(GenericTData {
                reason: reason_s,
                bound: deref!(DefT(_, deref!(SingletonStrT { .. }))),
                ..
            })),
            KeysT(reason_op, o),
        ) => {
            flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            let reason_next = reason_s
                .dupe()
                .replace_desc_new(None);
            // check that o has key x
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                l,
            )
        }
        (DefT(reason_s, deref!(StrGeneralT(_))), KeysT(reason_op, o)) => {
            let reason_next = reason_s.dupe().replace_desc_new(None);
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                l,
            )
        }
        (
            GenericT(deref!(GenericTData {
                reason: reason_s,
                bound: deref!(DefT(_, deref!(StrGeneralT(_)))),
                ..
            })),
            KeysT(reason_op, o),
        ) => {
            let reason_next = reason_s.dupe().replace_desc_new(None);
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                l,
            )
        }
        (DefT(reason_s, deref!(NumericStrKeyT(num_lit))), KeysT(reason_op, o)) => {
            let reason_next = reason_s.dupe().replace_desc_new(None);
            let l_new = Type::new(DefT(
                reason_s.dupe(),
                DefT::new(SingletonStrT {
                    value: num_lit.1.dupe(),
                    from_annot: false,
                }),
            ));
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                &l_new,
            )
        }
        (
            GenericT(deref!(GenericTData {
                reason: reason_s,
                bound: deref!(DefT(_, deref!(NumericStrKeyT(num_lit)))),
                ..
            })),
            KeysT(reason_op, o),
        ) => {
            let reason_next = reason_s.dupe().replace_desc_new(None);
            let l_new = Type::new(DefT(
                reason_s.dupe(),
                DefT::new(SingletonStrT {
                    value: num_lit.1.dupe(),
                    from_annot: false,
                }),
            ));
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                &reason_next,
                Some(reason_op),
                o,
                &l_new,
            )
        }
        (
            TemplateLiteralT {
                reason: reason_s,
                from_annot,
                quasis,
                types,
            },
            KeysT(reason_op, o),
        ) => {
            let l_new = Type::new(TemplateLiteralT {
                reason: reason_s.dupe(),
                from_annot: *from_annot,
                quasis: quasis.to_vec(),
                types: types.to_vec(),
            });
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                reason_s,
                Some(reason_op),
                o,
                &l_new,
            )
        }
        (
            GenericT(deref!(GenericTData {
                reason: reason_s,
                bound: deref!(TemplateLiteralT { from_annot, quasis, types, .. }),
                ..
            })),
            KeysT(reason_op, o),
        ) => {
            let l_new = Type::new(TemplateLiteralT {
                reason: reason_s.dupe(),
                from_annot: *from_annot,
                quasis: quasis.to_vec(),
                types: types.to_vec(),
            });
            FlowJs::has_own_prop_with_env(
                cx,
                env,
                trace,
                &use_op,
                reason_s,
                Some(reason_op),
                o,
                &l_new,
            )
        }
        (KeysT(_, o1), KeysT(_, o2))
            if flow_js_utils::is_same_non_generic_instance_annot(cx, o1, o2) =>
        {
            Ok(())
        }
        (KeysT(reason1, o1), _) => {
            if let KeysT(_, o2) = u.deref()
                && has_keys_of(cx, env, trace, o1, o2)?
            {
                return Ok(());
            }
            // flow all keys of o1 to u
            FlowJs::get_keys_with_env(
                cx,
                env,
                Some(trace),
                reason1,
                &use_op,
                o1,
                Some(&use_op),
                &|cx, env, key_trace, key_use_op, key| {
                    FlowJs::rec_flow_t_with_env(
                        cx,
                        env,
                        key_trace.unwrap_or(trace),
                        key_use_op.unwrap_or(&use_op).dupe(),
                        key,
                        u,
                    )
                },
                true,
            )
        }

        // ********************************************
        // Using predicate functions as regular ones
        // ********************************************
        (UnionT(reason, rep), _)
            if rep.members_iter().any(flow_js_utils::is_union_resolvable) =>
        {
            let (union_t, bloc) =
                FlowJs::resolve_union_with_env(cx, env, Some(trace), reason, rep)?;
            let use_op = type_util::with_branch_loc(use_op, bloc.as_ref());
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &union_t, u)
        }
        // A value read from an optional slot flows into another optional slot as its declared
        // type: its `undefined` fits any optional slot.
        (UnionT(..), UnionT(..))
            if let Some(lt) = type_util::optional_slot_type(l)
                && type_util::optional_slot_type(u).is_some() =>
        {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &lt, u)
        }
        // A value flows into the union of an optional slot's values (`type_util::slot_value_t`) as
        // into the slot. The `void` members of a union fit the slot, and the rest of the union
        // meets the slot's type whole.
        (UnionT(reason, rep), UnionT(..)) if let Some(rest) = type_util::optional_slot_type(u) => {
            let void = void::make(reason.dupe());
            match union_rep::quick_mem_enum(
                cx,
                |_, t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                &void,
                rep,
            ) {
                union_rep::QuickMemResult::No => {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &rest)
                }
                union_rep::QuickMemResult::Yes => {
                    let (filtered, bloc) = flow_js_utils::remove_predicate_from_union(
                        reason.dupe(),
                        cx,
                        |t| type_util::quick_subtype(None::<&mut fn(&Type)>, t, &void),
                        rep,
                    );
                    let use_op = type_util::with_branch_loc(use_op, bloc.as_ref());
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &filtered, &rest)
                }
                // Member by member, each `void` meeting the slot as `void` does.
                _ => flow_all_in_union(
                    cx,
                    env,
                    &trace,
                    rep,
                    &UseT::new(UseT(use_op, u.dupe())),
                ),
            }
        }
        // As `?T` is a union of `T`, `null` and `void`, a union with `null` and `void` members is
        // compared with another union as a subset: a union with `null` and `void` members fits
        // another without them, and otherwise, if the other union has no `null` or `void`,
        // everything in it must fit the rest of the union, and otherwise the rest of it must.
        // A union that is quickly found to fit, as an identical one is, fits as is.
        (UnionT(..), UnionT(..))
            if type_util::is_maybe_union(u)
                && matches!(
                    flow_js_utils::union_optimization_guard(
                        cx,
                        |t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                        l,
                        u,
                    ),
                    flow_js_utils::UnionOptimizationGuardResult::True
                ) =>
        {
            Ok(())
        }
        (UnionT(..), UnionT(..))
            if type_util::is_maybe_union(u)
                && let Some((rest, bloc)) = type_util::non_maybe_members_with_branch_locs(l) =>
        {
            let use_op = type_util::with_branch_loc(use_op, bloc.as_ref());
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &rest, u)
        }
        (UnionT(reason, rep), UnionT(..)) if let Some(rest) = type_util::non_maybe_members(u) => {
            use union_rep::QuickMemResult::{No, Yes};
            let r = type_util::reason_of_t(u);
            let void = void::make(r.dupe());
            let null = Type::new(DefT(r.dupe(), DefT::new(NullT(NullSource::Normal))));
            let mem = |cx: &mut Context<'cx>, t: &Type| {
                union_rep::quick_mem_enum(
                    cx,
                    |_, t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                    t,
                    rep,
                )
            };
            let is = |t: &Type, x: &Type| type_util::quick_subtype(None::<&mut fn(&Type)>, t, x);
            match (mem(cx, &void), mem(cx, &null)) {
                (No, No) => FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &rest),
                (vm @ (Yes | No), nm @ (Yes | No)) => {
                    let (drop_v, drop_n) = (matches!(vm, Yes), matches!(nm, Yes));
                    let (filtered, bloc) = flow_js_utils::remove_predicate_from_union(
                        reason.dupe(),
                        cx,
                        |t| (drop_v && is(t, &void)) || (drop_n && is(t, &null)),
                        rep,
                    );
                    let use_op = type_util::with_branch_loc(use_op, bloc.as_ref());
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &filtered, &rest)
                }
                _ => flow_all_in_union(cx, env, &trace, rep, &UseT::new(UseT(use_op, u.dupe()))),
            }
        }
        // `undefined` in the upper union is matched only by `undefined` in the lower union, so
        // the rest of the lower union is first tried against the rest of the upper union, as for
        // the value of an optional property read through `T[K]`. The rest of the upper union can
        // then be checked whole rather than member by member. When that fails, the unions are
        // compared as usual, so that the errors are the same.
        (UnionT(reason, rep), UnionT(ureason, urep))
            if urep
                .members_iter()
                .any(|t| matches!(t.deref(), DefT(_, deref!(VoidT(_)))))
                && urep
                    .members_iter()
                    .any(|t| !matches!(t.deref(), DefT(_, deref!(VoidT(_)))))
                && let void = void::make(reason.dupe())
                && let mem @ (union_rep::QuickMemResult::No | union_rep::QuickMemResult::Yes) =
                    union_rep::quick_mem_enum(
                        cx,
                        |_, t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                        &void,
                        rep,
                    ) =>
        {
            let is_void = |t: &Type| matches!(t.deref(), DefT(_, deref!(VoidT(_))));
            let (upper, _) =
                flow_js_utils::remove_predicate_from_union(ureason.dupe(), cx, is_void, urep);
            let (lower, bloc) = match mem {
                union_rep::QuickMemResult::Yes => flow_js_utils::remove_predicate_from_union(
                    reason.dupe(),
                    cx,
                    |t| type_util::quick_subtype(None::<&mut fn(&Type)>, t, &void),
                    rep,
                ),
                _ => (l.dupe(), None),
            };
            let without_void_use_op = type_util::with_branch_loc(use_op.dupe(), bloc.as_ref());
            match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, without_void_use_op, &lower, &upper)
                }),
            ) {
                Ok(()) => Ok(()),
                Err(FlowJsException::SpeculationSingletonError) => {
                    union_to_union(cx, env, trace, use_op, l, rep, u)
                }
                Err(e) => Err(e),
            }
        }
        (UnionT(_, rep), UnionT(_, _)) => {
            union_to_union(cx, env, trace, use_op, l, rep, u)
        }
        // `void` fits an optional slot; its type gets `empty`, as a missing value says nothing
        // about it.
        (DefT(r, deref!(VoidT(_))), UnionT(..)) if let Some(rest) = type_util::optional_slot_type(u) => {
            let empty = Type::new(DefT(r.dupe(), DefT::new(EmptyT)));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &empty, &rest)
        }
        // Any other value must fit the type of the optional slot.
        (_, UnionT(..)) if let Some(rest) = type_util::optional_slot_type(u) => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &rest)
        }
        (UnionT(_, _), IntersectionT(_, rep)) => {
            if cx.is_verbose() {
                eprintln!("UnionT ~> IntersectionT slow case");
            }
            for t in rep.members_iter() {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), l, t)?;
            }
            Ok(())
        }
        (UnionT(_, rep), _) => {
            if cx.is_verbose() {
                match u.deref() {
                    UnionT(..) => eprintln!("UnionT ~> UnionT slow case"),
                    IntersectionT(..) => {
                        eprintln!("UnionT ~> IntersectionT slow case")
                    }
                    _ => {}
                }
            }
            flow_union_with_enum_representative(cx, env, trace, use_op, l, rep, u)
        }
        (_, IntersectionT(_, rep)) => {
            if cx.is_verbose() {
                if let UnionT(..) = l.deref() {
                    eprintln!("IntersectionT ~> UnionT slow case");
                }
            }
            for t in rep.members_iter() {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), l, t)?;
            }
            Ok(())
        }
        // String enum sets can be handled in logarithmic time by just
        // checking for membership in the set.
        (DefT(_reason_l, deref!(SingletonStrT { value: x, .. })), UnionT(_reason_u, rep))
            if {
                    if let Some(enums) = rep.check_enum() {
                        if !enums.contains(&UnionEnum::Str(x.dupe())) {
                            flow_js_utils::add_output_with_env(
                                cx,env,
                                flow_js_utils::incompatible_types_error(
                                    l,
                                    u,
                                    use_op.dupe(),
                                    None,
                                ),
                            )?;
                        }
                        true
                    } else {
                        false
                    }
                } =>
        {
            flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            Ok(())
        }
        // Number, boolean and bigint literals in an enum union are found by membership in the
        // set, like string literals above, instead of by comparing against every member below.
        // Unlike strings, a miss falls through rather than erroring: the set compares bigints
        // by source text as well as value, so `0x1n` misses `1n` but is still a subtype of it.
        (
            DefT(_, deref!(SingletonNumT { .. } | SingletonBoolT { .. } | SingletonBigIntT { .. })),
            UnionT(_, rep),
        ) if let Some(member) = union_rep::canon(l)
            && rep.check_enum().is_some_and(|enums| enums.contains(&member)) =>
        {
            flow_js_utils::update_lit_type_from_annot(cx, env, l);
            Ok(())
        }
        // As `?T` is a union of `T`, `null` and `void`, a value fits it when the rest of the value,
        // without its own `null` and `void`, fits `T`. This comes before the scan below, which
        // would flatten `T`.
        (_, UnionT(..)) if let Some(rest) = type_util::maybe_inner(u) => {
            flow_to_non_maybe_members(cx, env, trace, use_op, l, &rest)
        }
        (_, UnionT(_, rep))
            if {
                let ts: Vec<Type> = type_mapper::union_flatten(cx, rep.members_iter().duped());
                ts.iter().any(|t| {
                    type_util::quick_subtype(
                        Some(&mut |t: &Type| flow_js_utils::update_lit_type_from_annot(cx,env,  t)),
                        l,
                        t,
                    )
                })
            } =>
        {
            Ok(())
        }
        (DefT(renders_r, deref!(RendersT(_, _))), UnionT(r, rep)) => {
            // This is a tricky case because there are multiple ways that it could pass. Either
            //  the union contains a supertype of the LHS, or the Union itself is a super type of
            //  React.Node, in which case we can pass without splitting the union. Crucially, if the
            //  union is a super type of React.Node then splitting the union too early will cause
            //  spurious errors.
            //
            //  To handle these cases, we try to see if the RHS is a supertype of React.Node
            //  before kicking off regular speculation
            let node = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                None,
                renders_r,
                Some(true),
                intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactNodeType,
            )?;
            if !FlowJs::speculative_subtyping_succeeds_with_flow_errors(cx, env, &node, u)? {
                // A maybe type (a union with `null` and `void` members, as `?T` is) is not
                // split: the type fits the rest of it, as for any other type.
                match type_util::non_maybe_members(u) {
                    Some(rest) => FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &rest)?,
                    None => speculation_kit::try_union(
                        cx,
                        env,
                        None,
                        trace,
                        use_op,
                        l.dupe(),
                        r.dupe(),
                        rep,
                    )?,
                }
            }
            Ok(())
        }
        // A value fits a union with `null` and `void` members, as `?T` is, when the rest of the
        // value, without its own `null` and `void`, fits the rest of the union.
        (_, UnionT(..)) if let Some(rest) = type_util::non_maybe_members(u) => {
            flow_to_non_maybe_members(cx, env, trace, use_op, l, &rest)
        }
        // The following case distributes the opaque constructor over a union/maybe/optional
        // type in the super type position of the opaque type.
        (
            NominalT {
                reason: lreason,
                nominal_type: lnom,
            },
            UnionT(r, rep),
        ) if lnom.upper_t.is_some() => {
            let upper_t = lnom.upper_t.as_ref().unwrap();
            let ts = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx, env, Some(trace),
                type_util::reason_of_t(upper_t),
                upper_t,
            )?;
            match ts.as_slice() {
                [] | [_] => {
                    // An opaque type whose upper bound is a type parameter or a nominal type with an
                    // upper bound, such as a conditional type kept abstract in a branch of another
                    // one, is a subtype of a union that its innermost such bound is a subtype of as
                    // a whole. This is tried first only where it adds nothing to inference.
                    if let [t] = ts.as_slice()
                        && bound_to_flow_as(t).is_some()
                        && innermost_bound_subtype_of_union(cx, env, trace, upper_t, t, u)?
                    {
                        return Ok(());
                    }
                    // Same as `_ ~> UnionT` case below
                    speculation_kit::try_union(cx, env, None, trace, use_op, l.dupe(), r.dupe(), rep)
                }
                [lt1, lt2, lts @ ..] => {
                    let make_opaque = |t: Type| -> Type {
                        Type::new(NominalT {
                            reason: lreason.dupe(),
                            nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                                nominal_id: lnom.nominal_id.clone(),
                                underlying_t: lnom.underlying_t.clone(),
                                lower_t: lnom.lower_t.clone(),
                                upper_t: Some(t),
                                nominal_type_args: lnom.nominal_type_args.dupe(),
                            })),
                        })
                    };
                    let members: Rc<[Type]> =
                        lts.iter().map(|t: &Type| make_opaque(t.dupe())).collect();
                    let union_of_opaques = union_rep::make(
                        None,
                        union_rep::UnionKind::UnknownKind,
                        make_opaque(lt1.dupe()),
                        make_opaque(lt2.dupe()),
                        members,
                    );
                    let union_t = Type::new(UnionT(lreason.dupe(), union_of_opaques));
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &union_t, u)
                }
            }
        }
        (TemplateLiteralT { quasis, types, .. }, UnionT(r, rep)) => {
            if let Some(strings) = template_literal_type::try_resolve_template_for_union(
                cx, env, trace, false, quasis, types,
            )? {
                return template_literal_type::subtype_template_strings_into_union(
                    cx, env, trace, use_op, l, u, strings,
                );
            }
            let Some(strings) = template_literal_type::try_resolve_template_for_union(
                cx, env, trace, true, quasis, types,
            )?
            else {
                return try_union_with_lit_update(cx, env, trace, use_op, l, r, rep);
            };
            let members_use_op = use_op.dupe();
            match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    try_union_with_lit_update(cx, env, trace, members_use_op, l, r, rep)
                }),
            ) {
                Err(FlowJsException::SpeculationSingletonError) => {
                    template_literal_type::subtype_template_strings_into_union(
                        cx, env, trace, use_op, l, u, strings,
                    )
                }
                result => result,
            }
        }
        // As in TypeScript (`structuredTypeRelatedToWorker`), a type parameter that is not a
        // subtype of any member of a union goes on to the rule for type parameters below: its bound
        // against the union as a whole.
        (GenericT(deref!(GenericTData { reason, bound, .. })), UnionT(r, rep)) => {
            let members_use_op = use_op.dupe();
            match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    speculation_kit::try_union(
                        cx,
                        env,
                        None,
                        trace,
                        members_use_op,
                        l.dupe(),
                        r.dupe(),
                        rep,
                    )
                }),
            ) {
                Err(FlowJsException::SpeculationSingletonError) => {
                    let t = FlowJs::reposition_reason(cx, env, Some(trace), reason, None, bound)?;
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t, u)
                }
                result => result,
            }
        }
        // An intersection that is not a subtype of any single member of a union may still be a
        // subtype of the union as a whole when one of its members is (for example `(A | B) & C <:
        // A | B`, such as a type parameter narrowed in the true branch of a conditional type
        // checked against its own union bound). Try the union members first, then fall back to the
        // intersection members against the union as a whole.
        (IntersectionT(_, irep), UnionT(r, urep)) => {
            match speculation_kit::try_singleton_custom_with_error(
                cx,
                env,
                Box::new(|cx, env| {
                    try_union_with_lit_update(cx, env, trace, use_op.dupe(), l, r, urep)
                }),
            )? {
                None => Ok(()),
                Some(err) => {
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx, env| {
                            speculation_kit::try_intersection(
                                cx,
                                env,
                                trace,
                                use_op.dupe(),
                                u.dupe(),
                                l.dupe(),
                                irep,
                            )
                        }),
                    ) {
                        Ok(()) => Ok(()),
                        Err(FlowJsException::SpeculationSingletonError) => {
                            flow_js_utils::add_output_with_env(cx, env, *err.0)
                        }
                        Err(other) => Err(other),
                    }
                }
            }
        }
        (_, UnionT(r, rep)) => {
            // Try the branches of the union in turn, with the goal of selecting the
            // correct branch. This process is reused for intersections as well. See
            // comments on try_union and try_intersection.
            try_union_with_lit_update(cx, env, trace, use_op, l, r, rep)
        }
        // object types: an intersection may satisfy an object UB without
        // any particular member of the intersection doing so completely.
        // Here we trap object UBs with more than one property, and
        // decompose them into singletons.
        //
        // This trap is skipped for exact objects, since intersections of inexact objects
        // can never satisfy exact objects, but it might cause spurious errors.
        //
        // Note: should be able to do this with a lookup rather than
        // slices, but that approach behaves in nonobvious ways. TODO why?
        (IntersectionT(_, _), DefT(r, deref!(ObjT(obj))))
            if cx.find_props(obj.props_tmap.dupe()).len() > 1
                && obj.flags.obj_kind != ObjKind::Exact =>
        {
            if cx.is_verbose() {
                eprintln!("trapped");
            }
            for (x, p) in cx.find_props(obj.props_tmap.dupe()).iter() {
                let pmap =
                    properties::PropertiesMap::from_btree_map(std::collections::BTreeMap::from([
                        (x.dupe(), p.clone()),
                    ]));
                let id = cx.generate_property_map(pmap);
                let new_obj = ObjType {
                    flags: obj.flags.clone(),
                    props_tmap: id,
                    proto_t: dummy_prototype(),
                    call_t: obj.call_t,
                    strictness_kind: obj.strictness_kind,
                    literal: obj.literal,
                };
                FlowJs::rec_flow_t_with_env(
                    cx, env,
                    trace,
                    use_op.dupe(),
                    l,
                    &Type::new(DefT(
                        r.dupe(),
                        DefT::new(ObjT(Rc::new(new_obj))),
                    )),
                )?;
            }
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &obj.proto_t)
        }

        // Mirror TypeScript's `structuredTypeRelatedToWorker` (`relater.go:3385, 3816, 3861`):
        // if no single branch of an intersection satisfies a structural object or interface
        // target on its own, normalize the intersection's apparent type (unwrapping generic/opaque
        // constraints and merging properties, indexers, and call/construct signatures across
        // members) and check that merged type against the target.
        (IntersectionT(r, rep), DefT(_, ud @ deref!(ObjT(_) | InstanceT(_))))
            if matches!(ud.deref(), ObjT(_))
                || matches!(
                    ud.deref(),
                    InstanceT(inst)
                        if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { .. })
                ) =>
        {
            match speculation_kit::try_singleton_custom_with_error(
                cx,
                env,
                Box::new(|cx, env| {
                    speculation_kit::try_intersection(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        u.dupe(),
                        l.dupe(),
                        rep,
                    )
                }),
            )? {
                None => Ok(()),
                Some(err) => {
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx, env| {
                            let Some(merged) = crate::intersection_kit::Normalizer::new(env, r)
                                .normalize_apparent_for_subtyping(cx, Some(trace), l, u)?
                            else {
                                return Err(FlowJsException::SpeculationSingletonError);
                            };
                            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &merged, u)
                        }),
                    ) {
                        Ok(()) => Ok(()),
                        Err(FlowJsException::SpeculationSingletonError) => {
                            flow_js_utils::add_output_with_env(cx, env, *err.0)
                        }
                        Err(other) => Err(other),
                    }
                }
            }
        }

        // (After the above preprocessing step, try the branches of the intersection
        // in turn, with the goal of selecting the correct branch. This process is
        // reused for unions as well. See comments on try_union and
        // try_intersection.)
        (IntersectionT(_, rep), _) => speculation_kit::try_intersection(
            cx, env,
            trace,
            use_op,
            u.dupe(),
            l.dupe(),
            rep,
        ),
        (NullProtoT(reason), _) => {
            let null = Type::new(DefT(reason.dupe(), DefT::new(NullT(NullSource::Normal))));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &null, u)
        }

        // Subtyping arm bodies live in template_literal_type; patterns and
        // guards stay here so dispatch order remains visible.
        (
            DefT(_, deref!(SingletonStrT { value, .. } | NumericStrKeyT(NumberLiteral(_, value)))),
            TemplateLiteralT { quasis, types, .. },
        ) => {
            template_literal_type::subtype_str_lit_into_template(
                Some(&mut |cx, env: &FlowJsEnv, trace, r, t| {
                    FlowJs::reached_concrete_types_for_inspection_with_env(
                        cx,
                        env,
                        Some(trace),
                        r,
                        t,
                    )
                }),
                cx,
                env,
                trace,
                use_op,
                l,
                u,
                value.as_str(),
                quasis,
                types,
            )
        }
        // TemplateLiteralT <: TemplateLiteralT: dispatch through the combined
        // helper, which folds once and tries (in order) pairwise / prefix-
        // extension / suffix-extension / wide-string. Falls through to
        // subtype_template_to_other when none apply.
        (
            TemplateLiteralT {
                reason: l_reason,
                from_annot: l_from_annot,
                quasis: lq,
                types: lt,
            },
            TemplateLiteralT {
                quasis: rq,
                types: rt,
                ..
            },
        ) => match template_literal_type::try_subtype_template_to_template(
            cx, env,
            trace,
            use_op.dupe(),
            l_reason,
            *l_from_annot,
            u,
            lq,
            lt,
            rq,
            rt,
        )? {
            template_literal_type::TlToTlResult::Handled => {
                // The template was checked against a matching template
                // annotation: keep its precision through generalization,
                // like a singleton checked against a matching literal.
                flow_js_utils::update_lit_type_from_annot(cx, env, l);
                Ok(())
            }
            template_literal_type::TlToTlResult::NotApplicable => {
                template_literal_type::subtype_template_to_other(
                    cx, env, trace, use_op, l_reason, u, lq, lt,
                )
            }
        },
        (
            TemplateLiteralT {
                reason,
                quasis,
                types,
                ..
            },
            _,
        ) => template_literal_type::subtype_template_to_other(
            cx, env, trace, use_op, reason, u, quasis, types,
        ),
        // StringMappingT<kind, arg> on the right: we get here when `arg` couldn't
        //    be eagerly reduced by `string_case_transform::resolve` (generic,
        //    `string`, unresolved tvar, EvalT for indexed/property access, OpenT,
        //    AnnotT, ...). We first try to concretize `arg`: if it reduces to a
        //    shape `resolve` can enumerate, re-resolve and re-flow against the
        //    eager result. This catches cases hidden behind generic substitution
        //    or sig-merge that weren't eagerly resolved at annotation time. If
        //    concretization yields nothing useful, fall back to the canonical-form
        //    check: the only way a string can satisfy `Kind<arg>` for opaque `arg`
        //    is to (a) already be in canonical form for `kind` and (b) flow to `arg`.
        (
            DefT(_, deref!(SingletonStrT { value, .. } | NumericStrKeyT(NumberLiteral(_, value)))),
            StringMappingT { reason, kind, arg },
        ) => {
            flow_js_utils::update_lit_type_from_annot(cx,env,  l);
            let arg_loc = reason.loc().dupe();
            let ts = FlowJs::possible_concrete_types_for_inspection_with_env(
                cx, env, Some(trace),
                type_util::reason_of_t(arg),
                arg,
            )?;
            let arg_concretized: Option<Type> = match ts.as_slice() {
                [] => None,
                [t] if Type::ptr_eq(t, arg) => None,
                _ => Some(type_util::union_of_ts(type_util::reason_of_t(arg).dupe(), ts, None)),
            };
            match arg_concretized {
                Some(arg_prime) => {
                    let resolved = string_case_transform::resolve(
                        Some(&|cx: &mut Context<'_>, r: &Reason, t: &Type| {
                            FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, Some(trace), r, t)
                        }),
                        cx,
                        *kind,
                        arg_loc,
                        arg_prime,
                    );
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &resolved)
                }
                None => {
                    if string_case_transform::is_canonical(*kind, value.as_str()) {
                        FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, arg)
                    } else {
                        flow_js_utils::add_output_with_env(
                            cx,env,
                            flow_js_utils::incompatible_types_error(
                                l,
                                u,
                                use_op,
                                Some(
                                    flow_typing_errors::intermediate_error_types::Explanation::ExplanationStringCasingMustBeCanonical {
                                        kind_name: FlowSmolStr::new_inline(
                                            string_case_transform::name_of_kind(*kind),
                                        ),
                                    },
                                ),
                            ),
                        )?;
                        Ok(())
                    }
                }
            }
        }
        // Two string mappings of the same kind: the strings the lower one produces are produced by
        //    the upper one when its argument covers the lower argument, as in TypeScript.
        (
            StringMappingT {
                kind: lower_kind,
                arg: lower_arg,
                ..
            },
            StringMappingT {
                kind: upper_kind,
                arg: upper_arg,
                ..
            },
        ) if lower_kind == upper_kind => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, lower_arg, upper_arg)
        }
        // StringMappingT on the left: every string the deferred form could produce
        //    is a string, so flow `string` outward. The post-inference `arg <: string`
        //    check on the original annotation guarantees this is safe.
        (StringMappingT { reason, .. }, _) => {
            let str_t = Type::new(DefT(
                reason.dupe(),
                DefT::new(StrGeneralT(Literal::AnyLiteral)),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &str_t, u)
        }

        // When do we consider a polymorphic type <X:U> T to be a subtype of another
        // polymorphic type <X:U'> T'? This is the subject of a long line of
        // research. A rule that works (Cardelli/Wegner) is: force U = U', and prove
        // that T is a subtype of T' for any X:U'. A more general rule that proves
        // that U' is a subtype of U instead of forcing U = U' is known to cause
        // undecidable subtyping (Pierce): the counterexamples are fairly
        // pathological, but can be reliably constructed by exploiting the "switch"
        // of bounds from U' to U (and back, with sufficient trickery), in ways that
        // are difficult to detect statically.
        //
        // However, these results are somewhat tricky to interpret in Flow, since we
        // are not proving stuff inductively: instead we are co-inductively assuming
        // what we want to prove, and checking consistency.
        //
        // Separately, none of these rules capture the logical interpretation of the
        // original subtyping question (interpreting subtyping as implication, and
        // polymorphism as universal quantification). What we really want to show is
        // that, for all X:U', there is some X:U such that T is a subtype of T'. But
        // we already deal with statements of this form when checking polymorphic
        // definitions! In particular, statements such as "there is some X:U...")
        // correspond to "create a type variable with that constraint and ...", and
        // statements such as "show that for all X:U" correspond to "introduce a
        // GenericT with bound U".
        //
        // Thus, all we need to do when checking that any type flows to a
        // polymorphic type is to follow the same principles used when checking that
        // a polymorphic definition has a polymorphic type. This has the pleasant
        // side effect that the type we're checking does not itself need to be a
        // polymorphic type at all! For example, we can let a non-generic method be
        // overridden with a generic method, as long as the non-generic signature
        // can be derived as a specialization of the generic signature.

        // some shortcuts
        (
            DefT(_, deref!(PolyT(deref!(PolyTData { id: id1, .. })))),
            DefT(_, deref!(PolyT(deref!(PolyTData { id: id2, .. })))),
        ) if id1 == id2 => {
            if cx.is_verbose() {
                eprintln!("PolyT ~> PolyT fast path");
            }
            Ok(())
        }
        (
            DefT(_, deref!(PolyT(deref!(PolyTData {
                tparams: params1,
                t_out: t1,
                ..
            })))),
            DefT(_, deref!(PolyT(deref!(PolyTData {
                tparams: params2,
                t_out: t2,
                ..
            })))),
        ) if params1.len() == params2.len() => {
            // A description of this subtyping rule can be found in "Decidable Bounded
            // Quantifcation" by G. Castagna B. Pierce.
            //
            //   G |- T1 <: S1   G, { X: S1 } |- S2 <: T2
            //   ------------------------------------------ (All-local)
            //   G |- forall X:S1 . S2 <: forall X:T1 . T2
            //
            // The code below implements this rule for the slightly more general case of
            // subtyping between two polymorphic types:
            //
            // forall a1:b1  , ... ai:bi  , ..., an:bn   . t
            // forall a1':b1', ... ai':bi', ..., an':bn' . t'
            //
            // 1st Premise
            // -----------
            // For each type parameter pair (ai:bi, ai':bi') we create the constraints:
            //
            // bi[ai, ..., a_(i-1)] <: bi'[ai'/ai, ..., a_(i-1)'/a_(i-1)]
            //
            // where ai is a GenericT. Instantiations of one TypeScript declaration skip this
            // premise.
            let (map1, generics) = flow_js_utils::mk_tparams(cx, params1);
            let map2 = params2.iter().zip(generics).fold(
                flow_data_structure_wrapper::ord_map::FlowOrdMap::new(),
                |mut map, (param, generic)| {
                    map.insert(param.name.dupe(), generic);
                    map
                },
            );
            let relate_bounds = !flow_js_utils::instantiations_of_one_ts_declaration(cx, l, u);
            for (param1, param2) in params1.iter().zip(params2.iter()) {
                if relate_bounds {
                    let bound1 = flow_typing_flow_common::type_subst::subst(
                        cx,
                        Some(use_op.dupe()),
                        true,
                        false,
                        flow_typing_flow_common::type_subst::Purpose::Normal,
                        &map1,
                        param1.bound.dupe(),
                    );
                    let bound2 = flow_typing_flow_common::type_subst::subst(
                        cx,
                        Some(use_op.dupe()),
                        true,
                        false,
                        flow_typing_flow_common::type_subst::Purpose::Normal,
                        &map2,
                        param2.bound.dupe(),
                    );
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &bound2, &bound1)?;
                }
                if param1.is_const != param2.is_const {
                    flow_js_utils::add_output_with_env(
                        cx,env,
                        ErrorMessage::ETypeParamConstIncompatibility(Box::new(
                            ETypeParamConstIncompatibilityData {
                                use_op: use_op.dupe(),
                                lower: NamedReferenceData {
                                    loc: param1.reason.loc().dupe(),
                                    name: param1.name.string_of_subst_name().dupe(),
                                },
                                upper: NamedReferenceData {
                                    loc: param2.reason.loc().dupe(),
                                    name: param2.name.string_of_subst_name().dupe(),
                                },
                            },
                        )),
                    )?;
                }
            }
            // 2nd Premise
            // -----------
            // We check t <: t' after substituting ai' for ai
            let t1_subst = flow_typing_flow_common::type_subst::subst(
                cx,
                Some(use_op.dupe()),
                true,
                false,
                flow_typing_flow_common::type_subst::Purpose::Normal,
                &map1,
                t1.dupe(),
            );
            let t2_subst = flow_typing_flow_common::type_subst::subst(
                cx,
                Some(use_op.dupe()),
                true,
                false,
                flow_typing_flow_common::type_subst::Purpose::Normal,
                &map2,
                t2.dupe(),
            );
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t1_subst, &t2_subst)?;
            Ok(())
        }
        // general case
        (_, DefT(_, deref!(PolyT(deref!(PolyTData { t_out: t, .. }))))) => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, t)
        }
        // TODO: ideally we'd do the same when lower bounds flow to a
        // this-abstracted class, but fixing the class is easier; might need to
        // revisit
        #[rustfmt::skip]
        (
            _,
            DefT(class_r, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                reason: inst_r, instance: i, is_this: this, subst_name: this_name,
            })))))),
        ) => {
            let reason = type_util::reason_of_t(l);
            let fixed = flow_js_utils::fix_this_instance(
                cx,
                reason.dupe(),
                inst_r.dupe(),
                i,
                *this,
                this_name.dupe(),
            );
            let class_t = Type::new(DefT(
                class_r.dupe(),
                DefT::new(ClassT(fixed)),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &class_t)
        }
        // This rule is hit when a polymorphic type appears outside a
        // type application expression - i.e. not followed by a type argument list
        // delimited by angle brackets.
        // We want to require full expressions in type positions like annotations,
        // but allow use of polymorphically-typed values - for example, in class
        // extends clauses and at function call sites - without explicit type
        // arguments, since typically they're easily inferred from context.
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            _,
        ) => {
            let reason_op = type_util::reason_of_t(u);
            let ids = Vec1::try_from_vec(ids.to_vec()).unwrap();
            // Like a type application that keeps expanding, a check of a generic value that
            // recurs through the value's own type is assumed to hold after the limit. A
            // `Thenable<number>` checked against `Promise<number>` checks its generic `then`,
            // whose return type is a `Thenable` checked against a `Promise` again.
            let Some(env) = &env.push_polymorphic_lower_unless_loop(
                cx.type_expansion_recursion_limit(),
                tparams_loc,
            ) else {
                return Ok(());
            };
            let (t_, _) = if env.in_implicit_instantiation() {
                let targs =
                    implicit_instantiation::kit::polymorphic_lower_targs(cx, env, Some(trace), l, &ids, u)?
                        .into_iter()
                        .map(|t| (t, None))
                        .collect();
                FlowJs::instantiate_poly_with_targs_with_env(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason_op,
                    reason_tapp,
                    None,
                    (tparams_loc.dupe(), ids, t.dupe()),
                    targs,
                )?
            } else {
                let check = ImplicitInstantiationCheck {
                    lhs: l.dupe(),
                    poly_t: (tparams_loc.dupe(), ids, t.dupe(), *strictness_kind),
                    operation: (
                        use_op.dupe(),
                        reason_op.dupe(),
                        Operation::SubtypeLowerPoly(u.dupe()),
                    ),
                };
                implicit_instantiation::kit::run_call(
                    cx,
                    env,
                    &check,
                    &hint_unavailable(),
                    trace,
                    use_op.dupe(),
                    reason_op,
                    reason_tapp,
                )?
            };
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t_, u)
        }
        // when a this-abstracted class flows to upper bounds, fix the class
        #[rustfmt::skip]
        (
            DefT(class_r, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                reason: inst_r, instance: i, is_this: this, subst_name: this_name,
            })))))),
            _,
        ) => {
            let reason = type_util::reason_of_t(u);
            let fixed = flow_js_utils::fix_this_instance(
                cx,
                reason.dupe(),
                inst_r.dupe(),
                i,
                *this,
                this_name.dupe(),
            );
            let class_t = Type::new(DefT(
                class_r.dupe(),
                DefT::new(ClassT(fixed)),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &class_t, u)
        }

        // ****************************
        // React Abstract Components
        // ****************************
        //
        // In all of these cases, we check:
        //  1. configu <: configl
        //  2. default_propsl = default_propsu
        //  3. instancel <: instanceu
        //  4. rendersl <: rendersu
        //
        //  2. is necessary because we allow the default props of a component to be read and
        //  written.
        //
        //  1. Is necessary because we need to ensure that any config object that is passed to u
        //  is compatible with the config of l. This also is sufficient; unification is not required.
        //  We can think of AbstractComponents as some sort of callable that accepts a config object.
        //  The only place that the config object type would appear is in the callable signature, which
        //  is contravariant.
        //
        //  In reality, a component is turned into an element via createElement, which accepts a
        //  component and a config object. From there, it creates an object that will become the
        //  props of a component by combining the config object with the component's default props.
        //  This process creates a new fresh unaliased props object, which is passed to the component.
        //
        //  3. Is necessary because we need to ensure the ref passed in is compatible with the instance
        //  type of the component. React will assign ref.current to the instance of the component, so we
        //  need to ensure that the type we assign is compatible with the type ref.current.
        //
        //  4. Is necessary because we need to ensure the element returned from the render function is
        //  compatible with any places that the component can be rendered. This is often used by
        //  components that only accept specific components as children.
        //

        // Class component ~> AbstractComponent
        #[rustfmt::skip]
        (
            DefT(reasonl, deref!(ClassT(this))),
            DefT(_, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                config, renders, component_kind: ComponentKind::Structural,
            })))),
        ) => {
            // Contravariant config check
            FlowJs::react_get_config(
                cx, env,
                trace,
                l,
                use_op.dupe(),
                reasonl,
                &Cont::Lower(
                    VirtualUseOp::frame(
                        VirtualFrameUseOp::ReactGetConfig {
                            polarity: Polarity::Negative,
                        },
                        use_op.dupe(),
                    ),
                    config.dupe(),
                ),
            )?;
            // check rendersl <: rendersu
            let use_op = type_util::strip_top_branch_locs(use_op);
            FlowJs::react_subtype_class_component_render(
                cx, env, trace, use_op, this, reasonl, renders,
            )?;
            Ok(())
        }
        // Function Component ~> AbstractComponent
        #[rustfmt::skip]
        (
            DefT(reasonl, deref!(FunT(_, ft))),
            DefT(_, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                config, renders, component_kind: ComponentKind::Structural,
            })))),
        ) => {
            // Function components will not always have an annotation, so the config may
            // never resolve. To determine config compatibility, we instead
            // call createElement on the function with the given component to determine
            // the compatibility.
            //
            // We use ConfigCheck instead of CreateElement because:
            //  1. We can't perform the key check. If config is mixed, which can happen in
            //  polymorphic HOCs then the [string]: mixed indexer causes spurious errors.
            //  2. We check the ref here, so we don't need to check it in the config as well.
            FlowJs::react_kit_with_env(
                cx,
                env,
                Some(trace),
                &use_op,
                reasonl,
                l,
                &react::Tool::ConfigCheck {
                    props: config.dupe(),
                },
            )?;
            // check rendered elements are covariant
            let use_op = type_util::strip_top_branch_locs(use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &ft.return_t, renders)
        }

        // A callable component's props and render output must use the same
        // instantiation of its call signature.
        (
            DefT(reasonl, lower_def),
            DefT(
                _,
                deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                    component_kind: ComponentKind::Structural,
                    ..
                }))),
            ),
        ) if let Some(id) = lower_def.callable_object_signature() => {
            let call = cx.find_call(id);
            let call = type_util::mod_reason_of_t(&|_| reasonl.dupe(), &call);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &call, u)
        }
        // AbstractComponent ~> AbstractComponent
        #[rustfmt::skip]
        (
            DefT(reasonl, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                config: configl,
                renders: rendersl,
                component_kind,
            })))),
            DefT(_, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                config: configu,
                renders: rendersu,
                component_kind: ComponentKind::Structural,
            })))),
        ) => {
            let config_use_op = UseOp::frame(VirtualFrameUseOp::ReactConfigCheck, use_op.dupe());
            FlowJs::rec_flow_t_with_env(cx, env, trace, config_use_op, configu, configl)?;
            let rendersl = match component_kind {
                ComponentKind::Nominal(renders_id, renders_name, _) => {
                    let reason = reasonl.dupe().replace_desc(None);
                    Type::new(DefT(
                        reason,
                        DefT::new(RendersT(
                            Rc::new(CanonicalRendersForm::NominalRenders {
                                renders_id: renders_id.dupe(),
                                renders_name: renders_name.dupe(),
                                renders_super: rendersl.dupe(),
                            }),
                            Some(flow_typing_type::type_::ReactElementOrigin(Some(
                                renders_name.dupe(),
                            ))),
                        )),
                    ))
                }
                ComponentKind::Structural => rendersl.dupe(),
            };
            let use_op = if matches!(component_kind, ComponentKind::Structural) {
                type_util::strip_top_branch_locs(use_op)
            } else {
                use_op
            };
            let use_op = UseOp::frame(VirtualFrameUseOp::RendersCompatibility(None), use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &rendersl, rendersu)
        }
        #[rustfmt::skip]
        (
            DefT(_, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                component_kind: ComponentKind::Nominal(idl, name_l, _),
                config: configl,
                renders: rendersl,
                ..
            })))),
            DefT(_, deref!(ReactAbstractComponentT(deref!(ReactAbstractComponentTData {
                component_kind: ComponentKind::Nominal(idu, name_u, _),
                config: configu,
                renders: rendersu,
                ..
            })))),
        ) if idl == idu || type_util::nominal_id_have_same_logical_module(
            &cx.file_options(),
            cx.projects_options(),
            (idl, Some(name_l.as_str())),
            (idu, Some(name_u.as_str())),
        ) => {
            let config_use_op = UseOp::frame(VirtualFrameUseOp::ReactConfigCheck, use_op.dupe());
            FlowJs::rec_flow_t_with_env(cx, env, trace, config_use_op, configu, configl)?;
            let use_op = UseOp::frame(VirtualFrameUseOp::RendersCompatibility(None), use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, rendersl, rendersu)
        }
        (DefT(reasonl, deref!(RendersT(r1, elem_l))), DefT(reasonu, deref!(RendersT(r2, elem_u)))) => {
            renders_kit::rec_renders_to_renders(
                cx,
                env,
                trace,
                use_op,
                (reasonl, r1, elem_l.as_ref()),
                (reasonu, r2, elem_u.as_ref()),
            )
        }
        (_, DefT(renders_r, deref!(RendersT(upper_renders, elem_u)))) => {
            renders_kit::non_renders_to_renders(
                cx,
                env,
                trace,
                use_op,
                l,
                renders_r,
                upper_renders,
                elem_u.as_ref(),
            )
        }
        // Exiting the renders world
        #[rustfmt::skip]
        (
            DefT(r, deref!(RendersT(deref!(
                CanonicalRendersForm::IntrinsicRenders(_) | CanonicalRendersForm::NominalRenders { .. }
            ), _))),
            _,
        ) => {
            let mixed_element = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                None,
                r,
                None,
                intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactMixedElementType,
            )?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &mixed_element, u)
        }
        #[rustfmt::skip]
        (
            DefT(r, deref!(RendersT(deref!(CanonicalRendersForm::StructuralRenders {
                renders_structural_type: t, ..
            }), _))),
            _,
        ) => {
            FlowJs::exit_renders_with_env(cx, env, trace, r, t, &use_op, u)
        }
        (DefT(r, deref!(RendersT(deref!(CanonicalRendersForm::DefaultRenders), _))), _) => {
            let node = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                Some(trace),
                r,
                None,
                intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactNodeType,
            )?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &node, u)
        }

        // ***********************************************
        // * function types deconstruct into their parts *
        // ***********************************************

        // FunT ~> FunT
        (DefT(lreason, deref!(FunT(_, ft1))), DefT(ureason, deref!(FunT(_, ft2)))) => {
            funt_to_funt_check(
                cx, env,
                trace,
                use_op,
                l,
                u,
                lreason,
                ft1,
                ureason,
                ft2,
                &|cx, use_op| {
                    funt_to_funt_check_this_contravariant(
                        cx, env, trace, l, u, lreason, ft1, ureason, ft2, use_op,
                    )
                },
                // As in TypeScript, the params of a method signature are checked
                // bivariantly, however its function type is reached.
                &|cx, use_op| match ft2.this_t.1 {
                    ThisStatus::ThisMethod
                    | ThisStatus::ThisMethodWithExplicitThis
                    | ThisStatus::ThisUnboundMethod
                        if ft1.strictness_kind.join(ft2.strictness_kind).is_typescript_loose() =>
                    {
                        funt_to_funt_check_params_bivariant(
                            cx, env, trace, l, u, lreason, ureason, ft1, ft2, use_op,
                        )
                    }
                    _ => funt_to_funt_check_params_contravariant(
                        cx, env, trace, ureason, ft1, ft2, use_op,
                    ),
                },
            )
        }

        // unwrap namespace type into object type, drop all information about types in the namespace
        (NamespaceT(ns), _) => FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &ns.values_type, u),
        (_, NamespaceT(ns)) => FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &ns.values_type),

        // ObjT -> ObjT
        (DefT(lreason, deref!(ObjT(l_obj))), DefT(ureason, deref!(ObjT(u_obj)))) => {
            let u_deft = u;
            type_inference_hooks_js::dispatch_obj_to_obj_hook(l, u_deft);
            let print_fast_path = cx.is_verbose();
            if l_obj.props_tmap == u_obj.props_tmap
                && l_obj.call_t == u_obj.call_t
                && l_obj.flags.obj_kind == u_obj.flags.obj_kind
            {
                if print_fast_path {
                    eprintln!("ObjT ~> ObjT fast path: yes");
                }
            } else {
                if print_fast_path {
                    eprintln!("ObjT ~> ObjT fast path: no");
                }
                flow_obj_to_obj(cx, env, trace, use_op, (l, u), lreason, l_obj, ureason, u_obj)?;
            }
            Ok(())
        }
        (DefT(_, deref!(ObjT(_))), NullProtoT(_)) => {
            Ok(())
        }
        // InstanceT -> ObjT
        (DefT(lreason, deref!(InstanceT(inst))), DefT(ureason, deref!(ObjT(obj))))
            if matches!(
                    inst.inst.inst_kind,
                    InstanceKind::ClassKind | InstanceKind::InterfaceKind { .. }
                )
                && obj.flags.obj_kind == ObjKind::Exact
                && !inst
                    .inst
                    .strictness_kind
                    .join(obj.strictness_kind)
                    .is_typescript_loose() =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EIncompatibleWithExact(
                    (
                        flow_js_utils::type_reference_with_reason_for_error(l, lreason.dupe()),
                        flow_js_utils::type_reference_with_reason_for_error(u, ureason.dupe()),
                    ),
                    use_op,
                    intermediate_error_types::ExactnessErrorKind::UnexpectedInexact,
                ),
            )?;
            Ok(())
        }
        (DefT(lreason, deref!(InstanceT(inst_t))), DefT(ureason, deref!(ObjT(u_obj)))) => {
            let super_ = &inst_t.super_;
            let inst = &inst_t.inst;
            let lown = inst.own_props.dupe();
            let lproto = inst.proto_props.dupe();
            let lcall = inst.inst_call_t;
            let inst_kind = &inst.inst_kind;
            let uflds = u_obj.props_tmap.dupe();
            let uproto = &u_obj.proto_t;
            let ucall = u_obj.call_t;
            let strictness_kind = inst.strictness_kind.join(u_obj.strictness_kind);

            let suppress_class_to_object_error = strictness_kind.is_typescript_loose()
                && match inst_kind {
                    InstanceKind::ClassKind | InstanceKind::InterfaceKind { .. } => true,
                    InstanceKind::RecordKind { .. } => false,
                };
            if !suppress_class_to_object_error {
                let error_kind = match inst_kind {
                    InstanceKind::ClassKind | InstanceKind::InterfaceKind { .. } => {
                        intermediate_error_types::ClassKind::Class
                    }
                    InstanceKind::RecordKind { .. } => intermediate_error_types::ClassKind::Record,
                };
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EClassToObject(Box::new(EClassToObjectData {
                        lower: flow_js_utils::type_reference_with_reason_for_error(
                            l,
                            lreason.dupe(),
                        ),
                        upper: flow_js_utils::type_reference_with_reason_for_error(
                            u,
                            ureason.dupe(),
                        ),
                        use_op: use_op.dupe(),
                        kind: error_kind,
                    })),
                )?;
            }
            let own_props = cx.find_props(lown.dupe());
            let proto_props = cx.find_props(lproto.dupe());
            let mut lflds_map = own_props.clone();
            for (k, v) in proto_props.iter() {
                if !lflds_map.contains_key(k) {
                    lflds_map.insert(k.dupe(), v.clone());
                }
            }
            if let Some(ucall) = ucall {
                let prop_name = Some(Name::new("$call"));
                match lcall {
                    Some(lcall) => {
                        FlowJs::rec_flow_t_with_env(
                            cx, env,
                            trace,
                            use_op.dupe(),
                            &cx.find_call(lcall),
                            &cx.find_call(ucall),
                        )?;
                    }
                    None => {
                        let error_message = ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                            EPropNotFoundInSubtypingData {
                                lower: flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    lreason.dupe(),
                                ),
                                upper: flow_js_utils::type_reference_with_reason_for_error(
                                    u,
                                    ureason.dupe(),
                                ),
                                prop_name,
                                use_op: use_op.dupe(),
                                suggestion: None,
                            },
                        ));
                        flow_js_utils::add_output_with_env(cx,env, error_message)?;
                    }
                }
            }
            let mut missing_props = vec![];
            let errs = {
                let mut acc: Vec<_> = vec![];
                for (name, up) in cx.find_props(uflds.dupe()).iter() {
                    let propref = type_util::mk_named_prop(
                        ureason
                            .dupe()
                            .replace_desc(None),
                        false,
                        name.dupe(),
                    );
                    match lflds_map.get(name) {
                        Some(lp) => {
                            let prop_use_op = VirtualUseOp::frame(
                                VirtualFrameUseOp::PropertyCompatibility(Box::new(
                                    PropertyCompatibilityData {
                                        prop: Some(name.dupe()),
                                        lower: lreason.dupe(),
                                        upper: ureason.dupe(),
                                        lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                                        upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                                        lower_prop_loc: None,
                                    },
                                )),
                                use_op.dupe(),
                            );
                            let bivariant_handled = if strictness_kind.is_typescript_loose() {
                                try_property_method_bivariant(
                                    cx,
                                    env,
                                    trace,
                                    prop_use_op.dupe(),
                                    lp,
                                    up,
                                )?
                            } else {
                                false
                            };
                            if !bivariant_handled {
                                let lower_prop_type = property_type_for_subtyping(
                                    lp,
                                    strictness_kind,
                                );
                                let upper_prop_type = property::property_type(up);
                                let new_errs = rec_flow_p_inner(
                                    cx, env,
                                    Some(trace),
                                    prop_use_op,
                                    None,
                                    Some((l, u)),
                                    strictness_kind,
                                    true,
                                    &propref,
                                    &lower_prop_type,
                                    &upper_prop_type,
                                )?;
                                acc.extend(new_errs);
                            }
                        }
                        None => {
                            let optional = property::is_optional(up);
                            if !optional && strictness_kind.is_typescript_loose() {
                                missing_props.push((propref.clone(), up.dupe()));
                                continue;
                            }
                            let lookup_kind = if optional {
                                LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
                                    None, None,
                                )))
                            } else {
                                LookupKind::Strict(l.dupe())
                            };
                            FlowJs::lookup_repositioned_with_env(
                                cx, env,
                                trace,
                                lreason,
                                super_,
                                &LookupData {
                                    reason: ureason.dupe(),
                                    lookup_kind: Box::new(lookup_kind),
                                    indexer_fallback: None,
                                    try_ts_on_failure: vec![].into(),
                                    propref: Box::new(propref.clone()),
                                    lookup_action: Box::new(
                                        LookupAction::LookupPropsForSubtyping(Box::new(
                                            LookupPropsForSubtypingData {
                                                use_op: use_op.dupe(),
                                                props: Rc::from([(propref.clone(), up.dupe())]),
                                                strictness_kind,
                                                lower: l.dupe(),
                                                upper: u.dupe(),
                                            },
                                        )),
                                    ),
                                    method_accessible: false,
                                    ids: Some([lown.dupe(), lproto.dupe()].into_iter().collect()),
                                    chain: [ChainLink::of_instance(inst)].into_iter().collect(),
                                    ignore_dicts: false,
                                    strictness_kind,
                                },
                            )?;
                        }
                    }
                }
                acc
            };
            if let Some((first_propref, _)) = missing_props.first() {
                let propref = first_propref.clone();
                FlowJs::lookup_repositioned_with_env(
                    cx, env,
                    trace,
                    lreason,
                    super_,
                    &LookupData {
                        reason: ureason.dupe(),
                        lookup_kind: Box::new(LookupKind::Strict(l.dupe())),
                        indexer_fallback: None,
                        try_ts_on_failure: vec![].into(),
                        propref: Box::new(propref),
                        lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(
                            Box::new(LookupPropsForSubtypingData {
                                use_op: use_op.dupe(),
                                props: missing_props.into(),
                                strictness_kind,
                                lower: l.dupe(),
                                upper: u.dupe(),
                            }),
                        )),
                        method_accessible: false,
                        ids: Some([lown.dupe(), lproto.dupe()].into_iter().collect()),
                        chain: [ChainLink::of_instance(inst)].into_iter().collect(),
                        ignore_dicts: false,
                        strictness_kind,
                    },
                )?;
            }
            add_output_prop_polarity_mismatch(
                cx, env,
                use_op.dupe(),
                PropPolarityMismatchObject::Type(l),
                PropPolarityMismatchObject::Type(u),
                errs,
                strictness_kind,
            )?;
            // As for an object lower bound, the call signature is all that
            // `Function.prototype` asks of the instance.
            if matches!(uproto.deref(), FunProtoT(_)) {
                return Ok(());
            }
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, uproto)
        }
        // If passing in an object literal where a record is expected,
        // provide an additional explanation.
        (DefT(_, deref!(ObjT(l_obj))), DefT(_, deref!(InstanceT(inst))))
            if l_obj.literal.is_expression()
                && matches!(inst.inst.inst_kind, InstanceKind::RecordKind { .. })
                && let Some(record_name) = &inst.inst.class_name =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                flow_js_utils::incompatible_types_error(
                    l,
                    u,
                    use_op,
                    Some(
                        intermediate_error_types::Explanation::ExplanationObjectLiteralNeedsRecordSyntax {
                            record_name: record_name.dupe(),
                            obj_loc: type_util::ref_loc_of_t(l).dupe(),
                        },
                    ),
                ),
            )
        }

        // For some object `x` and constructor `C`, if `x instanceof C`, then the
        // object is a subtype. `check_extends` walks the proto chain of the
        // object, in case it includes a nominal type.
        (DefT(_, ld @ deref!(ObjT(_) | ClassT(_))), DefT(_, deref!(InstanceT(inst))))
            if matches!(ld.deref(), ObjT(_))
                || matches!(inst.inst.inst_kind, InstanceKind::ClassKind) =>
        {
            FlowJs::check_extends_with_env(cx, env, trace, &use_op, l, l, u)
        }

        // ****************************************
        // You can cast an object to a function
        // ****************************************
        (DefT(reason, deref!(ObjT(_) | InstanceT(_))), DefT(reason_op, deref!(FunT(_, _)))) => {
            let fun_t = match l.deref() {
                DefT(_, deref!(ObjT(deref!(ObjType { call_t: Some(call_t), .. })))) => {
                    cx.find_call(*call_t)
                }
                DefT(_, deref!(InstanceT(inst)))
                    if let Some(call_t) = &inst.inst.inst_call_t =>
                {
                    cx.find_call(*call_t)
                }
                _ => {
                    let error_message =
                        flow_js_utils::incompatible_types_error(l, u, use_op.dupe(), None);
                    flow_js_utils::add_output_with_env(cx,env, error_message)?;
                    any_t::error(reason_op.dupe())
                }
            };
            let use_op = VirtualUseOp::frame(VirtualFrameUseOp::PropertyCompatibility(Box::new(
                    PropertyCompatibilityData {
                        prop: Some(Name::new("$call")),
                        lower: reason.dupe(),
                        upper: reason_op.dupe(),
                        lower_t: flow_js_utils::type_or_type_desc_for_error(l),
                        upper_t: flow_js_utils::type_or_type_desc_for_error(u),
                        lower_prop_loc: None,
                    },
                )), use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &fun_t, u)
        }

        // ********************************************
        // array types deconstruct into their parts
        // ********************************************
        #[rustfmt::skip]
        (
            DefT(r1, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t: t1, tuple_view: tv1, strictness_kind: strictness_kind1, fresh: lit1, ..
            })))))),
            DefT(r2, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t: t2, tuple_view: tv2, strictness_kind: strictness_kind2, ..
            })))))),
        ) => {
            let elements1 = tv1
                .as_ref()
                .map(|tv| tv.elements.as_ref())
                .unwrap_or(&[]);
            let ts2 = tv2
                .as_ref()
                .map(|tv| type_util::tuple_ts_of_elements(&tv.elements))
                .unwrap_or_default();
            array_flow(
                cx,
                env,
                trace,
                use_op,
                *lit1,
                strictness_kind1.join(*strictness_kind2),
                r1,
                r2,
                l,
                u,
                elements1,
                tv1.as_ref().is_some_and(|tv| tv.inexact),
                tv1.as_ref().and_then(|tv| tv.rest.as_ref()),
                t1,
                &ts2,
                tv2.as_ref().and_then(|tv| tv.rest.as_ref()),
                t2,
            )
        }
        // Tuples can flow to tuples with the same arity
        #[rustfmt::skip]
        (
            DefT(r1, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                elements: elements1, arity: lower_arity, inexact: lower_inexact,
                rest: rest1, strictness_kind: strictness_kind1, literal: fresh, ..
            })))))),
            DefT(r2, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                elements: elements2, arity: upper_arity, inexact: upper_inexact, rest: rest2,
                strictness_kind: strictness_kind2, ..
            })))))),
        ) => {
            let strictness_kind = strictness_kind1.join(*strictness_kind2);
            let (num_req1, num_total1) = *lower_arity;
            let (num_req2, num_total2) = *upper_arity;
            // A tuple with a rest element has no maximum length, like an inexact tuple.
            let lower_open = *lower_inexact || rest1.is_some();
            let upper_open = *upper_inexact || rest2.is_some();
            if !((*upper_inexact || !lower_inexact)
                && (upper_open || !lower_open)
                && num_req1 >= num_req2
                && (num_total1 <= num_total2 || upper_open))
            {
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::ETupleArityMismatch(Box::new(ETupleArityMismatchData {
                        use_op: use_op.dupe(),
                        lower: flow_js_utils::type_reference_with_reason_for_error(l, r1.dupe()),
                        lower_arity: *lower_arity,
                        lower_inexact: *lower_inexact,
                        lower_rest: rest1.is_some(),
                        upper: flow_js_utils::type_reference_with_reason_for_error(u, r2.dupe()),
                        upper_arity: *upper_arity,
                        upper_inexact: *upper_inexact,
                        upper_rest: rest2.is_some(),
                        unify: false,
                    })),
                )?;
            } else {
                let mut n: i32 = 0;
                let compat = TupleElementCompat {
                    lower: (l, r1),
                    upper: (u, r2),
                    use_op: &use_op,
                    literal: fresh.is_literal(),
                    strictness_kind,
                };
                let mut i1 = elements1.iter();
                let mut i2 = elements2.iter();
                loop {
                    let e1 = i1.next();
                    let e2 = i2.next();
                    match (e1, e2) {
                        (None, None) => break,
                        (
                            Some(TupleElement {
                                reason: r1_elem,
                                t: t1,
                                polarity: p1,
                                optional: optional1,
                                ..
                            }),
                            Some(TupleElement {
                                t: t2,
                                polarity: p2,
                                optional: optional2,
                                ..
                            }),
                        ) => {
                            compat.check(
                                cx,
                                env,
                                trace,
                                n,
                                Some(r1_elem.loc().dupe()),
                                (t1, *p1, *optional1),
                                (t2, *p2, *optional2),
                                false,
                            )?;
                            n += 1;
                        }
                        // The lower rest element supplies the remaining optional elements.
                        (
                            None,
                            Some(TupleElement {
                                t: t2,
                                polarity: p2,
                                ..
                            }),
                        ) if let Some(TupleElement { t: t1, polarity: p1, .. }) = rest1 => {
                            compat.check(
                                cx,
                                env,
                                trace,
                                n,
                                None,
                                (t1, *p1, false),
                                (t2, *p2, false),
                                false,
                            )?;
                            n += 1;
                        }
                        (
                            None,
                            Some(TupleElement {
                                t: t2,
                                polarity: p2,
                                optional: optional2,
                                ..
                            }),
                        ) => {
                            let p1 = Polarity::Neutral;
                            let t1 = void::make_with_source(
                                r1.clone().replace_desc_new(None),
                                flow_typing_type::type_::VoidSource::TupleOutOfBoundsAccess(n),
                            );
                            compat.check(cx, env, trace, n, None, (&t1, p1, false), (t2, *p2, *optional2), true)?;
                            n += 1;
                        }
                        // The remaining lower elements go to the upper rest element.
                        (
                            Some(TupleElement {
                                reason: r1_elem,
                                t: t1,
                                polarity: p1,
                                optional: optional1,
                                ..
                            }),
                            None,
                        ) if let Some(TupleElement { t: t2, polarity: p2, .. }) = rest2 => {
                            compat.check(
                                cx,
                                env,
                                trace,
                                n,
                                Some(r1_elem.loc().dupe()),
                                (t1, *p1, *optional1),
                                (t2, *p2, false),
                                false,
                            )?;
                            n += 1;
                        }
                        _ => {}
                    }
                }
                if let (
                    Some(TupleElement { t: t1, polarity: p1, .. }),
                    Some(TupleElement { t: t2, polarity: p2, .. }),
                ) = (rest1, rest2)
                {
                    compat.check(
                        cx,
                        env,
                        trace,
                        n,
                        None,
                        (t1, *p1, false),
                        (t2, *p2, false),
                        false,
                    )?;
                }
            }
            Ok(())
        }

        // TypeScript treats mutable arrays covariantly, including tuples used as arrays.
        #[rustfmt::skip]
        (
            DefT(r1, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                elem_t: t1, elements, inexact, rest, strictness_kind: strictness_kind1, literal, ..
            })))))),
            DefT(r2, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t: t2, strictness_kind: strictness_kind2, ..
            })))))),
        ) if strictness_kind1
                    .join(*strictness_kind2)
                    .is_typescript_loose() =>
        {
            let lower_t = flow_js_utils::type_or_type_desc_for_error(l);
            let upper_t = flow_js_utils::type_or_type_desc_for_error(u);
            let mk_use_op = |elem_loc: Option<ALoc>| {
                array_elem_compat_use_op(
                    r1,
                    r2,
                    lower_t.clone(),
                    upper_t.clone(),
                    elem_loc,
                    use_op.dupe(),
                )
            };
            flow_array_elems_to_elem_t(
                cx,
                env,
                trace,
                &mk_use_op,
                r1.loc(),
                literal.is_literal(),
                elements,
                *inexact,
                rest.as_ref(),
                t1,
                t2,
            )
        }

        // Arrays with known elements can flow to tuples
        #[rustfmt::skip]
        (
            DefT(r1, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t: t1, tuple_view, react_dro, literal, fresh, ..
            })))))),
            DefT(r2, deref!(ArrT(deref!(TupleAT(deref!(TupleATData { strictness_kind, .. })))))),
        ) => {
            match tuple_view {
                None => {
                    flow_js_utils::add_output_with_env(
                        cx,env,
                        ErrorMessage::ENonLitArrayToTuple(
                            (
                                flow_js_utils::type_reference_with_reason_for_error(l, r1.dupe()),
                                flow_js_utils::type_reference_with_reason_for_error(u, r2.dupe()),
                            ),
                            use_op,
                        ),
                    )?;
                }
                Some(tv) => {
                    let tuple_t = Type::new(DefT(
                        r1.dupe(),
                        DefT::new(ArrT(Rc::new(TupleAT(Box::new(
                            TupleATData {
                                elem_t: t1.dupe(),
                                elements: tv.elements.dupe(),
                                arity: tv.arity,
                                inexact: tv.inexact,
                                rest: tv.rest.dupe(),
                                react_dro: react_dro.clone(),
                                strictness_kind: *strictness_kind,
                                literal: *literal,
                                fresh: *fresh,
                            },
                        ))))),
                    ));
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &tuple_t, u)?;
                }
            }
            Ok(())
        }

        // Read only arrays are the super type of all tuples and arrays
        #[rustfmt::skip]
        (
            DefT(r1, deref!(ArrT(arr1))),
            DefT(r2, deref!(ArrT(deref!(ROArrayAT(deref!(ROArrayATData { elem_t: t2, .. })))))),
        ) => {
            let lower_t = flow_js_utils::type_or_type_desc_for_error(l);
            let upper_t = flow_js_utils::type_or_type_desc_for_error(u);
            let mk_use_op = |elem_loc: Option<ALoc>| {
                array_elem_compat_use_op(
                    r1,
                    r2,
                    lower_t.clone(),
                    upper_t.clone(),
                    elem_loc,
                    use_op.dupe(),
                )
            };
            match arr1.deref() {
                ArrayAT(deref!(ArrayATData {
                    elem_t,
                    tuple_view: Some(tv),
                    fresh: true,
                    ..
                })) => flow_array_elems_to_elem_t(
                    cx,
                    env,
                    trace,
                    &mk_use_op,
                    r1.loc(),
                    true,
                    &tv.elements,
                    tv.inexact,
                    tv.rest.as_ref(),
                    elem_t,
                    t2,
                ),
                TupleAT(deref!(TupleATData {
                    elem_t,
                    elements,
                    inexact,
                    rest,
                    literal,
                    ..
                })) if literal.is_literal() => flow_array_elems_to_elem_t(
                    cx,
                    env,
                    trace,
                    &mk_use_op,
                    r1.loc(),
                    true,
                    elements,
                    *inexact,
                    rest.as_ref(),
                    elem_t,
                    t2,
                ),
                ArrayAT(deref!(ArrayATData { elem_t, .. }))
                | TupleAT(deref!(TupleATData { elem_t, .. }))
                | ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                    FlowJs::rec_flow_t_with_env(cx, env, trace, mk_use_op(None), elem_t, t2)
                }
            }
        }
        (
            DefT(_, deref!(InstanceT(_))),
            DefT(r2, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData { elem_t, .. })))))),
        ) => {
            let arrt = FlowJs::get_builtin_typeapp_with_env(cx, env, r2, None, "Array", vec![elem_t.dupe()]);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &arrt)
        }
        (
            DefT(_, deref!(InstanceT(_))),
            DefT(r2, deref!(ArrT(deref!(ROArrayAT(deref!(ROArrayATData { elem_t: elemt, .. })))))),
        ) => {
            let arrt = FlowJs::get_builtin_typeapp_with_env(
                cx,
                env,
                r2,
                None,
                "ReadonlyArray",
                vec![elemt.dupe()],
            );
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &arrt)
        }
        // An instance of the builtin `Array` (`ReadonlyArray`) class is the array type `T[]`
        // (`readonly T[]`), so an array is checked against it as one.
        #[rustfmt::skip]
        (
            DefT(_, deref!(ArrT(_))),
            DefT(r2, deref!(InstanceT(inst))),
        ) if let [(_, _, elem_t, _)] = &*inst.inst.type_args
                && flow_js_utils::is_builtin_class_id("Array", inst.inst.class_id.dupe(), cx) =>
        {
            let arrt = Type::new(DefT(
                r2.dupe().update_desc_new(|desc| desc),
                DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                    react_dro: inst.inst.inst_react_dro.clone(),
                    elem_t: elem_t.dupe(),
                    tuple_view: None,
                    strictness_kind: inst.inst.strictness_kind,
                    literal: ArrLiteral::NonLiteral,
                    fresh: false,
                }))))),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &arrt)
        }
        #[rustfmt::skip]
        (
            DefT(_, deref!(ArrT(_))),
            DefT(r2, deref!(InstanceT(inst))),
        ) if let [(_, _, elem_t, _)] = &*inst.inst.type_args
                && flow_js_utils::is_builtin_class_id("ReadonlyArray", inst.inst.class_id.dupe(), cx) =>
        {
            let arrt = Type::new(DefT(
                r2.dupe().update_desc_new(|desc| desc),
                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                    elem_t: elem_t.dupe(),
                    react_dro: inst.inst.inst_react_dro.clone(),
                    literal: ArrLiteral::NonLiteral,
                }))))),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &arrt)
        }

        // **************************************************
        // instances of classes follow declared hierarchy
        // **************************************************
        (DefT(_, deref!(InstanceT(_))), DefT(_, deref!(InstanceT(_)))) => {
            FlowJs::check_extends_with_env(cx, env, trace, &use_op, l, l, u)
        }

        // ********************************************************
        // runtime types derive static types through annotation
        // ********************************************************
        (DefT(rl, deref!(ClassT(l_inner))), DefT(_, deref!(ClassT(u_inner)))) => {
            let repositioned = FlowJs::reposition_with_env(
                cx, env,
                Some(trace),
                rl.loc().clone(),
                None,
                None,
                l_inner.dupe(),
            )?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &repositioned, u_inner)
        }

        (DefT(reason_l, deref!(InstanceT(instance))), DefT(reason_u, deref!(ClassT(class_instance))))
            if matches!(instance.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            let concretize = |cx: &mut Context<'_>, t: &Type| {
                FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, Some(trace), type_util::reason_of_t(t), t)
            };
            match flow_js_utils::combine_construct_ts(flow_js_utils::collect_construct_ts(
                &concretize,
                cx,
                l,
            )?) {
                Some(construct_t) => {
                    let target = mk_functiontype(
                        reason_u.dupe(),
                        None,
                        None,
                        vec![],
                        Some(FunRestParam(
                            None,
                            reason_u.loc().dupe(),
                            empty_t::why(reason_u.dupe()),
                        )),
                        reason_l.dupe(),
                        flow_common::error_ref::FunctionReferenceKind::FunctionType,
                        None,
                        class_instance.dupe(),
                    );
                    let target = Type::new(DefT(
                        reason_u.dupe(),
                        DefT::new(FunT(
                            mixed_t::why(reason_u.dupe()),
                            Rc::new(target),
                        )),
                    ));
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &construct_t, &target)
                }
                None => flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EConstructSignatureMissingInSubtyping(Box::new(
                        EConstructSignatureMissingInSubtypingData {
                            lower: flow_js_utils::type_reference_with_reason_for_error(
                                l,
                                reason_l.dupe(),
                            ),
                            upper: flow_js_utils::type_reference_with_reason_for_error(
                                u,
                                reason_u.dupe(),
                            ),
                            use_op,
                        },
                    )),
                ),
            }
        }

        // ***********************************************
        // You can use a function as a callable object
        // ***********************************************
        (
            DefT(_, deref!(FunT(_, _))),
            DefT(reason, deref!(ObjT(o @ deref!(ObjType { call_t: Some(call_t), .. })))),
        ) => {
            let t = cx.find_call(*call_t);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), l, &t)?;
            let new_obj = ObjType {
                flags: o.flags.clone(),
                props_tmap: o.props_tmap.dupe(),
                proto_t: o.proto_t.dupe(),
                call_t: None,
                strictness_kind: o.strictness_kind,
                literal: o.literal,
            };
            let obj_t = Type::new(DefT(
                reason.dupe(),
                DefT::new(ObjT(Rc::new(new_obj))),
            ));
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &obj_t)
        }

        (DefT(_, deref!(FunT(_, _))), DefT(reason, deref!(InstanceT(inst_t))))
            if let Some(call_t) = &inst_t.inst.inst_call_t =>
        {
            let t = cx.find_call(*call_t);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), l, &t)?;
            let inst_type = {
                let mut new_inst_inner: InstTypeInner = inst_t.inst.deref().clone();
                new_inst_inner.inst_call_t = None;
                let new_instance_t = InstanceT::new(InstanceTInner {
                    inst: InstType::new(new_inst_inner),
                    static_: inst_t.static_.dupe(),
                    super_: inst_t.super_.dupe(),
                    implements: inst_t.implements.clone(),
                });
                Type::new(DefT(
                    reason.dupe(),
                    DefT::new(InstanceT(Rc::new(new_instance_t))),
                ))
            };
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &inst_type)
        }

        // FunT ~> ObjT
        //
        // Previously, call properties were stored in the props map, and were
        // checked against dictionary upper bounds. This is wrong, but useful for
        // distinguishing between thunk-like types found in graphql-js.
        //
        // Now that call properties are stored separately, it is particularly
        // egregious to emit this constraint. This only serves to maintain buggy
        // behavior, which should be fixed, and this code removed.
        (DefT(lreason, deref!(FunT(_, fun))), DefT(ureason, deref!(ObjT(obj))))
            if matches!(obj.flags.obj_kind, ObjKind::Exact | ObjKind::Indexed(_))
                && (!fun
                    .strictness_kind
                    .join(obj.strictness_kind)
                    .is_typescript_loose()
                    || obj.flags.obj_kind != ObjKind::Exact) =>
        {
            match &obj.flags.obj_kind {
                ObjKind::Exact => {
                    flow_js_utils::add_output_with_env(
                        cx,env,
                        ErrorMessage::EIncompatibleWithExact(
                            (
                                flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    lreason.dupe(),
                                ),
                                flow_js_utils::type_reference_with_reason_for_error(
                                    u,
                                    ureason.dupe(),
                                ),
                            ),
                            use_op,
                            intermediate_error_types::ExactnessErrorKind::UnexpectedInexact,
                        ),
                    )?;
                }
                ObjKind::Indexed(_) => {
                    flow_js_utils::add_output_with_env(
                        cx,env,
                        ErrorMessage::EFunctionIncompatibleWithIndexer(
                            (
                                flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    lreason.dupe(),
                                ),
                                flow_js_utils::type_reference_with_reason_for_error(
                                    u,
                                    ureason.dupe(),
                                ),
                            ),
                            use_op,
                        ),
                    )?;
                }
                _ => {}
            }
            Ok(())
        }
        // TODO: This rule doesn't interact very well with union-type checking. It
        // looks up Function.prototype, which currently doesn't appear structurally
        // in the function type, and thus may not be fully resolved when the
        // function type is checked with a union containing the object
        // type. Ideally, we should either add Function.prototype to function types
        // or fully resolve them when resolving function types, but either way we
        // might bomb perf without additional work. Meanwhile, we need an immediate
        // fix for the common case where this bug shows up. So leaving this comment
        // here as a marker for future work, while going with a band-aid solution
        // for now, as motivated below.
        //
        // Fortunately, it is quite hard for a function type to successfully
        // check against an object type, and even more unlikely when the latter
        // is part of a union: the object type must only contain
        // Function.prototype methods or statics. Quickly confirming that the
        // check would fail before looking up Function.prototype (while falling
        // back to the general rule when we cannot guarantee failure) is a safe
        // optimization in any case, and fixes the commonly observed case where
        // the union type contains both a function type and a object type as
        // members, clearly intending for function types to match the former
        // instead of the latter.
        (DefT(_, deref!(FunT(statics, _))), DefT(_, deref!(ObjT(obj)))) => {
            let props = cx.find_props(obj.props_tmap.dupe());
            if !flow_js_utils::quick_error_fun_as_obj(cx, env, &use_op, l, statics, u, &props)? {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, statics, u)?;
            }
            Ok(())
        }
        // TODO: similar concern as above
        (DefT(_, deref!(FunT(statics, _))), DefT(_, deref!(InstanceT(inst_t))))
            if matches!(inst_t.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            let mut filtered = cx.find_props(inst_t.inst.own_props.dupe());
            filtered.remove(&Name::new("constructor"));
            if !flow_js_utils::quick_error_fun_as_obj(
                cx,
                env,
                &use_op,
                l,
                statics,
                u,
                &filtered,
            )? {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, statics, u)?;
            }
            Ok(())
        }

        (DefT(_, deref!(FunT(statics, _))), DefT(_, deref!(InstanceT(_)))) => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, statics, u)
        }

        // ***************************************************
        // classes and arrays can implement some interface
        // ***************************************************
        (DefT(_, deref!(ClassT(_) | ArrT(_))), DefT(_, deref!(InstanceT(inst))))
            if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            FlowJs::check_implements_with_env(cx, env, trace, &use_op, u, l)
        }
        #[rustfmt::skip]
        (
            DefT(reason, deref!(
                BoolGeneralT
                    | SingletonBoolT { .. }
                    | NumGeneralT(_)
                    | SingletonNumT { .. }
                    | StrGeneralT(_)
                    | SingletonStrT { .. }
                    | BigIntGeneralT(_)
                    | SingletonBigIntT { .. }
                    | SymbolT
                    | UniqueSymbolT(_)
            )),
            DefT(_, ud @ deref!(InstanceT(_) | ObjT(_))),
        ) if matches!(ud.deref(), InstanceT(inst)
            if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { reject_primitives: false, .. })
                && inst.inst.strictness_kind.is_typescript_loose()
        ) || matches!(ud.deref(), ObjT(obj) if obj.strictness_kind.is_typescript_loose()) => {
            let builtin_name = match l.deref() {
                DefT(_, deref!(BoolGeneralT | SingletonBoolT { .. })) => {
                    "Boolean"
                }
                DefT(_, deref!(NumGeneralT(_) | SingletonNumT { .. })) => {
                    "Number"
                }
                DefT(_, deref!(BigIntGeneralT(_) | SingletonBigIntT { .. })) => {
                    "BigInt"
                }
                DefT(_, deref!(SymbolT | UniqueSymbolT(_))) => {
                    "Symbol"
                }
                _ => "String",
            };
            let builtin = FlowJs::get_builtin_type_with_env(cx, env, Some(trace), reason, None, builtin_name)?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &builtin, u)
        }
        (
            DefT(reason, deref!(BoolGeneralT | SingletonBoolT { .. })),
            DefT(interface_reason, deref!(InstanceT(inst))),
        ) if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EPrimitiveAsInterface(Box::new(EPrimitiveAsInterfaceData {
                    use_op,
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, reason.dupe()),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        u,
                        interface_reason.dupe(),
                    ),
                    kind: intermediate_error_types::PrimitiveKind::Boolean,
                })),
            )
        }
        (
            DefT(reason, deref!(NumGeneralT(_) | SingletonNumT { .. })),
            DefT(interface_reason, deref!(InstanceT(inst))),
        ) if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EPrimitiveAsInterface(Box::new(EPrimitiveAsInterfaceData {
                    use_op,
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, reason.dupe()),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        u,
                        interface_reason.dupe(),
                    ),
                    kind: intermediate_error_types::PrimitiveKind::Number,
                })),
            )
        }
        (
            DefT(reason, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            DefT(interface_reason, deref!(InstanceT(inst))),
        ) if matches!(inst.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EPrimitiveAsInterface(Box::new(EPrimitiveAsInterfaceData {
                    use_op,
                    lower: flow_js_utils::type_reference_with_reason_for_error(l, reason.dupe()),
                    upper: flow_js_utils::type_reference_with_reason_for_error(
                        u,
                        interface_reason.dupe(),
                    ),
                    kind: intermediate_error_types::PrimitiveKind::String,
                })),
            )
        }

        // ************************************
        // bounded types lower & upper bound
        // ************************************

        // A type that flows as its bound into a bounded type with a lower bound goes through that
        // lower bound or as its bound: only one of them needs to pass.
        (_, _)
            if let Some((lreason, lbound)) = bound_to_flow_as(l)
                && let Some((ureason, _, uid)) = flow_js_utils::as_bounded(cx, u)
                && let Some(upper_lower) = uid.lower_t() =>
        {
            let upper_lower = upper_lower.dupe();
            let upper_upper = uid.narrowed_upper_t().duped();
            let lreason = lreason.dupe();
            let lbound = lbound.dupe();
            let ureason = ureason.dupe();
            let loc = lreason.loc().clone();
            let l_clone = l.dupe();
            let l_clone2 = l.dupe();
            let u_clone = u.dupe();
            let use_op_c1 = use_op.dupe();
            let use_op_c2 = use_op.dupe();
            speculation_kit::try_custom(
                cx, env,
                Some(use_op),
                None,
                None,
                loc,
                vec![
                    Box::new(move |cx: &mut Context, env: &FlowJsEnv| {
                        let use_op = VirtualUseOp::frame(VirtualFrameUseOp::OpaqueTypeLowerBound {
                                opaque_t_reason: ureason,
                            }, use_op_c1);
                        flow_to_lower_bound(
                            cx,
                            env,
                            trace,
                            use_op,
                            &l_clone,
                            &upper_lower,
                            upper_upper.as_ref(),
                        )
                    }),
                    Box::new(move |cx: &mut Context, env: &FlowJsEnv| {
                        flow_as_bound(cx, env, trace, use_op_c2, &l_clone2, &lreason, &lbound, &u_clone)
                    }),
                ],
            )
        }
        // Opaque types may be treated as their upper bound when they are a lower bound for a use
        (
            NominalT {
                reason: opaque_t_reason,
                nominal_type: lnom,
            },
            _,
        ) if let Some(t) = &lnom.upper_t => {
            flow_as_bound(cx, env, trace, use_op, l, opaque_t_reason, t, u)
        }

        // A type flows into a bounded type with a lower bound through that lower bound.
        (_, _)
            if let Some((ureason, _, uid)) = flow_js_utils::as_bounded(cx, u)
                && let Some(lower) = uid.lower_t() =>
        {
            let use_op = VirtualUseOp::frame(VirtualFrameUseOp::OpaqueTypeLowerBound {
                    opaque_t_reason: ureason.dupe(),
                }, use_op);
            flow_to_lower_bound(cx, env, trace, use_op, l, lower, uid.narrowed_upper_t())
        }

        // `ExactObjectType` is the supertype of every exact object type, a lower bound no type
        // can express.
        (DefT(_, deref!(ObjT(obj))), NominalT { nominal_type: unom, .. })
            if unom.nominal_id == nominal::Id::ExactObjectType =>
        {
            if obj_type::is_exact(&obj.flags.obj_kind) {
                Ok(())
            } else {
                flow_js_utils::exact_obj_error(cx, env, &obj.flags.obj_kind, use_op, u, l)
            }
        }

        // *********************
        // functions statics
        // *********************
        (
            DefT(reason, deref!(FunT(static_, _))),
            AnyT(_, _)
            | PlaceholderT(_),
        ) => {
            FlowJs::flow_repositioned_lower_with_env(
                cx, env,
                trace,
                reason,
                static_,
                &UseT::new(UseT(use_op, u.dupe())),
            )
        }

        // *****************
        // class statics
        // *****************
        (
            DefT(reason, deref!(ClassT(instance))),
            DefT(_, deref!(ObjT(_)))
            | AnyT(_, _)
            | PlaceholderT(_),
        ) => {
            let statics =
                FlowJs::get_statics_with_env(cx, env, Some(trace), &use_op, reason, instance)?;
            for static_ in statics {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &static_, u)?;
            }
            Ok(())
        }

        // ************************
        // classes as functions
        // ************************

        // When a class value flows to a function annotation or call site, check for
        // the presence of a call property in the former (as a static) compatible
        // with the latter.
        //
        // TODO: Call properties are excluded from the subclass compatibility
        // checks, which makes it unsafe to call a Class<T> type like this.
        // For example:
        //
        // ```js
        // declare class A { static (): string };
        // declare class B extends A { static (): number }
        // var klass: Class<A> = B;
        // var foo: string = klass(); // passes, but `foo` is a number
        // ```
        //
        // The same issue is also true for constructors, which are similarly
        // excluded from subclass compatibility checks, but are allowed on ClassT
        // types.
        (DefT(reason, deref!(ClassT(instance))), DefT(_, deref!(FunT(_, _)))) => {
            let statics =
                FlowJs::get_statics_with_env(cx, env, Some(trace), &use_op, reason, instance)?;
            for static_ in statics {
                FlowJs::rec_flow_t_with_env(cx, env, trace, use_op.dupe(), &static_, u)?;
            }
            Ok(())
        }

        // *********
        // Enums
        // *********
        (
            DefT(_, deref!(EnumObjectT { enum_info: ei1, .. })),
            DefT(_, deref!(EnumObjectT { enum_info: ei2, .. })),
        ) if let (
                EnumInfoInner::ConcreteEnum(c1),
                EnumInfoInner::ConcreteEnum(c2),
            ) = (ei1.deref().deref(), ei2.deref().deref())
                && c1.enum_id == c2.enum_id =>
        {
            Ok(())
        }
        (DefT(_, deref!(EnumValueT(ei1))), DefT(_, deref!(EnumValueT(ei2))))
            if let (
                EnumInfoInner::ConcreteEnum(c1),
                EnumInfoInner::ConcreteEnum(c2),
            ) = (ei1.deref().deref(), ei2.deref().deref())
                && c1.enum_id == c2.enum_id =>
        {
            Ok(())
        }
        (
            DefT(enum_reason_l, deref!(EnumObjectT { enum_info: ei1, .. })),
            DefT(enum_reason_u, deref!(EnumObjectT { enum_info: ei2, .. })),
        )
        | (
            DefT(enum_reason_l, deref!(EnumValueT(ei1))),
            DefT(enum_reason_u, deref!(EnumValueT(ei2))),
        ) if let (EnumInfoInner::ConcreteEnum(c1), EnumInfoInner::ConcreteEnum(c2)) =
            (ei1.deref().deref(), ei2.deref().deref())
            && type_util::nominal_id_have_same_logical_module(
                &cx.file_options(),
                cx.projects_options(),
                (&c1.enum_id, Some(c1.enum_name.as_str())),
                (&c2.enum_id, Some(c2.enum_name.as_str())),
            ) && c1.members.keys().collect::<std::collections::BTreeSet<_>>()
                == c2.members.keys().collect::<std::collections::BTreeSet<_>>()
                && c1.has_unknown_members == c2.has_unknown_members =>
        {
            if type_util::is_in_common_interface_conformance_check(&use_op) {
                let use_op = VirtualUseOp::frame(VirtualFrameUseOp::EnumRepresentationTypeCompatibility {
                        lower: enum_reason_l.dupe(),
                        upper: enum_reason_u.dupe(),
                    }, use_op);
                FlowJs::rec_flow_t_with_env(
                    cx, env, trace, use_op, &c1.representation_t, &c2.representation_t,
                )?;
            }
            Ok(())
        }

        (
            DefT(_, deref!(EnumObjectT { enum_value_t: ev1, .. })),
            DefT(_, deref!(EnumObjectT { enum_value_t: ev2, .. })),
        ) => {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, ev1, ev2)
        }
        (DefT(enum_reason_l, deref!(EnumValueT(ei_l))), DefT(enum_reason_u, deref!(EnumValueT(ei_u))))
            if let EnumInfoInner::AbstractEnum {
                    representation_t: repr_u,
                } = ei_u.deref().deref() =>
        {
            let repr_l = match ei_l.deref().deref() {
                EnumInfoInner::ConcreteEnum(c) => &c.representation_t,
                EnumInfoInner::AbstractEnum { representation_t } => representation_t,
            };
            let use_op = VirtualUseOp::frame(VirtualFrameUseOp::EnumRepresentationTypeCompatibility {
                    lower: enum_reason_l.dupe(),
                    upper: enum_reason_u.dupe(),
                }, use_op);
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, repr_l, repr_u)
        }
        (DefT(_, deref!(EnumValueT(ei))), _)
            if let repr = match ei.deref().deref() {
                    EnumInfoInner::ConcreteEnum(c) => &c.representation_t,
                    EnumInfoInner::AbstractEnum { representation_t } => representation_t,
                }
                && type_util::quick_subtype(None::<&mut fn(&Type)>, repr, u) =>
        {
            let representation_type = match repr.deref() {
                DefT(_, deref!(BoolGeneralT | SingletonBoolT { .. })) => {
                    Some(FlowSmolStr::new_inline("boolean"))
                }
                DefT(_, deref!(NumGeneralT(_) | SingletonNumT { .. })) => {
                    Some(FlowSmolStr::new_inline("number"))
                }
                DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })) => {
                    Some(FlowSmolStr::new_inline("string"))
                }
                DefT(_, deref!(SymbolT | UniqueSymbolT(_))) => {
                    Some(FlowSmolStr::new_inline("symbol"))
                }
                DefT(_, deref!(BigIntGeneralT(_) | SingletonBigIntT { .. })) => {
                    Some(FlowSmolStr::new_inline("bigint"))
                }
                _ => None,
            };
            let in_type_arg_position = {
                fn loop_(use_op: &UseOp) -> bool {
                    match use_op.deref() {
                        VirtualUseOpInner::Op(_) => false,
                        VirtualUseOpInner::Frame(
                            VirtualFrameUseOp::TypeArgCompatibility(_)
                            | VirtualFrameUseOp::TypeParamBound(..),
                            _,
                        ) => true,
                        VirtualUseOpInner::Frame(_, parent) => loop_(parent),
                    }
                }
                loop_(&use_op)
            };
            let explanation = if in_type_arg_position {
                None
            } else {
                match ei.deref().deref() {
                    EnumInfoInner::ConcreteEnum(_) => representation_type.map(|representation_type| {
                        intermediate_error_types::Explanation::ExplanationConcreteEnumCasting {
                            representation_type,
                        }
                    }),
                    EnumInfoInner::AbstractEnum { .. } => Some(
                        intermediate_error_types::Explanation::ExplanationAbstractEnumCasting,
                    ),
                }
            };
            let error_data = flow_js_utils::incompatible_types_error_data(
                l,
                u,
                use_op,
                explanation,
                vec![],
            );
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumIncompatible(Box::new(error_data))),
            )
        }

        (
            GenericT(deref!(GenericTData {
                bound: bound1,
                id: id1,
                reason: reason1,
                name: name1,
                no_infer: no_infer1,
            })),
            GenericT(deref!(GenericTData {
                bound: bound2,
                id: id2,
                reason: reason2,
                name: name2,
                no_infer: no_infer2,
            })),
        ) => {
            use flow_typing_generics::GenericSatResult;
            let result = id1.satisfies(
                &|msgs| {
                    flow_typing_debug::verbose::print_if_verbose_lazy(
                        cx,
                        Some(&trace),
                        None,
                        None,
                        || msgs.to_vec(),
                    );
                },
                id2,
            );
            match result {
                GenericSatResult::Satisfied => {
                    let t1 = FlowJs::reposition_reason(cx, env, Some(trace), reason1, None, bound1)?;
                    let t2 = FlowJs::reposition_reason(cx, env, Some(trace), reason2, None, bound2)?;
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t1, &t2)
                }
                GenericSatResult::Lower(id) => {
                    let name = if id == *id1 {
                        name1.dupe()
                    } else {
                        id.bound_name()
                            .map_or_else(|| id.subst_name(), |n| n.dupe())
                    };
                    let new_l = Type::new(GenericT(Box::new(GenericTData {
                        reason: reason1.dupe(),
                        name,
                        bound: bound1.dupe(),
                        no_infer: *no_infer1,
                        id,
                    })));
                    let t2 = FlowJs::reposition_reason(cx, env, Some(trace), reason2, None, bound2)?;
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &new_l, &t2)
                }
                GenericSatResult::Upper(id) => {
                    let t1 = FlowJs::reposition_reason(cx, env, Some(trace), reason1, None, bound1)?;
                    let name = if id == *id2 {
                        name2.dupe()
                    } else {
                        id.bound_name()
                            .map_or_else(|| id.subst_name(), |n| n.dupe())
                    };
                    let new_u = Type::new(GenericT(Box::new(GenericTData {
                        reason: reason2.dupe(),
                        name,
                        bound: bound2.dupe(),
                        no_infer: *no_infer2,
                        id,
                    })));
                    FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &t1, &new_u)
                }
            }
        }

        (GenericT(deref!(GenericTData { reason, bound, .. })), _) => {
            flow_as_bound(cx, env, trace, use_op, l, reason, bound, u)
        }
        // A restrictive check sees a placeholder as `mixed`.
        (PlaceholderT(data), _) if env.restrictive_placeholders() =>
        {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &env.placeholder_bound(data), u)
        }
        (ObjProtoT(reason), _) => {
            let obj_proto =
                FlowJs::get_builtin_type_with_env(cx, env, Some(trace), reason, Some(true), "Object")?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &obj_proto, u)
        }
        (_, ObjProtoT(reason)) => {
            let obj_proto =
                FlowJs::get_builtin_type_with_env(cx, env, Some(trace), reason, Some(true), "Object")?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &obj_proto)
        }
        (FunProtoT(reason), _) => {
            let fun_proto =
                FlowJs::get_builtin_type_with_env(cx, env, Some(trace), reason, Some(true), "CallableFunction")?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &fun_proto, u)
        }
        (_, FunProtoT(reason)) => {
            let fun_proto =
                FlowJs::get_builtin_type_with_env(cx, env, Some(trace), reason, Some(true), "CallableFunction")?;
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, l, &fun_proto)
        }
        (DefT(lreason, deref!(MixedT(MixedFlavor::MixedFunction, _))), DefT(ureason, deref!(FunT(_, _)))) => {
            flow_js_utils::add_output_with_env(
                cx,env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: ureason.loc().dupe(),
                        kind: flow_typing_errors::error_message::UpperKind::IncompatibleMixedCallT,
                    },
                    Some(use_op.dupe()),
                ),
            )?;
            let any = any_t::make(AnySource::AnyError(None), lreason.dupe());
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, &any, u)
        }
        (
            NominalT {
                reason,
                nominal_type: lnom,
            },
            _,
        ) if lnom.nominal_id == nominal::Id::InternalEnforceUnionOptimized => {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EUnionOptimizationOnNonUnion(Box::new(
                    EUnionOptimizationOnNonUnionData {
                        loc: reason.loc().dupe(),
                        arg_loc: type_util::ref_loc_of_t(u).dupe(),
                        arg_desc: flow_js_utils::type_or_type_desc_for_error(u),
                    },
                )),
            )
        }

        // Every remaining lower bound asks `o` whether it is one of its keys,
        // the same way the key rules above do. `keyof any` accepting every key
        // falls out of this: `any` has every prop.
        // NOTE: this has to stay below the union, intersection and generic
        // rules, which own their lower bound whatever the upper bound is.
        (_, KeysT(reason_op, o)) => FlowJs::has_own_prop_with_env(
            cx,
            env,
            trace,
            &use_op,
            type_util::reason_of_t(l),
            Some(reason_op),
            o,
            l,
        ),

        _ => flow_js_utils::add_output_with_env(
            cx,env,
            flow_js_utils::incompatible_types_error(l, u, use_op, None),
        ),
    }
}

pub fn rec_flow_p<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    report_polarity: bool,
    lower: PropPolarityMismatchObject<&Type, ALoc>,
    upper: PropPolarityMismatchObject<&Type, ALoc>,
    propref: &PropRef,
    lp: &PropertyType,
    up: &PropertyType,
) -> Result<(), FlowJsException> {
    rec_flow_p_with_lower_upper_property(
        cx,
        env,
        trace,
        use_op,
        None,
        TypeStrictnessKind::Flow,
        report_polarity,
        lower,
        upper,
        propref,
        lp,
        up,
    )
}

pub fn rec_flow_p_with_lower_upper_property<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: UseOp,
    lower_upper_property: Option<(&Property, &Property)>,
    strictness_kind: TypeStrictnessKind,
    report_polarity: bool,
    lower: PropPolarityMismatchObject<&Type, ALoc>,
    upper: PropPolarityMismatchObject<&Type, ALoc>,
    propref: &PropRef,
    lp: &PropertyType,
    up: &PropertyType,
) -> Result<(), FlowJsException> {
    let errs = rec_flow_p_inner(
        cx,
        env,
        trace,
        use_op.dupe(),
        lower_upper_property,
        None,
        strictness_kind,
        report_polarity,
        propref,
        lp,
        up,
    )?;
    add_output_prop_polarity_mismatch(cx, env, use_op, lower, upper, errs, strictness_kind)?;
    Ok(())
}

fn try_union_with_lit_update<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    r: &Reason,
    rep: &union_rep::UnionRep,
) -> Result<(), FlowJsException> {
    let l_for_annot = l.dupe();
    let on_success: Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv)> = Box::new(move |cx, env| {
        flow_js_utils::update_lit_type_from_annot(cx, env, &l_for_annot);
    });
    speculation_kit::try_union(
        cx,
        env,
        Some(on_success),
        trace,
        use_op,
        l.dupe(),
        r.dupe(),
        rep,
    )
}
