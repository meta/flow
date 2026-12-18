/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! NOTE The unsafe functions below may throw SpeculationSingletonError exception
use std::rc::Rc;

use dupe::Dupe;
use flow_common::reason::Reason;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js::tvar_resolver;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::SpecializedCallee;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::unknown_use;

pub fn try_custom<'cx, 'a>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: Option<flow_typing_type::type_::UseOp>,
    specialized_callees: Option<&'a [SpecializedCallee]>,
    default_resolve: Option<
        Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + 'a>,
    >,
    no_match_error_loc: flow_aloc::ALoc,
    cases: Vec<Box<dyn FnOnce(&mut Context<'cx>, &FlowJsEnv) -> Result<(), FlowJsException> + 'a>>,
) -> Result<(), FlowJsException> {
    flow_typing_flow_js::speculation_kit::try_custom(
        cx,
        env,
        use_op,
        specialized_callees,
        default_resolve,
        no_match_error_loc,
        cases,
    )
}

pub fn flow_t_unsafe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (l, u): (Type, Type),
) -> Result<(), FlowJsException> {
    flow_typing_flow_js::speculation_kit::try_singleton_throw_on_failure(
        cx,
        env,
        DepthTrace::dummy_trace(),
        l,
        unknown_use(),
        u,
    )
}

fn is_flow_successful_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: Type,
    u: Rc<ConcretizeTData>,
) -> Result<bool, FlowJsException> {
    match flow_typing_flow_js::speculation_kit::try_singleton_custom_throw_on_failure(
        cx,
        env,
        Box::new(move |cx: &mut Context<'cx>, env: &FlowJsEnv| {
            FlowJs::rec_flow_with_env(cx, env, DepthTrace::dummy_trace(), &t, &u)
        }),
    ) {
        Ok(()) => Ok(true),
        Err(FlowJsException::SpeculationSingletonError) => Ok(false),
        Err(other) => Err(other),
    }
}

pub fn is_subtyping_successful<'cx>(
    cx: &mut Context<'cx>,
    l: Type,
    u: Type,
) -> Result<bool, FlowJsException> {
    is_subtyping_successful_with_env(cx, &FlowJsEnv::entry(), l, u)
}

fn is_subtyping_successful_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    l: Type,
    u: Type,
) -> Result<bool, FlowJsException> {
    match flow_t_unsafe(cx, env, (l, u)) {
        Ok(()) => Ok(true),
        Err(FlowJsException::SpeculationSingletonError) => Ok(false),
        Err(other) => Err(other),
    }
}

pub fn resolved_lower_flow_unsafe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    r: &Reason,
    (l, u): (&Type, &Rc<ConcretizeTData>),
) -> Result<(), FlowJsException> {
    let concrete_types =
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, r, l)?;
    match concrete_types.as_slice() {
        [] => Ok(()),
        [l] => Ok(flow_typing_flow_js::flow_js::flow_with_env(
            cx,
            env,
            (l, u),
        )?),
        [l0, ls @ ..] => {
            let mut successful = is_flow_successful_with_env(cx, env, l0.dupe(), u.dupe())?;
            for l in ls {
                let r = is_flow_successful_with_env(cx, env, l.dupe(), u.dupe())?;
                successful = successful || r;
            }
            if !successful {
                Err(FlowJsException::SpeculationSingletonError)
            } else {
                Ok(())
            }
        }
    }
}

/// As `resolved_lower_flow_unsafe`, for an operation `f` on a possible concrete type of `l` that
/// is not a flow. `f` runs as that flow would: with no trace on the only possible type, and with
/// a fresh one in the speculation over several, so that the recursion limit aborts it.
pub fn resolved_lower_unsafe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    r: &Reason,
    l: &Type,
    f: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        Option<DepthTrace>,
        &Type,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    let concrete_types =
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, r, l)?;
    concrete_lowers_unsafe(cx, env, &concrete_types, f)
}

/// As `resolved_lower_unsafe`, for `ls`, the possible concrete types of a lower bound.
pub fn concrete_lowers_unsafe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    ls: &[Type],
    f: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        Option<DepthTrace>,
        &Type,
    ) -> Result<(), FlowJsException>,
) -> Result<(), FlowJsException> {
    match ls {
        [] => Ok(()),
        [l] => f(cx, env, None, l),
        ls => {
            let mut successful = false;
            for l in ls {
                let r = match flow_typing_flow_js::speculation_kit::try_singleton_custom_throw_on_failure(
                    cx,
                    env,
                    Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                        f(cx, env, Some(DepthTrace::dummy_trace()), l)
                    }),
                ) {
                    Ok(()) => true,
                    Err(FlowJsException::SpeculationSingletonError) => false,
                    Err(other) => return Err(other),
                };
                successful = successful || r;
            }
            if !successful {
                Err(FlowJsException::SpeculationSingletonError)
            } else {
                Ok(())
            }
        }
    }
}

pub fn get_method_type_unsafe<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
    reason: Reason,
    propref: PropRef,
) -> Result<Type, FlowJsException> {
    let collector = TypeCollector::create();
    let data = MethodTData {
        use_op: unknown_use(),
        reason: reason.dupe(),
        prop_reason: reason.dupe(),
        propref: Box::new(propref),
        method_action: Box::new(MethodAction::NoMethodAction(collector.dupe())),
    };
    resolved_lower_unsafe(cx, env, &reason, t, &|cx, env, trace, l| {
        FlowJs::method_with_env(cx, env, trace, l, &data)
    })?;
    Ok(collector
        .union_opt(reason.dupe())
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(&reason)))
}

pub fn get_method_type_opt<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
    reason: Reason,
    propref: PropRef,
) -> Result<Option<Type>, FlowJsException> {
    match get_method_type_unsafe(cx, env, t, reason, propref) {
        Err(FlowJsException::SpeculationSingletonError) => Ok(None),
        Ok(t) => Ok(Some(t)),
        Err(e) => Err(e),
    }
}
