/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_typing_errors::error_message::EPrivateLookupFailedData;
use flow_typing_errors::error_message::EPropNotFoundInLookupData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::intermediate_error_types::InvalidObjKey;
use flow_typing_flow_common::flow_js_utils::CgLookupArgs;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::ChainLink;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::LookupTData;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::SetPropData;
use flow_typing_type::type_::WriteElemData;
use flow_typing_type::type_::type_collector::TypeCollector;

use super::helpers::*;
use super::*;
use crate::default_resolve;
use crate::speculation_kit;

impl flow_js_utils::GetPropHelper for FlowJs {
    type R =
        Box<dyn for<'b> FnOnce(&mut Context<'b>, TypeCollector) -> Result<(), FlowJsException>>;

    fn error_type<'cx>(
        _cx: &mut Context<'cx>,
        _env: &FlowJsEnv,
        _trace: DepthTrace,
        reason: Reason,
    ) -> Result<Self::R, FlowJsException> {
        Ok(Box::new(move |_cx, tout| {
            tout.add(any_t::error(reason));
            Ok(())
        }))
    }

    fn return_<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        _use_op: UseOp,
        trace: DepthTrace,
        t: Type,
    ) -> Result<Self::R, FlowJsException> {
        let t = helpers::eval_top_level_eval_t(cx, env, trace, t)?;
        Ok(Box::new(move |_cx, tout| {
            tout.add(t);
            Ok(())
        }))
    }

    fn dict_read_check<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        pair: (&Type, &Type),
    ) -> Result<(), FlowJsException> {
        rec_flow_t(cx, env, trace, use_op.dupe(), pair)
    }

    fn reposition<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        loc: ALoc,
        t: Type,
    ) -> Result<Type, FlowJsException> {
        helpers::reposition_for_flow(cx, env, trace, loc, None, None, t)
    }

    fn cg_lookup<'cx>(
        _cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        obj_t: Type,
        method_accessible: bool,
        super_t: Type,
        args: CgLookupArgs,
    ) -> Result<Self::R, FlowJsException> {
        let env = env.dupe();
        let CgLookupArgs {
            reason_op,
            lookup_kind,
            indexer_fallback,
            propref,
            use_op,
            ids,
            chain,
            access_strictness_kind: _,
        } = args;
        Ok(Box::new(move |cx, tout| {
            rec_flow(
                cx,
                &env,
                trace,
                (
                    &super_t,
                    &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                        reason: reason_op,
                        lookup_kind: Box::new(lookup_kind),
                        indexer_fallback,
                        try_ts_on_failure: Rc::from([]),
                        propref: Box::new(propref),
                        lookup_action: Box::new(LookupAction::ReadProp(Box::new(ReadPropData {
                            use_op,
                            obj_t,
                            tout,
                        }))),
                        method_accessible,
                        ids: Some(ids),
                        chain,
                        ignore_dicts: false,
                    }))),
                ),
            )
        }))
    }

    fn cg_get_prop<'cx>(
        _cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: Type,
        args: (
            UseOp,
            Reason,
            Option<i32>,
            (Reason, flow_common::reason::Name),
        ),
        _access_strictness_kind: TypeStrictnessKind,
    ) -> Result<Self::R, FlowJsException> {
        let env = env.dupe();
        let (use_op, access_reason, id, (prop_reason, name)) = args;
        let env = env.dupe();
        Ok(Box::new(move |cx, tout| {
            rec_flow(
                cx,
                &env,
                trace,
                (
                    &t,
                    &UseT::new(UseTInner::GetPropT(Box::new(GetPropTData {
                        use_op,
                        reason: access_reason,
                        id,
                        from_annot: false,
                        skip_optional: false,
                        propref: Box::new(flow_typing_type::type_util::mk_named_prop(
                            prop_reason,
                            false,
                            name,
                        )),
                        tout,
                        hint: hint_unavailable(),
                    }))),
                ),
            )
        }))
    }

    fn mk_react_dro<'cx>(
        cx: &mut Context<'cx>,
        _env: &FlowJsEnv,
        use_op: UseOp,
        dro: &ReactDro,
        t: Type,
    ) -> Type {
        mk_react_dro(cx, use_op, dro.clone(), t)
    }

    fn key_overlaps_with_indexer() -> Option<
        for<'b> fn(
            &mut Context<'b>,
            &FlowJsEnv,
            &Type,
            &Type,
        ) -> Result<bool, flow_utils_concurrency::job_error::JobError>,
    > {
        Some(speculative_subtyping_succeeds_non_speculating)
    }
}

// Property lookup functions in objects and instances

pub(crate) fn prop_typo_suggestion<'cx>(
    cx: &mut Context<'cx>,
    ids: &[properties::Id],
    name: &str,
) -> Option<FlowSmolStr> {
    let possible_names: Vec<_> = ids
        .iter()
        .flat_map(|id| {
            cx.find_props(id.dupe())
                .iter()
                .filter_map(|(k, _)| k.as_smol_str_opt().map(Dupe::dupe))
                // A class's `constructor` method isn't a member, so a missing member of
                // that name is never its own typo.
                .filter(|k| k != name)
                .collect::<Vec<_>>()
        })
        .collect();
    let refs: Vec<&FlowSmolStr> = possible_names.iter().collect();
    flow_common_utils::utils_js::typo_suggestion(&refs, name)
}

/// `prop_typo_suggestion` for a property key that may be a symbol. A symbol key
/// has no string spelling to match against string property names, so it gets no
/// suggestion. Passing its empty string accessor instead would land in
/// `typo_suggestion`'s longest-name bucket and suggest every short property.
pub(crate) fn prop_typo_suggestion_for_name<'cx>(
    cx: &mut Context<'cx>,
    ids: &[properties::Id],
    name: &Name,
) -> Option<FlowSmolStr> {
    prop_typo_suggestion(cx, ids, name.as_str_opt()?)
}

pub(super) fn get_private_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    allow_method_access: bool,
    trace: DepthTrace,
    l: &Type,
    reason_c: &Reason,
    instance: &InstType,
    use_op: &UseOp,
    reason_op: &Reason,
    prop_name: &FlowSmolStr,
    scopes: &[ClassBinding],
    is_static: bool,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    match scopes {
        [] => flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPrivateLookupFailed(Box::new(EPrivateLookupFailedData {
                loc: reason_op.loc().dupe(),
                object: flow_js_utils::type_reference_with_reason_for_error(l, reason_c.dupe()),
                prop_name: Name::new(prop_name.dupe()),
                use_op: use_op.dupe(),
            })),
        ),
        [scope, rest_scopes @ ..] => {
            if scope.class_binding_id != instance.class_id {
                get_private_prop(
                    cx,
                    env,
                    allow_method_access,
                    trace,
                    l,
                    reason_c,
                    instance,
                    use_op,
                    reason_op,
                    prop_name,
                    rest_scopes,
                    is_static,
                    tout,
                )
            } else {
                let name = Name::new(prop_name.dupe());
                let do_lookup =
                    |cx: &mut Context<'cx>, p: PropertyType| -> Result<(), FlowJsException> {
                        let action = LookupAction::ReadProp(Box::new(ReadPropData {
                            use_op: use_op.dupe(),
                            obj_t: l.dupe(),
                            tout: tout.dupe(),
                        }));
                        let propref = mk_named_prop(reason_op.dupe(), false, name.dupe());
                        perform_lookup_action(
                            cx,
                            env,
                            trace,
                            &propref,
                            &p,
                            None,
                            PropertySource::PropertyMapProperty,
                            l,
                            reason_op,
                            &action,
                            None,
                        )
                    };
                let field_maps = if is_static {
                    instance.class_private_static_fields.dupe()
                } else {
                    instance.class_private_fields.dupe()
                };
                let props = cx.find_props(field_maps);
                match props.get(&name) {
                    Some(p) => do_lookup(cx, property::property_type(p)),
                    None => {
                        let method_maps = if is_static {
                            instance.class_private_static_methods.dupe()
                        } else {
                            instance.class_private_methods.dupe()
                        };
                        let method_props = cx.find_props(method_maps);
                        match method_props.get(&name) {
                            Some(p) => do_lookup(
                                cx,
                                property::property_type(&flow_js_utils::method_property_for_read(
                                    allow_method_access,
                                    p.dupe(),
                                )),
                            ),
                            None => flow_js_utils::add_output_with_env(
                                cx,
                                env,
                                ErrorMessage::EPrivateLookupFailed(Box::new(
                                    EPrivateLookupFailedData {
                                        loc: reason_op.loc().dupe(),
                                        object: flow_js_utils::type_reference_with_reason_for_error(
                                            l,
                                            reason_c.dupe(),
                                        ),
                                        prop_name: name,
                                        use_op: use_op.dupe(),
                                    },
                                )),
                            ),
                        }
                    }
                }
            }
        }
    }
}

/// Writes `tin` to the private field `#prop_name` of the instance `l`, adding the type of the
/// field to `tout`. The field is that of the first of `scopes`, the class bodies the write is in,
/// innermost first, that is the class of `l`.
pub(super) fn set_private_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    reason_c: &Reason,
    instance: &InstType,
    use_op: &UseOp,
    reason_op: &Reason,
    prop_name: &FlowSmolStr,
    scopes: &[ClassBinding],
    is_static: bool,
    set_mode: SetMode,
    write_ctx: WriteCtx,
    tin: &Type,
    tout: Option<&TypeCollector>,
) -> Result<(), FlowJsException> {
    let lookup_failed = |cx: &mut Context<'cx>| {
        flow_js_utils::add_output_with_env(
            cx,
            env,
            ErrorMessage::EPrivateLookupFailed(Box::new(EPrivateLookupFailedData {
                loc: reason_op.loc().dupe(),
                object: flow_js_utils::type_reference_with_reason_for_error(l, reason_c.dupe()),
                prop_name: Name::new(prop_name.dupe()),
                use_op: use_op.dupe(),
            })),
        )
    };
    match scopes {
        [] => lookup_failed(cx),
        [scope, rest_scopes @ ..] if scope.class_binding_id != instance.class_id => {
            set_private_prop(
                cx,
                env,
                trace,
                l,
                reason_c,
                instance,
                use_op,
                reason_op,
                prop_name,
                rest_scopes,
                is_static,
                set_mode,
                write_ctx,
                tin,
                tout,
            )
        }
        [_, ..] => {
            let map = if is_static {
                instance.class_private_static_fields.dupe()
            } else {
                instance.class_private_fields.dupe()
            };
            let name = Name::new(prop_name.dupe());
            let props = cx.find_props(map);
            match props.get(&name) {
                None => lookup_failed(cx),
                Some(p) => {
                    let action = LookupAction::WriteProp(Box::new(WritePropData {
                        use_op: use_op.dupe(),
                        obj_t: l.dupe(),
                        prop_tout: tout.duped(),
                        tin: tin.dupe(),
                        write_ctx,
                        mode: set_mode,
                    }));
                    let propref = mk_named_prop(reason_op.dupe(), false, name);
                    perform_lookup_action(
                        cx,
                        env,
                        trace,
                        &propref,
                        &property::property_type(p),
                        Some((p, instance.strictness_kind)),
                        PropertySource::PropertyMapProperty,
                        l,
                        reason_op,
                        &action,
                        None,
                    )
                }
            }
        }
    }
}

/// Does what `access` does with the private member of `obj`: a read `o.#x`, a write `o.#x = v` or
/// a method call `o.#m(...)`. `obj` is concretized as these accesses took it, and each of its
/// possible types is accessed as the rules for the access did, where it was reached. Under `trace`
/// the access is part of the flow that runs it; without one it is a flow of its own, which reports
/// reaching the recursion limit at the access.
pub(super) fn private_member_access<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    obj: &Type,
    access: &PrivateMemberAccess<Cx>,
) -> Result<(), FlowJsException> {
    let Some(trace) = trace else {
        return match private_member_access(cx, env, Some(DepthTrace::dummy_trace()), obj, access) {
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(obj).dupe();
                let ru = flow_js_utils::primary_reason_of_use_op(&access.use_op)
                    .unwrap_or_else(|| rl.dupe());
                let loc = pick_recursion_limit_loc(cx, &rl, &ru);
                add_recursion_limit_error(cx, env, loc, Some(access.use_op.dupe()))
            }
            result => result,
        };
    };
    let kind = match &access.action {
        PrivateMemberAction::Get(_) => {
            ConcretizationKind::ConcretizeForGetPrivateProp(access.use_op.dupe())
        }
        PrivateMemberAction::Set { .. } => {
            ConcretizationKind::ConcretizeForSetPrivateProp(access.use_op.dupe())
        }
        PrivateMemberAction::Method { .. } => {
            ConcretizationKind::ConcretizeForPrivateMethod(access.use_op.dupe())
        }
    };
    for_each_reached_concrete_type(
        kind,
        cx,
        env,
        trace,
        &access.reason,
        obj,
        |cx,
         Reached {
             t: l,
             env,
             trace,
             use_op,
         }| match use_op {
            Some(use_op) => private_member_access_of_concrete(
                cx,
                &env,
                trace,
                &l,
                &PrivateMemberAccess {
                    use_op,
                    ..access.clone()
                },
            ),
            None => private_member_access_of_concrete(cx, &env, trace, &l, access),
        },
    )
}

/// `private_member_access` on `l`, a possible type of the object, under the env where it was
/// reached, with the use_op the concretization reached it with.
fn private_member_access_of_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    access: &PrivateMemberAccess<Cx>,
) -> Result<(), FlowJsException> {
    match (l.deref(), &access.action) {
        (
            TypeInner::DefT(reason_c, deref!(DefTInner::InstanceT(inst_t))),
            PrivateMemberAction::Get(tout),
        ) => get_private_prop(
            cx,
            env,
            false,
            trace,
            l,
            reason_c,
            &inst_t.inst,
            &access.use_op,
            &access.reason,
            &access.name,
            &access.class_bindings,
            access.static_,
            tout,
        ),
        (
            TypeInner::DefT(reason_c, deref!(DefTInner::InstanceT(inst_t))),
            PrivateMemberAction::Set {
                set_mode,
                write_ctx,
                tin,
                tout,
            },
        ) => set_private_prop(
            cx,
            env,
            trace,
            l,
            reason_c,
            &inst_t.inst,
            &access.use_op,
            &access.reason,
            &access.name,
            &access.class_bindings,
            access.static_,
            *set_mode,
            *write_ctx,
            tin,
            tout.as_ref(),
        ),
        (
            TypeInner::DefT(reason_c, deref!(DefTInner::InstanceT(inst_t))),
            PrivateMemberAction::Method {
                prop_reason,
                method_action,
            },
        ) => {
            let collector = TypeCollector::create();
            let l_for_private = if access.static_ {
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
                &inst_t.inst,
                &access.use_op,
                &access.reason,
                &access.name,
                &access.class_bindings,
                access.static_,
                &collector,
            )?;
            let funt =
                tvar_resolver::mk_fully_resolved_of_collector(cx, prop_reason.dupe(), &collector);
            apply_method_action(
                cx,
                env,
                trace,
                &funt,
                access.use_op.dupe(),
                access.reason.dupe(),
                l_for_private,
                method_action,
            )
        }
        // The instance id is needed to determine whether or not the private static field exists on
        // that class. Since we look through the scopes for the type of the field, there is no need
        // to look at the static member of the instance. Instead, we just flip the boolean flag to
        // true, indicating that the access on the instance should look at the private static fields
        // instead of the private instance fields.
        (TypeInner::DefT(reason, deref!(DefTInner::ClassT(instance))), _) => {
            let instance = reposition_reason(cx, env, Some(trace), reason, false, instance)?;
            private_member_access(
                cx,
                env,
                Some(trace),
                &instance,
                &PrivateMemberAccess {
                    static_: true,
                    ..access.clone()
                },
            )
        }
        (TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_), PrivateMemberAction::Get(tout)) => {
            tout.add(flow_js_utils::untyped_any_result(l, access.reason.dupe()));
            Ok(())
        }
        (TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_), PrivateMemberAction::Set { .. }) => {
            Ok(())
        }
        // Since we don't know the signature of a method on `any`, assume every parameter is an
        // `any`.
        (
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_),
            PrivateMemberAction::Method {
                prop_reason,
                method_action,
            },
        ) => match method_action.as_ref() {
            MethodAction::NoMethodAction(prop_t) => {
                prop_t.add(flow_js_utils::untyped_any_result(l, prop_reason.dupe()));
                Ok(())
            }
            MethodAction::CallM(
                deref!(CallMData {
                    methodcalltype,
                    specialized_callee,
                    ..
                }),
            ) => {
                let any = flow_js_utils::untyped_any_result(l, access.reason.dupe());
                call_args_iter(
                    |t| {
                        rec_flow(
                            cx,
                            env,
                            trace,
                            (
                                t,
                                &UseT::new(UseTInner::UseT(access.use_op.dupe(), any.dupe())),
                            ),
                        )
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
                Ok(())
            }
            MethodAction::ChainM(..) => {
                let any = flow_js_utils::untyped_any_result(l, access.reason.dupe());
                apply_method_action(
                    cx,
                    env,
                    trace,
                    &any,
                    access.use_op.dupe(),
                    access.reason.dupe(),
                    l.dupe(),
                    method_action,
                )
            }
        },
        // A method of a type known only through its bound is called with that type as `this`, on
        // the bound distributed over its members, or on the bound itself once it is concrete.
        (
            _,
            PrivateMemberAction::Method {
                prop_reason,
                method_action,
            },
        ) if let Some((reason, bound, bounded_id)) = flow_js_utils::as_bounded(cx, l) => {
            let generic_this = bounded_id.with_bound(reason.dupe(), bound.dupe());
            let access = PrivateMemberAccess {
                action: PrivateMemberAction::Method {
                    prop_reason: prop_reason.dupe(),
                    method_action: Box::new(with_meth_generic_this(generic_this, method_action)),
                },
                ..access.clone()
            };
            if !helpers::is_concrete(&bound) {
                let repos_bound = reposition_reason(cx, env, Some(trace), reason, false, &bound)?;
                return seal_generic(
                    cx,
                    env,
                    trace,
                    reason,
                    &bounded_id,
                    &repos_bound,
                    |cx, env, trace, sealed| {
                        private_member_access(cx, env, Some(trace), sealed, &access)
                    },
                );
            }
            let t = match distribute_bound(cx, env, trace, reason, &bound, &bounded_id)? {
                Some(t) => t,
                None => reposition_reason(cx, env, Some(trace), reason, false, &bound)?,
            };
            private_member_access(cx, env, Some(trace), &t, &access)
        }
        (TypeInner::IntersectionT(_, rep), _) => {
            private_member_access_on_members(cx, env, trace, l, rep, access)
        }
        // A union here is a union of literals of one kind, which would all fail alike: a single
        // member is tried first, and if it fails only its error is reported.
        (TypeInner::UnionT(_, rep), _) => {
            let representative = rep.members_iter().next().expect("a union has members");
            let spec_access = PrivateMemberAccess {
                use_op: UseOp::op(RootUseOp::Speculation(Arc::new(access.use_op.dupe()))),
                ..access.clone()
            };
            match speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                    private_member_access(cx, env, Some(trace), representative, &spec_access)
                }),
            ) {
                Err(FlowJsException::SpeculationSingletonError) => {
                    let use_op = flow_js_utils::union_representative_use_op(
                        cx,
                        l,
                        representative,
                        access.use_op.dupe(),
                    );
                    private_member_access(
                        cx,
                        env,
                        Some(trace),
                        representative,
                        &PrivateMemberAccess {
                            use_op,
                            ..access.clone()
                        },
                    )
                }
                Ok(()) => rep.members_iter().try_for_each(|member| {
                    private_member_access(cx, env, Some(trace), member, access)
                }),
                Err(e) => Err(e),
            }
        }
        _ => {
            let kind = match &access.action {
                PrivateMemberAction::Get(_) => UpperKind::IncompatibleGetPrivatePropT,
                PrivateMemberAction::Set { .. } => UpperKind::IncompatibleSetPrivatePropT,
                PrivateMemberAction::Method { .. } => {
                    UpperKind::IncompatibleUnclassified("PrivateMethodT".into())
                }
            };
            flow_js_utils::add_output_with_env(
                cx,
                env,
                flow_js_utils::incompatible_type_error(
                    l,
                    IncompatibleUpperData {
                        loc: access.reason.loc().dupe(),
                        kind,
                    },
                    Some(access.use_op.dupe()),
                ),
            )?;
            default_resolve::default_resolve_private_member_action(
                env,
                None,
                reason_of_t(l).loc().dupe(),
                &access.action,
            );
            Ok(())
        }
    }
}

/// `private_member_access` on the intersection `obj` with the members `rep`: the access holds for
/// `obj` if it holds for one of its members, and goes through the first that it holds for. Each
/// member is concretized from where `obj` was reached, and what a read or a write gives on it is
/// kept only if the access holds for it.
fn private_member_access_on_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    obj: &Type,
    rep: &inter_rep::InterRep,
    access: &PrivateMemberAccess<Cx>,
) -> Result<(), FlowJsException> {
    let spec_use_op = UseOp::op(RootUseOp::Speculation(Arc::new(access.use_op.dupe())));
    let cases: Vec<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + '_>,
    > = rep
        .members_iter()
        .map(|member| {
            let spec_use_op = spec_use_op.dupe();
            Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                let (action, tout, member_tout) = match &access.action {
                    PrivateMemberAction::Get(tout) => {
                        let member_tout = TypeCollector::create();
                        (
                            PrivateMemberAction::Get(member_tout.dupe()),
                            Some(tout),
                            Some(member_tout),
                        )
                    }
                    PrivateMemberAction::Set {
                        set_mode,
                        write_ctx,
                        tin,
                        tout,
                    } => {
                        let member_tout = tout.as_ref().map(|_| TypeCollector::create());
                        (
                            PrivateMemberAction::Set {
                                set_mode: *set_mode,
                                write_ctx: *write_ctx,
                                tin: tin.dupe(),
                                tout: member_tout.as_ref().duped(),
                            },
                            tout.as_ref(),
                            member_tout,
                        )
                    }
                    PrivateMemberAction::Method { .. } => (access.action.clone(), None, None),
                };
                private_member_access(
                    cx,
                    env,
                    Some(trace),
                    member,
                    &PrivateMemberAccess {
                        use_op: spec_use_op,
                        action,
                        ..access.clone()
                    },
                )?;
                if let (Some(tout), Some(member_tout)) = (tout, member_tout) {
                    (member_tout.collect_to_vec().into_iter()).for_each(|t| tout.add(t));
                }
                Ok(())
            }) as _
        })
        .collect();
    let obj_reason = reason_of_t(obj);
    let resolve_callee = (obj_reason.dupe(), rep.members_iter().duped().collect());
    let resolve_loc = obj_reason.loc().dupe();
    speculation_kit::try_custom(
        cx,
        env,
        Some(access.use_op.dupe()),
        None,
        Some(Box::new(move |_: &mut Context<'cx>, env: &FlowJsEnv| {
            default_resolve::default_resolve_private_member_action(
                env,
                Some(&resolve_callee),
                resolve_loc,
                &access.action,
            );
            Ok(())
        })),
        access.reason.loc().dupe(),
        cases,
    )
}

pub(super) fn elem_action_on_obj<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    propref: PropRef,
    obj: &Type,
    reason_op: &Reason,
    action: &ElemAction<Cx>,
) -> Result<(), FlowJsException> {
    match action {
        ElemAction::ReadElem(
            deref!(ReadElemData {
                id,
                from_annot,
                skip_optional,
                tout,
                ..
            }),
        ) => rec_flow(
            cx,
            env,
            trace,
            (
                obj,
                &UseT::new(UseTInner::GetPropT(Box::new(GetPropTData {
                    use_op: use_op.dupe(),
                    reason: reason_op.dupe(),
                    from_annot: *from_annot,
                    skip_optional: *skip_optional,
                    id: id.dupe(),
                    propref: Box::new(propref),
                    tout: tout.dupe(),
                    hint: hint_unavailable(),
                }))),
            ),
        ),
        ElemAction::WriteElem(
            deref!(WriteElemData {
                tin,
                mode,
                write_ctx,
            }),
        ) => dispatch::set_prop(
            cx,
            env,
            Some(trace),
            obj,
            &SetPropData {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                propref: Box::new(propref),
                mode: *mode,
                write_ctx: *write_ctx,
                tin: tin.dupe(),
                prop_tout: None,
            },
        ),
        ElemAction::CallElem(reason_call, ft) => rec_flow(
            cx,
            env,
            trace,
            (
                obj,
                &UseT::new(UseTInner::MethodT(Box::new(MethodTData {
                    use_op: use_op.dupe(),
                    reason: reason_call.dupe(),
                    prop_reason: reason_op.dupe(),
                    propref: Box::new(propref),
                    method_action: ft.clone(),
                }))),
            ),
        ),
    }
}

pub(super) fn write_computed_obj_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    elem_t: &Type,
    obj_t: &Type,
    tin: &Type,
) -> Result<(), FlowJsException> {
    fn loop_<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        elem_t: &Type,
        reason: &Reason,
        obj_t: &Type,
        tin: &Type,
    ) -> Result<(), FlowJsException> {
        match elem_t.deref() {
            TypeInner::DefT(_, def_t)
                if matches!(def_t.deref(), DefTInner::SingletonStrT { .. }) =>
            {
                let loc = reason.loc().dupe();
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EInternal(Box::new((loc, InternalError::PropRefComputedLiteral))),
                )?;
                Ok(())
            }
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                let any = flow_js_utils::untyped_any_result(elem_t, reason.dupe());
                rec_flow_t(cx, env, trace, unknown_use(), (tin, &any))
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::StrGeneralT(_)) => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                        prop_name: None,
                        prop_loc: reason.loc().dupe(),
                        object: flow_js_utils::type_reference_with_reason_for_error(
                            obj_t,
                            reason_of_t(obj_t).dupe(),
                        ),
                        use_op: use_op.dupe(),
                        suggestion: None,
                    })),
                )?;
                Ok(())
            }
            TypeInner::TemplateLiteralT { .. } => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                        prop_name: None,
                        prop_loc: reason.loc().dupe(),
                        object: flow_js_utils::type_reference_with_reason_for_error(
                            obj_t,
                            reason_of_t(obj_t).dupe(),
                        ),
                        use_op: use_op.dupe(),
                        suggestion: None,
                    })),
                )?;
                Ok(())
            }
            TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                loop_(cx, env, trace, use_op, bound, reason, obj_t, tin)
            }
            TypeInner::NominalT { nominal_type, .. } if let Some(upper) = &nominal_type.upper_t => {
                loop_(cx, env, trace, use_op, upper, reason, obj_t, tin)
            }
            TypeInner::DefT(_, def_t)
                if matches!(def_t.deref(), DefTInner::SingletonNumT { .. }) =>
            {
                let kind = InvalidObjKey::NumberNonFinite;
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EObjectComputedPropertyAssign(Box::new((
                        flow_js_utils::type_reference_with_reason_for_error(elem_t, reason.dupe()),
                        None,
                        kind,
                    ))),
                )?;
                Ok(())
            }
            _ => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EObjectComputedPropertyAssign(Box::new((
                        flow_js_utils::type_reference_with_reason_for_error(elem_t, reason.dupe()),
                        None,
                        flow_typing_errors::intermediate_error_types::InvalidObjKey::Other,
                    ))),
                )?;
                Ok(())
            }
        }
    }
    let ts =
        possible_concrete_types_for_computed_object_keys(cx, env, Some(trace), reason, elem_t)?;
    for t in &ts {
        loop_(cx, env, trace, use_op, t, reason, obj_t, tin)?;
    }
    Ok(())
}

pub(super) fn write_obj_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    mode: &SetMode,
    o: &ObjType,
    propref: &PropRef,
    reason_obj: &Reason,
    reason_op: &Reason,
    tin: &Type,
    prop_tout: &Option<TypeCollector>,
) -> Result<(), FlowJsException> {
    let obj_t = Type::new(TypeInner::DefT(
        reason_obj.dupe(),
        DefT::new(DefTInner::ObjT(Rc::new(o.clone()))),
    ));
    let action = LookupAction::WriteProp(Box::new(WritePropData {
        use_op: use_op.dupe(),
        obj_t: obj_t.dupe(),
        prop_tout: prop_tout.dupe(),
        tin: tin.dupe(),
        write_ctx: WriteCtx::Normal,
        mode: mode.clone(),
    }));
    match flow_js_utils::get_prop_t_kit::get_obj_prop::<FlowJs>(
        cx, env, &trace, use_op, false, true, true, o, propref, reason_op,
    )? {
        Some((p, target_kind)) => perform_lookup_action(
            cx,
            env,
            trace,
            propref,
            &property::property_type(&p),
            Some((&p, o.strictness_kind)),
            target_kind,
            &obj_t,
            reason_op,
            &action,
            None,
        ),
        None => match propref {
            // An object isn't a class instance, so its constructor is the member of that name.
            PropRef::Constructor(reason) => write_obj_prop(
                cx,
                env,
                trace,
                use_op,
                mode,
                o,
                &mk_named_prop(reason.dupe(), false, Name::new("constructor")),
                reason_obj,
                reason_op,
                tin,
                prop_tout,
            ),
            PropRef::Named { reason, name, .. } if *name == Name::new("constructor") => {
                let reason = reason.dupe().replace_desc(None);
                let rest_param = Some(FunRestParam(
                    None,
                    reason.loc().dupe(),
                    empty_t::make(reason.dupe().replace_desc_new(None)),
                ));
                let mut funtype = mk_boundfunctiontype(
                    global_this(reason.dupe()),
                    None,
                    vec![],
                    rest_param,
                    reason.dupe(),
                    flow_common::error_ref::FunctionReferenceKind::Function,
                    None,
                    any_t::untyped(reason.dupe()),
                );
                funtype.literal = true;
                let fn_t = Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::FunT(
                        dummy_static(reason.dupe()),
                        Rc::new(funtype),
                    )),
                ));
                rec_flow_t(cx, env, trace, use_op.dupe(), (tin, &fn_t))?;
                if let Some(t) = prop_tout {
                    t.add(fn_t);
                }
                Ok(())
            }
            PropRef::Named {
                reason: reason_prop,
                name,
                ..
            } => {
                if obj_type::is_exact(&o.flags.obj_kind) {
                    let suggestion =
                        prop_typo_suggestion_for_name(cx, &[o.props_tmap.dupe()], name);
                    flow_js_utils::add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotFoundInLookup(Box::new(EPropNotFoundInLookupData {
                            prop_name: Some(name.dupe()),
                            prop_loc: reason_prop.loc().dupe(),
                            object: flow_js_utils::type_reference_with_reason_for_error(
                                &obj_t,
                                reason_obj.dupe(),
                            ),
                            use_op: use_op.dupe(),
                            suggestion,
                        })),
                    )
                } else {
                    rec_flow(
                        cx,
                        env,
                        trace,
                        (
                            &o.proto_t,
                            &UseT::new(UseTInner::LookupT(Box::new(LookupTData {
                                reason: reason_op.dupe(),
                                lookup_kind: Box::new(LookupKind::Strict(obj_t.dupe())),
                                indexer_fallback: None,
                                try_ts_on_failure: Rc::from([]),
                                propref: Box::new(propref.clone()),
                                lookup_action: Box::new(action),
                                ids: Some([o.props_tmap.dupe()].into_iter().collect()),
                                chain: [ChainLink::of_object(&o.props_tmap)].into_iter().collect(),
                                method_accessible: true,
                                ignore_dicts: false,
                            }))),
                        ),
                    )
                }
            }
            PropRef::Computed {
                reason,
                type_: elem_t,
                ..
            } => write_computed_obj_prop(cx, env, trace, use_op, reason, elem_t, &obj_t, tin),
        },
    }
}
