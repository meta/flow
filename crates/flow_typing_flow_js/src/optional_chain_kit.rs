/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::cell::Cell;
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
use flow_typing_type::type_::NullSource;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::VoidSource;
use flow_typing_type::type_::null;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::void;
use flow_typing_type::type_util;

use crate::default_resolve;
use crate::flow_js;
use crate::flow_js::FlowJs;
use crate::intersection_kit::disjoint;
use crate::speculation_kit;

/// Effects of a single optional chain site. A later alternative can still fail a trial, so
/// neither its contribution to the result nor its usefulness is published during speculation.
#[derive(Default)]
struct ShortCircuit {
    useful: Option<bool>,
    voided: Vec<Type>,
}

impl ShortCircuit {
    fn mark(&mut self, useful: bool) {
        self.useful = Some(self.useful.unwrap_or(false) || useful);
    }
}

fn run_on_concretized<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    l: &Type,
    intersection: Option<&Type>,
    reason: &flow_common::reason::Reason,
    lhs_reason: &flow_common::reason::Reason,
    upper: &ChainUpper<Cx>,
    out: &mut ShortCircuit,
) -> Result<(), FlowJsException> {
    // A member can witness a lookup or call, but only the whole receiver can rule out
    // a short-circuit. A deferred conditional can overlap null without accepting it.
    let possible = |cx: &mut Context<'cx>, value: &Type| match intersection {
        Some(receiver) => disjoint::intersection_types_disjoint(
            cx,
            env,
            trace.unwrap_or_else(DepthTrace::dummy_trace),
            value,
            receiver,
        )
        .map(|disjoint| !disjoint),
        None => Ok(true),
    };
    if let TypeInner::DefT(r, def_t) = l.deref() {
        let short_circuit = match def_t.deref() {
            DefTInner::VoidT(_) => Some(l.dupe()),
            DefTInner::TsVoidT => Some(void::why(r.dupe())),
            DefTInner::NullT(source) => Some(void::make_with_source(
                r.dupe(),
                match source {
                    NullSource::Maybe => VoidSource::Maybe,
                    NullSource::Normal => VoidSource::VoidedNull,
                },
            )),
            _ => None,
        };
        if let Some(voided) = short_circuit {
            if possible(cx, l)? {
                if let ChainUpper::Call(call) = upper {
                    callee_recorder::add_call_callee(
                        env,
                        callee_recorder::Kind::Tast,
                        l.dupe(),
                        call,
                    );
                }
                out.mark(true);
                out.voided.push(voided);
            }
            return Ok(());
        }
    }
    match l.deref() {
        TypeInner::IntersectionT(_, rep) if !matches!(upper, ChainUpper::TestProp(_)) => {
            let adjusted;
            let upper = match upper {
                ChainUpper::GetProp(data) if data.id.is_some() => {
                    adjusted = ChainUpper::GetProp(Box::new(GetPropTData {
                        id: None,
                        ..data.as_ref().clone()
                    }));
                    &adjusted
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
                    adjusted = ChainUpper::Method(Box::new(flow_js::with_intersection_this(
                        &receiver, data,
                    )));
                    &adjusted
                }
                _ => upper,
            };
            // We only call CalleeRecorder here for sig-help information. As far as
            // the typed AST is concerned when dealing with intersections we record
            // the specific branch that was selected. Therefore, we do not record
            // intersections when they are called. The only time when an
            // intersection is allowed is when we have exhausted the branches of a
            // speculation job (this is a Flow error) and fall back to the
            // intersection as the type for the callee node. (This happens in
            // Default_resolver.)
            if let ChainUpper::Call(call) = upper {
                callee_recorder::add_call_callee(
                    env,
                    callee_recorder::Kind::SigHelp,
                    l.dupe(),
                    call,
                );
            }
            let winner = Cell::new(None);
            let cases = rep
                .members_iter()
                .map(|t| {
                    let winner = &winner;
                    let receiver = intersection.unwrap_or(l);
                    Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        let mut branch = ShortCircuit::default();
                        let ts = FlowJs::possible_concrete_types_for_optional_chain_with_env(
                            cx, env, trace, lhs_reason, t,
                        )?;
                        for t in &ts {
                            run_on_concretized(
                                cx,
                                env,
                                trace,
                                t,
                                Some(receiver),
                                reason,
                                lhs_reason,
                                upper,
                                &mut branch,
                            )?;
                        }
                        winner.set(Some(branch));
                        Ok(())
                    })
                        as Box<
                            dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException>
                                + '_,
                        >
                })
                .collect();
            let specialized_callee = match upper {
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
                Some(Box::new(|_, env| {
                    default_resolve::default_resolve_chain_upper(
                        env,
                        lhs_reason.loc().dupe(),
                        upper,
                    )
                })),
                lhs_reason.loc().dupe(),
                cases,
            )?;
            if let Some(branch) = winner.take() {
                if let Some(useful) = branch.useful {
                    out.mark(useful);
                }
                out.voided.extend(branch.voided);
            }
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
    out.mark(
        useful
            && (intersection.is_none()
                || possible(cx, &null::why(reason.dupe()))?
                || possible(cx, &void::why(reason.dupe()))?),
    );
    FlowJs::flow_chain_upper_with_env(cx, env, l, upper)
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
    let mut out = ShortCircuit::default();
    for t in &concrete_types {
        run_on_concretized(cx, env, trace, t, None, reason, lhs_reason, upper, &mut out)?;
    }
    if let Some(useful) = out.useful {
        cx.mark_optional_chain(reason.loc().dupe(), lhs_expression.dupe(), useful);
    }
    if let Some(collector) = voided_out_collector {
        for t in out.voided {
            collector.add(t);
        }
    }
    Ok(())
}
