/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeSet;
use std::collections::HashSet;
use std::collections::hash_map::Entry;
use std::rc::Rc;

use flow_typing_debug::verbose::print_sub_types_if_verbose;
use flow_typing_debug::verbose::print_types_if_verbose;
use flow_typing_errors::error_message::CallTypeArityCallee;
use flow_typing_errors::error_message::ECallTypeArityData;
use flow_typing_errors::error_message::EIncompatiblePropData;
use flow_typing_errors::error_message::EPropNotFoundInLookupData;
use flow_typing_errors::error_message::EPropNotReadableData;
use flow_typing_errors::error_message::EPropNotWritableData;
use flow_typing_errors::error_message::EnumInvalidMemberAccessData;
use flow_typing_errors::error_message::EnumMemberAccess;
use flow_typing_errors::error_message::EnumModificationData;
use flow_typing_errors::error_message::EnumReferenceData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_flow_common::concrete_type_eq;
use flow_typing_flow_common::flow_cache::flow_constraint::CacheLookup;
use flow_typing_flow_common::flow_js_utils::get_prop_t_kit::IndexerFallbackMode;
use flow_typing_flow_common::flow_js_utils::instantiation_kit::TypeArgCheck;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_flow_js_env::ReachedItem;
use flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck;
use flow_typing_implicit_instantiation_check::MethodOptionalChain;
use flow_typing_implicit_instantiation_check::Operation;
use flow_typing_type::type_::ArrType::*;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CallResultLoc;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::CalleeInstantiation;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ChainAlternative;
use flow_typing_type::type_::ChainLink;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner::*;
use flow_typing_type::type_::DestructorConditionalTypeData;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::ImplicitTypeParamLoc;
use flow_typing_type::type_::IndexerFallbackData;
use flow_typing_type::type_::LookupData;
use flow_typing_type::type_::LookupDefaultResult;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::NonstrictReturningData;
use flow_typing_type::type_::NullSource;
use flow_typing_type::type_::NullishFilter;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::Specialization;
use flow_typing_type::type_::SpecializeMode;
use flow_typing_type::type_::SpecializedCallee;
use flow_typing_type::type_::StandaloneCallThisData;
use flow_typing_type::type_::TestPropData;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisTypeAppKind;
use flow_typing_type::type_::ThisTypeAppTData;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeInner::*;
use flow_typing_type::type_::UseT;
use flow_typing_type::type_::UseTInner::*;
use flow_typing_type::type_::ValueReference;
use flow_typing_type::type_::concretize_seen::KeptIntersection;
use flow_typing_type::type_::inter_rep::InterRep;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;

use super::InstanceT;
use super::any_helpers::*;
use super::constraint_helpers::*;
use super::get_prop_helpers::*;
use super::helpers::mk_typeapp_instance_annot;
use super::helpers::*;
use super::instantiation_helpers::*;
use super::multi_arg_helpers::*;
use super::*;
use crate::check_polarity;
use crate::default_resolve;
use crate::implicit_instantiation;
use crate::react_kit;
use crate::speculation_kit;
use crate::tvar_resolver;

/// Tail call continuation for the trampoline in __flow.
///
/// In OCaml, certain calls in __flow_impl are in tail position and are
/// optimized by the compiler to reuse the stack frame. In Rust, we return
/// these as continuations for the trampoline to process iteratively.
enum TailCall {
    /// Replaces a tail call to `rec_flow()` (e.g. from EvalT, OpenT handlers):
    /// uses given trace, propagates LimitExceeded.
    RecFlow(Type, UseT, DepthTrace),
    /// Replaces a tail call to `rec_flow()` under a derived `FlowJsEnv` (e.g.
    /// after `type_app_expansion::push_unless_loop`). When `expanding_type_app`
    /// is `Some(app)`, `u` is a `ConcretizeT` and `app` stays on its
    /// `expanding_type_apps` stack until the trampoline returns.
    RecFlowInEnv {
        env: FlowJsEnv,
        l: Type,
        u: UseT,
        trace: DepthTrace,
        expanding_type_app: Option<Type>,
    },
}

struct ExpandingTypeAppGuard {
    first: Option<(UseT, usize)>,
    rest: Vec<(UseT, usize)>,
}

impl ExpandingTypeAppGuard {
    fn new() -> Self {
        Self {
            first: None,
            rest: Vec::new(),
        }
    }

    fn push(&mut self, u: &UseT, app: Type) {
        if let ConcretizeT(deref!(ConcretizeTData { seen, .. })) = u.deref() {
            seen.push_expanding_type_app(app);
            if let Some((last, count)) = self.rest.last_mut() {
                if last.ptr_eq(u) {
                    *count += 1;
                } else {
                    self.rest.push((u.dupe(), 1));
                }
            } else if let Some((first, count)) = self.first.as_mut() {
                if first.ptr_eq(u) {
                    *count += 1;
                } else {
                    self.rest.push((u.dupe(), 1));
                }
            } else {
                self.first = Some((u.dupe(), 1));
            }
        }
    }
}

impl Drop for ExpandingTypeAppGuard {
    fn drop(&mut self) {
        for (u, count) in self.rest.drain(..).rev() {
            if let ConcretizeT(deref!(ConcretizeTData { seen, .. })) = u.deref() {
                for _ in 0..count {
                    seen.pop_expanding_type_app();
                }
            }
        }
        if let Some((u, count)) = self.first.take()
            && let ConcretizeT(deref!(ConcretizeTData { seen, .. })) = u.deref()
        {
            for _ in 0..count {
                seen.pop_expanding_type_app();
            }
        }
    }
}

fn upper_operation_reason_or(u: &UseT, fallback: &Reason) -> Reason {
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

/// The properties a lookup ([LookupData]) has to resolve, each paired with the upper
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

/// Flows `l` into `u` from inside `trace`, or as a flow of its own without one.
pub(super) fn flow_in_trace<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    (l, u): (&Type, &UseT),
) -> Result<(), FlowJsException> {
    match trace {
        Some(trace) => rec_flow(cx, env, trace, (l, u)),
        None => helpers::flow(cx, env, (l, u)),
    }
}

/// Where `get_keys`, `to_string` and `flow_dict_key_to_keys` send each type they produce: it goes
/// on from the env and the trace it is produced under, with the use op of the use it goes into
/// (`None` for a use without one), as a flow of the type into that use would.
pub type FlowOut<'a, 'cx> = dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        Option<DepthTrace>,
        Option<&UseOp>,
        &Type,
    ) -> Result<(), FlowJsException>
    + 'a;

/// Sends to `keys`, as into a use with the use op `use_op`, what the index signature key
/// `dict_key` adds to the key set of `get_keys`. A string key or a template literal joins it as it
/// is, and so does a symbol key or a key set where it includes symbols. A key set gives its keys
/// where it does not, and a symbol key gives none. Every other key is converted to a string. Runs
/// as a flow from `trace` does: what the key adds goes to `keys` from inside it.
pub(super) fn flow_dict_key_to_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    dict_key: &Type,
    reason_op: &Reason,
    use_op: Option<&UseOp>,
    keys: &FlowOut<'_, 'cx>,
    include_symbols: bool,
) -> Result<(), FlowJsException> {
    let ts = helpers::possible_concrete_types_for_dict_key(
        cx,
        env,
        trace,
        include_symbols,
        reason_op,
        dict_key,
    )?;
    for key in &ts {
        flow_concrete_dict_key_to_keys(
            cx,
            env,
            trace,
            key,
            reason_op,
            use_op,
            keys,
            include_symbols,
        )?;
    }
    Ok(())
}

/// `flow_dict_key_to_keys` for a possible type `key` of the index signature key.
fn flow_concrete_dict_key_to_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    key: &Type,
    reason_op: &Reason,
    use_op: Option<&UseOp>,
    keys: &FlowOut<'_, 'cx>,
    include_symbols: bool,
) -> Result<(), FlowJsException> {
    let inner_trace = trace.map(DepthTrace::rec_trace);
    let member_keys =
        |cx: &mut Context<'cx>, env: &FlowJsEnv, member: &Type, use_op: Option<&UseOp>| {
            flow_concrete_dict_key_to_keys(
                cx,
                env,
                inner_trace,
                member,
                reason_op,
                use_op,
                keys,
                include_symbols,
            )
        };
    match key.deref() {
        DefT(_, deref!(UniqueSymbolT(_) | SymbolT)) => {
            if include_symbols {
                let key = dict_key_at_key_set(reason_op, key);
                keys(cx, env, inner_trace, use_op, &key)?;
            }
            Ok(())
        }
        DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })) | TemplateLiteralT { .. } => {
            let key = dict_key_at_key_set(reason_op, key);
            keys(cx, env, inner_trace, use_op, &key)
        }
        KeysT(_, _) => keys(cx, env, inner_trace, use_op, key),
        UnionT(_, rep) => flow_union_members(cx, env, key, rep, use_op, &member_keys),
        IntersectionT(_, rep) => {
            flow_intersection_members(cx, env, rep, reason_op, use_op, &member_keys)
        }
        // A generic or opaque key comes back with the keys its bound adds.
        _ if helpers::is_narrowed_bounded(cx, key) => keys(cx, env, inner_trace, use_op, key),
        _ => to_string(cx, env, inner_trace, reason_op, None, key, use_op, keys),
    }
}

/// Sends to `out`, as into a use with the use op `use_op`, the type `t` converted to a string: a
/// string as it is, or as the opaque type `orig_t` whose underlying type or supertype it is, a key
/// set as it is, and `string` for anything else. An opaque type whose underlying type or supertype
/// is known is converted through it, and a type known only through its bound keeps its identity,
/// with its bound converted. Runs as a flow from `trace` does: the string goes to `out` from inside
/// it.
pub(super) fn to_string<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    orig_t: Option<&Type>,
    t: &Type,
    use_op: Option<&UseOp>,
    out: &FlowOut<'_, 'cx>,
) -> Result<(), FlowJsException> {
    let ts = helpers::possible_concrete_types_for_to_string(cx, env, trace, orig_t, reason, t)?;
    for l in &ts {
        concrete_to_string(cx, env, trace, reason, orig_t, l, use_op, out)?;
    }
    Ok(())
}

/// `to_string` for a possible type `l` of the type converted.
fn concrete_to_string<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    orig_t: Option<&Type>,
    l: &Type,
    use_op: Option<&UseOp>,
    out: &FlowOut<'_, 'cx>,
) -> Result<(), FlowJsException> {
    let inner_trace = trace.map(DepthTrace::rec_trace);
    let member_to_string =
        |cx: &mut Context<'cx>, env: &FlowJsEnv, member: &Type, use_op: Option<&UseOp>| {
            concrete_to_string(cx, env, inner_trace, reason, orig_t, member, use_op, out)
        };
    match l.deref() {
        DefT(_, deref!(StrGeneralT(_) | SingletonStrT { .. })) => {
            out(cx, env, inner_trace, use_op, orig_t.unwrap_or(l))
        }
        KeysT(_, _) => out(cx, env, inner_trace, use_op, l),
        UnionT(_, rep) => flow_union_members(cx, env, l, rep, use_op, &member_to_string),
        IntersectionT(_, rep) => {
            flow_intersection_members(cx, env, rep, reason, use_op, &member_to_string)
        }
        _ if helpers::is_narrowed_bounded(cx, l) => out(cx, env, inner_trace, use_op, l),
        NominalT { nominal_type, .. }
            if let Some(t) = flow_js_utils::visible_underlying_t(cx, nominal_type) =>
        {
            to_string(cx, env, inner_trace, reason, Some(l), t, use_op, out)
        }
        NominalT { nominal_type, .. } if let Some(t) = nominal_type.upper_t.as_ref() => {
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || Narrowing::ToString(reason.dupe(), None),
                |cx| to_string(cx, env, inner_trace, reason, Some(l), t, use_op, out),
            )
        }
        _ => {
            let str_t = str_module_t::why(reason.dupe());
            out(cx, env, inner_trace, use_op, &str_t)
        }
    }
}

/// Runs `flow_member` with each member of the union `l`, as a union flowing into a use with the use
/// op `use_op` does. The members of a union of literals of one kind are taken alike: one member
/// goes first, and where it fails, only that failure is reported, at the union.
fn flow_union_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    l: &Type,
    rep: &union_rep::UnionRep,
    use_op: Option<&UseOp>,
    flow_member: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Type,
        Option<&UseOp>,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let representative = match rep.check_enum_with_tag() {
        Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
        _ => None,
    };
    if let Some(representative) = representative {
        match speculation_kit::try_singleton_custom_throw_on_failure(
            cx,
            env,
            Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                flow_member(cx, env, representative, use_op)
            }),
        ) {
            Err(FlowJsException::SpeculationSingletonError) => {
                let use_op = use_op.map(|use_op| {
                    flow_js_utils::union_representative_use_op(cx, l, representative, use_op.dupe())
                });
                return flow_member(cx, env, representative, use_op.as_ref());
            }
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }
    for member in rep.members_iter() {
        flow_member(cx, env, member, use_op)?;
    }
    Ok(())
}

/// Runs `flow_member` with the members of the intersection `rep` in turn, until it succeeds for
/// one, as an intersection flowing into a use with the use op `use_op` does.
fn flow_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    rep: &InterRep,
    reason_op: &Reason,
    use_op: Option<&UseOp>,
    flow_member: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Type,
        Option<&UseOp>,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let spec_use_op =
        use_op.map(|use_op| UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe()))));
    let cases: Vec<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
    > = rep
        .members_iter()
        .map(|member| {
            let spec_use_op = spec_use_op.dupe();
            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                flow_member(cx, env, member, spec_use_op.as_ref())
            }) as _
        })
        .collect();
    speculation_kit::try_custom(
        cx,
        env,
        use_op.duped(),
        None,
        None,
        reason_op.loc().dupe(),
        cases,
    )
}

/// Sends the keys of `t` to `keys`, as into a use with the use op `keys_use_op`. Type-level `keyof`
/// includes symbol keys, while runtime key enumeration (`Object.keys`) omits them, matching
/// JavaScript.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of a key set operation and of the use its keys go into"
)]
pub(super) fn get_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason_op: &Reason,
    use_op: &UseOp,
    t: &Type,
    keys_use_op: Option<&UseOp>,
    keys: &FlowOut<'_, 'cx>,
    include_symbols: bool,
) -> Result<(), FlowJsException> {
    let ts = helpers::possible_concrete_types_for_keys(
        cx,
        env,
        trace,
        use_op.dupe(),
        include_symbols,
        reason_op,
        t,
    )?;
    for l in &ts {
        match flow_js_utils::concrete_keys_of_t(
            cx,
            env,
            |cx, reason, t| {
                helpers::possible_concrete_types_for_inspection(cx, env, trace, reason, t)
            },
            reason_op,
            l,
            include_symbols,
        )? {
            flow_js_utils::ConcreteKeys::Sources { keylist, dict_keys } => {
                let union_t = type_util::union_of_ts(reason_op.dupe(), keylist, None);
                keys(cx, env, trace, keys_use_op, &union_t)?;
                for dict_key in dict_keys {
                    flow_dict_key_to_keys(
                        cx,
                        env,
                        trace,
                        &dict_key,
                        reason_op,
                        keys_use_op,
                        keys,
                        include_symbols,
                    )?;
                }
            }
            flow_js_utils::ConcreteKeys::Type(keys_t) => {
                keys(cx, env, trace, keys_use_op, &keys_t)?;
            }
            flow_js_utils::ConcreteKeys::Single(single) => {
                get_keys(
                    cx,
                    env,
                    trace,
                    reason_op,
                    use_op,
                    &single,
                    keys_use_op,
                    keys,
                    include_symbols,
                )?;
            }
            flow_js_utils::ConcreteKeys::Other => match l.deref() {
                // The type-level keys of a union are the keys of every member: the keys of one
                // member that a `keyof` upper bound of the whole union accepts.
                UnionT(_, rep) if include_symbols => {
                    let first = rep.members_iter().next().unwrap();
                    let first_keys = type_collector::TypeCollector::create();
                    get_keys(
                        cx,
                        env,
                        trace,
                        reason_op,
                        &unknown_use(),
                        first,
                        None,
                        &|cx, env, trace, _, key| {
                            for key in helpers::possible_concrete_types_for_inspection(
                                cx, env, trace, reason_op, key,
                            )? {
                                first_keys.add(key);
                            }
                            Ok(())
                        },
                        true,
                    )?;
                    let union_keys = Type::new(KeysT(reason_op.dupe(), l.dupe()));
                    let mut shared_keys = vec![];
                    for key in first_keys.collect_to_vec() {
                        if speculative_subtyping_succeeds(cx, env, &key, &union_keys)? {
                            shared_keys.push(key);
                        }
                    }
                    let union_t = type_util::union_of_ts(reason_op.dupe(), shared_keys, None);
                    keys(cx, env, trace, keys_use_op, &union_t)?;
                }
                // The runtime keys of a union are the keys of each of its members. Of a union of
                // literals that would all fail alike, a single member is tried first, and if it
                // fails only its error is reported.
                UnionT(_, rep) => {
                    let representative = match rep.check_enum_with_tag() {
                        Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                        _ => None,
                    };
                    let flowed_single = match representative {
                        None => false,
                        Some(representative) => {
                            match speculation_kit::try_singleton_custom_throw_on_failure(
                                cx,
                                env,
                                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                                    get_keys(
                                        cx,
                                        env,
                                        trace,
                                        reason_op,
                                        use_op,
                                        representative,
                                        keys_use_op,
                                        keys,
                                        include_symbols,
                                    )
                                }),
                            ) {
                                Err(FlowJsException::SpeculationSingletonError) => {
                                    let use_op = flow_js_utils::union_representative_use_op(
                                        cx,
                                        l,
                                        representative,
                                        use_op.dupe(),
                                    );
                                    get_keys(
                                        cx,
                                        env,
                                        trace,
                                        reason_op,
                                        &use_op,
                                        representative,
                                        keys_use_op,
                                        keys,
                                        include_symbols,
                                    )?;
                                    true
                                }
                                Ok(()) => false,
                                Err(e) => return Err(e),
                            }
                        }
                    };
                    if !flowed_single {
                        for member in rep.members_iter() {
                            get_keys(
                                cx,
                                env,
                                trace,
                                reason_op,
                                use_op,
                                member,
                                keys_use_op,
                                keys,
                                include_symbols,
                            )?;
                        }
                    }
                }
                // the keys of an intersection are the keys of all its members; a member, or a
                // possible type of a member, that is not an object has none
                IntersectionT(_, rep) => {
                    let reason = reason_op
                        .dupe()
                        .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
                    let mut member_keys = vec![];
                    for t in rep.members_iter() {
                        let Some(t) = object_part_of_member(cx, env, trace, &reason, t)? else {
                            continue;
                        };
                        member_keys.push(tvar_resolver::collect_and_fully_resolve_where(
                            cx,
                            reason.dupe(),
                            |cx, tout| {
                                get_keys(
                                    cx,
                                    env,
                                    trace,
                                    &reason,
                                    use_op,
                                    &t,
                                    None,
                                    &|_, _, _, _, key| {
                                        tout.add_including_empty(key.dupe());
                                        Ok(())
                                    },
                                    include_symbols,
                                )
                            },
                        )?);
                    }
                    let union_t = type_util::union_of_ts(reason_op.dupe(), member_keys, None);
                    keys(cx, env, trace, keys_use_op, &union_t)?;
                }
                GenericT(_) | NominalT { .. }
                    if include_symbols
                        && let Some(generic_keys) =
                            helpers::keys_of_type_param(cx, env, trace, reason_op, l)? =>
                {
                    keys(cx, env, trace, keys_use_op, &generic_keys)?;
                }
                _ => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::incompatible_type_error(
                            l,
                            IncompatibleUpperData {
                                loc: reason_op.loc().dupe(),
                                kind: UpperKind::IncompatibleGetKeysT,
                            },
                            Some(use_op.dupe()),
                        ),
                    )?;
                }
            },
        }
    }
    Ok(())
}

/// Checks that `key` is a key of `t`: a property or an index signature key of each type `t` may
/// be, where a member of an intersection that has it is enough. With `repos_reason`, each type `t`
/// may be is repositioned there first, as where `t` is used.
pub(super) fn has_own_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason_op: &Reason,
    repos_reason: Option<&Reason>,
    t: &Type,
    key: &Type,
) -> Result<(), FlowJsException> {
    let ts = helpers::possible_concrete_types_for_has_own_prop(
        cx,
        env,
        Some(trace),
        use_op.dupe(),
        reason_op,
        t,
    )?;
    for l in &ts {
        let l = &match repos_reason {
            Some(repos_reason) => {
                helpers::reposition_reason(cx, env, Some(trace), repos_reason, false, l)?
            }
            None => l.dupe(),
        };
        match l.deref() {
            DefT(reason_o, deref!(ObjT(obj))) => {
                let (prop_ids, dict_keys) = flow_js_utils::key_sources_of_obj_t(
                    |reason, t| {
                        helpers::possible_concrete_types_for_inspection(
                            cx,
                            env,
                            Some(trace),
                            reason,
                            t,
                        )
                    },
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
                            ErrorMessage::EPropNotFoundInLookup(Box::new(
                                EPropNotFoundInLookupData {
                                    prop_name: prop,
                                    prop_loc: reason_op.loc().dupe(),
                                    object: flow_js_utils::type_reference_with_reason_for_error(
                                        l,
                                        reason_o.dupe(),
                                    ),
                                    use_op: use_op.dupe(),
                                    suggestion,
                                },
                            ))
                        } else {
                            let keys =
                                Type::new(KeysT(reason_o.dupe().replace_desc_new(None), l.dupe()));
                            flow_js_utils::incompatible_types_error(key, &keys, use_op.dupe(), None)
                        };
                        flow_js_utils::add_output_with_env(cx, env, err)?;
                    }
                }
            }
            DefT(reason_o, deref!(InstanceT(instance_t)))
                if let Some(x) = match key.deref() {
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
                    |cx, reason, t| {
                        helpers::possible_concrete_types_for_inspection(
                            cx,
                            env,
                            Some(trace),
                            reason,
                            t,
                        )
                    },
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
            DefT(reason_o, deref!(InstanceT(instance_t))) => {
                let (_, dict_keys) = flow_js_utils::key_sources_of_instance_t(
                    cx,
                    |cx, reason, t| {
                        helpers::possible_concrete_types_for_inspection(
                            cx,
                            env,
                            Some(trace),
                            reason,
                            t,
                        )
                    },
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
                    // A key that cannot spell a property name is not a missing property, it is
                    // not a key at all.
                    let dropped = drop_generic(key.dupe());
                    let names_a_prop = match dropped.deref() {
                        DefT(
                            _,
                            deref!(SingletonStrT { .. } | StrGeneralT(_) | NumericStrKeyT(_)),
                        ) => true,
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
                        let keys =
                            Type::new(KeysT(reason_o.dupe().replace_desc_new(None), l.dupe()));
                        flow_js_utils::incompatible_types_error(key, &keys, use_op.dupe(), None)
                    };
                    flow_js_utils::add_output_with_env(cx, env, err)?;
                }
            }
            // AnyT has every prop
            AnyT(_, _) | PlaceholderT(_) => {}
            // A member of an intersection that has the key is enough.
            IntersectionT(_, rep) => {
                let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        let spec_use_op = spec_use_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            has_own_prop(cx, env, trace, &spec_use_op, reason_op, None, member, key)
                        }) as _
                    })
                    .collect();
                speculation_kit::try_custom(
                    cx,
                    env,
                    Some(use_op.dupe()),
                    None,
                    None,
                    reason_op.loc().dupe(),
                    cases,
                )?;
            }
            // A key is a key of a generic whose keys are a generic of their own if it is one of
            // those.
            GenericT(_) | NominalT { .. }
                if let Some(keys) =
                    helpers::keys_of_type_param(cx, env, Some(trace), reason_of_t(l), l)? =>
            {
                rec_flow_t(cx, env, trace, use_op.dupe(), (key, &keys))?;
            }
            _ => {
                let prop = match key.deref() {
                    DefT(_, deref!(SingletonStrT { value, .. }))
                    | GenericT(
                        deref!(GenericTData {
                            bound: deref!(DefT(_, deref!(SingletonStrT { value, .. }))),
                            ..
                        }),
                    ) => Some(Name::new(value.dupe())),
                    _ => None,
                };
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        l,
                        IncompatibleUpperData {
                            loc: reason_op.loc().dupe(),
                            kind: UpperKind::IncompatibleHasOwnPropT(reason_op.loc().dupe(), prop),
                        },
                        Some(use_op.dupe()),
                    ),
                )?;
            }
        }
    }
    Ok(())
}

/// Runs `flow_keys`, which flows to `u` the keys of the key sets in `l`, unless they are already
/// flowing there: a key set can reach itself through an index signature key
/// (`type T = {[k: keyof T]: number}`, `type T = {[k: keyof (T & {x: 1})]: number}`).
fn unless_keys_flowing<'cx>(
    cx: &mut Context<'cx>,
    l: &Type,
    u: &UseT,
    flow_keys: impl FnOnce(&mut Context<'cx>) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let uses = cx.key_set_flows_mut().entry(l.dupe()).or_default();
    if uses.iter().any(|flowing| flowing.ptr_eq(u)) {
        return Ok(());
    }
    uses.push(u.dupe());
    let result = flow_keys(cx);
    if let Entry::Occupied(mut uses) = cx.key_set_flows_mut().entry(l.dupe()) {
        uses.get_mut().pop();
        if uses.get().is_empty() {
            uses.remove();
        }
    }
    result
}

/// Flows the keys of `o`, the object of the key set `l`, to `u`, unless they are already flowing
/// there. Kept out of line, so that its frame is not on the stack of every flow.
#[inline(never)]
fn flow_keys_to_use<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    o: &Type,
    u: &UseT,
) -> Result<(), FlowJsException> {
    let use_op = type_util::use_op_of_use_t(u);
    unless_keys_flowing(cx, l, u, |cx| {
        get_keys(
            cx,
            env,
            Some(trace),
            reason,
            &use_op.dupe().unwrap_or_else(unknown_use),
            o,
            use_op.as_ref(),
            &|cx, env, trace, use_op, key| {
                let u = match use_op {
                    Some(use_op) => type_util::mod_use_op_of_use_t(|_| use_op.dupe(), u),
                    None => u.dupe(),
                };
                flow_in_trace(cx, env, trace, (key, &u))
            },
            true,
        )
    })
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
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<bool, FlowJsException> {
    Ok(match t.deref() {
        GenericT(deref!(GenericTData { bound, .. })) => {
            let bounds =
                helpers::possible_concrete_types_for_inspection(cx, env, trace, reason, bound)?;
            let mut not_object = !bounds.is_empty();
            for bound in &bounds {
                not_object = not_object && is_not_object(cx, env, trace, reason, bound)?;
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
                    | TsVoidT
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

/// Reads the property of `obj` that the conditional test `data` reads (`if (o.p)`). Such a read
/// is non-strict: a property missing from the object is not an error, and the test records under
/// `data.id` whether the property was found. `obj` is concretized as these reads took it, and each
/// of its possible types is read where it was reached, as a use flowing in its place would be.
/// Under `trace` the read is part of the flow that runs it; without one it is a flow of its own,
/// which reports reaching the recursion limit at the read.
pub(super) fn test_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    obj: &Type,
    data: &TestPropData<Cx>,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match test_prop(cx, env, Some(DepthTrace::dummy_trace()), obj, data) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&data.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(data.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForTestProp(data.use_op.dupe()),
        cx,
        env,
        trace,
        &data.reason,
        obj,
        |cx, reached| {
            let use_op = reached.use_op.as_ref().unwrap_or(&data.use_op);
            test_prop_at(cx, &reached.env, reached.trace, use_op, &reached.t, data)
        },
    )
}

/// `test_prop` on `l`, a possible type of the object, under the env where it was reached and the
/// use_op `use_op` the concretization reached it with.
///
/// Such tests are always non-strict, in that we don't immediately report an error if the property
/// is not found not in the object type. Instead, if the property is not found, we control the
/// result type of the read based on the flags on the object type. For exact object types, the
/// result type is `void`; otherwise, it is "unknown". Indeed, if the property is not found in an
/// exact object type, we can be sure it won't exist at run time, so the read will return
/// undefined; but for other object types, the property *might* exist at run time, and since we
/// don't know what the type of the property would be, we set things up so that the result of the
/// read cannot be used in any interesting way.
fn test_prop_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    l: &Type,
    data: &TestPropData<Cx>,
) -> Result<(), FlowJsException> {
    let TestPropData {
        use_op: _,
        reason: reason_op,
        id,
        propref,
        tout,
        hint,
    } = data;
    let strictness_kind = cx.type_strictness_kind();
    let get_prop_data = |id: Option<i32>| GetPropTData {
        use_op: use_op.dupe(),
        reason: reason_op.dupe(),
        id,
        from_annot: false,
        skip_optional: false,
        propref: propref.clone(),
        tout: tout.clone(),
        hint: hint.clone(),
        strictness_kind,
    };
    match l.deref() {
        DefT(_, deref!(EnumObjectT { .. })) => {
            get_prop(cx, env, Some(trace), l, &get_prop_data(None))
        }
        // The wildcard case below looks the property up. This is unfortunate, because a lookup
        // is designed to terminate (successfully) on NullT, but property accesses on null should
        // be type errors. Ideally, we should prevent lookups from being syntax-driven, in order
        // to preserve the delicate invariants that surround them.
        DefT(_, deref!(NullT(_) | VoidT(_) | TsVoidT)) => {
            get_prop(cx, env, Some(trace), l, &get_prop_data(Some(*id)))
        }
        // Special-case property tests of definitely non-null/non-void values to return mixed and
        // treat them as a hit.
        DefT(
            r,
            deref!(MixedT(
                MixedFlavor::MixedTruthy | MixedFlavor::MixedNonMaybe,
                _
            )),
        ) => {
            cx.test_prop_hit(*id);
            tout.add(mixed_t::make(r.dupe()));
            Ok(())
        }
        _ if matches!(&**propref, PropRef::Named { name, .. } if name == &Name::new("constructor")) => {
            get_prop(cx, env, Some(trace), l, &get_prop_data(Some(*id)))
        }
        _ => {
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
            lookup(
                cx,
                env,
                trace,
                l,
                &LookupData {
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
                    strictness_kind: cx.type_strictness_kind(),
                },
            )
        }
    }
}

/// Does the property write `data` on `obj`: an assignment `o.p = v` or a deletion `delete o.p`.
/// `obj` is concretized as these writes took it, and each of its possible types is written where
/// it was reached, as a use flowing in its place would be. Under `trace` the write is part of the
/// flow that runs it; without one it is a flow of its own, which reports reaching the recursion
/// limit at the write.
pub(super) fn set_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    obj: &Type,
    data: &SetPropData,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match set_prop(cx, env, Some(DepthTrace::dummy_trace()), obj, data) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&data.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(data.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForSetProp(data.use_op.dupe()),
        cx,
        env,
        trace,
        &data.reason,
        obj,
        |cx,
         Reached {
             t,
             env,
             trace,
             use_op,
         }| match use_op {
            Some(use_op) => set_prop_at(
                cx,
                &env,
                trace,
                &t,
                &SetPropData {
                    use_op,
                    ..data.clone()
                },
            ),
            None => set_prop_at(cx, &env, trace, &t, data),
        },
    )
}

/// `set_prop` on `l`, a possible type of the object, under the env where it was reached.
fn set_prop_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    data: &SetPropData,
) -> Result<(), FlowJsException> {
    let SetPropData {
        use_op,
        reason: reason_op,
        propref,
        mode,
        write_ctx,
        tin,
        prop_tout,
    } = data;
    let under_react_dro = |ReactDro(dro_loc, dro_type): &ReactDro| SetPropData {
        use_op: UseOp::frame(
            VirtualFrameUseOp::ReactDeepReadOnly(Box::new((dro_loc.dupe(), dro_type.clone()))),
            use_op.dupe(),
        ),
        ..data.clone()
    };
    match l.deref() {
        // A deep read-only map or set is written as a read-only one, under the frame of its deep
        // read-only.
        DefT(r, deref!(InstanceT(instance)))
            if let Some(dro) = instance.inst.inst_react_dro.as_ref()
                && let Some(read_only) =
                    read_only_collection_of_react_dro(cx, env, r, &instance.inst, dro) =>
        {
            set_prop(cx, env, Some(trace), &read_only, &under_react_dro(dro))
        }
        DefT(_, deref!(InstanceT(inst_t)))
            if let Some(dro) = inst_t.inst.inst_react_dro.as_ref()
                && !flow_js_utils::is_exception_to_react_dro(propref) =>
        {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropNotWritable(Box::new(EPropNotWritableData {
                    prop_loc: type_util::reason_of_propref(propref).loc().dupe(),
                    prop_name: name_of_propref(propref),
                    use_op: under_react_dro(dro).use_op,
                })),
            )
        }
        DefT(_, deref!(InstanceT(_))) => {
            let lookup_action = LookupAction::WriteProp(Box::new(WritePropData {
                use_op: use_op.dupe(),
                obj_t: l.dupe(),
                prop_tout: prop_tout.as_ref().map(|t| t.dupe()),
                tin: tin.dupe(),
                write_ctx: *write_ctx,
                mode: *mode,
            }));
            let method_accessible = true;
            let strictness_kind = cx.type_strictness_kind();
            let lookup_kind = instance_lookup_kind(
                cx,
                reason_op,
                method_accessible,
                l,
                propref,
                lookup_action.clone(),
                strictness_kind,
            );
            lookup(
                cx,
                env,
                trace,
                l,
                &LookupData {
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
                    strictness_kind: cx.type_strictness_kind(),
                },
            )
        }
        // o.x = ... has the additional effect of o[_] = ...
        DefT(_, deref!(ObjT(o)))
            if flow_js_utils::obj_is_readonlyish(o)
                && !flow_js_utils::is_exception_to_react_dro(propref) =>
        {
            let use_op = match &o.flags.react_dro {
                Some(dro) => under_react_dro(dro).use_op,
                None => use_op.dupe(),
            };
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EPropNotWritable(Box::new(EPropNotWritableData {
                    prop_loc: type_util::reason_of_propref(propref).loc().dupe(),
                    prop_name: name_of_propref(propref),
                    use_op,
                })),
            )
        }
        DefT(reason_obj, deref!(ObjT(o))) => write_obj_prop(
            cx, env, trace, use_op, mode, o, propref, reason_obj, reason_op, tin, prop_tout,
        ),
        // Since we don't know the type of the prop, use AnyT.
        AnyT(_, _) | PlaceholderT(_) => {
            let any = flow_js_utils::untyped_any_result(l, reason_op.dupe());
            if let Some(prop_tout) = prop_tout {
                prop_tout.add(any.dupe());
            }
            rec_flow_t(cx, env, trace, use_op.dupe(), (tin, &any))
        }
        DefT(_, deref!(ArrT(_))) if matches!(&**propref, PropRef::Named { name, .. } if name.matches_str("constructor")) => {
            Ok(())
        }
        // The members of an array are those of the builtin `Array` instance, with `this` being the
        // array type `T[]` of the receiver, and those of a tuple or a read-only array are those of
        // a `ReadonlyArray`. A deep read-only array is written as a `ReadonlyArray` of deep
        // read-only elements, under the frame of its deep read-only.
        DefT(reason, deref!(ArrT(arr))) => {
            let (members, data) = match arr.deref() {
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        react_dro: Some(dro),
                        ..
                    }),
                )
                | TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        react_dro: Some(dro),
                        ..
                    }),
                )
                | ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t,
                        react_dro: Some(dro),
                        ..
                    }),
                ) => {
                    let elem_t = mk_react_dro(cx, unknown_use(), dro.clone(), elem_t.dupe());
                    let ro_arr = get_builtin_typeapp(
                        cx,
                        env,
                        reason,
                        Some(true),
                        "ReadonlyArray",
                        vec![elem_t],
                    );
                    (ro_arr, under_react_dro(dro))
                }
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        strictness_kind,
                        ..
                    }),
                ) => {
                    let this_t = Type::new(DefT(
                        reason.dupe(),
                        DefT::new(ArrT(Rc::new(ArrayAT(Box::new(ArrayATData {
                            react_dro: None,
                            elem_t: elem_t.dupe(),
                            tuple_view: None,
                            strictness_kind: *strictness_kind,
                            literal: ArrLiteral::NonLiteral,
                            fresh: false,
                        }))))),
                    ));
                    let arr_t = Type::new(ThisTypeAppT(Box::new(ThisTypeAppTData {
                        reason: reason.dupe(),
                        this_t,
                        type_: flow_js_utils::lookup_builtin_type_with_env(
                            cx,
                            env,
                            "Array",
                            reason.dupe(),
                        ),
                        targs: Some(Rc::from([elem_t.dupe()])),
                        kind: ThisTypeAppKind::Value,
                    })));
                    (arr_t, data.clone())
                }
                TupleAT(..) | ROArrayAT(..) => {
                    let t = elemt_of_arrtype(arr);
                    let ro_arr =
                        get_builtin_typeapp(cx, env, reason, None, "ReadonlyArray", vec![t]);
                    (ro_arr, data.clone())
                }
            };
            set_prop(cx, env, Some(trace), &members, &data)
        }
        DefT(_, deref!(EnumObjectT { enum_info, .. })) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumModification(Box::new(
                    EnumModificationData {
                        loc: reason_op.loc().dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            if let Some(prop_tout) = prop_tout {
                prop_tout.add(any_t::error(reason_op.dupe()));
            }
            Ok(())
        }
        IntersectionT(_, rep) => set_prop_on_members(cx, env, trace, l, rep, data),
        // A union here is a union of literals of one kind, which would all fail alike: a single
        // member is tried first, and if it fails only its error is reported.
        UnionT(_, rep) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            if let Some(representative) = representative {
                let spec_data = SetPropData {
                    use_op: UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe()))),
                    ..data.clone()
                };
                match speculation_kit::try_singleton_custom_throw_on_failure(
                    cx,
                    env,
                    Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        set_prop(cx, env, Some(trace), representative, &spec_data)
                    }),
                ) {
                    Err(FlowJsException::SpeculationSingletonError) => {
                        let data = SetPropData {
                            use_op: flow_js_utils::union_representative_use_op(
                                cx,
                                l,
                                representative,
                                use_op.dupe(),
                            ),
                            ..data.clone()
                        };
                        return set_prop(cx, env, Some(trace), representative, &data);
                    }
                    Ok(()) => {}
                    Err(e) => return Err(e),
                }
            }
            for member in rep.members_iter() {
                set_prop(cx, env, Some(trace), member, data)?;
            }
            Ok(())
        }
        _ => {
            let prop_loc = match &**propref {
                PropRef::Named { reason, .. }
                | PropRef::Constructor(reason)
                | PropRef::Computed { reason, .. } => reason.loc().dupe(),
            };
            let prop_name = match &**propref {
                PropRef::Named { .. } | PropRef::Constructor(_) => name_of_propref(propref),
                PropRef::Computed { .. } => None,
            };
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: reason_op.loc().dupe(),
                        kind: UpperKind::IncompatibleSetPropT(prop_loc, prop_name),
                    },
                    Some(use_op.dupe()),
                ),
            )?;
            default_resolve::default_resolve_set_prop(reason_of_t(l).loc().dupe(), data);
            Ok(())
        }
    }
}

/// `set_prop` on the intersection `obj`, kept whole with its members `rep`: the write holds for
/// `obj` if it holds for one of its members, and goes through the first that it holds for. Each
/// member is written from where the intersection was reached, and what a member collects is kept
/// only if the write holds for that member.
fn set_prop_on_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    obj: &Type,
    rep: &InterRep,
    data: &SetPropData,
) -> Result<(), FlowJsException> {
    let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(data.use_op.dupe())));
    let cases: Vec<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
    > = rep
        .members_iter()
        .map(|member| {
            let member_data = SetPropData {
                use_op: spec_use_op.dupe(),
                prop_tout: data
                    .prop_tout
                    .as_ref()
                    .map(|_| type_collector::TypeCollector::create()),
                ..data.clone()
            };
            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                set_prop(cx, env, Some(trace), member, &member_data)?;
                if let (Some(member_tout), Some(prop_tout)) =
                    (&member_data.prop_tout, &data.prop_tout)
                {
                    (member_tout.collect_to_vec().into_iter()).for_each(|t| prop_tout.add(t));
                }
                Ok(())
            }) as _
        })
        .collect();
    let resolve_loc = reason_of_t(obj).loc().dupe();
    speculation_kit::try_custom(
        cx,
        env,
        Some(data.use_op.dupe()),
        None,
        Some(Box::new(move |_: &mut Context<'cx>, _: &FlowJsEnv| {
            default_resolve::default_resolve_set_prop(resolve_loc, data);
            Ok(())
        })),
        data.reason.loc().dupe(),
        cases,
    )
}

/// Does `action` on the element of `obj` at `key`: a read `o[k]`, a write `o[k] = v` or a call
/// `o[k](...)`. `obj` is concretized as these accesses took it, and each of its possible types is
/// accessed where it was reached, as a use flowing in its place would be. Under `trace` the access
/// is part of the flow that runs it; without one it is a flow of its own, which reports reaching
/// the recursion limit at the access.
pub(super) fn elem_access<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    key: &Type,
    obj: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match elem_access_in_trace(
            cx,
            env,
            DepthTrace::unit_trace(),
            use_op,
            reason,
            key_loc,
            key,
            obj,
            action,
        ) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru =
                    flow_js_utils::primary_reason_of_use_op(use_op).unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(use_op.dupe()))
            }
            result => result,
        };
    };
    elem_access_in_trace(
        cx,
        env,
        DepthTrace::rec_trace(trace),
        use_op,
        reason,
        key_loc,
        key,
        obj,
        action,
    )
}

/// `elem_access` at the depth `trace`.
fn elem_access_in_trace<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    key: &Type,
    obj: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    let (kind, concretization_reason) = match action {
        ElemAction::ReadElem(..) => (
            ConcretizationKind::ConcretizeForGetElem(use_op.dupe()),
            reason,
        ),
        ElemAction::WriteElem(..) => (
            ConcretizationKind::ConcretizeForSetElem(use_op.dupe()),
            reason,
        ),
        ElemAction::CallElem(reason_call, _) => {
            (ConcretizationKind::ConcretizeForCallElem, reason_call)
        }
    };
    helpers::for_each_reached_concrete_type(
        kind,
        cx,
        env,
        trace,
        concretization_reason,
        obj,
        |cx, reached| {
            let use_op = reached.use_op.as_ref().unwrap_or(use_op);
            elem_access_at(
                cx,
                &reached.env,
                reached.trace,
                use_op,
                reason,
                key_loc,
                key,
                &reached.t,
                action,
            )
        },
    )
}

/// `elem_access` on `l`, a possible type of the object, under the env where it was reached.
fn elem_access_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    key: &Type,
    l: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    match (l.deref(), action) {
        // Reading one of the keys of a generic bounded by `mixed` gives a value of it, which can be
        // anything.
        (
            GenericT(_) | NominalT { .. },
            ElemAction::ReadElem(deref!(ReadElemData { tout, .. })),
        ) if let Some((bounded_reason, bound, _)) = flow_js_utils::as_bounded(cx, l)
            && let DefT(_, deref!(MixedT(..))) = bound.deref()
            && let Some(keys) =
                helpers::keys_of_type_param(cx, env, Some(trace), bounded_reason, l)? =>
        {
            rec_flow_t(cx, env, trace, use_op.dupe(), (key, &keys))?;
            tout.add(mixed_t::make(reason.dupe()));
        }
        // Strings may have their characters read.
        (
            DefT(reason_s, deref!(StrGeneralT(_) | SingletonStrT { .. })),
            ElemAction::ReadElem(deref!(ReadElemData { tout, .. })),
        ) => {
            rec_flow_t(
                cx,
                env,
                trace,
                use_op.dupe(),
                (key, &num_module_t::why(reason_s.dupe())),
            )?;
            tout.add(str_module_t::why(reason.dupe()));
        }
        // A deep read-only map or set is accessed as a read-only one, under the frame of its deep
        // read-only.
        (DefT(r, deref!(InstanceT(instance))), _)
            if let Some(dro) = instance.inst.inst_react_dro.as_ref()
                && let Some(read_only) =
                    read_only_collection_of_react_dro(cx, env, r, &instance.inst, dro) =>
        {
            let use_op = map_elem_object_use_op(action, use_op, |use_op| {
                UseOp::frame(
                    VirtualFrameUseOp::ReactDeepReadOnly(Box::new((dro.0.dupe(), dro.1.clone()))),
                    use_op,
                )
            });
            elem_access_in_trace(
                cx, env, trace, &use_op, reason, key_loc, key, &read_only, action,
            )?;
        }
        (DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_))) | AnyT(_, _) | PlaceholderT(_), _)
        | (DefT(_, deref!(ClassT(_))), ElemAction::CallElem(..)) => {
            elem(cx, env, trace, use_op, reason, key_loc, key, l, action)?;
        }
        (
            DefT(_, deref!(EnumObjectT { enum_info, .. })),
            ElemAction::ReadElem(
                deref!(ReadElemData {
                    fallback_loc,
                    tout,
                    ..
                }),
            ),
        ) => {
            let member_loc = key_loc
                .or(fallback_loc.as_ref())
                .unwrap_or_else(|| loc_of_t(key))
                .dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumInvalidMemberAccess(Box::new(
                    EnumInvalidMemberAccessData {
                        member: EnumMemberAccess::Computed(
                            flow_js_utils::type_reference_at_loc_for_error(key, member_loc.dupe()),
                        ),
                        member_loc: member_loc.dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
            tout.add(any_t::error(Reason::new(None, member_loc)));
        }
        (DefT(_, deref!(EnumObjectT { enum_info, .. })), ElemAction::WriteElem(..)) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::EEnumError(EnumErrorKind::EnumModification(Box::new(
                    EnumModificationData {
                        loc: reason.loc().dupe(),
                        enum_: EnumReferenceData {
                            loc: type_util::ref_loc_of_t(l).dupe(),
                            name: enum_info.enum_name().map(Dupe::dupe),
                        },
                    },
                ))),
            )?;
        }
        // An element of an intersection is read key by key, so a union key such as
        // `keyof (A & B)` reads each of its keys from the members that have it.
        (IntersectionT(_, _), ElemAction::ReadElem(..)) => {
            elem(cx, env, trace, use_op, reason, key_loc, key, l, action)?;
        }
        (IntersectionT(_, rep), _) => {
            elem_access_on_members(cx, env, trace, use_op, reason, key_loc, key, l, rep, action)?;
        }
        // A member of a kept intersection that concretized to nothing, such as one cut off where it
        // expands back into its intersection, has no element to access.
        (DefT(_, deref!(EmptyT)), _) => {}
        // A union here is a union of literals kept whole, or a member of a kept intersection, whose
        // own kept intersections have their members concretized already. Of a union of literals
        // that would all fail alike, a single member is tried first, and if it fails only its error
        // is reported.
        (UnionT(_, rep), _) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            let flowed_single = match representative {
                None => false,
                Some(representative) => {
                    let spec_use_op = map_elem_object_use_op(action, use_op, |use_op| {
                        UseOp::op(RootUseOp::Speculation(Arc::new(use_op)))
                    });
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            elem_access_in_trace(
                                cx,
                                env,
                                trace,
                                &spec_use_op,
                                reason,
                                key_loc,
                                key,
                                representative,
                                action,
                            )
                        }),
                    ) {
                        Err(FlowJsException::SpeculationSingletonError) => {
                            let use_op = map_elem_object_use_op(action, use_op, |use_op| {
                                flow_js_utils::union_representative_use_op(
                                    cx,
                                    l,
                                    representative,
                                    use_op,
                                )
                            });
                            elem_access_in_trace(
                                cx,
                                env,
                                trace,
                                &use_op,
                                reason,
                                key_loc,
                                key,
                                representative,
                                action,
                            )?;
                            true
                        }
                        Ok(()) => false,
                        Err(e) => return Err(e),
                    }
                }
            };
            if !flowed_single {
                for member in rep.members_iter() {
                    match member.deref() {
                        IntersectionT(..) => elem_access_at(
                            cx, env, trace, use_op, reason, key_loc, key, member, action,
                        )?,
                        _ => elem_access_in_trace(
                            cx, env, trace, use_op, reason, key_loc, key, member, action,
                        )?,
                    }
                }
            }
        }
        _ => {
            let key_loc = key_loc.unwrap_or_else(|| loc_of_t(key)).dupe();
            let (loc, kind) = match action {
                ElemAction::ReadElem(..) => {
                    (reason.loc(), UpperKind::IncompatibleGetElemT(key_loc))
                }
                ElemAction::WriteElem(..) => {
                    (reason.loc(), UpperKind::IncompatibleSetElemT(key_loc))
                }
                ElemAction::CallElem(reason_call, _) => {
                    (reason_call.loc(), UpperKind::IncompatibleCallElemT(key_loc))
                }
            };
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: loc.dupe(),
                        kind,
                    },
                    elem_object_use_op(action, use_op),
                ),
            )?;
            default_resolve::default_resolve_elem_action(
                env,
                None,
                reason_of_t(l).loc().dupe(),
                action,
            );
        }
    }
    Ok(())
}

/// `elem_access` on the intersection `obj`, kept whole with its members `rep` concretized where it
/// stands: the access holds for `obj` if it holds for one of its members, and goes through the
/// first that it holds for. What a member reads is kept only if the access holds for that member.
fn elem_access_on_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    key: &Type,
    obj: &Type,
    rep: &InterRep,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    let spec_use_op = map_elem_object_use_op(action, use_op, |use_op| {
        UseOp::op(RootUseOp::Speculation(Arc::new(use_op)))
    });
    let member_trace = DepthTrace::rec_trace(trace);
    let cases: Vec<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
    > = rep
        .members_iter()
        .map(|member| {
            let spec_use_op = spec_use_op.dupe();
            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                recursion_check::check(cx, member_trace)?;
                match action {
                    ElemAction::ReadElem(
                        deref!(ReadElemData {
                            id,
                            from_annot,
                            skip_optional,
                            access_iterables,
                            fallback_loc,
                            tout,
                            strictness_kind,
                        }),
                    ) => {
                        let member_tout = type_collector::TypeCollector::create();
                        let member_action = ElemAction::ReadElem(Box::new(ReadElemData {
                            id: *id,
                            from_annot: *from_annot,
                            skip_optional: *skip_optional,
                            access_iterables: *access_iterables,
                            fallback_loc: fallback_loc.dupe(),
                            tout: member_tout.dupe(),
                            strictness_kind: *strictness_kind,
                        }));
                        elem_access_at(
                            cx,
                            env,
                            member_trace,
                            &spec_use_op,
                            reason,
                            key_loc,
                            key,
                            member,
                            &member_action,
                        )?;
                        (member_tout.collect_to_vec().into_iter()).for_each(|t| tout.add(t));
                        Ok(())
                    }
                    ElemAction::WriteElem(_) | ElemAction::CallElem(..) => elem_access_at(
                        cx,
                        env,
                        member_trace,
                        &spec_use_op,
                        reason,
                        key_loc,
                        key,
                        member,
                        action,
                    ),
                }
            }) as _
        })
        .collect();
    let obj_reason = reason_of_t(obj);
    let resolve_callee = (obj_reason.dupe(), rep.members_iter().duped().collect());
    let resolve_loc = obj_reason.loc().dupe();
    let no_match_error_loc = match action {
        ElemAction::CallElem(reason_call, _) => reason_call.loc().dupe(),
        ElemAction::ReadElem(..) | ElemAction::WriteElem(..) => reason.loc().dupe(),
    };
    speculation_kit::try_custom(
        cx,
        env,
        elem_object_use_op(action, use_op),
        None,
        Some(Box::new(move |_: &mut Context<'cx>, env: &FlowJsEnv| {
            default_resolve::default_resolve_elem_action(
                env,
                Some(&resolve_callee),
                resolve_loc,
                action,
            );
            Ok(())
        })),
        no_match_error_loc,
        cases,
    )
}

/// The use of the element access `action` that `use_op` is, as the rules that take the object
/// of the access see it. They see none for an element call: the use of the call is its own.
fn elem_object_use_op(action: &ElemAction<Cx>, use_op: &UseOp) -> Option<UseOp> {
    match action {
        ElemAction::ReadElem(..) | ElemAction::WriteElem(..) => Some(use_op.dupe()),
        ElemAction::CallElem(..) => None,
    }
}

/// `use_op` changed by `f` where `elem_object_use_op` sees it, and as it is elsewhere.
fn map_elem_object_use_op(
    action: &ElemAction<Cx>,
    use_op: &UseOp,
    f: impl FnOnce(UseOp) -> UseOp,
) -> UseOp {
    match elem_object_use_op(action, use_op) {
        Some(use_op) => f(use_op),
        None => use_op.dupe(),
    }
}

/// The read-only map or set that the instance `inst` of a deep read-only `Map` or `Set` is used
/// as, with its type arguments deep read-only too.
fn read_only_collection_of_react_dro<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    r: &Reason,
    inst: &InstType,
    dro: &ReactDro,
) -> Option<Type> {
    let deep_read_only =
        |cx: &mut Context<'cx>, t: &Type| mk_react_dro(cx, unknown_use(), dro.clone(), t.dupe());
    match &inst.type_args[..] {
        [(_, _, key_t, _), (_, _, val_t, _)]
            if flow_js_utils::is_builtin_class_id("Map", inst.class_id.dupe(), cx) =>
        {
            let key_t = deep_read_only(cx, key_t);
            let val_t = deep_read_only(cx, val_t);
            Some(get_builtin_typeapp(
                cx,
                env,
                r,
                Some(true),
                "$ReadOnlyMap",
                vec![key_t, val_t],
            ))
        }
        [(_, _, elem_t, _)]
            if flow_js_utils::is_builtin_class_id("Set", inst.class_id.dupe(), cx) =>
        {
            let elem_t = deep_read_only(cx, elem_t);
            Some(get_builtin_typeapp(
                cx,
                env,
                r,
                Some(true),
                "$ReadOnlySet",
                vec![elem_t],
            ))
        }
        _ => None,
    }
}

/// Does `action` on the element of `obj` at `key`. `obj` is an object, an instance, a class, an
/// array or `any`, or an intersection to read from. The key is concretized under `trace`, and a
/// union or an intersection of keys is kept whole, with its members concretized where it stands.
fn elem<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    key: &Type,
    obj: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    // A read of an object with one readable indexer takes the value of the indexer for a union
    // key that is the indexer key as written.
    let indexer_key = match (obj.deref(), action) {
        (
            DefT(
                _,
                deref!(ObjT(deref!(ObjType {
                    flags: Flags {
                        obj_kind: ObjKind::Indexed(dicts),
                        ..
                    },
                    ..
                }))),
            ),
            ElemAction::ReadElem(..),
        ) => match dicts.as_slice() {
            [
                DictType {
                    key, dict_polarity, ..
                },
            ] if Polarity::compat(*dict_polarity, Polarity::Positive) => Some(key.dupe()),
            _ => None,
        },
        _ => None,
    };
    for l in helpers::possible_concrete_types_for_elem(
        cx,
        env,
        Some(trace),
        use_op.dupe(),
        indexer_key,
        reason,
        key,
    )? {
        elem_at_key(cx, env, trace, use_op, reason, key_loc, &l, obj, action)?;
    }
    Ok(())
}

/// `elem` at the concrete key `l`.
fn elem_at_key<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    l: &Type,
    obj: &Type,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    match (l.deref(), obj.deref(), action) {
        // Shortcut for indexed accesses with the same type as the dict key.
        #[rustfmt::skip]
        (
            UnionT(_, _),
            DefT(_, deref!(ObjT(deref!(ObjType {
                flags: flags @ Flags {
                    obj_kind: ObjKind::Indexed(dicts),
                    ..
                },
                ..
            })))),
            ElemAction::ReadElem(deref!(ReadElemData { tout, .. })),
        ) if let [DictType { key, value, dict_polarity, .. }] = dicts.as_slice()
            && concrete_type_eq::eq_with_env(cx, env, l, key)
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
            _,
            ElemAction::ReadElem(
                deref!(ReadElemData {
                    id,
                    from_annot: true,
                    skip_optional,
                    access_iterables,
                    fallback_loc,
                    tout,
                    strictness_kind,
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
                        fallback_loc: fallback_loc.dupe(),
                        tout: member.dupe(),
                        strictness_kind: *strictness_kind,
                    }));
                    elem_at_key(cx, env, trace, use_op, &reason, key_loc, t, obj, &action)?;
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
            // Fast path for large Union-of-keys on an ObjT without a dict.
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
        // Each key of a union is accessed on its own. Of a union of literals that would all fail
        // alike, a single member is tried first, and if it fails only its error is reported.
        (UnionT(_, rep), _, _) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            let flowed_single = match representative {
                None => false,
                Some(representative) => {
                    let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            elem_at_key(
                                cx,
                                env,
                                trace,
                                &spec_use_op,
                                reason,
                                key_loc,
                                representative,
                                obj,
                                action,
                            )
                        }),
                    ) {
                        Err(FlowJsException::SpeculationSingletonError) => {
                            let use_op = flow_js_utils::union_representative_use_op(
                                cx,
                                l,
                                representative,
                                use_op.dupe(),
                            );
                            elem_at_key(
                                cx,
                                env,
                                trace,
                                &use_op,
                                reason,
                                key_loc,
                                representative,
                                obj,
                                action,
                            )?;
                            true
                        }
                        Ok(()) => false,
                        Err(e) => return Err(e),
                    }
                }
            };
            if !flowed_single {
                for member in rep.members_iter() {
                    elem_at_key(cx, env, trace, use_op, reason, key_loc, member, obj, action)?;
                }
            }
        }
        // A key that is an intersection is a key of the first of its members that is one, each
        // member concretized again as a key of its own. What a member reads is kept only if that
        // member succeeds.
        (IntersectionT(r, rep), _, _) => {
            let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
            let cases: Vec<
                Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
            > = rep
                .members_iter()
                .map(|member| {
                    let spec_use_op = spec_use_op.dupe();
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| match action {
                        ElemAction::ReadElem(
                            deref!(ReadElemData {
                                id,
                                from_annot,
                                skip_optional,
                                access_iterables,
                                fallback_loc,
                                tout,
                                strictness_kind,
                            }),
                        ) => {
                            let member_tout = type_collector::TypeCollector::create();
                            let member_action = ElemAction::ReadElem(Box::new(ReadElemData {
                                id: *id,
                                from_annot: *from_annot,
                                skip_optional: *skip_optional,
                                access_iterables: *access_iterables,
                                fallback_loc: fallback_loc.dupe(),
                                tout: member_tout.dupe(),
                                strictness_kind: *strictness_kind,
                            }));
                            elem(
                                cx,
                                env,
                                trace,
                                &spec_use_op,
                                reason,
                                key_loc,
                                member,
                                obj,
                                &member_action,
                            )?;
                            (member_tout.collect_to_vec().into_iter()).for_each(|t| tout.add(t));
                            Ok(())
                        }
                        ElemAction::WriteElem(_) | ElemAction::CallElem(..) => elem(
                            cx,
                            env,
                            trace,
                            &spec_use_op,
                            reason,
                            key_loc,
                            member,
                            obj,
                            action,
                        ),
                    }) as _
                })
                .collect();
            let resolve_loc = r.loc().dupe();
            speculation_kit::try_custom(
                cx,
                env,
                Some(use_op.dupe()),
                None,
                Some(Box::new(move |_: &mut Context<'cx>, env: &FlowJsEnv| {
                    default_resolve::default_resolve_elem_action(env, None, resolve_loc, action);
                    Ok(())
                })),
                reason.loc().dupe(),
                cases,
            )?;
        }
        // If we are accessing an instance without an indexer with a number, and have
        // `access_iterables = true`, then output the `T` of the `Iterable<T>` it is.
        (
            DefT(_, deref!(NumGeneralT(_) | SingletonNumT { .. })),
            DefT(_, deref!(InstanceT(inst))),
            ElemAction::ReadElem(
                deref!(ReadElemData {
                    access_iterables: true,
                    tout,
                    ..
                }),
            ),
        ) if inst.inst.inst_dicts.is_empty() => {
            // What the walk finds for the marker in place of `T`: the lower bounds a tvar in its
            // place would get.
            let iterable_reason = reason.dupe().replace_desc_new(None);
            let bounds = implicit_instantiation::bounds_of_subtyping(
                cx,
                env,
                Some(trace),
                reason,
                1,
                |cx, markers| {
                    let targs = vec![
                        markers[0].dupe(),
                        unsoundness::unresolved_any(reason.dupe()),
                        unsoundness::unresolved_any(reason.dupe()),
                    ];
                    let iterable =
                        get_builtin_typeapp(cx, env, &iterable_reason, None, "Iterable", targs);
                    (obj.dupe(), iterable)
                },
            )?;
            for t in
                (bounds.into_iter()).flat_map(implicit_instantiation::MarkerBounds::into_lowers)
            {
                tout.add(t);
            }
        }
        // A union key has been split by now, and each of its keys is read from the
        // members of the intersection.
        (_, IntersectionT(_, rep), ElemAction::ReadElem(..)) => {
            elem_access_on_members(cx, env, trace, use_op, reason, key_loc, l, obj, rep, action)?;
        }
        (_, AnyT(_, _) | PlaceholderT(_), _) => {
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
        (_, DefT(reason_tup, deref!(ArrT(arrtype))), _) => {
            if elem_of_array(
                cx, env, trace, use_op, reason, key_loc, l, obj, reason_tup, arrtype, action,
            )? {
                return Ok(());
            }
            // A key that is not a key of the array as it is is a key as what it is known as, as
            // in the rules for any use: a type parameter as its bound, an opaque type as its upper
            // bound, and a template literal type as a string.
            let trace = DepthTrace::rec_trace(trace);
            match l.deref() {
                GenericT(
                    deref!(GenericTData {
                        reason: generic_reason,
                        bound,
                        ..
                    }),
                ) => {
                    let bound =
                        helpers::reposition_reason(cx, env, None, generic_reason, false, bound)?;
                    elem(cx, env, trace, use_op, reason, key_loc, &bound, obj, action)?;
                }
                NominalT {
                    reason: opaque_t_reason,
                    nominal_type,
                } if let Some(upper) = &nominal_type.upper_t => {
                    let use_op = VirtualUseOp::frame(
                        FrameUseOp::OpaqueTypeUpperBound {
                            opaque_t_reason: opaque_t_reason.dupe(),
                        },
                        use_op.dupe(),
                    );
                    // The cycle check of a stuck conditional type knows the access by its use and
                    // its object.
                    FlowJs::flow_upper_bound_unless_cycle(
                        cx,
                        env,
                        l,
                        || Narrowing::Use(use_op.dupe(), obj.dupe()),
                        |cx| elem(cx, env, trace, &use_op, reason, key_loc, upper, obj, action),
                    )?;
                }
                TemplateLiteralT {
                    reason: template_reason,
                    quasis,
                    ..
                } => {
                    let literal_kind = if quasis.iter().any(|q| !q.is_empty()) {
                        Literal::Truthy
                    } else {
                        Literal::AnyLiteral
                    };
                    let str_t = Type::new(DefT(
                        template_reason.dupe().replace_desc(None),
                        DefT::new(StrGeneralT(literal_kind)),
                    ));
                    elem(cx, env, trace, use_op, reason, key_loc, &str_t, obj, action)?;
                }
                _ => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::incompatible_type_error(
                            l,
                            IncompatibleUpperData {
                                loc: reason.loc().dupe(),
                                kind: UpperKind::IncompatibleElemTOfArrT,
                            },
                            Some(use_op.dupe()),
                        ),
                    )?;
                    default_resolve::default_resolve_elem_action(
                        env,
                        None,
                        reason_of_t(l).loc().dupe(),
                        action,
                    );
                }
            }
        }
        // Objects, instances and classes: the key names one of their properties.
        _ => {
            let fallback_loc = match action {
                ElemAction::ReadElem(data) => data.fallback_loc.dupe(),
                _ => None,
            };
            let propref = flow_js_utils::propref_for_elem_t_with_env(
                cx,
                env,
                key_loc.duped(),
                fallback_loc,
                l,
            );
            elem_action_on_obj(cx, env, trace, use_op, propref, obj, reason, action)?;
        }
    }
    Ok(())
}

/// `elem` on the array `obj` at the concrete key `l`. Returns whether `l` is a key of the array:
/// `any`, an index, or the name of one of its properties.
fn elem_of_array<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    key_loc: Option<&ALoc>,
    l: &Type,
    obj: &Type,
    reason_tup: &Reason,
    arrtype: &ArrType,
    action: &ElemAction<Cx>,
) -> Result<bool, FlowJsException> {
    match l.deref() {
        // It is not safe to write to an unknown index in a tuple. However, any is
        // a source of unsoundness, so that's ok. `tup[(0: any)] = 123` should not
        // error when `tup[0] = 123` does not.
        AnyT(_, _) | PlaceholderT(_) => {
            let react_dro = match (action, arrtype) {
                (
                    ElemAction::WriteElem(..),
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
                    let use_op_for_err = match arrtype {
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
                        ErrorMessage::EROArrayWrite(reason.loc().dupe(), use_op_for_err),
                    )?;
                    None
                }
                (
                    ElemAction::ReadElem(..),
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
                reason,
                obj,
                &value,
                action,
            )?;
        }
        DefT(_, def_t_l) if flow_js_utils::is_array_index_key(def_t_l.deref()) => {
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
                ElemAction::ReadElem(deref!(ReadElemData { from_annot, .. })) => {
                    (false, true, *from_annot)
                }
                ElemAction::CallElem(_, _) => (false, false, false),
                ElemAction::WriteElem(..) => (true, false, true),
            };
            let (value, is_tuple, use_op_out, react_dro) = flow_js_utils::array_elem_check(
                cx,
                env,
                write_action,
                never_union_void_on_computed_prop_access,
                obj,
                key_loc.duped(),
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
        // `string`/`number` key resolves to a `Computed` propref and is not a key.
        _ => match flow_js_utils::propref_for_elem_t_with_env(cx, env, key_loc.duped(), None, l) {
            propref @ PropRef::Named { .. } => {
                elem_action_on_obj(cx, env, trace, use_op, propref, obj, reason, action)?;
            }
            _ => return Ok(false),
        },
    }
    Ok(true)
}

/// The intersection `l` with its polymorphic members monomorphized, as a conditional type does to
/// a polymorphic check type; none when `l` has no polymorphic member.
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
        let ts = helpers::possible_concrete_types_for_inspection(
            cx,
            env,
            Some(trace),
            reason_of_t(t),
            t,
        )?;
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

/// Adds to `tout` what the conditional type `conditional` gives for the check type `t`, with the
/// use `use_op`. A distributive conditional type goes through each member of a union `t` is, with
/// the member in place of the type parameter it distributes over.
pub(super) fn conditional_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    t: &Type,
    conditional: &DestructorConditionalTypeData,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    conditional_type_impl(cx, env, trace, use_op, reason, t, conditional, tout, false)
}

fn conditional_type_impl<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    t: &Type,
    conditional: &DestructorConditionalTypeData,
    tout: &type_collector::TypeCollector,
    for_constraint: bool,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForConditional {
            use_op: use_op.dupe(),
            distributive: conditional.distributive_tparam_name.is_some(),
        },
        cx,
        env,
        trace,
        reason,
        t,
        |cx,
         Reached {
             t: l,
             env,
             trace,
             use_op: reached_use_op,
         }| {
            let use_op = reached_use_op.as_ref().unwrap_or(use_op);
            conditional_type_of_concrete(
                cx,
                &env,
                trace,
                use_op,
                reason,
                &l,
                conditional,
                tout,
                for_constraint,
            )
        },
    )
}

/// Evaluates `conditional` on `g_bound` in a rolled-back probe with `for_constraint = true` to
/// compute the distributive constraint of a deferred conditional type. Returns `None` if evaluation
/// errors, hits the recursion limit, or yields only `empty`, an `AnyError`, or a stuck conditional.
pub(crate) fn compute_distributive_conditional_constraint<'cx>(
    cx: &mut Context<'cx>,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    g_bound: &Type,
    conditional: &DestructorConditionalTypeData,
) -> Result<Option<Type>, FlowJsException> {
    let probe_env = FlowJsEnv::entry();
    let errors = cx.errors();
    let error_version = cx.error_version();
    let (inspect_res, non_empty, had_errors) = cx.run_and_rolled_back_cache(|cx| {
        let dist_tout = type_collector::TypeCollector::create();
        let dist_res = conditional_type_impl(
            cx,
            &probe_env,
            DepthTrace::rec_trace(trace),
            use_op,
            reason,
            g_bound,
            conditional,
            &dist_tout,
            true,
        );
        let mut non_empty = Vec::new();
        let mut invalid = false;
        let inspect_res: Result<(), FlowJsException> = dist_res.and_then(|()| {
            for t in dist_tout.collect_to_vec() {
                for m in helpers::possible_concrete_types_for_inspection(
                    cx,
                    &probe_env,
                    Some(trace),
                    type_util::reason_of_t(&t),
                    &t,
                )? {
                    match m.deref() {
                        DefT(_, deref!(EmptyT)) => {}
                        AnyT(_, AnySource::AnyError(_)) => {
                            invalid = true;
                        }
                        NominalT { nominal_type, .. }
                            if matches!(
                                nominal_type.nominal_id,
                                nominal::Id::StuckEval(
                                    nominal::StuckEvalKind::StuckEvalForConditionalType { .. }
                                )
                            ) =>
                        {
                            invalid = true;
                        }
                        _ => non_empty.push(m),
                    }
                }
            }
            Ok(())
        });
        let had_errors = invalid || cx.error_version() != error_version;
        (inspect_res, non_empty, had_errors)
    });
    cx.reset_errors(errors);
    match inspect_res {
        Ok(()) if !had_errors => Ok(type_util::union_of_ts_opt(reason.dupe(), non_empty, None)),
        Ok(()) | Err(FlowJsException::LimitExceeded) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Adds to `tout` what the conditional type `conditional` gives for `l`, which the concretization
/// of its check type reached, under the env where it was reached. A polymorphic check type is
/// monomorphized and concretized again, and a distributive conditional type takes the members of a
/// union of literals of one kind alike. Kept apart from the concretization, so that its frame is
/// not on the stack while nested evaluations recurse.
#[inline(never)]
fn conditional_type_of_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    l: &Type,
    conditional: &DestructorConditionalTypeData,
    tout: &type_collector::TypeCollector,
    for_constraint: bool,
) -> Result<(), FlowJsException> {
    match l.deref() {
        DefT(_, deref!(EmptyT)) => {
            tout.add_including_empty(l.dupe());
            return Ok(());
        }
        DefT(reason_tapp, deref!(PolyT(deref!(PolyTData { tparams, t_out, .. })))) => {
            let t = implicit_instantiation::kit::run_monomorphize(
                cx,
                env,
                trace,
                use_op.dupe(),
                reason,
                reason_tapp,
                Vec1::try_from_vec(tparams.to_vec())
                    .expect("should have type parameters: a PolyT has at least one"),
                t_out,
            )?;
            return conditional_type_impl(
                cx,
                env,
                trace,
                use_op,
                reason,
                &t,
                conditional,
                tout,
                for_constraint,
            );
        }
        // Of a union of literals that would all fail alike, a single member is tried first, and if
        // it fails only its error is reported.
        UnionT(_, rep) if conditional.distributive_tparam_name.is_some() => {
            let representative = rep
                .members_iter()
                .next()
                .expect("should have members: a union has at least two");
            let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
            return match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    conditional_type_impl(
                        cx,
                        env,
                        trace,
                        &spec_use_op,
                        reason,
                        representative,
                        conditional,
                        tout,
                        for_constraint,
                    )
                }),
            ) {
                Err(FlowJsException::SpeculationSingletonError) => {
                    let use_op = flow_js_utils::union_representative_use_op(
                        cx,
                        l,
                        representative,
                        use_op.dupe(),
                    );
                    conditional_type_impl(
                        cx,
                        env,
                        trace,
                        &use_op,
                        reason,
                        representative,
                        conditional,
                        tout,
                        for_constraint,
                    )
                }
                Ok(()) => rep.members_iter().try_for_each(|member| {
                    conditional_type_impl(
                        cx,
                        env,
                        trace,
                        use_op,
                        reason,
                        member,
                        conditional,
                        tout,
                        for_constraint,
                    )
                }),
                Err(e) => Err(e),
            };
        }
        _ => {}
    }
    let (trace, infer_tparams, extends_t, true_t, narrowed_true_t, false_t) = match &conditional
        .distributive_tparam_name
    {
        None => (
            trace,
            conditional.infer_tparams.dupe(),
            conditional.extends_t.dupe(),
            conditional.true_t.dupe(),
            None,
            conditional.false_t.dupe(),
        ),
        // A member is checked one level deeper than where it was reached, as a flow of its own.
        Some(name) => {
            let trace = DepthTrace::rec_trace(trace);
            recursion_check::check(cx, trace)?;
            let DestructorConditionalTypeData {
                infer_tparams,
                extends_t,
                true_t,
                ..
            } = &type_subst::rename_infer_tparams_apart(cx, l, conditional);
            let subst = flow_js_utils::mk_distributive_tparam_subst_fn(
                cx,
                Some(use_op.dupe()),
                name.dupe(),
                l.dupe(),
            );
            let infer_tparams: Rc<[TypeParam]> = infer_tparams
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
            // A member that is still a type parameter, or an intersection, is known to satisfy
            // the extends type in the true branch, which matters when the conditional type is
            // kept abstract.
            let narrowed_true_t = type_util::narrow_tparam(l, extends_t.dupe()).map(|narrowed| {
                flow_js_utils::mk_distributive_tparam_subst_fn(
                    cx,
                    Some(use_op.dupe()),
                    name.dupe(),
                    narrowed,
                )(cx, true_t.dupe())
            });
            let true_t = subst(cx, true_t.dupe());
            let false_t = subst(cx, conditional.false_t.dupe());
            (
                trace,
                infer_tparams,
                extends_t,
                true_t,
                narrowed_true_t,
                false_t,
            )
        }
    };
    let check_t = monomorphize_intersection_members(cx, env, trace, use_op, reason, l)?
        .unwrap_or_else(|| l.dupe());
    let distributive_constraint_input = if !for_constraint
        && conditional.distributive_tparam_name.is_some()
        && let GenericT(g) = check_t.deref()
        && !matches!(
            g.bound.deref(),
            DefT(_, deref!(MixedT(MixedFlavor::MixedEverything, _))) | AnyT(..)
        ) {
        Some((g.bound.dupe(), conditional.clone()))
    } else {
        None
    };
    let result = implicit_instantiation::kit::run_conditional(
        cx,
        env,
        trace,
        use_op.dupe(),
        reason,
        &infer_tparams,
        &check_t,
        &extends_t,
        &true_t,
        narrowed_true_t.as_ref(),
        &false_t,
        for_constraint,
        distributive_constraint_input,
    )?;
    tout.add(result);
    Ok(())
}

/// The intersection `l` that the concretization `data` keeps whole, with its members concretized
/// where it stands, under the current depth trace and type application expansions: a member that
/// expands back into the intersection is cut off, and nested members add up toward the recursion
/// limit. A member that concretizes to an intersection gives its members in its place. An
/// intersection reached again in the same concretization, such as a shared alias, is concretized
/// once, and one reached again inside its own members is cut off.
fn concretize_kept_intersection<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    rep: &InterRep,
    data: &ConcretizeTData,
) -> Result<Option<Type>, FlowJsException> {
    let concretized = match data.seen.start_kept_intersection(rep) {
        KeptIntersection::Done(t) => t,
        KeptIntersection::InProgress => return Ok(None),
        KeptIntersection::New => {
            match concretize_intersection_members(cx, env, trace, l, reason, rep, data) {
                Ok(t) => {
                    data.seen.finish_kept_intersection(rep, Some(t.dupe()));
                    t
                }
                Err(e) => {
                    data.seen.finish_kept_intersection(rep, None);
                    return Err(e);
                }
            }
        }
    };
    Ok(Some(match concretized.deref() {
        IntersectionT(_, members) if members.ptr_eq(rep) => l.dupe(),
        IntersectionT(_, members) => Type::new(IntersectionT(reason.dupe(), members.dupe())),
        _ => concretized,
    }))
}

fn concretize_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    rep: &InterRep,
    data: &ConcretizeTData,
) -> Result<Type, FlowJsException> {
    let mut members: Vec<Type> = vec![];
    let mut identities = HashSet::new();
    let mut add_member = |members: &mut Vec<Type>, t: Type| {
        if identities.insert(std::ptr::from_ref(t.deref()) as usize) {
            members.push(t);
        }
    };
    let mut changed = false;
    for member in rep.members_iter() {
        let ts = concretize_where_it_stands(cx, env, trace, member, data)?;
        match ts.as_slice() {
            [t] if let IntersectionT(_, inner) = t.deref() => {
                changed = true;
                inner
                    .members_iter()
                    .for_each(|t| add_member(&mut members, t.dupe()));
            }
            [t] if Type::ptr_eq(t, member) => add_member(&mut members, t.dupe()),
            _ => {
                changed = true;
                add_member(
                    &mut members,
                    type_util::union_of_ts(reason_of_t(member).dupe(), ts, None),
                );
            }
        }
    }
    if !changed && members.len() == rep.members_iter().count() {
        return Ok(l.dupe());
    }
    let mut members = members.into_iter();
    Ok(match (members.next(), members.next()) {
        (Some(t0), Some(t1)) => Type::new(IntersectionT(
            reason.dupe(),
            rep.with_members(t0, t1, members.collect()),
        )),
        (Some(t), None) => t,
        (None, _) => l.dupe(),
    })
}

/// The possible types of `t`, a part of the type that the concretization `data` is under way for,
/// concretized where that type stands: under the current depth trace and type application
/// expansions, with the concretization's memo of kept intersections. A kind whose caller goes on
/// with each type where it was reached gives the types it reached.
fn concretize_where_it_stands<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
    data: &ConcretizeTData,
) -> Result<Vec<Type>, FlowJsException> {
    let collector = type_collector::TypeCollector::create();
    let u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
        reason: data.reason.dupe(),
        kind: data.kind.clone(),
        seen: data.seen.for_members(),
        collector: collector.dupe(),
    })));
    let env = env.reaching_types(&collector, false);
    rec_flow(cx, &env, trace, (t, &u))?;
    let mut ts = collector.collect_to_vec();
    ts.extend(
        env.take_reached_types()
            .into_iter()
            .filter_map(|item| match item {
                ReachedItem::Type(reached) => Some(reached.t),
                // A concretization whose types are collected defers no union.
                ReachedItem::Union(_) => None,
            }),
    );
    Ok(ts)
}

/// The instances for the instance `l` that the concretization `data` goes through the supers of,
/// with its super concretized where it stands if it is not yet concrete, as the members of a kept
/// intersection are: a super that expands into a growing type application is cut off, a class that
/// is its own super ends inside its own this-specialization, and the depth of the supers adds up
/// toward the recursion limit. There is one instance for each type its super concretizes to, and a
/// super that is cut off is `empty`, as a member of a kept intersection is. A super that is already
/// concrete, such as an intersection, is left for the object kit to reach.
fn concretize_super<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    instance: &InstanceT,
    data: &ConcretizeTData,
) -> Result<Vec<Type>, FlowJsException> {
    if helpers::is_concrete(&instance.super_) {
        return Ok(vec![l.dupe()]);
    }
    let supers = concretize_where_it_stands(cx, env, trace, &instance.super_, data)?;
    if let [t] = supers.as_slice()
        && Type::ptr_eq(t, &instance.super_)
    {
        return Ok(vec![l.dupe()]);
    }
    let supers = if supers.is_empty() {
        vec![type_util::union_of_ts(
            reason_of_t(&instance.super_).dupe(),
            vec![],
            None,
        )]
    } else {
        supers
    };
    Ok(supers
        .into_iter()
        .map(|super_| {
            Type::new(DefT(
                reason.dupe(),
                DefT::new(InstanceT(Rc::new(InstanceT::new(InstanceTInner {
                    inst: instance.inst.clone(),
                    static_: instance.static_.dupe(),
                    super_,
                    implements: instance.implements.dupe(),
                })))),
            ))
        })
        .collect())
}

/// The union `l` that the concretization `data` keeps whole, with its members concretized where
/// it stands, as for a kept intersection. A member that concretizes to several types, or to a
/// union other than an optional slot, gives them in its place, unless `nested`: then each member is replaced by what it
/// concretizes to, a union of the types if several, so a member that is a union, or an alias of
/// one, keeps its own members and what is known of them, such as being an enum.
fn concretize_kept_union<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason: &Reason,
    rep: &union_rep::UnionRep,
    data: &ConcretizeTData,
    nested: bool,
) -> Result<Type, FlowJsException> {
    let mut members: Vec<Type> = vec![];
    let mut identities = HashSet::new();
    let mut add_member = |members: &mut Vec<Type>, t: Type| {
        if identities.insert(std::ptr::from_ref(t.deref()) as usize) {
            members.push(t);
        }
    };
    let mut changed = false;
    for member in rep.members_iter() {
        let ts = concretize_where_it_stands(cx, env, trace, member, data)?;
        match ts.as_slice() {
            [t] if Type::ptr_eq(t, member) && (nested || !matches!(t.deref(), UnionT(..))) => {
                add_member(&mut members, t.dupe())
            }
            _ if nested => {
                changed = true;
                if !ts.is_empty() {
                    add_member(
                        &mut members,
                        type_util::union_of_ts(reason_of_t(member).dupe(), ts, None),
                    );
                }
            }
            _ => {
                changed = true;
                for t in ts {
                    match t.deref() {
                        UnionT(_, inner)
                            if matches!(
                                data.kind,
                                ConcretizationKind::ConcretizeForKeys {
                                    include_symbols: true,
                                    ..
                                }
                            ) || type_util::optional_slot_type(&t).is_none() =>
                        {
                            inner
                                .members_iter()
                                .for_each(|t| add_member(&mut members, t.dupe()))
                        }
                        _ => add_member(&mut members, t),
                    }
                }
            }
        }
    }
    if !changed && members.len() == rep.members_iter().count() {
        return Ok(l.dupe());
    }
    let mut members = members.into_iter();
    Ok(match (members.next(), members.next()) {
        (Some(t0), Some(t1)) => Type::new(UnionT(
            reason.dupe(),
            union_rep::make(None, rep.union_kind(), t0, t1, members.collect()),
        )),
        (Some(t), None) => t,
        (None, _) => empty_t::why(reason.dupe()),
    })
}

/// The part of the member `t` of an intersection that has keys and values: `t` itself, the union
/// of its possible types that are objects, or none.
pub(super) fn object_part_of_member<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let ts = helpers::possible_concrete_types_for_inspection(cx, env, trace, reason, t)?;
    let mut objects = vec![];
    for t in &ts {
        if !is_not_object(cx, env, trace, reason, t)? {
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
            Destructor::SpreadType(deref!(DestructorSpreadTypeData(_, todo_rev, _, _)))
                if todo_rev.iter().any(|operand| matches!(
                    operand,
                    object::spread::Operand::Type(t, _) if reaches_marker(t, markers)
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
pub(super) fn has_array_member<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    rep: &InterRep,
) -> Result<bool, FlowJsException> {
    for member in rep.members_iter() {
        if maps_as_array(cx, env, trace, reason, member)? {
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
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
) -> Result<bool, FlowJsException> {
    match possible_concrete_types_for_inspection(cx, env, Some(trace), reason, t)?.as_slice() {
        [t] => match t.deref() {
            DefT(_, deref!(ArrT(_))) => Ok(true),
            GenericT(deref!(GenericTData { bound, .. })) => {
                maps_as_array(cx, env, trace, reason, bound)
            }
            IntersectionT(_, rep) => has_array_member(cx, env, trace, reason, rep),
            _ => Ok(false),
        },
        _ => Ok(false),
    }
}

/// Specializes the polymorphic definition, or the class-like value, `c` as `spec` says, as a type
/// application or an `extends` clause does: each possible type of `c` is specialized by
/// [specialize_concrete] where it was reached, under the type application expansions that reached
/// it. `trace` is that of the flow this runs in, if any.
pub(super) fn specialize<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    spec: &Specialization,
    c: &Type,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForSpecialize(spec.use_op.dupe()),
        cx,
        env,
        trace.unwrap_or_else(DepthTrace::dummy_trace),
        &spec.reason2,
        c,
        |cx,
         Reached {
             t,
             env,
             trace,
             use_op,
         }| match use_op {
            // The rules the concretization went through add to its use op as to that of any use.
            Some(use_op) if !use_op.ptr_eq(&spec.use_op) => {
                let spec = Specialization {
                    use_op,
                    ..spec.clone()
                };
                specialize_concrete(cx, &env, trace, &spec, &t)
            }
            _ => specialize_concrete(cx, &env, trace, spec, &t),
        },
    )
}

/// Specializes `l`, a possible type of what [specialize] specializes, as `spec` says. A
/// polymorphic definition is instantiated with the type arguments, which the instantiation cache
/// keeps; without a result to expand into, only the type arguments of a type application are
/// checked where it is written.
fn specialize_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    spec: &Specialization,
    l: &Type,
) -> Result<(), FlowJsException> {
    let Specialization {
        use_op,
        reason: reason_op,
        reason2: reason_tapp,
        mode,
        from_value,
        strictness_kind,
    } = spec;
    match (l.deref(), mode) {
        // As in TypeScript, type arguments apply to the overloads that take that many.
        (IntersectionT(_, rep), _) if let Some(num_targs) = mode.targs_len() => {
            let members = rep
                .members_iter()
                .map(|t| {
                    helpers::possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(t),
                        t,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?
                .concat();
            let accepting = flow_js_utils::construct_ts_for_targs(&members, num_targs);
            let all_accept = accepting.len() == members.len();
            match flow_js_utils::combine_construct_ts(accepting) {
                Some(t) if !all_accept => specialize(cx, env, Some(trace), spec, &t),
                _ => specialize_intersection_members(cx, env, trace, spec, l, rep),
            }
        }
        // As in TypeScript, an intersection with construct signatures is extended as a whole,
        // like any other value with construct signatures: its members contribute theirs, and its
        // statics are the whole intersection. Its generic classes are specialized the way a
        // generic class the extends clause names directly is. See [intersection_construct_base].
        // An intersection without any is extended like any other intersection is used.
        (IntersectionT(_, rep), SpecializeMode::Expand { targs: None, tout }) => {
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(t),
                        t,
                    )
                };
            let specialize_member =
                |cx: &mut Context<'_>, t: &Type| -> Result<Type, FlowJsException> {
                    let collector = type_collector::TypeCollector::create();
                    specialize(
                        cx,
                        env,
                        Some(trace),
                        &Specialization {
                            mode: SpecializeMode::Expand {
                                targs: None,
                                tout: collector.dupe(),
                            },
                            ..spec.clone()
                        },
                        t,
                    )?;
                    Ok(collector
                        .union_opt(reason_of_t(t).dupe())
                        .unwrap_or_else(|| crate::tvar_resolver::default_no_lowers(reason_of_t(t))))
                };
            let specialized = flow_js_utils::specialize_generic_class_members(
                &concretize,
                &specialize_member,
                cx,
                l,
            )?
            .unwrap_or_else(|| l.dupe());
            if flow_js_utils::is_inheritable(&concretize, cx, &specialized)? {
                tout.add(specialized);
                Ok(())
            } else {
                specialize_intersection_members(cx, env, trace, spec, l, rep)
            }
        }
        (IntersectionT(_, rep), SpecializeMode::Validate { targs: None }) => {
            specialize_intersection_members(cx, env, trace, spec, l, rep)
        }
        (
            DefT(
                _,
                deref!(PolyT(deref!(PolyTData {
                    tparams_loc,
                    tparams: xs,
                    t_out: t,
                    id,
                    ..
                }))),
            ),
            _,
        ) => {
            let xs = Vec1::try_from_vec(xs.to_vec()).unwrap();
            match mode {
                SpecializeMode::Expand { targs, tout } => {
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
                    tout.add(t_);
                }
                SpecializeMode::Validate { targs } => {
                    let ts_val = targs.as_ref().map(|rc| rc.to_vec()).unwrap_or_default();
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
            Ok(())
        }
        // A reference without type arguments to a definition that is not polymorphic has
        // nothing to check where it is written.
        (DefT(..), SpecializeMode::Validate { targs: None }) => Ok(()),
        // empty targs specialization of non-polymorphic classes is a no-op
        (DefT(_, deref!(ClassT(_))), SpecializeMode::Expand { targs: None, tout }) => {
            tout.add(l.dupe());
            Ok(())
        }
        // A value with a construct signature (or failing that, a `prototype`)
        // is class-like, so it can be extended; see [specialize_constructor].
        // Explicit type arguments on a construct-signature value specialize the
        // signature rather than the interface that contains it.
        (DefT(reason_l, deref!(InstanceT(instance))), _) => {
            enum InstanceSpecialize<'a> {
                Expand(&'a Rc<[Type]>, &'a type_collector::TypeCollector),
                Validate(&'a Rc<[(Type, ALoc)]>),
            }
            let target = match mode {
                SpecializeMode::Expand { targs: None, tout } => {
                    specialize_constructor(cx, env, trace, l, spec, tout)?;
                    None
                }
                SpecializeMode::Validate { targs: None } => None,
                SpecializeMode::Expand {
                    targs: Some(ts),
                    tout,
                } => Some(InstanceSpecialize::Expand(ts, tout)),
                SpecializeMode::Validate { targs: Some(ts) } => {
                    Some(InstanceSpecialize::Validate(ts))
                }
            };
            let Some(target) = target else {
                return Ok(());
            };
            let num_targs = match target {
                InstanceSpecialize::Expand(ts, _) => ts.len(),
                InstanceSpecialize::Validate(ts) => ts.len(),
            };
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(t),
                        t,
                    )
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
                ([_, ..], InstanceSpecialize::Expand(ts, tout)) => {
                    let specialized_ts = construct_ts
                        .iter()
                        .map(|construct_t| {
                            let collector = type_collector::TypeCollector::create();
                            specialize(
                                cx,
                                env,
                                Some(trace),
                                &Specialization {
                                    use_op: use_op.dupe(),
                                    reason: reason_op.dupe(),
                                    reason2: reason_tapp.dupe(),
                                    mode: SpecializeMode::Expand {
                                        targs: Some(ts.dupe()),
                                        tout: collector.dupe(),
                                    },
                                    from_value: true,
                                    strictness_kind: *strictness_kind,
                                },
                                construct_t,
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
                    tout.add(specialized_interface);
                }
                ([construct_t, ..], InstanceSpecialize::Validate(ts)) => {
                    specialize(
                        cx,
                        env,
                        Some(trace),
                        &Specialization {
                            use_op: use_op.dupe(),
                            reason: reason_op.dupe(),
                            reason2: reason_tapp.dupe(),
                            mode: SpecializeMode::Validate {
                                targs: Some(ts.dupe()),
                            },
                            from_value: true,
                            strictness_kind: *strictness_kind,
                        },
                        construct_t,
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
                ([], InstanceSpecialize::Expand(_, tout)) => {
                    tout.add(any_t::make(AnySource::AnyError(None), reason_l.dupe()));
                }
                ([], InstanceSpecialize::Validate(_)) => {
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::incompatible_type_error(
                            l,
                            flow_js_utils::incompatible_specialization(spec),
                            Some(use_op.dupe()),
                        ),
                    )?;
                }
            }
            Ok(())
        }
        (AnyT(_, _) | PlaceholderT(_), SpecializeMode::Expand { tout, .. }) => {
            tout.add(l.dupe());
            Ok(())
        }
        (AnyT(_, _) | PlaceholderT(_), SpecializeMode::Validate { .. }) if !from_value => {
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
            Ok(())
        }
        (AnyT(_, _) | PlaceholderT(_), SpecializeMode::Validate { .. }) => Ok(()),
        // Applying a type that is not polymorphic is reported where the type application is
        // written, so expanding the application does not report it again.
        (
            _,
            SpecializeMode::Expand {
                targs: Some(_),
                tout,
            },
        ) => {
            tout.add(any_t::at(
                AnySource::AnyError(None),
                reason_of_t(l).loc().dupe(),
            ));
            Ok(())
        }
        (_, _) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    flow_js_utils::incompatible_specialization(spec),
                    Some(use_op.dupe()),
                ),
            )?;
            if let SpecializeMode::Expand { tout, .. } = mode {
                tout.add(any_t::at(
                    AnySource::AnyError(None),
                    reason_of_t(l).loc().dupe(),
                ));
            }
            Ok(())
        }
    }
}

/// Specializes the members of the intersection `l` as `spec` says, one at a time, as for any other
/// use of an intersection: the members are tried in turn.
fn specialize_intersection_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    spec: &Specialization,
    l: &Type,
    rep: &InterRep,
) -> Result<(), FlowJsException> {
    let member_spec = &Specialization {
        use_op: VirtualUseOp::op(VirtualRootUseOp::Speculation(Arc::new(spec.use_op.dupe()))),
        ..spec.clone()
    };
    let cases: Vec<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
    > = rep
        .members_iter()
        .map(|member| {
            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                specialize(cx, env, Some(trace), member_spec, member)
            }) as _
        })
        .collect();
    let loc = reason_of_t(l).loc().dupe();
    speculation_kit::try_custom(
        cx,
        env,
        Some(spec.use_op.dupe()),
        None,
        Some(Box::new(move |_: &mut Context<'cx>, _: &FlowJsEnv| {
            if let SpecializeMode::Expand { tout, .. } = &spec.mode {
                tout.add(any_t::at(AnySource::AnyError(None), loc));
            }
            Ok(())
        })),
        spec.reason2.loc().dupe(),
        cases,
    )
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
    spec: &Specialization,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    let concretize = |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_inspection(cx, env, Some(trace), reason_of_t(t), t)
    };
    if !flow_js_utils::is_inheritable(&concretize, cx, l)? {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            flow_js_utils::incompatible_type_error(
                l,
                flow_js_utils::incompatible_specialization(spec),
                Some(spec.use_op.dupe()),
            ),
        )?;
        tout.add(any_t::make(
            AnySource::AnyError(None),
            reason_of_t(l).dupe(),
        ));
    } else {
        tout.add(l.dupe());
    }
    Ok(())
}

/// Looks the property of the lookup `data` up in `obj` and the prototype chains it inherits from,
/// and does the action of `data` with it. `obj` is concretized as these lookups took it, and each
/// of its possible types is searched where it was reached, as a use flowing in its place would be.
pub(super) fn lookup<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    obj: &Type,
    data: &LookupData,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForLookup,
        cx,
        env,
        trace,
        &data.reason,
        obj,
        |cx, reached| lookup_at(cx, &reached.env, reached.trace, &reached.t, data),
    )
}

/// Repositions each possible type of `obj` to `reason`, where it is used, and looks the property
/// of the lookup `data` up in it where it was reached, as `flow_repositioned_lower` flows each into
/// a use.
pub(super) fn lookup_repositioned<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    obj: &Type,
    data: &LookupData,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForReposLower,
        cx,
        env,
        trace,
        reason,
        obj,
        |cx, Reached { t, env, trace, .. }| match t.deref() {
            OpenT(tvar) => {
                let t = cx.resolve_tvar(tvar.id() as i32);
                lookup_repositioned(cx, &env, trace, reason, &t, data)
            }
            _ => {
                let repos = helpers::reposition_reason(cx, &env, Some(trace), reason, false, &t)?;
                lookup(cx, &env, trace, &repos, data)
            }
        },
    )
}

/// `lookup` in `l`, a possible type of the object, under the env where it was reached.
///
/// Lookups can be strict or non-strict, as denoted by the presence or absence of strict_obj in
/// the patterns below. Strictness derives from whether the object is sealed and was created in the
/// same scope in which the lookup occurs - see mk_strict_lookup_reason. The failure of a strict
/// lookup to find the desired property causes an error; a non-strict one does not.
fn lookup_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    data: &LookupData,
) -> Result<(), FlowJsException> {
    match (l.deref(), data) {
        // A union here is a union of literals of one kind, which would all fail alike: a single
        // member is tried first, and if it fails only its error is reported.
        (UnionT(_, rep), _) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            if let Some(representative) = representative {
                match speculation_kit::try_singleton_custom_throw_on_failure(
                    cx,
                    env,
                    Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        lookup(cx, env, trace, representative, data)
                    }),
                ) {
                    Err(FlowJsException::SpeculationSingletonError) => {
                        return lookup(cx, env, trace, representative, data);
                    }
                    Ok(()) => {}
                    Err(e) => return Err(e),
                }
            }
            rep.members_iter()
                .try_for_each(|member| lookup(cx, env, trace, member, data))?;
        }
        // An intersection is searched in its members in turn: since the property could be in any
        // of them, it is looked up in the first, with the rest pushed onto the alternatives the
        // lookup goes on with when it is not found (see `lookup_in_next_alternative`).
        (
            IntersectionT(_, rep),
            LookupData {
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
                strictness_kind,
            },
        ) => {
            let ts: Vec<_> = rep.members_iter().duped().collect();
            assert!(!ts.is_empty());
            let hd = &ts[0];
            let mut new_try_ts: Vec<_> = ts[1..]
                .iter()
                .map(|t| ChainAlternative {
                    t: t.dupe(),
                    chain: chain.dupe(),
                })
                .collect();
            new_try_ts.extend(try_ts_on_failure.iter().cloned());
            lookup(
                cx,
                env,
                trace,
                hd,
                &LookupData {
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
                    strictness_kind: *strictness_kind,
                },
            )?;
        }
        // Instances of classes may have their fields looked up.
        (
            DefT(_, deref!(InstanceT(inst_t))),
            LookupData {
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
                strictness_kind,
            },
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
                let access_strictness_kind = *strictness_kind;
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
                    lookup(
                        cx,
                        env,
                        trace,
                        &next,
                        &LookupData {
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
                            strictness_kind: *strictness_kind,
                        },
                    )?;
                }
            }
        }
        // Objects may have their fields looked up.
        (
            DefT(_, deref!(ObjT(o))),
            LookupData {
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
                strictness_kind,
            },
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
                    lookup(
                        cx,
                        env,
                        trace,
                        &next,
                        &LookupData {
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
                            strictness_kind: *strictness_kind,
                        },
                    )?;
                }
            }
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            LookupData {
                reason: reason_op,
                lookup_kind,
                propref,
                lookup_action: action,
                ..
            },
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
        // At the end of a prototype chain, when the property is not found, we always try to look
        // it up in the next element in the list try_ts_on_failure. (`__proto__` is a getter/setter
        // on Object.prototype.)
        (_, lookup_data)
            if is_extends_use_t_root(l.deref())
                && !lookup_data.try_ts_on_failure.is_empty()
                && prop_missing_from_lookup_terminal(
                    l,
                    &lookup_data.lookup_kind,
                    &lookup_data.propref,
                ) =>
        {
            lookup_in_next_alternative(cx, env, trace, lookup_data)?;
        }
        // A batched lookup reaches the end of the prototype chain with a mix of
        // properties the prototype itself provides and properties that are missing
        // everywhere. Peel the former off into their own lookups so that the arms
        // below see a batch whose properties are all missing and can report them
        // together.
        (
            _,
            LookupData {
                reason,
                lookup_kind,
                indexer_fallback,
                try_ts_on_failure,
                propref: _,
                lookup_action:
                    deref!(LookupAction::LookupPropsForSubtyping(deref!(
                        lookup_props_data
                    ))),
                method_accessible,
                ids,
                chain,
                ignore_dicts,
                strictness_kind,
            },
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
                lookup(
                    cx,
                    env,
                    trace,
                    l,
                    &LookupData {
                        reason: reason.dupe(),
                        lookup_kind: lookup_kind.clone(),
                        indexer_fallback: indexer_fallback.clone(),
                        try_ts_on_failure: Rc::from([]),
                        propref: Box::new(propref.clone()),
                        lookup_action: Box::new(LookupAction::LookupPropsForSubtyping(Box::new(
                            LookupPropsForSubtypingData {
                                props: props.dupe(),
                                ..lookup_props_data.clone()
                            },
                        ))),
                        ids: ids.dupe(),
                        chain: chain.dupe(),
                        method_accessible: *method_accessible,
                        ignore_dicts: *ignore_dicts,
                        strictness_kind: *strictness_kind,
                    },
                )
            };
            for prop in provided {
                relookup(Rc::from([prop.clone()]))?;
            }
            relookup(missing.into_iter().cloned().collect())?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupData {
                reason: reason_op,
                try_ts_on_failure,
                propref: deref!(PropRef::Named { name, .. }),
                lookup_action:
                    deref!(LookupAction::ReadProp(deref!(ReadPropData {
                        use_op: _,
                        obj_t: lookup_l,
                        tout,
                    }))),
                ..
            },
        ) if try_ts_on_failure.is_empty() && name == &Name::new("__proto__") => {
            // __proto__ is a getter/setter on Object.prototype
            let collector = type_collector::TypeCollector::create();
            helpers::get_proto(cx, env, Some(trace), reason_op, lookup_l, &collector)?;
            for proto in collector.collect_to_vec() {
                tout.add(proto);
            }
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupData {
                reason: reason_op,
                try_ts_on_failure,
                propref: deref!(PropRef::Named { name, .. }),
                lookup_action: deref!(LookupAction::WriteProp(_)),
                ..
            },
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
            LookupData {
                reason: reason_op,
                try_ts_on_failure,
                propref: deref!(PropRef::Named { name, .. }),
                ..
            },
        ) if try_ts_on_failure.is_empty() && flow_js_utils::is_object_prototype_method(name) => {
            // TODO: These properties should go in Object.prototype. Currently we
            // model Object.prototype as a ObjProtoT, as an optimization against a
            // possible deluge of shadow properties on Object.prototype, since it
            // is shared by every object.
            let obj = helpers::get_builtin_type(cx, env, Some(trace), reason_op, None, "Object")?;
            lookup(cx, env, trace, &obj, data)?;
        }
        (
            FunProtoT(_),
            LookupData {
                reason: reason_op,
                propref:
                    deref!(PropRef::Named {
                        reason: reason_prop,
                        name,
                        ..
                    }),
                ..
            },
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
            lookup(cx, env, trace, &fun, data)?;
        }
        (
            DefT(_, deref!(NullT(_))),
            LookupData {
                reason: reason_op,
                lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                indexer_fallback,
                try_ts_on_failure,
                propref: propref @ deref!((PropRef::Named { .. } | PropRef::Constructor(_))),
                lookup_action: action,
                ids,
                ..
            },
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
            LookupData {
                lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                try_ts_on_failure,
                propref,
                lookup_action: action,
                ..
            },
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
            lookup(
                cx,
                env,
                trace,
                strict_obj,
                &LookupData {
                    propref: Box::new(propref),
                    lookup_action: Box::new(action),
                    chain: Chain::new(),
                    ..data.clone()
                },
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupData {
                reason: reason_op,
                lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                indexer_fallback,
                try_ts_on_failure,
                propref: propref @ deref!((PropRef::Named { .. } | PropRef::Constructor(_))),
                lookup_action: action,
                ids,
                ..
            },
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
            LookupData {
                reason: reason_op,
                lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                try_ts_on_failure,
                propref: propref @ deref!(PropRef::Computed { type_: elem_t, .. }),
                lookup_action: action,
                ..
            },
        ) if try_ts_on_failure.is_empty() => {
            strict_computed_lookup_failed(
                cx, env, trace, l, reason_op, strict_obj, propref, elem_t, action,
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_),
            LookupData {
                reason: reason_op,
                lookup_kind: deref!(LookupKind::Strict(strict_obj)),
                try_ts_on_failure,
                propref: propref @ deref!(PropRef::Computed { type_: elem_t, .. }),
                lookup_action: action,
                ..
            },
        ) if try_ts_on_failure.is_empty() => {
            strict_computed_lookup_failed(
                cx, env, trace, l, reason_op, strict_obj, propref, elem_t, action,
            )?;
        }
        (
            ObjProtoT(_) | FunProtoT(_) | DefT(_, deref!(NullT(_))),
            LookupData {
                reason: reason_op,
                lookup_kind:
                    deref!(LookupKind::NonstrictReturning(deref!(
                        NonstrictReturningData(t_opt, test_opt)
                    ))),
                indexer_fallback,
                try_ts_on_failure,
                propref,
                lookup_action: action,
                ids,
                ..
            },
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
                    Some((not_found, LookupDefaultResult::Lookup(default_lookup))) => {
                        lookup(cx, env, trace, not_found, default_lookup)?;
                    }
                    None => {}
                }
            }
        }
        // `Object.prototype` and `Function.prototype` otherwise have the properties of the
        // `Object` and `CallableFunction` classes.
        (ObjProtoT(reason), _) => {
            let obj_proto =
                helpers::get_builtin_type(cx, env, Some(trace), reason, Some(true), "Object")?;
            lookup(cx, env, trace, &obj_proto, data)?;
        }
        (FunProtoT(reason), _) => {
            let fun_proto = helpers::get_builtin_type(
                cx,
                env,
                Some(trace),
                reason,
                Some(true),
                "CallableFunction",
            )?;
            lookup(cx, env, trace, &fun_proto, data)?;
        }
        // A type with no properties to look up does not have the property either, so it is
        // looked up in the next element of try_ts_on_failure, as at the end of a prototype chain.
        (_, lookup_data) if !lookup_data.try_ts_on_failure.is_empty() => {
            lookup_in_next_alternative(cx, env, trace, lookup_data)?;
        }
        (
            _,
            LookupData {
                propref,
                lookup_action,
                ..
            },
        ) => {
            default_resolve::default_resolve_lookup_action(
                reason_of_t(l).loc().dupe(),
                lookup_action,
            );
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
    }
    Ok(())
}

/// Continues a lookup ([LookupData]) that has not found its property with the next of the types
/// the property may be in instead, such as the next member of an intersection.
fn lookup_in_next_alternative<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    data: &LookupData,
) -> Result<(), FlowJsException> {
    let Some((next, rest)) = data.try_ts_on_failure.split_first() else {
        return Ok(());
    };
    lookup(
        cx,
        env,
        trace,
        &next.t,
        &LookupData {
            try_ts_on_failure: rest.into(),
            chain: data.chain.resume(&next.chain),
            ..data.clone()
        },
    )
}

/// Calls the method `data.propref` on `obj` as `data` says, or reads it for
/// `MethodAction::NoMethodAction`. `obj` is concretized as these calls took it, and the method is
/// called on each of its possible types where that type was reached, as a use flowing in its place
/// would be. Under `trace` the call is part of the flow that runs it; without one it is a flow of
/// its own, which reports reaching the recursion limit at the call.
pub(super) fn method<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    obj: &Type,
    data: &MethodTData<Cx>,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match method(cx, env, Some(DepthTrace::dummy_trace()), obj, data) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&data.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(data.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForMethod {
            use_op: data.use_op.dupe(),
            prop_reason: data.prop_reason.dupe(),
            prop_name: name_of_propref(&data.propref),
        },
        cx,
        env,
        trace,
        &data.reason,
        obj,
        |cx,
         Reached {
             t,
             env,
             trace,
             use_op,
         }| match use_op {
            // A frame the concretization put on the call's use, such as that of a deep read-only
            // value.
            Some(use_op) if !use_op.ptr_eq(&data.use_op) => method_at(
                cx,
                &env,
                trace,
                &t,
                &MethodTData {
                    use_op,
                    ..data.clone()
                },
            ),
            _ => method_at(cx, &env, trace, &t, data),
        },
    )
}

/// `method` on `l`, a possible type of the object, under the env where it was reached.
fn method_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    data: &MethodTData<Cx>,
) -> Result<(), FlowJsException> {
    let MethodTData {
        use_op,
        reason: reason_call,
        prop_reason: reason_lookup,
        propref,
        method_action: action,
    } = data;
    match l.deref() {
        // A method of a type known only through its bound is called with that type as `this`, on
        // the bound distributed over its members, or on the bound itself once it is concrete.
        _ if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l) => {
            let generic_this = bounded_id.with_bound(reason.dupe(), bound.dupe());
            let data = MethodTData {
                method_action: Box::new(helpers::with_meth_generic_this(generic_this, action)),
                ..data.clone()
            };
            if !helpers::is_concrete(&bound) {
                let repos_bound =
                    helpers::reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
                return helpers::seal_generic(
                    cx,
                    env,
                    trace,
                    reason,
                    &bounded_id,
                    &repos_bound,
                    |cx, env, trace, sealed| method(cx, env, Some(trace), sealed, &data),
                );
            }
            let t = match helpers::distribute_bound(cx, env, trace, reason, &bound, &bounded_id)? {
                Some(t) => t,
                None => helpers::reposition_reason(cx, env, Some(trace), reason, false, &bound)?,
            };
            method(cx, env, Some(trace), &t, &data)?;
        }
        // ******************************
        // * functions statics - part A *
        // ******************************
        #[rustfmt::skip]
        DefT(reason, deref!(FunT(static_, _)))
        | DefT(_, deref!(PolyT(deref!(PolyTData {
            t_out: deref!(DefT(reason, deref!(FunT(static_, _)))), ..
        })))) => {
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
                    let data = GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                        strictness_kind: cx.type_strictness_kind(),
                    };
                    get_prop_repositioned(cx, env, trace, reason, &method_static, &data)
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
        #[rustfmt::skip]
        DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
            tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
        })))) => {
            let reason_op = flow_js_utils::primary_reason_of_use_op(use_op)
                .unwrap_or_else(|| reason_tapp.dupe());
            let poly_t = (
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec())
                    .expect("should have nonempty polymorphic type parameters"),
                t.dupe(),
            );
            let call = if env.in_implicit_instantiation() {
                None
            } else {
                match action.as_ref() {
                    MethodAction::CallM(call) => {
                        Some((&call.methodcalltype, &call.return_hint, None))
                    }
                    MethodAction::ChainM(chain) => Some((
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
            };
            let (t_, _) = if let Some((call, return_hint, optional_chain)) = call {
                let check = ImplicitInstantiationCheck {
                    lhs: l.dupe(),
                    poly_t: (poly_t.0, poly_t.1, poly_t.2, *strictness_kind),
                    operation: (
                        use_op.dupe(),
                        reason_op.dupe(),
                        Operation::Method {
                            prop_reason: reason_lookup.dupe(),
                            propref: propref.as_ref().clone(),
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
                    use_op.dupe(),
                    &reason_op,
                    reason_tapp,
                )?
            } else {
                // Nothing solves the type arguments for a use other than a call, so they are the
                // bounds of the type parameters, as for the statics of a polymorphic class.
                let targs = flow_js_utils::instantiate_poly_param_upper_bounds(cx, &poly_t.1)
                    .into_iter()
                    .map(|t| (t, None))
                    .collect();
                flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    &reason_op,
                    reason_tapp,
                    TypeArgCheck::Bounds,
                    poly_t.0,
                    &poly_t.1,
                    poly_t.2,
                    targs,
                )?
            };
            method(cx, env, Some(trace), &t_, data)?;
        }
        // Since we don't know the signature of a method on AnyT, assume every
        // parameter is an AnyT.
        AnyT(_, _) | PlaceholderT(_) => match action.as_ref() {
            MethodAction::NoMethodAction(prop_t) => {
                let any = flow_js_utils::untyped_any_result(
                    l,
                    type_util::reason_of_propref(propref).dupe(),
                );
                prop_t.add(any);
            }
            MethodAction::CallM(
                deref!(CallMData {
                    methodcalltype,
                    specialized_callee,
                    ..
                }),
            ) => {
                let any = flow_js_utils::untyped_any_result(l, reason_call.dupe());
                call_args_iter(
                    |t| {
                        rec_flow_t(cx, env, trace, use_op.dupe(), (t, &any))?;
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
            MethodAction::ChainM(..) => {
                let any = flow_js_utils::untyped_any_result(l, reason_call.dupe());
                apply_method_action(
                    cx,
                    env,
                    trace,
                    &any,
                    use_op.dupe(),
                    reason_call.dupe(),
                    l.dupe(),
                    action,
                )?;
            }
        },
        // ********************************
        // * ... and their methods called *
        // ********************************
        DefT(_, deref!(InstanceT(inst_t))) => {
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
                    let access_strictness_kind = cx.type_strictness_kind();
                    let lookup_kind = instance_lookup_kind(
                        cx,
                        reason_lookup,
                        method_accessible,
                        l,
                        propref,
                        lookup_action.clone(),
                        access_strictness_kind,
                    );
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
            // `call` will set its own ops during the call. if `funt` is something
            // else, then something like calling `void` doesn't need the op either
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
        DefT(_, deref!(ObjT(_)))
            if name_of_propref(propref).is_some_and(|name| name.matches_str("constructor")) =>
        {
            add_specialized_callee_method_action(env, &any_t::untyped(reason_call.dupe()), action)?;
        }
        DefT(reason_obj, deref!(ObjT(o))) => {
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
        DefT(_, deref!(ArrT(_)))
            if name_of_propref(propref).is_some_and(|name| name.matches_str("constructor")) =>
        {
            add_specialized_callee_method_action(env, &any_t::untyped(reason_call.dupe()), action)?;
        }
        // *****************
        // * class statics *
        // *****************
        DefT(reason, deref!(ClassT(instance))) => {
            let statics = helpers::get_statics(cx, env, Some(trace), use_op, reason, instance)?;
            let method_type = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    let data = GetPropTData {
                        use_op: use_op.dupe(),
                        reason: reason_lookup.dupe(),
                        id: None,
                        from_annot: false,
                        skip_optional: false,
                        propref: propref.clone(),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                        strictness_kind: cx.type_strictness_kind(),
                    };
                    for static_ in &statics {
                        get_prop_repositioned(cx, env, trace, reason, static_, &data)?;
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
        // *********
        // * enums *
        // *********
        DefT(
            _,
            deref!(EnumObjectT {
                enum_value_t,
                enum_info
            }),
        ) if matches!(**propref, PropRef::Named { .. }) => {
            let t = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    let representation_t = match EnumInfo::deref(enum_info) {
                        EnumInfoInner::ConcreteEnum(ce) => &ce.representation_t,
                        EnumInfoInner::AbstractEnum { representation_t } => representation_t,
                    };
                    let proto = enum_proto(
                        cx,
                        env,
                        reason_lookup.dupe(),
                        l.dupe(),
                        enum_value_t.dupe(),
                        representation_t.dupe(),
                    );
                    get_prop(
                        cx,
                        env,
                        Some(trace),
                        &proto,
                        &GetPropTData {
                            use_op: use_op.dupe(),
                            reason: reason_lookup.dupe(),
                            id: None,
                            from_annot: false,
                            skip_optional: false,
                            propref: propref.clone(),
                            tout: tout.dupe(),
                            hint: hint_unavailable(),
                            strictness_kind: cx.type_strictness_kind(),
                        },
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
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        DefT(_, deref!(EnumValueT(enum_info))) if matches!(**propref, PropRef::Named { .. }) => {
            let representation_t = match EnumInfo::deref(enum_info) {
                EnumInfoInner::ConcreteEnum(ce) => &ce.representation_t,
                EnumInfoInner::AbstractEnum { representation_t } => representation_t,
            };
            let enum_value_proto = get_builtin_typeapp(
                cx,
                env,
                reason_lookup,
                None,
                "$EnumValueProto",
                vec![l.dupe(), representation_t.dupe()],
            );
            let t = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_lookup.dupe(),
                |cx, tout| {
                    get_prop(
                        cx,
                        env,
                        Some(trace),
                        &enum_value_proto,
                        &GetPropTData {
                            use_op: use_op.dupe(),
                            reason: reason_lookup.dupe(),
                            id: None,
                            from_annot: false,
                            skip_optional: false,
                            propref: propref.clone(),
                            tout: tout.dupe(),
                            hint: hint_unavailable(),
                            strictness_kind: cx.type_strictness_kind(),
                        },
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
                reason_call.dupe(),
                l.dupe(),
                action,
            )?;
        }
        IntersectionT(_, rep) => {
            speculation_kit::try_method_intersection(cx, env, trace, data, l.dupe(), rep)?;
        }
        // A union here is a union of literals of one kind, kept whole. Of its members, which would
        // all fail alike, a single member is tried first, and if it fails only its error is
        // reported.
        UnionT(_, rep) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            let called_single = match representative {
                None => false,
                Some(representative) => {
                    let spec_data = MethodTData {
                        use_op: UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe()))),
                        ..data.clone()
                    };
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            method(cx, env, Some(trace), representative, &spec_data)
                        }),
                    ) {
                        Err(FlowJsException::SpeculationSingletonError) => {
                            let use_op = flow_js_utils::union_representative_use_op(
                                cx,
                                l,
                                representative,
                                use_op.dupe(),
                            );
                            method(
                                cx,
                                env,
                                Some(trace),
                                representative,
                                &MethodTData {
                                    use_op,
                                    ..data.clone()
                                },
                            )?;
                            true
                        }
                        Ok(()) => false,
                        Err(e) => return Err(e),
                    }
                }
            };
            if !called_single {
                for member in rep.members_iter() {
                    method(cx, env, Some(trace), member, data)?;
                }
            }
        }
        _ => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    flow_js_utils::incompatible_method(data),
                    Some(use_op.dupe()),
                ),
            )?;
            default_resolve::default_resolve_method(env, None, reason_of_t(l).loc().dupe(), data);
        }
    }
    Ok(())
}

/// Reads the property `data.propref` of `obj` into `data.tout`. `obj` is concretized as these
/// reads took it, and the property is read from each of its possible types where that type was
/// reached, as a use flowing in its place would be. Under `trace` the read is part of the flow
/// that runs it; without one it is a flow of its own, which reports reaching the recursion limit
/// at the read.
pub(super) fn get_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    obj: &Type,
    data: &GetPropTData<Cx>,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match get_prop(cx, env, Some(DepthTrace::dummy_trace()), obj, data) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&data.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(data.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForGetProp {
            use_op: data.use_op.dupe(),
            propref: data.propref.as_ref().clone(),
        },
        cx,
        env,
        trace,
        &data.reason,
        obj,
        |cx,
         Reached {
             t,
             env,
             trace,
             use_op,
         }| match use_op {
            // A frame the concretization put on the read's use, such as that of a deep read-only
            // value, or the use of an export read off a namespace.
            Some(use_op) if !use_op.ptr_eq(&data.use_op) => get_prop_at(
                cx,
                &env,
                trace,
                &t,
                &GetPropTData {
                    use_op,
                    ..data.clone()
                },
            ),
            _ => get_prop_at(cx, &env, trace, &t, data),
        },
    )
}

/// Repositions each possible type of `obj` to `reason`, where it is used, and reads the property
/// of `data` from it where it was reached, as `flow_repositioned_lower` flows each into a use.
pub(super) fn get_prop_repositioned<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    obj: &Type,
    data: &GetPropTData<Cx>,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForReposLower,
        cx,
        env,
        trace,
        reason,
        obj,
        |cx, Reached { t, env, trace, .. }| match t.deref() {
            // The read of an implicitly instantiated type argument is under its frame.
            OpenT(tvar) => {
                let data = GetPropTData {
                    use_op: UseOp::frame(
                        VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                        data.use_op.dupe(),
                    ),
                    ..data.clone()
                };
                let t = cx.resolve_tvar(tvar.id() as i32);
                get_prop_repositioned(cx, &env, trace, reason, &t, &data)
            }
            _ => {
                let repos = helpers::reposition_reason(cx, &env, Some(trace), reason, false, &t)?;
                get_prop(cx, &env, Some(trace), &repos, data)
            }
        },
    )
}

/// `get_prop` on `l`, a possible type of the object, under the env where it was reached.
fn get_prop_at<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    data: &GetPropTData<Cx>,
) -> Result<(), FlowJsException> {
    match l.deref() {
        // Support `new this.constructor ()`: the constructor of a type known only through an
        // instance bound narrows the bound, and waits for a bound that is not concrete yet.
        _ if let PropRef::Named {
            reason: prop_reason,
            name: prop_name,
            ..
        } = data.propref.as_ref()
            && prop_name.matches_str("constructor")
            && let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l)
            && (!helpers::is_concrete(&bound)
                || matches!(bound.deref(), DefT(_, deref!(InstanceT(_))))) =>
        {
            if !helpers::is_concrete(&bound) {
                let repos_bound =
                    helpers::reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
                return helpers::seal_generic(
                    cx,
                    env,
                    trace,
                    reason,
                    &bounded_id,
                    &repos_bound,
                    |cx, env, trace, sealed| get_prop(cx, env, Some(trace), sealed, data),
                );
            }
            let with_tout = |tout: type_collector::TypeCollector| GetPropTData {
                propref: Box::new(type_util::mk_named_prop(
                    prop_reason.dupe(),
                    false,
                    prop_name.dupe(),
                )),
                tout,
                ..data.clone()
            };
            helpers::narrow_bound(
                cx,
                env,
                trace,
                reason,
                &bound,
                &bounded_id,
                &|| {
                    helpers::NARROWING_KEY_COLLECTOR
                        .with(|collector| Narrowing::GetProp(Rc::new(with_tout(collector.dupe()))))
                },
                &|cx, bound_env, narrowed| {
                    let repos_bound =
                        helpers::reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
                    get_prop(
                        cx,
                        bound_env,
                        Some(trace),
                        &repos_bound,
                        &with_tout(narrowed.dupe()),
                    )
                },
                Cont::Collect(data.tout.dupe()),
            )?;
        }
        // Cases of an intersection need to produce errors on non-existent
        // properties instead of a default, so that other cases may be tried
        // instead and succeed.
        IntersectionT(_, _) if data.id.is_some() => {
            get_prop(
                cx,
                env,
                Some(trace),
                l,
                &GetPropTData {
                    id: None,
                    ..data.clone()
                },
            )?;
        }
        IntersectionT(_, rep) => {
            speculation_kit::try_get_prop_intersection(cx, env, trace, data, l.dupe(), rep)?;
        }
        // *****************************
        // * ... and their fields read *
        // *****************************
        // `x.constructor` is the class, unless a field of that name types it.
        DefT(r, deref!(InstanceT(_)))
            if let PropRef::Named { name, .. } = data.propref.as_ref()
                && name.matches_str("constructor") =>
        {
            let t = match helpers::constructor_field(cx, env, trace, l)? {
                Some(p) if let Some(t) = property::read_t(&p) => t,
                _ => type_util::class_type(l.dupe(), r.annot_loc().map(|a| a.dupe())),
            };
            data.tout.add(t);
        }
        DefT(_, deref!(InstanceT(inst_t))) => {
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
            let access_strictness_kind = data.strictness_kind;
            let lookup_kind = instance_lookup_kind(
                cx,
                &data.reason,
                method_accessible,
                l,
                &data.propref,
                lookup_action.clone(),
                access_strictness_kind,
            );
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
        DefT(_, deref!(ObjT(_)))
            if name_of_propref(&data.propref)
                .is_some_and(|name| name.matches_str("constructor")) =>
        {
            data.tout.add(unsoundness::why(
                UnsoundnessKind::Constructor,
                data.reason.dupe(),
            ));
        }
        DefT(reason_obj, deref!(ObjT(o))) => {
            let lookup_info = data
                .id
                .map(|id| (id, LookupDefaultResult::Collect(data.tout.dupe())));
            let access_strictness_kind = data.strictness_kind;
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
        AnyT(_, _) | PlaceholderT(_) => {
            if let Some(id) = data.id {
                cx.test_prop_hit(id);
            }
            data.tout
                .add(flow_js_utils::untyped_any_result(l, data.reason.dupe()));
        }
        DefT(_, deref!(ArrT(_)))
            if name_of_propref(&data.propref)
                .is_some_and(|name| name.matches_str("constructor")) =>
        {
            data.tout.add(unsoundness::why(
                UnsoundnessKind::Constructor,
                data.reason.dupe(),
            ));
        }
        // *************************
        // * Tuple "length" access *
        // *************************
        #[rustfmt::skip]
        DefT(reason, deref!(ArrT(deref!(TupleAT(deref!(TupleATData {
            arity, inexact, rest, ..
        }))))))
            if let PropRef::Named { name, .. } = data.propref.as_ref()
                && name == &Name::new("length") =>
        {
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
        // *****************************************
        // * classes can have their prototype read *
        // *****************************************
        DefT(reason, deref!(ClassT(instance)))
            if let PropRef::Named { name, .. } = data.propref.as_ref()
                && name == &Name::new("prototype") =>
        {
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
        // *********
        // * enums *
        // *********
        DefT(
            _,
            deref!(EnumObjectT {
                enum_value_t,
                enum_info
            }),
        ) if let PropRef::Named {
            reason: prop_reason,
            name: member_name,
            ..
        } = data.propref.as_ref()
            && let EnumInfoInner::ConcreteEnum(enum_info) = EnumInfo::deref(enum_info) =>
        {
            let access_strictness_kind = data.strictness_kind;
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
        // A union here is a union of literals of one kind, kept whole. Of its members, which would
        // all fail alike, a single member is tried first, and if it fails only its error is
        // reported.
        UnionT(_, rep) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            let read_single = match representative {
                None => false,
                Some(representative) => {
                    let spec_data = GetPropTData {
                        use_op: UseOp::op(RootUseOp::Speculation(Arc::new(data.use_op.dupe()))),
                        ..data.clone()
                    };
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            get_prop(cx, env, Some(trace), representative, &spec_data)
                        }),
                    ) {
                        Err(FlowJsException::SpeculationSingletonError) => {
                            let use_op = flow_js_utils::union_representative_use_op(
                                cx,
                                l,
                                representative,
                                data.use_op.dupe(),
                            );
                            get_prop(
                                cx,
                                env,
                                Some(trace),
                                representative,
                                &GetPropTData {
                                    use_op,
                                    ..data.clone()
                                },
                            )?;
                            true
                        }
                        Ok(()) => false,
                        Err(e) => return Err(e),
                    }
                }
            };
            if !read_single {
                for member in rep.members_iter() {
                    get_prop(cx, env, Some(trace), member, data)?;
                }
            }
        }
        _ => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    flow_js_utils::incompatible_get_prop(data),
                    Some(data.use_op.dupe()),
                ),
            )?;
            default_resolve::default_resolve_get_prop(reason_of_t(l).loc().dupe(), data);
        }
    }
    Ok(())
}

/// Where a walk up a prototype chain ([LookupData], [check_extends]) goes from the instance or
/// object `link` it has just searched: up to `next`, with `link` added to the chain. A walk that
/// has passed `link` before has gone around a cycle, and what lies beyond holds nothing it has
/// not seen ([ChainAlternative]): it moves on to the alternatives it has left, as at the end of a
/// chain, and with none left it ends without an answer, as a repeated constraint does. So does a
/// walk that passed `link` on an earlier chain and has alternatives left. Without any, it goes on
/// up, since how the last chain ends decides how the walk ends.
pub(super) fn chain_next(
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
    k: &Cont,
) -> Result<(), FlowJsException> {
    let concretize = |cx: &mut Context<'_>, t: &Type, this_t: Option<&Type>| match this_t {
        Some(this_t) => helpers::possible_concrete_types_for_class_extends(
            cx,
            env,
            Some(trace),
            reason_of_t(t),
            t,
            this_t,
        ),
        None => {
            helpers::possible_concrete_types_for_inspection(cx, env, Some(trace), reason_of_t(t), t)
        }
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

/// Specializes `this` to `this` in the class `c`, and continues with `k` on the instance that
/// results. A class can be its own super (`class S extends (R as Class<S>)`), and walking up its
/// supers then reaches the same this-specialization for the same continuation again, which is not
/// done again.
pub(super) fn this_specialize<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    r: &Reason,
    this: &Type,
    c: &Type,
    k: &Cont,
) -> Result<(), FlowJsException> {
    let key = (c.dupe(), this.dupe(), k.clone());
    if !cx.enter_this_specialization(key.clone()) {
        return Ok(());
    }
    let result = this_specialize_concrete(cx, env, trace, r, this, c, k);
    cx.leave_this_specialization(&key);
    result
}

fn this_specialize_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    r: &Reason,
    this: &Type,
    c: &Type,
    k: &Cont,
) -> Result<(), FlowJsException> {
    for l in helpers::possible_concrete_types_for_this_specialize(cx, env, Some(trace), r, c)? {
        match l.deref() {
            // this-specialize a this-abstracted class, or a this-abstracted interface, by
            // substituting This
            DefT(_, deref!(ClassT(deref!(ThisInstanceT(data))))) | ThisInstanceT(data) => {
                let def_t = flow_js_utils::this_specialize_instance(
                    cx,
                    &l,
                    &data.reason,
                    &data.instance,
                    &data.subst_name,
                    this,
                );
                continue_repos(cx, env, trace, r, false, &def_t, k)?;
            }
            // this-specialization of non-this-abstracted classes is a no-op
            DefT(_, deref!(ClassT(i))) => {
                // TODO: check that this is a subtype of i?
                continue_repos(cx, env, trace, r, false, i, k)?;
            }
            // Extending a value with a construct signature; see
            // [this_specialize_constructor].
            DefT(_, deref!(InstanceT(_))) => {
                this_specialize_constructor(cx, env, trace, &l, r, this, k)?;
            }
            AnyT(_, _) | PlaceholderT(_) => {
                continue_repos(cx, env, trace, r, false, &l, k)?;
            }
            IntersectionT(_, rep) => {
                let concretize =
                    |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                        helpers::possible_concrete_types_for_inspection(
                            cx,
                            env,
                            Some(trace),
                            reason_of_t(t),
                            t,
                        )
                    };
                if flow_js_utils::is_inheritable(&concretize, cx, &l)? {
                    this_specialize_constructor(cx, env, trace, &l, r, this, k)?;
                } else {
                    let members: Vec<Type> = rep.members_iter().duped().collect();
                    let cases: Vec<
                        Box<
                            dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                                + '_,
                        >,
                    > = members
                        .iter()
                        .map(|member| {
                            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                                this_specialize(cx, env, trace, r, this, member, k)
                            }) as _
                        })
                        .collect();
                    let loc = reason_of_t(&l).loc().dupe();
                    speculation_kit::try_custom(
                        cx,
                        env,
                        None,
                        None,
                        Some(Box::new(move |_: &mut Context<'cx>, _: &FlowJsEnv| {
                            default_resolve::default_resolve_cont(loc, k)
                        })),
                        r.loc().dupe(),
                        cases,
                    )?;
                }
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    flow_js_utils::incompatible_type_error(
                        &l,
                        IncompatibleUpperData {
                            loc: r.loc().dupe(),
                            kind: UpperKind::IncompatibleThisSpecializeT,
                        },
                        None,
                    ),
                )?;
                default_resolve::default_resolve_cont(reason_of_t(&l).loc().dupe(), k)?;
            }
        }
    }
    Ok(())
}

/// Checks the application `lower` of a polymorphic type against the application `upper`, as the
/// subtyping of two type applications does, with the use `use_op`. The polymorphic types that they
/// apply are concretized, the upper one first, and each pair is compared where the lower one was
/// reached, under the type application expansions that reached it: see [compare_applied_polys].
/// They are compared rather than the types written in the applications, which can reach the same
/// polymorphic type in different ways.
pub(super) fn compare_type_apps<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    lower: &TypeAppTData,
    upper: &TypeAppTData,
) -> Result<(), FlowJsException> {
    for_each_applied_poly(
        cx,
        env,
        trace,
        &upper.reason,
        &upper.use_op,
        &upper.type_,
        &|cx, env, trace, upper_op, upper_poly| {
            for_each_applied_poly(
                cx,
                env,
                trace,
                &lower.reason,
                &lower.use_op,
                &lower.type_,
                &|cx, env, trace, lower_op, lower_poly| {
                    compare_applied_polys(
                        cx,
                        env,
                        trace,
                        use_op,
                        (lower, lower_op, lower_poly),
                        (upper, upper_op, upper_poly),
                    )
                },
            )
        },
    )
}

/// Goes on with `k` from each polymorphic type that `c`, the type that the type application with
/// the reason `reason` and the use `op` applies, concretizes to, where it was reached. The members
/// of an intersection are tried in turn, as for any other use of an intersection. Applying a type
/// that is not polymorphic is reported where the type application is written, so it is not
/// compared.
fn for_each_applied_poly<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    op: &UseOp,
    c: &Type,
    k: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        DepthTrace,
        &UseOp,
        &PolyTData,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForTypeApps,
        cx,
        env,
        trace,
        reason,
        c,
        |cx, Reached { t, env, trace, .. }| match t.deref() {
            DefT(_, deref!(PolyT(poly))) => k(cx, &env, trace, op, poly),
            IntersectionT(_, rep) => {
                let member_op =
                    VirtualUseOp::op(VirtualRootUseOp::Speculation(Arc::new(op.dupe())));
                let cases: Vec<
                    Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                            + '_,
                    >,
                > = rep
                    .members_iter()
                    .map(|member| {
                        let member_op = member_op.dupe();
                        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            for_each_applied_poly(cx, env, trace, reason, &member_op, member, k)
                        }) as _
                    })
                    .collect();
                speculation_kit::try_custom(
                    cx,
                    &env,
                    Some(op.dupe()),
                    None,
                    None,
                    reason.loc().dupe(),
                    cases,
                )
            }
            _ => Ok(()),
        },
    )
}

/// Compares the application `lower` of the polymorphic type `poly1` with the application `upper` of
/// `poly2`, with the uses `op1` and `op2` of the applications. Applications of the same polymorphic
/// type compare their type arguments only, by the variances of its type parameters under the
/// strictness that the applications produce, as long as those are the variances of the polymorphic
/// type: a TypeScript alias is only covariant in a type parameter that declares no variance if the
/// parameter occurs covariantly in it. Applications with the same type arguments are the same type
/// whatever the variances. Other applications are expanded and the expansions compared.
fn compare_applied_polys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    (lower, op1, poly1): (&TypeAppTData, &UseOp, &PolyTData),
    (upper, op2, poly2): (&TypeAppTData, &UseOp, &PolyTData),
) -> Result<(), FlowJsException> {
    let TypeAppTData {
        reason: r1,
        targs: ts1,
        from_value: fv1,
        strictness_kind: s1,
        ..
    } = lower;
    let TypeAppTData {
        reason: r2,
        targs: ts2,
        from_value: fv2,
        strictness_kind: s2,
        ..
    } = upper;
    let PolyTData {
        tparams_loc: tparams_loc1,
        tparams: xs1,
        t_out: t1,
        id: id1,
        strictness_kind: lower_strictness_kind,
        ..
    } = poly1;
    let PolyTData {
        tparams_loc: tparams_loc2,
        tparams: xs2,
        t_out: t2,
        id: id2,
        strictness_kind: upper_strictness_kind,
        ..
    } = poly2;
    if id1 == id2
        && ts1.len() == ts2.len()
        && !flow_js_utils::wraps_utility_type(cx, t1)
        && fv1 == fv2
        && (check_polarity::ts_alias_noncovariant_type_params(cx, Some(trace), poly1)?.is_empty()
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
        let lower_strictness_kind = type_subst::type_app_join(t1, *s1).join(*lower_strictness_kind);
        let upper_strictness_kind = type_subst::type_app_join(t1, *s2).join(*upper_strictness_kind);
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
        )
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
        rec_flow_t(cx, env, trace, use_op.dupe(), (&t1_inst, &t2_inst))
    }
}

/// Runs the React tool `tool` on each possible type of the component `component`. `trace` is that
/// of the flow this runs in, if any.
pub(super) fn react_kit<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    use_op: &UseOp,
    reason_op: &Reason,
    component: &Type,
    tool: &react::Tool<Cx>,
) -> Result<(), FlowJsException> {
    // At the top level, the recursion limit is reported as a top-level flow reports it.
    let Some(trace) = trace else {
        return match react_kit(
            cx,
            env,
            Some(DepthTrace::dummy_trace()),
            use_op,
            reason_op,
            component,
            tool,
        ) {
            Err(FlowJsException::LimitExceeded) => {
                let reason = reason_of_t(component);
                let use_op_reason = flow_js_utils::primary_reason_of_use_op(use_op)
                    .unwrap_or_else(|| reason.dupe());
                let loc = pick_recursion_limit_loc(cx, reason, &use_op_reason);
                add_recursion_limit_error(cx, env, loc, Some(use_op.dupe()))
            }
            result => result,
        };
    };
    for l in possible_concrete_types_for_react_kit(cx, env, Some(trace), reason_op, component)? {
        react_kit_concrete(cx, env, trace, use_op, reason_op, &l, tool)?;
    }
    Ok(())
}

/// Runs the React tool `tool` on `l`, a possible type of a component. A polymorphic component is
/// instantiated for the tool, the tool runs with the first member of an intersection that it works
/// with, and it takes the members of a union of literals of one kind alike. A member of an
/// intersection that concretized to several types is their union, and one cut off is `empty`.
fn react_kit_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason_op: &Reason,
    l: &Type,
    tool: &react::Tool<Cx>,
) -> Result<(), FlowJsException> {
    match (l.deref(), tool) {
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
            })))),
            react::Tool::CreateElement(deref!(react::CreateElementData {
                jsx_props,
                return_hint,
                targs,
                tout,
                specialized_component,
                specialized_props,
                ..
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
            let check = || {
                ImplicitInstantiationCheck::of_react_jsx(
                    l.dupe(),
                    (
                        tparams_loc.dupe(),
                        Vec1::try_from_vec(ids.to_vec()).unwrap(),
                        t.dupe(),
                        *strictness_kind,
                    ),
                    use_op.dupe(),
                    reason_op.dupe(),
                    jsx_props.dupe(),
                    targs.dupe(),
                )
            };
            let (t_, inferred_targs) =
                instantiate_poly_call_or_new_with_soln(cx, env, trace, lparts, uparts, check)?;
            let tool = react::Tool::CreateElement(Box::new(react::CreateElementData {
                component: t_.dupe(),
                jsx_props: jsx_props.dupe(),
                return_hint: return_hint.clone(),
                targs: None,
                tout: tout.dupe(),
                inferred_targs: Some(inferred_targs.into()),
                specialized_component: specialized_component.clone(),
                specialized_props: specialized_props.clone(),
            }));
            react_kit(cx, env, Some(trace), use_op, reason_op, &t_, &tool)
        }
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData { tparams, t_out, .. })))),
            react::Tool::GetConfig { .. },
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
            react_kit(cx, env, Some(trace), use_op, reason_op, &t_, tool)
        }
        (IntersectionT(_, rep), _) => {
            let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(use_op.dupe())));
            let cases: Vec<
                Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
            > = rep
                .members_iter()
                .map(|member| {
                    let spec_use_op = spec_use_op.dupe();
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        react_kit_concrete(cx, env, trace, &spec_use_op, reason_op, member, tool)
                    }) as _
                })
                .collect();
            let specialized_callees: Vec<SpecializedCallee> = match tool {
                react::Tool::CreateElement(data) => (data.specialized_component.iter())
                    .chain(&data.specialized_props)
                    .cloned()
                    .collect(),
                react::Tool::ConfigCheck { .. } | react::Tool::GetConfig { .. } => vec![],
            };
            let loc = reason_of_t(l).loc().dupe();
            speculation_kit::try_custom(
                cx,
                env,
                Some(use_op.dupe()),
                Some(&specialized_callees),
                Some(Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    default_resolve::default_resolve_react_tool(
                        cx,
                        &|cx: &mut Context<'cx>, l_inner, u_inner| {
                            FlowJs::flow_with_env(cx, env, l_inner, u_inner)
                        },
                        loc,
                        tool,
                    )
                })),
                reason_op.loc().dupe(),
                cases,
            )
        }
        (UnionT(_, rep), _) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            if let Some(representative) = representative {
                match speculation_kit::try_singleton_custom_throw_on_failure(
                    cx,
                    env,
                    Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        react_kit_concrete(cx, env, trace, use_op, reason_op, representative, tool)
                    }),
                ) {
                    Err(FlowJsException::SpeculationSingletonError) => {
                        let use_op = flow_js_utils::union_representative_use_op(
                            cx,
                            l,
                            representative,
                            use_op.dupe(),
                        );
                        return react_kit_concrete(
                            cx,
                            env,
                            trace,
                            &use_op,
                            reason_op,
                            representative,
                            tool,
                        );
                    }
                    Ok(()) => {}
                    Err(e) => return Err(e),
                }
            }
            rep.members_iter().try_for_each(|member| {
                react_kit_concrete(cx, env, trace, use_op, reason_op, member, tool)
            })
        }
        (DefT(_, deref!(EmptyT)), _) => Ok(()),
        _ => react_kit::run_with_env(cx, env, trace, use_op.dupe(), reason_op, l, tool),
    }
}

/// Calls `callee` as `call` says: with `CallAction::Funcalltype`, checks the call and collects
/// its result; with `CallAction::ConcretizeCallee`, collects the functions it would call. Each
/// possible type of the callee is called where it was reached. `trace` is that of the flow the
/// call runs in, if any.
pub(super) fn call<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    call: &CallTData<Cx>,
    callee: &Type,
) -> Result<(), FlowJsException> {
    // At the top level, the recursion limit is reported as a top-level flow into the call
    // reported it.
    let Some(trace) = trace else {
        return match self::call(cx, env, Some(DepthTrace::dummy_trace()), call, callee) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(callee).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&call.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(call.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForCall(call.use_op.dupe()),
        cx,
        env,
        trace,
        &call.reason,
        callee,
        |cx,
         Reached {
             t,
             env,
             trace,
             use_op,
         }| match use_op {
            // A frame the concretization put on the call's use, such as that of an opaque type's
            // upper bound.
            Some(use_op) if !use_op.ptr_eq(&call.use_op) => call_concrete(
                cx,
                &env,
                trace,
                &CallTData {
                    use_op,
                    ..call.clone()
                },
                &t,
            ),
            _ => call_concrete(cx, &env, trace, call, &t),
        },
    )
}

/// `call` on `l`, a possible type of the callee.
fn call_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    call: &CallTData<Cx>,
    l: &Type,
) -> Result<(), FlowJsException> {
    let with_use_op = |use_op: UseOp| CallTData {
        use_op,
        ..call.clone()
    };
    match (l.deref(), call.call_action.as_ref()) {
        // The call of an implicitly instantiated type argument is under its frame.
        (OpenT(tvar), _) => {
            let call = with_use_op(UseOp::frame(
                VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                call.use_op.dupe(),
            ));
            let t = cx.resolve_tvar(tvar.id() as i32);
            self::call(cx, env, Some(trace), &call, &t)?;
        }
        // A deep read-only map or set is called as a read-only one, under the frame of its deep
        // read-only.
        (DefT(r, deref!(InstanceT(instance))), _)
            if let Some(dro) = instance.inst.inst_react_dro.as_ref()
                && let Some(read_only) =
                    read_only_collection_of_react_dro(cx, env, r, &instance.inst, dro) =>
        {
            let call = with_use_op(UseOp::frame(
                VirtualFrameUseOp::ReactDeepReadOnly(Box::new((dro.0.dupe(), dro.1.clone()))),
                call.use_op.dupe(),
            ));
            self::call(cx, env, Some(trace), &call, &read_only)?;
        }
        // A union here is a union of literals, kept whole. Of its members, which would all fail
        // alike, a single member is tried first, and if it fails only its error is reported.
        (UnionT(_, rep), _) => {
            let representative = match rep.check_enum_with_tag() {
                Some((enums, Some(_))) if enums.len() > 1 => rep.members_iter().next(),
                _ => None,
            };
            let called_single = match representative {
                None => false,
                Some(representative) => {
                    let spec_call = with_use_op(UseOp::op(RootUseOp::Speculation(Arc::new(
                        call.use_op.dupe(),
                    ))));
                    match speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            self::call(cx, env, Some(trace), &spec_call, representative)
                        }),
                    ) {
                        Err(FlowJsException::SpeculationSingletonError) => {
                            let call = with_use_op(flow_js_utils::union_representative_use_op(
                                cx,
                                l,
                                representative,
                                call.use_op.dupe(),
                            ));
                            self::call(cx, env, Some(trace), &call, representative)?;
                            true
                        }
                        Ok(()) => false,
                        Err(e) => return Err(e),
                    }
                }
            };
            if !called_single {
                for member in rep.members_iter() {
                    self::call(cx, env, Some(trace), call, member)?;
                }
            }
        }
        (IntersectionT(_, _), CallAction::ConcretizeCallee(tout)) => {
            tout.add(l.dupe());
        }
        (IntersectionT(_, rep), CallAction::Funcalltype(_)) => {
            // We only call CalleeRecorder here for sig-help information. As far as
            // the typed AST is concerned when dealing with intersections we record
            // the specific branch that was selected. Therefore, we do not record
            // intersections when they are called. The only time when an
            // intersection is allowed is when we have exhausted the branches of a
            // speculation job (this is a Flow error) and fall back to the
            // intersection as the type for the callee node. (This happens in
            // Default_resolver.)
            callee_recorder::add_call_callee(env, callee_recorder::Kind::SigHelp, l.dupe(), call);
            speculation_kit::try_call_intersection(cx, env, trace, call, l.dupe(), rep)?;
        }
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
            _,
        ) => {
            let ids = Vec1::try_from_vec(ids.to_vec()).unwrap();
            let targs = ids.iter().map(|tparam| (tparam.bound.dupe(), None)).collect();
            let (t_, _) = flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
                cx,
                env,
                trace,
                call.use_op.dupe(),
                &call.reason,
                reason_tapp,
                TypeArgCheck::Bounds,
                tparams_loc.dupe(),
                &ids,
                t.dupe(),
                targs,
            )?;
            self::call(cx, env, Some(trace), call, &t_)?;
        }
        // We use the ConcretizeCallee action to simplify types for hint decomposition.
        // After having instantiated polymorphic classes on static calls (case above),
        // we can just return the remaining polymorphic types, since there is not
        // much we can do about them here. These will be handled by the hint
        // decomposition code that has some knowledge of the call arguments.
        (DefT(_, deref!(PolyT(deref!(_)))), CallAction::ConcretizeCallee(tout)) => {
            tout.add(l.dupe());
        }
        // Calls to polymorphic functions may cause non-termination, e.g. when the
        // results of the calls feed back as subtle variations of the original
        // arguments. This is similar to how we may have non-termination with
        // method calls on type applications. Thus, it makes sense to replicate
        // the specialization caching mechanism used for method calls on type applications to
        // avoid non-termination in calls of polymorphic functions.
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
            CallAction::Funcalltype(calltype),
        ) => {
            let CallTData {
                use_op,
                reason: reason_op,
                return_hint,
                ..
            } = call;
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
            let calltype_c = (**calltype).clone();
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
                ..(**calltype).clone()
            };
            let new_call = CallTData {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                call_action: Box::new(CallAction::Funcalltype(Box::new(new_calltype))),
                return_hint: return_hint.clone(),
            };
            self::call(cx, env, Some(trace), &new_call, &t_)?;
        }
        // Components can never be called
        (
            DefT(_, deref!(ReactAbstractComponentT(deref!(_)))),
            CallAction::Funcalltype(calltype),
        ) => {
            let loc = call_callee_loc(&call.use_op, call.reason.loc()).dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ECannotCallReactComponent {
                    component: flow_js_utils::type_reference_at_loc_for_error(l, loc),
                },
            )?;
            let any_err = any_t::error(call.reason.dupe());
            calltype.call_tout.add_call_result(any_err);
        }
        // ***********************************************
        // * function types deconstruct into their parts *
        // ***********************************************
        (DefT(_, deref!(FunT(_, _))), CallAction::ConcretizeCallee(tout)) => {
            tout.add(l.dupe());
        }
        (DefT(reason_fundef, deref!(FunT(_, funtype))), CallAction::Funcalltype(calltype)) => {
            let use_op = &call.use_op;
            let reason_callsite = &call.reason;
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
            rec_flow_t(cx, env, trace, this_use_op, (o2, o1))?;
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
                inferred_return_loc: flow_typing_type::type_::InferredReturnLoc(None),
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
            t2.add_call_result(repos_t1);
        }
        (AnyT(_, _) | PlaceholderT(_), CallAction::ConcretizeCallee(tout)) => {
            tout.add(l.dupe());
        }
        (AnyT(_, _) | PlaceholderT(_), CallAction::Funcalltype(calltype)) => {
            let use_op = &call.use_op;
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
                    rec_flow_t(cx, env, trace, use_op.dupe(), (t, &any))?;
                    Ok::<(), FlowJsException>(())
                },
                call_args_tlist,
            )?;
            let any_op = flow_js_utils::untyped_any_result(l, call.reason.dupe());
            call_tout.add_call_result(any_op);
        }
        // ****************************************
        // * You can cast an object to a function *
        // ****************************************
        (DefT(reason, def_t @ deref!(ObjT(_) | InstanceT(_))), _) => {
            let reason_op = &call.reason;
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
                            use_op: call.use_op.dupe(),
                            suggestion: None,
                        }));
                    flow_js_utils::add_output_with_env(cx, env, error_message)?;
                    any_t::error(reason_op.dupe())
                }
            };
            let repos_fun_t =
                helpers::reposition(cx, env, Some(trace), reason.loc().dupe(), None, None, fun_t)?;
            self::call(cx, env, Some(trace), call, &repos_fun_t)?;
        }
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
        (DefT(reason, deref!(ClassT(instance))), _) => {
            for static_ in
                helpers::get_statics(cx, env, Some(trace), &call.use_op, reason, instance)?
            {
                self::call(cx, env, Some(trace), call, &static_)?;
            }
        }
        (
            DefT(_, deref!(MixedT(MixedFlavor::MixedFunction, _))),
            CallAction::ConcretizeCallee(tout),
        ) => {
            tout.add(l.dupe());
        }
        (
            DefT(lreason, deref!(MixedT(MixedFlavor::MixedFunction, _))),
            CallAction::Funcalltype(_),
        ) => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: call.reason.loc().dupe(),
                        kind: UpperKind::IncompatibleMixedCallT,
                    },
                    Some(call.use_op.dupe()),
                ),
            )?;
            let any = any_t::make(AnySource::AnyError(None), lreason.dupe());
            self::call(cx, env, Some(trace), call, &any)?;
        }
        _ => {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: call.reason.loc().dupe(),
                        kind: UpperKind::IncompatibleCallT,
                    },
                    Some(call.use_op.dupe()),
                ),
            )?;
            let resolve_callee = (reason_of_t(l).dupe(), vec![l.dupe()]);
            default_resolve::default_resolve_call(
                env,
                Some(&resolve_callee),
                reason_of_t(l).loc().dupe(),
                call,
            );
        }
    }
    Ok(())
}

/// Adds to `ctor.tout` the instance that the construction `ctor` gives for each possible type of
/// the class `class_`. `trace` is that of the flow this runs in, if any.
pub(super) fn construct<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    class_: &Type,
    ctor: &Construct<Cx>,
) -> Result<(), FlowJsException> {
    // At the top level, the recursion limit is reported as a top-level flow reports it.
    let Some(trace) = trace else {
        return match construct(cx, env, Some(DepthTrace::dummy_trace()), class_, ctor) {
            Err(FlowJsException::LimitExceeded) => {
                let reason = reason_of_t(class_);
                let use_op_reason = flow_js_utils::primary_reason_of_use_op(&ctor.use_op)
                    .unwrap_or_else(|| reason.dupe());
                let loc = pick_recursion_limit_loc(cx, reason, &use_op_reason);
                add_recursion_limit_error(cx, env, loc, Some(ctor.use_op.dupe()))
            }
            result => result,
        };
    };
    helpers::for_each_reached_concrete_type(
        ConcretizationKind::ConcretizeForConstructor(ctor.use_op.dupe()),
        cx,
        env,
        trace,
        &ctor.reason,
        class_,
        |cx,
         Reached {
             t: l,
             env,
             trace,
             use_op,
         }| match use_op {
            Some(use_op) => construct_concrete(
                cx,
                &env,
                trace,
                &l,
                &Construct {
                    use_op,
                    ..ctor.clone()
                },
            ),
            None => construct_concrete(cx, &env, trace, &l, ctor),
        },
    )
}

/// Adds to `ctor.tout` the instance that the construction `ctor` gives for `l`, which the
/// concretization of its class reached, under the env where it was reached. A polymorphic class
/// is instantiated for the construction and constructed again, an intersection is constructed
/// with the first of its members that it works with, and the members of a union of literals of
/// one kind are taken alike.
fn construct_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    ctor: &Construct<Cx>,
) -> Result<(), FlowJsException> {
    match l.deref() {
        // A type known only through a bound with a construct signature keeps its identity, with
        // the instance of its bound.
        _ if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l)
            && helpers::construction_narrows_bound(&bound, &bounded_id) =>
        {
            helpers::narrow_bound(
                cx,
                env,
                trace,
                reason,
                &bound,
                &bounded_id,
                &|| {
                    helpers::NARROWING_KEY_COLLECTOR.with(|collector| {
                        Narrowing::Construct(Rc::new(Construct {
                            tout: collector.dupe(),
                            ..ctor.clone()
                        }))
                    })
                },
                &|cx, bound_env, narrowed| {
                    let repos_bound =
                        helpers::reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
                    construct(
                        cx,
                        bound_env,
                        Some(trace),
                        &repos_bound,
                        &Construct {
                            tout: narrowed.dupe(),
                            ..ctor.clone()
                        },
                    )
                },
                Cont::Collect(ctor.tout.dupe()),
            )
        }
        #[rustfmt::skip]
        DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
            tparams_loc, tparams: ids, t_out: t, strictness_kind, ..
        })))) => {
            let lparts = (
                reason_tapp.dupe(),
                tparams_loc.dupe(),
                Vec1::try_from_vec(ids.to_vec()).unwrap(),
                t.dupe(),
            );
            let uparts = (
                ctor.use_op.dupe(),
                ctor.reason.dupe(),
                ctor.targs.dupe(),
                ctor.return_hint.clone(),
            );
            let l_clone = l.dupe();
            let tparams_loc_c = tparams_loc.dupe();
            let ids_c = ids.dupe();
            let t_c = t.dupe();
            let strictness_kind_c = *strictness_kind;
            let use_op_c = ctor.use_op.dupe();
            let reason_op_c = ctor.reason.dupe();
            let targs_c = ctor.targs.dupe();
            let args_c = ctor.args.dupe();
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
            construct(
                cx,
                env,
                Some(trace),
                &t_,
                &Construct {
                    targs: None,
                    specialized_ctor: ctor.specialized_ctor.as_ref().map(|c| SpecializedCallee {
                        instantiation: Some(CalleeInstantiation {
                            poly: l.dupe(),
                            targs: targs.into(),
                        }),
                        ..c.clone()
                    }),
                    ..ctor.clone()
                },
            )
        }
        DefT(reason, deref!(ClassT(this))) => {
            let use_op = &ctor.use_op;
            let reason_op = &ctor.reason;
            let targs = &ctor.targs;
            let args = &ctor.args;
            let t = &ctor.tout;
            let return_hint = &ctor.return_hint;
            let specialized_ctor = &ctor.specialized_ctor;
            let reason_o = reason.dupe().replace_desc(None);
            let annot_loc = reason_op.loc().dupe();
            // Reject [new C(...)] where [C] is an abstract class. We do not
            // short-circuit — let the constructor call proceed so downstream
            // typing still produces sensible results.
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(t),
                        t,
                    )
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
            let ret = type_collector::TypeCollector::create();
            let funtype = MethodCallType {
                meth_generic_this: None,
                meth_targs: None,
                meth_args_tlist: args.dupe(),
                meth_tout: ret.dupe(),
                meth_strict_arity: true,
            };
            method(
                cx,
                env,
                Some(trace),
                this,
                &MethodTData {
                    use_op: use_op.dupe(),
                    reason: reason_op.dupe(),
                    prop_reason: reason_o.dupe(),
                    propref: Box::new(PropRef::Constructor(reason_o.dupe())),
                    method_action: Box::new(MethodAction::CallM(Box::new(CallMData {
                        methodcalltype: funtype,
                        return_hint: return_hint.clone(),
                        specialized_callee: specialized_ctor.clone(),
                    }))),
                },
            )?;
            let ret = ret
                .union_opt(reason_op.dupe())
                .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason_op));
            let annot_r = reason_op.dupe().reposition_and_annotate(annot_loc);
            // return this
            for ret_t in helpers::possible_concrete_types_for_constructor_return(
                cx,
                env,
                Some(trace),
                reason_op,
                &ret,
            )? {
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
            Ok(())
        }
        AnyT(_, _) | PlaceholderT(_) => {
            let any_op = flow_js_utils::untyped_any_result(l, ctor.reason.dupe());
            // An untyped receiver can't do anything with type args
            call_args_iter(
                |arg_t| {
                    rec_flow_t(cx, env, trace, ctor.use_op.dupe(), (arg_t, &any_op))?;
                    Ok::<(), FlowJsException>(())
                },
                &ctor.args,
            )?;
            ctor.tout.add(any_op);
            Ok(())
        }
        // Interfaces with a construct signature can be constructed. The
        // sig is the [inst_construct_t] slot plus anything inherited via
        // [extends]; [collect_construct_ts] collects both in
        // derived-first order.
        DefT(reason, deref!(InstanceT(_))) => {
            let use_op = &ctor.use_op;
            let reason_op = &ctor.reason;
            let targs = &ctor.targs;
            let args = &ctor.args;
            let t = &ctor.tout;
            let return_hint = &ctor.return_hint;
            let specialized_ctor = &ctor.specialized_ctor;
            let concretize =
                |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                    helpers::possible_concrete_types_for_inspection(
                        cx,
                        env,
                        Some(trace),
                        reason_of_t(t),
                        t,
                    )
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
                    call(
                        cx,
                        env,
                        Some(trace),
                        &CallTData {
                            use_op: use_op.dupe(),
                            reason: reason_op.dupe(),
                            call_action: Box::new(CallAction::Funcalltype(Box::new(calltype))),
                            return_hint: return_hint.clone(),
                        },
                        &construct_t,
                    )
                }
                None => {
                    let callee_loc = call_callee_loc(use_op, reason_op.loc()).dupe();
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        flow_js_utils::invalid_constructor_error(callee_loc, l),
                    )?;
                    t.add(any_t::error(reason_op.dupe()));
                    Ok(())
                }
            }
        }
        // Each member of an intersection is constructed in turn, until one is constructed without
        // errors. Where none is, the instance is `any`.
        IntersectionT(r, rep) => {
            let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(ctor.use_op.dupe())));
            let cases = rep
                .members_iter()
                .map(|member| {
                    let spec_use_op = spec_use_op.dupe();
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        let member_tout = type_collector::TypeCollector::create();
                        construct(
                            cx,
                            env,
                            Some(trace),
                            member,
                            &Construct {
                                use_op: spec_use_op,
                                tout: member_tout.dupe(),
                                ..ctor.clone()
                            },
                        )?;
                        (member_tout.collect_to_vec().into_iter()).for_each(|t| ctor.tout.add(t));
                        Ok(())
                    }) as _
                })
                .collect();
            let any = any_t::at(AnySource::AnyError(None), r.loc().dupe());
            speculation_kit::try_custom(
                cx,
                env,
                Some(ctor.use_op.dupe()),
                None,
                Some(Box::new(move |_, _| {
                    ctor.tout.add(any);
                    Ok(())
                })),
                ctor.reason.loc().dupe(),
                cases,
            )
        }
        // Of a union of literals that would all fail alike, a single member is tried first, and if
        // it fails only its error is reported.
        UnionT(_, rep) => {
            let representative = rep
                .members_iter()
                .next()
                .expect("should have members: a union has at least two");
            let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(ctor.use_op.dupe())));
            match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    construct(
                        cx,
                        env,
                        Some(trace),
                        representative,
                        &Construct {
                            use_op: spec_use_op,
                            ..ctor.clone()
                        },
                    )
                }),
            ) {
                Err(FlowJsException::SpeculationSingletonError) => {
                    let use_op = flow_js_utils::union_representative_use_op(
                        cx,
                        l,
                        representative,
                        ctor.use_op.dupe(),
                    );
                    construct(
                        cx,
                        env,
                        Some(trace),
                        representative,
                        &Construct {
                            use_op,
                            ..ctor.clone()
                        },
                    )
                }
                Ok(()) => rep
                    .members_iter()
                    .try_for_each(|member| construct(cx, env, Some(trace), member, ctor)),
                Err(e) => Err(e),
            }
        }
        // Only classes (and `any`) can be constructed.
        _ => {
            let callee_loc = call_callee_loc(&ctor.use_op, ctor.reason.loc()).dupe();
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::invalid_constructor_error(callee_loc, l),
            )?;
            ctor.tout.add(any_t::error(ctor.reason.dupe()));
            Ok(())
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
struct FlowCacheScope {
    level_idx: u32,
    log_start: u32,
    scope_gen: u64,
    error_version: u64,
    // The use op of the flow that opened the scope, under whose frame it is remembered as failed.
    use_op: UseOp,
}

/// The fast paths of the subtyping check of `l` against `u` with the use `use_op`: whether it holds
/// trivially or is in the constraint cache. A check the cache misses opens the cache scope of its
/// tail chain if none is open.
#[inline]
fn sub_t_fast_paths<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: &DepthTrace,
    use_op: &UseOp,
    (l, u): (&Type, &Type),
    scope: &mut Option<FlowCacheScope>,
) -> bool {
    if type_util::ground_subtype(
        &mut |t| flow_js_utils::update_lit_type_from_annot(cx, env, t),
        l,
        u,
    ) {
        print_sub_types_if_verbose(cx, trace, None, l, use_op, u);
        return true;
    }
    // Fast path: if l is pointer-equal to u, it's trivially l <: l.
    // This must come after ground_subtype, which has a side effect of recording
    // singleton literal checks needed by implicit instantiation.
    if l.ptr_eq(u) {
        return true;
    }
    match flow_typing_flow_common::flow_cache::flow_constraint::get(
        cx,
        env.restrictive_placeholders(),
        env.primitive_literal_checks_id(),
        env.speculating(),
        scope.is_none() && !env.speculating(),
        l,
        use_op,
        u,
    ) {
        CacheLookup::Hit => {
            print_sub_types_if_verbose(cx, trace, Some("(cached)"), l, use_op, u);
            true
        }
        CacheLookup::Scope {
            level_idx,
            log_start,
            scope_gen,
            error_version,
        } => {
            *scope = Some(FlowCacheScope {
                level_idx,
                log_start,
                scope_gen,
                error_version,
                use_op: use_op.dupe(),
            });
            false
        }
        CacheLookup::Uncached => false,
    }
}

pub(super) fn __flow<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (l, u): (&Type, &UseT),
    trace: DepthTrace,
) -> Result<(), FlowJsException> {
    if let UseT(use_op, t) = u.deref() {
        return sub_t(cx, env, trace, use_op.dupe(), l, t);
    }
    let mut tc = __flow_impl(cx, env, (l, u), trace)?;
    let mut tc_env: Option<FlowJsEnv> = None;
    let mut expanding_guard = ExpandingTypeAppGuard::new();

    // Process tail calls iteratively instead of recursing
    while let Some(tail_call) = tc {
        let (tc_l, tc_u, tc_trace) = match tail_call {
            TailCall::RecFlow(l, u, t) => (l, u, t),
            TailCall::RecFlowInEnv {
                env: new_env,
                l,
                u,
                trace,
                expanding_type_app,
            } => {
                tc_env = Some(new_env);
                if let Some(app) = expanding_type_app {
                    expanding_guard.push(&u, app);
                }
                (l, u, trace)
            }
        };
        let cur_env = tc_env.as_ref().unwrap_or(env);
        tc = __flow_impl(cx, cur_env, (&tc_l, &tc_u), tc_trace)?;
    }
    Ok(())
}

/// What a subtyping check goes on with after `sub_t_prelude`.
enum SubStep {
    /// The prelude did the check.
    Done,
    /// The check goes on as the check of the first type against the second with the use, at the
    /// trace: a tail call, which the loop of `sub_t` runs.
    Tail(Type, UseOp, Type, DepthTrace),
    /// `rec_sub_t` compares the types.
    Structural,
}

/// Checks that `l` is a subtype of `u` for the use `use_op`. A check that goes on as another one
/// runs in the loop here instead of recursing, all under one constraint cache scope: the scope of
/// the first check of the chain that the cache misses.
pub(super) fn sub_t<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    u: &Type,
) -> Result<(), FlowJsException> {
    let mut scope = None;
    let res = (|| -> Result<(), FlowJsException> {
        let (mut use_op, mut trace) = (use_op, trace);
        let mut tail: Option<(Type, Type)> = None;
        loop {
            let (l, u) = match &tail {
                Some((l, u)) => (l, u),
                None => (l, u),
            };
            if sub_t_fast_paths(cx, env, &trace, &use_op, (l, u), &mut scope) {
                return Ok(());
            }
            print_sub_types_if_verbose(cx, &trace, None, l, &use_op, u);

            // limit recursion depth
            recursion_check::check(cx, trace)?;

            // Check if this worker has been told to cancel (or per-file timeout exceeded)
            check_canceled(cx)?;

            match sub_t_prelude(cx, env, trace, &use_op, l, u)? {
                SubStep::Done => return Ok(()),
                SubStep::Tail(tail_l, tail_use_op, tail_u, tail_trace) => {
                    tail = Some((tail_l, tail_u));
                    use_op = tail_use_op;
                    trace = tail_trace;
                }
                SubStep::Structural => {
                    return subtyping_kit::rec_sub_t(cx, env, use_op, l, u, trace);
                }
            }
        }
    })();
    if let Some(s) = scope {
        cx.finish_flow_scope(
            s.level_idx,
            s.log_start,
            s.scope_gen,
            s.error_version,
            res.is_err(),
            &s.use_op,
        );
    }
    res
}

/// The cases of the subtyping check of `l` against `u` with the use `use_op` that come before
/// `rec_sub_t` compares the types: `any`, bounded types, placeholders, `empty`, evaluations, type
/// variables and the placeholders of a restrictive check. It is kept out of line, so that the
/// recursion through `rec_sub_t` does not carry its frame.
#[inline(never)]
fn sub_t_prelude<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    l: &Type,
    u: &Type,
) -> Result<SubStep, FlowJsException> {
    // Expect that l is a def type. On the other hand, u may be a use type or a
    // def type: the latter typically when we have annotations.
    if match l.deref() {
        AnyT(_, _) => any_short_circuits_into(u),
        _ if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l) => {
            handle_bounded_sub_t(cx, env, trace, reason, &bound, &bounded_id, use_op, u)?
        }
        // No solve infers a placeholder.
        PlaceholderT(deref!(PlaceholderTData { .. })) => handle_placeholder_sub_t(env, u),
        _ => false,
    } {
        return Ok(SubStep::Done);
    }
    if match u.deref() {
        AnyT(_, _) => any_use_short_circuits(l),
        PlaceholderT(_) if !env.restrictive_placeholders() => any_use_short_circuits(l),
        _ => false,
    } {
        return Ok(SubStep::Done);
    }
    if match l.deref() {
        DefT(_, deref!(EmptyT)) => empty_success_sub_t(u),
        _ => false,
    } {
        return Ok(SubStep::Done);
    }
    match (l.deref(), u.deref()) {
        // ********
        // * eval *
        // ********
        (EvalT { id: id1, .. }, EvalT { id: id2, .. }) if id1 == id2 => {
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
            EvalT {
                type_: t2,
                defer_use_t: d2,
                ..
            },
        ) if same_generic_indexed_access(cx, (t1, d1), (t2, d2)) => {
            if cx.is_verbose() {
                eprintln!("EvalT ~> EvalT same generic indexed access fast path");
            }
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
            return Ok(SubStep::Tail(
                result,
                use_op.dupe(),
                u.dupe(),
                DepthTrace::rec_trace(trace),
            ));
        }
        (
            _,
            EvalT {
                type_: t,
                defer_use_t,
                id,
            },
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
            helpers::flow_to_repositioned_upper(
                cx,
                env,
                trace,
                reason,
                false,
                use_op.dupe(),
                l,
                &result,
            )?;
        }

        // ******************
        // * process X ~> Y *
        // ******************
        (OpenT(tvar1), OpenT(tvar2)) => {
            let mut use_op = use_op.dupe();
            if (tvar1.is_call_result() || tvar2.is_call_result())
                && !matches!(root_of_use_op(&use_op), VirtualRootUseOp::UnknownUse)
            {
                if tvar1.is_call_result() {
                    use_op = UseOp::frame(
                        VirtualFrameUseOp::CallResult(CallResultLoc(Some(Box::new(
                            tvar1.reason().loc().dupe(),
                        )))),
                        use_op,
                    );
                }
                if tvar2.is_call_result() {
                    use_op =
                        UseOp::frame(VirtualFrameUseOp::CallResult(CallResultLoc(None)), use_op);
                }
            }
            flow_constraint_nodes(cx, env, trace, use_op, tvar1.id() as i32, tvar2.id() as i32)?;
        }
        // ******************
        // * process Y ~> U *
        // ******************
        (OpenT(tvar), _) => {
            let use_op = if tvar.implicit_type_param().is_some() {
                UseOp::frame(
                    VirtualFrameUseOp::ImplicitTypeParam(tvar.implicit_type_param_targ_loc()),
                    use_op.dupe(),
                )
            } else if tvar.is_call_result()
                && !matches!(root_of_use_op(use_op), VirtualRootUseOp::UnknownUse)
            {
                UseOp::frame(
                    VirtualFrameUseOp::CallResult(CallResultLoc(Some(Box::new(
                        tvar.reason().loc().dupe(),
                    )))),
                    use_op.dupe(),
                )
            } else {
                use_op.dupe()
            };
            let l = cx.resolve_tvar(tvar.id() as i32);
            return Ok(SubStep::Tail(
                l,
                use_op,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            ));
        }
        // ******************
        // * process L ~> X *
        // ******************
        (_, OpenT(tvar)) => {
            let use_op = if tvar.is_call_result()
                && !matches!(root_of_use_op(use_op), VirtualRootUseOp::UnknownUse)
            {
                UseOp::frame(
                    VirtualFrameUseOp::CallResult(CallResultLoc(None)),
                    use_op.dupe(),
                )
            } else {
                use_op.dupe()
            };
            let u = cx.resolve_tvar(tvar.id() as i32);
            return Ok(SubStep::Tail(
                l.dupe(),
                use_op,
                u,
                DepthTrace::rec_trace(trace),
            ));
        }
        // A restrictive check sees a placeholder as rigid: only the placeholder itself flows
        // into it.
        (_, PlaceholderT(deref!(PlaceholderTData { id, .. })))
            if env.restrictive_placeholders() =>
        {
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
                    flow_js_utils::incompatible_types_error(l, u, use_op.dupe(), None),
                )?;
            }
        }
        _ => return Ok(SubStep::Structural),
    }
    Ok(SubStep::Done)
}

fn __flow_impl<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (l, u): (&Type, &UseT),
    trace: DepthTrace,
) -> Result<Option<TailCall>, FlowJsException> {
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
            handle_bounded(cx, env, trace, l, reason, &bound, &bounded_id, u)?
        }
        // No solve infers a placeholder.
        PlaceholderT(data @ deref!(PlaceholderTData { .. })) => {
            handle_placeholder(cx, env, trace, data, u)?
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
            if collector.add_if_new(l.dupe()) {
                env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            }
        }
        (
            EvalT {
                type_: t,
                defer_use_t,
                id,
            },
            _,
        ) => {
            if let ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForInspection
                        | ConcretizationKind::ConcretizeForWalk(_),
                    collector,
                    ..
                }),
            ) = u.deref()
                && env.is_reaching_collector(collector)
            {
                let Some(next_env) = env.push_eval_unless_loop(id) else {
                    if collector.add_if_new(l.dupe()) {
                        env.add_reached_type(
                            collector,
                            l.dupe(),
                            trace,
                            type_util::use_op_of_use_t(u),
                        );
                    }
                    return Ok(None);
                };
                let TypeDestructorTInner(use_op_prime, reason, d) = defer_use_t.deref();
                let result = eval_helpers::mk_type_destructor(
                    cx,
                    &next_env,
                    trace,
                    use_op_prime.dupe(),
                    reason,
                    t,
                    d,
                    id.dupe(),
                )?;
                return Ok(Some(TailCall::RecFlowInEnv {
                    env: next_env,
                    l: result,
                    u: u.dupe(),
                    trace: DepthTrace::rec_trace(trace),
                    expanding_type_app: None,
                }));
            }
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
        ) if !matches!(
            kind,
            ConcretizationKind::ConcretizeForClassExtends(_)
                | ConcretizationKind::ConcretizeForTypeCast
                | ConcretizationKind::ConcretizeForThisSpecialize
                | ConcretizationKind::ConcretizeForUnionResolution
                | ConcretizationKind::ConcretizeForValueToTypeReference
                | ConcretizationKind::ConcretizeForTypeDestructor
                | ConcretizationKind::ConcretizeForConditional { .. }
                | ConcretizationKind::ConcretizeForReposUse
        ) =>
        {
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
        // * process Y ~> U *
        // ******************
        // A spread of an implicitly instantiated type argument is resolved under the frame of
        // the type argument, as a use flows into it below.
        (
            OpenT(tvar),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSpread,
                    collector,
                    ..
                }),
            ),
        ) if tvar.implicit_type_param().is_some() => {
            collector.add(l.dupe());
        }
        // So is a use of it repositioned where it is used, or a call of it.
        (
            OpenT(tvar),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower
                        | ConcretizationKind::ConcretizeForReposUse
                        | ConcretizationKind::ConcretizeForCall(_),
                    collector,
                    ..
                }),
            ),
        ) if tvar.implicit_type_param().is_some() => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (OpenT(tvar), _) => {
            let tvar_id = tvar.id() as i32;
            if let ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForInspection
                        | ConcretizationKind::ConcretizeForWalk(_),
                    seen,
                    collector,
                    ..
                }),
            ) = u.deref()
                && env.is_reaching_collector(collector)
            {
                let Some(next_env) = env.push_tvar_unless_loop(tvar_id) else {
                    if collector.add_if_new(l.dupe()) {
                        env.add_reached_type(
                            collector,
                            l.dupe(),
                            trace,
                            type_util::use_op_of_use_t(u),
                        );
                    }
                    return Ok(None);
                };
                if seen.contains(&tvar_id) {
                    return Ok(None);
                }
                seen.insert(tvar_id);
                let u = if tvar.implicit_type_param().is_some() {
                    type_util::mod_use_op_of_use_t(
                        |op| {
                            UseOp::frame(
                                VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                                op.dupe(),
                            )
                        },
                        u,
                    )
                } else {
                    u.dupe()
                };
                let (l, u) = flow_constraint_node_to_use(cx, tvar_id, &u);
                return Ok(Some(TailCall::RecFlowInEnv {
                    env: next_env,
                    l,
                    u,
                    trace: DepthTrace::rec_trace(trace),
                    expanding_type_app: None,
                }));
            }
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
                        |op| {
                            UseOp::frame(
                                VirtualFrameUseOp::ImplicitTypeParam(ImplicitTypeParamLoc(None)),
                                op.dupe(),
                            )
                        },
                        u,
                    )
                } else {
                    u.dupe()
                };
                let (l, u) = flow_constraint_node_to_use(cx, tvar_id, &u);
                return Ok(Some(TailCall::RecFlow(l, u, DepthTrace::rec_trace(trace))));
            }
        }
        // ************************
        // * Eval type destructor *
        // ************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForTypeDestructor,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add_including_empty(l.dupe());
        }
        // An upper bound is repositioned to where it is used once its type variables and
        // evaluations are resolved (`flow_to_repositioned_upper`).
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposUse,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // *************
        // * Subtyping *
        // *************
        // Subtyping reaches `sub_t` through `__flow`, and a concretization's tail calls keep its
        // own use, so this stands for the cases a check of a type against a type is given here.
        (_, UseT(use_op, u_type)) => sub_t(cx, env, trace, use_op.dupe(), l, u_type)?,
        // A union or an annotation reached again in the same concretization, such as a shared alias
        // in the members of a union, adds nothing: its first concretization collected all it gives.
        (UnionT(..) | AnnotT(..), ConcretizeT(deref!(ConcretizeTData { seen, .. })))
            if !seen.insert_shared(l) => {}
        // For l.key !== sentinel when sentinel has a union type, don't split the union. This
        // prevents a drastic blowup of cases which can cause perf problems.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSentinelPropTest
                        | ConcretizationKind::ConcretizeForTypeCast
                        | ConcretizationKind::ConcretizeForUnionResolution,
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
        // A value referenced as a type is an error if it is a union, unless it is an optional
        // slot, whose values are referenced on their own.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForValueToTypeReference,
                    collector,
                    ..
                }),
            ),
        ) if type_util::optional_slot_type(l).is_none() => {
            collector.add(l.dupe());
        }
        // A maybe filter and deep read-only take a union apart themselves.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForNullishFilter(NullishFilter {
                        maybe: true,
                        ..
                    }) | ConcretizationKind::ConcretizeForDeepReadOnly(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // Making a type hook-like takes a union apart itself: an optional slot and a union of
        // literals as they are, and any other union with its members concretized where it stands.
        (
            UnionT(r, rep),
            ConcretizeT(
                data @ deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForHooklike,
                    ..
                }),
            ),
        ) => {
            let t = if type_util::optional_slot_type(l).is_some() {
                l.dupe()
            } else {
                if !rep.is_optimized_finally() {
                    rep.optimize_enum_only(cx, |cx, ts| {
                        flow_typing_visitors::type_mapper::union_flatten(cx, ts.duped())
                    });
                }
                if rep.check_enum().is_some() {
                    l.dupe()
                } else {
                    concretize_kept_union(cx, env, trace, l, r, rep, data, false)?
                }
            };
            data.collector.add(t);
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
        ) if rep.can_keep_in_predicate() => {
            collector.add(l.dupe());
        }
        // No member of a union of literals is an object: `Object.values` reports the union once.
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectValues(_),
                    collector,
                    ..
                }),
            ),
        ) if rep.is_direct_enum_with_tag() => {
            collector.add(l.dupe());
        }
        // A spread resolves a union of literals through one of its members first. The values of
        // an optional slot are spread on their own.
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSpread,
                    collector,
                    ..
                }),
            ),
        ) if type_util::optional_slot_type(l).is_none() && rep.is_direct_enum_with_tag() => {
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
                    Some(trace),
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
        // Concretizing for `get_keys`, the key or the object of an element access, the object of a
        // private member access, of a property read in a conditional test, of a property write, of
        // a lookup or of a method call, an index signature key, a conversion to a string, a React
        // tool, an object
        // kit tool, a seal of a generic, a repositioning, the check type of a conditional type, the
        // class of a construction or a call leaves a union to the rules for unions below: an
        // optional slot is split unless its values are repositioned or resolved whole, the key sets
        // and evaluations
        // in a union are resolved first, and the rest of the union is taken as each
        // of these does.
        (UnionT(_, urep), ConcretizeT(data))
            if !matches!(
                data.kind,
                ConcretizationKind::ConcretizeForKeys { .. }
                    | ConcretizationKind::ConcretizeForElem { .. }
                    | ConcretizationKind::ConcretizeForGetElem(_)
                    | ConcretizationKind::ConcretizeForSetElem(_)
                    | ConcretizationKind::ConcretizeForCallElem
                    | ConcretizationKind::ConcretizeForGetPrivateProp(_)
                    | ConcretizationKind::ConcretizeForSetPrivateProp(_)
                    | ConcretizationKind::ConcretizeForPrivateMethod(_)
                    | ConcretizationKind::ConcretizeForDictKey { .. }
                    | ConcretizationKind::ConcretizeForToString(_)
                    | ConcretizationKind::ConcretizeForReactKit
                    | ConcretizationKind::ConcretizeForSealGeneric
                    | ConcretizationKind::ConcretizeForObjectKit
                    | ConcretizationKind::ConcretizeForReposLower
                    | ConcretizationKind::ConcretizeForConditional { .. }
                    | ConcretizationKind::ConcretizeForConstructor(_)
                    | ConcretizationKind::ConcretizeForTestProp(_)
                    | ConcretizationKind::ConcretizeForSetProp(_)
                    | ConcretizationKind::ConcretizeForCall(_)
                    | ConcretizationKind::ConcretizeForLookup
                    | ConcretizationKind::ConcretizeForMethod { .. }
                    | ConcretizationKind::ConcretizeForGetProp { .. }
            ) =>
        {
            flow_all_in_union(cx, env, trace, urep, u)?;
        }
        (AnnotT(r, t, use_desc), ConcretizeT(data)) => {
            if matches!(
                data.kind,
                ConcretizationKind::ConcretizeForInspection
                    | ConcretizationKind::ConcretizeForWalk(_)
            ) && env.is_reaching_collector(&data.collector)
            {
                let mut inner = t;
                while let AnnotT(_, next, _) = inner.deref() {
                    inner = next;
                }
                if let OpenT(tvar) = inner.deref() {
                    let tvar_id = tvar.id() as i32;
                    let Some(next_env) = env.push_tvar_unless_loop(tvar_id) else {
                        if data.collector.add_if_new(l.dupe()) {
                            env.add_reached_type(
                                &data.collector,
                                l.dupe(),
                                trace,
                                type_util::use_op_of_use_t(u),
                            );
                        }
                        return Ok(None);
                    };
                    let loc = r.loc().dupe();
                    let desc = if *use_desc { Some(r.desc(true)) } else { None };
                    let annot_loc = r.annot_loc().map(|l| l.dupe());
                    let repos_t = helpers::reposition_for_flow(
                        cx,
                        &next_env,
                        Some(trace),
                        loc,
                        desc,
                        annot_loc,
                        t.dupe(),
                    )?;
                    let repos_t = if matches!(data.kind, ConcretizationKind::ConcretizeForWalk(_)) {
                        repos_t
                    } else {
                        helpers::eval_top_level_eval_t(
                            cx,
                            &next_env,
                            trace,
                            Some(&data.seen),
                            repos_t,
                        )?
                    };
                    return Ok(Some(TailCall::RecFlowInEnv {
                        env: next_env,
                        l: repos_t,
                        u: u.dupe(),
                        trace: DepthTrace::rec_trace(trace),
                        expanding_type_app: None,
                    }));
                }
            }
            // TODO: directly derive loc and desc from the reason of tvar
            let loc = r.loc().dupe();
            let desc = if *use_desc { Some(r.desc(true)) } else { None };
            let annot_loc = r.annot_loc().map(|l| l.dupe());
            let repos_t =
                helpers::reposition_for_flow(cx, env, Some(trace), loc, desc, annot_loc, t.dupe())?;
            let repos_t = if matches!(data.kind, ConcretizationKind::ConcretizeForWalk(_)) {
                repos_t
            } else {
                helpers::eval_top_level_eval_t(cx, env, trace, Some(&data.seen), repos_t)?
            };
            return Ok(Some(TailCall::RecFlow(
                repos_t,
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
                    kind: ConcretizationKind::ConcretizeForCJSExtractNamedExportsAndTypeExports
                        | ConcretizationKind::ConcretizeForTypeCast,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ********************
        // * DRO and hooklike *
        // ********************
        // Deep read-only and hook-like keep opaque and polymorphic types as they are.
        (
            NominalT { .. } | DefT(_, deref!(PolyT(deref!(_)))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDeepReadOnly(_)
                        | ConcretizationKind::ConcretizeForHooklike,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // A polymorphic type becomes the bound of a generic or opaque type as it is, without
        // being instantiated.
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSealGeneric,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            DefT(r, deref!(InstanceT(instance))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForKeys { .. },
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForValues
                        | ConcretizationKind::ConcretizeForLookup,
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForGetProp { .. },
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjRest(_),
                    ..
                }),
            ),
        ) if let inst = &instance.inst
            && let Some(ReactDro(dro_loc, dro_type)) = inst.inst_react_dro.as_ref()
            && inst.type_args.len() == 2
            && flow_js_utils::is_builtin_class_id("Map", inst.class_id.dupe(), cx) =>
        {
            let (_, _, key_t, _) = &inst.type_args[0];
            let (_, _, val_t, _) = &inst.type_args[1];

            match u.deref() {
                ConcretizeT(
                    deref!(ConcretizeTData {
                        kind: ConcretizationKind::ConcretizeForMethod {
                            use_op,
                            prop_reason: reason,
                            prop_name: Some(name),
                        },
                        ..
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
                ConcretizeT(
                    deref!(ConcretizeTData {
                        reason,
                        kind: ConcretizationKind::ConcretizeForGetProp {
                            use_op,
                            propref: PropRef::Named { name, .. },
                        },
                        ..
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForKeys { .. },
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForValues
                        | ConcretizationKind::ConcretizeForLookup,
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForGetProp { .. },
                    ..
                }),
            )
            | ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjRest(_),
                    ..
                }),
            ),
        ) if let inst = &instance.inst
            && let Some(ReactDro(dro_loc, dro_type)) = inst.inst_react_dro.as_ref()
            && inst.type_args.len() == 1
            && flow_js_utils::is_builtin_class_id("Set", inst.class_id.dupe(), cx) =>
        {
            let (_, _, elem_t, _) = &inst.type_args[0];
            match u.deref() {
                ConcretizeT(
                    deref!(ConcretizeTData {
                        kind: ConcretizationKind::ConcretizeForMethod {
                            use_op,
                            prop_reason: reason,
                            prop_name: Some(name),
                        },
                        ..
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
                ConcretizeT(
                    deref!(ConcretizeTData {
                        reason,
                        kind: ConcretizationKind::ConcretizeForGetProp {
                            use_op,
                            propref: PropRef::Named { name, .. },
                        },
                        ..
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
        // ******************
        // * optional types *
        // ******************

        // The values of an optional slot: `undefined` and the slot's type flow on their own,
        // except where the values are repositioned or resolved whole, meet a type-level `keyof`,
        // or meet a conditional type that does not distribute over them.
        (UnionT(_, rep), _)
            if type_util::optional_slot_type(l).is_some()
                && !matches!(
                    u.deref(),
                    ConcretizeT(deref!(ConcretizeTData {
                        kind: ConcretizationKind::ConcretizeForReposLower
                            | ConcretizationKind::ConcretizeForObjectKit
                            | ConcretizationKind::ConcretizeForKeys {
                                include_symbols: true,
                                ..
                            },
                        ..
                    }))
                )
                && match u.deref() {
                    ConcretizeT(
                        deref!(ConcretizeTData {
                            kind: ConcretizationKind::ConcretizeForConditional { distributive, .. },
                            ..
                        }),
                    ) => *distributive,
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
                &Cont::Concretize(Box::new(u.dupe())),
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
                    &Cont::Concretize(Box::new(u.dupe())),
                );
                if let Some(seen) = seen {
                    seen.pop_expanding_type_app();
                }
                result?;
            }
        }
        (
            TypeAppT(..),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: reason_op,
                    kind: ConcretizationKind::ConcretizeForPrivateMethod(_)
                        | ConcretizationKind::ConcretizeForMethod { .. },
                    ..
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
            return Ok(Some(TailCall::RecFlow(
                t,
                u.dupe(),
                DepthTrace::rec_trace(trace),
            )));
        }
        // The polymorphic types that two type applications compared with each other apply are
        // compared where they were reached, and the members of an intersection one at a time:
        // see `compare_type_apps`.
        (
            DefT(_, deref!(PolyT(_))) | IntersectionT(..),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForTypeApps,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
                let t = mk_typeapp_instance_annot(
                    cx,
                    &env,
                    Some(trace),
                    use_op.dupe(),
                    &reason_op,
                    reason_tapp,
                    *from_value,
                    None,
                    type_,
                    targs.dupe(),
                    *strictness_kind,
                )?;
                return Ok(Some(TailCall::RecFlowInEnv {
                    env,
                    l: t,
                    u: u.dupe(),
                    trace: DepthTrace::rec_trace(trace),
                    expanding_type_app: seen.map(|_| l.dupe()),
                }));
            } else if let ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForInspection
                        | ConcretizationKind::ConcretizeForWalk(_),
                    collector,
                    ..
                }),
            ) = u.deref()
                && env.is_reaching_collector(collector)
                && collector.add_if_new(l.dupe())
            {
                env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
        (
            NamespaceT(ns),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { use_op, .. },
                    ..
                }),
            ),
        ) if ns.namespace_symbol.kind() == flow_common::flow_symbol::SymbolKind::SymbolModule
            && let VirtualUseOpInner::Op(VirtualRootUseOp::GetProperty(prop_reason)) =
                use_op.deref() =>
        {
            let new_u = type_util::mod_use_op_of_use_t(
                |_| UseOp::op(VirtualRootUseOp::GetExport(prop_reason.clone())),
                u,
            );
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
                        | ConcretizationKind::ConcretizeForClassExtends(_)
                        | ConcretizationKind::ConcretizeForValueToTypeReference,
                    collector,
                    ..
                }),
            ),
        ) if flow_js_utils::is_ts_enum_symbol(&ns.namespace_symbol) => {
            if collector.add_if_new(l.dupe()) {
                env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            }
        }
        // unwrap namespace type into object type, drop all information about types in the namespace
        (NamespaceT(ns), _) => {
            rec_flow(cx, env, trace, (&ns.values_type, u))?;
        }

        // A value referenced as a type; see [value_to_type_reference].
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForValueToTypeReference,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add_including_empty(l.dupe());
        }

        // **********************
        // *    opaque types    *
        // **********************

        // Repositioning should happen before opaque types are considered so that we can
        // have the "most recent" location when we do look at the opaque type
        (
            NominalT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // An opaque indexer key is converted to a string, like every key that is not a
        // `unique symbol`, and an opaque type whose underlying type or supertype is known is
        // converted through it. They are kept whole before the rules below unwrap them, so the
        // opaque type itself can stay in the key set.
        (
            NominalT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDictKey { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            NominalT { nominal_type, .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForToString(_),
                    collector,
                    ..
                }),
            ),
        ) if flow_js_utils::visible_underlying_t(cx, nominal_type).is_some()
            || nominal_type.upper_t.is_some() =>
        {
            collector.add(l.dupe());
        }

        // The object kit maps the elements of a stuck spread of a tuple itself for some tools,
        // and resolves an `ExactObjectType` itself, to keep it exact. Any other opaque type with
        // an upper bound is its upper bound.
        (
            NominalT { nominal_type, .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectKit,
                    collector,
                    ..
                }),
            ),
        ) if matches!(
            nominal_type.nominal_id,
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_))
        ) =>
        {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            NominalT { nominal_type, .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectKit,
                    ..
                }),
            ),
        ) if let Some(t) = nominal_type.upper_t.as_ref()
            && nominal_type.nominal_id != nominal::Id::ExactObjectType =>
        {
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || Narrowing::Concretize(u.dupe()),
                |cx| rec_flow(cx, env, trace, (t, u)),
            )?;
        }
        (
            NominalT { nominal_type, .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReactKit,
                    ..
                }),
            ),
        ) if let Some(t) = nominal_type.upper_t.as_ref() => {
            FlowJs::flow_upper_bound_unless_cycle(
                cx,
                env,
                l,
                || Narrowing::Concretize(u.dupe()),
                |cx| rec_flow(cx, env, trace, (t, u)),
            )?;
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
        // A key set already classifies each member as a property key. Expanding
        // it again repeatedly flattens potentially huge dictionary key sets.
        (
            KeysT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForToString(_)
                        | ConcretizationKind::ConcretizeForDictKey {
                            include_symbols: true,
                        },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (KeysT(reason1, o1), _) => {
            flow_keys_to_use(cx, env, trace, l, reason1, o1, u)?;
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
            if collector.add_if_new(l.dupe()) {
                env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
            }
        }

        // In general, typechecking is monotonic in the sense that more constraints
        // produce more errors. However, sometimes we may want to speculatively try
        // out constraints, backtracking if they produce errors (and removing the
        // errors produced). This is useful to typecheck union types and
        // intersection types: see below.
        // NOTE: It is important that any def type that simplifies to a union or
        // intersection of other def types be processed before we process unions
        // and intersections: otherwise we may get spurious errors.

        // ********************************
        // * union and intersection types *
        // ********************************
        // We don't want to miss any union optimizations because of unevaluated type destructors, so
        // if our union contains any of these problematic types, we force it to resolve its elements before
        // considering its upper bound
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForUnionResolution,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (UnionT(reason, rep), _) if rep.members_iter().any(flow_js_utils::is_union_resolvable) => {
            let resolve = |cx: &mut Context<'cx>| {
                let (unresolved, resolved): (Vec<Type>, Vec<Type>) = rep
                    .members_iter()
                    .duped()
                    .partition(flow_js_utils::is_union_resolvable);
                let union_t = resolve_union(cx, env, Some(trace), reason, &unresolved, &resolved)?;
                rec_flow(cx, env, trace, (&union_t, u))
            };
            if rep.members_iter().any(|t| matches!(t.deref(), KeysT(..))) {
                unless_keys_flowing(cx, l, u, resolve)?;
            } else {
                resolve(cx)?;
            }
        }
        // Don't split the union type into its constituent members.
        // Instead, reposition the entire union type.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            UnionT(..),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSealGeneric
                        | ConcretizationKind::ConcretizeForObjectKit,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A union key that is, as written, the key of the indexer an element access reads from
        // is kept as written: the access reads the value of the indexer for it.
        (
            UnionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForElem {
                        indexer_key: Some(key),
                        ..
                    },
                    collector,
                    ..
                }),
            ),
        ) if concrete_type_eq::eq_with_env(cx, env, l, key) => {
            collector.add(l.dupe());
        }
        // `get_keys` takes the keys of a union, and an element access accesses a union of keys,
        // from the union as a whole, with its members concretized where it stands. An element
        // access goes through each member union on its own, as each member flowed into it before.
        (
            UnionT(r, rep),
            ConcretizeT(
                data @ deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForKeys { .. }
                        | ConcretizationKind::ConcretizeForElem { .. },
                    ..
                }),
            ),
        ) => {
            let nested = matches!(data.kind, ConcretizationKind::ConcretizeForElem { .. });
            data.collector.add(concretize_kept_union(
                cx, env, trace, l, r, rep, data, nested,
            )?);
        }
        // An index signature key, a conversion to a string, a React tool, the object of an element
        // access, of a private member access, of a property write, of a lookup or of a method
        // call, the class of a construction and a callee take the members of a union of literals
        // of one kind alike, so that a failure is reported once for the union, and go through the
        // members of any other union.
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDictKey { .. }
                        | ConcretizationKind::ConcretizeForToString(_)
                        | ConcretizationKind::ConcretizeForReactKit,
                    collector,
                    ..
                }),
            ),
        ) if rep.is_direct_enum_with_tag() => {
            collector.add(l.dupe());
        }
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetElem(_)
                        | ConcretizationKind::ConcretizeForSetElem(_)
                        | ConcretizationKind::ConcretizeForCallElem,
                    collector,
                    ..
                }),
            ),
        ) if rep.is_direct_enum_with_tag() => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForSetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForPrivateMethod(_)
                        | ConcretizationKind::ConcretizeForConstructor(_)
                        | ConcretizationKind::ConcretizeForSetProp(_)
                        | ConcretizationKind::ConcretizeForCall(_)
                        | ConcretizationKind::ConcretizeForLookup
                        | ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForGetProp { .. },
                    collector,
                    ..
                }),
            ),
        ) if matches!(rep.check_enum_with_tag(), Some((enums, Some(_))) if enums.len() > 1) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            UnionT(_, urep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDictKey { .. }
                        | ConcretizationKind::ConcretizeForToString(_)
                        | ConcretizationKind::ConcretizeForReactKit
                        | ConcretizationKind::ConcretizeForGetElem(_)
                        | ConcretizationKind::ConcretizeForSetElem(_)
                        | ConcretizationKind::ConcretizeForCallElem
                        | ConcretizationKind::ConcretizeForGetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForSetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForPrivateMethod(_)
                        | ConcretizationKind::ConcretizeForConstructor(_)
                        | ConcretizationKind::ConcretizeForSetProp(_)
                        | ConcretizationKind::ConcretizeForCall(_)
                        | ConcretizationKind::ConcretizeForLookup
                        | ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForGetProp { .. },
                    ..
                }),
            ),
        ) => {
            flow_all_in_union(cx, env, trace, urep, u)?;
        }
        // A distributive conditional type takes the members of a union of literals of one kind
        // alike too (see `conditional_type_of_concrete`).
        (
            UnionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForConditional {
                        distributive: true,
                        ..
                    },
                    collector,
                    ..
                }),
            ),
        ) if matches!(rep.check_enum_with_tag(), Some((enums, Some(_))) if enums.len() > 1) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A property read in a conditional test goes through the members of a union.
        (
            UnionT(_, urep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForTestProp(_),
                    ..
                }),
            ),
        ) => {
            flow_all_in_union(cx, env, trace, urep, u)?;
        }
        (UnionT(_, rep), _)
            if match u.deref() {
                ConcretizeT(
                    deref!(ConcretizeTData {
                        kind: ConcretizationKind::ConcretizeForConditional { distributive, .. },
                        ..
                    }),
                ) => *distributive,
                _ => true,
            } =>
        {
            flow_all_in_union(cx, env, trace, rep, u)?;
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForNullishFilter(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // special treatment for some operations on intersections: these
        // rules fire for particular UBs whose constraints can (or must)
        // be resolved against intersection LBs as a whole, instead of
        // by decomposing the intersection into its parts.

        // These kinds take an intersection whole, from where it was reached. Cases of an
        // intersection need to produce errors on non-existent properties instead of a default,
        // so that other cases may be tried instead and succeed (see `get_prop`). A method call
        // and a call go through the members of an intersection one at a time (see `method` and
        // `call`). A conditional type checks the whole intersection against its extends type: it
        // distributes over unions only. An intersection is repositioned and specialized as a
        // whole (see `specialize_concrete`).
        (
            IntersectionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLookup
                        | ConcretizationKind::ConcretizeForGetProp { .. }
                        | ConcretizationKind::ConcretizeForReposLower
                        | ConcretizationKind::ConcretizeForSealGeneric
                        | ConcretizationKind::ConcretizeForObjRest(_)
                        | ConcretizationKind::ConcretizeForObjectKit
                        | ConcretizationKind::ConcretizeForGetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForSetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForPrivateMethod(_)
                        | ConcretizationKind::ConcretizeForConditional { .. }
                        | ConcretizationKind::ConcretizeForConstructor(_)
                        | ConcretizationKind::ConcretizeForTestProp(_)
                        | ConcretizationKind::ConcretizeForSetProp(_)
                        | ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForCall(_)
                        | ConcretizationKind::ConcretizeForSpecialize(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // The override check compares the derived class with each member of an intersection on
        // its own.
        (
            IntersectionT(_, rep),
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason,
                    kind: kind @ ConcretizationKind::ConcretizeForSuperCheck(members),
                    seen,
                    collector: _,
                }),
            ),
        ) => {
            if let KeptIntersection::New = seen.start_kept_intersection(rep) {
                let walked = rep.members_iter().try_for_each(|member| {
                    let member_collector = type_collector::TypeCollector::create();
                    let member_u = UseT::new(ConcretizeT(Box::new(ConcretizeTData {
                        reason: reason.dupe(),
                        kind: kind.clone(),
                        seen: seen.for_members(),
                        collector: member_collector.dupe(),
                    })));
                    rec_flow(cx, env, trace, (member, &member_u))?;
                    members.add(member.dupe(), member_collector);
                    Ok::<(), FlowJsException>(())
                });
                seen.finish_kept_intersection(rep, walked.is_ok().then(|| l.dupe()));
                walked?;
            }
        }
        // Making a type hook-like keeps an intersection as it is, and so do predicates, so that a
        // predicate upper bound does not prematurely decompose an intersection lower bound. A
        // `match` argument keeps an intersection as written too: the exhaustiveness check
        // concretizes the whole intersection again, recording its other members as they are.
        (
            IntersectionT(_, _),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForHooklike
                        | ConcretizationKind::ConcretizeForPredicate(_)
                        | ConcretizationKind::ConcretizeForMatchArg {
                            intersections: MatchArgIntersections::Keep,
                            ..
                        },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // These kinds keep an intersection whole, and their callers go through its members.
        (
            IntersectionT(r, rep),
            ConcretizeT(
                data @ deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForOptionalChain
                        | ConcretizationKind::ConcretizeForEnumExhaustiveCheck
                        | ConcretizationKind::ConcretizeForOperatorsChecking
                        | ConcretizationKind::ConcretizeForComputedObjectKeys
                        | ConcretizationKind::ConcretizeForObjectAssign
                        | ConcretizationKind::ConcretizeForKeys { .. }
                        | ConcretizationKind::ConcretizeForHasOwnProp(_)
                        | ConcretizationKind::ConcretizeForElem { .. }
                        | ConcretizationKind::ConcretizeForDictKey { .. }
                        | ConcretizationKind::ConcretizeForToString(_)
                        | ConcretizationKind::ConcretizeForValues
                        | ConcretizationKind::ConcretizeForObjectValues(_)
                        | ConcretizationKind::ConcretizeForDestructuring
                        | ConcretizationKind::ConcretizeForUnusedPromiseCheck
                        | ConcretizationKind::ConcretizeForArrRest
                        | ConcretizationKind::ConcretizeForStatics
                        | ConcretizationKind::ConcretizeAll
                        | ConcretizationKind::ConcretizeForMixin
                        | ConcretizationKind::ConcretizeForGetProto
                        | ConcretizationKind::ConcretizeForDeepReadOnly(_)
                        | ConcretizationKind::ConcretizeForExtends
                        | ConcretizationKind::ConcretizeForSpread
                        | ConcretizationKind::ConcretizeForThisSpecialize
                        | ConcretizationKind::ConcretizeForReactKit,
                    ..
                }),
            ),
        ) => {
            if let Some(t) = concretize_kept_intersection(cx, env, trace, l, r, rep, data)? {
                data.collector.add(t);
            }
        }
        // An element access keeps an intersection whole too, and goes on from it where it was
        // reached.
        (
            IntersectionT(r, rep),
            ConcretizeT(
                data @ deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetElem(_)
                        | ConcretizationKind::ConcretizeForSetElem(_)
                        | ConcretizationKind::ConcretizeForCallElem,
                    ..
                }),
            ),
        ) => {
            if let Some(t) = concretize_kept_intersection(cx, env, trace, l, r, rep, data)? {
                env.add_reached_type(&data.collector, t, trace, type_util::use_op_of_use_t(u));
            }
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
                match speculation_kit::try_singleton_custom_throw_on_failure(
                    cx,
                    env,
                    Box::new(|cx, env| rec_flow(cx, env, trace, (member, &sub_u))),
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
                            data.collector.add_including_empty(t);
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
        // An optional chain takes the type from here on, and so does a spread element, which
        // `resolve_spread` resolves.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForOptionalChain
                        | ConcretizationKind::ConcretizeForSpread,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ********************
        // * conditional type *
        // ********************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForConditional { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
        #[rustfmt::skip]
        (
            DefT(_, deref!(ClassT(deref!(ThisInstanceT(..)))))
            | DefT(_, deref!(PolyT(deref!(PolyTData {
                t_out: deref!(DefT(_, deref!(ClassT(deref!(ThisInstanceT(..)))))),
                ..
            }))))
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForMixin,
                collector,
                ..
            })),
        ) => {
            collector.add(l.dupe());
        }

        // ***************************************
        // * generic function may be specialized *
        // ***************************************

        // A definition, `any` or a placeholder is specialized as a whole: see
        // `specialize_concrete`.
        (
            DefT(..) | AnyT(_, _) | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSpecialize(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A class, a this-abstracted interface, or a value with a construct signature, which
        // `this_specialize` specializes.
        #[rustfmt::skip]
        (
            DefT(_, deref!(ClassT(_)))
            | DefT(_, deref!(InstanceT(_)))
            | ThisInstanceT(..)
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForThisSpecialize,
                collector,
                ..
            })),
        ) => {
            collector.add(l.dupe());
        }
        (
            DefT(_, deref!(PolyT(deref!(_)))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            DefT(_, deref!(ClassT(deref!(ThisInstanceT(..))))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
                        | ConcretizationKind::ConcretizeForUnusedPromiseCheck
                        | ConcretizationKind::ConcretizeForDefaultProps { .. }
                        | ConcretizationKind::ConcretizeForReactKit,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // The rules below are hit when a polymorphic type appears outside a
        // type application expression - i.e. not followed by a type argument list
        // delimited by angle brackets.
        // We want to require full expressions in type positions like annotations,
        // but allow use of polymorphically-typed values - for example, in class
        // extends clauses and at function call sites - without explicit type
        // arguments, since typically they're easily inferred from context.
        //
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
        ) if flow_js_utils::object_like_op(u)
            || matches!(
                u.deref(),
                ConcretizeT(deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForCallElem,
                    ..
                }))
            ) =>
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
        // A polymorphic callee is instantiated by the call (`call`).
        (
            DefT(_, deref!(PolyT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForCall(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A construction instantiates a polymorphic class itself (see `construct`).
        (
            DefT(_, deref!(PolyT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForConstructor(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A callable object whose call is polymorphic is a polymorphic component, which the react
        // kit instantiates.
        (
            DefT(r, callable_def),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReactKit,
                    ..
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

        // ******************************
        // * functions statics - part A *
        // ******************************
        #[rustfmt::skip]
        (
            DefT(_, deref!(FunT(..)))
            | DefT(_, deref!(PolyT(deref!(PolyTData {
                t_out: deref!(DefT(_, deref!(FunT(..)))), ..
            })))),
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForMethod { .. },
                collector,
                ..
            })),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
        // A method call instantiates a polymorphic type itself (see `method`).
        (
            DefT(_, deref!(PolyT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        #[rustfmt::skip]
        (
            DefT(reason_tapp, deref!(PolyT(deref!(PolyTData {
                tparams_loc, tparams: ids, t_out: t, ..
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
            // Nothing solves the type arguments for a use other than a call, so they are the
            // bounds of the type parameters, as for the statics of a polymorphic class above.
            let targs = flow_js_utils::instantiate_poly_param_upper_bounds(cx, &poly_t.1)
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
                poly_t.0,
                &poly_t.1,
                poly_t.2,
                targs,
            )?;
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { .. }
                        | ConcretizationKind::ConcretizeForGetElem(_)
                        | ConcretizationKind::ConcretizeForSetElem(_)
                        | ConcretizationKind::ConcretizeForTestProp(_)
                        | ConcretizationKind::ConcretizeForSetProp(_),
                    ..
                }),
            ),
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
        // The react kit runs its tool on the component from here on, and the return of a
        // constructor is taken as it is.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReactKit
                        | ConcretizationKind::ConcretizeForConstructorReturn,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // *********************************************************
        // * class types derive instance types (with constructors) *
        // *********************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForConstructor(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // Since we don't know the signature of a method on AnyT, assume every
        // parameter is an AnyT (see `method`).
        (
            AnyT(_, _) | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // ********************
        // * __proto__ getter *
        // ********************
        (
            DefT(_, deref!(InstanceT(_) | ObjT(_)))
            | ObjProtoT(_)
            | FunProtoT(_)
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProto,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }

        // ********************************************************
        // * instances of classes may have their fields looked up *
        // ********************************************************
        (
            DefT(_, deref!(InstanceT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLookup,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // ********************************
        // * ... and their fields written *
        // ********************************
        // A property write (`set_prop`) takes these objects from here on. A function and a class
        // are written through their statics above, and the prototypes of objects and functions
        // through the instances below.
        (
            DefT(_, deref!(InstanceT(_) | ObjT(_) | ArrT(_) | EnumObjectT { .. }))
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSetProp(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // *****************************
        // * ... and their fields read *
        // *****************************
        (
            DefT(_, deref!(InstanceT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // ********************************
        // * ... and their methods called *
        // ********************************
        (
            DefT(_, deref!(InstanceT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // *****************************************************************
        // * Object.assign logic has been moved to type_operation_utils.rs *
        // *****************************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectAssign
                        | ConcretizationKind::ConcretizeForDestructuring,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // The rest of an object is taken from these as they are.
        (
            DefT(_, deref!(ObjT(_) | NullT(_) | VoidT(_) | TsVoidT | InstanceT(_)))
            | ObjProtoT(_)
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjRest(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // *******************************************
        // * objects may have their fields looked up *
        // *******************************************
        (
            DefT(_, deref!(ObjT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLookup,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            AnyT(_, _) | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLookup,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // *****************************
        // * ... and their fields read *
        // *****************************
        (
            DefT(_, deref!(ObjT(_))) | AnyT(_, _) | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // ********************************
        // * ... and their methods called *
        // ********************************
        (
            DefT(_, deref!(ObjT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // Expressions may be used as keys to access objects and arrays. In
        // general, we cannot evaluate such expressions at compile time. However,
        // in some idiomatic special cases, we can; in such cases, we know exactly
        // which strings/numbers the keys may be, and thus, we can use precise
        // properties and indices to resolve the accesses.

        // **********************************************************************
        // * objects/arrays may have their properties/elements written and read *
        // **********************************************************************
        // `elem_access` takes the object of an element access from here on, where it was reached,
        // and does with it what the rules for each access did: strings have their characters read,
        // and objects, arrays, instances and `any`, and classes whose elements are called, have
        // their elements accessed.
        (
            DefT(
                _,
                deref!(
                    StrGeneralT(_)
                        | SingletonStrT { .. }
                        | ObjT(_)
                        | ArrT(_)
                        | InstanceT(_)
                        | EnumObjectT { .. }
                ),
            )
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetElem(_),
                    collector,
                    ..
                }),
            ),
        )
        | (
            DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_) | EnumObjectT { .. }))
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSetElem(_),
                    collector,
                    ..
                }),
            ),
        )
        | (
            DefT(_, deref!(ObjT(_) | ArrT(_) | InstanceT(_) | ClassT(_)))
            | AnyT(_, _)
            | PlaceholderT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForCallElem,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // An element access takes the concrete key from here on: the rules above are the rules
        // that also applied to the key, and `elem` dispatches on the object.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForElem { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            DefT(_, deref!(ArrT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { propref, .. },
                    collector,
                    ..
                }),
            ),
        ) if name_of_propref(propref).is_some_and(|name| name.matches_str("constructor")) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            DefT(_, deref!(ArrT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { prop_name, .. },
                    collector,
                    ..
                }),
            ),
        ) if prop_name
            .as_ref()
            .is_some_and(|name| name.matches_str("constructor")) =>
        {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // The rest of a generalized tuple type is taken from its elements, not from its upper bound.
        (
            NominalT { nominal_type, .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForArrRest,
                    collector,
                    ..
                }),
            ),
        ) if matches!(
            nominal_type.nominal_id,
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_))
        ) =>
        {
            collector.add(l.dupe());
        }

        // **************
        // * object kit *
        // **************
        // The object kit goes through the supers of an instance: a super that is not yet concrete
        // is concretized where the instance stands.
        (
            DefT(r, deref!(InstanceT(instance))),
            ConcretizeT(
                data @ deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectKit,
                    ..
                }),
            ),
        ) => {
            for t in concretize_super(cx, env, trace, l, r, instance, data)? {
                env.add_reached_type(&data.collector, t, trace, type_util::use_op_of_use_t(u));
            }
        }
        // The object kit goes on with every other type where it was reached.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjectKit,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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

        // Predicate_kit and default props should not see unwrapped opaque type
        (
            NominalT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    reason: _,
                    kind: ConcretizationKind::ConcretizeForPredicate(_)
                        | ConcretizationKind::ConcretizeForDefaultProps { keep_opaque: true },
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        (
            NominalT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSealGeneric,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
                || Narrowing::Concretize(u.dupe()),
                |cx| rec_flow(cx, env, trace, (t, &u_mod)),
            )?;
        }
        // ***************************************************************************************
        // * final shared concretization point for operators, predicates and sentinel prop tests *
        // ***************************************************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForOperatorsChecking
                        | ConcretizationKind::ConcretizeForPredicate(_)
                        | ConcretizationKind::ConcretizeForSentinelPropTest,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // ******************************
        // * functions statics - part B *
        // ******************************
        (DefT(reason, deref!(FunT(static_, _))), _) if flow_js_utils::object_like_op(u) => {
            helpers::flow_repositioned_lower(cx, env, trace, reason, static_, u)?;
        }
        // *****************************************
        // * classes can have their prototype read *
        // *****************************************
        (
            DefT(_, deref!(ClassT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp {
                        propref: PropRef::Named { name, .. },
                        ..
                    },
                    collector,
                    ..
                }),
            ),
        ) if name == &Name::new("prototype") => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // *****************
        // * class statics *
        // *****************
        (
            DefT(_, deref!(ClassT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (DefT(reason, deref!(ClassT(instance))), _) if flow_js_utils::object_like_op(u) => {
            let statics_use_op = use_op_of_use_t(u).unwrap_or_else(unknown_use);
            for static_ in
                helpers::get_statics(cx, env, Some(trace), &statics_use_op, reason, instance)?
            {
                rec_flow(cx, env, trace, (&static_, u))?;
            }
        }
        // *********
        // * enums *
        // *********
        (
            DefT(_, deref!(EnumObjectT { enum_info, .. })),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp {
                        propref: PropRef::Named { .. },
                        ..
                    },
                    collector,
                    ..
                }),
            ),
        ) if let EnumInfoInner::ConcreteEnum(_) = EnumInfo::deref(enum_info) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            DefT(_, deref!(EnumObjectT { .. } | EnumValueT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // A property read in a conditional test (`test_prop`) takes the object from here on.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForTestProp(_),
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDefaultProps { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add_including_empty(l.dupe());
        }

        // *****************
        // * repositioning *
        // *****************

        // A lower bound is repositioned to where it is used, usually the location of the use,
        // once it is concrete; the lower bound's location (which is being overwritten) is where
        // it was defined (`flow_repositioned_lower`). The type that `seal_generic` gives the
        // identity of a generic is taken where it was reached too.
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForReposLower
                        | ConcretizationKind::ConcretizeForSealGeneric,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }

        // ***********************************************************
        // * generics                                                *
        // ***********************************************************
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
        // The ends of prototype chains end lookups (see `lookup_at`).
        (
            ObjProtoT(_) | FunProtoT(_) | DefT(_, deref!(NullT(_))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForLookup,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
        // The super check only involves non-strict lookups, and these end the prototype chains
        // that the extends check goes up.
        (
            DefT(_, deref!(NullT(_))) | ObjProtoT(_) | FunProtoT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForSuperCheck(_)
                        | ConcretizationKind::ConcretizeForExtends,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // Unwrap deep readonly
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDeepReadOnly(_)
                        | ConcretizationKind::ConcretizeForHooklike,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // Render Type Misc Uses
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
            exit_renders(
                cx,
                env,
                trace,
                r,
                renders_structural_type,
                any_short_circuits(u),
                move |cx, env, trace, t| rec_flow(cx, env, trace, (t, u)),
            )?;
        }
        // ***********************
        // * Object library call *
        // ***********************
        // `Object.prototype` is its own statics, not the statics of the `Object` class.
        (
            ObjProtoT(_),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForStatics,
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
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
        (
            TemplateLiteralT { .. },
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForDictKey { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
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
        // ***********************************************************
        // * ToString abstract operation and the indexer of a key set *
        // ***********************************************************
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForToString(_)
                        | ConcretizationKind::ConcretizeForDictKey { .. },
                    collector,
                    ..
                }),
            ),
        ) => {
            collector.add(l.dupe());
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
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetProp { .. }
                    | ConcretizationKind::ConcretizeForLookup
                    | ConcretizationKind::ConcretizeForMethod { .. },
                ..
            })),
        ) => {
            match u.deref() {
                ConcretizeT(deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForMethod {
                        use_op,
                        prop_reason: method_reason,
                        prop_name: Some(name),
                    },
                    ..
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
                ConcretizeT(deref!(ConcretizeTData {
                    reason: get_reason,
                    kind: ConcretizationKind::ConcretizeForGetProp {
                        use_op,
                        propref: PropRef::Named { name, .. },
                    },
                    ..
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
                            prop_loc: get_reason.loc().dupe(),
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
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetProp { .. }
                    | ConcretizationKind::ConcretizeForLookup
                    | ConcretizationKind::ConcretizeForMethod { .. },
                ..
            })),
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
        (
            DefT(_, deref!(ArrT(deref!(TupleAT(_))))),
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp {
                        propref: PropRef::Named { name, .. },
                        ..
                    },
                    collector,
                    ..
                }),
            ),
        ) if name == &Name::new("length") => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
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
            ConcretizeT(deref!(ConcretizeTData {
                kind: ConcretizationKind::ConcretizeForGetProp { .. }
                    | ConcretizationKind::ConcretizeForLookup
                    | ConcretizationKind::ConcretizeForMethod { .. },
                ..
            })),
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { .. }
                        | ConcretizationKind::ConcretizeForLookup
                        | ConcretizationKind::ConcretizeForMethod { .. },
                    ..
                }),
            ),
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
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForGetProp { .. }
                        | ConcretizationKind::ConcretizeForSetProp(_)
                        | ConcretizationKind::ConcretizeForLookup
                        | ConcretizationKind::ConcretizeForMethod { .. },
                    ..
                }),
            ),
        ) => {
            let fun_proto = Type::new(FunProtoT(lreason.dupe()));
            rec_flow(cx, env, trace, (&fun_proto, u))?;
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
                        | ConcretizationKind::ConcretizeForStatics
                        | ConcretizationKind::ConcretizeForMixin
                        | ConcretizationKind::ConcretizeForGetProto
                        | ConcretizationKind::ConcretizeForThisSpecialize
                        | ConcretizationKind::ConcretizeForObjectValues(_)
                        | ConcretizationKind::ConcretizeForValues
                        | ConcretizationKind::ConcretizeForArrRest
                        | ConcretizationKind::ConcretizeForSuperCheck(_)
                        | ConcretizationKind::ConcretizeForKeys { .. }
                        | ConcretizationKind::ConcretizeForHasOwnProp(_)
                        | ConcretizationKind::ConcretizeForExtends
                        | ConcretizationKind::ConcretizeAll,
                    seen: _,
                    collector,
                }),
            ),
        ) => {
            collector.add(l.dupe());
        }
        // A call goes on with the rest of its callees where they were reached (`call`), and a
        // lookup with every other type where it was reached (see `lookup_at`).
        (
            _,
            ConcretizeT(
                deref!(ConcretizeTData {
                    kind: ConcretizationKind::ConcretizeForObjRest(_)
                        | ConcretizationKind::ConcretizeForGetElem(_)
                        | ConcretizationKind::ConcretizeForSetElem(_)
                        | ConcretizationKind::ConcretizeForCallElem
                        | ConcretizationKind::ConcretizeForGetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForSetPrivateProp(_)
                        | ConcretizationKind::ConcretizeForPrivateMethod(_)
                        | ConcretizationKind::ConcretizeForSetProp(_)
                        | ConcretizationKind::ConcretizeForTypeApps
                        | ConcretizationKind::ConcretizeForSpecialize(_)
                        | ConcretizationKind::ConcretizeForMethod { .. }
                        | ConcretizationKind::ConcretizeForGetProp { .. }
                        | ConcretizationKind::ConcretizeForCall(_)
                        | ConcretizationKind::ConcretizeForLookup,
                    collector,
                    ..
                }),
            ),
        ) => {
            env.add_reached_type(collector, l.dupe(), trace, type_util::use_op_of_use_t(u));
        }
    }
    Ok(None)
}
