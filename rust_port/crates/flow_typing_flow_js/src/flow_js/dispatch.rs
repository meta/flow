/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::rc::Rc;

use flow_common::error_ref::NamedReferenceData;
use flow_typing_debug::verbose::print_types_if_verbose;
use flow_typing_errors::error_message::CallTypeArityCallee;
use flow_typing_errors::error_message::ECallTypeArityData;
use flow_typing_errors::error_message::EIncompatiblePropData;
use flow_typing_errors::error_message::EIncompatibleTypesWithUseOpData;
use flow_typing_errors::error_message::EPrivateLookupFailedData;
use flow_typing_errors::error_message::EPropNotFoundInLookupData;
use flow_typing_errors::error_message::EPropNotReadableData;
use flow_typing_errors::error_message::EPropNotWritableData;
use flow_typing_errors::error_message::ETupleInvalidTypeSpreadData;
use flow_typing_errors::error_message::EnumInvalidMemberAccessData;
use flow_typing_errors::error_message::EnumInvalidObjectFunctionData;
use flow_typing_errors::error_message::EnumInvalidObjectUtilTypeData;
use flow_typing_errors::error_message::EnumMemberAccess;
use flow_typing_errors::error_message::EnumModificationData;
use flow_typing_errors::error_message::EnumReferenceData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_flow_common::concrete_type_eq;
use flow_typing_flow_common::flow_js_utils::get_prop_t_kit::IndexerFallbackMode;
use flow_typing_flow_common::flow_js_utils::instantiation_kit::TypeArgCheck;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck;
use flow_typing_implicit_instantiation_check::MethodOptionalChain;
use flow_typing_implicit_instantiation_check::Operation;
use flow_typing_type::type_::ArrRestTData;
use flow_typing_type::type_::ArrType::*;
use flow_typing_type::type_::CallElemTData;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::CalleeInstantiation;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ChainAlternative;
use flow_typing_type::type_::ChainLink;
use flow_typing_type::type_::ClassExtendsCheckData;
use flow_typing_type::type_::ClassImplementsCheckData;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::CondTData;
use flow_typing_type::type_::ConditionalTData;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner::*;
use flow_typing_type::type_::DestructorConditionalTypeData;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::ElemTData;
use flow_typing_type::type_::EvalTypeDestructorTData;
use flow_typing_type::type_::ExtendsUseTData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::GetElemTData;
use flow_typing_type::type_::GetEnumTData;
use flow_typing_type::type_::HasOwnPropTData;
use flow_typing_type::type_::IndexerFallbackData;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::LookupTData;
use flow_typing_type::type_::MapTypeTData;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::NullSource;
use flow_typing_type::type_::ObjRestGuardKey;
use flow_typing_type::type_::ObjectRestData;
use flow_typing_type::type_::OptionalIndexedAccessTData;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::PrivateMethodTData;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactKitTData;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::ReposUseTData;
use flow_typing_type::type_::ResolveSpreadTData;
use flow_typing_type::type_::ResolveUnionTData;
use flow_typing_type::type_::ResolvedArgData;
use flow_typing_type::type_::ResolvedSpreadArgData;
use flow_typing_type::type_::SealGenericTData;
use flow_typing_type::type_::SetElemTData;
use flow_typing_type::type_::SpecializeMode;
use flow_typing_type::type_::SpecializeTData;
use flow_typing_type::type_::SpecializedCallee;
use flow_typing_type::type_::StandaloneCallThisData;
use flow_typing_type::type_::SuperTData;
use flow_typing_type::type_::TestPropTData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisTypeAppKind;
use flow_typing_type::type_::ThisTypeAppTData;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeInner::*;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::UseT;
use flow_typing_type::type_::UseTInner::*;
use flow_typing_type::type_::ValueReference;
use flow_typing_type::type_::ValueToTypeReferenceTData;
use flow_typing_type::type_::WriteElemData;
use flow_typing_type::type_::inter_rep::InterRep;
use flow_typing_type::type_::object::ObjectToolObjectMapData;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;

use super::InstanceT;
use super::any_helpers::*;
use super::constraint_helpers::*;
use super::eval_helpers::*;
use super::get_prop_helpers::*;
use super::helpers::mk_typeapp_instance_annot;
use super::helpers::*;
use super::inheritance_helpers::*;
use super::instantiation_helpers::*;
use super::multi_arg_helpers::*;
use super::*;
use crate::check_polarity;
use crate::default_resolve;
use crate::implicit_instantiation;
use crate::object_kit;
use crate::react_kit;
use crate::slice_utils;
use crate::speculation_kit;
use crate::tvar_resolver;

/// Tail call continuation for the trampoline in __flow.
///
/// In OCaml, certain calls in __flow_impl are in tail position and are
/// optimized by the compiler to reuse the stack frame. In Rust, we return
/// these as continuations for the trampoline to process iteratively.
enum TailCall {
    /// Continue by flowing the lower type into the upper use in the given env,
    /// under a fresh trace. The `Reason` is not part of the flow itself; it is
    /// the diagnostic reason to report for the upper side if this continuation
    /// hits the recursion limit. `resolve_union` uses the reason of the union it
    /// is rebuilding here.
    Flow(FlowJsEnv, Type, UseT<Cx>, Reason),
    /// Replaces a tail call to `rec_flow()` (e.g. from EvalT, OpenT handlers):
    /// uses given trace, propagates LimitExceeded.
    RecFlow(Type, UseT<Cx>, DepthTrace),
}

fn upper_operation_reason_or<CX: ContextFamily>(u: &UseT<CX>, fallback: &Reason) -> Reason {
    if let Some(reason) =
        use_op_of_use_t(u).and_then(|use_op| flow_js_utils::primary_reason_of_use_op(&use_op))
    {
        return reason;
    }

    match u.deref() {
        UseT(_, t) => reason_of_t(t).dupe(),
        _ => fallback.dupe(),
    }
}

fn call_callee_loc<'a>(mut use_op: &'a UseOp, fallback: &'a ALoc) -> &'a ALoc {
    loop {
        match root_of_use_op(use_op) {
            VirtualRootUseOp::Speculation(inner) => use_op = inner,
            VirtualRootUseOp::FunCall(data) => {
                return match &data.fn_ {
                    ValueReference::Expression(expr) => &expr.loc,
                    ValueReference::Type(type_ref) => &type_ref.loc,
                };
            }
            VirtualRootUseOp::FunCallMethod(data) => return &data.prop.loc,
            VirtualRootUseOp::RecordCreate(data) => return &data.constructor.loc,
            _ => return fallback,
        }
    }
}

fn is_extends_use_t_root(t: &TypeInner) -> bool {
    match t {
        ObjProtoT(_) | FunProtoT(_) | DefT(_, deref!(NullT(_))) => true,
        _ => false,
    }
}

/// The properties a `LookupT` has to resolve, each paired with the upper
/// property it must satisfy. Only [`LookupAction::LookupPropsForSubtyping`]
/// carries more than one: every other action resolves the lookup's own
/// `propref` and has no upper property of its own.
fn lookup_targets<'a>(
    propref: &'a PropRef,
    action: &'a LookupAction,
) -> impl Iterator<Item = (&'a PropRef, Option<&'a Property>)> {
    let (props, single) = match action {
        LookupAction::LookupPropsForSubtyping(
            deref!(LookupPropsForSubtypingData { props, .. }),
        ) => (Some(props), None),
        _ => (None, Some((propref, None))),
    };
    props
        .into_iter()
        .flat_map(|props| props.iter().map(|(propref, up)| (propref, Some(up))))
        .chain(single)
}

/// A strict lookup reached the root of the prototype chain without finding a declared
/// property: report the missing properties, then recover.
///
/// If the lookup carried an indexer that matched the access on the way up, no declared
/// property was ever required to exist, so recovery resolves to the indexer's value
/// instead of `any` — and for a TS-related access there is nothing to report at all.
fn strict_lookup_failed<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason_op: &Reason,
    strict_obj: &Type,
    propref: &PropRef,
    action: &LookupAction,
    ids: Option<&properties::Set>,
    indexer_fallback: Option<&IndexerFallbackData>,
) -> Result<(), FlowJsException> {
    if !indexer_fallback.is_some_and(|fallback| fallback.suppress_missing_error) {
        match action {
            LookupAction::LookupPropsForSubtyping(deref!(data)) => {
                subtyping_kit::add_output_missing_props_from_lookup(cx, env, data, ids)?;
            }
            _ => {
                let (prop_loc, prop_name) = match propref {
                    PropRef::Named { reason, .. } | PropRef::Constructor(reason) => {
                        (reason.loc().dupe(), name_of_propref(propref))
                    }
                    PropRef::Computed { .. } => (reason_op.loc().dupe(), None),
                };
                let suggestion = prop_name.as_ref().zip(ids).and_then(|(name, ids)| {
                    let ids: Vec<_> = ids.iter().duped().collect();
                    prop_typo_suggestion_for_name(cx, &ids, name)
                });
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                        prop_loc,
                        object: flow_js_utils::type_reference_with_reason_for_error(
                            strict_obj,
                            reason_of_t(strict_obj).dupe(),
                        ),
                        prop_name,
                        use_op: flow_js_utils::use_op_of_lookup_action(action),
                        suggestion,
                    })),
                )?;
            }
        }
    }
    if let Some(fallback) = indexer_fallback {
        return perform_lookup_action(
            cx,
            env,
            trace,
            propref,
            &property::property_type(&fallback.property),
            Some((&fallback.property, fallback.strictness_kind)),
            PropertySource::IndexerProperty,
            &fallback.obj,
            reason_op,
            action,
            None,
        );
    }
    let p = PropertyType::OrdinaryField {
        type_: any_t::error_of_kind(AnyErrorKind::UnresolvedName, reason_op.dupe()),
        polarity: Polarity::Neutral,
        optional: false,
    };
    for (propref, up) in lookup_targets(propref, action) {
        perform_lookup_action(
            cx,
            env,
            trace,
            propref,
            &p,
            None,
            PropertySource::DynamicProperty,
            l,
            reason_op,
            action,
            up,
        )?;
    }
    Ok(())
}

/// Same as [`strict_lookup_failed`], for a lookup of a computed key. Only a key
/// that is `any` resolves; anything else is either an internal error or a
/// property that does not exist.
fn strict_computed_lookup_failed<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason_op: &Reason,
    strict_obj: &Type,
    propref: &PropRef,
    elem_t: &Type,
    action: &LookupAction,
) -> Result<(), FlowJsException> {
    match elem_t.deref() {
        OpenT(_) => {
            let loc = reason_of_propref(propref).loc();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EInternal(Box::new((loc.dupe(), InternalError::PropRefComputedOpen))),
            )?;
        }
        DefT(_, deref!(SingletonStrT { .. })) => {
            let loc = reason_of_propref(propref).loc();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EInternal(Box::new((
                    loc.dupe(),
                    InternalError::PropRefComputedLiteral,
                ))),
            )?;
        }
        AnyT(_, _) | PlaceholderT(_) => {
            let p = PropertyType::OrdinaryField {
                type_: flow_js_utils::untyped_any_result(elem_t, reason_op.dupe()),
                polarity: Polarity::Neutral,
                optional: false,
            };
            for (propref, up) in lookup_targets(propref, action) {
                perform_lookup_action(
                    cx,
                    env,
                    trace,
                    propref,
                    &p,
                    None,
                    PropertySource::DynamicProperty,
                    l,
                    reason_op,
                    action,
                    up,
                )?;
            }
        }
        _ => match action {
            LookupAction::LookupPropsForSubtyping(deref!(data)) => {
                subtyping_kit::add_output_missing_props_from_lookup(cx, env, data, None)?;
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                        prop_loc: reason_op.loc().dupe(),
                        object: flow_js_utils::type_reference_with_reason_for_error(
                            strict_obj,
                            reason_of_t(strict_obj).dupe(),
                        ),
                        prop_name: None,
                        use_op: flow_js_utils::use_op_of_lookup_action(action),
                        suggestion: None,
                    })),
                )?;
            }
        },
    }
    Ok(())
}

/// Whether a lookup that reached `terminal`, the root of a prototype chain, has
/// run out of places to find `propref`.
fn prop_missing_from_lookup_terminal(
    terminal: &Type,
    lookup_kind: &LookupKind,
    propref: &PropRef,
) -> bool {
    if is_instance_constructor_member(terminal, lookup_kind, propref) {
        return false;
    }
    match name_of_propref(propref) {
        Some(name) => subtyping_kit::property_is_missing_from_lookup_terminal(terminal, &name),
        // A computed key is never one of the prototype's own methods.
        None => true,
    }
}

/// Whether a strict lookup of an instance's `constructor` member reached
/// `Object.prototype` without finding a field of that name. There,
/// `constructor` is the instance's constructor.
fn is_instance_constructor_member(
    terminal: &Type,
    lookup_kind: &LookupKind,
    propref: &PropRef,
) -> bool {
    matches!(terminal.deref(), ObjProtoT(_))
        && matches!(
            lookup_kind,
            LookupKind::Strict(deref!(DefT(_, deref!(InstanceT(_)))))
        )
        && matches!(propref, PropRef::Named { name, .. } if name.matches_str("constructor"))
}

/// The propref and action to keep looking up on the prototype of a type that
/// did not have all of `missing`'s targets, or `None` if it had them all. A
/// batched subtyping lookup carries on with only the properties still missing.
fn remaining_lookup(
    action: &LookupAction,
    missing: &[(&PropRef, Option<&Property>)],
) -> Option<(PropRef, LookupAction)> {
    let (first_propref, _) = *missing.first()?;
    let action = match action {
        LookupAction::LookupPropsForSubtyping(deref!(data)) if missing.len() < data.props.len() => {
            LookupAction::LookupPropsForSubtyping(Box::new(LookupPropsForSubtypingData {
                props: missing
                    .iter()
                    .filter_map(|(propref, up)| up.map(|up| ((*propref).clone(), up.dupe())))
                    .collect(),
                ..data.clone()
            }))
        }
        _ => action.clone(),
    };
    Some((first_propref.clone(), action))
}

/// Send an indexer key to the key set of a `GetKeysT`. The key goes through
/// `GetKeysDictKeyT` rather than being classified here: the key is commonly a
/// `typeof s` annotation over a tvar that is still unresolved at this point, and
/// only a use type gets to wait for it. Concretizing it here instead re-enters
/// resolution from inside `GetKeysT` dispatch, which recurses without bound on a
/// key type that reaches the object being keyed.
fn flow_dict_key_to_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    dict_key: &Type,
    reason_op: &Reason,
    keys: &UseT<Cx>,
    include_symbols: bool,
) -> Result<(), FlowJsException> {
    rec_flow(
        cx,
        env,
        trace,
        (
            dict_key,
            &UseT::new(GetKeysDictKeyT {
                reason: reason_op.dupe(),
                t_out: Box::new(keys.dupe()),
                include_symbols,
            }),
        ),
    )
}

/// An indexer key in the key set, positioned at the key set like the named keys
/// are. Its own definition stays as its provenance.
fn dict_key_at_key_set(keys_reason: &Reason, key: &Type) -> Type {
    type_util::mod_reason_of_t(&|r: Reason| r.reposition(keys_reason.loc().dupe()), key)
}

/// Whether the concrete type `t` is not an object to `keyof`: a primitive, `mixed`, an array, an
/// enum, a component, or a type parameter bounded by one. A bound that is not resolved yet is not
/// known to be one.
pub(super) fn is_not_object<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
) -> Result<bool, FlowJsException> {
    Ok(match t.deref() {
        GenericT(deref!(GenericTData { bound, .. })) => {
            let bounds = helpers::possible_concrete_types_for_inspection(cx, env, reason, bound)?;
            let mut not_object = !bounds.is_empty();
            for bound in &bounds {
                not_object = not_object && is_not_object(cx, env, reason, bound)?;
            }
            not_object
        }
        DefT(
            _,
            deref!(
                NumGeneralT(_)
                    | StrGeneralT(_)
                    | BoolGeneralT
                    | BigIntGeneralT(_)
                    | MixedT(_, _)
                    | NullT(_)
                    | VoidT(_)
                    | SymbolT
                    | UniqueSymbolT(_)
                    | SingletonStrT { .. }
                    | NumericStrKeyT(_)
                    | SingletonNumT { .. }
                    | SingletonBoolT { .. }
                    | SingletonBigIntT { .. }
                    | ArrT(_)
                    | EnumValueT(_)
                    | EnumObjectT { .. }
                    | ReactAbstractComponentT(_)
            ),
        )
        | TemplateLiteralT { .. }
        | StringMappingT { .. } => true,
        _ => false,
    })
}

/// The intersection `l` with its polymorphic members monomorphized, as the `PolyT ~> ConditionalT`
/// rule does to a polymorphic check type; none when `l` has no polymorphic member.
fn monomorphize_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason_op: &Reason,
    l: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let IntersectionT(reason, rep) = l.deref() else {
        return Ok(None);
    };
    let mut members = vec![];
    let mut changed = false;
    for t in rep.members_iter() {
        let ts = helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)?;
        let member = match ts.as_slice() {
            [concrete] => match concrete.deref() {
                DefT(reason_tapp, deref!(PolyT(deref!(PolyTData { tparams, t_out, .. })))) => {
                    Some(implicit_instantiation::kit::run_monomorphize(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason_op,
                        reason_tapp,
                        Vec1::try_from_vec(tparams.to_vec())
                            .expect("should have type parameters: a PolyT has at least one"),
                        t_out,
                    )?)
                }
                IntersectionT(..) => {
                    monomorphize_intersection_members(cx, env, trace, use_op, reason_op, concrete)?
                }
                _ => None,
            },
            _ => None,
        };
        changed = changed || member.is_some();
        members.push(member.unwrap_or_else(|| t.dupe()));
    }
    if !changed {
        return Ok(None);
    }
    let mut members = members.into_iter();
    let rep = rep.ident_map(|t| members.next().unwrap_or_else(|| t.dupe()));
    Ok(Some(Type::new(IntersectionT(reason.dupe(), rep))))
}

/// The part of the member `t` of an intersection that has keys and values: `t` itself, the union
/// of its possible types that are objects, or none.
fn object_part_of_member<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let ts = helpers::possible_concrete_types_for_inspection(cx, env, reason, t)?;
    let mut objects = vec![];
    for t in &ts {
        if !is_not_object(cx, env, reason, t)? {
            objects.push(t.dupe());
        }
    }
    Ok(if objects.len() == ts.len() {
        Some(t.dupe())
    } else if objects.is_empty() {
        None
    } else {
        Some(type_util::union_of_ts(
            type_util::reason_of_t(t).dupe(),
            objects,
            None,
        ))
    })
}

/// Whether two evals are both `M[K]` for the same non-generic instance type `M` and the same
/// generic `K`. Overriding generic methods restate the same indexed access at a new annotation
/// site (e.g. `ev: HTMLElementEventMap[K]` in every `HTML*Element.addEventListener`), so their
/// eval ids differ, and evaluating either one expands `K` to every key of its bound.
fn same_generic_indexed_access<'cx>(
    cx: &mut Context<'cx>,
    (t1, d1): (&Type, &TypeDestructorT),
    (t2, d2): (&Type, &TypeDestructorT),
) -> bool {
    let (
        Destructor::ElementType {
            index_type: deref!(GenericT(g1)),
        },
        Destructor::ElementType {
            index_type: deref!(GenericT(g2)),
        },
    ) = (d1.2.as_ref(), d2.2.as_ref())
    else {
        return false;
    };
    g1.id == g2.id && flow_js_utils::is_same_non_generic_instance_annot(cx, t1, t2)
}

/// Whether evaluating the destructor `d` on `t` would act on one of the walk's `markers`: `t`, or
/// an operand of a spread, is one, or is a union, an intersection or a destructor that does.
fn acts_on_marker(t: &Type, d: &Destructor, markers: &BTreeSet<SubstName>) -> bool {
    reaches_marker(t, markers)
        || matches!(
            d,
            Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _)))
                if todo_rev.iter().any(|operand| matches!(
                    operand,
                    object::spread::Operand::Type(t) if reaches_marker(t, markers)
                ))
        )
}

fn reaches_marker(t: &Type, markers: &BTreeSet<SubstName>) -> bool {
    match t.deref() {
        GenericT(deref!(GenericTData { name, .. })) => markers.contains(name),
        UnionT(_, rep) => rep.members_iter().any(|t| reaches_marker(t, markers)),
        IntersectionT(_, rep) => rep.members_iter().any(|t| reaches_marker(t, markers)),
        EvalT {
            type_, defer_use_t, ..
        } => acts_on_marker(type_, &defer_use_t.2, markers),
        _ => false,
    }
}

/// Whether a member of the intersection `rep` is mapped as an array by a homomorphic mapped type.
fn has_array_member<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    rep: &InterRep,
) -> Result<bool, FlowJsException> {
    for member in rep.members_iter() {
        if maps_as_array(cx, env, reason, member)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a homomorphic mapped type maps `t` as an array: an array or a tuple, a type parameter
/// bounded by one, or an intersection with one.
fn maps_as_array<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
) -> Result<bool, FlowJsException> {
    match possible_concrete_types_for_inspection(cx, env, reason, t)?.as_slice() {
        [t] => match t.deref() {
            DefT(_, deref!(ArrT(_))) => Ok(true),
            GenericT(deref!(GenericTData { bound, .. })) => maps_as_array(cx, env, reason, bound),
            IntersectionT(_, rep) => has_array_member(cx, env, reason, rep),
            _ => Ok(false),
        },
        _ => Ok(false),
    }
}

/// Specializes, without type arguments, a value with a construct signature (or failing that, a
/// `prototype`): it is class-like, so it can be extended, and there is nothing to specialize.
/// `class_sig` specializes the extends clause eagerly, which is where a value that cannot be
/// extended is reported. The instance it contributes to the derived class is worked out by
/// [this_specialize_constructor].
fn specialize_constructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    use_op: &UseOp,
    u: &UseT<Cx>,
    upper: &Cont<Cx>,
) -> Result<(), FlowJsException> {
    let concretize = |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
    };
    if !flow_js_utils::is_inheritable(&concretize, cx, l)? {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            flow_js_utils::incompatible_type_error(
                l,
                IncompatibleUpperData {
                    loc: flow_js_utils::error_message_loc_of_upper(u),
                    kind: flow_js_utils::error_message_kind_of_upper(u),
                },
                Some(use_op.dupe()),
            ),
        )?;
        let any = any_t::make(AnySource::AnyError(None), reason_of_t(l).dupe());
        continue_(cx, env, trace, &any, upper)?;
    } else {
        continue_(cx, env, trace, l, upper)?;
    }
    Ok(())
}

/// Continues a lookup ([LookupTData]) that has not found its property with the next of the types
/// the property may be in instead, such as the next member of an intersection.
fn lookup_in_next_alternative<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    lookup: &LookupTData,
) -> Result<(), FlowJsException> {
    let Some((next, rest)) = lookup.try_ts_on_failure.split_first() else {
        return Ok(());
    };
    rec_flow(
        cx,
        env,
        trace,
        (
            &next.t,
            &UseT::new(LookupT(Box::new(LookupTData {
                try_ts_on_failure: rest.into(),
                chain: lookup.chain.resume(&next.chain),
                ..lookup.clone()
            }))),
        ),
    )
}

/// Where a walk up a prototype chain ([LookupTData], [ExtendsUseTData]) goes from the instance or
/// object `link` it has just searched: up to `next`, with `link` added to the chain. A walk that
/// has passed `link` before has gone around a cycle, and what lies beyond holds nothing it has
/// not seen ([ChainAlternative]): it moves on to the alternatives it has left, as at the end of a
/// chain, and with none left it ends without an answer, as a repeated constraint does. So does a
/// walk that passed `link` on an earlier chain and has alternatives left. Without any, it goes on
/// up, since how the last chain ends decides how the walk ends.
fn chain_next(
    chain: &Chain,
    link: ChainLink,
    reason: &Reason,
    next: &Type,
    alternatives_left: bool,
) -> Option<(Type, Chain)> {
    if chain.contains(&link) || (alternatives_left && chain.passed(&link)) {
        alternatives_left.then(|| {
            (
                Type::new(DefT(reason.dupe(), DefT::new(NullT(NullSource::Normal)))),
                chain.dupe(),
            )
        })
    } else {
        let mut chain = chain.dupe();
        chain.insert(link);
        Some((next.dupe(), chain))
    }
}

/// Extends a value with a construct signature: the instance the derived class inherits from is
/// what the signature returns. TypeScript's [resolveBaseTypesOfClass] does the same, and takes
/// the first signature. Unlike TypeScript, a value with no construct signature falls back to its
/// `prototype`; see [construct_base_instance].
fn this_specialize_constructor<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    r: &Reason,
    this: &Type,
    k: &Cont<Cx>,
) -> Result<(), FlowJsException> {
    let concretize = |cx: &mut Context<'_>, t: &Type, this_t: Option<&Type>| match this_t {
        Some(this_t) => {
            helpers::possible_concrete_types_for_class_extends(cx, env, reason_of_t(t), t, this_t)
        }
        None => helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t),
    };
    match flow_js_utils::construct_base_instance(&concretize, cx, l, this)? {
        Some(base) => continue_repos(cx, env, trace, r, false, &base, k),
        // No instance to inherit after all. The eager specialization of the extends clause has
        // already reported that; carry on with `any` rather than reporting it twice.
        None => {
            let any = any_t::make(AnySource::AnyError(None), reason_of_t(l).dupe());
            continue_repos(cx, env, trace, r, false, &any, k)
        }
    }
}

/// NOTE: Do not call this function directly. Instead, call the wrapper
/// functions `rec_flow`, `join_flow`, or `flow_opt` (described below) inside
/// this module, and the function `flow` outside this module.
///
/// This is a trampoline wrapper that handles tail call optimization for
/// mutually recursive chains in __flow_impl. In OCaml, a `rec_flow` call at
/// the end of a match arm is in tail position and optimized by the compiler.
/// In Rust, we return these as TailCall continuations and process them in a
/// loop to avoid stack overflow.
pub(super) fn __flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (l, u): (&Type, &UseT<Cx>),
    trace: DepthTrace,
) -> Result<(), FlowJsException> {
    let mut tc = __flow_impl(cx, env, (l, u), trace)?;
    let mut env = env.dupe();
    let mut catch_limit: Option<(Type, UseT<Cx>, Reason)> = None;

    // Process tail calls iteratively instead of recursing
    while let Some(tail_call) = tc {
        let (tc_l, tc_u, tc_trace) = match tail_call {
            TailCall::Flow(tc_env, l, u, reason) => {
                env = tc_env;
                catch_limit = Some((l.dupe(), u.dupe(), reason));
                (l, u, DepthTrace::unit_trace())
            }
            TailCall::RecFlow(l, u, t) => (l, u, t),
        };
        match __flow_impl(cx, &env, (&tc_l, &tc_u), tc_trace) {
            Ok(next) => tc = next,
            Err(FlowJsException::LimitExceeded) if let Some((cl, cu, ru)) = catch_limit => {
                // flow() handles LimitExceeded by recording an error and continuing
                let rl = reason_of_t(&cl).dupe();
                let use_op = use_op_of_use_t_for_recursion_limit(&cu);
                let ru = use_op
                    .as_ref()
                    .and_then(flow_js_utils::primary_reason_of_use_op)
                    .unwrap_or(ru);
                let loc = match cu.deref() {
                    UseT(_, _) => pick_recursion_limit_loc(cx, &ru, &rl),
                    _ => pick_recursion_limit_loc(cx, &rl, &ru),
                };
                add_recursion_limit_error(cx, &env, loc, use_op)?;
                break;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn __flow_impl<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (l, u): (&Type, &UseT<Cx>),
    trace: DepthTrace,
) -> Result<Option<TailCall>, FlowJsException> {
    if flow_typing_type::type_util::ground_subtype_use_t(
        &mut |t| flow_js_utils::update_lit_type_from_annot(cx, env, t),
        l,
        u,
    ) {
        print_types_if_verbose(cx, &trace, None, l, u);
        return Ok(None);
    }
    // Fast path: if l is pointer-equal to the Type inside UseT<Cx>, it's trivially l <: l.
    // This must come after ground_subtype_use_t, which has a side effect of recording
    // singleton literal checks needed by implicit instantiation.
    if let UseT(_, t) = u.deref()
        && l.ptr_eq(t)
    {
        return Ok(None);
    }
    if flow_typing_flow_common::flow_cache::flow_constraint::get(
        cx,
        env.restrictive_placeholders(),
        l,
        u,
    ) {
        print_types_if_verbose(cx, &trace, Some("(cached)"), l, u);
        return Ok(None);
    }
    print_types_if_verbose(cx, &trace, None, l, u);

    // limit recursion depth
    recursion_check::check(cx, trace)?;

    // Check if this worker has been told to cancel (or per-file timeout exceeded)
    check_canceled(cx)?;

    // Expect that l is a def type. On the other hand, u may be a use type or a
    // def type: the latter typically when we have annotations.
    if match l.deref() {
        AnyT(_, _) => any_short_circuits(u),
        _ if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l) => {
            handle_bounded(cx, env, trace, reason, &bound, &bounded_id, u)?
        }
        // No solve infers a placeholder.
        PlaceholderT(data @ deref!(PlaceholderTData { .. })) => {
            handle_placeholder(cx, env, trace, data, u)?
        }
        _ => false,
    } {
        return Ok(None);
    }
    if match u.deref() {
        UseT(_, deref!(AnyT(_, _))) => any_use_short_circuits(l),
        UseT(_, deref!(PlaceholderT(_))) if !env.restrictive_placeholders() => {
            any_use_short_circuits(l)
        }
        _ => false,
    } {
        return Ok(None);
    }
    if match l.deref() {
        DefT(_, deref!(EmptyT)) => empty_success(u),
        _ => false,
    } {
        return Ok(None);
    }
    // START OF PATTERN MATCH
    match (l.deref(), u.deref()) {
        // ********
        // * eval *
        // ********
        (EvalT { id: id1, .. }, UseT(_, deref!(EvalT { id: id2, .. }))) if id1 == id2 => {
            if cx.is_verbose() {
                eprintln!("EvalT ~> EvalT fast path");
            }
        }
        (
            EvalT {
                type_: t1,
                defer_use_t: d1,
                ..
            },
            UseT(
                _,
                deref!(EvalT {
                    type_: t2,
                    defer_use_t: d2,
                    ..
                }),
            ),
        ) if same_generic_indexed_access(cx, (t1, d1), (t2, d2)) => {
            if cx.is_verbose() {
                eprintln!("EvalT ~> EvalT same generic indexed access fast path");
            }
        }
        // The walk keeps a destructor that would act on one of its markers: evaluating it would
        // read the bound of the marker, or make a type from it, where the walk takes it apart.
        (
            EvalT {
                type_: t,
                defer_use_t,
                ..
            },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForWalk(markers),
                    collector,
                    ..
                }),
            ),
        ) if acts_on_marker(t, &defer_use_t.2, markers) => {
            collector.add(l.dupe());
        }
        (
            EvalT {
                type_: t,
                defer_use_t,
                id,
            },
            _,
        ) => {
            let TypeDestructorTInner(use_op_prime, reason, d) = defer_use_t.deref();
            let result = eval_helpers::mk_type_destructor(
                cx,
                env,
                trace,
                use_op_prime.dupe(),
                reason,
                t,
                d,
                id.dupe(),
            )?;
            // rec_flow(cx, env, trace, (&result, u))
            // Tail call: in OCaml this is the last call in the match arm
            return Ok(Some(TailCall::RecFlow(
                result,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }
        (
            _,
            UseT(
                use_op,
                deref!(EvalT {
                    type_: t,
                    defer_use_t,
                    id,
                }),
            ),
        ) => {
            let TypeDestructorTInner(use_op_prime, reason, d) = defer_use_t.deref();
            let result = eval_helpers::mk_type_destructor(
                cx,
                env,
                trace,
                use_op_prime.dupe(),
                reason,
                t,
                d,
                id.dupe(),
            )?;
            // rec_flow(cx, env, trace, (&result, &UseT::new(UseTInner::ReposUseT(...))))
            // Tail call: in OCaml this is the last call in the match arm
            return Ok(Some(TailCall::RecFlow(
                result,
                UseT::new(ReposUseT(Box::new(ReposUseTData {
                    reason: reason.dupe(),
                    use_desc: false,
                    use_op: use_op.dupe(),
                    type_: l.dupe(),
                }))),
                DepthTrace::rec_trace(trace),
            )));
        }

        // A this-abstracted instance is concrete once fixed, but it stays abstract where a class
        // extends it, as `this` is the derived class there.
        (
            ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: r,
                    instance: i,
                    is_this: this,
                    subst_name,
                }),
            ),
            ConcretizeT(deref!(ConcretizeTData { kind, .. })),
        ) if !matches!(kind, ConcretizationKind::ConcretizeForClassExtends(_)) => {
            let reason = upper_operation_reason_or(u, r);
            let fixed =
                flow_js_utils::fix_this_instance(cx, reason, r.dupe(), i, *this, subst_name.dupe());
            rec_flow(cx, env, trace, (&fixed, u))?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLowerBounds,
                    collector,
                    ..
                }),
            ),
        ) => match l.deref() {
            OpenT(tvar) => collector.add_including_empty(cx.resolve_tvar(tvar.id() as i32)),
            _ => collector.add_including_empty(l.dupe()),
        },

        // ******************
        // * process X ~> Y *
        // ******************
        (OpenT(tvar1), UseT(use_op, t_upper)) if let OpenT(tvar2) = t_upper.deref() => {
            flow_constraint_nodes(
                cx,
                env,
                trace,
                use_op.dupe(),
                tvar1.id() as i32,
                tvar2.id() as i32,
            )?;
        }
        // ******************
        // * process Y ~> U *
        // ******************
        (OpenT(tvar), _) => {
            let tvar_id = tvar.id() as i32;
            if !match u.deref() {
                // We have some simple tvar id based concretization. Bad cyclic types can only
                // come from indirections through OpenT, most of them are already defended with
                // Flow_js_utils.InvalidCyclicTypeValidation and turned to any, but there are gaps
                // (especially EvalT from type sig), so we defend it again here.
                ConcretizeT(deref!(ConcretizeTData { seen, .. })) => {
                    if seen.contains(&tvar_id) {
                        true
                    } else {
                        seen.insert(tvar_id);
                        false
                    }
                }
                _ => false,
            } {
                let u = if tvar.implicit_type_param().is_some() {
                    type_util::mod_use_op_of_use_t(
                        |op| UseOp::frame(VirtualFrameUseOp::ImplicitTypeParam, op.dupe()),
                        u,
                    )
                } else {
                    u.dupe()
                };
                let (l, u) = flow_constraint_node_to_use(cx, tvar_id, &u);
                return Ok(Some(TailCall::RecFlow(l, u, DepthTrace::rec_trace(trace))));
            }
        }
        // ******************
        // * process L ~> X *
        // ******************
        (_, UseT(use_op, deref!(OpenT(tvar)))) => {
            let (l, u) = flow_type_to_constraint_node(cx, use_op.dupe(), l, tvar.id() as i32);
            return Ok(Some(TailCall::RecFlow(l, u, DepthTrace::rec_trace(trace))));
        }
        // A restrictive check sees a placeholder as rigid: only the placeholder itself flows
        // into it.
        (
            _,
            UseT(use_op, placeholder @ deref!(PlaceholderT(deref!(PlaceholderTData { id, .. })))),
        ) if env.restrictive_placeholders() => {
            if !matches!(
                l.deref(),
                PlaceholderT(deref!(PlaceholderTData {
                    id: lower_id,
                    ..
                })) if lower_id == id
            ) {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_types_error(l, placeholder, use_op.dupe(), None),
                )?;
            }
        }
        // ************************
        // * Eval type destructor *
        // ************************
        (
            _,
            EvalTypeDestructorT(
                deref!(EvalTypeDestructorTData {
                    destructor_use_op,
                    reason,
                    repos,
                    destructor,
                    tout,
                }),
            ),
        ) => {
            let l_repos = match repos {
                None => l.dupe(),
                Some((reason, use_desc)) => {
                    helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?
                }
            };
            eval_destructor(
                cx,
                env,
                trace,
                destructor_use_op.dupe(),
                reason,
                &l_repos,
                destructor,
                tout,
            )?;
        }

        // *************
        // * Subtyping *
        // *************
        (_, UseT(use_op, u_type)) => {
            subtyping_kit::rec_sub_t(cx, env, use_op.dupe(), l, u_type, trace)?;
        }
        // For l.key !== sentinel when sentinel has a union type, don't split the union. This
        // prevents a drastic blowup of cases which can cause perf problems.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSentinelPropTest,
                    collector,
                    ..
                }),
            ),
        )
        | (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForPredicate(
                        PredicateConcretetizerVariant::ConcretizeRHSForLiteralPredicateTest,
                    ),
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForPredicate(
                        PredicateConcretetizerVariant::ConcretizeKeepOptimizedUnions,
                    ),
                    collector,
                    ..
                }),
            ),
        ) if rep.is_optimized_finally() => {
            collector.add(l.dupe());
        }
        (
            UnionT(_, urep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason,
                    kind: ConcretizationKind::ConcretizeForMatchArg {
                        unions,
                        keep_bounded,
                        intersections,
                    },
                    seen,
                    collector,
                }),
            ),
        ) if unions.is_some()
            || matches!(intersections, MatchArgIntersections::RecordOtherMembers(_)) =>
        {
            if let Some(unions) = unions {
                unions.add(l.dupe());
            }
            let union_intersections = match intersections {
                MatchArgIntersections::Keep => MatchArgIntersections::Keep,
                MatchArgIntersections::Reduce | MatchArgIntersections::RecordOtherMembers(_) => {
                    MatchArgIntersections::Reduce
                }
            };
            let member_u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
                reason: reason.dupe(),
                kind: ConcretizationKind::ConcretizeForMatchArg {
                    unions: None,
                    keep_bounded: *keep_bounded,
                    intersections: union_intersections,
                },
                seen: seen.clone(),
                collector: collector.dupe(),
            })));
            flow_all_in_union(cx, env, trace, urep, &member_u)?;
            if let ConcretizeT(member_data) = member_u.deref() {
                seen.extend_seen(&member_data.seen);
            }
        }
        (
            DefT(reason, deref!(RendersT(form, _))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMatchArg { .. },
                    collector,
                    ..
                }),
            ),
        ) if match form.deref() {
            CanonicalRendersForm::IntrinsicRenders(_)
            | CanonicalRendersForm::NominalRenders { .. } => true,
            CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersNormal,
                renders_structural_type,
            } => {
                let types = possible_concrete_types_for_inspection(
                    cx,
                    env,
                    reason,
                    renders_structural_type,
                )?;
                !types.is_empty()
                    && types.iter().all(|t| {
                        matches!(
                            t.deref(),
                            DefT(
                                _,
                                deref!(RendersT(
                                    deref!(
                                        CanonicalRendersForm::IntrinsicRenders(_)
                                            | CanonicalRendersForm::NominalRenders { .. }
                                    ),
                                    _
                                ))
                            )
                        )
                    })
            }
            _ => false,
        } =>
        {
            collector.add(l.dupe());
        }
        // Inspect the actual structural render type for a discarded promise. Exiting through
        // `React.Node` would invent a possible promise even when the payload is just `any`.
        (
            DefT(
                _,
                deref!(RendersT(
                    deref!(CanonicalRendersForm::StructuralRenders {
                        renders_variant: RendersVariant::RendersNormal,
                        renders_structural_type,
                    }),
                    _
                )),
            ),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForUnusedPromiseCheck,
                    ..
                }),
            ),
        ) => {
            rec_flow(cx, env, trace, (renders_structural_type, u))?;
        }
        (UnionT(_, urep), ConcretizeT(..)) => {
            flow_all_in_union(cx, env, trace, urep, u)?;
        }
        (AnnotT(r, t, use_desc), ConcretizeT(..)) => {
            // TODO: directly derive loc and desc from the reason of tvar
            let loc = r.loc().dupe();
            let desc = if *use_desc { Some(r.desc(true)) } else { None };
            let annot_loc = r.annot_loc().map(|l| l.dupe());
            let repos_t =
                helpers::reposition_for_flow(cx, env, Some(trace), loc, desc, annot_loc, t.dupe())?;
            rec_flow(cx, env, trace, (&repos_t, u))?;
        }
        (DefT(reason, deref!(EmptyT)), ConvertEmptyPropsToMixedT(_, collector)) => {
            collector.add(mixed_t::make(reason.dupe()));
        }
        (_, ConvertEmptyPropsToMixedT(_, collector)) => {
            collector.add(l.dupe());
        }
        // ***************
        // * annotations *
        // ***************

        // Special cases where we want to recursively concretize types within the lower bound.
        (
            UnionT(r, rep),
            ReposUseT(
                deref!(ReposUseTData {
                    reason,
                    use_desc,
                    use_op,
                    type_: l_inner,
                }),
            ),
        ) => {
            let rep = {
                let in_implicit = env.in_implicit_instantiation();
                rep.ident_map(false, |t| annot(in_implicit, *use_desc, t))
            };
            let loc = reason.loc().dupe();
            let annot_loc = reason.annot_loc().map(|l| l.dupe());
            let r = r.dupe().reposition_and_opt_annotate(loc, annot_loc);
            let r = if *use_desc {
                r.replace_desc(reason.desc(true).cloned())
            } else {
                r
            };
            rec_flow(
                cx,
                env,
                trace,
                (
                    l_inner,
                    &UseT::new(UseT(use_op.dupe(), Type::new(UnionT(r, rep)))),
                ),
            )?;
        }
        (
            DefT(
                r,
                deref!(RendersT(
                    deref!(CanonicalRendersForm::StructuralRenders {
                        renders_variant,
                        renders_structural_type: deref!(UnionT(_, rep)),
                    }),
                    elem
                )),
            ),
            ReposUseT(
                deref!(ReposUseTData {
                    reason,
                    use_desc,
                    use_op,
                    type_: l_inner,
                }),
            ),
        ) => {
            let rep = {
                let in_implicit = env.in_implicit_instantiation();
                rep.ident_map(false, |t| annot(in_implicit, *use_desc, t))
            };
            let loc = reason.loc().dupe();
            let annot_loc = reason.annot_loc().map(|l| l.dupe());
            let r = r.dupe().reposition_and_opt_annotate(loc, annot_loc);
            let r = if *use_desc {
                r.replace_desc(reason.desc(true).cloned())
            } else {
                r
            };
            rec_flow(
                cx,
                env,
                trace,
                (
                    l_inner,
                    &UseT::new(UseT(
                        use_op.dupe(),
                        Type::new(DefT(
                            r.dupe(),
                            DefT::new(RendersT(
                                Rc::new(CanonicalRendersForm::StructuralRenders {
                                    renders_variant: *renders_variant,
                                    renders_structural_type: Type::new(UnionT(r, rep)),
                                }),
                                elem.dupe(),
                            )),
                        )),
                    )),
                ),
            )?;
        }
        // Waits for a def type to become concrete, repositions it as an upper UseT<Cx>
        // using the stored reason. This can be used to store a reason as it flows
        // through a tvar.
        (
            _,
            ReposUseT(
                deref!(ReposUseTData {
                    reason,
                    use_desc,
                    use_op,
                    type_: l_inner,
                }),
            ),
        ) => {
            let u_repos = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            return Ok(Some(TailCall::RecFlow(
                l_inner.dupe(),
                UseT::new(UseT(use_op.dupe(), u_repos)),
                DepthTrace::rec_trace(trace),
            )));
        }

        // The source component of an annotation flows out of the annotated
        // site to downstream uses.
        (AnnotT(r, t, use_desc), _) => {
            let t = helpers::reposition_reason(cx, env, Some(trace), r, *use_desc, t)?;
            return Ok(Some(TailCall::RecFlow(
                t,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }

        // ******************
        // * Module exports *
        // ******************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForCJSExtractNamedExportsAndTypeExports,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ***************************
        // * optional indexed access *
        // ***************************
        (
            DefT(r, deref!(EmptyT | VoidT(_) | TsVoidT | NullT(_))),
            OptionalIndexedAccessT(deref!(OptionalIndexedAccessTData { tout, .. })),
        ) => {
            tout.add(empty_t::why(r.dupe()));
        }
        (
            UnionT(_, rep),
            OptionalIndexedAccessT(
                deref!(OptionalIndexedAccessTData {
                    use_op,
                    reason,
                    index,
                    tout,
                }),
            ),
        ) => {
            let mut members = rep.members_iter();
            let t0 = members.next().unwrap();
            let t1 = members.next().unwrap();
            let ts: Vec<&Type> = members.collect();
            let mut f = |t: &Type| -> Result<Type, FlowJsException> {
                let member = type_collector::TypeCollector::create();
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        t,
                        &UseT::new(OptionalIndexedAccessT(Box::new(
                            OptionalIndexedAccessTData {
                                use_op: use_op.dupe(),
                                reason: reason.dupe(),
                                index: index.dupe(),
                                tout: member.dupe(),
                            },
                        ))),
                    ),
                )?;
                Ok(tvar_resolver::mk_fully_resolved_of_collector(
                    cx,
                    reason.dupe(),
                    &member,
                ))
            };
            let ft0 = f(t0)?;
            let ft1 = f(t1)?;
            let mut fts_vec = Vec::with_capacity(ts.len());
            for t in ts.iter() {
                fts_vec.push(f(t)?);
            }
            let fts: Rc<[Type]> = fts_vec.into();
            let rep = union_rep::make(None, union_rep::UnionKind::UnknownKind, ft0, ft1, fts);
            tout.add(Type::new(UnionT(reason.dupe(), rep)));
        }
        (
            _,
            OptionalIndexedAccessT(
                deref!(OptionalIndexedAccessTData {
                    use_op,
                    reason,
                    index,
                    tout,
                }),
            ),
        ) if !matches!(l.deref(), IntersectionT(_, _)) => {
            let u_new = match index {
                OptionalIndexedAccessIndex::OptionalIndexedAccessStrLitIndex(name) => {
                    let reason_op = reason.dupe().replace_desc(None);
                    UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        id: None,
                        from_annot: true,
                        skip_optional: false,
                        propref: Box::new(mk_named_prop(reason_op, true, name.dupe())),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                    })))
                }
                OptionalIndexedAccessIndex::OptionalIndexedAccessTypeIndex(key_t) => {
                    UseT::new(GetElemT(Box::new(GetElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        id: None,
                        from_annot: true,
                        skip_optional: false,
                        access_iterables: false,
                        key_loc: None,
                        key_t: key_t.dupe(),
                        tout: tout.dupe(),
                    })))
                }
            };
            rec_flow(cx, env, trace, (l, &u_new))?;
        }
        // ********************
        // * DRO and hooklike *
        // ********************
        // The values of an optional slot: only its type is made read-only (or hook-like).
        (UnionT(..), DeepReadOnlyT(r, collector, dro))
            if let Some(t) = type_util::optional_slot_type(l) =>
        {
            let narrowed = type_collector::TypeCollector::create();
            rec_flow(
                cx,
                env,
                trace,
                (
                    &t,
                    &UseT::new(DeepReadOnlyT(r.dupe(), narrowed.dupe(), dro.clone())),
                ),
            )?;
            let new_t = tvar_resolver::mk_fully_resolved_of_collector(cx, r.dupe(), &narrowed);
            collector.add(type_util::slot_value_t(&new_t, true));
        }
        (UnionT(..), HooklikeT(r, collector)) if let Some(t) = type_util::optional_slot_type(l) => {
            let narrowed = type_collector::TypeCollector::create();
            rec_flow(
                cx,
                env,
                trace,
                (&t, &UseT::new(HooklikeT(r.dupe(), narrowed.dupe()))),
            )?;
            let new_t = tvar_resolver::mk_fully_resolved_of_collector(cx, r.dupe(), &narrowed);
            collector.add(type_util::slot_value_t(&new_t, true));
        }
        (UnionT(reason, rep), DeepReadOnlyT(_, collector, dro)) => {
            if !rep.is_optimized_finally() {
                rep.optimize_enum_only(cx, |cx, ts| {
                    flow_typing_visitors::type_mapper::union_flatten(cx, ts.duped())
                });
            }
            if rep.check_enum().is_some() {
                collector.add(l.dupe());
            } else {
                let dro_union = flow_js_utils::map_union(
                    |cx, trace, t| {
                        let r = type_util::reason_of_t(t);
                        let narrowed = type_collector::TypeCollector::create();
                        rec_flow(
                            cx,
                            env,
                            *trace,
                            (
                                t,
                                &UseT::new(DeepReadOnlyT(r.dupe(), narrowed.dupe(), dro.clone())),
                            ),
                        )?;
                        Ok(tvar_resolver::mk_fully_resolved_of_collector(
                            cx,
                            r.dupe(),
                            &narrowed,
                        ))
                    },
                    cx,
                    &trace,
                    rep,
                    reason.dupe(),
                )?;
                collector.add(dro_union);
            }
        }
        (UnionT(reason, rep), HooklikeT(_, collector)) => {
            if !rep.is_optimized_finally() {
                rep.optimize_enum_only(cx, |cx, ts| {
                    flow_typing_visitors::type_mapper::union_flatten(cx, ts.duped())
                });
            }
            if rep.check_enum().is_some() {
                collector.add(l.dupe());
            } else {
                let hook_union = flow_js_utils::map_union(
                    |cx, trace, t| {
                        let r = type_util::reason_of_t(t);
                        let narrowed = type_collector::TypeCollector::create();
                        rec_flow(
                            cx,
                            env,
                            *trace,
                            (t, &UseT::new(HooklikeT(r.dupe(), narrowed.dupe()))),
                        )?;
                        Ok(tvar_resolver::mk_fully_resolved_of_collector(
                            cx,
                            r.dupe(),
                            &narrowed,
                        ))
                    },
                    cx,
                    &trace,
                    rep,
                    reason.dupe(),
                )?;
                collector.add(hook_union);
            }
        }
        (IntersectionT(reason, rep), DeepReadOnlyT(_, collector, dro)) => {
            let dro_inter = flow_js_utils::map_inter(
                |cx, trace, t| {
                    let r = type_util::reason_of_t(t);
                    let narrowed = type_collector::TypeCollector::create();
                    rec_flow(
                        cx,
                        env,
                        *trace,
                        (
                            t,
                            &UseT::new(DeepReadOnlyT(r.dupe(), narrowed.dupe(), dro.clone())),
                        ),
                    )?;
                    Ok(tvar_resolver::mk_fully_resolved_of_collector(
                        cx,
                        r.dupe(),
                        &narrowed,
                    ))
                },
                cx,
                &trace,
                rep,
                reason.dupe(),
            )?;
            collector.add(dro_inter);
        }
        (DefT(r, deref!(ObjT(o))), DeepReadOnlyT(_, collector, dro)) => {
            let ReactDro(dro_loc, dro_type) = dro;
            let new_flags = Flags {
                react_dro: Some(ReactDro(dro_loc.dupe(), dro_type.clone())),
                ..o.flags.clone()
            };
            let new_obj = ObjType {
                flags: new_flags,
                ..(**o).clone()
            };
            let new_l = Type::new(DefT(r.dupe(), DefT::new(ObjT(Rc::new(new_obj)))));
            collector.add(new_l);
        }
        #[rustfmt::skip]
        (
            DefT(r, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                elem_t,
                elements,
                arity,
                inexact,
                rest,
                strictness_kind,
                literal,
                fresh,
                ..
            })))))),
            DeepReadOnlyT(_, collector, dro),
        ) => {
            let ReactDro(dro_loc, dro_type) = dro;
            let new_l = Type::new(DefT(
                r.dupe(),
                DefT::new(ArrT(Rc::new(TupleAT(Box::new(TupleATData {
                    react_dro: Some(ReactDro(dro_loc.dupe(), dro_type.clone())),
                    elem_t: elem_t.dupe(),
                    elements: elements.dupe(),
                    arity: *arity,
                    inexact: *inexact,
                    rest: rest.dupe(),
                    strictness_kind: *strictness_kind,
                    literal: *literal,
                    fresh: *fresh,
                }))))),
            ));
            collector.add(new_l);
        }
        #[rustfmt::skip]
        (
            DefT(r, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t,
                tuple_view,
                strictness_kind,
                literal,
                fresh,
                ..
            })))))),
            DeepReadOnlyT(_, collector, dro),
        ) => {
            let ReactDro(dro_loc, dro_type) = dro;
            let new_l = Type::new(DefT(
                r.dupe(),
                DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                    react_dro: Some(ReactDro(dro_loc.dupe(), dro_type.clone())),
                    elem_t: elem_t.dupe(),
                    tuple_view: tuple_view.clone(),
                    strictness_kind: *strictness_kind,
                    literal: *literal,
                    fresh: *fresh,
                }))))),
            ));
            collector.add(new_l);
        }
        (
            DefT(
                r,
                deref!(ArrT(deref!(ROArrayAT(deref!(ROArrayATData {
                    elem_t: t,
                    literal,
                    ..
                }))))),
            ),
            DeepReadOnlyT(_, collector, dro),
        ) => {
            let ReactDro(dro_loc, dro_type) = dro;
            let new_l = Type::new(DefT(
                r.dupe(),
                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                    elem_t: t.dupe(),
                    react_dro: Some(ReactDro(dro_loc.dupe(), dro_type.clone())),
                    literal: *literal,
                }))))),
            ));
            collector.add(new_l);
        }
        (DefT(r, deref!(InstanceT(instance))), DeepReadOnlyT(_, collector, react_dro)) => {
            let new_inst = InstType::new(InstTypeInner {
                inst_react_dro: Some(react_dro.clone()),
                ..instance.inst.deref().clone()
            });
            let new_instance = InstanceT::new(InstanceTInner {
                inst: new_inst,
                ..instance.deref().deref().clone()
            });
            let new_l = Type::new(DefT(r.dupe(), DefT::new(InstanceT(Rc::new(new_instance)))));
            collector.add(new_l);
        }
        (DefT(r, deref!(FunT(s, funtype))), HooklikeT(_, collector))
            if funtype.effect_ == ReactEffectType::ArbitraryEffect =>
        {
            let new_funtype = FunType {
                effect_: ReactEffectType::AnyEffect,
                ..(**funtype).clone()
            };
            let new_l = Type::new(DefT(
                r.dupe(),
                DefT::new(FunT(s.dupe(), Rc::new(new_funtype))),
            ));
            collector.add(new_l);
        }
        (
            DefT(
                rp,
                deref!(PolyT(deref!(PolyTData {
                    kind: poly_kind,
                    tparams_loc,
                    tparams,
                    t_out: deref!(DefT(r, deref!(FunT(s, funtype)))),
                    id,
                    strictness_kind,
                }))),
            ),
            HooklikeT(_, collector),
        ) if funtype.effect_ == ReactEffectType::ArbitraryEffect => {
            let new_funtype = FunType {
                effect_: ReactEffectType::AnyEffect,
                ..(**funtype).clone()
            };
            let new_t_out = Type::new(DefT(
                r.dupe(),
                DefT::new(FunT(s.dupe(), Rc::new(new_funtype))),
            ));
            let new_l = Type::new(DefT(
                rp.dupe(),
                DefT::new(PolyT(Box::new(PolyTData {
                    kind: *poly_kind,
                    tparams_loc: tparams_loc.dupe(),
                    tparams: tparams.dupe(),
                    t_out: new_t_out,
                    id: id.dupe(),
                    strictness_kind: *strictness_kind,
                }))),
            ));
            collector.add(new_l);
        }
        (
            DefT(
                r,
                deref!(
                    ObjT(
                        obj @ deref!(ObjType {
                            call_t: Some(id),
                            ..
                        }),
                    )
                ),
            ),
            HooklikeT(_, collector),
        ) => {
            let call_t = cx.find_call(*id);
            let t = match call_t.deref() {
                DefT(rf, deref!(FunT(s, funtype)))
                    if funtype.effect_ == ReactEffectType::ArbitraryEffect =>
                {
                    let call = Type::new(DefT(
                        rf.dupe(),
                        DefT::new(FunT(
                            s.dupe(),
                            Rc::new(FunType {
                                effect_: ReactEffectType::AnyEffect,
                                ..(**funtype).clone()
                            }),
                        )),
                    ));
                    let new_id = cx.make_call_prop(call);
                    Type::new(DefT(
                        r.dupe(),
                        DefT::new(ObjT(Rc::new(ObjType {
                            call_t: Some(new_id),
                            ..(**obj).clone()
                        }))),
                    ))
                }
                DefT(
                    rp,
                    deref!(PolyT(deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams,
                        t_out: deref!(DefT(rf, deref!(FunT(s, funtype)))),
                        id: poly_id,
                        strictness_kind,
                    }))),
                ) if funtype.effect_ == ReactEffectType::ArbitraryEffect => {
                    let new_funtype = FunType {
                        effect_: ReactEffectType::AnyEffect,
                        ..(**funtype).clone()
                    };
                    let new_t_out = Type::new(DefT(
                        rf.dupe(),
                        DefT::new(FunT(s.dupe(), Rc::new(new_funtype))),
                    ));
                    let call = Type::new(DefT(
                        rp.dupe(),
                        DefT::new(PolyT(Box::new(PolyTData {
                            kind: *poly_kind,
                            tparams_loc: tparams_loc.dupe(),
                            tparams: tparams.dupe(),
                            t_out: new_t_out,
                            id: poly_id.dupe(),
                            strictness_kind: *strictness_kind,
                        }))),
                    ));
                    let new_id = cx.make_call_prop(call);
                    Type::new(DefT(
                        r.dupe(),
                        DefT::new(ObjT(Rc::new(ObjType {
                            call_t: Some(new_id),
                            ..(**obj).clone()
                        }))),
                    ))
                }
                _ => l.dupe(),
            };
            collector.add(t);
        }
        (
            IntersectionT(_, _) | NominalT { .. },
            DeepReadOnlyT(_, collector, _) | HooklikeT(_, collector),
        ) => {
            collector.add(l.dupe());
        }
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            DeepReadOnlyT(_, collector, _) | HooklikeT(_, collector),
        ) => {
            collector.add(l.dupe());
        }
        // A polymorphic type becomes the bound of a generic or opaque type as it is, without
        // being instantiated.
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            SealGenericT(
                deref!(SealGenericTData {
                    bounded_id,
                    cont,
                    ..
                }),
            ),
        ) => {
            let sealed = bounded_id.with_bound(reason_of_t(l).dupe(), l.dupe());
            continue_(cx, env, trace, &sealed, cont)?;
        }
        (
            DefT(r, deref!(InstanceT(instance))),
            GetKeysT { .. }
            | GetValuesT { .. }
            | GetDictValuesT { .. }
            | CallT(..)
            | LookupT(..)
            | SetPropT(..)
            | GetPropT(..)
            | MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: _,
                    prop_reason: _,
                    propref: _,
                    method_action: _,
                }),
            )
            | ObjRestT(_, _, _, _, _)
            | SetElemT(..)
            | GetElemT(..)
            | CallElemT(..),
        ) if let inst = &instance.inst
            && let Some(ReactDro(dro_loc, dro_type)) = inst.inst_react_dro.as_ref()
            && inst.type_args.len() == 2
            && flow_js_utils::is_builtin_class_id("Map", inst.class_id.dupe(), cx) =>
        {
            let (_, _, key_t, _) = &inst.type_args[0];
            let (_, _, val_t, _) = &inst.type_args[1];

            match u.deref() {
                MethodT(
                    deref!(MethodTData {
                        use_op,
                        reason: _,
                        prop_reason: reason,
                        propref: deref!(PropRef::Named { name, .. }),
                        method_action: _,
                    }),
                ) if matches!(name.as_str_opt(), Some("clear" | "delete" | "set")) => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                use_op.dupe(),
                            ),
                        })),
                    )?;
                }
                GetPropT(
                    deref!(data @ GetPropTData {
                        propref: deref!(PropRef::Named { name, .. }),
                        ..
                    }),
                ) if matches!(name.as_str_opt(), Some("clear" | "delete" | "set")) => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: data.reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                data.use_op.dupe(),
                            ),
                        })),
                    )?;
                }
                _ => {
                    let key_t = mk_react_dro(
                        cx,
                        unknown_use(),
                        ReactDro(dro_loc.dupe(), dro_type.clone()),
                        key_t.dupe(),
                    );
                    let val_t = mk_react_dro(
                        cx,
                        unknown_use(),
                        ReactDro(dro_loc.dupe(), dro_type.clone()),
                        val_t.dupe(),
                    );
                    let ro_map = get_builtin_typeapp(
                        cx,
                        env,
                        r,
                        Some(true),
                        "$ReadOnlyMap",
                        vec![key_t, val_t],
                    );
                    let dro_loc = dro_loc.dupe();
                    let dro_type = dro_type.clone();
                    let new_u = type_util::mod_use_op_of_use_t(
                        |use_op: &UseOp| {
                            UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                use_op.dupe(),
                            )
                        },
                        u,
                    );
                    rec_flow(cx, env, trace, (&ro_map, &new_u))?;
                }
            }
        }
        (
            DefT(r, deref!(InstanceT(instance))),
            GetKeysT { .. }
            | GetValuesT { .. }
            | GetDictValuesT { .. }
            | CallT(..)
            | LookupT(..)
            | SetPropT(..)
            | GetPropT(..)
            | MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: _,
                    prop_reason: _,
                    propref: _,
                    method_action: _,
                }),
            )
            | ObjRestT(_, _, _, _, _)
            | SetElemT(..)
            | GetElemT(..)
            | CallElemT(..),
        ) if let inst = &instance.inst
            && let Some(ReactDro(dro_loc, dro_type)) = inst.inst_react_dro.as_ref()
            && inst.type_args.len() == 1
            && flow_js_utils::is_builtin_class_id("Set", inst.class_id.dupe(), cx) =>
        {
            let (_, _, elem_t, _) = &inst.type_args[0];
            match u.deref() {
                MethodT(
                    deref!(MethodTData {
                        use_op,
                        reason: _,
                        prop_reason: reason,
                        propref: deref!(PropRef::Named { name, .. }),
                        method_action: _,
                    }),
                ) if matches!(name.as_str_opt(), Some("add" | "clear" | "delete")) => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                use_op.dupe(),
                            ),
                        })),
                    )?;
                }
                GetPropT(
                    deref!(data @ GetPropTData {
                        propref: deref!(PropRef::Named { name, .. }),
                        ..
                    }),
                ) if matches!(name.as_str_opt(), Some("add" | "clear" | "delete")) => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: data.reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                data.use_op.dupe(),
                            ),
                        })),
                    )?;
                }
                _ => {
                    let elem_t = mk_react_dro(
                        cx,
                        unknown_use(),
                        ReactDro(dro_loc.dupe(), dro_type.clone()),
                        elem_t.dupe(),
                    );
                    let ro_set =
                        get_builtin_typeapp(cx, env, r, Some(true), "$ReadOnlySet", vec![elem_t]);
                    let dro_loc = dro_loc.dupe();
                    let dro_type = dro_type.clone();
                    let new_u = type_util::mod_use_op_of_use_t(
                        |use_op: &UseOp| {
                            UseOp::frame(
                                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))),
                                use_op.dupe(),
                            )
                        },
                        u,
                    );
                    rec_flow(cx, env, trace, (&ro_set, &new_u))?;
                }
            }
        }
        // ***************
        // * maybe types *
        // ***************

        // `FilterMaybeT` drops `null` and `undefined` (and TypeScript's `void` unless kept).
        (DefT(r, deref!(NullT(_) | VoidT(_))), FilterMaybeT(_, tout, _))
        | (DefT(r, deref!(TsVoidT)), FilterMaybeT(_, tout, false)) => {
            tout.add(empty_t::why(r.dupe()));
        }
        (
            DefT(r, deref!(MixedT(MixedFlavor::MixedEverything, source))),
            FilterMaybeT(_, tout, _),
        ) => {
            tout.add(Type::new(DefT(
                r.dupe(),
                DefT::new(MixedT(MixedFlavor::MixedNonMaybe, *source)),
            )));
        }
        (DefT(_, deref!(EmptyT)), FilterMaybeT(_, tout, _)) => {
            tout.add(l.dupe());
        }

        // ******************
        // * optional types *
        // ******************

        // `FilterOptionalT` drops `undefined` (and TypeScript's `void` unless kept).
        (DefT(r, deref!(VoidT(_))), FilterOptionalT(_, tout, _))
        | (DefT(r, deref!(TsVoidT)), FilterOptionalT(_, tout, false)) => {
            tout.add(empty_t::why(r.dupe()));
        }
        // The values of an optional slot: dropping `undefined` leaves the slot's type.
        (UnionT(..), FilterMaybeT(..) | FilterOptionalT(..))
            if let Some(t) = type_util::optional_slot_type(l) =>
        {
            rec_flow(cx, env, trace, (&t, u))?;
        }
        // Otherwise `undefined` and the slot's type flow on their own, except where the values
        // are repositioned or resolved whole, or meet a conditional type that does not
        // distribute over them.
        (UnionT(_, rep), _)
            if type_util::optional_slot_type(l).is_some()
                && !matches!(
                    u.deref(),
                    ReposLowerT { .. } | ResolveUnionT(..) | ObjKitT(..)
                )
                && match u.deref() {
                    ConditionalT(
                        deref!(ConditionalTData {
                            distributive_tparam_name,
                            ..
                        }),
                    ) => distributive_tparam_name.is_some(),
                    _ => true,
                } =>
        {
            for t in rep.members_iter() {
                rec_flow(cx, env, trace, (t, u))?;
            }
        }
        // *********************
        // * type applications *
        // *********************
        (
            TypeAppT(
                deref!(TypeAppTData {
                    reason: reason_tapp,
                    type_: c,
                    targs: ts,
                    ..
                }),
            ),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForClassExtends(this_t),
                    ..
                }),
            ),
        ) => {
            let reason_op = upper_operation_reason_or(u, reason_tapp);
            FlowJs::instantiate_this_class_with_env(
                cx,
                env,
                trace,
                &reason_op,
                reason_tapp,
                c,
                Some(ts.dupe()),
                this_t,
                ThisTypeAppKind::Value,
                &Cont::Upper(Box::new(u.dupe())),
            )?;
        }
        // A class's construct signature returns its this-abstracted instance, which the
        // derived class's `this` specializes as when the class is extended directly.
        (
            ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: inst_r,
                    instance: i,
                    subst_name,
                    ..
                }),
            ),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForClassExtends(this_t),
                    ..
                }),
            ),
        ) => {
            let def_t =
                flow_js_utils::this_specialize_instance(cx, l, inst_r, i, subst_name, this_t);
            rec_flow(cx, env, trace, (&def_t, u))?;
        }
        (
            ThisTypeAppT(
                deref!(ThisTypeAppTData {
                    reason: reason_tapp,
                    this_t: this,
                    type_: c,
                    targs: ts,
                    kind,
                }),
            ),
            _,
        ) => {
            let reason_op = upper_operation_reason_or(u, reason_tapp);
            let seen = match u.deref() {
                ConcretizeT(deref!(ConcretizeTData { seen, .. })) => Some(seen),
                _ => None,
            };
            if !seen.is_some_and(|seen| seen.is_expanding_type_app(l)) {
                if let Some(seen) = seen {
                    seen.push_expanding_type_app(l.dupe());
                }
                let result = FlowJs::instantiate_this_class_with_env(
                    cx,
                    env,
                    trace,
                    &reason_op,
                    reason_tapp,
                    c,
                    ts.dupe(),
                    this,
                    *kind,
                    &Cont::Upper(Box::new(u.dupe())),
                );
                if let Some(seen) = seen {
                    seen.pop_expanding_type_app();
                }
                result?;
            }
        }
        (
            TypeAppT(..),
            ReposLowerT {
                reason,
                use_desc,
                use_t: inner_u,
            },
        ) => {
            let repos = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos, inner_u))?;
        }
        (
            TypeAppT(
                deref!(TypeAppTData {
                    reason: reason_tapp,
                    use_op,
                    type_,
                    targs,
                    from_value,
                    use_desc,
                    strictness_kind,
                }),
            ),
            MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: reason_op,
                    prop_reason: _,
                    propref: _,
                    method_action: _,
                }),
            )
            | PrivateMethodT(
                deref!(PrivateMethodTData {
                    use_op: _,
                    reason: reason_op,
                    prop_reason: _,
                    name: _,
                    class_bindings: _,
                    static_: _,
                    method_action: _,
                }),
            ),
        ) => {
            let t = mk_typeapp_instance_annot(
                cx,
                env,
                Some(trace),
                use_op.dupe(),
                reason_op,
                reason_tapp,
                *from_value,
                Some(*use_desc),
                type_,
                targs.dupe(),
                *strictness_kind,
            )?;
            rec_flow(cx, env, trace, (&t, u))?;
        }
        // This is the second step in checking a TypeAppT ~> TypeAppT.
        // The first step is in subtyping_kit.rs, and concretizes the c (the
        // `type_` field) for our upper bound TypeAppT.
        //
        // When we have done that, then we want to concretize the lower bound. We
        // flip all our arguments to ConcretizeTypeAppsT and set the final element
        // to false to signal that we have concretized the upper bound's c.
        //
        // If the upper bound's c is not a PolyT then we will fall down to an
        // incompatible use error.
        (
            DefT(_, deref!(PolyT(_))),
            ConcretizeTypeAppsT(
                use_op,
                deref!((ts2, fv2, op2, r2, s2)),
                deref!((c1, ts1, fv1, op1, r1, s1)),
                true,
            ),
        ) => {
            let c2 = l.dupe();
            rec_flow(
                cx,
                env,
                trace,
                (
                    c1,
                    &UseT::new(ConcretizeTypeAppsT(
                        use_op.dupe(),
                        Box::new((ts1.dupe(), *fv1, op1.dupe(), r1.dupe(), *s1)),
                        Box::new((c2, ts2.dupe(), *fv2, op2.dupe(), r2.dupe(), *s2)),
                        false,
                    )),
                ),
            )?;
        }
        // When we have concretized the c for our lower bound TypeAppT then we can
        // finally run our TypeAppT ~> TypeAppT logic. If we have referentially the
        // same PolyT for each TypeAppT then we want to check the type arguments only,
        // by the variance of the type parameters under the strictness that the
        // applications produce, as long as those are the variances of the PolyT: a
        // TypeScript alias is only covariant in a type parameter that declares no
        // variance if the parameter occurs covariantly in it. Applications with the
        // same type arguments are the same type whatever the variances. Otherwise we
        // want to expand our TypeAppTs and compare the expanded results.
        //
        // If the lower bound's c is not a PolyT then we will fall down to an
        // incompatible use error.
        //
        // The upper bound's c should always be a PolyT here since we could not have
        // made it here if it was not given the logic of our earlier case.
        (
            DefT(
                _,
                deref!(
                    PolyT(
                        poly1 @ deref!(PolyTData {
                            tparams_loc: tparams_loc1,
                            tparams: xs1,
                            t_out: t1,
                            id: id1,
                            strictness_kind: lower_strictness_kind,
                            ..
                        }),
                    )
                ),
            ),
            ConcretizeTypeAppsT(
                use_op,
                deref!((ts1, fv1, op1, r1, s1)),
                deref!((
                    deref!(DefT(
                        _,
                        deref!(PolyT(deref!(PolyTData {
                            tparams_loc: tparams_loc2,
                            tparams: xs2,
                            t_out: t2,
                            id: id2,
                            strictness_kind: upper_strictness_kind,
                            ..
                        })))
                    )),
                    ts2,
                    fv2,
                    op2,
                    r2,
                    s2,
                )),
                false,
            ),
        ) => {
            if id1 == id2
                && ts1.len() == ts2.len()
                && !flow_js_utils::wraps_utility_type(cx, t1)
                && fv1 == fv2
                && (check_polarity::ts_alias_noncovariant_type_params(cx, poly1)?.is_empty()
                    || ts1
                        .iter()
                        .zip(ts2.iter())
                        .all(|(a, b)| concrete_type_eq::eq_with_env(cx, env, a, b)))
            {
                let targs: Vec<_> = ts1
                    .iter()
                    .zip(ts2.iter())
                    .map(|(t1, t2)| (t1.dupe(), t2.dupe()))
                    .collect();
                let lower_strictness_kind =
                    type_subst::type_app_join(t1, *s1).join(*lower_strictness_kind);
                let upper_strictness_kind =
                    type_subst::type_app_join(t1, *s2).join(*upper_strictness_kind);
                type_app_variance_check(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    r1,
                    r2,
                    Some(t1),
                    targs,
                    tparams_loc1.dupe(),
                    &Vec1::try_from_vec(xs1.to_vec()).unwrap(),
                    lower_strictness_kind.join(upper_strictness_kind),
                )?;
            } else {
                let (op1_eff, op2_eff) = match root_of_use_op(use_op) {
                    RootUseOp::UnknownUse => (op1.dupe(), op2.dupe()),
                    _ => (use_op.dupe(), use_op.dupe()),
                };
                let t1_inst = mk_typeapp_instance_of_poly(
                    cx,
                    env,
                    trace,
                    op2_eff,
                    r2,
                    r1,
                    *fv1,
                    id1.dupe(),
                    tparams_loc1.dupe(),
                    Vec1::try_from_vec(xs1.to_vec()).unwrap(),
                    t1,
                    ts1.dupe(),
                    *s1,
                )?;
                let t2_inst = mk_typeapp_instance_of_poly(
                    cx,
                    env,
                    trace,
                    op1_eff,
                    r1,
                    r2,
                    *fv2,
                    id2.dupe(),
                    tparams_loc2.dupe(),
                    Vec1::try_from_vec(xs2.to_vec()).unwrap(),
                    t2,
                    ts2.dupe(),
                    *s2,
                )?;
                rec_flow(
                    cx,
                    env,
                    trace,
                    (&t1_inst, &UseT::new(UseT(use_op.dupe(), t2_inst))),
                )?;
            }
        }
        (
            TypeAppT(
                deref!(TypeAppTData {
                    reason: reason_tapp,
                    use_op,
                    type_,
                    targs,
                    from_value,
                    use_desc: _,
                    strictness_kind,
                }),
            ),
            _,
        ) => {
            let reason_op = upper_operation_reason_or(u, reason_tapp);
            // Concretization bypasses the constraint cache, each expansion is wrapped in a
            // fresh tvar, and the expansion stack only counts growing targs, so an
            // application reappearing within its own expansion (e.g. `type T<X> = T<X>`)
            // would otherwise be expanded until the recursion limit.
            let seen = match u.deref() {
                ConcretizeT(deref!(ConcretizeTData { seen, .. })) => Some(seen),
                _ => None,
            };
            if !seen.is_some_and(|seen| seen.is_expanding_type_app(l))
                && let Some(env) = instantiation_utils::type_app_expansion::push_unless_loop(
                    cx,
                    env,
                    type_app_expansion::Bound::Lower,
                    type_,
                    targs,
                )
            {
                let env = &env;
                if let Some(seen) = seen {
                    seen.push_expanding_type_app(l.dupe());
                }
                let result = mk_typeapp_instance_annot(
                    cx,
                    env,
                    Some(trace),
                    use_op.dupe(),
                    &reason_op,
                    reason_tapp,
                    *from_value,
                    None,
                    type_,
                    targs.dupe(),
                    *strictness_kind,
                )
                .and_then(|t| rec_flow(cx, env, trace, (&t, u)));
                if let Some(seen) = seen {
                    seen.pop_expanding_type_app();
                }
                result?;
            }
        }
        // Concretize types for type inspection purpose up to this point. The rest are
        // recorded as lower bound to the target tvar.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForImportsExports,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // unwrap namespace type into object type, drop all information about types in the namespace
        (NamespaceT(ns), GetPropT(deref!(data @ GetPropTData { .. })))
            if ns.namespace_symbol.kind() == flow_common::flow_symbol::SymbolKind::SymbolModule
                && let VirtualUseOpInner::Op(VirtualRootUseOp::GetProperty(prop_reason)) =
                    data.use_op.deref() =>
        {
            let new_u = UseT::new(GetPropT(Box::new(GetPropTData {
                use_op: UseOp::op(VirtualRootUseOp::GetExport(prop_reason.clone())),
                reason: data.reason.dupe(),
                id: data.id,
                from_annot: data.from_annot,
                skip_optional: data.skip_optional,
                propref: data.propref.clone(),
                tout: data.tout.clone(),
                hint: data.hint.clone(),
            })));
            rec_flow(cx, env, trace, (&ns.values_type, &new_u))?;
        }
        // Preserve a TS enum namespace through inspection-concretization so that
        // ValueToTypeReferenceTransform can turn it into the union of member
        // literals (see run_on_concrete_type). Without this, the generic unwrap
        // below would strip it to its values_type before the conversion runs.
        (
            NamespaceT(ns),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForInspection
                        | ConcretizationKind::ConcretizeForWalk(_)
                        | ConcretizationKind::ConcretizeForClassExtends(_),
                    collector,
                    ..
                }),
            ),
        ) if flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol) => {
            collector.add(l.dupe());
        }
        // unwrap namespace type into object type, drop all information about types in the namespace
        (NamespaceT(ns), u_inner)
            if !(matches!(u_inner, ValueToTypeReferenceT(..))
                && flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol)) =>
        {
            rec_flow(cx, env, trace, (&ns.values_type, u))?;
        }

        // ***************************************
        // * transform values to type references *
        // ***************************************
        (
            DefT(
                reason_tapp,
                deref!(PolyT(deref!(PolyTData {
                    tparams_loc,
                    tparams: ids,
                    t_out,
                    id,
                    ..
                }))),
            ),
            ValueToTypeReferenceT(
                deref!(ValueToTypeReferenceTData {
                    use_op,
                    reason: reason_op,
                    strictness_kind,
                    ..
                }),
            ),
        ) if !ids.is_empty() && ids.iter().all(|tp| tp.default.is_some()) => {
            // Treat missing type args the same as empty type args (Foo = Foo<>) when all
            // parameters have defaults. Otherwise, fall through to EMissingTypeArgs.
            let t = FlowJs::mk_typeapp_of_poly_with_env(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason_op,
                reason_tapp,
                id.dupe(),
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t_out,
                Rc::from([]),
                *strictness_kind,
            )?;
            rec_flow(cx, env, trace, (&t, u))?;
        }
        (
            _,
            ValueToTypeReferenceT(
                deref!(ValueToTypeReferenceTData {
                    use_op,
                    reason: reason_op,
                    kind: type_t_kind,
                    from_typeapp,
                    strictness_kind: _,
                    this_t,
                    tout,
                }),
            ),
        ) => {
            let t =
                flow_js_utils::value_to_type_reference_transform::run_on_concrete_type_with_env(
                    cx,
                    env,
                    use_op.dupe(),
                    reason_op,
                    *type_t_kind,
                    *from_typeapp,
                    this_t.as_ref(),
                    l.dupe(),
                )?;
            tout.add(t);
        }

        // **********************
        // *    opaque types    *
        // **********************

        // Repositioning should happen before opaque types are considered so that we can
        // have the "most recent" location when we do look at the opaque type
        (
            NominalT { .. },
            ReposLowerT {
                reason,
                use_desc,
                use_t: inner_u,
            },
        ) => {
            let repos = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos, inner_u))?;
        }

        // An opaque indexer key goes to `ToStringT`, like every key that is not
        // a `unique symbol`. It is re-dispatched here rather than at the general
        // `GetKeysDictKeyT` rule, which sits past the point where an opaque type
        // is unwrapped to its underlying type or supertype: the rules just below
        // are what keep the opaque type itself in the key set.
        (NominalT { .. }, GetKeysDictKeyT { reason, t_out, .. }) => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(ToStringT {
                        orig_t: None,
                        reason: reason.dupe(),
                        t_out: t_out.clone(),
                    }),
                ),
            )?;
        }

        // Store the opaque type when doing `ToStringT`, so we can use that
        // rather than just `string` if the underlying is `string`.
        (
            NominalT {
                reason: _,
                nominal_type,
            },
            ToStringT {
                orig_t: _,
                reason: to_string_reason,
                t_out,
            },
        ) if let nominal::Id::UserDefinedOpaqueTypeId(
            deref!(nominal::UserDefinedOpaqueTypeIdData(nominal_id, _)),
        ) = &nominal_type.nominal_id
            && nominal_id.0.source() == Some(cx.file())
            && let nominal::UnderlyingT::OpaqueWithLocal { t } = &nominal_type.underlying_t =>
        {
            rec_flow(
                cx,
                env,
                trace,
                (
                    t,
                    &UseT::new(ToStringT {
                        orig_t: Some(l.dupe()),
                        reason: to_string_reason.dupe(),
                        t_out: t_out.clone(),
                    }),
                ),
            )?;
        }
        (
            NominalT {
                reason: _,
                nominal_type,
            },
            ToStringT {
                orig_t: _,
                reason: to_string_reason,
                t_out,
            },
        ) if let nominal::Id::UserDefinedOpaqueTypeId(_) = &nominal_type.nominal_id
            && let nominal::UnderlyingT::CustomError(
                deref!(nominal::CustomErrorData {
                    t,
                    custom_error_loc: _,
                }),
            ) = &nominal_type.underlying_t =>
        {
            rec_flow(
                cx,
                env,
                trace,
                (
                    t,
                    &UseT::new(ToStringT {
                        orig_t: Some(l.dupe()),
                        reason: to_string_reason.dupe(),
                        t_out: t_out.clone(),
                    }),
                ),
            )?;
        }

        // `ReadOnly`, `Partial`, and `Required` map the elements of a generalized tuple type
        // directly so trailing elements after a rest or variadic spread are kept (and, for
        // `Partial`, optional elements after a rest collapse into the rest element as in
        // TypeScript).
        (
            NominalT {
                reason: lreason,
                nominal_type,
            },
            ObjKitT(use_op, reason_op, resolve_tool, tool, tout),
        ) if let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
            data,
        )) = &nominal_type.nominal_id
            && matches!(
                resolve_tool.as_ref(),
                object::ResolveTool::Resolve(object::Resolve::Next)
            )
            && matches!(
                tool.as_ref(),
                object::Tool::ReadOnly | object::Tool::Partial | object::Tool::Required
            ) =>
        {
            #[derive(Clone, Copy)]
            enum TupleObjTool {
                ReadOnly,
                Partial,
                Required,
            }
            let tuple_tool = match tool.as_ref() {
                object::Tool::ReadOnly => TupleObjTool::ReadOnly,
                object::Tool::Partial => TupleObjTool::Partial,
                _ => TupleObjTool::Required,
            };
            let (strictness_kind, literal) = generic_tuple_meta(nominal_type);
            let mapped = data
                .elements
                .iter()
                .zip(nominal_type.nominal_type_args.iter())
                .map(
                    |(item, (_, r, t, _))| -> Result<SpreadTupleItem, FlowJsException> {
                        Ok(match (tuple_tool, item) {
                            (
                                TupleObjTool::ReadOnly,
                                nominal::GenericTupleElement::Element { name, optional, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: Polarity::Positive,
                                optional: *optional,
                            }),
                            (TupleObjTool::ReadOnly, nominal::GenericTupleElement::Rest { .. }) => {
                                SpreadTupleItem::Rest {
                                    t: t.dupe(),
                                    polarity: Polarity::Positive,
                                }
                            }
                            (
                                TupleObjTool::ReadOnly,
                                nominal::GenericTupleElement::Variadic { .. },
                            ) => SpreadTupleItem::Variadic {
                                t: t.dupe(),
                                polarity: Polarity::Positive,
                            },
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Element { name, polarity, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: *polarity,
                                optional: true,
                            }),
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Rest { polarity },
                            ) => SpreadTupleItem::Rest {
                                t: type_util::union_of_ts(
                                    r.dupe(),
                                    vec![t.dupe(), void::why(r.dupe())],
                                    None,
                                ),
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Variadic { polarity },
                            ) => SpreadTupleItem::Variadic {
                                t: flow_cache::eval::id(
                                    cx,
                                    t.dupe(),
                                    TypeDestructorT::new(TypeDestructorTInner(
                                        use_op.dupe(),
                                        r.dupe(),
                                        Rc::new(Destructor::PartialType),
                                    )),
                                ),
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Element { name, polarity, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: *polarity,
                                optional: false,
                            }),
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Rest { polarity },
                            ) => SpreadTupleItem::Rest {
                                t: filter_optional_with_env(cx, env, reason_op, t)?,
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Variadic { polarity },
                            ) => SpreadTupleItem::Variadic {
                                t: flow_cache::eval::id(
                                    cx,
                                    t.dupe(),
                                    TypeDestructorT::new(TypeDestructorTInner(
                                        use_op.dupe(),
                                        r.dupe(),
                                        Rc::new(Destructor::RequiredType),
                                    )),
                                ),
                                polarity: *polarity,
                            },
                        })
                    },
                )
                .collect::<Result<Vec<_>, _>>()?;
            let result =
                build_tuple_from_items(cx, env, use_op, lreason, mapped, strictness_kind, literal)?;
            tout.add(result);
        }

        // Use the upper bound of NominalT if it's available, for operations that must be
        // performed on some concretized types. Object kit resolves an `ExactObjectType` itself,
        // to keep it exact.
        (NominalT { nominal_type, .. }, ObjKitT { .. })
            if let Some(t) = nominal_type.upper_t.as_ref()
                && nominal_type.nominal_id != nominal::Id::ExactObjectType =>
        {
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || u.dupe(),
                |cx| rec_flow(cx, env, trace, (t, u)),
            )?;
        }
        (
            NominalT { nominal_type, .. },
            ReactKitT(
                deref!(ReactKitTData {
                    use_op: _,
                    reason: _,
                    tool: _,
                }),
            ),
        ) if let Some(t) = nominal_type.upper_t.as_ref() => {
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || u.dupe(),
                |cx| rec_flow(cx, env, trace, (t, u)),
            )?;
        }
        // Store the opaque type when doing `ToStringT`, so we can use that
        // rather than just `string` if the supertype is `string`
        (
            NominalT { nominal_type, .. },
            ToStringT {
                orig_t: _,
                reason: to_string_reason,
                t_out,
            },
        ) if let Some(t) = nominal_type.upper_t.as_ref() => {
            let mk_u = || {
                UseT::new(ToStringT {
                    orig_t: None,
                    reason: to_string_reason.dupe(),
                    t_out: t_out.clone(),
                })
            };
            FlowJs::flow_upper_bound_unless_cycle(cx, env, l, mk_u, |cx| {
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        t,
                        &UseT::new(ToStringT {
                            orig_t: Some(l.dupe()),
                            reason: to_string_reason.dupe(),
                            t_out: t_out.clone(),
                        }),
                    ),
                )
            })?;
        }
        // If the type is still in the same file it was defined, we allow it to
        // expose its underlying type information
        (NominalT { nominal_type, .. }, _)
            if let nominal::Id::UserDefinedOpaqueTypeId(
                deref!(nominal::UserDefinedOpaqueTypeIdData(nominal_id, _)),
            ) = &nominal_type.nominal_id
                && nominal_id.0.source() == Some(cx.file())
                && let nominal::UnderlyingT::OpaqueWithLocal { t } = &nominal_type.underlying_t =>
        {
            rec_flow(cx, env, trace, (t, u))?;
        }
        (NominalT { nominal_type, .. }, _)
            if let nominal::Id::UserDefinedOpaqueTypeId(
                deref!(nominal::UserDefinedOpaqueTypeIdData(_, _)),
            ) = &nominal_type.nominal_id
                && let nominal::UnderlyingT::CustomError(
                    deref!(nominal::CustomErrorData {
                        t,
                        custom_error_loc: _,
                    }),
                ) = &nominal_type.underlying_t =>
        {
            rec_flow(cx, env, trace, (t, u))?;
        }

        // *****************************************************
        // * keys (NOTE: currently we only support string keys *
        // *****************************************************
        (KeysT(_, _), ToStringT { t_out, .. }) => {
            rec_flow(cx, env, trace, (l, t_out))?;
        }
        // A key set already classifies each member as a property key. Expanding
        // it again repeatedly flattens potentially huge dictionary key sets;
        // recursive shapes can also feed it back into the same `GetKeysT`.
        (
            KeysT(_, _),
            GetKeysDictKeyT {
                t_out,
                include_symbols: true,
                ..
            },
        ) => {
            rec_flow(cx, env, trace, (l, t_out))?;
        }
        (KeysT(reason1, o1), _) => {
            // flow all keys of o1 to u
            rec_flow(
                cx,
                env,
                trace,
                (
                    o1,
                    &UseT::new(GetKeysT {
                        reason: reason1.dupe(),
                        use_op: type_util::use_op_of_use_t(u).unwrap_or_else(unknown_use),
                        t_out: Box::new(u.dupe()),
                        include_symbols: true,
                    }),
                ),
            )?;
        }
        (
            GenericT(deref!(GenericTData { reason, bound, .. })),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForEnumExhaustiveCheck,
                    ..
                }),
            ),
        ) => {
            let repos = helpers::reposition_reason(cx, env, None, reason, false, bound)?;
            rec_flow(cx, env, trace, (&repos, u))?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForInspection
                        | ConcretizationKind::ConcretizeForWalk(_)
                        | ConcretizationKind::ConcretizeForClassExtends(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // helpers
        (
            DefT(reason_o, deref!(ObjT(obj))),
            HasOwnPropT(
                deref!(HasOwnPropTData {
                    use_op,
                    reason: reason_op,
                    type_: key,
                }),
            ),
        ) => {
            let (prop_ids, dict_keys) = flow_js_utils::key_sources_of_obj_t(
                |reason, t| helpers::possible_concrete_types_for_inspection(cx, env, reason, t),
                obj,
            )?;
            let has_prop = |cx: &mut Context<'cx>, name: &Name| {
                prop_ids
                    .iter()
                    .any(|prop_id| cx.has_prop(prop_id.dupe(), name))
            };
            let dropped = drop_generic(key.dupe());
            match dropped.deref() {
                // If we have a literal string and that property exists
                DefT(_, deref!(SingletonStrT { value: x, .. }))
                    if has_prop(cx, &Name::new(x.dupe())) => {}
                // If we have a symbol key and that property exists
                DefT(_, deref!(UniqueSymbolT(data)))
                    if has_prop(cx, &Name::symbol(data.symbol.dupe())) => {}
                // If we have a dictionary, try that next
                _ if !dict_keys.is_empty() => {
                    let expected_key = match dict_keys.len() {
                        1 => dict_keys[0].dupe(),
                        _ => type_util::union_of_ts(reason_op.dupe(), dict_keys, None),
                    };
                    let mod_key = type_util::mod_reason_of_t(&|_| reason_op.dupe(), key);
                    rec_flow_t(cx, env, trace, use_op.dupe(), (&mod_key, &expected_key))?;
                }
                _ => {
                    let names_a_prop = match dropped.deref() {
                        DefT(
                            _,
                            deref!(
                                SingletonStrT { .. }
                                    | StrGeneralT(_)
                                    | NumericStrKeyT(_)
                                    | UniqueSymbolT(_)
                            ),
                        ) => true,
                        TemplateLiteralT { .. } => true,
                        _ => false,
                    };
                    let err = if names_a_prop {
                        let (prop, suggestion) = match dropped.deref() {
                            DefT(_, deref!(SingletonStrT { value: prop, .. })) => (
                                Some(Name::new(prop.dupe())),
                                prop_typo_suggestion(cx, &prop_ids, prop.as_str()),
                            ),
                            // Name the missing symbol key, mirroring the `InstanceT`
                            // branch. Without this the error degrades to the computed
                            // "an index signature ... is missing" wording. There is no
                            // typo suggestion: a symbol key has no string spelling to
                            // match against string property names.
                            DefT(_, deref!(UniqueSymbolT(data))) => {
                                (Some(Name::symbol(data.symbol.dupe())), None)
                            }
                            _ => (None, None),
                        };
                        ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                            prop_name: prop,
                            prop_loc: reason_op.loc().dupe(),
                            object: flow_js_utils::type_reference_with_reason_for_error(
                                l,
                                reason_o.dupe(),
                            ),
                            use_op: use_op.dupe(),
                            suggestion,
                        }))
                    } else {
                        let keys =
                            Type::new(KeysT(reason_o.dupe().replace_desc_new(None), l.dupe()));
                        flow_js_utils::incompatible_types_error(key, &keys, use_op.dupe(), None)
                    };
                    flow_js_utils::add_output_with_env(cx, env, err)?;
                }
            }
        }
        (
            DefT(reason_o, deref!(InstanceT(instance_t))),
            HasOwnPropT(
                deref!(HasOwnPropTData {
                    use_op,
                    reason: reason_op,
                    type_: key,
                }),
            ),
        ) if let Some(x) = match key.deref() {
            DefT(_, deref!(SingletonStrT { value, .. })) => Some(Name::new(value.dupe())),
            // A `unique symbol` key resolves to a distinct named member by its
            // nominal identity, mirroring the `ObjT` branch above.
            DefT(_, deref!(UniqueSymbolT(data))) => Some(Name::symbol(data.symbol.dupe())),
            GenericT(
                deref!(GenericTData {
                    bound: deref!(DefT(_, deref!(SingletonStrT { value, .. }))),
                    ..
                }),
            ) => Some(Name::new(value.dupe())),
            _ => None,
        } =>
        {
            let (prop_ids, dict_keys) = flow_js_utils::key_sources_of_instance_t(
                cx,
                |cx, reason, t| helpers::possible_concrete_types_for_inspection(cx, env, reason, t),
                instance_t,
            )?;
            if prop_ids
                .iter()
                .any(|prop_id| cx.has_prop(prop_id.dupe(), &x))
            {
                // no-op
            } else {
                let dict_key = match dict_keys.len() {
                    0 => None,
                    1 => dict_keys.into_iter().next(),
                    _ => Some(type_util::union_of_ts(reason_op.dupe(), dict_keys, None)),
                };
                match dict_key {
                    Some(dict_key) => {
                        let mod_key = type_util::mod_reason_of_t(&|_| reason_op.dupe(), key);
                        rec_flow_t(cx, env, trace, use_op.dupe(), (&mod_key, &dict_key))?;
                    }
                    None => {
                        let err = ErrorMessage::EPropNotFoundInLookup(Box::new(
                            EPropNotFoundInLookupData {
                                prop_name: Some(x.dupe()),
                                prop_loc: reason_op.loc().dupe(),
                                object: flow_js_utils::type_reference_with_reason_for_error(
                                    l,
                                    reason_o.dupe(),
                                ),
                                use_op: use_op.dupe(),
                                suggestion: prop_typo_suggestion_for_name(cx, &prop_ids, &x),
                            },
                        ));
                        flow_js_utils::add_output_with_env(cx, env, err)?;
                    }
                }
            }
        }
        (
            DefT(reason_o, deref!(InstanceT(instance_t))),
            HasOwnPropT(
                deref!(HasOwnPropTData {
                    use_op,
                    reason: reason_op,
                    type_: key,
                }),
            ),
        ) => {
            let (_, dict_keys) = flow_js_utils::key_sources_of_instance_t(
                cx,
                |cx, reason, t| helpers::possible_concrete_types_for_inspection(cx, env, reason, t),
                instance_t,
            )?;
            // Same as for objects above: if we have a dictionary, try that.
            if !dict_keys.is_empty() {
                let expected_key = match dict_keys.len() {
                    1 => dict_keys[0].dupe(),
                    _ => type_util::union_of_ts(reason_op.dupe(), dict_keys, None),
                };
                let mod_key = type_util::mod_reason_of_t(&|_| reason_op.dupe(), key);
                rec_flow_t(cx, env, trace, use_op.dupe(), (&mod_key, &expected_key))?;
            } else {
                // A key that cannot spell a property name is not a missing property, it is not a
                // key at all.
                let dropped = drop_generic(key.dupe());
                let names_a_prop = match dropped.deref() {
                    DefT(_, deref!(SingletonStrT { .. } | StrGeneralT(_) | NumericStrKeyT(_))) => {
                        true
                    }
                    TemplateLiteralT { .. } => true,
                    _ => false,
                };
                let err = if names_a_prop {
                    ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                        prop_name: None,
                        prop_loc: reason_op.loc().dupe(),
                        object: flow_js_utils::type_reference_with_reason_for_error(
                            l,
                            reason_o.dupe(),
                        ),
                        use_op: use_op.dupe(),
                        suggestion: None,
                    }))
                } else {
                    let keys = Type::new(KeysT(reason_o.dupe().replace_desc_new(None), l.dupe()));
                    flow_js_utils::incompatible_types_error(key, &keys, use_op.dupe(), None)
                };
                flow_js_utils::add_output_with_env(cx, env, err)?;
            }
        }
        // AnyT has every prop
        (
            AnyT(_, _) | PlaceholderT(_),
            HasOwnPropT(
                deref!(HasOwnPropTData {
                    use_op: _,
                    reason: _,
                    type_: _,
                }),
            ),
        ) => {}
        (
            DefT(_, deref!(ObjT(obj))),
            GetKeysT {
                reason: reason_op,
                use_op: _,
                t_out: keys,
                include_symbols,
            },
        ) => {
            let (prop_ids, dict_keys) = flow_js_utils::key_sources_of_obj_t(
                |reason, t| helpers::possible_concrete_types_for_inspection(cx, env, reason, t),
                obj,
            )?;
            // Type-level `keyof` includes symbols, while runtime key
            // enumeration (`Object.keys`) omits them, matching JavaScript.
            let keylist =
                flow_js_utils::keylist_of_prop_ids(cx, env, &prop_ids, reason_op, *include_symbols);
            let union_t = type_util::union_of_ts(reason_op.dupe(), keylist, None);
            rec_flow(cx, env, trace, (&union_t, keys))?;
            for dict_key in dict_keys {
                flow_dict_key_to_keys(
                    cx,
                    env,
                    trace,
                    &dict_key,
                    reason_op,
                    keys,
                    *include_symbols,
                )?;
            }
        }
        (
            DefT(_, deref!(InstanceT(instance_t))),
            GetKeysT {
                reason: reason_op,
                use_op: _,
                t_out: keys,
                include_symbols,
            },
        ) => {
            let (prop_ids, dict_keys) = flow_js_utils::key_sources_of_instance_t(
                cx,
                |cx, reason, t| helpers::possible_concrete_types_for_inspection(cx, env, reason, t),
                instance_t,
            )?;
            let keylist =
                flow_js_utils::keylist_of_prop_ids(cx, env, &prop_ids, reason_op, *include_symbols);
            let union_t = type_util::union_of_ts(reason_op.dupe(), keylist, None);
            rec_flow(cx, env, trace, (&union_t, keys))?;
            for dict_key in dict_keys {
                flow_dict_key_to_keys(
                    cx,
                    env,
                    trace,
                    &dict_key,
                    reason_op,
                    keys,
                    *include_symbols,
                )?;
            }
        }
        // keyof any -> any: any in any out.
        (
            AnyT(_, _) | PlaceholderT(_),
            GetKeysT {
                reason: reason_op,
                use_op: _,
                t_out: keys,
                include_symbols: _,
            },
        ) => {
            let any = flow_js_utils::any_result(l, reason_op.dupe());
            rec_flow(cx, env, trace, (&any, keys))?;
        }

        // In general, typechecking is monotonic in the sense that more constraints
        // produce more errors. However, sometimes we may want to speculatively try
        // out constraints, backtracking if they produce errors (and removing the
        // errors produced). This is useful to typecheck union types and
        // intersection types: see below.
        // NOTE: It is important that any def type that simplifies to a union or
        // intersection of other def types be processed before we process unions
        // and intersections: otherwise we may get spurious errors.

        // **********
        // * values *
        // **********
        (DefT(_, deref!(ObjT(o))), GetValuesT(reason, values)) => {
            values.add(flow_js_utils::get_values_type_of_obj_t(
                cx,
                o,
                reason.dupe(),
            ));
        }
        (DefT(_, deref!(InstanceT(instance_t))), GetValuesT(reason, values)) => {
            let inst = &instance_t.inst;
            values.add(flow_js_utils::get_values_type_of_instance_t(
                cx,
                inst.own_props.dupe(),
                &inst.inst_dicts,
                reason.dupe(),
            ));
        }
        (DefT(_, deref!(ArrT(arr))), GetValuesT(reason, t_out)) => {
            let elem_t = elemt_of_arrtype(arr);
            t_out.add(type_util::mod_reason_of_t(&|_| reason.dupe(), &elem_t));
        }
        // Any will always be ok
        (AnyT(_, _) | PlaceholderT(_), GetValuesT(reason, values)) => {
            values.add(flow_js_utils::any_result(l, reason.dupe()));
        }

        // ***********************************************
        // * Values of a dictionary - `mixed` otherwise. *
        // ***********************************************
        #[rustfmt::skip]
        (
            DefT(_, deref!(ObjT(deref!(ObjType {
                flags: Flags {
                    obj_kind: ObjKind::Indexed(dicts),
                    ..
                },
                props_tmap,
                ..
            })))),
            GetDictValuesT(reason, _, result),
        ) if dicts
            .iter()
            .all(|d| Polarity::compat(d.dict_polarity, Polarity::Positive))
                && cx.find_props(props_tmap.dupe()).is_empty() =>
        {
            let values: Vec<Type> = dicts.iter().map(|d| d.value.dupe()).collect();
            let value = type_util::union_of_ts(reason.dupe(), values, None);
            rec_flow(cx, env, trace, (&value, result))?;
        }
        (DefT(_, deref!(ObjT(_) | InstanceT(_))), GetDictValuesT(reason, _, result)) => {
            let mixed = mixed_t::why(reason.dupe());
            rec_flow(cx, env, trace, (&mixed, result))?;
        }
        // Any will always be ok
        (AnyT(_, _) | PlaceholderT(_), GetDictValuesT(reason, _, result)) => {
            let any = flow_js_utils::any_result(l, reason.dupe());
            rec_flow(cx, env, trace, (&any, result))?;
        }

        // ********************************
        // * union and intersection types *
        // ********************************
        // We don't want to miss any union optimizations because of unevaluated type destructors, so
        // if our union contains any of these problematic types, we force it to resolve its elements before
        // considering its upper bound
        (
            _,
            ResolveUnionT(
                deref!(ResolveUnionTData {
                    reason,
                    resolved,
                    unresolved,
                    upper,
                    id,
                }),
            ),
        ) => {
            if let Some((tc_env, tc_l, tc_u, reason)) =
                resolve_union(cx, env, trace, reason, *id, resolved, unresolved, l, upper)?
            {
                return Ok(Some(TailCall::Flow(tc_env, tc_l, tc_u, reason)));
            }
        }
        (UnionT(reason, rep), FilterMaybeT(r, tout, keep_ts_void)) => {
            let void_t = void::why(reason.dupe());
            let null_t = null::why(reason.dupe());
            let filter_null_and_void = |t: &Type| -> bool {
                type_util::quick_subtype(None::<&mut fn(&Type)>, t, &void_t)
                    || type_util::quick_subtype(None::<&mut fn(&Type)>, t, &null_t)
            };
            match rep.check_enum() {
                Some(_) => {
                    let filtered = flow_js_utils::remove_predicate_from_union(
                        reason.dupe(),
                        cx,
                        filter_null_and_void,
                        rep,
                    );
                    tout.add(filtered);
                }
                None => {
                    let non_maybe_union = flow_js_utils::map_union(
                        |cx_inner, trace_inner, t_inner| {
                            let member = type_collector::TypeCollector::create();
                            rec_flow(
                                cx_inner,
                                env,
                                *trace_inner,
                                (
                                    t_inner,
                                    &UseT::new(FilterMaybeT(
                                        r.dupe(),
                                        member.dupe(),
                                        *keep_ts_void,
                                    )),
                                ),
                            )?;
                            Ok(tvar_resolver::mk_fully_resolved_of_collector(
                                cx_inner,
                                type_util::reason_of_t(t_inner).dupe(),
                                &member,
                            ))
                        },
                        cx,
                        &trace,
                        rep,
                        reason.dupe(),
                    )?;
                    tout.add(non_maybe_union);
                }
            }
        }
        (UnionT(reason, rep), _) if rep.members_iter().any(flow_js_utils::is_union_resolvable) => {
            flow_js_utils::iter_resolve_union(
                |cx_inner, env_inner, trace_inner, (t_inner, u_inner)| {
                    rec_flow(cx_inner, env_inner, *trace_inner, (&t_inner, &u_inner))?;
                    Ok(())
                },
                cx,
                env,
                &trace,
                reason.dupe(),
                rep,
                u.dupe(),
            )?;
        }
        // Don't split the union type into its constituent members.
        // Instead, reposition the entire union type.
        (
            UnionT(_, _),
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos_l, u_inner))?;
        }
        (
            UnionT(reason, rep),
            SealGenericT(
                deref!(SealGenericTData {
                    bounded_id,
                    cont,
                    ..
                }),
            ),
        ) => {
            // A narrowed union holds the type variables the narrowing fills for its members. What
            // flows into a narrowed bounded type through its lower bound is checked against its
            // bound, so it is sealed with their concrete types.
            let checks_values = bounded_id.lower_t().is_some();
            let bound =
                if checks_values && rep.members_iter().any(|t| matches!(t.deref(), OpenT(_))) {
                    let ts = helpers::possible_concrete_types_for_inspection(cx, env, reason, l)?;
                    type_util::union_of_ts(reason.dupe(), ts, None)
                } else {
                    l.dupe()
                };
            let sealed = bounded_id.with_bound(reason.dupe(), bound);
            continue_(cx, env, trace, &sealed, cont)?;
        }
        (UnionT(_, _), ObjKitT(use_op, reason, resolve_tool, tool, tout)) => {
            object_kit::run_with_env(
                trace,
                cx,
                env,
                use_op.dupe(),
                reason,
                resolve_tool,
                tool,
                l,
                tout,
            )?;
        }
        // The type-level keys of a union are the keys of every member: the keys of
        // one member that a `keyof` upper bound of the whole union accepts.
        (
            UnionT(_, rep),
            GetKeysT {
                reason: reason_op,
                use_op: _,
                t_out: keys,
                include_symbols: true,
            },
        ) => {
            let first = rep.members_iter().next().unwrap();
            let first_keys = Type::new(KeysT(reason_op.dupe(), first.dupe()));
            let union_keys = Type::new(KeysT(reason_op.dupe(), l.dupe()));
            let mut shared_keys = vec![];
            for key in
                helpers::possible_concrete_types_for_inspection(cx, env, reason_op, &first_keys)?
            {
                if speculative_subtyping_succeeds(cx, env, &key, &union_keys)? {
                    shared_keys.push(key);
                }
            }
            let union_t = type_util::union_of_ts(reason_op.dupe(), shared_keys, None);
            rec_flow(cx, env, trace, (&union_t, keys))?;
        }
        // Shortcut for indexed accesses with the same type as the dict key.
        #[rustfmt::skip]
        (
            UnionT(_, _),
            ElemT(deref!(ElemTData {
                use_op,
                reason,
                key_loc: _,
                obj: deref!(DefT(_, deref!(ObjT(deref!(ObjType {
                    flags: flags @ Flags {
                        obj_kind: ObjKind::Indexed(dicts),
                        ..
                    },
                    ..
                }))))),
                action: deref!(ElemAction::ReadElem(deref!(ReadElemData { tout, .. }))),
            })),
        ) if let [DictType { key, value, dict_polarity, .. }] = dicts.as_slice()
            && flow_typing_flow_common::concrete_type_eq::eq_with_env(cx, env, l, key)
            && Polarity::compat(*dict_polarity, Polarity::Positive) =>
        {
            let value = helpers::reposition_reason(cx, env, Some(trace), reason, false, value)?;
            let value = match &flags.react_dro {
                Some(dro) => {
                    let frame_use_op = VirtualUseOp::frame(FrameUseOp::ReactDeepReadOnly(Box::new((
                            dro.0.dupe(),
                            dro.1.clone(),
                        ))), use_op.dupe());
                    mk_react_dro(cx, frame_use_op, dro.clone(), value)
                }
                None => value,
            };
            tout.add(value);
        }
        (
            UnionT(_, rep),
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc,
                    obj,
                    action: deref!(ElemAction::ReadElem(deref!(ReadElemData {
                        id,
                        from_annot: true,
                        skip_optional,
                        access_iterables,
                        tout,
                    }))),
                }),
            ),
        ) => {
            let distribute = |cx: &mut Context<'cx>| -> Result<(), FlowJsException> {
                let reason = reason
                    .dupe()
                    .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
                let mut members = rep.members_iter();
                let t0 = members.next().unwrap();
                let t1 = members.next().unwrap();
                let ts: Vec<_> = members.duped().collect();
                let mut f = |t: &Type| -> Result<Type, FlowJsException> {
                    let member = type_collector::TypeCollector::create();
                    let action = ElemAction::ReadElem(Box::new(ReadElemData {
                        id: *id,
                        from_annot: true,
                        skip_optional: *skip_optional,
                        access_iterables: *access_iterables,
                        tout: member.dupe(),
                    }));
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            t,
                            &UseT::new(ElemT(Box::new(ElemTData {
                                use_op: use_op.dupe(),
                                reason: reason.dupe(),
                                key_loc: key_loc.dupe(),
                                obj: obj.dupe(),
                                action: Box::new(action),
                            }))),
                        ),
                    )?;
                    Ok(tvar_resolver::mk_fully_resolved_of_collector(
                        cx,
                        reason.dupe(),
                        &member,
                    ))
                };
                let ft0 = f(t0)?;
                let ft1 = f(t1)?;
                let mut fts_vec = Vec::with_capacity(ts.len());
                for t in ts.iter() {
                    fts_vec.push(f(t)?);
                }
                let fts: Rc<[_]> = fts_vec.into();
                let new_rep =
                    union_rep::make(None, union_rep::UnionKind::UnknownKind, ft0, ft1, fts);
                let union_t = Type::new(UnionT(reason, new_rep));
                tout.add(union_t);
                Ok(())
            };
            // Fast path for large Union-of-keys ~> ElemT on an ObjT without a dict.
            // Instead of distributing the union and flowing each key through
            // GetPropT individually (which is O(n) flows for n keys), directly
            // look up each key in the property map (O(1) hash lookup per key)
            // and collect the value types into a union.
            //
            // We only apply this for large unions (>100 members) to avoid adding
            // overhead to the common small-union case. The semantics are equivalent:
            // skip_optional and no_unchecked_indexed_access are irrelevant here since
            // we require no dict and only match properties that exist in the prop map.
            match obj.deref() {
                DefT(_, deref!(ObjT(obj_t)))
                    if obj_type::get_dicts(&obj_t.flags.obj_kind).is_empty()
                        && rep.members_iter().count() > 100 =>
                {
                    let props = cx.find_props(obj_t.props_tmap.dupe());
                    let members: Vec<_> = rep.members_iter().collect();
                    let value_types: Vec<_> = members
                        .iter()
                        .filter_map(|t| {
                            lookup_prop_type_direct(cx, use_op, &obj_t.flags.react_dro, &props, t)
                        })
                        .collect();
                    if value_types.len() == members.len() {
                        let reason = reason
                            .dupe()
                            .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
                        match value_types.as_slice() {
                            [] => {}
                            [t] => {
                                tout.add(t.dupe());
                            }
                            [t0, t1, ts @ ..] => {
                                let new_rep = union_rep::make(
                                    None,
                                    union_rep::UnionKind::UnknownKind,
                                    t0.dupe(),
                                    t1.dupe(),
                                    ts.iter().duped().collect::<Vec<_>>().into(),
                                );
                                let union_t = Type::new(UnionT(reason, new_rep));
                                tout.add(union_t);
                            }
                        }
                    } else {
                        distribute(cx)?;
                    }
                }
                _ => {
                    distribute(cx)?;
                }
            }
        }
        (UnionT(_, rep), _)
            if match u.deref() {
                ConditionalT(
                    deref!(ConditionalTData {
                        distributive_tparam_name,
                        ..
                    }),
                ) => distributive_tparam_name.is_some(),
                _ => true,
            } =>
        {
            // For homogeneous enum unions that have already been optimized,
            // try a single representative member speculatively. If it fails,
            // emit just that one error (all members would fail identically).
            // If it succeeds, fall through to normal distribution to catch
            // members that might fail.
            // Note: we intentionally skip optimize_enum_only here (unlike the
            // TypeCastT and UseT handlers) because the catch-all runs on ALL
            // use types and forcing optimization can trigger tvar resolution
            // with side-effect errors.
            let flowed_single = {
                match rep.check_enum_with_tag() {
                    Some((enums, Some(_))) if enums.len() > 1 => {
                        let mut members = rep.members_iter();
                        match members.next() {
                            None => false,
                            Some(representative) => {
                                let representative = representative.dupe();
                                drop(members);
                                match speculation_kit::try_singleton_throw_on_failure(
                                    cx,
                                    env,
                                    trace,
                                    representative.dupe(),
                                    u.dupe(),
                                ) {
                                    Err(FlowJsException::SpeculationSingletonError) => {
                                        let u = match type_util::use_op_of_use_t(u) {
                                            None => u.dupe(),
                                            Some(use_op) => {
                                                let use_op =
                                                    flow_js_utils::union_representative_use_op(
                                                        cx,
                                                        l,
                                                        &representative,
                                                        use_op,
                                                    );
                                                type_util::mod_use_op_of_use_t(|_| use_op.dupe(), u)
                                            }
                                        };
                                        rec_flow(cx, env, trace, (&representative, &u))?;
                                        true
                                    }
                                    Ok(()) => false,
                                    Err(e) => return Err(e),
                                }
                            }
                        }
                    }
                    _ => false,
                }
            };
            if !flowed_single {
                flow_all_in_union(cx, env, trace, rep, u)?;
            }
        }
        (_, FilterOptionalT(_, tout, _) | FilterMaybeT(_, tout, _)) => {
            tout.add(l.dupe());
        }
        // special treatment for some operations on intersections: these
        // rules fire for particular UBs whose constraints can (or must)
        // be resolved against intersection LBs as a whole, instead of
        // by decomposing the intersection into its parts.

        // lookup of properties
        (
            IntersectionT(_, rep),
            LookupT(
                deref!(LookupTData {
                    reason,
                    lookup_kind,
                    indexer_fallback,
                    try_ts_on_failure,
                    propref,
                    lookup_action,
                    ids,
                    chain,
                    method_accessible,
                    ignore_dicts,
                }),
            ),
        ) => {
            let ts: Vec<_> = rep.members_iter().duped().collect();
            assert!(!ts.is_empty());

            // Since s could be in any object type in the list ts, we try to look it
            // up in the first element of ts, pushing the rest into the list
            // try_ts_on_failure (see below).
            let hd = &ts[0];
            let mut new_try_ts: Vec<_> = ts[1..]
                .iter()
                .map(|t| ChainAlternative {
                    t: t.dupe(),
                    chain: chain.dupe(),
                })
                .collect();
            new_try_ts.extend(try_ts_on_failure.iter().cloned());
            rec_flow(
                cx,
                env,
                trace,
                (
                    hd,
                    &UseT::new(LookupT(Box::new(LookupTData {
                        reason: reason.dupe(),
                        lookup_kind: lookup_kind.clone(),
                        indexer_fallback: indexer_fallback.clone(),
                        try_ts_on_failure: new_try_ts.into(),
                        propref: propref.clone(),
                        lookup_action: lookup_action.clone(),
                        ids: ids.dupe(),
                        chain: chain.dupe(),
                        method_accessible: *method_accessible,
                        ignore_dicts: *ignore_dicts,
                    }))),
                ),
            )?;
        }
        // Cases of an intersection need to produce errors on non-existent
        // properties instead of a default, so that other cases may be tried
        // instead and succeed.
        (IntersectionT(_, _), GetPropT(deref!(data))) if data.id.is_some() => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: data.use_op.dupe(),
                        reason: data.reason.dupe(),
                        id: None,
                        from_annot: data.from_annot,
                        skip_optional: data.skip_optional,
                        propref: data.propref.clone(),
                        tout: data.tout.clone(),
                        hint: data.hint.clone(),
                    }))),
                ),
            )?;
        }
        // An element of an intersection is read key by key, so a union key such as
        // `keyof (A & B)` reads each of its keys from the members that have it.
        (
            IntersectionT(_, _),
            GetElemT(
                deref!(GetElemTData {
                    use_op,
                    reason,
                    id,
                    from_annot,
                    skip_optional,
                    access_iterables,
                    key_loc,
                    key_t,
                    tout,
                }),
            ),
        ) => {
            let action = ElemAction::ReadElem(Box::new(ReadElemData {
                id: *id,
                from_annot: *from_annot,
                skip_optional: *skip_optional,
                access_iterables: *access_iterables,
                tout: tout.dupe(),
            }));
            rec_flow(
                cx,
                env,
                trace,
                (
                    key_t,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        key_loc: key_loc.dupe(),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        // extends
        (
            IntersectionT(_, rep),
            ExtendsUseT(
                deref!(ExtendsUseTData {
                    use_op,
                    reason,
                    targs: try_ts_on_failure,
                    chain,
                    true_t: ext_l,
                    false_t: ext_u,
                }),
            ),
        ) => {
            let mut members = rep.members_iter();
            let t = members.next().unwrap();
            let mut new_try_ts: Vec<_> = members
                .map(|t| ChainAlternative {
                    t: t.dupe(),
                    chain: chain.dupe(),
                })
                .collect();
            new_try_ts.extend(try_ts_on_failure.iter().cloned());
            rec_flow(
                cx,
                env,
                trace,
                (
                    t,
                    &UseT::new(ExtendsUseT(Box::new(ExtendsUseTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        targs: new_try_ts.into(),
                        chain: chain.dupe(),
                        true_t: ext_l.dupe(),
                        false_t: ext_u.dupe(),
                    }))),
                ),
            )?;
        }
        // consistent override of properties
        (
            IntersectionT(_, rep),
            SuperT(
                deref!(SuperTData {
                    use_op,
                    reason,
                    derived_type: derived,
                }),
            ),
        ) => {
            for t in rep.members_iter() {
                let u_inner = match use_op.deref() {
                    VirtualUseOpInner::Op(VirtualRootUseOp::ClassExtendsCheck(
                        deref!(ClassExtendsCheckData { def_loc, def, .. }),
                    )) => {
                        let new_use_op = VirtualUseOp::op(VirtualRootUseOp::ClassExtendsCheck(
                            Box::new(ClassExtendsCheckData {
                                def_loc: def_loc.dupe(),
                                def: def.clone(),
                                extends_loc: type_util::loc_of_t(t).dupe(),
                                extends: TypeOrTypeDescT::Type(t.dupe()),
                            }),
                        ));
                        UseT::new(SuperT(Box::new(SuperTData {
                            use_op: new_use_op,
                            reason: reason.dupe(),
                            derived_type: derived.clone(),
                        })))
                    }
                    _ => u.dupe(),
                };
                rec_flow(cx, env, trace, (t, &u_inner))?;
            }
        }
        // structural subtype multiple inheritance
        (IntersectionT(_, rep), ImplementsT(use_op, this)) => {
            for t in rep.members_iter() {
                let u_inner = match use_op.deref() {
                    VirtualUseOpInner::Op(VirtualRootUseOp::ClassImplementsCheck(
                        deref!(ClassImplementsCheckData {
                            def,
                            implements_loc,
                            ..
                        }),
                    )) => {
                        let new_use_op = VirtualUseOp::op(VirtualRootUseOp::ClassImplementsCheck(
                            Box::new(ClassImplementsCheckData {
                                def: def.dupe(),
                                implements_loc: implements_loc.dupe(),
                                implements: TypeOrTypeDescT::Type(t.dupe()),
                            }),
                        ));
                        UseT::new(ImplementsT(new_use_op, this.dupe()))
                    }
                    _ => u.dupe(),
                };
                rec_flow(cx, env, trace, (t, &u_inner))?;
            }
        }
        // the keys of an intersection are the keys of all its members; a member, or a
        // possible type of a member, that is not an object has none
        (
            IntersectionT(_, rep),
            GetKeysT {
                reason: reason_op,
                use_op,
                t_out: keys,
                include_symbols,
            },
        ) => {
            let reason = reason_op
                .dupe()
                .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
            let mut member_keys = vec![];
            for t in rep.members_iter() {
                let Some(t) = object_part_of_member(cx, env, &reason, t)? else {
                    continue;
                };
                member_keys.push(tvar_resolver::collect_and_fully_resolve_where(
                    cx,
                    reason.dupe(),
                    |cx, tout| {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (
                                &t,
                                &UseT::new(GetKeysT {
                                    reason: reason.dupe(),
                                    use_op: use_op.dupe(),
                                    t_out: Box::new(type_util::collect_lower_bounds_use_t(
                                        reason.dupe(),
                                        tout.dupe(),
                                    )),
                                    include_symbols: *include_symbols,
                                }),
                            ),
                        )
                    },
                )?);
            }
            let union_t = type_util::union_of_ts(reason_op.dupe(), member_keys, None);
            rec_flow(cx, env, trace, (&union_t, keys))?;
        }
        // the values of an intersection are the values of all its members, as its keys
        // are the keys of all its members
        (IntersectionT(_, rep), GetValuesT(reason_op, values)) => {
            let reason = reason_op
                .dupe()
                .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
            let mut member_values = vec![];
            for t in rep.members_iter() {
                let Some(t) = object_part_of_member(cx, env, &reason, t)? else {
                    continue;
                };
                member_values.push(tvar_resolver::collect_and_fully_resolve_where(
                    cx,
                    reason.dupe(),
                    |cx, tout| {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (&t, &UseT::new(GetValuesT(reason.dupe(), tout.dupe()))),
                        )
                    },
                )?);
            }
            values.add(type_util::union_of_ts(
                reason_op.dupe(),
                member_values,
                None,
            ));
        }
        // predicates: prevent a predicate upper bound from prematurely decomposing
        // an intersection lower bound
        (
            IntersectionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForPredicate(_),
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // This duplicates the `ReposLowerT` arm near the end of this match but
        // has to appear here to preempt the `IntersectionT` arm in between so
        // that we reposition the entire intersection.
        (
            IntersectionT(_, _),
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos_l, u_inner))?;
        }
        // A homomorphic mapped type maps each member of an intersection with an array or tuple
        // member on its own and intersects the results, as TypeScript maps an intersection of
        // arrays and tuples. The object kit would join the members into one object, which an
        // array is not.
        (
            IntersectionT(_, rep),
            ObjKitT(
                use_op,
                reason_op,
                resolve_tool @ deref!(object::ResolveTool::Resolve(object::Resolve::Next)),
                tool @ deref!(object::Tool::ObjectMap(deref!(ObjectToolObjectMapData {
                    name_type: None,
                    selected_keys_opt: None,
                    ..
                }))),
                tout,
            ),
        ) if has_array_member(cx, env, reason_op, rep)? => {
            let mapped = flow_js_utils::map_inter(
                |cx, trace, t| {
                    tvar_resolver::collect_and_fully_resolve_where(
                        cx,
                        type_util::reason_of_t(t).dupe(),
                        |cx, tout| {
                            rec_flow(
                                cx,
                                env,
                                *trace,
                                (
                                    t,
                                    &UseT::new(ObjKitT(
                                        use_op.dupe(),
                                        reason_op.dupe(),
                                        resolve_tool.clone(),
                                        tool.clone(),
                                        tout.dupe(),
                                    )),
                                ),
                            )
                        },
                    )
                },
                cx,
                &trace,
                rep,
                reason_op.dupe(),
            )?;
            tout.add(mapped);
        }
        (IntersectionT(_, _), ObjKitT(use_op, reason, resolve_tool, tool, tout)) => {
            object_kit::run_with_env(
                trace,
                cx,
                env,
                use_op.dupe(),
                reason,
                resolve_tool,
                tool,
                l,
                tout,
            )?;
        }
        (
            IntersectionT(_, _),
            SealGenericT(
                deref!(SealGenericTData {
                    bounded_id,
                    cont,
                    ..
                }),
            ),
        ) => {
            let sealed = bounded_id.with_bound(reason_of_t(l).dupe(), l.dupe());
            continue_(cx, env, trace, &sealed, cont)?;
        }
        (
            IntersectionT(_, _),
            CallT(
                deref!(CallTData {
                    call_action: deref!(CallAction::ConcretizeCallee(tout)),
                    ..
                }),
            ),
        ) => {
            tout.add(l.dupe());
        }
        (
            IntersectionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForOptionalChain
                        | ConcretizationKind::ConcretizeForEnumExhaustiveCheck
                        | ConcretizationKind::ConcretizeForOperatorsChecking
                        | ConcretizationKind::ConcretizeForComputedObjectKeys
                        | ConcretizationKind::ConcretizeForObjectAssign
                        | ConcretizationKind::ConcretizeForDestructuring
                        | ConcretizationKind::ConcretizeForMatchArg {
                            intersections: MatchArgIntersections::Keep,
                            ..
                        },
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            IntersectionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason,
                    kind: ConcretizationKind::ConcretizeForMatchArg {
                        unions,
                        keep_bounded,
                        intersections: MatchArgIntersections::RecordOtherMembers(other_members),
                    },
                    seen,
                    collector,
                }),
            ),
        ) => {
            let members: Vec<Type> = rep.members_iter().duped().collect();
            let mut matched = false;
            for (idx, member) in members.iter().enumerate() {
                let sub_collector = type_collector::TypeCollector::create();
                let sub_other = type_collector::TypeCollector::create();
                let sub_unions = unions
                    .as_ref()
                    .map(|_| type_collector::TypeCollector::create());
                let sub_u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
                    reason: reason.dupe(),
                    kind: ConcretizationKind::ConcretizeForMatchArg {
                        unions: sub_unions.dupe(),
                        keep_bounded: *keep_bounded,
                        intersections: MatchArgIntersections::RecordOtherMembers(sub_other.dupe()),
                    },
                    seen: seen.clone(),
                    collector: sub_collector.dupe(),
                })));
                match speculation_kit::try_singleton_throw_on_failure(
                    cx,
                    env,
                    trace,
                    member.dupe(),
                    sub_u.dupe(),
                ) {
                    Ok(()) => {
                        if let ConcretizeT(sub_data) = sub_u.deref() {
                            seen.extend_seen(&sub_data.seen);
                        }
                        for t in sub_collector.collect_to_vec() {
                            collector.add(t);
                        }
                        for t in sub_other.collect_to_vec() {
                            other_members.add(t);
                        }
                        if let (Some(sub_unions), Some(unions)) = (&sub_unions, unions) {
                            for t in sub_unions.collect_to_vec() {
                                unions.add(t);
                            }
                        }
                        for (j, other) in members.iter().enumerate() {
                            if j != idx {
                                other_members.add(other.dupe());
                            }
                        }
                        matched = true;
                        break;
                    }
                    Err(FlowJsException::SpeculationSingletonError) => {}
                    Err(e) => return Err(e),
                }
            }
            if !matched {
                let fallback_u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
                    reason: reason.dupe(),
                    kind: ConcretizationKind::ConcretizeForMatchArg {
                        unions: unions.dupe(),
                        keep_bounded: *keep_bounded,
                        intersections: MatchArgIntersections::Reduce,
                    },
                    seen: seen.clone(),
                    collector: collector.dupe(),
                })));
                rec_flow(cx, env, trace, (l, &fallback_u))?;
            }
        }
        (IntersectionT(_, rep), SpecializeT(deref!(SpecializeTData { mode, .. })))
            if let Some(num_targs) = mode.targs_len() =>
        {
            // As in TypeScript, type arguments apply to the overloads that take that many.
            let members = rep
                .members_iter()
                .map(|t| {
                    helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                })
                .collect::<Result<Vec<_>, _>>()?
                .concat();
            let accepting = flow_js_utils::construct_ts_for_targs(&members, num_targs);
            let all_accept = accepting.len() == members.len();
            match flow_js_utils::combine_construct_ts(accepting) {
                Some(t) if !all_accept => rec_flow(cx, env, trace, (&t, u))?,
                _ => {
                    callee_recorder::add_callee_use(
                        env,
                        callee_recorder::Kind::SigHelp,
                        l.dupe(),
                        u,
                    );
                    speculation_kit::try_intersection(cx, env, trace, u.dupe(), l.dupe(), rep)?;
                }
            }
        }
        // As in TypeScript, an intersection with construct signatures is extended as a whole,
        // like any other value with construct signatures: its members contribute theirs, and its
        // statics are the whole intersection. Its generic classes are specialized the way a
        // generic class the extends clause names directly is. See [intersection_construct_base].
        // An intersection without any is extended like any other intersection is used.
        (
            IntersectionT(_, rep),
            SpecializeT(
                deref!(SpecializeTData {
                    use_op,
                    reason: reason_op,
                    reason2: reason_tapp,
                    mode: SpecializeMode::Expand { targs: None, upper },
                    from_value,
                    strictness_kind,
                }),
            ),
        ) => {
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                };
            let specialize = |cx: &mut Context<'_>, t: &Type| -> Result<Type, FlowJsException> {
                let collector = type_collector::TypeCollector::create();
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        t,
                        &UseT::new(SpecializeT(Box::new(SpecializeTData {
                            use_op: use_op.dupe(),
                            reason: reason_op.dupe(),
                            reason2: reason_tapp.dupe(),
                            mode: SpecializeMode::Expand {
                                targs: None,
                                upper: Box::new(Cont::Collect(collector.dupe())),
                            },
                            from_value: *from_value,
                            strictness_kind: *strictness_kind,
                        }))),
                    ),
                )?;
                Ok(collector
                    .union_opt(reason_of_t(t).dupe())
                    .unwrap_or_else(|| crate::tvar_resolver::default_no_lowers(reason_of_t(t))))
            };
            let specialized =
                flow_js_utils::specialize_generic_class_members(&concretize, &specialize, cx, l)?
                    .unwrap_or_else(|| l.dupe());
            if flow_js_utils::is_inheritable(&concretize, cx, &specialized)? {
                continue_(cx, env, trace, &specialized, upper)?;
            } else {
                callee_recorder::add_callee_use(env, callee_recorder::Kind::SigHelp, l.dupe(), u);
                speculation_kit::try_intersection(cx, env, trace, u.dupe(), l.dupe(), rep)?;
            }
        }
        (IntersectionT(_, rep), ThisSpecializeT(r, this, k)) => {
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                };
            if flow_js_utils::is_inheritable(&concretize, cx, l)? {
                this_specialize_constructor(cx, env, trace, l, r, this, k)?;
            } else {
                callee_recorder::add_callee_use(env, callee_recorder::Kind::SigHelp, l.dupe(), u);
                speculation_kit::try_intersection(cx, env, trace, u.dupe(), l.dupe(), rep)?;
            }
        }
        // Give each intersection branch its own `ConcretizeSeen` and staging collectors so a
        // failed speculative branch cannot poison `seen` or leak types into the outer collector.
        (IntersectionT(_, rep), ConcretizeT(data)) => {
            let members: Vec<Type> = rep.members_iter().duped().collect();
            let cases: Vec<
                Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
            > = members
                .into_iter()
                .map(|member| {
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        let branch_collector = type_collector::TypeCollector::create();
                        let (branch_kind, branch_unions) = match &data.kind {
                            ConcretizationKind::ConcretizeForMatchArg {
                                unions: Some(outer_unions),
                                keep_bounded,
                                intersections,
                            } => {
                                let sub_unions = type_collector::TypeCollector::create();
                                (
                                    ConcretizationKind::ConcretizeForMatchArg {
                                        unions: Some(sub_unions.dupe()),
                                        keep_bounded: *keep_bounded,
                                        intersections: intersections.clone(),
                                    },
                                    Some((sub_unions, outer_unions.dupe())),
                                )
                            }
                            kind => (kind.clone(), None),
                        };
                        let branch_u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
                            reason: data.reason.dupe(),
                            kind: branch_kind,
                            seen: data.seen.clone(),
                            collector: branch_collector.dupe(),
                        })));
                        rec_flow(cx, env, trace, (&member, &branch_u))?;
                        if let ConcretizeT(branch_data) = branch_u.deref() {
                            data.seen.extend_seen(&branch_data.seen);
                        }
                        for t in branch_collector.collect_to_vec() {
                            data.collector.add(t);
                        }
                        if let Some((sub_unions, outer_unions)) = branch_unions {
                            for u_t in sub_unions.collect_to_vec() {
                                outer_unions.add(u_t);
                            }
                        }
                        Ok(())
                    }) as _
                })
                .collect();
            speculation_kit::try_custom(
                cx,
                env,
                None,
                None,
                None,
                flow_js_utils::error_message_loc_of_upper(u),
                cases,
            )?;
        }
        // A conditional type checks the whole intersection against its extends type: it
        // distributes over unions only. A property test looks the property up in the whole
        // intersection, as on any other type: in each member in turn (see `LookupT` above).
        (IntersectionT(_, rep), _) if !matches!(u.deref(), ConditionalT(..) | TestPropT(..)) => {
            // We only call CalleeRecorder here for sig-help information. As far as
            // the typed AST is concerned when dealing with intersections we record
            // the specific branch that was selected. Therefore, we do not record
            // intersections when they hit a CallT constraint. The only time when an
            // intersection is allowed is when we have exhausted the branches of a
            // speculation job (this is a Flow error) and fall back to the
            // intersection as the type for the callee node. (This happens in
            // Default_resolver.)
            callee_recorder::add_callee_use(env, callee_recorder::Kind::SigHelp, l.dupe(), u);
            speculation_kit::try_intersection(cx, env, trace, u.dupe(), l.dupe(), rep)?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForOptionalChain,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // *************************
        // * Resolving rest params *
        // *************************

        // `any` is obviously fine as a spread element. `Object` is fine because
        // any Iterable can be spread, and `Object` is the any type that covers
        // iterable objects.
        (
            AnyT(_, _) | PlaceholderT(_),
            ResolveSpreadT(
                deref!(ResolveSpreadTData {
                    use_op,
                    reason: reason_op,
                    resolve_spread_type: resolve_spread,
                }),
            ),
        ) => {
            let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
            rrt_resolved.push_front(ResolvedParam::ResolvedAnySpreadArg(l.dupe()));
            resolve_spread_list_rec(
                cx,
                env,
                Some(trace),
                use_op.dupe(),
                reason_op,
                rrt_resolved,
                resolve_spread.rrt_unresolved.dupe(),
                resolve_spread.rrt_resolve_to.clone(),
            )?;
        }
        (
            _,
            ResolveSpreadT(
                deref!(ResolveSpreadTData {
                    use_op,
                    reason: reason_op,
                    resolve_spread_type: resolve_spread,
                }),
            ),
        ) => {
            let reason = reason_of_t(l);
            let tuple_type_inexact = match &resolve_spread.rrt_resolve_to {
                SpreadResolve::ResolveSpreadsToTupleType { inexact, .. } => Some(*inexact),
                _ => None,
            };
            let continue_with = |cx: &mut Context<'cx>, spread: Vec<ResolvedParam>| {
                let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
                spread
                    .into_iter()
                    .for_each(|param| rrt_resolved.push_front(param));
                resolve_spread_list_rec(
                    cx,
                    env,
                    Some(trace),
                    use_op.dupe(),
                    reason_op,
                    rrt_resolved,
                    resolve_spread.rrt_unresolved.dupe(),
                    resolve_spread.rrt_resolve_to.clone(),
                )?;
                Ok(None)
            };
            // A spread in a tuple type of a type of unknown length known only through its bound is
            // kept: the tuple type is generic until the type is known.
            let spread_variadic = |cx: &mut Context<'cx>| {
                continue_with(cx, vec![ResolvedParam::ResolvedVariadicSpreadArg(l.dupe())])
            };
            // A generalized tuple type spreads its elements, in a tuple type, an array literal or
            // an argument list, as in TypeScript. A spread copies its elements into writable ones,
            // anchored at the spread site so errors on this spread are reported in the current file.
            if tuple_type_inexact != Some(true)
                && let NominalT { nominal_type, .. } = l.deref()
                && let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
                    data,
                )) = &nominal_type.nominal_id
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
                                    reason: reason.dupe(),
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
                                reason.dupe(),
                                ArrayAT(Box::new(ArrayATData {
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
                            ResolvedParam::ResolvedVariadicSpreadArg(t.dupe())
                        }
                    })
                    .collect();
                return continue_with(cx, spread);
            }
            // A type known only through its bound. A spread in a tuple type must be an array or a
            // tuple, so a nominal type there, such as a stuck evaluation, is seen as its upper
            // bound.
            let (lt, generic, bounded) = match l.deref() {
                GenericT(
                    deref!(GenericTData {
                        bound,
                        id,
                        reason: gen_reason,
                        ..
                    }),
                ) => {
                    let repos =
                        helpers::reposition_reason(cx, env, None, gen_reason, false, bound)?;
                    (repos, Some(id.clone()), true)
                }
                NominalT { nominal_type, .. }
                    if tuple_type_inexact.is_some()
                        && let Some(upper_t) = &nominal_type.upper_t =>
                {
                    (upper_t.dupe(), None, true)
                }
                _ => (l.dupe(), None, false),
            };
            if bounded
                && tuple_type_inexact.is_some()
                && resolve_spread.rrt_resolved.iter().any(is_rest_spread)
            {
                return spread_variadic(cx);
            }
            let arrtype = match lt.deref() {
                DefT(_, deref!(ArrT(arrtype))) => {
                    // Arrays
                    match (&resolve_spread.rrt_resolve_to, arrtype.as_ref()) {
                        (
                            SpreadResolve::ResolveSpreadsToTupleType {
                                inexact,
                                strictness_kind,
                                ..
                            },
                            ArrayAT(
                                deref!(ArrayATData {
                                    tuple_view: None,
                                    ..
                                }),
                            )
                            | ROArrayAT(deref!(ROArrayATData { .. }))
                            | TupleAT(deref!(TupleATData { rest: Some(_), .. })),
                        ) if *inexact
                            || bounded
                            || (!resolve_spread.rrt_unresolved.is_empty()
                                && *strictness_kind == TypeStrictnessKind::Flow) =>
                        {
                            if bounded && !*inexact {
                                return spread_variadic(cx);
                            }
                            // Only the last spread of a tuple type written in Flow can have an
                            // unknown number of elements, which become its rest element. One
                            // written in TypeScript is checked once its spreads are resolved.
                            let error = match arrtype.as_ref() {
                                TupleAT(_) => {
                                    let loc = match resolve_spread.rrt_unresolved.first() {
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
                                        argument:
                                            flow_js_utils::type_reference_with_reason_for_error(
                                                l,
                                                reason.dupe(),
                                            ),
                                    },
                                )),
                            };
                            flow_js_utils::add_output_with_env(cx, env, error)?;
                            // Continue as if `any` was spread, which makes the tuple type `any`.
                            return Ok(Some(TailCall::RecFlow(
                                any_t::error(reason.dupe()),
                                u.dupe(),
                                DepthTrace::rec_trace(trace),
                            )));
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
                    let arr_t = Type::new(DefT(
                        reason.dupe().replace_desc_new(None),
                        DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                            elem_t: mixed_t::why(reason.dupe()),
                            react_dro: None,
                            literal: ArrLiteral::NonLiteral,
                        }))))),
                    ));
                    let spreadable = !inexact
                        && match speculation_kit::try_singleton_throw_on_failure(
                            cx,
                            env,
                            trace,
                            lt.dupe(),
                            UseT::new(UseT(use_op.dupe(), arr_t)),
                        ) {
                            Ok(()) => true,
                            Err(FlowJsException::SpeculationSingletonError) => false,
                            Err(e) => return Err(e),
                        };
                    if !spreadable {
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
                        // Continue as if `any` was spread, which makes the tuple type `any`.
                        return Ok(Some(TailCall::RecFlow(
                            any_t::error(reason.dupe()),
                            u.dupe(),
                            DepthTrace::rec_trace(trace),
                        )));
                    }
                    return spread_variadic(cx);
                }
                _ => {
                    // Non-array non-any iterables, opaque arrays, etc
                    enum ResolveTo {
                        Iterable,
                        Array,
                    }
                    let resolve_to = match &resolve_spread.rrt_resolve_to {
                        // Spreading iterables in a type context is always OK
                        SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(_, _) => {
                            ResolveTo::Iterable
                        }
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
                                        argument:
                                            flow_js_utils::type_reference_with_reason_for_error(
                                                l,
                                                reason.dupe(),
                                            ),
                                    },
                                )),
                            )?;
                            // Continue as if `any` was spread, which makes the tuple type `any`.
                            return Ok(Some(TailCall::RecFlow(
                                any_t::error(reason.dupe()),
                                u.dupe(),
                                DepthTrace::rec_trace(trace),
                            )));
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
                            Type::new(DefT(
                                arr_reason,
                                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                                    elem_t,
                                    react_dro: None,
                                    literal: ArrLiteral::NonLiteral,
                                }))))),
                            ))
                        }
                    };
                    // The element type is the union of the lower bounds the walk finds for it.
                    let bounds = implicit_instantiation::bounds_of_subtyping(
                        cx,
                        env,
                        reason,
                        1,
                        |cx, markers| (l.dupe(), resolve_to_type(cx, markers[0].dupe())),
                    )?;
                    let collector = type_collector::TypeCollector::create();
                    for t in (bounds.into_iter())
                        .flat_map(implicit_instantiation::MarkerBounds::into_lowers)
                    {
                        collector.add(t);
                    }
                    let elem_t = tvar_resolver::mk_fully_resolved_of_collector(
                        cx,
                        reason.dupe(),
                        &collector,
                    );
                    let resolve_to_type = resolve_to_type(cx, elem_t.dupe());
                    rec_flow_t(cx, env, trace, use_op.dupe(), (l, &resolve_to_type))?;
                    ArrayAT(Box::new(ArrayATData {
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
                DefT(_, deref!(ArrT(_))) => elemt_of_arrtype(&arrtype),
                _ => l.dupe(),
            };
            match &resolve_spread.rrt_resolve_to {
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
                    // each time `l ~> ResolveSpreadT` is processed, it might produce a new
                    // `l ~> ResolveSpreadT` with a new `l`.
                    //
                    // Here is how we avoid this:
                    //
                    // 1. We use ConstFoldExpansion to detect when we see a ResolveSpreadT
                    //    upper bound multiple times
                    // 2. When a ResolveSpreadT upper bound multiple times, we change it into
                    //     a ResolveSpreadT upper bound that resolves to a more general type.
                    //    This should prevent more distinct lower bounds from flowing in
                    // 3. rec_flow caches (l,u) pairs.
                    let pos = resolve_spread.rrt_resolved.len() as i32;
                    const_fold_expansion::guard_type(
                        cx,
                        *cfe_id,
                        &guard_t,
                        pos,
                        |cx, recursion_depth| -> Result<(), FlowJsException> {
                            match recursion_depth {
                                0 => {
                                    // The first time we see this, we process it normally
                                    let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
                                    rrt_resolved.push_front(ResolvedParam::ResolvedSpreadArg(
                                        Box::new(ResolvedSpreadArgData(
                                            reason.dupe(),
                                            arrtype.clone(),
                                            generic.clone(),
                                        )),
                                    ));
                                    resolve_spread_list_rec(
                                        cx,
                                        env,
                                        Some(trace),
                                        use_op.dupe(),
                                        reason_op,
                                        rrt_resolved,
                                        resolve_spread.rrt_unresolved.dupe(),
                                        resolve_spread.rrt_resolve_to.clone(),
                                    )?;
                                }
                                1 => {
                                    let (literal, fresh) = match &resolve_spread.rrt_resolve_to {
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
                                    rec_flow(
                                        cx,
                                        env,
                                        trace,
                                        (
                                            l,
                                            &UseT::new(ResolveSpreadT(Box::new(
                                                ResolveSpreadTData {
                                                    use_op: use_op.dupe(),
                                                    reason: reason_op.dupe(),
                                                    resolve_spread_type: Box::new(
                                                        ResolveSpreadType {
                                                            rrt_resolved: resolve_spread
                                                                .rrt_resolved
                                                                .dupe(),
                                                            rrt_unresolved: resolve_spread
                                                                .rrt_unresolved
                                                                .dupe(),
                                                            rrt_resolve_to:
                                                                SpreadResolve::ResolveSpreadsToArray {
                                                                    tout: tout.dupe(),
                                                                    literal,
                                                                    fresh,
                                                                },
                                                        },
                                                    ),
                                                },
                                            ))),
                                        ),
                                    )?;
                                }
                                // We've already deconstructed, so there's nothing left to do
                                _ => {}
                            }
                            Ok(())
                        },
                    )?;
                }
                SpreadResolve::ResolveSpreadsToMultiflowCallFull(cfe_id, _)
                | SpreadResolve::ResolveSpreadsToMultiflowSubtypeFull(cfe_id, _) => {
                    let pos = resolve_spread.rrt_resolved.len() as i32;
                    const_fold_expansion::guard_type(
                        cx,
                        *cfe_id,
                        &guard_t,
                        pos,
                        |cx, recursion_depth| -> Result<(), FlowJsException> {
                            match recursion_depth {
                                0 => {
                                    // The first time we see this, we process it normally
                                    let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
                                    rrt_resolved.push_front(ResolvedParam::ResolvedSpreadArg(
                                        Box::new(ResolvedSpreadArgData(
                                            reason.dupe(),
                                            arrtype.clone(),
                                            generic.clone(),
                                        )),
                                    ));
                                    resolve_spread_list_rec(
                                        cx,
                                        env,
                                        Some(trace),
                                        use_op.dupe(),
                                        reason_op,
                                        rrt_resolved,
                                        resolve_spread.rrt_unresolved.dupe(),
                                        resolve_spread.rrt_resolve_to.clone(),
                                    )?;
                                }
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
                                        ArrayAT(
                                            deref!(ArrayATData {
                                                elem_t,
                                                tuple_view: Some(_),
                                                react_dro,
                                                strictness_kind,
                                                ..
                                            }),
                                        ) => ArrayAT(Box::new(ArrayATData {
                                            elem_t: elem_t.dupe(),
                                            tuple_view: None,
                                            react_dro: react_dro.clone(),
                                            strictness_kind: *strictness_kind,
                                            literal: arrtype.literal(),
                                            fresh: arrtype.fresh(),
                                        })),
                                        TupleAT(
                                            deref!(TupleATData {
                                                elem_t,
                                                react_dro,
                                                strictness_kind,
                                                ..
                                            }),
                                        ) => ArrayAT(Box::new(ArrayATData {
                                            elem_t: elem_t.dupe(),
                                            tuple_view: None,
                                            react_dro: react_dro.clone(),
                                            strictness_kind: *strictness_kind,
                                            literal: arrtype.literal(),
                                            fresh: arrtype.fresh(),
                                        })),
                                        // These cannot
                                        ArrayAT(
                                            deref!(ArrayATData {
                                                tuple_view: None,
                                                ..
                                            }),
                                        )
                                        | ROArrayAT(deref!(ROArrayATData { .. })) => {
                                            arrtype.clone()
                                        }
                                    };
                                    let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
                                    rrt_resolved.push_front(ResolvedParam::ResolvedSpreadArg(
                                        Box::new(ResolvedSpreadArgData(
                                            reason.dupe(),
                                            new_arrtype,
                                            generic.clone(),
                                        )),
                                    ));
                                    resolve_spread_list_rec(
                                        cx,
                                        env,
                                        Some(trace),
                                        use_op.dupe(),
                                        reason_op,
                                        rrt_resolved,
                                        resolve_spread.rrt_unresolved.dupe(),
                                        resolve_spread.rrt_resolve_to.clone(),
                                    )?;
                                }
                                _ => {}
                            }
                            Ok(())
                        },
                    )?;
                }
                // no caching
                SpreadResolve::ResolveSpreadsToArray { .. } => {
                    let mut rrt_resolved = resolve_spread.rrt_resolved.dupe();
                    rrt_resolved.push_front(ResolvedParam::ResolvedSpreadArg(Box::new(
                        ResolvedSpreadArgData(reason.dupe(), arrtype.clone(), generic.clone()),
                    )));
                    resolve_spread_list_rec(
                        cx,
                        env,
                        Some(trace),
                        use_op.dupe(),
                        reason_op,
                        rrt_resolved,
                        resolve_spread.rrt_unresolved.dupe(),
                        resolve_spread.rrt_resolve_to.clone(),
                    )?;
                }
            }
        }
        // ********************
        // * conditional type *
        // ********************
        (DefT(_, deref!(EmptyT)), ConditionalT(deref!(ConditionalTData { tout, .. }))) => {
            tout.add_including_empty(l.dupe());
        }
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData { tparams, t_out, .. })))),
            ConditionalT(
                deref!(ConditionalTData {
                    use_op,
                    reason: reason_op,
                    ..
                }),
            ),
        ) => {
            let t_ = implicit_instantiation::kit::run_monomorphize(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason_op,
                reason_tapp,
                Vec1::try_from_vec(tparams.to_vec()).unwrap(),
                t_out,
            )?;
            rec_flow(cx, env, trace, (&t_, u))?;
        }
        (
            _,
            ConditionalT(
                deref!(ConditionalTData {
                    use_op,
                    reason,
                    distributive_tparam_name: Some(name),
                    infer_tparams,
                    extends_t,
                    true_t,
                    false_t,
                    tout,
                    ..
                }),
            ),
        ) => {
            let DestructorConditionalTypeData {
                infer_tparams,
                extends_t,
                true_t,
                ..
            } = &type_subst::rename_infer_tparams_apart(
                cx,
                l,
                &DestructorConditionalTypeData {
                    distributive_tparam_name: Some(name.dupe()),
                    infer_tparams: infer_tparams.dupe(),
                    extends_t: extends_t.dupe(),
                    true_t: true_t.dupe(),
                    false_t: false_t.dupe(),
                },
            );
            let subst = flow_js_utils::mk_distributive_tparam_subst_fn(
                cx,
                Some(use_op.dupe()),
                name.dupe(),
                l.dupe(),
            );
            let new_infer_tparams: Vec<_> = infer_tparams
                .iter()
                .map(|tparam| {
                    TypeParam::new(TypeParamInner {
                        bound: subst(cx, tparam.bound.dupe()),
                        reason: tparam.reason.dupe(),
                        name: tparam.name.dupe(),
                        polarity: tparam.polarity,
                        default: tparam.default.dupe(),
                        is_this: tparam.is_this,
                        is_const: tparam.is_const,
                        recursive: tparam.recursive,
                    })
                })
                .collect();
            let extends_t = subst(cx, extends_t.dupe());
            // A member that is still a type parameter, or an intersection, is known to satisfy the
            // extends type in the true branch, which matters when the conditional type is kept
            // abstract.
            let narrowed_true_t = type_util::narrow_tparam(l, extends_t.dupe()).map(|narrowed| {
                flow_js_utils::mk_distributive_tparam_subst_fn(
                    cx,
                    Some(use_op.dupe()),
                    name.dupe(),
                    narrowed,
                )(cx, true_t.dupe())
            });
            let true_t = subst(cx, true_t.dupe());
            let false_t = subst(cx, false_t.dupe());
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(ConditionalT(Box::new(ConditionalTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        distributive_tparam_name: None,
                        infer_tparams: new_infer_tparams.into(),
                        extends_t,
                        true_t,
                        narrowed_true_t,
                        false_t,
                        tout: tout.dupe(),
                    }))),
                ),
            )?;
        }
        (
            _,
            ConditionalT(
                deref!(ConditionalTData {
                    use_op,
                    reason,
                    distributive_tparam_name: None,
                    infer_tparams,
                    extends_t,
                    true_t,
                    narrowed_true_t,
                    false_t,
                    tout,
                }),
            ),
        ) => {
            let check_t = monomorphize_intersection_members(cx, env, trace, use_op, reason, l)?
                .unwrap_or_else(|| l.dupe());
            let result = implicit_instantiation::kit::run_conditional(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason,
                infer_tparams,
                &check_t,
                extends_t,
                true_t,
                narrowed_true_t.as_ref(),
                false_t,
            )?;
            tout.add(result);
        }
        // singleton lower bounds are equivalent to the corresponding
        // primitive with a literal constraint. These conversions are
        // low precedence to allow equality exploits above, such as
        // the UnionT membership check, to fire.
        // TODO we can move to a single representation for singletons -
        // either SingletonFooT or (FooT <literal foo>) - if we can
        // ensure that their meaning as upper bounds is unambiguous.
        // Currently a SingletonFooT means the constrained type,
        // but the literal in (FooT <literal>) is a no-op.
        // Abstractly it should be totally possible to scrub literals
        // from the latter kind of flow, but it's unclear how difficult
        // it would be in practice.
        (
            DefT(_, deref!(SingletonStrT { .. } | SingletonNumT { .. } | SingletonBoolT { .. })),
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos_l, u_inner))?;
        }
        // NullProtoT is necessary as an upper bound, to distinguish between
        // ObjT ~> NullProtoT constraints and ObjT ~> NullT ones, but as a lower
        // bound, it's the same as NullT
        (NullProtoT(reason), _) => {
            let null_t = Type::new(DefT(reason.dupe(), DefT::new(NullT(NullSource::Normal))));
            rec_flow(cx, env, trace, (&null_t, u))?;
        }
        // ********************
        // * mixin conversion *
        // ********************

        // A class can be viewed as a mixin by extracting its immediate properties,
        // and "erasing" its static and super
        #[rustfmt::skip]
        (
            DefT(class_reason, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                instance,
                is_this,
                subst_name,
                ..
            })))))),
            MixinT(r, collector),
        ) => {
            let inst = &instance.inst;
            let static_ = Type::new(ObjProtoT(r.dupe()));
            let super_ = Type::new(ObjProtoT(r.dupe()));
            let new_instance = InstanceT::new(InstanceTInner {
                static_,
                super_,
                implements: Rc::from([]),
                inst: inst.clone(),
            });
            let new_this_inst = Type::new(ThisInstanceT(Box::new(ThisInstanceTData {
                reason: r.dupe(),
                instance: new_instance,
                is_this: *is_this,
                subst_name: subst_name.dupe(),
            })));
            let new_l = Type::new(DefT(class_reason.dupe(), DefT::new(ClassT(new_this_inst))));
            collector.add(new_l);
        }

        #[rustfmt::skip]
        (
            DefT(_, deref!(PolyT(deref!(PolyTData {
                kind: poly_kind,
                tparams_loc,
                tparams: xs,
                t_out: deref!(DefT(class_r, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                    instance,
                    is_this,
                    subst_name,
                    ..
                }))))))),
                strictness_kind,
                ..
            })))),
            MixinT(r, collector),
        ) => {
            let inst = &instance.inst;
            let static_ = Type::new(ObjProtoT(r.dupe()));
            let super_ = Type::new(ObjProtoT(r.dupe()));
            let new_instance = InstanceT::new(InstanceTInner {
                static_,
                super_,
                implements: Rc::from([]),
                inst: inst.clone(),
            });
            let new_this_inst = Type::new(ThisInstanceT(Box::new(ThisInstanceTData {
                reason: r.dupe(),
                instance: new_instance,
                is_this: *is_this,
                subst_name: subst_name.dupe(),
            })));
            let class_t = Type::new(DefT(class_r.dupe(), DefT::new(ClassT(new_this_inst))));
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
        (AnyT(_, _) | PlaceholderT(_), MixinT(r, collector)) => {
            let any = flow_js_utils::any_result(l, r.dupe());
            collector.add(any);
        }
        // TODO: it is conceivable that other things (e.g. functions) could also be
        // viewed as mixins (e.g. by extracting properties in their prototypes), but
        // such enhancements are left as future work.

        // ***************************************
        // * generic function may be specialized *
        // ***************************************

        // Instantiate a polymorphic definition using the supplied type
        // arguments. Use the instantiation cache if directed to do so by the
        // operation. (SpecializeT operations are created when processing TypeAppT
        // types, so the decision to cache or not originates there.) A
        // specialization without an upper bound only checks the type arguments
        // of a type application where it is written.
        #[rustfmt::skip]
        (
            DefT(_, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: xs, t_out: t, id, ..
            })))),
            SpecializeT(deref!(SpecializeTData {
                use_op,
                reason: reason_op,
                reason2: reason_tapp,
                mode,
                from_value,
                strictness_kind,
            })),
        ) => {
            let xs = Vec1::try_from_vec(xs.to_vec()).unwrap();
            match mode {
                SpecializeMode::Expand { targs, upper } => {
                    let ts_val = targs
                        .as_ref()
                        .map(|rc| rc.dupe())
                        .unwrap_or_else(|| Rc::from([]));
                    let t_ = FlowJs::mk_typeapp_of_poly_with_env(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason_op,
                        reason_tapp,
                        id.dupe(),
                        tparams_loc.dupe(),
                        xs,
                        t,
                        ts_val,
                        *strictness_kind,
                    )?;
                    continue_(cx, env, trace, &t_, upper)?;
                }
                SpecializeMode::Validate { targs } => {
                    let ts_val = targs
                        .as_ref()
                        .map(|rc| rc.to_vec())
                        .unwrap_or_default();
                    flow_js_utils::instantiation_kit::validate_type_args::<FlowJs>(
                        cx,
                        env,
                        trace,
                        use_op.dupe(),
                        reason_op,
                        reason_tapp,
                        Some(t),
                        tparams_loc.dupe(),
                        &xs,
                        ts_val,
                    )?;
                    // Whether the definition can be used as a type does not depend on the type
                    // arguments, so it is checked without instantiating it.
                    if !from_value {
                        mk_instance_source(
                            cx,
                            env,
                            TypeTKind::InstanceKind,
                            Some(trace),
                            reason_tapp,
                            reason_op,
                            false,
                            t,
                            *strictness_kind,
                        )?;
                    }
                }
            }
        }
        // A reference without type arguments to a definition that is not polymorphic has
        // nothing to check where it is written.
        (
            DefT(..),
            SpecializeT(
                deref!(SpecializeTData {
                    mode: SpecializeMode::Validate { targs: None },
                    ..
                }),
            ),
        ) => {}
        // empty targs specialization of non-polymorphic classes is a no-op
        (
            DefT(_, deref!(ClassT(_))),
            SpecializeT(
                deref!(SpecializeTData {
                    mode: SpecializeMode::Expand { targs: None, upper },
                    ..
                }),
            ),
        ) => {
            continue_(cx, env, trace, l, upper)?;
        }
        // A value with a construct signature (or failing that, a `prototype`)
        // is class-like, so it can be extended; see [specialize_constructor].
        // Explicit type arguments on a construct-signature value specialize the
        // signature rather than the interface that contains it.
        (
            DefT(reason_l, deref!(InstanceT(instance))),
            SpecializeT(
                deref!(SpecializeTData {
                    use_op,
                    reason: reason_op,
                    reason2: reason_tapp,
                    mode,
                    from_value,
                    strictness_kind,
                }),
            ),
        ) => {
            enum InstanceSpecialize<'a> {
                Expand(&'a Rc<[Type]>, &'a Cont<Cx>),
                Validate(&'a Rc<[(Type, ALoc)]>),
            }
            let target = match mode {
                SpecializeMode::Expand { targs: None, upper } => {
                    specialize_constructor(cx, env, trace, l, use_op, u, upper)?;
                    None
                }
                SpecializeMode::Validate { targs: None } => None,
                SpecializeMode::Expand {
                    targs: Some(ts),
                    upper,
                } => Some(InstanceSpecialize::Expand(ts, upper)),
                SpecializeMode::Validate { targs: Some(ts) } => {
                    Some(InstanceSpecialize::Validate(ts))
                }
            };
            if let Some(target) = target {
                let num_targs = match target {
                    InstanceSpecialize::Expand(ts, _) => ts.len(),
                    InstanceSpecialize::Validate(ts) => ts.len(),
                };
                let concretize =
                    |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                        helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                    };
                let construct_ts = flow_js_utils::collect_construct_ts(&concretize, cx, l)?;
                // Each overload that accepts the type arguments is specialized on its own,
                // and checking the arguments without a result only needs the first. Without
                // one, the combined signature is, so that specializing it reports the
                // mismatch.
                let accepting_ts = flow_js_utils::construct_ts_for_targs(&construct_ts, num_targs);
                let construct_ts: Vec<Type> = if accepting_ts.is_empty() {
                    flow_js_utils::combine_construct_ts(construct_ts)
                        .into_iter()
                        .collect()
                } else {
                    accepting_ts
                };
                match (construct_ts.as_slice(), target) {
                    ([_, ..], InstanceSpecialize::Expand(ts, upper)) => {
                        let specialized_ts = construct_ts
                            .iter()
                            .map(|construct_t| {
                                let collector = type_collector::TypeCollector::create();
                                rec_flow(
                                    cx,
                                    env,
                                    trace,
                                    (
                                        construct_t,
                                        &UseT::new(SpecializeT(Box::new(SpecializeTData {
                                            use_op: use_op.dupe(),
                                            reason: reason_op.dupe(),
                                            reason2: reason_tapp.dupe(),
                                            mode: SpecializeMode::Expand {
                                                targs: Some(ts.dupe()),
                                                upper: Box::new(Cont::Collect(collector.dupe())),
                                            },
                                            from_value: true,
                                            strictness_kind: *strictness_kind,
                                        }))),
                                    ),
                                )?;
                                Ok(collector.union_opt(reason_tapp.dupe()).unwrap_or_else(|| {
                                    crate::tvar_resolver::default_no_lowers(reason_tapp)
                                }))
                            })
                            .collect::<Result<Vec<_>, FlowJsException>>()?;
                        let inst = InstType::new(InstTypeInner {
                            inst_construct_t: flow_js_utils::combine_construct_ts(specialized_ts)
                                .map(|t| cx.make_call_prop(t)),
                            ..(*instance.inst).clone()
                        });
                        let specialized_interface = Type::new(DefT(
                            reason_l.dupe(),
                            DefT::new(InstanceT(Rc::new(InstanceT::new(InstanceTInner {
                                inst,
                                static_: instance.static_.dupe(),
                                super_: instance.super_.dupe(),
                                implements: instance.implements.dupe(),
                            })))),
                        ));
                        continue_(cx, env, trace, &specialized_interface, upper)?;
                    }
                    ([construct_t, ..], InstanceSpecialize::Validate(ts)) => {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (
                                construct_t,
                                &UseT::new(SpecializeT(Box::new(SpecializeTData {
                                    use_op: use_op.dupe(),
                                    reason: reason_op.dupe(),
                                    reason2: reason_tapp.dupe(),
                                    mode: SpecializeMode::Validate {
                                        targs: Some(ts.dupe()),
                                    },
                                    from_value: true,
                                    strictness_kind: *strictness_kind,
                                }))),
                            ),
                        )?;
                        if !from_value {
                            mk_instance_source(
                                cx,
                                env,
                                TypeTKind::InstanceKind,
                                Some(trace),
                                reason_tapp,
                                reason_op,
                                false,
                                l,
                                *strictness_kind,
                            )?;
                        }
                    }
                    ([], InstanceSpecialize::Expand(_, upper)) => {
                        let any = any_t::make(AnySource::AnyError(None), reason_l.dupe());
                        continue_(cx, env, trace, &any, upper)?;
                    }
                    ([], InstanceSpecialize::Validate(_)) => {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            flow_js_utils::incompatible_type_error(
                                l,
                                IncompatibleUpperData {
                                    loc: flow_js_utils::error_message_loc_of_upper(u),
                                    kind: flow_js_utils::error_message_kind_of_upper(u),
                                },
                                Some(use_op.dupe()),
                            ),
                        )?;
                    }
                }
            }
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            SpecializeT(
                deref!(SpecializeTData {
                    use_op: _,
                    reason: reason_op,
                    reason2: reason_tapp,
                    mode,
                    from_value,
                    strictness_kind,
                }),
            ),
        ) => match mode {
            SpecializeMode::Expand { upper, .. } => continue_(cx, env, trace, l, upper)?,
            SpecializeMode::Validate { .. } if !from_value => {
                mk_instance_source(
                    cx,
                    env,
                    TypeTKind::InstanceKind,
                    Some(trace),
                    reason_tapp,
                    reason_op,
                    false,
                    l,
                    *strictness_kind,
                )?;
            }
            SpecializeMode::Validate { .. } => {}
        },
        // this-specialize a this-abstracted class by substituting This
        #[rustfmt::skip]
        (
            DefT(_, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                reason: inst_r,
                instance: i,
                subst_name,
                ..
            })))))),
            ThisSpecializeT(r, this, k),
        ) => {
            let def_t = flow_js_utils::this_specialize_instance(cx, l, inst_r, i, subst_name, this);
            continue_repos(cx, env, trace, r, false, &def_t, k)?;
        }
        // this-specialize a this-abstracted interface
        (
            ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: inst_r,
                    instance: i,
                    subst_name,
                    ..
                }),
            ),
            ThisSpecializeT(r, this, k),
        ) => {
            let def_t = flow_js_utils::this_specialize_instance(cx, l, inst_r, i, subst_name, this);
            continue_repos(cx, env, trace, r, false, &def_t, k)?;
        }
        // this-specialization of non-this-abstracted classes is a no-op
        (DefT(_, deref!(ClassT(i))), ThisSpecializeT(r, _this, k)) => {
            // TODO: check that this is a subtype of i?
            continue_repos(cx, env, trace, r, false, i, k)?;
        }
        // Extending a value with a construct signature; see
        // [this_specialize_constructor].
        (DefT(_, deref!(InstanceT(_))), ThisSpecializeT(r, this, k)) => {
            this_specialize_constructor(cx, env, trace, l, r, this, k)?;
        }
        (AnyT(_, _) | PlaceholderT(_), ThisSpecializeT(r, _, k)) => {
            continue_repos(cx, env, trace, r, false, l, k)?;
        }
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos_l, u_inner))?;
        }
        (
            DefT(_, deref!(ClassT(deref!(ThisInstanceT(..))))),
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            rec_flow(cx, env, trace, (&repos_l, u_inner))?;
        }
        // Special case for `_ instanceof C` where C is polymorphic
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, ..
            })))),
            ConcretizeT(deref!(ConcretizeTData {
                reason: reason_op,
                kind:
                    ConcretizationKind::ConcretizeForPredicate(
                        PredicateConcretetizerVariant::ConcretizeRHSForInstanceOfPredicateTest,
                    ),
                ..
            })),
        ) => {
            let new_l = instantiate_poly_default_args(
                cx,
                env,
                trace,
                unknown_use(),
                reason_op,
                reason_tapp,
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t.dupe(),
            )?;
            rec_flow(cx, env, trace, (&new_l, u))?;
        }
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForPredicate(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDestructuring
                        | ConcretizationKind::ConcretizeForUnusedPromiseCheck,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // A polymorphic value is not empty, so the conditional type switch below passes it on
        // without instantiating it.
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            CondT(
                deref!(CondTData {
                    opt_type: then_t_opt,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(then_t_opt.as_ref().unwrap_or(l).dupe());
        }

        // The rules below are hit when a polymorphic type appears outside a
        // type application expression - i.e. not followed by a type argument list
        // delimited by angle brackets.
        // We want to require full expressions in type positions like annotations,
        // but allow use of polymorphically-typed values - for example, in class
        // extends clauses and at function call sites - without explicit type
        // arguments, since typically they're easily inferred from context.
        //
        // We are calling the static callable method of a class. We need to be careful
        // not to apply the targs at this point, because this PolyT represents the class
        // and not the static function that's being called. We implicitly instantiate
        // the instance's tparams using the bounds and then forward the result original call
        // instead of consuming the method call's type arguments.
        //
        // We use the bounds to explicitly instantiate so that we don't create yet another implicit
        // instantiation here that would be un-annotatable.
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc,
                tparams: ids,
                t_out: t @ deref!(DefT(_, deref!(ClassT(deref!(ThisInstanceT(..)))))),
                ..
            })))),
            CallT(deref!(CallTData {
                use_op,
                reason: reason_op,
                ..
            })),
        ) => {
            let ids = Vec1::try_from_vec(ids.to_vec()).unwrap();
            let targs = ids.iter().map(|tparam| (tparam.bound.dupe(), None)).collect();
            let (t_, _) = flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason_op,
                reason_tapp,
                TypeArgCheck::Bounds,
                tparams_loc.dupe(),
                &ids,
                t.dupe(),
                targs,
            )?;
            rec_flow(cx, env, trace, (&t_, u))?;
        }
        // Reading the statics of a polymorphic class instantiates the instance's tparams with
        // their bounds too, rather than implicitly instantiating them from the operation: the
        // statics cannot reference them, so only a `this` type in a static member observes the
        // instantiation, and nothing in the statics constrains them.
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc,
                tparams: ids,
                t_out: t @ deref!(DefT(_, deref!(ClassT(deref!(ThisInstanceT(..)))))),
                ..
            })))),
            _,
        ) if flow_js_utils::object_like_op(u) || matches!(u.deref(), CallElemT(..)) =>
        {
            let reason_op = upper_operation_reason_or(u, reason_tapp);
            let use_op = use_op_of_use_t(u).unwrap_or_else(unknown_use);
            let ids = Vec1::try_from_vec(ids.to_vec()).unwrap();
            let targs = flow_js_utils::instantiate_poly_param_upper_bounds(cx, &ids)
                .into_iter()
                .map(|t| (t, None))
                .collect();
            let (t_, _) = flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
                cx,
                env,
                trace,
                use_op,
                &reason_op,
                reason_tapp,
                TypeArgCheck::Bounds,
                tparams_loc.dupe(),
                &ids,
                t.dupe(),
                targs,
            )?;
            rec_flow(cx, env, trace, (&t_, u))?;
        }
        // We use the ConcretizeCallee action to simplify types for hint decomposition.
        // After having instantiated polymorphic classes on static calls (case above),
        // we can just return the remaining polymorphic types, since there is not
        // much we can do about them here. These will be handled by the hint
        // decomposition code that has some knowledge of the call arguments.
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            CallT(
                deref!(CallTData {
                    call_action: deref!(CallAction::ConcretizeCallee(tout)),
                    ..
                }),
            ),
        ) => {
            tout.add(l.dupe());
        }

        // Calls to polymorphic functions may cause non-termination, e.g. when the
        // results of the calls feed back as subtle variations of the original
        // arguments. This is similar to how we may have non-termination with
        // method calls on type applications. Thus, it makes sense to replicate
        // the specialization caching mechanism used in TypeAppT ~> MethodT to
        // avoid non-termination in PolyT ~> CallT.
        //
        // As it turns out, we need a bit more work here. A call may invoke
        // different cases of an overloaded polymorphic function on different
        // arguments, so we use the reasons of arguments in addition to the reason
        // of the call as keys for caching instantiations.
        //
        // On the other hand, even the reasons of arguments may not offer sufficient
        // distinguishing power when the arguments have not been concretized:
        // differently typed arguments could be incorrectly summarized by common
        // type variables they flow to, causing spurious errors.
        //
        // NOTE: This is probably not the final word on non-termination with
        // generics. We need to separate the double duty of reasons in the current
        // implementation as error positions and as caching keys. As error
        // positions we should be able to subject reasons to arbitrary tweaking,
        // without fearing regressions in termination guarantees.
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            CallT(deref!(CallTData {
                use_op,
                reason: reason_op,
                call_action: deref!(CallAction::Funcalltype(deref!(calltype))),
                return_hint,
            })),
        ) => {
            let lparts = (
                reason_tapp.dupe(),
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t.dupe(),
            );
            let uparts = (
                use_op.dupe(),
                reason_op.dupe(),
                calltype.call_targs.dupe(),
                return_hint.clone(),
            );
            let l_clone = l.dupe();
            let tparams_loc_c = tparams_loc.dupe();
            let ids_c = ids.dupe();
            let t_c = t.dupe();
            let strictness_kind_c = *strictness_kind;
            let use_op_c = use_op.dupe();
            let reason_op_c = reason_op.dupe();
            let calltype_c = calltype.clone();
            let check = move || {
                flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck::of_call(
                    l_clone.dupe(),
                    (
                        tparams_loc_c.dupe(),
                        Vec1::try_from_vec(ids_c.to_vec()).unwrap(),
                        t_c.dupe(),
                        strictness_kind_c,
                    ),
                    use_op_c.dupe(),
                    reason_op_c.dupe(),
                    flow_typing_implicit_instantiation_check::Call::from_funcall(
                        calltype_c.clone(),
                    ),
                )
            };
            let (t_, targs) =
                instantiate_poly_call_or_new_with_soln(cx, env, trace, lparts, uparts, &check)?;
            let new_calltype = FuncallType {
                call_targs: None,
                call_specialized_callee: calltype.call_specialized_callee.as_ref().map(|c| {
                    SpecializedCallee {
                        instantiation: Some(CalleeInstantiation {
                            poly: l.dupe(),
                            targs: targs.into(),
                        }),
                        ..c.clone()
                    }
                }),
                ..calltype.clone()
            };
            let new_u = UseT::new(CallT(Box::new(CallTData {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                call_action: Box::new(CallAction::Funcalltype(Box::new(new_calltype))),
                return_hint: return_hint.clone(),
            })));
            rec_flow(cx, env, trace, (&t_, &new_u))?;
        }
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            ConstructorT(deref!(ctor_data)),
        ) => {
            let lparts = (
                reason_tapp.dupe(),
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t.dupe(),
            );
            let uparts = (
                ctor_data.use_op.dupe(),
                ctor_data.reason.dupe(),
                ctor_data.targs.dupe(),
                ctor_data.return_hint.clone(),
            );
            let l_clone = l.dupe();
            let tparams_loc_c = tparams_loc.dupe();
            let ids_c = ids.dupe();
            let t_c = t.dupe();
            let strictness_kind_c = *strictness_kind;
            let use_op_c = ctor_data.use_op.dupe();
            let reason_op_c = ctor_data.reason.dupe();
            let targs_c = ctor_data.targs.dupe();
            let args_c = ctor_data.args.dupe();
            let check = move || {
                flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck::of_ctor(
                    l_clone.dupe(),
                    (
                        tparams_loc_c.dupe(),
                        Vec1::try_from_vec(ids_c.to_vec()).unwrap(),
                        t_c.dupe(),
                        strictness_kind_c,
                    ),
                    use_op_c.dupe(),
                    reason_op_c.dupe(),
                    targs_c.dupe(),
                    args_c.dupe(),
                )
            };
            let (t_, targs) =
                instantiate_poly_call_or_new_with_soln(cx, env, trace, lparts, uparts, &check)?;
            let new_u = UseT::new(ConstructorT(Box::new(ConstructorTData {
                use_op: ctor_data.use_op.dupe(),
                reason: ctor_data.reason.dupe(),
                targs: None,
                args: ctor_data.args.dupe(),
                tout: ctor_data.tout.dupe(),
                return_hint: ctor_data.return_hint.clone(),
                specialized_ctor: ctor_data.specialized_ctor.as_ref().map(|c| SpecializedCallee {
                    instantiation: Some(CalleeInstantiation {
                        poly: l.dupe(),
                        targs: targs.into(),
                    }),
                    ..c.clone()
                }),
            })));
            rec_flow(cx, env, trace, (&t_, &new_u))?;
        }
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            ReactKitT(deref!(ReactKitTData {
                use_op,
                reason: reason_op,
                tool: deref!(react::Tool::CreateElement(deref!(react::CreateElementData {
                    jsx_props,
                    return_hint,
                    targs,
                    tout,
                    specialized_component,
                    specialized_props,
                    ..
                }))),
            })),
        ) => {
            let lparts = (
                reason_tapp.dupe(),
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t.dupe(),
            );
            let uparts = (
                use_op.dupe(),
                reason_op.dupe(),
                targs.dupe(),
                return_hint.clone(),
            );
            let l_clone = l.dupe();
            let tparams_loc_c = tparams_loc.dupe();
            let ids_c = ids.dupe();
            let t_c = t.dupe();
            let strictness_kind_c = *strictness_kind;
            let use_op_c = use_op.dupe();
            let reason_op_c = reason_op.dupe();
            let jsx_props_c = jsx_props.dupe();
            let targs_c = targs.dupe();
            let check = move || {
                flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck::of_react_jsx(
                    l_clone.dupe(),
                    (
                        tparams_loc_c.dupe(),
                        Vec1::try_from_vec(ids_c.to_vec()).unwrap(),
                        t_c.dupe(),
                        strictness_kind_c,
                    ),
                    use_op_c.dupe(),
                    reason_op_c.dupe(),
                    jsx_props_c.dupe(),
                    targs_c.dupe(),
                )
            };
            let (t_, inferred_targs) =
                instantiate_poly_call_or_new_with_soln(cx, env, trace, lparts, uparts, &check)?;
            let new_u = UseT::new(ReactKitT(Box::new(ReactKitTData {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                tool: Box::new(react::Tool::<Cx>::CreateElement(Box::new(
                    react::CreateElementData {
                        component: t_.dupe(),
                        jsx_props: jsx_props.dupe(),
                        return_hint: return_hint.clone(),
                        targs: None,
                        tout: tout.dupe(),
                        inferred_targs: Some(inferred_targs.into()),
                        specialized_component: specialized_component.clone(),
                        specialized_props: specialized_props.clone(),
                    },
                ))),
            })));
            rec_flow(cx, env, trace, (&t_, &new_u))?;
        }
        (
            DefT(r, callable_def),
            ReactKitT(
                deref!(ReactKitTData {
                    use_op: _,
                    reason: _,
                    tool: deref!(
                        (react::Tool::CreateElement(..)
                            | react::Tool::GetConfig { .. }
                            | react::Tool::ConfigCheck { .. })
                    ),
                }),
            ),
        ) if let Some(id) = callable_def.callable_object_signature()
            && {
                let found = cx.find_call(id);
                match found.deref() {
                    #[rustfmt::skip]
                DefT(_, deref!(PolyT(deref!(PolyTData {
                    t_out: deref!(DefT(_, deref!(FunT(_, _)))), ..
                })))) => {
                    let fun_t_repos = type_util::mod_reason_of_t(&|_| r.dupe(), &found);
                    rec_flow(cx, env, trace, (&fun_t_repos, u))?;
                    true
                }
                    _ => false,
                }
            } => {}
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData { tparams, t_out, .. })))),
            ReactKitT(
                deref!(ReactKitTData {
                    use_op,
                    reason: reason_op,
                    tool: deref!(react::Tool::GetConfig { .. }),
                }),
            ),
        ) => {
            let t_ = implicit_instantiation::kit::run_monomorphize(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason_op,
                reason_tapp,
                Vec1::try_from_vec(tparams.to_vec()).unwrap(),
                t_out,
            )?;
            rec_flow(cx, env, trace, (&t_, u))?;
        }

        // ******************************
        // * functions statics - part A *
        // ******************************
        #[rustfmt::skip]
        (
            DefT(reason, deref!(FunT(static_, _)))
            | DefT(_, deref!(PolyT(deref!(PolyTData {
                t_out: deref!(DefT(reason, deref!(FunT(static_, _)))), ..
            })))),
            MethodT(deref!(MethodTData {
                use_op,
                reason: reason_call,
                prop_reason: reason_lookup,
                propref,
                method_action: action,
            })),
        ) => {
            // Class methods carry `dummy_static` statics, so the lookup below
            // resolves on `any` and never reaches the `FunProtoT` arm that
            // records `Function.prototype` accesses. Record it here instead --
            // the receiver is a function, so `.call`/`.apply`/`.bind` can only
            // be the `Function.prototype` ones.
            let method_static = if let PropRef::Named {
                reason: reason_prop,
                name,
                ..
            } = &**propref
                && matches!(name.as_str_opt(), Some("apply" | "bind" | "call"))
                && matches!(
                    static_.deref(),
                    AnyT(_, AnySource::Unsound(UnsoundnessKind::DummyStatic))
                ) {
                cx.record_fun_proto_method_lookup(reason_prop.loc().dupe());
                if name.as_str_opt() == Some("bind") {
                    Type::new(FunProtoT(reason_lookup.dupe()))
                } else {
                    static_.dupe()
                }
            } else {
                static_.dupe()
            };
            let method_type = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    let use_t = UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                    })));
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &method_static,
                            &UseT::new(ReposLowerT {
                                reason: reason.dupe(),
                                use_desc: false,
                                use_t: Box::new(use_t),
                            }),
                        ),
                    )
                },
            )?;
            apply_method_action(
                cx,
                env,
                trace,
                &method_type,
                use_op.dupe(),
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        // As above, the statics of a polymorphic function do not depend on its type
        // parameters, so the function is not instantiated to read them.
        #[rustfmt::skip]
        (
            DefT(_, deref!(PolyT(deref!(PolyTData {
                t_out: t_out @ deref!(DefT(_, deref!(FunT(_, _)))), ..
            })))),
            _,
        ) if flow_js_utils::object_like_op(u) => {
            rec_flow(cx, env, trace, (t_out, u))?;
        }
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            _,
        ) => {
            let reason_op = upper_operation_reason_or(u, reason_tapp);
            let use_op = match use_op_of_use_t(u) {
                Some(use_op) => use_op,
                None => unknown_use(),
            };
            let poly_t = (
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec())
                    .expect("should have nonempty polymorphic type parameters"),
                t.dupe(),
            );
            let method = match u.deref() {
                MethodT(data) if !env.in_implicit_instantiation() => {
                    match data.method_action.as_ref() {
                        MethodAction::CallM(call) => {
                            Some((data, &call.methodcalltype, &call.return_hint, None))
                        }
                        MethodAction::ChainM(chain) => Some((
                            data,
                            &chain.methodcalltype,
                            &chain.return_hint,
                            Some(MethodOptionalChain {
                                exp_reason: chain.exp_reason.dupe(),
                                lhs_reason: chain.lhs_reason.dupe(),
                                lhs_expression: chain.lhs_expression.dupe(),
                            }),
                        )),
                        MethodAction::NoMethodAction(_) => None,
                    }
                }
                _ => None,
            };
            let (t_, _) = if let Some((data, call, return_hint, optional_chain)) = method {
                let check = ImplicitInstantiationCheck {
                    lhs: l.dupe(),
                    poly_t: (poly_t.0, poly_t.1, poly_t.2, *strictness_kind),
                    operation: (
                        use_op.dupe(),
                        reason_op.dupe(),
                        Operation::Method {
                            prop_reason: data.prop_reason.dupe(),
                            propref: data.propref.as_ref().clone(),
                            call: call.clone(),
                            optional_chain,
                        },
                    ),
                };
                implicit_instantiation::kit::run_call(
                    cx,
                    env,
                    &check,
                    return_hint,
                    trace,
                    use_op,
                    &reason_op,
                    reason_tapp,
                )?
            } else {
                // Nothing solves the type arguments for a use other than a call, so they are the
                // bounds of the type parameters, as for the statics of a polymorphic class above.
                let targs = flow_js_utils::instantiate_poly_param_upper_bounds(cx, &poly_t.1)
                    .into_iter()
                    .map(|t| (t, None))
                    .collect();
                flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
                    cx,
                    env,
                    trace,
                    use_op,
                    &reason_op,
                    reason_tapp,
                    TypeArgCheck::Bounds,
                    poly_t.0,
                    &poly_t.1,
                    poly_t.2,
                    targs,
                )?
            };
            rec_flow(cx, env, trace, (&t_, u))?;
        }
        // when a this-abstracted class flows to upper bounds, fix the class
        #[rustfmt::skip]
        (
            DefT(class_r, deref!(ClassT(deref!(ThisInstanceT(deref!(ThisInstanceTData {
                reason: r,
                instance: i,
                is_this: this,
                subst_name,
            })))))),
            _,
        ) => {
            let reason = upper_operation_reason_or(u, r);
            let fixed =
                flow_js_utils::fix_this_instance(cx, reason, r.dupe(), i, *this, subst_name.dupe());
            let new_l = Type::new(DefT(class_r.dupe(), DefT::new(ClassT(fixed))));
            rec_flow(cx, env, trace, (&new_l, u))?;
        }
        (
            ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: r,
                    instance: i,
                    is_this: this,
                    subst_name,
                }),
            ),
            _,
        ) => {
            let reason = upper_operation_reason_or(u, r);
            let fixed =
                flow_js_utils::fix_this_instance(cx, reason, r.dupe(), i, *this, subst_name.dupe());
            rec_flow(cx, env, trace, (&fixed, u))?;
        }

        // *****************************
        // * React Abstract Components *
        // *****************************
        (
            DefT(r, deref!(ReactAbstractComponentT(deref!(_)))),
            TestPropT(..) | GetPropT(..) | SetPropT(..) | GetElemT(..) | SetElemT(..),
        ) => {
            let statics = FlowJs::get_builtin_type_with_env(
                cx,
                env,
                Some(trace),
                r,
                None,
                "React$AbstractComponentStatics",
            )?;
            rec_flow(cx, env, trace, (&statics, u))?;
        }
        // Components can never be called
        (
            DefT(_, deref!(ReactAbstractComponentT(deref!(_)))),
            CallT(
                deref!(CallTData {
                    use_op,
                    reason,
                    call_action: deref!(CallAction::Funcalltype(deref!(calltype))),
                    ..
                }),
            ),
        ) => {
            let loc = call_callee_loc(use_op, reason.loc()).dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ECannotCallReactComponent {
                    component: flow_js_utils::type_reference_at_loc_for_error(l, loc),
                },
            )?;
            let any_err = any_t::error(reason.dupe());
            calltype.call_tout.add(any_err);
        }

        // ***********************************************
        // * function types deconstruct into their parts *
        // ***********************************************

        // FunT ~> CallT
        (
            DefT(_, deref!(FunT(_, _))),
            CallT(
                deref!(CallTData {
                    call_action: deref!(CallAction::ConcretizeCallee(tout)),
                    ..
                }),
            ),
        ) => {
            tout.add(l.dupe());
        }
        (
            DefT(reason_fundef, deref!(FunT(_, funtype))),
            CallT(
                deref!(CallTData {
                    use_op,
                    reason: reason_callsite,
                    call_action: deref!(CallAction::Funcalltype(deref!(calltype))),
                    return_hint: _,
                }),
            ),
        ) => {
            let return_t = match &funtype.effect_ {
                ReactEffectType::HookDecl(_) | ReactEffectType::HookAnnot => {
                    if cx.react_rule_enabled(
                        flow_common::options::ReactRule::DeepReadOnlyHookReturns,
                    ) {
                        let ret_reason = reason_of_t(&funtype.return_t);
                        let destructor = Destructor::ReactDRO(Box::new(ReactDro(
                            reason_fundef.def_loc().dupe(),
                            DroType::HookReturn,
                        )));
                        Type::new(EvalT {
                            type_: funtype.return_t.dupe(),
                            defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                                unknown_use(),
                                ret_reason.dupe(),
                                Rc::new(destructor),
                            )),
                            id: eval::Id::generate_id(),
                        })
                    } else {
                        funtype.return_t.dupe()
                    }
                }
                ReactEffectType::ArbitraryEffect | ReactEffectType::AnyEffect => {
                    funtype.return_t.dupe()
                }
            };
            let (o1, _) = &funtype.this_t;
            let t1 = &return_t;
            let o2 = &calltype.call_this_t;
            let call_targs = &calltype.call_targs;
            let tins2 = &calltype.call_args_tlist;
            let t2 = &calltype.call_tout;
            let call_strict_arity = calltype.call_strict_arity;
            let call_specialized_callee = &calltype.call_specialized_callee;
            let this_use_op = if let RootUseOp::FunCall(data) = root_of_use_op(use_op) {
                UseOp::frame(
                    FrameUseOp::StandaloneCallThis(Box::new(StandaloneCallThisData {
                        op: data.op.dupe(),
                        fn_: data.fn_.clone(),
                        receiver_loc: type_util::ref_loc_of_t(o1).dupe(),
                        receiver: Box::new(TypeOrTypeDescT::Type(o1.dupe())),
                    })),
                    use_op.dupe(),
                )
            } else {
                use_op.dupe()
            };
            rec_flow(
                cx,
                env,
                trace,
                (o2, &UseT::new(UseT(this_use_op, o1.dupe()))),
            )?;
            callee_recorder::add_callee(
                env,
                callee_recorder::Kind::All,
                l.dupe(),
                call_specialized_callee.as_ref(),
            );
            if call_targs.is_some() {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::ECallTypeArity(Box::new(ECallTypeArityData {
                        call_loc: reason_callsite.loc().dupe(),
                        is_new: false,
                        callee: CallTypeArityCallee::Type(flow_js_utils::type_reference_for_error(
                            l,
                        )),
                        expected_arity: 0,
                    })),
                )?;
            }
            let modified_funtype = FunType {
                return_t: return_t.dupe(),
                ..(**funtype).clone()
            };
            if call_strict_arity {
                multiflow_call(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason_callsite,
                    tins2,
                    &modified_funtype,
                )?;
            } else {
                FlowJs::multiflow_subtype_with_env(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason_callsite,
                    tins2,
                    &modified_funtype,
                )?;
            }
            // flow return type of function to the tvar holding the return type of the
            // call. clears the op stack because the result of the call is not the
            // call itself.
            let mut eval_t1 = t1.dupe();
            let mut eval_trace = trace;
            while let TypeInner::EvalT {
                type_: root,
                defer_use_t,
                id: eval_id,
            } = eval_t1.deref()
            {
                let TypeDestructorTInner(use_op_prime, orig_reason, d) = defer_use_t.deref();
                eval_trace = DepthTrace::rec_trace(eval_trace);
                recursion_check::check(cx, eval_trace)?;
                eval_t1 = eval_helpers::mk_type_destructor(
                    cx,
                    env,
                    eval_trace,
                    use_op_prime.dupe(),
                    orig_reason,
                    root,
                    d,
                    eval_id.dupe(),
                )?;
            }
            let repos_t1 = helpers::reposition(
                cx,
                env,
                Some(trace),
                reason_callsite.loc().dupe(),
                None,
                None,
                eval_t1,
            )?;
            t2.add(repos_t1);
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            CallT(
                deref!(CallTData {
                    call_action: deref!(CallAction::ConcretizeCallee(tout)),
                    ..
                }),
            ),
        ) => {
            tout.add(l.dupe());
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            CallT(
                deref!(CallTData {
                    use_op,
                    reason: reason_op,
                    call_action: deref!(CallAction::Funcalltype(deref!(calltype))),
                    return_hint: _,
                }),
            ),
        ) => {
            let call_this_t = &calltype.call_this_t;
            // An untyped receiver can't do anything with type args
            let call_args_tlist = &calltype.call_args_tlist;
            let call_tout = &calltype.call_tout;
            let call_specialized_callee = &calltype.call_specialized_callee;
            callee_recorder::add_callee(
                env,
                callee_recorder::Kind::All,
                l.dupe(),
                call_specialized_callee.as_ref(),
            );
            let any = flow_js_utils::untyped_any_result(l, reason_of_t(l).dupe());
            rec_flow_t(cx, env, trace, use_op.dupe(), (call_this_t, &any))?;
            call_args_iter(
                |t| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (t, &UseT::new(UseT(use_op.dupe(), any.dupe()))),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
                call_args_tlist,
            )?;
            let any_op = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            call_tout.add(any_op);
        }
        (
            _,
            ReactKitT(
                deref!(ReactKitTData {
                    use_op,
                    reason: reason_op,
                    tool,
                }),
            ),
        ) => {
            react_kit::run_with_env(cx, env, trace, use_op.dupe(), reason_op, l, tool)?;
        }

        // ****************************************
        // * You can cast an object to a function *
        // ****************************************
        (
            DefT(reason, def_t @ deref!(ObjT(_) | InstanceT(_))),
            CallT(
                deref!(CallTData {
                    use_op,
                    reason: reason_op,
                    ..
                }),
            ),
        ) => {
            let prop_name = Some(Name::new(FlowSmolStr::new_inline("$call")));
            let fun_t = match def_t.deref() {
                ObjT(
                    deref!(ObjType {
                        call_t: Some(id),
                        ..
                    }),
                ) => cx.find_call(*id),
                InstanceT(inst_t) if let Some(id) = inst_t.inst.inst_call_t.as_ref() => {
                    cx.find_call(*id)
                }
                _ => {
                    let reason_prop = reason_op.dupe().replace_desc(None);
                    let error_message =
                        ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                            prop_loc: reason_prop.loc().dupe(),
                            object: flow_js_utils::type_reference_with_reason_for_error(
                                l,
                                reason.dupe(),
                            ),
                            prop_name,
                            use_op: use_op.dupe(),
                            suggestion: None,
                        }));
                    flow_js_utils::add_output_with_env(cx, env, error_message)?;
                    any_t::error(reason_op.dupe())
                }
            };
            let repos_fun_t =
                helpers::reposition(cx, env, Some(trace), reason.loc().dupe(), None, None, fun_t)?;
            rec_flow(cx, env, trace, (&repos_fun_t, u))?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForConstructorReturn,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (AnyT(_, _) | PlaceholderT(_), ObjTestProtoT(reason_op, u_inner)) => {
            let any = flow_js_utils::any_result(l, reason_op.dupe());
            u_inner.add(any);
        }
        (DefT(_, deref!(NullT(_))), ObjTestProtoT(reason_op, u_inner)) => {
            let null_proto = Type::new(NullProtoT(reason_op.dupe().replace_desc(None)));
            u_inner.add(null_proto);
        }
        (_, ObjTestProtoT(reason_op, u_inner)) => {
            let proto = if flow_js_utils::object_like(l) {
                helpers::reposition(
                    cx,
                    env,
                    Some(trace),
                    reason_op.loc().dupe(),
                    None,
                    None,
                    l.dupe(),
                )?
            } else {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::invalid_prototype_error(reason_op.loc().dupe(), l),
                )?;
                Type::new(ObjProtoT(reason_op.dupe().replace_desc(None)))
            };
            u_inner.add(proto);
        }

        // **************************************************
        // * instances of classes follow declared hierarchy *
        // **************************************************
        #[rustfmt::skip]
        (
            DefT(reason, deref!(InstanceT(inst_t))),
            ExtendsUseT(deref!(ExtendsUseTData {
                use_op,
                reason: reason_op,
                targs: try_ts_on_failure,
                chain,
                true_t: ext_l,
                false_t: ext_u @ deref!(DefT(reason_u, deref!(InstanceT(inst_super_t)))),
            })),
        ) => {
            let super_ = &inst_t.super_;
            let implements = &inst_t.implements;
            let inst = &inst_t.inst;
            let static_ = &inst_t.static_;
            let inst_super = &inst_super_t.inst;
            let static_super = &inst_super_t.static_;
            let super_super = &inst_super_t.super_;
            if flow_js_utils::is_same_instance_type(inst_t, inst_super_t) {
                let tmap1 = inst.type_args.dupe();
                let tmap2 = inst_super.type_args.dupe();
                let ureason = reason_op.dupe().update_desc_new(|desc| desc);
                flow_type_args(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason,
                    &ureason,
                    tmap1,
                    tmap2,
                    inst.strictness_kind,
                )?;
            } else if type_util::nominal_id_have_same_logical_module(
                &cx.file_options(),
                cx.projects_options(),
                (&inst.class_id, inst.class_name.as_deref()),
                (&inst_super.class_id, inst_super.class_name.as_deref()),
            ) && inst.type_args.len() == inst_super.type_args.len()
            {
                if type_util::is_in_common_interface_conformance_check(use_op) {
                    let implements_use_op =
                        VirtualUseOp::op(VirtualRootUseOp::ClassImplementsCheck(
                            Box::new(ClassImplementsCheckData {
                                def: NamedReferenceData {
                                    loc: reason.loc().dupe(),
                                    name: inst.class_name.dupe().unwrap_or_else(|| {
                                        FlowSmolStr::new_inline("<<anonymous class>>")
                                    }),
                                },
                                implements_loc: type_util::ref_loc_of_t(ext_u).dupe(),
                                implements: TypeOrTypeDescT::Type(ext_u.dupe()),
                            }),
                        ));
                    // We need to ensure that the shape of the class instances match.
                    let obj1 = inst_type_to_obj_type(
                        cx,
                        reason.dupe(),
                        inst.own_props.dupe(),
                        inst.proto_props.dupe(),
                        inst.inst_call_t,
                        &inst.inst_dicts,
                        inst.strictness_kind,
                    );
                    let obj2 = inst_type_to_obj_type(
                        cx,
                        reason_u.dupe(),
                        inst_super.own_props.dupe(),
                        inst_super.proto_props.dupe(),
                        inst_super.inst_call_t,
                        &inst_super.inst_dicts,
                        inst_super.strictness_kind,
                    );
                    rec_unify(
                        cx,
                        env,
                        trace,
                        implements_use_op.clone(),
                        UnifyCause::Uncategorized,
                        None,
                        &obj1,
                        &obj2,
                    )?;
                    // We need to ensure that the shape of the class statics match.
                    let spread_of = |reason: &Reason, t: &Type| -> Type {
                        let id = eval::Id::generate_id();
                        let destructor =
                            Rc::new(Destructor::SpreadType(Box::new(DestructorSpreadTypeData(
                                object::spread::Target::Annot {
                                    make_exact: false,
                                    strictness_kind: cx.type_strictness_kind(),
                                },
                                flow_data_structure_wrapper::list::FlowOcamlList::new(),
                                None,
                            ))));
                        Type::new(EvalT {
                            type_: t.dupe(),
                            defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                                use_op.dupe(),
                                reason.dupe(),
                                destructor,
                            )),
                            id,
                        })
                    };
                    let spread1 = spread_of(reason, static_);
                    let spread2 = spread_of(reason_u, static_super);
                    rec_unify(
                        cx,
                        env,
                        trace,
                        implements_use_op,
                        UnifyCause::Uncategorized,
                        None,
                        &spread1,
                        &spread2,
                    )?;
                    // We need to ensure that the classes have the same nominal hierarchy
                    rec_flow_t(cx, env, trace, use_op.dupe(), (super_, super_super))?;
                }
                // We need to ensure that the classes have the matching targs
                flow_type_args(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason,
                    reason_u,
                    inst.type_args.dupe(),
                    inst_super.type_args.dupe(),
                    inst.strictness_kind.join(inst_super.strictness_kind),
                )?;
            } else {
                // If this instance type has declared implementations, any structural
                // tests have already been performed at the declaration site. We can
                // then use the ExtendsUseT use type to search for a nominally matching
                // implementation, thereby short-circuiting a potentially expensive
                // structural test at the use site.
                let mut combined = try_ts_on_failure.to_vec();
                let next_chain = {
                    let mut chain = chain.dupe();
                    chain.insert(ChainLink::of_instance(inst));
                    chain
                };
                combined.extend(implements.iter().map(|t| ChainAlternative {
                    t: t.dupe(),
                    chain: next_chain.dupe(),
                }));
                if let Some((next, chain)) = chain_next(
                    chain,
                    ChainLink::of_instance(inst),
                    reason,
                    super_,
                    !combined.is_empty(),
                ) {
                    let use_t = UseT::new(ExtendsUseT(Box::new(ExtendsUseTData {
                        use_op: use_op.dupe(),
                        reason: reason_op.dupe(),
                        targs: combined.into(),
                        chain,
                        true_t: ext_l.dupe(),
                        false_t: ext_u.dupe(),
                    })));
                    let repos_use = UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(use_t),
                    });
                    return Ok(Some(TailCall::RecFlow(
                        next,
                        repos_use,
                        DepthTrace::rec_trace(trace),
                    )));
                }
            }
        }

        // *********************************************************
        // * class types derive instance types (with constructors) *
        // *********************************************************
        (DefT(reason, deref!(ClassT(this))), ConstructorT(deref!(ctor_data))) => {
            let use_op = &ctor_data.use_op;
            let reason_op = &ctor_data.reason;
            let targs = &ctor_data.targs;
            let args = &ctor_data.args;
            let t = &ctor_data.tout;
            let return_hint = &ctor_data.return_hint;
            let specialized_ctor = &ctor_data.specialized_ctor;
            let reason_o = reason.dupe().replace_desc(None);
            let annot_loc = reason_op.loc().dupe();
            // Reject [new C(...)] where [C] is an abstract class. We do not
            // short-circuit — let the constructor call proceed so downstream
            // typing still produces sensible results.
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                };
            if flow_js_utils::is_class_abstract(cx, &concretize, this)? {
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EAbstractClass(Box::new(
                        flow_typing_errors::error_message::EAbstractClassData {
                            kind: flow_typing_errors::intermediate_error_types::AbstractErrorKind::AbstractClassInstantiation,
                            loc: annot_loc.dupe(),
                        },
                    )),
                )?;
            }
            // early error if type args passed to non-polymorphic class
            if targs.is_some() {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::ECallTypeArity(Box::new(ECallTypeArityData {
                        call_loc: annot_loc.dupe(),
                        is_new: true,
                        callee: CallTypeArityCallee::Type(flow_js_utils::type_reference_for_error(
                            this,
                        )),
                        expected_arity: 0,
                    })),
                )?;
            }
            // call this.constructor(args)
            let ret = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_op.dupe(),
                |cx, tout| {
                    let funtype = MethodCallType {
                        meth_generic_this: None,
                        meth_targs: None,
                        meth_args_tlist: args.dupe(),
                        meth_tout: tout.dupe(),
                        meth_strict_arity: true,
                    };
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            this,
                            &UseT::new(MethodT(Box::new(MethodTData {
                                use_op: use_op.dupe(),
                                reason: reason_op.dupe(),
                                prop_reason: reason_o.dupe(),
                                propref: Box::new(PropRef::Constructor(reason_o.dupe())),
                                method_action: Box::new(MethodAction::CallM(Box::new(CallMData {
                                    methodcalltype: funtype,
                                    return_hint: return_hint.clone(),
                                    specialized_callee: specialized_ctor.clone(),
                                }))),
                            }))),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            let annot_r = reason_op.dupe().reposition_and_annotate(annot_loc);
            // return this
            for ret_t in
                helpers::possible_concrete_types_for_constructor_return(cx, env, reason_op, &ret)?
            {
                if let AnyT(_, _) | PlaceholderT(_) = ret_t.deref() {
                    t.add(flow_js_utils::any_result(&ret_t, annot_r.dupe()));
                } else {
                    let ret_or_this = if flow_js_utils::object_like(&ret_t) {
                        &ret_t
                    } else {
                        this
                    };
                    t.add(helpers::reposition_reason(
                        cx,
                        env,
                        Some(trace),
                        &annot_r,
                        false,
                        ret_or_this,
                    )?);
                }
            }
        }
        (AnyT(_, _) | PlaceholderT(_), ConstructorT(deref!(ctor_data))) => {
            let any_op = flow_js_utils::untyped_any_result(l, ctor_data.reason.dupe());
            // An untyped receiver can't do anything with type args
            call_args_iter(
                |arg_t| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            arg_t,
                            &UseT::new(UseT(ctor_data.use_op.dupe(), any_op.dupe())),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
                &ctor_data.args,
            )?;
            ctor_data.tout.add(any_op);
        }
        // Interfaces with a construct signature can be constructed. The
        // sig is the [inst_construct_t] slot plus anything inherited via
        // [extends]; [collect_construct_ts] collects both in
        // derived-first order.
        (DefT(reason, deref!(InstanceT(_))), ConstructorT(deref!(ctor_data))) => {
            let use_op = &ctor_data.use_op;
            let reason_op = &ctor_data.reason;
            let targs = &ctor_data.targs;
            let args = &ctor_data.args;
            let t = &ctor_data.tout;
            let return_hint = &ctor_data.return_hint;
            let specialized_ctor = &ctor_data.specialized_ctor;
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(cx, env, reason_of_t(t), t)
                };
            if flow_js_utils::is_class_abstract(cx, &concretize, l)? {
                flow_js_utils::add_output_with_env(
                    cx,env,
                    ErrorMessage::EAbstractClass(Box::new(
                        flow_typing_errors::error_message::EAbstractClassData {
                            kind: flow_typing_errors::intermediate_error_types::AbstractErrorKind::AbstractClassInstantiation,
                            loc: reason_op.loc().dupe(),
                        },
                    )),
                )?;
            }
            match flow_js_utils::combine_construct_ts(flow_js_utils::collect_construct_ts(
                &concretize,
                cx,
                l,
            )?) {
                Some(construct_t) => {
                    let construct_t = helpers::reposition(
                        cx,
                        env,
                        Some(trace),
                        reason.loc().dupe(),
                        None,
                        None,
                        construct_t,
                    )?;
                    let calltype = flow_typing_type::type_::mk_functioncalltype(
                        reason_op.dupe(),
                        targs.clone(),
                        args.dupe(),
                        true,
                        t.dupe(),
                    );
                    let calltype = flow_typing_type::type_::FuncallType {
                        call_specialized_callee: specialized_ctor.clone(),
                        ..calltype
                    };
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &construct_t,
                            &UseT::new(CallT(Box::new(CallTData {
                                use_op: use_op.dupe(),
                                reason: reason_op.dupe(),
                                call_action: Box::new(CallAction::Funcalltype(Box::new(calltype))),
                                return_hint: return_hint.clone(),
                            }))),
                        ),
                    )?;
                }
                None => {
                    let callee_loc = call_callee_loc(use_op, reason_op.loc()).dupe();
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::invalid_constructor_error(callee_loc, l),
                    )?;
                    t.add(any_t::error(reason_op.dupe()));
                }
            }
        }
        // Only classes (and `any`) can be constructed.
        (_, ConstructorT(deref!(ctor_data))) => {
            let callee_loc = call_callee_loc(&ctor_data.use_op, ctor_data.reason.loc()).dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::invalid_constructor_error(callee_loc, l),
            )?;
            ctor_data.tout.add(any_t::error(ctor_data.reason.dupe()));
        }
        // Since we don't know the signature of a method on AnyT, assume every
        // parameter is an AnyT.
        (
            AnyT(_, _) | PlaceholderT(_),
            MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: _,
                    prop_reason: _,
                    propref,
                    method_action: deref!(MethodAction::NoMethodAction(prop_t)),
                }),
            ),
        ) => {
            let any =
                flow_js_utils::untyped_any_result(l, type_util::reason_of_propref(propref).dupe());
            prop_t.add(any);
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            PrivateMethodT(
                deref!(pm_data @ PrivateMethodTData {
                    method_action: deref!(MethodAction::NoMethodAction(prop_t)),
                    ..
                }),
            ),
        ) => {
            let any = flow_js_utils::untyped_any_result(l, pm_data.prop_reason.dupe());
            prop_t.add(any);
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: reason_op,
                    prop_reason: _,
                    propref: _,
                    method_action: deref!(MethodAction::CallM(deref!(CallMData {
                        methodcalltype,
                        specialized_callee,
                        ..
                    }))),
                }),
            ),
        ) => {
            let any = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            call_args_iter(
                |t| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (t, &UseT::new(UseT(use_op.dupe(), any.dupe()))),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
                &methodcalltype.meth_args_tlist,
            )?;
            callee_recorder::add_callee(
                env,
                callee_recorder::Kind::Tast,
                l.dupe(),
                specialized_callee.as_ref(),
            );
            methodcalltype.meth_tout.add(any);
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            PrivateMethodT(
                deref!(pm_data @ PrivateMethodTData {
                    method_action:
                        deref!(MethodAction::CallM(deref!(CallMData {
                            methodcalltype,
                            specialized_callee,
                            ..
                        }))),
                    ..
                }),
            ),
        ) => {
            let any = flow_js_utils::untyped_any_result(l, pm_data.reason.dupe());
            call_args_iter(
                |t| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (t, &UseT::new(UseT(pm_data.use_op.dupe(), any.dupe()))),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
                &methodcalltype.meth_args_tlist,
            )?;
            callee_recorder::add_callee(
                env,
                callee_recorder::Kind::Tast,
                l.dupe(),
                specialized_callee.as_ref(),
            );
            methodcalltype.meth_tout.add(any);
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: reason_op,
                    prop_reason: _,
                    propref: _,
                    method_action: deref!(chain @ MethodAction::ChainM(..)),
                }),
            ),
        ) => {
            let any = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            apply_method_action(
                cx,
                env,
                trace,
                &any,
                use_op.dupe(),
                reason_op.dupe(),
                l.dupe(),
                chain,
            )?;
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            PrivateMethodT(
                deref!(pm_data @ PrivateMethodTData {
                    method_action: deref!(chain @ MethodAction::ChainM(..)),
                    ..
                }),
            ),
        ) => {
            let any = flow_js_utils::untyped_any_result(l, pm_data.reason.dupe());
            apply_method_action(
                cx,
                env,
                trace,
                &any,
                pm_data.use_op.dupe(),
                pm_data.reason.dupe(),
                l.dupe(),
                chain,
            )?;
        }
        // *************************
        // * statics can be read   *
        // *************************
        (DefT(_, deref!(InstanceT(inst_t))), GetStaticsT(_, reason_op, collector)) => {
            let static_ = helpers::reposition_reason(
                cx,
                env,
                Some(trace),
                reason_op,
                false,
                &inst_t.static_,
            )?;
            let mut statics = Vec::new();
            flow_js_utils::collect_lowers(
                true,
                cx,
                &mut BTreeSet::new(),
                &mut statics,
                vec![static_],
            );
            for static_ in statics {
                collector.add(static_);
            }
        }
        (AnyT(_, _) | PlaceholderT(_), GetStaticsT(_, reason_op, collector)) => {
            collector.add(flow_js_utils::any_result(l, reason_op.dupe()));
        }
        (ObjProtoT(_), GetStaticsT(_, reason_op, collector)) => {
            collector.add(helpers::reposition_reason(
                cx,
                env,
                Some(trace),
                reason_op,
                false,
                l,
            )?);
        }
        // ********************
        // * __proto__ getter *
        // ********************

        // TODO: Fix GetProtoT for InstanceT (and ClassT).
        // The __proto__ object of an instance is an ObjT having the properties in
        // insttype.methods_tmap, not the super instance.
        (DefT(_, deref!(InstanceT(inst_t))), GetProtoT(reason_op, t)) => {
            let super_ = &inst_t.super_;
            let proto = helpers::reposition(
                cx,
                env,
                Some(trace),
                reason_op.loc().dupe(),
                None,
                None,
                super_.dupe(),
            )?;
            let mut protos = Vec::new();
            flow_js_utils::collect_lowers(true, cx, &mut BTreeSet::new(), &mut protos, vec![proto]);
            for proto in protos {
                t.add(proto);
            }
        }
        (DefT(_, deref!(ObjT(obj))), GetProtoT(reason_op, t)) => {
            let proto_t = &obj.proto_t;
            let proto = helpers::reposition(
                cx,
                env,
                Some(trace),
                reason_op.loc().dupe(),
                None,
                None,
                proto_t.dupe(),
            )?;
            let mut protos = Vec::new();
            flow_js_utils::collect_lowers(true, cx, &mut BTreeSet::new(), &mut protos, vec![proto]);
            for proto in protos {
                t.add(proto);
            }
        }
        (ObjProtoT(_), GetProtoT(reason_op, t)) => {
            let proto = null::why(reason_op.dupe());
            t.add(proto);
        }
        (FunProtoT(reason), GetProtoT(reason_op, t)) => {
            let proto = Type::new(ObjProtoT(reason.dupe().reposition(reason_op.loc().dupe())));
            t.add(proto);
        }
        (AnyT(_, _) | PlaceholderT(_), GetProtoT(reason_op, t)) => {
            let proto = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            t.add(proto);
        }

        // ********************************************************
        // * instances of classes may have their fields looked up *
        // ********************************************************
        (
            DefT(_, deref!(InstanceT(inst_t))),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: kind,
                    indexer_fallback,
                    try_ts_on_failure,
                    propref,
                    lookup_action: action,
                    ids,
                    chain,
                    method_accessible,
                    ignore_dicts,
                }),
            ),
        ) => {
            let super_ = &inst_t.super_;
            let inst = &inst_t.inst;
            let use_op = use_op_of_lookup_action(action);
            let indexer_fallback_mode = match action.as_ref() {
                LookupAction::ReadProp(_) | LookupAction::SuperProp(_) => {
                    IndexerFallbackMode::PropertyAndIndexedAccess
                }
                LookupAction::WriteProp(_) => IndexerFallbackMode::PropertyAccess,
                _ => IndexerFallbackMode::Disabled,
            };
            let mut indexer_fallback = indexer_fallback.clone();
            let mut missing = vec![];
            for (propref, up) in lookup_targets(propref, action) {
                let access_strictness_kind = cx.type_strictness_kind();
                let (property, candidate) =
                    flow_js_utils::get_prop_t_kit::get_instance_prop_for_lookup::<FlowJs>(
                        cx,
                        env,
                        &trace,
                        &use_op,
                        *ignore_dicts || indexer_fallback.is_some(),
                        indexer_fallback.is_some(),
                        flow_js_utils::get_prop_t_kit::is_write_lookup_action(action, up),
                        inst,
                        propref,
                        reason_op,
                        indexer_fallback_mode,
                        l,
                        access_strictness_kind,
                    )?;
                // Merge indexer candidates across the inheritance chain by key specificity.
                indexer_fallback = flow_js_utils::get_prop_t_kit::merge_indexer_fallbacks::<FlowJs>(
                    cx,
                    env,
                    reason_op,
                    indexer_fallback,
                    candidate,
                )?;
                if (property.is_some() || indexer_fallback.is_some())
                    && let LookupKind::NonstrictReturning(
                        deref!(NonstrictReturningData(_, Some((id, _)),)),
                    ) = &**kind
                {
                    cx.test_prop_hit(*id);
                }
                match property {
                    Some((p, target_kind)) => {
                        let p = if !*method_accessible
                            || matches!(action.as_ref(), LookupAction::ReadProp(_))
                        {
                            flow_js_utils::method_property_for_read(*method_accessible, p)
                        } else {
                            p
                        };
                        let property_type = property::property_type(&p);
                        perform_lookup_action(
                            cx,
                            env,
                            trace,
                            propref,
                            &property_type,
                            Some((&p, inst_t.inst.strictness_kind)),
                            target_kind,
                            l,
                            reason_op,
                            action,
                            up,
                        )?;
                    }
                    None => missing.push((propref, up)),
                }
            }
            if let Some((propref, action)) = remaining_lookup(action, &missing) {
                let new_ids = ids.as_ref().map(|s| {
                    if s.contains(&inst.own_props) || s.contains(&inst.proto_props) {
                        s.dupe()
                    } else {
                        let mut new_set = s.dupe();
                        new_set.insert(inst.own_props.dupe());
                        new_set.insert(inst.proto_props.dupe());
                        new_set
                    }
                });
                let alternatives_left = !try_ts_on_failure.is_empty();
                if let Some((next, chain)) = chain_next(
                    chain,
                    ChainLink::of_instance(inst),
                    reason_op,
                    super_,
                    alternatives_left,
                ) {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &next,
                            &UseT::new(LookupT(Box::new(LookupTData {
                                reason: reason_op.dupe(),
                                lookup_kind: kind.clone(),
                                indexer_fallback,
                                try_ts_on_failure: try_ts_on_failure.clone(),
                                propref: Box::new(propref),
                                lookup_action: Box::new(action),
                                ids: new_ids,
                                chain,
                                method_accessible: *method_accessible,
                                ignore_dicts: *ignore_dicts,
                            }))),
                        ),
                    )?;
                }
            }
        }
        // ********************************
        // * ... and their fields written *
        // ********************************
        (DefT(_, deref!(InstanceT(inst_t))), SetPropT(use_op, _, propref, _, _, _, _))
            if let Some(ReactDro(dro_loc, dro_type)) = inst_t.inst.inst_react_dro.as_ref()
                && !flow_js_utils::is_exception_to_react_dro(propref) =>
        {
            let reason_prop = type_util::reason_of_propref(propref);
            let prop_name = name_of_propref(propref);
            let use_op = UseOp::frame(
                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((dro_loc.dupe(), dro_type.clone()))),
                use_op.dupe(),
            );
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropNotWritable(Box::new(EPropNotWritableData {
                    prop_loc: reason_prop.loc().dupe(),
                    prop_name,
                    use_op,
                })),
            )?;
        }
        (
            DefT(_, deref!(InstanceT(_))),
            SetPropT(use_op, reason_op, propref, mode, write_ctx, tin, prop_tout),
        ) => {
            let lookup_action = LookupAction::WriteProp(Box::new(WritePropData {
                use_op: use_op.dupe(),
                obj_t: l.dupe(),
                prop_tout: prop_tout.as_ref().map(|t| t.dupe()),
                tin: tin.dupe(),
                write_ctx: write_ctx.clone(),
                mode: mode.clone(),
            }));
            let method_accessible = true;
            let lookup_kind = instance_lookup_kind(
                cx,
                reason_op,
                method_accessible,
                l,
                propref,
                lookup_action.clone(),
            );
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(LookupT(Box::new(LookupTData {
                        reason: reason_op.dupe(),
                        lookup_kind: Box::new(lookup_kind),
                        indexer_fallback: None,
                        try_ts_on_failure: Rc::from([]),
                        propref: propref.clone(),
                        lookup_action: Box::new(lookup_action),
                        ids: None,
                        chain: Chain::new(),
                        method_accessible,
                        ignore_dicts: true,
                    }))),
                ),
            )?;
        }
        (DefT(reason_c, deref!(InstanceT(_))), SetPrivatePropT(deref!(spp_data)))
            if spp_data.class_bindings.is_empty() =>
        {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EPrivateLookupFailed(Box::new(EPrivateLookupFailedData {
                    loc: spp_data.reason.loc().dupe(),
                    object: flow_js_utils::type_reference_with_reason_for_error(l, reason_c.dupe()),
                    prop_name: Name::new(spp_data.name.dupe()),
                    use_op: spp_data.use_op.dupe(),
                })),
            )?;
        }
        (DefT(reason_c, deref!(InstanceT(inst_t))), SetPrivatePropT(deref!(spp_data)))
            if !spp_data.class_bindings.is_empty() =>
        {
            let inst = &inst_t.inst;
            let scope = &spp_data.class_bindings[0];
            let rest_scopes = &spp_data.class_bindings[1..];
            if scope.class_binding_id != inst.class_id {
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        l,
                        &UseT::new(SetPrivatePropT(Box::new(SetPrivatePropTData {
                            use_op: spp_data.use_op.dupe(),
                            reason: spp_data.reason.dupe(),
                            name: spp_data.name.dupe(),
                            set_mode: spp_data.set_mode.clone(),
                            class_bindings: rest_scopes.to_vec().into(),
                            static_: spp_data.static_,
                            write_ctx: spp_data.write_ctx.clone(),
                            tin: spp_data.tin.dupe(),
                            tout: spp_data.tout.as_ref().map(|t| t.dupe()),
                        }))),
                    ),
                )?;
            } else {
                let map = if spp_data.static_ {
                    inst.class_private_static_fields.dupe()
                } else {
                    inst.class_private_fields.dupe()
                };
                let name = Name::new(spp_data.name.dupe());
                let props = cx.find_props(map);
                match props.get(&name) {
                    None => {
                        add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EPrivateLookupFailed(Box::new(
                                EPrivateLookupFailedData {
                                    loc: spp_data.reason.loc().dupe(),
                                    object: flow_js_utils::type_reference_with_reason_for_error(
                                        l,
                                        reason_c.dupe(),
                                    ),
                                    prop_name: name,
                                    use_op: spp_data.use_op.dupe(),
                                },
                            )),
                        )?;
                    }
                    Some(p) => {
                        let action = LookupAction::WriteProp(Box::new(WritePropData {
                            use_op: spp_data.use_op.dupe(),
                            obj_t: l.dupe(),
                            prop_tout: spp_data.tout.as_ref().map(|t| t.dupe()),
                            tin: spp_data.tin.dupe(),
                            write_ctx: spp_data.write_ctx.clone(),
                            mode: spp_data.set_mode.clone(),
                        }));
                        let propref = mk_named_prop(spp_data.reason.dupe(), false, name);
                        perform_lookup_action(
                            cx,
                            env,
                            trace,
                            &propref,
                            &property::property_type(p),
                            Some((p, inst.strictness_kind)),
                            PropertySource::PropertyMapProperty,
                            l,
                            &spp_data.reason,
                            &action,
                            None,
                        )?;
                    }
                }
            }
        }

        // *****************************
        // * ... and their fields read *
        // *****************************
        // `x.constructor` is the class, unless a field of that name types it.
        (
            DefT(r, deref!(InstanceT(_))),
            GetPropT(
                deref!(data @ GetPropTData {
                    propref: deref!(PropRef::Named { name, .. }),
                    ..
                }),
            ),
        ) if name.matches_str("constructor") => {
            let t = match helpers::constructor_field(cx, env, l)? {
                Some(p) if let Some(t) = property::read_t(&p) => t,
                _ => type_util::class_type(l.dupe(), r.annot_loc().map(|a| a.dupe())),
            };
            data.tout.add(t);
        }
        (DefT(_, deref!(InstanceT(inst_t))), GetPropT(deref!(data))) => {
            let super_ = &inst_t.super_;
            let inst = &inst_t.inst;
            // An interface with a construct signature types a constructor. Its methods are
            // statics, which may be read off it unbound, as off a class.
            let method_accessible = data.from_annot || inst.inst_construct_t.is_some();
            let lookup_action = LookupAction::ReadProp(Box::new(ReadPropData {
                use_op: data.use_op.dupe(),
                obj_t: l.dupe(),
                tout: data.tout.dupe(),
            }));
            let lookup_kind = instance_lookup_kind(
                cx,
                &data.reason,
                method_accessible,
                l,
                &data.propref,
                lookup_action.clone(),
            );
            let access_strictness_kind = cx.type_strictness_kind();
            flow_js_utils::get_prop_t_kit::read_instance_prop::<FlowJs>(
                cx,
                env,
                &trace,
                &data.use_op,
                l,
                data.id,
                method_accessible,
                super_.dupe(),
                lookup_kind,
                &data.hint,
                data.skip_optional,
                inst,
                &data.propref,
                &data.reason,
                access_strictness_kind,
            )?(cx, data.tout.dupe())?;
        }
        (DefT(reason_c, deref!(InstanceT(inst_t))), GetPrivatePropT(deref!(gpp_data))) => {
            let inst = &inst_t.inst;
            get_private_prop(
                cx,
                env,
                false,
                trace,
                l,
                reason_c,
                inst,
                &gpp_data.use_op,
                &gpp_data.reason,
                &gpp_data.name,
                &gpp_data.class_bindings,
                gpp_data.static_,
                &gpp_data.tout,
            )?;
        }
        // ********************************
        // * ... and their methods called *
        // ********************************
        (
            DefT(_, deref!(InstanceT(inst_t))),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: reason_call,
                    prop_reason: reason_lookup,
                    propref,
                    method_action: action,
                }),
            ),
        ) => {
            let super_ = &inst_t.super_;
            let inst = &inst_t.inst;
            let funt = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout_tvar| {
                    let lookup_action = LookupAction::ReadProp(Box::new(ReadPropData {
                        use_op: use_op.dupe(),
                        obj_t: l.dupe(),
                        tout: tout_tvar.dupe(),
                    }));
                    let method_accessible = true;
                    let lookup_kind = instance_lookup_kind(
                        cx,
                        reason_lookup,
                        method_accessible,
                        l,
                        propref,
                        lookup_action.clone(),
                    );
                    let access_strictness_kind = cx.type_strictness_kind();
                    flow_js_utils::get_prop_t_kit::read_instance_prop::<FlowJs>(
                        cx,
                        env,
                        &trace,
                        use_op,
                        l,
                        None,
                        true,
                        super_.dupe(),
                        lookup_kind,
                        &hint_unavailable(),
                        false,
                        inst,
                        propref,
                        reason_call,
                        access_strictness_kind,
                    )?(cx, tout_tvar.dupe())?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            // suppress ops while calling the function. if `funt` is a `FunT`, then
            // `CallT` will set its own ops during the call. if `funt` is something
            // else, then something like `VoidT ~> CallT` doesn't need the op either
            // because we want to point at the call and undefined thing.
            apply_method_action(
                cx,
                env,
                trace,
                &funt,
                use_op.dupe(),
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        (DefT(reason_c, deref!(InstanceT(inst_t))), PrivateMethodT(deref!(pm_data))) => {
            let inst = &inst_t.inst;
            let collector = type_collector::TypeCollector::create();
            let l_for_private = if pm_data.static_ {
                type_util::class_type(l.dupe(), None)
            } else {
                l.dupe()
            };
            get_private_prop(
                cx,
                env,
                true,
                trace,
                &l_for_private,
                reason_c,
                inst,
                &pm_data.use_op,
                &pm_data.reason,
                &pm_data.name,
                &pm_data.class_bindings,
                pm_data.static_,
                &collector,
            )?;
            let funt = tvar_resolver::mk_fully_resolved_of_collector(
                cx,
                pm_data.prop_reason.dupe(),
                &collector,
            );
            apply_method_action(
                cx,
                env,
                trace,
                &funt,
                pm_data.use_op.dupe(),
                pm_data.reason.dupe(),
                l_for_private,
                &pm_data.method_action,
            )?;
        }

        // *****************************************************************
        // * Object.assign logic has been moved to type_operation_utils.rs *
        // *****************************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectAssign,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDestructuring,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // *************************
        // * objects can be copied *
        // *************************
        (DefT(reason_obj, deref!(ObjT(o))), ObjRestT(reason_op, xs, t, id, literal)) => {
            let props_tmap = o.props_tmap.dupe();
            let obj_kind = &o.flags.obj_kind;
            let guard_key = ObjRestGuardKey {
                loc: reason_obj.loc().dupe(),
                def_loc: reason_obj.def_loc().dupe(),
                annot_loc: reason_obj.annot_loc().map(Dupe::dupe),
                props: cx.find_props(props_tmap.dupe()),
                obj_kind: obj_kind.clone(),
            };
            const_fold_expansion::guard_obj_rest(cx, *id, guard_key, |cx, count| {
                match count {
                    0 => {
                        let xs_smol: Vec<flow_data_structure_wrapper::smol_str::FlowSmolStr> =
                            xs.iter().map(|s| s.as_str().into()).collect();
                        let strictness_kind = cx.type_strictness_kind();
                        let rest_obj = flow_js_utils::objt_to_obj_rest(
                            cx,
                            env,
                            props_tmap.dupe(),
                            obj_kind.clone(),
                            reason_op,
                            reason_obj,
                            &xs_smol,
                            *literal,
                            strictness_kind,
                        )?;
                        t.add(rest_obj);
                    }
                    _ => {}
                }
                Ok::<(), FlowJsException>(())
            })?;
        }
        (DefT(reason, deref!(InstanceT(inst_t))), ObjRestT(reason_op, xs, t, _, literal)) => {
            let super_ = &inst_t.super_;
            let inst = &inst_t.inst;
            // Spread fields from super into an object
            let obj_super = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_op.dupe(),
                |cx, tvar| {
                    let use_t = UseT::new(ObjRestT(
                        reason_op.dupe(),
                        xs.clone(),
                        tvar.dupe(),
                        flow_common::reason::mk_id() as i32,
                        *literal,
                    ));
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            super_,
                            &UseT::new(ReposLowerT {
                                reason: reason.dupe(),
                                use_desc: false,
                                use_t: Box::new(use_t),
                            }),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            let xs_smol: Vec<flow_data_structure_wrapper::smol_str::FlowSmolStr> =
                xs.iter().map(|s| s.as_str().into()).collect();
            let strictness_kind = cx.type_strictness_kind();
            let o = flow_js_utils::objt_to_obj_rest(
                cx,
                env,
                inst.own_props.dupe(),
                ObjKind::Exact,
                reason_op,
                reason,
                &xs_smol,
                *literal,
                strictness_kind,
            );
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
            let spread_tool = object::ResolveTool::Resolve(object::Resolve::Next);
            let spread_target = object::spread::Target::Value {
                make_seal: obj_type::mk_seal(false, false),
                strictness_kind: cx.type_strictness_kind(),
                literal: ObjLiteral::of_literal(*literal),
            };
            let spread_id = flow_common::reason::mk_id() as i32;
            let spread_state = object::spread::State {
                todo_rev: flow_data_structure_wrapper::list::FlowOcamlList::unit(
                    object::spread::Operand::Type(o?),
                ),
                acc: flow_data_structure_wrapper::list::FlowOcamlList::new(),
                spread_id,
                union_t: None,
                curr_resolve_idx: 0,
            };
            rec_flow(
                cx,
                &env.push_parts_marker(spread_id),
                trace,
                (
                    &obj_super,
                    &UseT::new(ObjKitT(
                        use_op,
                        reason_op.dupe(),
                        Box::new(spread_tool),
                        Box::new(object::Tool::Spread(Box::new((
                            spread_target,
                            spread_state,
                        )))),
                        t.dupe(),
                    )),
                ),
            )?;
        }
        (AnyT(_, _) | PlaceholderT(_), ObjRestT(reason, _, t, _, _)) => {
            t.add(flow_js_utils::any_result(l, reason.dupe()));
        }
        (ObjProtoT(_), ObjRestT(reason, _, t, _, literal)) => {
            let obj = obj_type::mk_with_proto(
                cx,
                reason.dupe(),
                ObjKind::Exact,
                None,
                None,
                None,
                l.dupe(),
                ObjLiteral::of_literal(*literal),
            );
            t.add(obj);
        }
        (DefT(_, deref!(NullT(_) | VoidT(_) | TsVoidT)), ObjRestT(reason, _, t, _, literal)) => {
            let o = obj_type::mk(
                ObjKind::Exact,
                cx,
                reason.dupe(),
                ObjLiteral::of_literal(*literal),
            );
            t.add(o);
        }
        // *******************************************
        // * objects may have their fields looked up *
        // *******************************************
        (
            DefT(_, deref!(ObjT(o))),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind,
                    indexer_fallback,
                    try_ts_on_failure,
                    propref,
                    lookup_action: action,
                    ids,
                    chain,
                    method_accessible,
                    ignore_dicts,
                }),
            ),
        ) => {
            let mut missing = vec![];
            for (propref, up) in lookup_targets(propref, action) {
                match flow_js_utils::get_prop_t_kit::get_obj_prop::<FlowJs>(
                    cx,
                    env,
                    &trace,
                    &unknown_use(),
                    false,
                    true,
                    flow_js_utils::get_prop_t_kit::is_write_lookup_action(action, up),
                    o,
                    propref,
                    reason_op,
                )? {
                    Some((p, target_kind)) => {
                        if let LookupKind::NonstrictReturning(
                            deref!(NonstrictReturningData(_, Some((id, _)),)),
                        ) = &**lookup_kind
                        {
                            cx.test_prop_hit(*id);
                        }
                        perform_lookup_action(
                            cx,
                            env,
                            trace,
                            propref,
                            &property::property_type(&p),
                            Some((&p, o.strictness_kind)),
                            target_kind.clone(),
                            l,
                            reason_op,
                            action,
                            up,
                        )?;
                    }
                    None => missing.push((propref, up)),
                }
            }
            if let Some((propref, action)) = remaining_lookup(action, &missing) {
                let new_ids = ids.as_ref().map(|s| {
                    let mut new_set = s.dupe();
                    new_set.insert(o.props_tmap.dupe());
                    new_set
                });
                if let Some((next, chain)) = chain_next(
                    chain,
                    ChainLink::of_object(&o.props_tmap),
                    reason_op,
                    &o.proto_t,
                    !try_ts_on_failure.is_empty(),
                ) {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &next,
                            &UseT::new(LookupT(Box::new(LookupTData {
                                reason: reason_op.dupe(),
                                lookup_kind: lookup_kind.clone(),
                                indexer_fallback: indexer_fallback.clone(),
                                try_ts_on_failure: try_ts_on_failure.clone(),
                                propref: Box::new(propref),
                                lookup_action: Box::new(action),
                                method_accessible: *method_accessible,
                                ids: new_ids,
                                chain,
                                ignore_dicts: *ignore_dicts,
                            }))),
                        ),
                    )?;
                }
            }
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind,
                    propref,
                    lookup_action: action,
                    ..
                }),
            ),
        ) => {
            match action {
                deref!(LookupAction::SuperProp(deref!((_, lp, _, _))))
                    if property::read_t(lp).is_none() || property::write_t(lp).is_none() =>
                {
                    // `any` accepts anything. Without this exception, we will call rec_flow_p
                    // where only one of `read_t(lp)` and `write_t(lp)` is `Some`, while both
                    // are `Some` for `up`, which is a polarity mismatch error.
                }
                _ => {
                    let p = PropertyType::OrdinaryField {
                        type_: flow_js_utils::untyped_any_result(l, reason_op.dupe()),
                        polarity: Polarity::Neutral,
                        optional: false,
                    };
                    if let LookupKind::NonstrictReturning(
                        deref!(NonstrictReturningData(_, Some((id, _)),)),
                    ) = &**lookup_kind
                    {
                        cx.test_prop_hit(*id);
                    }
                    for (propref, up) in lookup_targets(propref, action) {
                        perform_lookup_action(
                            cx,
                            env,
                            trace,
                            propref,
                            &p,
                            None,
                            PropertySource::DynamicProperty,
                            l,
                            reason_op,
                            action,
                            up,
                        )?;
                    }
                }
            }
        }

        // ********************************
        // * ... and their fields written *
        // ********************************

        // o.x = ... has the additional effect of o[_] = ...
        (DefT(_, deref!(ObjT(o))), SetPropT(use_op, _, propref, _, _, _, _))
            if flow_js_utils::obj_is_readonlyish(o)
                && !flow_js_utils::is_exception_to_react_dro(propref) =>
        {
            let reason_prop = type_util::reason_of_propref(propref);
            let prop_name = name_of_propref(propref);
            let use_op = match &o.flags.react_dro {
                Some(ReactDro(loc, dro_type)) => UseOp::frame(
                    VirtualFrameUseOp::ReactDeepReadOnly(Box::new((loc.dupe(), dro_type.clone()))),
                    use_op.dupe(),
                ),
                None => use_op.dupe(),
            };
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropNotWritable(Box::new(EPropNotWritableData {
                    prop_loc: reason_prop.loc().dupe(),
                    prop_name,
                    use_op,
                })),
            )?;
        }
        (
            DefT(reason_obj, deref!(ObjT(o))),
            SetPropT(use_op, reason_op, propref, mode, _, tin, prop_t),
        ) => {
            write_obj_prop(
                cx, env, trace, use_op, mode, o, propref, reason_obj, reason_op, tin, prop_t,
            )?;
        }

        // Since we don't know the type of the prop, use AnyT.
        (AnyT(_, _) | PlaceholderT(_), SetPropT(use_op, reason_op, _, _, _, t, prop_t)) => {
            let any = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            if let Some(prop_t) = prop_t {
                prop_t.add(any.dupe());
            }
            rec_flow(cx, env, trace, (t, &UseT::new(UseT(use_op.dupe(), any))))?;
        }

        // *****************************
        // * ... and their fields read *
        // *****************************
        (DefT(_, deref!(ObjT(_))), GetPropT(deref!(data)))
            if name_of_propref(&data.propref)
                .is_some_and(|name| name.matches_str("constructor")) =>
        {
            data.tout.add(unsoundness::why(
                UnsoundnessKind::Constructor,
                data.reason.dupe(),
            ));
        }
        (DefT(reason_obj, deref!(ObjT(o))), GetPropT(deref!(data))) => {
            let lookup_info = data
                .id
                .map(|id| (id, LookupDefaultResult::Collect(data.tout.dupe())));
            let access_strictness_kind = cx.type_strictness_kind();
            flow_js_utils::get_prop_t_kit::read_obj_prop::<FlowJs>(
                cx,
                env,
                &trace,
                data.use_op.dupe(),
                data.from_annot,
                data.skip_optional,
                o,
                &data.propref,
                reason_obj.dupe(),
                data.reason.dupe(),
                lookup_info,
                access_strictness_kind,
            )?(cx, data.tout.dupe())?;
        }
        (AnyT(_, _) | PlaceholderT(_), GetPropT(deref!(data))) => {
            if let Some(id) = data.id {
                cx.test_prop_hit(id);
            }
            data.tout
                .add(flow_js_utils::untyped_any_result(l, data.reason.dupe()));
        }
        (AnyT(_, _) | PlaceholderT(_), GetPrivatePropT(deref!(gpp_data))) => {
            gpp_data
                .tout
                .add(flow_js_utils::untyped_any_result(l, gpp_data.reason.dupe()));
        }
        // ********************************
        // * ... and their methods called *
        // ********************************
        (
            DefT(_, deref!(ObjT(_))),
            MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: reason_call,
                    prop_reason: _,
                    propref,
                    method_action: action,
                }),
            ),
        ) if name_of_propref(propref).is_some_and(|name| name.matches_str("constructor")) => {
            add_specialized_callee_method_action(env, &any_t::untyped(reason_call.dupe()), action)?;
        }
        (
            DefT(reason_obj, deref!(ObjT(o))),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: reason_call,
                    prop_reason: reason_lookup,
                    propref,
                    method_action: action,
                }),
            ),
        ) => {
            let t = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    let access_strictness_kind = cx.type_strictness_kind();
                    flow_js_utils::get_prop_t_kit::read_obj_prop::<FlowJs>(
                        cx,
                        env,
                        &trace,
                        use_op.dupe(),
                        false,
                        false,
                        o,
                        propref,
                        reason_obj.dupe(),
                        reason_lookup.dupe(),
                        None,
                        access_strictness_kind,
                    )?(cx, tout.dupe())?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            apply_method_action(
                cx,
                env,
                trace,
                &t,
                use_op.dupe(),
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        // ******************************************
        // * strings may have their characters read *
        // ******************************************
        (
            DefT(reason_s, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            GetElemT(
                deref!(GetElemTData {
                    use_op,
                    reason: reason_op,
                    key_t,
                    tout,
                    ..
                }),
            ),
        ) => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    key_t,
                    &UseT::new(UseT(use_op.dupe(), num_module_t::why(reason_s.dupe()))),
                ),
            )?;
            tout.add(str_module_t::why(reason_op.dupe()));
        }
        // Expressions may be used as keys to access objects and arrays. In
        // general, we cannot evaluate such expressions at compile time. However,
        // in some idiomatic special cases, we can; in such cases, we know exactly
        // which strings/numbers the keys may be, and thus, we can use precise
        // properties and indices to resolve the accesses.

        // **********************************************************************
        // * objects/arrays may have their properties/elements written and read *
        // **********************************************************************
        (
            DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_))),
            SetElemT(
                deref!(SetElemTData {
                    use_op,
                    reason,
                    key_loc,
                    key_t: key,
                    set_mode: mode,
                    write_ctx,
                    tin,
                }),
            ),
        ) => {
            let action = ElemAction::WriteElem(Box::new(WriteElemData {
                tin: tin.dupe(),
                mode: mode.clone(),
                write_ctx: *write_ctx,
            }));
            rec_flow(
                cx,
                env,
                trace,
                (
                    key,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        key_loc: Some(key_loc.dupe()),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            SetElemT(
                deref!(SetElemTData {
                    use_op,
                    reason,
                    key_loc,
                    key_t: key,
                    set_mode: mode,
                    write_ctx,
                    tin,
                }),
            ),
        ) => {
            let action = ElemAction::WriteElem(Box::new(WriteElemData {
                tin: tin.dupe(),
                mode: mode.clone(),
                write_ctx: *write_ctx,
            }));
            rec_flow(
                cx,
                env,
                trace,
                (
                    key,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        key_loc: Some(key_loc.dupe()),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        (
            DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_))),
            GetElemT(
                deref!(GetElemTData {
                    use_op,
                    reason,
                    id,
                    from_annot,
                    skip_optional,
                    access_iterables,
                    key_loc,
                    key_t,
                    tout,
                }),
            ),
        ) => {
            let action = ElemAction::ReadElem(Box::new(ReadElemData {
                id: *id,
                from_annot: *from_annot,
                skip_optional: *skip_optional,
                access_iterables: *access_iterables,
                tout: tout.dupe(),
            }));
            rec_flow(
                cx,
                env,
                trace,
                (
                    key_t,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        key_loc: key_loc.dupe(),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            GetElemT(
                deref!(GetElemTData {
                    use_op,
                    reason,
                    id,
                    from_annot,
                    skip_optional,
                    access_iterables,
                    key_loc,
                    key_t,
                    tout,
                }),
            ),
        ) => {
            let action = ElemAction::ReadElem(Box::new(ReadElemData {
                id: *id,
                from_annot: *from_annot,
                skip_optional: *skip_optional,
                access_iterables: *access_iterables,
                tout: tout.dupe(),
            }));
            rec_flow(
                cx,
                env,
                trace,
                (
                    key_t,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        key_loc: key_loc.dupe(),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        (
            DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_) | ClassT(_))),
            CallElemT(
                deref!(CallElemTData {
                    use_op,
                    reason: reason_call,
                    prop_reason: reason_lookup,
                    key_loc,
                    key_t: key,
                    method_action: action,
                }),
            ),
        ) => {
            let action = ElemAction::CallElem(reason_call.dupe(), action.clone());
            rec_flow(
                cx,
                env,
                trace,
                (
                    key,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        key_loc: Some(key_loc.dupe()),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            CallElemT(
                deref!(CallElemTData {
                    use_op,
                    reason: reason_call,
                    prop_reason: reason_lookup,
                    key_loc,
                    key_t: key,
                    method_action: action,
                }),
            ),
        ) => {
            let action = ElemAction::CallElem(reason_call.dupe(), action.clone());
            rec_flow(
                cx,
                env,
                trace,
                (
                    key,
                    &UseT::new(ElemT(Box::new(ElemTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        key_loc: Some(key_loc.dupe()),
                        obj: l.dupe(),
                        action: Box::new(action),
                    }))),
                ),
            )?;
        }
        // If we are accessing an instance without an indexer with a number, and have
        // `access_iterables = true`, then output the `T` of the `Iterable<T>` it is.
        (
            DefT(_, deref!(NumGeneralT(_) | SingletonNumT { .. })),
            ElemT(
                deref!(ElemTData {
                    use_op: _,
                    reason,
                    key_loc: _,
                    obj: obj @ deref!(DefT(_, deref!(InstanceT(inst)))),
                    action:
                        deref!(ElemAction::ReadElem(deref!(ReadElemData {
                            access_iterables: true,
                            tout,
                            ..
                        }))),
                }),
            ),
        ) if inst.inst.inst_dicts.is_empty() => {
            // What the walk finds for the marker in place of `T`: the lower bounds a tvar in its
            // place would get.
            let iterable_reason = reason.dupe().replace_desc_new(None);
            let bounds =
                implicit_instantiation::bounds_of_subtyping(cx, env, reason, 1, |cx, markers| {
                    let targs = vec![
                        markers[0].dupe(),
                        unsoundness::unresolved_any(reason.dupe()),
                        unsoundness::unresolved_any(reason.dupe()),
                    ];
                    let iterable =
                        get_builtin_typeapp(cx, env, &iterable_reason, None, "Iterable", targs);
                    (obj.dupe(), iterable)
                })?;
            for t in
                (bounds.into_iter()).flat_map(implicit_instantiation::MarkerBounds::into_lowers)
            {
                tout.add(t);
            }
        }
        (
            _,
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc,
                    obj: obj @ deref!(DefT(_, deref!(ObjT(_) | InstanceT(_) | ClassT(_)))),
                    action,
                }),
            ),
        ) => {
            let propref = flow_js_utils::propref_for_elem_t_with_env(cx, env, key_loc.dupe(), l);
            elem_action_on_obj(cx, env, trace, use_op, propref, obj, reason, action)?;
        }
        // A union key has been split by now, and each of its keys is read from the
        // members of the intersection.
        (
            _,
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc,
                    obj: obj @ deref!(IntersectionT(_, rep)),
                    action:
                        deref!(ElemAction::ReadElem(deref!(ReadElemData {
                            id,
                            from_annot,
                            skip_optional,
                            access_iterables,
                            tout,
                        }))),
                }),
            ),
        ) => {
            let get_elem = UseT::new(GetElemT(Box::new(GetElemTData {
                use_op: use_op.dupe(),
                reason: reason.dupe(),
                id: *id,
                from_annot: *from_annot,
                skip_optional: *skip_optional,
                access_iterables: *access_iterables,
                key_loc: key_loc.dupe(),
                key_t: l.dupe(),
                tout: tout.dupe(),
            })));
            speculation_kit::try_intersection(cx, env, trace, get_elem, obj.dupe(), rep)?;
        }
        (
            _,
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc: _,
                    obj: obj @ deref!(AnyT(_, _) | PlaceholderT(_)),
                    action,
                }),
            ),
        ) => {
            let value = flow_js_utils::any_result(obj, reason.dupe());
            perform_elem_action(
                cx,
                env,
                trace,
                use_op.dupe(),
                false,
                reason,
                obj,
                &value,
                action,
            )?;
        }
        // It is not safe to write to an unknown index in a tuple. However, any is
        // a source of unsoundness, so that's ok. `tup[(0: any)] = 123` should not
        // error when `tup[0] = 123` does not.
        (
            AnyT(_, _) | PlaceholderT(_),
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason: reason_op,
                    key_loc: _,
                    obj: obj @ deref!(DefT(_, deref!(ArrT(arrtype)))),
                    action,
                }),
            ),
        ) => {
            let react_dro = match (action, arrtype.as_ref()) {
                (
                    deref!(ElemAction::WriteElem(..)),
                    ROArrayAT(deref!(ROArrayATData { .. }))
                    | TupleAT(
                        deref!(TupleATData {
                            react_dro: Some(_),
                            ..
                        }),
                    )
                    | ArrayAT(
                        deref!(ArrayATData {
                            react_dro: Some(_),
                            ..
                        }),
                    ),
                ) => {
                    let use_op_for_err = match arrtype.as_ref() {
                        TupleAT(
                            deref!(TupleATData {
                                react_dro: Some(dro),
                                ..
                            }),
                        )
                        | ArrayAT(
                            deref!(ArrayATData {
                                react_dro: Some(dro),
                                ..
                            }),
                        ) => UseOp::frame(
                            VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                                dro.0.dupe(),
                                dro.1.clone(),
                            ))),
                            use_op.dupe(),
                        ),
                        _ => use_op.dupe(),
                    };
                    add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EROArrayWrite(reason_op.loc().dupe(), use_op_for_err),
                    )?;
                    None
                }
                (
                    deref!(ElemAction::ReadElem(..)),
                    ROArrayAT(deref!(ROArrayATData { react_dro, .. }))
                    | TupleAT(deref!(TupleATData { react_dro, .. }))
                    | ArrayAT(deref!(ArrayATData { react_dro, .. })),
                ) => react_dro.clone(),
                _ => None,
            };
            let value = elemt_of_arrtype(arrtype);
            let value = match react_dro {
                Some(dro) => mk_react_dro(cx, use_op.dupe(), dro, value),
                None => value,
            };
            perform_elem_action(
                cx,
                env,
                trace,
                use_op.dupe(),
                false,
                reason_op,
                obj,
                &value,
                action,
            )?;
        }
        (
            DefT(_, def_t_l),
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc,
                    obj: obj @ deref!(DefT(reason_tup, deref!(ArrT(arrtype)))),
                    action,
                }),
            ),
        ) if flow_js_utils::is_array_index_key(def_t_l.deref()) => {
            // An int-like string key indexes the array just like the equivalent
            // numeric key: `arr['0']` reads the element type, and `tup['2']`
            // resolves the third element or reports out-of-bounds. So convert it
            // to a numeric singleton before the index check. The guard accepts a
            // string only when this conversion succeeds, so `None` here means the
            // key is already a number.
            let int_key = flow_js_utils::intlike_str_key_as_num(l);
            let l = int_key.as_ref().unwrap_or(l);

            let (write_action, read_action, never_union_void_on_computed_prop_access) = match action
            {
                deref!(ElemAction::ReadElem(deref!(ReadElemData {
                    from_annot,
                    ..
                }))) => (false, true, *from_annot),
                deref!(ElemAction::CallElem(_, _)) => (false, false, false),
                deref!(ElemAction::WriteElem(..)) => (true, false, true),
            };
            let (value, is_tuple, use_op_out, react_dro) = flow_js_utils::array_elem_check(
                cx,
                env,
                write_action,
                never_union_void_on_computed_prop_access,
                obj,
                key_loc.dupe(),
                l,
                use_op.dupe(),
                reason,
                reason_tup,
                arrtype,
            )?;
            let value = match react_dro {
                Some(dro) if read_action => mk_react_dro(cx, use_op_out.dupe(), dro, value),
                _ => value,
            };
            perform_elem_action(
                cx, env, trace, use_op_out, is_tuple, reason, obj, &value, action,
            )?;
        }
        // A string-literal key that is not an array index reads a named property
        // off the array's object shape, e.g. `arr['map']` or
        // `arr[Symbol.iterator]`, mirroring object and instance access. A general
        // `string`/`number` key resolves to a `Computed` propref, fails this
        // guard, and falls through to the "not an array index" error.
        (
            _,
            ElemT(
                deref!(ElemTData {
                    use_op,
                    reason,
                    key_loc,
                    obj: obj @ deref!(DefT(_, deref!(ArrT(_)))),
                    action,
                }),
            ),
        ) if let propref @ PropRef::Named { .. } =
            flow_js_utils::propref_for_elem_t_with_env(cx, env, key_loc.dupe(), l) =>
        {
            elem_action_on_obj(cx, env, trace, use_op, propref, obj, reason, action)?;
        }
        (DefT(_, deref!(ArrT(_))), GetPropT(deref!(data)))
            if name_of_propref(&data.propref)
                .is_some_and(|name| name.matches_str("constructor")) =>
        {
            data.tout.add(unsoundness::why(
                UnsoundnessKind::Constructor,
                data.reason.dupe(),
            ));
        }
        (
            DefT(_, deref!(ArrT(_))),
            SetPropT(_, _, deref!(PropRef::Named { name, .. }), _, _, _, _),
        ) if name.matches_str("constructor") => {}
        (
            DefT(_, deref!(ArrT(_))),
            MethodT(
                deref!(MethodTData {
                    use_op: _,
                    reason: reason_call,
                    prop_reason: _,
                    propref,
                    method_action: action,
                }),
            ),
        ) if name_of_propref(propref).is_some_and(|name| name.matches_str("constructor")) => {
            add_specialized_callee_method_action(env, &any_t::untyped(reason_call.dupe()), action)?;
        }
        // **************************************************
        // * array pattern can consume the rest of an array *
        // **************************************************
        (
            NominalT { nominal_type, .. },
            ArrRestT(
                deref!(ArrRestTData {
                    literal,
                    use_op,
                    reason,
                    index,
                    tout,
                    ..
                }),
            ),
        ) if let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
            data,
        )) = &nominal_type.nominal_id =>
        {
            let i = *index as usize;
            let items = &data.elements;
            let (strictness_kind, _) = generic_tuple_meta(nominal_type);
            let fixed_len = items
                .iter()
                .take_while(|item| matches!(item, nominal::GenericTupleElement::Element { .. }))
                .count();
            let literal = ArrLiteral::of_literal(*literal);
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
                build_tuple_from_items(cx, env, use_op, reason, sliced, strictness_kind, literal)?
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
                let elem_t = type_util::union_of_ts(reason.dupe().replace_desc_new(None), ts, None);
                Type::new(DefT(
                    reason.dupe(),
                    DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                        elem_t,
                        tuple_view: None,
                        react_dro: None,
                        strictness_kind,
                        literal,
                        fresh: false,
                    }))))),
                ))
            };
            tout.add(result);
        }
        (
            DefT(_, deref!(ArrT(arrtype))),
            ArrRestT(
                deref!(ArrRestTData {
                    literal,
                    use_op: _,
                    reason,
                    index: i,
                    tout,
                    ..
                }),
            ),
        ) => {
            let i = *i as usize;
            let arrtype = match arrtype.deref() {
                ArrayAT(
                    deref!(ArrayATData {
                        tuple_view: None,
                        ..
                    }),
                )
                | ROArrayAT(deref!(ROArrayATData { .. })) => arrtype.deref().clone(),
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        tuple_view: Some(tuple_view),
                        react_dro,
                        strictness_kind,
                        ..
                    }),
                ) => {
                    let elements = tuple_view.elements[i.min(tuple_view.elements.len())..].to_vec();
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
                    ArrayAT(Box::new(ArrayATData {
                        elem_t: elem_t.dupe(),
                        tuple_view,
                        react_dro: react_dro.clone(),
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::of_literal(*literal),
                        fresh: false,
                    }))
                }
                TupleAT(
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
                        Some(_) if elements.is_empty() => ArrayAT(Box::new(ArrayATData {
                            elem_t,
                            tuple_view: None,
                            react_dro: react_dro.clone(),
                            strictness_kind: *strictness_kind,
                            literal: ArrLiteral::of_literal(*literal),
                            fresh: false,
                        })),
                        _ => TupleAT(Box::new(TupleATData {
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
                            literal: ArrLiteral::of_literal(*literal),
                            fresh: false,
                        })),
                    }
                }
            };
            let a = Type::new(DefT(
                reason.dupe(),
                DefT::new(ArrT(Rc::new(
                    arrtype.with_literal(ArrLiteral::of_literal(*literal), false),
                ))),
            ));
            tout.add(a);
        }
        (AnyT(_, _) | PlaceholderT(_), ArrRestT(deref!(ArrRestTData { reason, tout, .. }))) => {
            tout.add(flow_js_utils::any_result(l, reason.dupe()));
        }
        // **************************************************
        // * function types can be mapped over a structure  *
        // **************************************************
        (
            AnyT(_, _) | PlaceholderT(_),
            MapTypeT(
                deref!(MapTypeTData {
                    use_op: _,
                    reason: reason_op,
                    type_map: _,
                    tout,
                }),
            ),
        ) => {
            tout.add(flow_js_utils::untyped_any_result(l, reason_op.dupe()));
        }
        (
            DefT(_, deref!(ObjT(o))),
            MapTypeT(
                deref!(MapTypeTData {
                    use_op: _,
                    reason: reason_op,
                    type_map: TypeMap::ObjectKeyMirror,
                    tout,
                }),
            ),
        ) => {
            tout.add(flow_js_utils::obj_key_mirror(cx, env, o, reason_op));
        }

        // **************
        // * object kit *
        // **************
        // Reject name remapping (`as`) on array/tuple sources for v1
        (
            l_inner,
            ObjKitT(
                _use_op,
                reason_op,
                deref!(object::ResolveTool::Resolve(object::Resolve::Next)),
                deref!(object::Tool::ObjectMap(deref!(ObjectToolObjectMapData {
                    name_type: Some(_),
                    ..
                }))),
                tout,
            ),
        ) if {
            match l_inner {
                DefT(_, deref!(ArrT(_))) => true,
                GenericT(deref!(GenericTData { reason, bound, .. })) => {
                    let roarray_bound = Type::new(DefT(
                        reason.dupe(),
                        DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                            elem_t: mixed_t::make(reason.dupe()),
                            react_dro: None,
                            literal: ArrLiteral::NonLiteral,
                        }))))),
                    ));
                    speculative_subtyping_succeeds(cx, env, bound, &roarray_bound)?
                }
                _ => false,
            }
        } =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EUnsupportedSyntax(Box::new((
                    reason_op.loc().dupe(),
                    flow_typing_errors::intermediate_error_types::UnsupportedSyntax::TSLibSyntax(
                        flow_typing_errors::intermediate_error_types::TsLibSyntaxKind::MappedTypeKeyRemappingOnArraySource,
                    ),
                ))),
            )?;
            tout.add(any_t::error(reason_op.dupe()));
        }
        (
            GenericT(
                deref!(GenericTData {
                    reason,
                    no_infer,
                    bound,
                    id,
                    name,
                }),
            ),
            ObjKitT(
                use_op,
                reason_op,
                deref!(object::ResolveTool::Resolve(object::Resolve::Next)),
                deref!(object::Tool::ObjectMap(deref!(ObjectToolObjectMapData {
                    prop_type,
                    name_type: None,
                    mapped_type_flags,
                    selected_keys_opt: None,
                    strictness_kind,
                }))),
                tout,
            ),
        ) if {
            let roarray_bound = Type::new(DefT(
                reason.dupe(),
                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                    elem_t: mixed_t::make(reason.dupe()),
                    react_dro: None,
                    literal: ArrLiteral::NonLiteral,
                }))))),
            ));
            speculative_subtyping_succeeds(cx, env, bound, &roarray_bound)?
        } =>
        {
            let (t_generic_id, t) = {
                fn loop_generic(
                    t: &Type,
                    ls: flow_typing_generics::SpreadId,
                ) -> (flow_typing_generics::SpreadId, Type) {
                    match t.deref() {
                        GenericT(
                            deref!(GenericTData {
                                id,
                                bound,
                                reason,
                                ..
                            }),
                        ) => {
                            let bound_with_reason =
                                type_util::mod_reason_of_t(&|_| reason.dupe(), bound);
                            let new_ls = flow_typing_generics::spread_append(
                                &flow_typing_generics::GenericId::make_spread(id),
                                &ls,
                            );
                            loop_generic(&bound_with_reason, new_ls)
                        }
                        _ => (ls, t.dupe()),
                    }
                }
                loop_generic(l, flow_typing_generics::spread_empty())
            };
            let mapped_bound = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_op.dupe(),
                |cx, tout_inner| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &t,
                            &UseT::new(ObjKitT(
                                use_op.dupe(),
                                reason_op.dupe(),
                                Box::new(object::ResolveTool::Resolve(object::Resolve::Next)),
                                Box::new(object::Tool::ObjectMap(Box::new(
                                    ObjectToolObjectMapData {
                                        prop_type: prop_type.dupe(),
                                        name_type: None,
                                        mapped_type_flags: mapped_type_flags.clone(),
                                        selected_keys_opt: None,
                                        strictness_kind: *strictness_kind,
                                    },
                                ))),
                                tout_inner.dupe(),
                            )),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            let mapped_generic_t = match flow_typing_generics::GenericId::make_op_id(
                flow_common::subst_name::OpKind::MappedArray,
                t_generic_id,
            ) {
                Some(new_id) => Type::new(GenericT(Box::new(GenericTData {
                    bound: mapped_bound,
                    reason: reason.dupe(),
                    id: new_id.clone(),
                    name: new_id.subst_name(),
                    no_infer: *no_infer,
                }))),
                None => t,
            };
            tout.add(mapped_generic_t);
        }
        (
            DefT(_, deref!(ArrT(arrtype))),
            ObjKitT(
                use_op,
                reason_op,
                deref!(object::ResolveTool::Resolve(object::Resolve::Next)),
                deref!(object::Tool::ObjectMap(deref!(ObjectToolObjectMapData {
                    prop_type: property_type,
                    name_type: None,
                    mapped_type_flags,
                    selected_keys_opt: None,
                    strictness_kind,
                }))),
                tout,
            ),
        ) => {
            let mapped_type_variance = &mapped_type_flags.variance;
            let mapped_type_optionality = &mapped_type_flags.optional;
            let filter_optional_t =
                |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
                    crate::flow_js::filter_optional_with_env(cx, env, reason_op, &t)
                };
            let mapped = |cx: &mut Context<'cx>,
                          value_t: &Type,
                          index: Option<usize>,
                          optional: bool|
             -> Result<(Type, bool), FlowJsException> {
                let r = reason_of_t(value_t).dupe();
                let key_t = match index {
                    None => num_module_t::why(r),
                    Some(i) => {
                        // The key for tuple position [i] is the numeric literal [i]. Borrow only the
                        // location from the element type's reason; clear its description so errors
                        // mentioning the key don't inherit the element type's description.
                        let key_reason = r.replace_desc(None);
                        Type::new(DefT(
                            key_reason,
                            DefT::new(SingletonNumT {
                                from_annot: true,
                                value: NumberLiteral(i as f64, i.to_string().into()),
                            }),
                        ))
                    }
                };
                slice_utils::mk_mapped_prop_type(
                    cx,
                    &filter_optional_t,
                    use_op,
                    mapped_type_optionality,
                    property_type,
                    key_t,
                    optional,
                    *strictness_kind,
                )
            };
            // The type of the values in a mapped position.
            let f = |cx: &mut Context<'cx>,
                     value_t: &Type,
                     index: Option<usize>,
                     optional: bool|
             -> Result<Type, FlowJsException> {
                let (t, optional) = mapped(cx, value_t, index, optional)?;
                Ok(type_util::slot_value_t(&t, optional))
            };
            let new_element_optional = |optional: bool| -> bool {
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => false,
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => optional,
                }
            };
            // An element that stays required holds `undefined` where its mapped value is optional.
            let map_element = |cx: &mut Context<'cx>,
                               i: usize,
                               elem: &TupleElement,
                               polarity: Polarity|
             -> Result<TupleElement, FlowJsException> {
                let (t, value_optional) = mapped(cx, &elem.t, Some(i), elem.optional)?;
                let optional = new_element_optional(elem.optional);
                let t = if optional {
                    t
                } else {
                    type_util::slot_value_t(&t, value_optional)
                };
                Ok(TupleElement {
                    name: elem.name.dupe(),
                    t,
                    polarity,
                    optional,
                    reason: elem.reason.dupe(),
                })
            };
            let new_arity = |arity: (i32, i32)| -> (i32, i32) {
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => {
                        let (_, max) = arity;
                        (max, max)
                    }
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => arity,
                }
            };
            let mapped_polarity =
                |polarity: Polarity| slice_utils::mk_variance(*mapped_type_variance, polarity);
            let array_polarity = match arrtype.deref() {
                ArrayAT(_) => Some(mapped_polarity(Polarity::Neutral)),
                ROArrayAT(_) => Some(mapped_polarity(Polarity::Positive)),
                TupleAT(_) => None,
            };
            if array_polarity == Some(Polarity::Negative) {
                add_output_with_env(
                    cx, env,
                ErrorMessage::EInvalidMappedType {
                        loc: reason_op.loc().dupe(),
                        kind: flow_typing_errors::error_message::InvalidMappedTypeErrorKind::VarianceOnArrayInput,
                    },
                )?;
            }
            let array_elem = |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
                // For real arrays (no tuple shape) TS strips `undefined` from the element
                // type under `-?`, since indexed access on an array is implicitly optional.
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => {
                        filter_optional_t(cx, t)
                    }
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => Ok(t),
                }
            };
            let new_arrtype = match arrtype.deref() {
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                ) if array_polarity == Some(Polarity::Positive) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    ROArrayAT(Box::new(ROArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        literal: ArrLiteral::NonLiteral,
                    }))
                }
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        tuple_view,
                        react_dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    let mapped_tuple_view = match tuple_view.as_ref() {
                        None => None,
                        Some(tv) => {
                            let elements = tv
                                .elements
                                .iter()
                                .enumerate()
                                .map(|(i, elem)| map_element(cx, i, elem, elem.polarity))
                                .collect::<Result<Vec<_>, _>>()?
                                .into();
                            let rest = tv
                                .rest
                                .as_ref()
                                .map(|elem| {
                                    Ok::<TupleElement, FlowJsException>(TupleElement {
                                        t: {
                                            let mapped_t = f(cx, &elem.t, None, false)?;
                                            array_elem(cx, mapped_t)?
                                        },
                                        ..elem.clone()
                                    })
                                })
                                .transpose()?;
                            Some(TupleView {
                                kind: tv.kind,
                                elements,
                                arity: new_arity(tv.arity),
                                inexact: tv.inexact,
                                rest,
                            })
                        }
                    };
                    ArrayAT(Box::new(ArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        tuple_view: mapped_tuple_view,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        elements,
                        arity,
                        inexact,
                        rest,
                        react_dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    TupleAT(Box::new(TupleATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        elements: elements
                            .iter()
                            .enumerate()
                            .map(|(i, elem)| {
                                map_element(cx, i, elem, mapped_polarity(elem.polarity))
                            })
                            .collect::<Result<Vec<_>, _>>()?
                            .into(),
                        arity: new_arity(*arity),
                        inexact: *inexact,
                        rest: rest
                            .as_ref()
                            .map(|elem| {
                                let mapped_t = f(cx, &elem.t, None, false)?;
                                Ok::<TupleElement, FlowJsException>(TupleElement {
                                    t: array_elem(cx, mapped_t)?,
                                    polarity: mapped_polarity(elem.polarity),
                                    ..elem.clone()
                                })
                            })
                            .transpose()?,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t: elemt,
                        react_dro: dro,
                        ..
                    }),
                ) if array_polarity == Some(Polarity::Neutral) => {
                    let mapped_elem_t = f(cx, elemt, None, false)?;
                    ArrayAT(Box::new(ArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: dro.clone(),
                        tuple_view: None,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t: elemt,
                        react_dro: dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elemt, None, false)?;
                    ROArrayAT(Box::new(ROArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: dro.clone(),
                        literal: ArrLiteral::NonLiteral,
                    }))
                }
            };
            let t = {
                let arr_reason = reason_op.dupe().replace_desc(None);
                Type::new(DefT(arr_reason, DefT::new(ArrT(Rc::new(new_arrtype)))))
            };
            tout.add(t);
        }
        (_, ObjKitT(use_op, reason, resolve_tool, tool, tout)) => {
            object_kit::run_with_env(
                trace,
                cx,
                env,
                use_op.dupe(),
                reason,
                resolve_tool,
                tool,
                l,
                tout,
            )?;
        }
        // ***************************************************************
        // * Enable structural subtyping for upperbounds like interfaces *
        // ***************************************************************
        (ObjProtoT(_), ImplementsT(_, _)) | (FunProtoT(_), ImplementsT(_, _)) => {}
        (DefT(_, deref!(NullT(_))), ImplementsT(_, _)) => {}
        // Like TypeScript, a class declared in TypeScript can be implemented as an interface.
        (DefT(reason_inst, deref!(InstanceT(inst_t))), ImplementsT(use_op, t))
            if matches!(&inst_t.inst.inst_kind, InstanceKind::InterfaceKind { .. })
                || (matches!(&inst_t.inst.inst_kind, InstanceKind::ClassKind)
                    && inst_t.inst.strictness_kind.is_typescript_loose()) =>
        {
            let inst = &inst_t.inst;
            let upper_inst_abstract = inst.inst_abstract;
            let super_ = &inst_t.super_;
            let implementor_strictness_kind = match t.deref() {
                DefT(_, deref!(InstanceT(instance))) => instance.inst.strictness_kind,
                DefT(_, deref!(ObjT(obj))) => obj.strictness_kind,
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
                t,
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
            // class's members. Sending [ImplementsT] on to such a super would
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
                for super_t in helpers::possible_concrete_types_for_inspection(
                    cx,
                    env,
                    reason_of_t(&super_),
                    &super_,
                )? {
                    match super_t.deref() {
                        IntersectionT(_, rep) => {
                            supers.extend(
                                rep.members_iter()
                                    .map(|member| (member.dupe(), checked_names.clone())),
                            );
                        }
                        DefT(_, deref!(InstanceT(super_inst)))
                            if !matches!(
                                super_inst.inst.inst_kind,
                                InstanceKind::InterfaceKind { .. }
                            ) =>
                        {
                            if !seen_classes.insert((super_t.dupe(), checked_names.clone())) {
                                continue;
                            }
                            match t.deref() {
                                // Private (`#`) members are not checked.
                                DefT(_, deref!(InstanceT(_) | ObjT(_))) => {
                                    let mut unchecked = |props: properties::Id| {
                                        properties::PropertiesMap::from_btree_map(
                                            cx.find_props(props)
                                                .iter()
                                                .filter(|(name, _)| !checked_names.contains(*name))
                                                .map(|(name, prop)| (name.dupe(), prop.dupe()))
                                                .collect(),
                                        )
                                    };
                                    let own_props = unchecked(super_inst.inst.own_props.dupe());
                                    let proto_props = unchecked(super_inst.inst.proto_props.dupe());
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
                                        t,
                                        &super_t,
                                        (
                                            own_props,
                                            proto_props,
                                            super_inst.inst.inst_call_t,
                                            super_inst.inst.inst_construct_t,
                                            &super_inst.inst.inst_dicts,
                                        ),
                                    )?;
                                    supers.push((super_inst.super_.dupe(), super_checked_names));
                                }
                                // An array's members come from a builtin instance, so
                                // compare that instance with the class. A tuple's
                                // members are those of `ReadonlyArray`.
                                DefT(r, deref!(ArrT(arr))) => {
                                    let (name, elem_t) = match arr.as_ref() {
                                        ArrayAT(deref!(ArrayATData { elem_t, .. })) => {
                                            ("Array", elem_t)
                                        }
                                        TupleAT(deref!(TupleATData { elem_t, .. }))
                                        | ROArrayAT(deref!(ROArrayATData { elem_t, .. })) => {
                                            ("ReadonlyArray", elem_t)
                                        }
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
                                _ => rec_flow_t(cx, env, trace, use_op.dupe(), (t, &super_t))?,
                            }
                        }
                        _ => rec_flow(
                            cx,
                            env,
                            trace,
                            (
                                &super_t,
                                &UseT::new(ReposLowerT {
                                    reason: reason_inst.dupe(),
                                    use_desc: false,
                                    use_t: Box::new(UseT::new(ImplementsT(
                                        use_op.dupe(),
                                        t.dupe(),
                                    ))),
                                }),
                            ),
                        )?,
                    }
                }
            }
        }
        (DefT(_, deref!(ObjT(obj))), ImplementsT(use_op, implementor))
            if obj.strictness_kind.is_typescript_loose()
                && obj_type::is_indexed(&obj.flags.obj_kind)
                && matches!(implementor.deref(), DefT(_, deref!(ObjT(_)))) =>
        {
            // TS-mode: an interface may extend an indexed object type (e.g. an `Omit` of a type
            // with an index signature). The structural check below would skip the indexer, so an
            // object is checked against the object type with ordinary subtyping instead.
            rec_flow_t(cx, env, trace, use_op.dupe(), (implementor, l))?;
        }
        (DefT(_, deref!(ObjT(obj))), ImplementsT(use_op, implementor))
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
        (_, ImplementsT(use_op, _)) => {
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

        // *********************************************************************
        // * class A is a base class of class B iff                            *
        // * properties in B that override properties in A or its base classes *
        // * have the same signatures                                          *
        // *********************************************************************

        // The purpose of SuperT is to establish consistency between overriding
        // properties with overridden properties. As such, the lookups performed
        // for the inherited properties are non-strict: they are not required to
        // exist.
        (
            DefT(ureason, deref!(InstanceT(inst_t))),
            SuperT(
                deref!(SuperTData {
                    use_op,
                    reason,
                    derived_type: derived,
                }),
            ),
        ) if matches!(
            &inst_t.inst.inst_kind,
            InstanceKind::ClassKind | InstanceKind::InterfaceKind { .. }
        ) =>
        {
            let st = &inst_t.static_;
            let DerivedType {
                own,
                proto,
                static_: static_props,
                dicts,
                strictness_kind,
                reference,
                instance,
            } = derived;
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
                        st,
                        super_prop(reason, x),
                        p,
                        *strictness_kind,
                    )?;
                }
            }
        }
        (
            DefT(ureason, deref!(ObjT(obj))),
            SuperT(
                deref!(SuperTData {
                    use_op,
                    reason,
                    derived_type: derived,
                }),
            ),
        ) if obj
            .strictness_kind
            .join(derived.strictness_kind)
            .is_typescript_loose() =>
        {
            // TS-mode: an interface may extend a resolved object type
            // (e.g. `interface X extends Omit<Y, K>`). Run the same
            // override-consistency check as the InstanceT arm above; ObjT has
            // no static slot so the static map is dropped.
            let DerivedType {
                own,
                proto,
                static_: _,
                dicts: _,
                strictness_kind,
                reference,
                instance,
            } = derived;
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
        // Keep opaque types in computed object keys
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForComputedObjectKeys,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // ***********************
        // * opaque types part 2 *
        // ***********************

        // Predicate_kit should not see unwrapped opaque type
        (
            NominalT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForPredicate(_),
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            NominalT { .. },
            SealGenericT(
                deref!(SealGenericTData {
                    bounded_id,
                    cont,
                    ..
                }),
            ),
        ) => {
            let sealed = bounded_id.with_bound(reason_of_t(l).dupe(), l.dupe());
            continue_(cx, env, trace, &sealed, cont)?;
        }
        // Preserve NominalT as consequent, but branch based on the bound
        (
            NominalT {
                nominal_type: opaque,
                ..
            },
            CondT(
                deref!(CondTData {
                    loc,
                    opt_type: then_t_opt,
                    true_t: else_t,
                    collector,
                }),
            ),
        ) if opaque.upper_t.is_some() => {
            let t = opaque.upper_t.as_ref().unwrap();
            let new_then_t_opt = match then_t_opt {
                Some(_) => then_t_opt.dupe(),
                None => Some(l.dupe()),
            };
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || u.dupe(),
                |cx| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            t,
                            &UseT::new(CondT(Box::new(CondTData {
                                loc: loc.dupe(),
                                opt_type: new_then_t_opt,
                                true_t: else_t.dupe(),
                                collector: collector.dupe(),
                            }))),
                        ),
                    )
                },
            )?;
        }
        // Opaque types may be treated as their supertype when they are a lower bound for a use
        (
            NominalT {
                reason: opaque_t_reason,
                nominal_type: opaque,
            },
            _,
        ) if opaque.upper_t.is_some() => {
            let t = opaque.upper_t.as_ref().unwrap();
            let u_mod = type_util::mod_use_op_of_use_t(
                |use_op: &UseOp| {
                    VirtualUseOp::frame(
                        FrameUseOp::OpaqueTypeUpperBound {
                            opaque_t_reason: opaque_t_reason.dupe(),
                        },
                        use_op.dupe(),
                    )
                },
                u,
            );
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || u.dupe(),
                |cx| rec_flow(cx, env, trace, (t, &u_mod)),
            )?;
        }
        // Concretize types for type operation purpose up to this point. The rest are
        // recorded as lower bound to the target tvar.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForOperatorsChecking,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // **************************************************************************
        // * final shared concretization point for predicate and sentinel prop test *
        // **************************************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForPredicate(_)
                        | ConcretizationKind::ConcretizeForSentinelPropTest,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ******************************
        // * functions statics - part B *
        // ******************************
        (DefT(reason, deref!(FunT(static_, _))), _) if flow_js_utils::object_like_op(u) => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    static_,
                    &UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(u.dupe()),
                    }),
                ),
            )?;
        }
        // *****************************************
        // * classes can have their prototype read *
        // *****************************************
        (
            DefT(reason, deref!(ClassT(instance))),
            GetPropT(
                deref!(data @ GetPropTData {
                    propref: deref!(PropRef::Named { name, .. }),
                    ..
                }),
            ),
        ) if name == &Name::new("prototype") => {
            let instance = helpers::reposition(
                cx,
                env,
                Some(trace),
                reason.loc().dupe(),
                None,
                None,
                instance.dupe(),
            )?;
            data.tout.add(instance);
        }

        // *****************
        // * class statics *
        // *****************

        // For Get/SetPrivatePropT or PrivateMethodT, the instance id is needed to determine whether
        // or not the private static field exists on that class. Since we look through the scopes for
        // the type of the field, there is no need to look at the static member of the instance.
        // Instead, we just flip the boolean flag to true, indicating that when the
        // InstanceT ~> Set/GetPrivatePropT or PrivateMethodT constraint is processed that we should
        // look at the private static fields instead of the private instance fields.
        (DefT(reason, deref!(ClassT(instance))), GetPrivatePropT(deref!(gpp_data))) => {
            let new_u = UseT::new(GetPrivatePropT(Box::new(GetPrivatePropTData {
                use_op: gpp_data.use_op.dupe(),
                reason: gpp_data.reason.dupe(),
                name: gpp_data.name.dupe(),
                class_bindings: gpp_data.class_bindings.dupe(),
                static_: true,
                tout: gpp_data.tout.clone(),
            })));
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(new_u),
                    }),
                ),
            )?;
        }
        (DefT(reason, deref!(ClassT(instance))), SetPrivatePropT(deref!(spp_data))) => {
            let new_u = UseT::new(SetPrivatePropT(Box::new(SetPrivatePropTData {
                use_op: spp_data.use_op.dupe(),
                reason: spp_data.reason.dupe(),
                name: spp_data.name.dupe(),
                set_mode: spp_data.set_mode.clone(),
                class_bindings: spp_data.class_bindings.dupe(),
                static_: true,
                write_ctx: spp_data.write_ctx.clone(),
                tin: spp_data.tin.dupe(),
                tout: spp_data.tout.clone(),
            })));
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(new_u),
                    }),
                ),
            )?;
        }
        (DefT(reason, deref!(ClassT(instance))), PrivateMethodT(deref!(pm_data))) => {
            let new_u = UseT::new(PrivateMethodT(Box::new(PrivateMethodTData {
                use_op: pm_data.use_op.dupe(),
                reason: pm_data.reason.dupe(),
                prop_reason: pm_data.prop_reason.dupe(),
                name: pm_data.name.dupe(),
                class_bindings: pm_data.class_bindings.dupe(),
                static_: true,
                method_action: pm_data.method_action.clone(),
            })));
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(new_u),
                    }),
                ),
            )?;
        }
        (
            DefT(reason, deref!(ClassT(instance))),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: reason_call,
                    prop_reason: reason_lookup,
                    propref,
                    method_action: action,
                }),
            ),
        ) => {
            let collector = type_collector::TypeCollector::create();
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(GetStaticsT(use_op.dupe(), reason.dupe(), collector.dupe())),
                ),
            )?;
            let method_type = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    let get_prop_u = UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                    })));
                    let repos_use = UseT::new(ReposLowerT {
                        reason: reason.dupe(),
                        use_desc: false,
                        use_t: Box::new(get_prop_u),
                    });
                    for static_ in collector.collect_to_vec() {
                        rec_flow(cx, env, trace, (&static_, &repos_use))?;
                    }
                    Ok::<(), FlowJsException>(())
                },
            )?;
            apply_method_action(
                cx,
                env,
                trace,
                &method_type,
                use_op.dupe(),
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        (DefT(reason, deref!(ClassT(instance))), _) if flow_js_utils::object_like_op(u) => {
            let collector = type_collector::TypeCollector::create();
            let statics_use_op = use_op_of_use_t(u).unwrap_or_else(unknown_use);
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(GetStaticsT(statics_use_op, reason.dupe(), collector.dupe())),
                ),
            )?;
            for static_ in collector.collect_to_vec() {
                rec_flow(cx, env, trace, (&static_, u))?;
            }
        }
        // ************************
        // * classes as functions *
        // ************************

        /*
          When a class value flows to a function annotation or call site, check for
          the presence of a call property in the former (as a static) compatible
          with the latter.

          TODO: Call properties are excluded from the subclass compatibility
          checks, which makes it unsafe to call a Class<T> type like this.
          For example:

              declare class A { static (): string };
              declare class B extends A { static (): number }
              var klass: Class<A> = B;
              var foo: string = klass(); // passes, but `foo` is a number

          The same issue is also true for constructors, which are similarly
          excluded from subclass compatibility checks, but are allowed on ClassT
          types.
        */
        (DefT(reason, deref!(ClassT(instance))), CallT(..)) => {
            let collector = type_collector::TypeCollector::create();
            let statics_use_op = use_op_of_use_t(u).unwrap_or_else(unknown_use);
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(GetStaticsT(statics_use_op, reason.dupe(), collector.dupe())),
                ),
            )?;
            for static_ in collector.collect_to_vec() {
                rec_flow(cx, env, trace, (&static_, u))?;
            }
        }
        // *********
        // * enums *
        // *********
        (
            DefT(
                _,
                deref!(EnumObjectT {
                    enum_value_t,
                    enum_info
                }),
            ),
            GetPropT(
                deref!(data @ GetPropTData {
                    propref:
                        deref!(PropRef::Named {
                            reason: prop_reason,
                            name: member_name,
                            ..
                        }),
                    ..
                }),
            ),
        ) if let EnumInfoInner::ConcreteEnum(enum_info) = EnumInfo::deref(enum_info) => {
            let access_strictness_kind = cx.type_strictness_kind();
            flow_js_utils::get_prop_t_kit::on_enum_object_t::<FlowJs>(
                cx,
                env,
                &trace,
                l.dupe(),
                enum_value_t.dupe(),
                enum_info,
                &(
                    data.use_op.dupe(),
                    data.reason.dupe(),
                    None,
                    (prop_reason.dupe(), member_name.dupe()),
                ),
                access_strictness_kind,
            )?(cx, data.tout.dupe())?;
        }
        (
            DefT(_, deref!(EnumObjectT { .. })),
            TestPropT(
                deref!(TestPropTData {
                    use_op,
                    reason,
                    propref,
                    tout,
                    hint,
                    ..
                }),
            ),
        ) => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.clone(),
                        hint: hint.clone(),
                    }))),
                ),
            )?;
        }
        (
            DefT(
                _,
                deref!(EnumObjectT {
                    enum_value_t,
                    enum_info
                }),
            ),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: call_reason,
                    prop_reason: lookup_reason,
                    propref: propref @ deref!(PropRef::Named { .. }),
                    method_action: action,
                }),
            ),
        ) => {
            let t = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                lookup_reason.dupe(),
                |cx, tout| {
                    let representation_t = match EnumInfo::deref(enum_info) {
                        EnumInfoInner::ConcreteEnum(ce) => &ce.representation_t,
                        EnumInfoInner::AbstractEnum { representation_t } => representation_t,
                    };
                    let proto = enum_proto(
                        cx,
                        env,
                        lookup_reason.dupe(),
                        l.dupe(),
                        enum_value_t.dupe(),
                        representation_t.dupe(),
                    );
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &proto,
                            &UseT::new(GetPropT(Box::new(GetPropTData {
                                use_op: use_op.dupe(),
                                reason: lookup_reason.dupe(),
                                id: None,
                                from_annot: false,
                                skip_optional: false,
                                propref: propref.clone(),
                                tout: tout.dupe(),
                                hint: hint_unavailable(),
                            }))),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            apply_method_action(
                cx,
                env,
                trace,
                &t,
                use_op.dupe(),
                call_reason.dupe(),
                l.dupe(),
                action,
            )?;
        }
        (
            DefT(_, deref!(EnumObjectT { enum_info, .. })),
            GetElemT(
                deref!(GetElemTData {
                    key_loc,
                    key_t,
                    tout,
                    ..
                }),
            ),
        ) => {
            let member_loc = key_loc.as_ref().unwrap_or_else(|| loc_of_t(key_t)).dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumInvalidMemberAccess(Box::new(
                    EnumInvalidMemberAccessData {
                        member: EnumMemberAccess::Computed(
                            flow_js_utils::type_reference_at_loc_for_error(
                                key_t,
                                member_loc.dupe(),
                            ),
                        ),
                        member_loc: member_loc.dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            let any = any_t::error(Reason::new(None, member_loc));
            tout.add(any);
        }
        (
            DefT(_, deref!(EnumObjectT { enum_info, .. })),
            SetPropT(_, op_reason, _, _, _, _, tout),
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumModification(Box::new(
                    EnumModificationData {
                        loc: op_reason.loc().dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            if let Some(tout) = tout {
                tout.add(any_t::error(op_reason.dupe()));
            }
        }
        (
            DefT(_, deref!(EnumObjectT { enum_info, .. })),
            SetElemT(
                deref!(SetElemTData {
                    reason: op_reason,
                    ..
                }),
            ),
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumModification(Box::new(
                    EnumModificationData {
                        loc: op_reason.loc().dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
        }
        (DefT(_, deref!(EnumObjectT { enum_info, .. })), GetValuesT(op_reason, tout)) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumInvalidObjectUtilType(Box::new(
                    EnumInvalidObjectUtilTypeData {
                        operation_loc: op_reason.loc().dupe(),
                        operation_name: "Values".into(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            tout.add(any_t::error(op_reason.dupe()));
        }
        (DefT(_, deref!(EnumObjectT { enum_info, .. })), GetDictValuesT(reason, _, result)) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumInvalidObjectFunction(Box::new(
                    EnumInvalidObjectFunctionData {
                        operation_loc: reason.loc().dupe(),
                        function_name: "Object.values".into(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            let any = any_t::error(reason.dupe());
            rec_flow(cx, env, trace, (&any, result))?;
        }
        (
            DefT(_, deref!(EnumValueT(enum_info))),
            MethodT(
                deref!(MethodTData {
                    use_op,
                    reason: call_reason,
                    prop_reason: lookup_reason,
                    propref: propref @ deref!(PropRef::Named { .. }),
                    method_action: action,
                }),
            ),
        ) => {
            let representation_t = match EnumInfo::deref(enum_info) {
                EnumInfoInner::ConcreteEnum(ce) => &ce.representation_t,
                EnumInfoInner::AbstractEnum { representation_t } => representation_t,
            };
            let enum_value_proto = get_builtin_typeapp(
                cx,
                env,
                lookup_reason,
                None,
                "$EnumValueProto",
                vec![l.dupe(), representation_t.dupe()],
            );
            let t = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                lookup_reason.dupe(),
                |cx, tout| {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &enum_value_proto,
                            &UseT::new(GetPropT(Box::new(GetPropTData {
                                use_op: use_op.dupe(),
                                reason: lookup_reason.dupe(),
                                id: None,
                                from_annot: false,
                                skip_optional: false,
                                propref: propref.clone(),
                                tout: tout.dupe(),
                                hint: hint_unavailable(),
                            }))),
                        ),
                    )?;
                    Ok::<(), FlowJsException>(())
                },
            )?;
            apply_method_action(
                cx,
                env,
                trace,
                &t,
                use_op.dupe(),
                call_reason.dupe(),
                l.dupe(),
                action,
            )?;
        }
        // **************************************************************************
        // TestPropT is emitted for property reads in the context of branch tests.
        // Such tests are always non-strict, in that we don't immediately report an
        // error if the property is not found not in the object type. Instead, if
        // the property is not found, we control the result type of the read based
        // on the flags on the object type. For exact object types, the
        // result type is `void`; otherwise, it is "unknown". Indeed, if the
        // property is not found in an exact object type, we can be sure it
        // won't exist at run time, so the read will return undefined; but for other
        // object types, the property *might* exist at run time, and since we don't
        // know what the type of the property would be, we set things up so that the
        // result of the read cannot be used in any interesting way.
        // **************************************************************************
        (
            DefT(_, deref!(NullT(_) | VoidT(_) | TsVoidT)),
            TestPropT(
                deref!(TestPropTData {
                    use_op,
                    reason,
                    id,
                    propref,
                    tout,
                    hint,
                }),
            ),
        ) => {
            // The wildcard TestPropT implementation forwards the lower bound to
            // LookupT. This is unfortunate, because LookupT is designed to terminate
            // (successfully) on NullT, but property accesses on null should be type
            // errors. Ideally, we should prevent LookupT constraints from being
            // syntax-driven, in order to preserve the delicate invariants that
            // surround it.
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        id: Some(*id),
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.clone(),
                        hint: hint.clone(),
                    }))),
                ),
            )?;
        }
        (
            DefT(
                r,
                deref!(MixedT(
                    MixedFlavor::MixedTruthy | MixedFlavor::MixedNonMaybe,
                    _
                )),
            ),
            TestPropT(deref!(TestPropTData { id, tout, .. })),
        ) => {
            // Special-case property tests of definitely non-null/non-void values to
            // return mixed and treat them as a hit.
            cx.test_prop_hit(*id);
            let mixed = mixed_t::make(r.dupe());
            tout.add(mixed);
        }
        (
            _,
            TestPropT(
                deref!(TestPropTData {
                    use_op,
                    reason,
                    id,
                    propref: propref @ deref!(PropRef::Named { name, .. }),
                    tout,
                    hint,
                }),
            ),
        ) if name == &Name::new("constructor") => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(GetPropT(Box::new(GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason.dupe(),
                        id: Some(*id),
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.clone(),
                        hint: hint.clone(),
                    }))),
                ),
            )?;
        }
        (
            _,
            TestPropT(
                deref!(TestPropTData {
                    use_op,
                    reason: reason_op,
                    id,
                    propref,
                    tout,
                    hint: _,
                }),
            ),
        ) => {
            let lookup_default = LookupDefaultResult::Collect(tout.dupe());
            let reason_prop = match &**propref {
                PropRef::Named { reason, .. } | PropRef::Constructor(reason) => reason,
                PropRef::Computed { .. } => reason_op,
            };
            let test_info = Some((*id, (reason_prop.dupe(), l.dupe())));
            let lookup_default = match l.deref() {
                DefT(_, deref!(ObjT(obj))) if obj_type::is_exact(&obj.flags.obj_kind) => {
                    let r = reason_op.dupe().replace_desc(None);
                    Some((void::make(r), lookup_default))
                }
                _ => {
                    // Note: a lot of other types could in principle be considered
                    // "exact". For example, new instances of classes could have exact
                    // types; so could `super` references (since they are statically
                    // rather than dynamically bound). However, currently we don't support
                    // any other exact types. Considering exact types inexact is sound, so
                    // there is no problem falling back to the same conservative
                    // approximation we use for inexact types in those cases.
                    let r = reason_op.dupe().replace_desc(None);
                    Some((mixed_t::make(r), lookup_default))
                }
            };
            let lookup_kind = LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
                lookup_default,
                test_info,
            )));
            let method_accessible = match l.deref() {
                DefT(_, deref!(InstanceT(inst_t))) => inst_t.inst.inst_construct_t.is_some(),
                _ => true,
            };
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(LookupT(Box::new(LookupTData {
                        reason: reason_op.dupe(),
                        lookup_kind: Box::new(lookup_kind),
                        indexer_fallback: None,
                        try_ts_on_failure: vec![].into(),
                        propref: propref.clone(),
                        lookup_action: Box::new(LookupAction::ReadProp(Box::new(ReadPropData {
                            use_op: use_op.dupe(),
                            obj_t: l.dupe(),
                            tout: tout.dupe(),
                        }))),
                        method_accessible,
                        ids: Some(Default::default()),
                        chain: Chain::new(),
                        ignore_dicts: false,
                    }))),
                ),
            )?;
        }

        // ***************************
        // * conditional type switch *
        // ***************************
        (
            _,
            CondT(
                deref!(CondTData {
                    loc: _,
                    opt_type: then_t_opt,
                    true_t: else_t,
                    collector,
                }),
            ),
        ) => {
            let t = match l.deref() {
                DefT(_, deref!(EmptyT)) => else_t,
                _ => then_t_opt.as_ref().unwrap_or(l),
            };
            collector.add(t.dupe());
        }
        // *****************
        // * repositioning *
        // *****************

        // waits for a lower bound to become concrete, and then repositions it to
        // the location stored in the ReposLowerT, which is usually the location
        // where that lower bound was used; the lower bound's location (which is
        // being overwritten) is where it was defined.
        (
            _,
            ReposLowerT {
                reason,
                use_desc,
                use_t: u_inner,
            },
        ) => {
            let repos_l = helpers::reposition_reason(cx, env, Some(trace), reason, *use_desc, l)?;
            return Ok(Some(TailCall::RecFlow(
                repos_l,
                u_inner.as_ref().dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }

        // ***********************************************************
        // * generics                                                *
        // ***********************************************************
        (
            _,
            SealGenericT(
                deref!(SealGenericTData {
                    bounded_id,
                    cont,
                    ..
                }),
            ),
        ) => {
            let sealed = bounded_id.with_bound(reason_of_t(l).dupe(), l.dupe());
            continue_(cx, env, trace, &sealed, cont)?;
        }
        (GenericT(deref!(GenericTData { reason, bound, .. })), _) => {
            let repos = helpers::reposition_reason(cx, env, None, reason, false, bound)?;
            rec_flow(cx, env, trace, (&repos, u))?;
        }
        // A restrictive check sees a placeholder as `mixed`.
        (PlaceholderT(data), _) if env.restrictive_placeholders() => {
            rec_flow(cx, env, trace, (&env.placeholder_bound(data), u))?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForEnumExhaustiveCheck,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ************
        // * GetEnumT *
        // ************
        (
            DefT(enum_reason, deref!(EnumValueT(enum_info))),
            GetEnumT(
                deref!(GetEnumTData {
                    orig_t,
                    kind: GetEnumKind::GetEnumObject,
                    collector,
                    ..
                }),
            ),
        ) => {
            let enum_value_t = match orig_t {
                Some(t) => t.dupe(),
                None => l.dupe(),
            };
            let enum_obj = Type::new(DefT(
                enum_reason.dupe(),
                DefT::new(EnumObjectT {
                    enum_value_t,
                    enum_info: enum_info.dupe(),
                }),
            ));
            collector.add(enum_obj);
        }
        (
            _,
            GetEnumT(
                deref!(GetEnumTData {
                    kind: GetEnumKind::GetEnumObject,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            DefT(_, deref!(EnumObjectT { enum_value_t, .. })),
            GetEnumT(
                deref!(GetEnumTData {
                    kind: GetEnumKind::GetEnumValue,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(enum_value_t.dupe());
        }
        // **********************************
        // * Flow Enums exhaustive checking *
        // **********************************
        (
            _,
            GetEnumT(
                deref!(GetEnumTData {
                    kind: GetEnumKind::GetEnumValue,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ***************
        // * unsupported *
        // ***************

        // Lookups can be strict or non-strict, as denoted by the presence or
        // absence of strict_obj in the following two pattern matches.
        // Strictness derives from whether the object is sealed and was
        // created in the same scope in which the lookup occurs - see
        // mk_strict_lookup_reason below. The failure of a strict lookup
        // to find the desired property causes an error; a non-strict one
        // does not.
        (_, LookupT(deref!(lookup)))
            if is_extends_use_t_root(l.deref())
                && !lookup.try_ts_on_failure.is_empty()
                && prop_missing_from_lookup_terminal(l, &lookup.lookup_kind, &lookup.propref) =>
        {
            // When the property is not found, we always try to look it up in the next
            // element in the list try_ts_on_failure. (`__proto__` is a getter/setter on
            // Object.prototype.)
            lookup_in_next_alternative(cx, env, trace, lookup)?;
        }
        // A batched lookup reaches the end of the prototype chain with a mix of
        // properties the prototype itself provides and properties that are missing
        // everywhere. Peel the former off into their own lookups so that the arms
        // below see a batch whose properties are all missing and can report them
        // together.
        (
            _,
            LookupT(
                deref!(LookupTData {
                    reason,
                    lookup_kind,
                    indexer_fallback,
                    try_ts_on_failure,
                    propref: _,
                    lookup_action: deref!(LookupAction::LookupPropsForSubtyping(deref!(
                        lookup_props_data
                    ))),
                    method_accessible,
                    ids,
                    chain,
                    ignore_dicts,
                }),
            ),
        ) if is_extends_use_t_root(l.deref())
            && try_ts_on_failure.is_empty()
            && lookup_props_data.props.len() > 1
            && lookup_props_data.props.iter().any(|(propref, _)| {
                !prop_missing_from_lookup_terminal(l, lookup_kind, propref)
            }) =>
        {
            let (missing, provided): (Vec<_>, Vec<_>) =
                lookup_props_data.props.iter().partition(|(propref, _)| {
                    prop_missing_from_lookup_terminal(l, lookup_kind, propref)
                });
            let mut relookup = |props: Rc<[(PropRef, Property)]>| -> Result<(), FlowJsException> {
                let Some((propref, _)) = props.first() else {
                    return Ok(());
                };
                rec_flow(
                    cx,
                    env,
                    trace,
                    (
                        l,
                        &UseT::new(LookupT(Box::new(LookupTData {
                            reason: reason.dupe(),
                            lookup_kind: lookup_kind.clone(),
                            indexer_fallback: indexer_fallback.clone(),
                            try_ts_on_failure: Rc::from([]),
                            propref: Box::new(propref.clone()),
                            lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(
                                Box::new(LookupPropsForSubtypingData {
                                    props: props.dupe(),
                                    ..lookup_props_data.clone()
                                }),
                            )),
                            ids: ids.dupe(),
                            chain: chain.dupe(),
                            method_accessible: *method_accessible,
                            ignore_dicts: *ignore_dicts,
                        }))),
                    ),
                )
            };
            for prop in provided {
                relookup(Rc::from([prop.clone()]))?;
            }
            relookup(missing.into_iter().cloned().collect())?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: _,
                    indexer_fallback: _,
                    try_ts_on_failure,
                    propref: deref!(PropRef::Named { name, .. }),
                    lookup_action: deref!(LookupAction::ReadProp(deref!(ReadPropData {
                        use_op: _,
                        obj_t: lookup_l,
                        tout,
                    }))),
                    ids: _,
                    chain: _,
                    method_accessible: _,
                    ignore_dicts: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() && name == &Name::new("__proto__") => {
            // __proto__ is a getter/setter on Object.prototype
            let collector = type_collector::TypeCollector::create();
            rec_flow(
                cx,
                env,
                trace,
                (
                    lookup_l,
                    &UseT::new(GetProtoT(reason_op.dupe(), collector.dupe())),
                ),
            )?;
            for proto in collector.collect_to_vec() {
                tout.add(proto);
            }
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: _,
                    indexer_fallback: _,
                    try_ts_on_failure,
                    propref: deref!(PropRef::Named { name, .. }),
                    lookup_action: deref!(LookupAction::WriteProp(_)),
                    method_accessible: _,
                    ids: _,
                    chain: _,
                    ignore_dicts: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() && name == &Name::new("__proto__") => {
            // __proto__ is a getter/setter on Object.prototype
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EUnsupportedSetProto(reason_op.loc().dupe()),
            )?;
        }
        (
            ObjProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    try_ts_on_failure,
                    propref: deref!(PropRef::Named { name, .. }),
                    ..
                }),
            ),
        ) if try_ts_on_failure.is_empty() && flow_js_utils::is_object_prototype_method(name) => {
            // TODO: These properties should go in Object.prototype. Currently we
            // model Object.prototype as a ObjProtoT, as an optimization against a
            // possible deluge of shadow properties on Object.prototype, since it
            // is shared by every object.
            let obj = helpers::get_builtin_type(cx, env, Some(trace), reason_op, None, "Object")?;
            rec_flow(cx, env, trace, (&obj, u))?;
        }
        (
            FunProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    propref: deref!(PropRef::Named {
                        reason: reason_prop,
                        name,
                        ..
                    }),
                    ..
                }),
            ),
        ) if flow_js_utils::is_function_prototype(name) => {
            // Reaching here means the access resolved on `Function.prototype`
            // rather than on the receiver itself. `statement.rs` reads this back
            // to decide whether its `.call`/`.apply`/`.bind` receiver check applies.
            if matches!(name.as_str_opt(), Some("apply" | "bind" | "call")) {
                cx.record_fun_proto_method_lookup(reason_prop.loc().dupe());
            }
            // TODO: Ditto above comment for Function.prototype
            // As in TypeScript, a function's apparent type is `CallableFunction`, which extends
            // `Function` with the precise signatures of `call`, `apply` and `bind`.
            let fun = helpers::get_builtin_type(
                cx,
                env,
                Some(trace),
                reason_op,
                None,
                "CallableFunction",
            )?;
            rec_flow(cx, env, trace, (&fun, u))?;
        }
        (
            DefT(_, deref!(NullT(_))),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                    indexer_fallback,
                    try_ts_on_failure,
                    propref: propref @ deref!((PropRef::Named { .. } | PropRef::Constructor(_))),
                    lookup_action: action,
                    method_accessible: _,
                    ids,
                    chain: _,
                    ignore_dicts: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() => {
            strict_lookup_failed(
                cx,
                env,
                trace,
                l,
                reason_op,
                strict_obj,
                propref,
                action,
                ids.as_ref(),
                indexer_fallback.as_deref(),
            )?;
        }

        (
            ObjProtoT(_),
            LookupT(
                deref!(data @ LookupTData {
                    lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                    try_ts_on_failure,
                    propref,
                    lookup_action: action,
                    ..
                }),
            ),
        ) if try_ts_on_failure.is_empty()
            && is_instance_constructor_member(l, &data.lookup_kind, propref) =>
        {
            let propref = PropRef::Constructor(type_util::reason_of_propref(propref).dupe());
            let action = match &**action {
                LookupAction::LookupPropsForSubtyping(deref!(props_data)) => {
                    LookupAction::LookupPropsForSubtyping(Box::new(LookupPropsForSubtypingData {
                        props: props_data
                            .props
                            .iter()
                            .map(|(_, up)| (propref.clone(), up.dupe()))
                            .collect(),
                        ..props_data.clone()
                    }))
                }
                action => action.clone(),
            };
            rec_flow(
                cx,
                env,
                trace,
                (
                    strict_obj,
                    &UseT::new(LookupT(Box::new(LookupTData {
                        propref: Box::new(propref),
                        lookup_action: Box::new(action),
                        chain: Chain::new(),
                        ..data.clone()
                    }))),
                ),
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                    indexer_fallback,
                    try_ts_on_failure,
                    propref: propref @ deref!((PropRef::Named { .. } | PropRef::Constructor(_))),
                    lookup_action: action,
                    method_accessible: _,
                    ids,
                    chain: _,
                    ignore_dicts: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() => {
            strict_lookup_failed(
                cx,
                env,
                trace,
                l,
                reason_op,
                strict_obj,
                propref,
                action,
                ids.as_ref(),
                indexer_fallback.as_deref(),
            )?;
        }
        // A computed lookup never carries an `indexer_fallback`: an indexer answers a
        // computed access on the spot, so there is nothing to hold back.
        (
            DefT(_, deref!(NullT(_))),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                    try_ts_on_failure,
                    propref: propref @ deref!(PropRef::Computed { type_: elem_t, .. }),
                    lookup_action: action,
                    method_accessible: _,
                    ids: _,
                    chain: _,
                    ignore_dicts: _,
                    indexer_fallback: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() => {
            strict_computed_lookup_failed(
                cx, env, trace, l, reason_op, strict_obj, propref, elem_t, action,
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                    indexer_fallback: _,
                    try_ts_on_failure,
                    propref: propref @ deref!(PropRef::Computed { type_: elem_t, .. }),
                    lookup_action: action,
                    method_accessible: _,
                    ids: _,
                    chain: _,
                    ignore_dicts: _,
                }),
            ),
        ) if try_ts_on_failure.is_empty() => {
            strict_computed_lookup_failed(
                cx, env, trace, l, reason_op, strict_obj, propref, elem_t, action,
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_) | DefT(_, deref!(NullT(_))),
            LookupT(
                deref!(LookupTData {
                    reason: reason_op,
                    lookup_kind: deref!(LookupKind::NonstrictReturning(deref!(
                        NonstrictReturningData(t_opt, test_opt)
                    ))),
                    indexer_fallback,
                    try_ts_on_failure,
                    propref,
                    lookup_action: action,
                    ids,
                    ..
                }),
            ),
        ) if try_ts_on_failure.is_empty() => {
            // An indexer matched the access on the way up, so the lookup did not fail and
            // the not-found default does not apply.
            if let Some(fallback) = indexer_fallback {
                perform_lookup_action(
                    cx,
                    env,
                    trace,
                    propref,
                    &property::property_type(&fallback.property),
                    Some((&fallback.property, fallback.strictness_kind)),
                    PropertySource::IndexerProperty,
                    &fallback.obj,
                    reason_op,
                    action,
                    None,
                )?;
            } else {
                // don't fire
                //
                //  ...unless a default return value is given. Two examples:
                //
                //  1. A failure could arise when an unchecked module was looked up and
                //  not found declared, in which case we consider that module's exports to
                //  be `any`.
                //
                //  2. A failure could arise also when an object property is looked up in
                //  a condition, in which case we consider the object's property to be
                //  `mixed`.
                let use_op = flow_js_utils::use_op_of_lookup_action(action);
                if let Some((id, prop_reason_and_object)) = test_opt {
                    let suggestion: Option<FlowSmolStr> = match &**propref {
                        PropRef::Named { name, .. } => ids.as_ref().and_then(|ids| {
                            let ids_vec: Vec<_> = ids.iter().duped().collect();
                            prop_typo_suggestion_for_name(cx, &ids_vec, name)
                        }),
                        _ => None,
                    };
                    if !matches!(
                        *cx.typing_mode(),
                        flow_typing_context::TypingMode::HintEvaluationMode
                    ) {
                        cx.test_prop_miss(
                            *id,
                            name_of_propref(propref),
                            prop_reason_and_object.dupe(),
                            use_op.dupe(),
                            suggestion,
                        );
                    }
                }
                match t_opt {
                    Some((not_found, LookupDefaultResult::Unify(t))) => {
                        FlowJs::rec_unify_with_env(
                            cx,
                            env,
                            trace,
                            use_op,
                            UnifyCause::Uncategorized,
                            Some(true),
                            t,
                            not_found,
                        )?;
                    }
                    Some((not_found, LookupDefaultResult::Collect(tout))) => {
                        tout.add(not_found.dupe());
                    }
                    Some((not_found, LookupDefaultResult::Lookup(lookup))) => {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (not_found, &UseT::new(LookupT(lookup.clone()))),
                        )?;
                    }
                    None => {}
                }
            }
        }
        // SuperT only involves non-strict lookups
        (DefT(_, deref!(NullT(_))), SuperT(..)) => {}
        (ObjProtoT(_), SuperT(..)) => {}
        (FunProtoT(_), SuperT(..)) => {}
        // ExtendsUseT searches for a nominal superclass. The search terminates with
        // either failure at the root or a structural subtype check.
        // `Function.prototype` stands for the builtin `CallableFunction` and the `Function` it
        // extends, and `Object.prototype` for the builtin `Object`. Each can itself be the
        // superclass searched for. They are matched by identity only, then the search moves on to
        // `Object.prototype` and the root, never into the supers a library declares for them.
        (ObjProtoT(reason), ExtendsUseT(deref!(ExtendsUseTData { false_t: ext_u, .. }))) => {
            let obj_proto =
                helpers::get_builtin_type(cx, env, Some(trace), reason, Some(true), "Object")?;
            if !flow_js_utils::is_same_non_generic_instance_annot(cx, &obj_proto, ext_u) {
                let null_t = Type::new(DefT(reason.dupe(), DefT::new(NullT(NullSource::Normal))));
                rec_flow(cx, env, trace, (&null_t, u))?;
            }
        }
        (FunProtoT(reason), ExtendsUseT(deref!(ExtendsUseTData { false_t: ext_u, .. }))) => {
            let fun_proto = helpers::get_builtin_type(
                cx,
                env,
                Some(trace),
                reason,
                Some(true),
                "CallableFunction",
            )?;
            if !flow_js_utils::is_same_non_generic_instance_annot(cx, &fun_proto, ext_u) {
                let function = helpers::get_builtin_type(
                    cx,
                    env,
                    Some(trace),
                    reason,
                    Some(true),
                    "Function",
                )?;
                if !flow_js_utils::is_same_non_generic_instance_annot(cx, &function, ext_u) {
                    let obj_proto = Type::new(ObjProtoT(reason.dupe()));
                    rec_flow(cx, env, trace, (&obj_proto, u))?;
                }
            }
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            ExtendsUseT(
                deref!(ExtendsUseTData {
                    use_op,
                    reason: reason_op,
                    targs: ts,
                    chain: _,
                    true_t: t1,
                    false_t: t2,
                }),
            ),
        ) => {
            for next in ts.iter() {
                let any = flow_js_utils::any_result(l, reason_op.dupe());
                rec_flow_t(cx, env, trace, use_op.dupe(), (&any, &next.t))?;
            }
            let any1 = flow_js_utils::any_result(l, reason_op.dupe());
            rec_flow_t(cx, env, trace, use_op.dupe(), (&any1, t1))?;
            let any2 = flow_js_utils::any_result(l, reason_op.dupe());
            rec_flow_t(cx, env, trace, use_op.dupe(), (&any2, t2))?;
        }
        (DefT(lreason, deref!(ObjT(obj))), ExtendsUseT(deref!(data))) => {
            if let Some((next, chain)) = chain_next(
                &data.chain,
                ChainLink::of_object(&obj.props_tmap),
                lreason,
                &obj.proto_t,
                !data.targs.is_empty(),
            ) {
                let repositioned = helpers::reposition(
                    cx,
                    env,
                    Some(trace),
                    lreason.loc().dupe(),
                    None,
                    None,
                    next,
                )?;
                let u = UseT::new(ExtendsUseT(Box::new(ExtendsUseTData {
                    chain,
                    ..data.clone()
                })));
                rec_flow(cx, env, trace, (&repositioned, &u))?;
            }
        }
        (
            DefT(reason, deref!(ClassT(instance))),
            ExtendsUseT(deref!(ExtendsUseTData { use_op, .. })),
        ) => {
            let collector = type_collector::TypeCollector::create();
            rec_flow(
                cx,
                env,
                trace,
                (
                    instance,
                    &UseT::new(GetStaticsT(use_op.dupe(), reason.dupe(), collector.dupe())),
                ),
            )?;
            for static_ in collector.collect_to_vec() {
                rec_flow(cx, env, trace, (&static_, u))?;
            }
        }
        (
            root,
            ExtendsUseT(
                deref!(ExtendsUseTData {
                    use_op,
                    reason: reason_ext,
                    targs: try_ts,
                    chain,
                    true_t: ext_l,
                    false_t: ext_u,
                }),
            ),
        ) if is_extends_use_t_root(root) && !try_ts.is_empty() => {
            // When seaching for a nominal superclass fails, we always try to look it
            // up in the next element in the list try_ts_on_failure.
            let next = &try_ts[0];
            let rest = try_ts[1..].to_vec();
            rec_flow(
                cx,
                env,
                trace,
                (
                    &next.t,
                    &UseT::new(ExtendsUseT(Box::new(ExtendsUseTData {
                        use_op: use_op.dupe(),
                        reason: reason_ext.dupe(),
                        targs: rest.into(),
                        chain: chain.resume(&next.chain),
                        true_t: ext_l.dupe(),
                        false_t: ext_u.dupe(),
                    }))),
                ),
            )?;
        }
        (
            root,
            ExtendsUseT(
                deref!(ExtendsUseTData {
                    use_op,
                    reason: _,
                    targs: try_ts,
                    chain: _,
                    true_t: ext_l,
                    false_t: ext_u @ deref!(DefT(_, deref!(InstanceT(inst_t)))),
                }),
            ),
        ) if is_extends_use_t_root(root) && try_ts.is_empty() && {
            match &inst_t.inst.inst_kind {
                InstanceKind::InterfaceKind { .. } => true,
                InstanceKind::ClassKind => inst_t.inst.strictness_kind.is_typescript_loose(),
                InstanceKind::RecordKind { .. } => false,
            }
        } =>
        {
            let super_ = &inst_t.super_;
            let own_props = inst_t.inst.own_props.dupe();
            let inst_kind = &inst_t.inst.inst_kind;
            let upper_inst_abstract = inst_t.inst.inst_abstract;
            let lower_strictness_kind = match ext_l.deref() {
                DefT(_, deref!(InstanceT(instance))) => instance.inst.strictness_kind,
                DefT(_, deref!(ObjT(obj))) => obj.strictness_kind,
                _ => TypeStrictnessKind::Flow,
            };
            let strictness_kind = inst_t.inst.strictness_kind.join(lower_strictness_kind);
            // In TS mode, classes are structural and `constructor` is not part of
            // the structural shape, so drop it from proto_props before checking.
            // Matches TS, where `const c: C = { x: 1 }` is accepted.
            //
            // KNOWN LIMITATION: ECMAScript `#private` fields and methods live on
            // `class_private_fields` / `class_private_methods` on `insttype` and
            // are not threaded into `structural_subtype`, so a `.ts` consumer can
            // satisfy a class with private members via a structurally-matching
            // object literal. TS treats `#private` nominally; matching that here
            // would require also passing the private maps through the structural
            // check and is left as future work.
            let proto_props = {
                // The `if` guard above guarantees `ClassKind` only matches in TS mode,
                // so no extra gating is needed here.
                match inst_kind {
                    InstanceKind::ClassKind => {
                        let mut filtered = cx.find_props(inst_t.inst.proto_props.dupe());
                        filtered.remove(&Name::new(FlowSmolStr::new_inline("constructor")));
                        let id = properties::Id::generate_id();
                        cx.add_property_map(id.dupe(), filtered);
                        id
                    }
                    InstanceKind::InterfaceKind { .. } | InstanceKind::RecordKind { .. } => {
                        inst_t.inst.proto_props.dupe()
                    }
                }
            };
            let inst_call_t = inst_t.inst.inst_call_t;
            let inst_construct_t = inst_t.inst.inst_construct_t;
            let inst_dicts = &inst_t.inst.inst_dicts;
            let check_structural_interface = |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                if matches!(inst_kind, InstanceKind::InterfaceKind { .. })
                    && matches!(ext_l, deref!(DefT(_, deref!(ObjT(_)))))
                {
                    return rec_flow(
                        cx,
                        env,
                        trace,
                        (ext_u, &UseT::new(ImplementsT(use_op.dupe(), ext_l.dupe()))),
                    );
                }
                structural_subtype(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    upper_inst_abstract,
                    strictness_kind,
                    ext_l,
                    ext_u,
                    (
                        own_props,
                        proto_props,
                        inst_call_t,
                        inst_construct_t,
                        inst_dicts,
                    ),
                )?;
                match super_.deref() {
                    ObjProtoT(_) | FunProtoT(_) | NullProtoT(_) => {}
                    _ => {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (ext_l, &UseT::new(UseT(use_op.dupe(), super_.dupe()))),
                        )?;
                    }
                }
                Ok(())
            };
            if strictness_kind.is_typescript_loose() && !env.speculating() {
                match speculation_kit::try_singleton_custom_with_error(
                    cx,
                    env,
                    Box::new(check_structural_interface),
                )? {
                    None => {}
                    Some(error) => {
                        add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EIncompatibleTypesWithUseOp(Box::new(
                                EIncompatibleTypesWithUseOpData {
                                    use_op: use_op.dupe(),
                                    lower_loc: type_util::loc_of_t(ext_l).dupe(),
                                    lower_def_loc: type_util::ref_loc_of_t(ext_l).dupe(),
                                    upper_loc: type_util::loc_of_t(ext_u).dupe(),
                                    upper_def_loc: type_util::ref_loc_of_t(ext_u).dupe(),
                                    lower_desc: flow_js_utils::type_or_type_desc_for_error(ext_l),
                                    upper_desc: flow_js_utils::type_or_type_desc_for_error(ext_u),
                                    explanation: None,
                                    example: Some(error.0),
                                    branches: vec![],
                                },
                            )),
                        )?;
                    }
                }
            } else {
                check_structural_interface(cx, env)?;
            }
        }
        // Unwrap deep readonly
        (_, DeepReadOnlyT(_, collector, _)) | (_, HooklikeT(_, collector)) => {
            collector.add(l.dupe());
        }
        // Render Type Misc Uses
        #[rustfmt::skip]
        (
            DefT(_, deref!(RendersT(deref!(
                CanonicalRendersForm::IntrinsicRenders(_)
                | CanonicalRendersForm::NominalRenders { .. }
            ), _))),
            ExitRendersT {
                renders_reason,
                u: exit_u,
            },
        ) => {
            let mixed_element = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                Some(trace),
                renders_reason,
                None,
                flow_typing_errors::intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactMixedElementType,
            )?;
            rec_flow(cx, env, trace, (&mixed_element, exit_u))?;
        }
        #[rustfmt::skip]
        (
            DefT(renders_reason, deref!(RendersT(deref!(
                CanonicalRendersForm::IntrinsicRenders(_)
                | CanonicalRendersForm::NominalRenders { .. }
            ), _))),
            _,
        ) => {
            let mixed_element = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                Some(trace),
                renders_reason,
                None,
                flow_typing_errors::intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactMixedElementType,
            )?;
            rec_flow(cx, env, trace, (&mixed_element, u))?;
        }
        #[rustfmt::skip]
        (
            DefT(r, deref!(RendersT(deref!(CanonicalRendersForm::StructuralRenders {
                renders_variant: RendersVariant::RendersNormal,
                renders_structural_type,
            }), _))),
            _,
        ) => {
            let t = renders_structural_type;
            let exit_u = UseT::new(ExitRendersT {
                renders_reason: r.dupe(),
                u: Box::new(u.dupe()),
            });
            rec_flow(cx, env, trace, (t, &exit_u))?;
        }
        (
            _,
            ExitRendersT {
                renders_reason,
                u: exit_u,
            },
        ) => {
            let node = FlowJs::get_builtin_react_type_with_env(
                cx, env,
                Some(trace),
                renders_reason,
                None,
                flow_typing_errors::intermediate_error_types::ExpectedModulePurpose::ReactModuleForReactNodeType,
            )?;
            rec_flow(cx, env, trace, (&node, exit_u))?;
        }
        // ***********************
        // * Object library call *
        // ***********************
        (ObjProtoT(reason), _) => {
            let obj_proto =
                helpers::get_builtin_type(cx, env, Some(trace), reason, Some(true), "Object")?;
            return Ok(Some(TailCall::RecFlow(
                obj_proto,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }
        // *************************
        // * Function library call *
        // *************************
        (FunProtoT(reason), _) => {
            let fun_proto = helpers::get_builtin_type(
                cx,
                env,
                Some(trace),
                reason,
                Some(true),
                "CallableFunction",
            )?;
            return Ok(Some(TailCall::RecFlow(
                fun_proto,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }
        (
            _,
            ExtendsUseT(
                deref!(ExtendsUseTData {
                    use_op,
                    reason: _,
                    targs: try_ts,
                    chain: _,
                    true_t: t,
                    false_t: tc,
                }),
            ),
        ) if try_ts.is_empty() => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_types_error(t, tc, use_op.dupe(), None),
            )?;
        }
        // *********
        // * Match *
        // *********
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForMatchArg { .. },
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // A template literal indexer key is already a string, so it joins the key set unstringified.
        (TemplateLiteralT { .. }, GetKeysDictKeyT { reason, t_out, .. }) => {
            let key = dict_key_at_key_set(reason, l);
            rec_flow(cx, env, trace, (&key, t_out.as_ref()))?;
        }
        (TemplateLiteralT { reason, quasis, .. }, _) => {
            let reason = reason.dupe().replace_desc(None);
            let literal_kind = if quasis.iter().any(|q| !q.is_empty()) {
                Literal::Truthy
            } else {
                Literal::AnyLiteral
            };
            let str_t = Type::new(DefT(reason, DefT::new(StrGeneralT(literal_kind))));
            rec_flow(cx, env, trace, (&str_t, u))?;
        }
        // *******************************
        // * ToString abstract operation *
        // *******************************

        // ToStringT passes through strings unchanged, and flows a generic StrT otherwise
        (
            DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            ToStringT {
                orig_t: None,
                t_out,
                ..
            },
        ) => {
            rec_flow(cx, env, trace, (l, t_out))?;
        }
        (
            DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            ToStringT {
                orig_t: Some(t),
                t_out,
                ..
            },
        ) => {
            rec_flow(cx, env, trace, (t, t_out))?;
        }
        (_, ToStringT { reason, t_out, .. }) => {
            let str_mod = str_module_t::why(reason.dupe());
            rec_flow(cx, env, trace, (&str_mod, t_out))?;
        }
        // ***********************************
        // * The indexer half of a key set   *
        // ***********************************

        // A symbol-valued indexer key contributes to type-level `keyof` as that
        // same symbol type, and is left out of runtime key enumeration
        // (`Object.keys`) entirely, matching JavaScript.
        (
            DefT(_, deref!(UniqueSymbolT(_) | SymbolT)),
            GetKeysDictKeyT {
                reason,
                t_out,
                include_symbols,
            },
        ) => {
            if *include_symbols {
                let key = dict_key_at_key_set(reason, l);
                rec_flow(cx, env, trace, (&key, t_out.as_ref()))?;
            }
        }
        // A string indexer key is already a property key, so it joins the key set unstringified.
        (
            DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            GetKeysDictKeyT { reason, t_out, .. },
        ) => {
            let key = dict_key_at_key_set(reason, l);
            rec_flow(cx, env, trace, (&key, t_out.as_ref()))?;
        }
        // Every other key stringifies.
        (_, GetKeysDictKeyT { reason, t_out, .. }) => {
            rec_flow(
                cx,
                env,
                trace,
                (
                    l,
                    &UseT::new(ToStringT {
                        orig_t: None,
                        reason: reason.dupe(),
                        t_out: t_out.clone(),
                    }),
                ),
            )?;
        }
        // **********************
        // * Array library call *
        // **********************
        #[rustfmt::skip]
        (
            DefT(reason, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t,
                react_dro: Some(ReactDro(dro_loc, dro_type)),
                tuple_view,
                strictness_kind,
                literal,
                fresh,
            })))))),
            GetPropT(..) | SetPropT(..) | MethodT(..) | LookupT(..),
        ) => {
            match u.deref() {
                MethodT(deref!(MethodTData {
                    use_op,
                    reason: _,
                    prop_reason: method_reason,
                    propref: deref!(PropRef::Named { name, .. }),
                    method_action: _,
                })) if matches!(
                    name.as_str_opt(),
                    Some(
                        "fill"
                            | "pop"
                            | "push"
                            | "reverse"
                            | "shift"
                            | "sort"
                            | "splice"
                            | "unshift"
                    )
                ) =>
                {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: method_reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: VirtualUseOp::frame(FrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))), use_op.dupe()),
                        })),
                    )?;
                    let arr_no_dro = Type::new(DefT(
                        reason.dupe(),
                        DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                            elem_t: elem_t.dupe(),
                            react_dro: None,
                            tuple_view: tuple_view.clone(),
                            strictness_kind: *strictness_kind,
                            literal: *literal,
                            fresh: *fresh,
                        }))))),
                    ));
                    rec_flow(cx, env, trace, (&arr_no_dro, u))?;
                }
                GetPropT(deref!(data @ GetPropTData {
                    propref: deref!(PropRef::Named { name, .. }), ..
                })) if matches!(
                            name.as_str_opt(),
                            Some(
                                "fill"
                                    | "pop"
                                    | "push"
                                    | "reverse"
                                    | "shift"
                                    | "sort"
                                    | "splice"
                                    | "unshift"
                            )
                        ) =>
                {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: data.reason.loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: VirtualUseOp::frame(FrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))), data.use_op.dupe()),
                        })),
                    )?;
                    let arr_no_dro = Type::new(DefT(
                        reason.dupe(),
                        DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                            elem_t: elem_t.dupe(),
                            react_dro: None,
                            tuple_view: tuple_view.clone(),
                            strictness_kind: *strictness_kind,
                            literal: *literal,
                            fresh: *fresh,
                        }))))),
                    ));
                    rec_flow(cx, env, trace, (&arr_no_dro, u))?;
                }
                _ => {
                    let dro_elem = mk_react_dro(
                        cx,
                        unknown_use(),
                        ReactDro(dro_loc.dupe(), dro_type.clone()),
                        elem_t.dupe(),
                    );
                    let ro_arr = get_builtin_typeapp(
                        cx,
                        env,
                        reason,
                        Some(true),
                        "ReadonlyArray",
                        vec![dro_elem],
                    );
                    let u_mod = type_util::mod_use_op_of_use_t(
                        |use_op: &UseOp| {
                            VirtualUseOp::frame(FrameUseOp::ReactDeepReadOnly(Box::new((
                                    dro_loc.dupe(),
                                    dro_type.clone(),
                                ))), use_op.dupe())
                        },
                        u,
                    );
                    rec_flow(cx, env, trace, (&ro_arr, &u_mod))?;
                }
            }
        },
        #[rustfmt::skip]
        (
            DefT(reason, deref!(ArrT(deref!(ArrayAT(deref!(ArrayATData {
                elem_t, strictness_kind, ..
            })))))),
            GetPropT(..) | SetPropT(..) | MethodT(..) | LookupT(..),
        ) => {
            // The members are those of the builtin `Array` instance, with `this` being the array
            // type `T[]` of the receiver.
            let this_t = Type::new(DefT(
                reason.dupe(),
                DefT::new(ArrT(Rc::new(ArrayAT(Box::new(
                    ArrayATData {
                        react_dro: None,
                        elem_t: elem_t.dupe(),
                        tuple_view: None,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    },
                ))))),
            ));
            let arr_t = Type::new(ThisTypeAppT(Box::new(ThisTypeAppTData {
                reason: reason.dupe(),
                this_t,
                type_: flow_js_utils::lookup_builtin_type_with_env(cx, env, "Array", reason.dupe()),
                targs: Some(Rc::from([elem_t.dupe()])),
                kind: ThisTypeAppKind::Value,
            })));
            rec_flow(cx, env, trace, (&arr_t, u))?;
        }
        // *************************
        // * Tuple "length" access *
        // *************************
        #[rustfmt::skip]
        (
            DefT(reason, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
                arity, inexact, rest, ..
            })))))),
            GetPropT(deref!(data @ GetPropTData {
                propref: deref!(PropRef::Named { name, .. }), ..
            })),
        ) if name == &Name::new("length") => {
            flow_js_utils::get_prop_t_kit::on_array_length::<FlowJs>(
                cx,
                env,
                &trace,
                reason.dupe(),
                *inexact || rest.is_some(),
                *arity,
                data.reason.loc().dupe(),
            )?(cx, data.tout.dupe())?;
        }
        #[rustfmt::skip]
        (
            DefT(reason, deref!(ArrT(deref!(
                TupleAT(deref!(TupleATData {
                    elem_t, react_dro: Some(ReactDro(dro_loc, dro_type)), ..
                }))
                | ROArrayAT(deref!(ROArrayATData {
                    elem_t, react_dro: Some(ReactDro(dro_loc, dro_type)), ..
                }))
            )))),
            GetPropT(..) | SetPropT(..) | MethodT(..) | LookupT(..),
        ) => {
            let u_mod = type_util::mod_use_op_of_use_t(
                |use_op: &UseOp| {
                    VirtualUseOp::frame(FrameUseOp::ReactDeepReadOnly(Box::new((
                            dro_loc.dupe(),
                            dro_type.clone(),
                        ))), use_op.dupe())
                },
                u,
            );
            let dro_elem = mk_react_dro(
                cx,
                unknown_use(),
                ReactDro(dro_loc.dupe(), dro_type.clone()),
                elem_t.dupe(),
            );
            let ro_arr =
                get_builtin_typeapp(cx, env, reason, Some(true), "ReadonlyArray", vec![dro_elem]);
            rec_flow(cx, env, trace, (&ro_arr, &u_mod))?;
        }
        (
            DefT(reason, deref!(ArrT(arr @ deref!(TupleAT(..) | ROArrayAT(..))))),
            GetPropT(..) | SetPropT(..) | MethodT(..) | LookupT(..),
        ) => {
            let t = elemt_of_arrtype(arr);
            let ro_arr = get_builtin_typeapp(cx, env, reason, None, "ReadonlyArray", vec![t]);
            rec_flow(cx, env, trace, (&ro_arr, u))?;
        }
        // ***********************
        // * String library call *
        // ***********************
        (DefT(reason, deref!(StrGeneralT(_) | SingletonStrT { .. })), _)
            if primitive_promoting_use_t(u) =>
        {
            let string_t = helpers::get_builtin_type(cx, env, Some(trace), reason, None, "String")?;
            rec_flow(cx, env, trace, (&string_t, u))?;
        }
        // ***********************
        // * Number library call *
        // ***********************
        (DefT(reason, deref!(NumGeneralT(_) | SingletonNumT { .. })), _)
            if primitive_promoting_use_t(u) =>
        {
            let number_t = helpers::get_builtin_type(cx, env, Some(trace), reason, None, "Number")?;
            rec_flow(cx, env, trace, (&number_t, u))?;
        }
        // ************************
        // * Boolean library call *
        // ************************
        (DefT(reason, deref!(BoolGeneralT | SingletonBoolT { .. })), _)
            if primitive_promoting_use_t(u) =>
        {
            let bool_t = helpers::get_builtin_type(cx, env, Some(trace), reason, None, "Boolean")?;
            rec_flow(cx, env, trace, (&bool_t, u))?;
        }
        // ***********************
        // * BigInt library call *
        // ***********************
        (DefT(reason, deref!(BigIntGeneralT(_) | SingletonBigIntT { .. })), _)
            if primitive_promoting_use_t(u) =>
        {
            let bigint_t = helpers::get_builtin_type(cx, env, Some(trace), reason, None, "BigInt")?;
            rec_flow(cx, env, trace, (&bigint_t, u))?;
        }
        // ***********************
        // * Symbol library call *
        // ***********************
        (DefT(reason, deref!(SymbolT | UniqueSymbolT(_))), _) if primitive_promoting_use_t(u) => {
            let symbol_t = helpers::get_builtin_type(cx, env, Some(trace), reason, None, "Symbol")?;
            rec_flow(cx, env, trace, (&symbol_t, u))?;
        }
        // *****************************************************
        // * Nice error messages for mixed function refinement *
        // *****************************************************
        (
            DefT(lreason, deref!(MixedT(MixedFlavor::MixedFunction, _))),
            MethodT(..) | SetPropT(..) | GetPropT(..) | LookupT(..),
        ) => {
            let fun_proto = Type::new(FunProtoT(lreason.dupe()));
            rec_flow(cx, env, trace, (&fun_proto, u))?;
        }
        (
            DefT(_, deref!(MixedT(MixedFlavor::MixedFunction, _))),
            CallT(
                deref!(CallTData {
                    call_action: deref!(CallAction::ConcretizeCallee(tout)),
                    ..
                }),
            ),
        ) => {
            tout.add(l.dupe());
        }
        (
            DefT(lreason, deref!(MixedT(MixedFlavor::MixedFunction, _))),
            CallT(
                deref!(CallTData {
                    use_op,
                    reason: ureason,
                    ..
                }),
            ),
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: ureason.loc().dupe(),
                        kind: UpperKind::IncompatibleMixedCallT,
                    },
                    Some(use_op.dupe()),
                ),
            )?;
            let any = any_t::make(AnySource::AnyError(None), lreason.dupe());
            rec_flow(cx, env, trace, (&any, u))?;
        }
        // A type with no properties to look up does not have the property either, so it is
        // looked up in the next element of try_ts_on_failure, as at the end of a prototype chain.
        (_, LookupT(deref!(lookup))) if !lookup.try_ts_on_failure.is_empty() => {
            lookup_in_next_alternative(cx, env, trace, lookup)?;
        }
        (
            _,
            LookupT(
                deref!(LookupTData {
                    propref,
                    lookup_action,
                    ..
                }),
            ),
        ) => {
            default_resolve::default_resolve_touts(
                cx,
                &|cx: &mut Context<'cx>, l_inner, u_inner| {
                    rec_flow(cx, env, trace, (l_inner, u_inner))
                },
                None,
                env,
                reason_of_t(l).loc().dupe(),
                u,
            )?;
            let use_op = Some(use_op_of_lookup_action(lookup_action));
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EIncompatibleProp(Box::new(EIncompatiblePropData {
                    prop: name_of_propref(propref),
                    prop_loc: reason_of_propref(propref).loc().dupe(),
                    object: flow_js_utils::type_reference_with_reason_for_error(
                        l,
                        reason_of_t(l).dupe(),
                    ),
                    special: flow_js_utils::error_message_kind_of_lower(l),
                    use_op,
                })),
            )?;
        }
        // Super classes are collected too, so that subclasses of `Promise` are found
        (
            DefT(_, deref!(InstanceT(inst_t))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForUnusedPromiseCheck,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
            if !flow_js_utils::is_builtin_class_id("Promise", inst_t.inst.class_id.dupe(), cx) {
                rec_flow(cx, env, trace, (&inst_t.super_, u))?;
            }
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForUnusedPromiseCheck
                        | ConcretizationKind::ConcretizeAll,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // Applying a type that is not polymorphic is reported where the type application is
        // written, so expanding the application, or comparing it with another one, does not
        // report it again.
        (
            _,
            SpecializeT(
                deref!(SpecializeTData {
                    mode: SpecializeMode::Expand { targs: Some(_), .. },
                    ..
                }),
            )
            | ConcretizeTypeAppsT(..),
        ) => {
            default_resolve::default_resolve_touts(
                cx,
                &|cx: &mut Context<'cx>, l_inner, u_inner| {
                    rec_flow(cx, env, trace, (l_inner, u_inner))
                },
                None,
                env,
                reason_of_t(l).loc().dupe(),
                u,
            )?;
        }
        _ => {
            let use_op = use_op_of_use_t(u);
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: flow_js_utils::error_message_loc_of_upper(u),
                        kind: flow_js_utils::error_message_kind_of_upper(u),
                    },
                    use_op,
                ),
            )?;
            let resolve_callee = match u.deref() {
                CallT(..) => Some((reason_of_t(l).dupe(), vec![l.dupe()])),
                _ => None,
            };
            default_resolve::default_resolve_touts(
                cx,
                &|cx: &mut Context<'cx>, l_inner, u_inner| {
                    rec_flow(cx, env, trace, (l_inner, u_inner))
                },
                resolve_callee.as_ref(),
                env,
                reason_of_t(l).loc().dupe(),
                u,
            )?;
        }
    }
    Ok(None)
}
