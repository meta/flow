/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_errors::intermediate_error_types::ExpressionReferenceData;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::callee_recorder;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ChainUpper;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::GetPropTData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util;

use crate::default_resolve;
use crate::flow_js;
use crate::flow_js::FlowJs;
use crate::speculation_kit;

fn run_on_concretized<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    l: &Type,
    reason: &flow_common::reason::Reason,
    lhs_reason: &flow_common::reason::Reason,
    lhs_expression: &ExpressionReferenceData<flow_aloc::ALoc>,
    upper: &ChainUpper<Cx>,
    voided_out_collector: &Option<TypeCollector>,
) -> Result<(), FlowJsException> {
    let add_call_callee = |kind, l: &Type| {
        if let ChainUpper::Call(call) = upper {
            callee_recorder::add_call_callee(env, kind, l.dupe(), call);
        }
    };
    match l.deref() {
        TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::VoidT(_)) => {
            add_call_callee(callee_recorder::Kind::Tast, l);
            cx.mark_optional_chain(reason.loc().dupe(), lhs_expression.dupe(), true);
            if let Some(c) = voided_out_collector {
                c.add(l.dupe());
            }
            return Ok(());
        }
        TypeInner::DefT(r, def_t) if matches!(def_t.deref(), DefTInner::TsVoidT) => {
            add_call_callee(callee_recorder::Kind::Tast, l);
            cx.mark_optional_chain(reason.loc().dupe(), lhs_expression.dupe(), true);
            if let Some(c) = voided_out_collector {
                c.add(flow_typing_type::type_::void::why(r.dupe()));
            }
            return Ok(());
        }
        TypeInner::DefT(r, def_t) if let DefTInner::NullT(source) = def_t.deref() => {
            add_call_callee(callee_recorder::Kind::Tast, l);
            let void = match source {
                flow_typing_type::type_::NullSource::Maybe => {
                    flow_typing_type::type_::void::make_with_source(
                        r.dupe(),
                        flow_typing_type::type_::VoidSource::Maybe,
                    )
                }
                flow_typing_type::type_::NullSource::Normal => {
                    flow_typing_type::type_::void::make_with_source(
                        r.dupe(),
                        flow_typing_type::type_::VoidSource::VoidedNull,
                    )
                }
            };
            cx.mark_optional_chain(reason.loc().dupe(), lhs_expression.dupe(), true);
            if let Some(c) = voided_out_collector {
                c.add(void);
            }
            return Ok(());
        }
        TypeInner::IntersectionT(_, rep) if !matches!(upper, ChainUpper::TestProp(_)) => {
            let upper = match upper {
                ChainUpper::GetProp(data) if data.id.is_some() => {
                    ChainUpper::GetProp(Box::new(GetPropTData {
                        id: None,
                        ..data.as_ref().clone()
                    }))
                }
                ChainUpper::Method(data) => {
                    // An optional call takes the receiver without null and void as `this`, as
                    // tsc takes the non-nullable type of the receiver (`getThisArgumentType`):
                    // here the intersection of its members without null and void.
                    let rep = rep.ident_map(|member| {
                        flow_cache::eval::id(
                            cx,
                            member.dupe(),
                            TypeDestructorT::new(TypeDestructorTInner(
                                unknown_use(),
                                reason.dupe(),
                                Rc::new(Destructor::NonMaybeType),
                            )),
                        )
                    });
                    let receiver = Type::new(TypeInner::IntersectionT(
                        type_util::reason_of_t(l).dupe(),
                        rep,
                    ));
                    ChainUpper::Method(Box::new(flow_js::with_intersection_this(&receiver, data)))
                }
                ChainUpper::GetProp(_)
                | ChainUpper::Call(_)
                | ChainUpper::Elem { .. }
                | ChainUpper::PrivateMember(_)
                | ChainUpper::TestProp(_)
                | ChainUpper::SetProp(_) => upper.clone(),
            };
            // We only call CalleeRecorder here for sig-help information. As far as
            // the typed AST is concerned when dealing with intersections we record
            // the specific branch that was selected. Therefore, we do not record
            // intersections when they are called. The only time when an
            // intersection is allowed is when we have exhausted the branches of a
            // speculation job (this is a Flow error) and fall back to the
            // intersection as the type for the callee node. (This happens in
            // Default_resolver.)
            if let ChainUpper::Call(call) = &upper {
                callee_recorder::add_call_callee(
                    env,
                    callee_recorder::Kind::SigHelp,
                    l.dupe(),
                    call,
                );
            }
            let lhs_loc = lhs_reason.loc().dupe();
            let upper_for_default = upper.clone();
            let default_resolve_fn: Box<
                dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>,
            > = {
                let lhs_loc_clone = lhs_loc.dupe();
                let upper_clone = upper_for_default.clone();
                Box::new(move |_, env: &FlowJsEnv| {
                    default_resolve::default_resolve_chain_upper(env, lhs_loc_clone, &upper_clone)
                })
            };
            let cases: Vec<
                Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>>,
            > = rep
                .members_iter()
                .map(|t| {
                    let t = t.dupe();
                    let reason = reason.dupe();
                    let lhs_reason = lhs_reason.dupe();
                    let lhs_expression = lhs_expression.dupe();
                    let upper = upper.clone();
                    let voided_out_collector_clone = voided_out_collector.clone();
                    let f: Box<
                        dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>,
                    > = Box::new(move |cx, env: &FlowJsEnv| {
                        run_with_env(
                            cx,
                            env,
                            trace,
                            &t,
                            &reason,
                            &lhs_reason,
                            &lhs_expression,
                            &upper,
                            &voided_out_collector_clone,
                        )
                    });
                    f
                })
                .collect();
            let specialized_callee = match &upper {
                ChainUpper::Call(call) => speculation_kit::specialized_callee_of_call(call),
                ChainUpper::Method(data) => speculation_kit::specialized_callee_of_method(data),
                ChainUpper::GetProp(_)
                | ChainUpper::Elem { .. }
                | ChainUpper::PrivateMember(_)
                | ChainUpper::TestProp(_)
                | ChainUpper::SetProp(_) => None,
            };
            speculation_kit::try_custom(
                cx,
                env,
                None,
                specialized_callee.map(std::slice::from_ref),
                Some(default_resolve_fn),
                lhs_loc,
                cases,
            )?;
            return Ok(());
        }
        _ => {}
    }
    let useful = match l.deref() {
        TypeInner::AnyT(_, AnySource::AnyError(_)) => false,
        TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::MixedT(_, _)) => true,
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
        _ => false,
    };
    cx.mark_optional_chain(reason.loc().dupe(), lhs_expression.dupe(), useful);
    FlowJs::flow_chain_upper_with_env(cx, env, l, upper)?;
    Ok(())
}

pub fn run<'cx>(
    cx: &mut Context<'cx>,
    lhs: &Type,
    reason: &flow_common::reason::Reason,
    lhs_reason: &flow_common::reason::Reason,
    lhs_expression: &ExpressionReferenceData<flow_aloc::ALoc>,
    upper: &ChainUpper<Cx>,
    voided_out_collector: &Option<TypeCollector>,
) -> Result<(), FlowJsException> {
    run_with_env(
        cx,
        &FlowJsEnv::entry(),
        None,
        lhs,
        reason,
        lhs_reason,
        lhs_expression,
        upper,
        voided_out_collector,
    )
}

/// `trace` is that of the flow the optional chain runs in, if any.
pub(super) fn run_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    lhs: &Type,
    reason: &flow_common::reason::Reason,
    lhs_reason: &flow_common::reason::Reason,
    lhs_expression: &ExpressionReferenceData<flow_aloc::ALoc>,
    upper: &ChainUpper<Cx>,
    voided_out_collector: &Option<TypeCollector>,
) -> Result<(), FlowJsException> {
    let concrete_types = FlowJs::possible_concrete_types_for_optional_chain_with_env(
        cx, env, trace, lhs_reason, lhs,
    )?;
    for t in &concrete_types {
        run_on_concretized(
            cx,
            env,
            trace,
            t,
            reason,
            lhs_reason,
            lhs_expression,
            upper,
            voided_out_collector,
        )?;
    }
    Ok(())
}
