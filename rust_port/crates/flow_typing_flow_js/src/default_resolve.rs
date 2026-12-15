/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_typing_context::Cx;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::callee_recorder;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::CallAction;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::ChainMData;
use flow_typing_type::type_::ChainUpper;
use flow_typing_type::type_::Cont;
use flow_typing_type::type_::ElemAction;
use flow_typing_type::type_::LookupAction;
use flow_typing_type::type_::LookupActionMatchPropData;
use flow_typing_type::type_::LookupTData;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::PrivateMemberAction;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::ReadPropData;
use flow_typing_type::type_::SetPropData;
use flow_typing_type::type_::SpecializeTData;
use flow_typing_type::type_::SpecializedCallee;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::UseT;
use flow_typing_type::type_::UseTInner;
use flow_typing_type::type_::WritePropData;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::react;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::unknown_use;

/// Records `resolve_callee`, or `any`, as the callee of a call whose outputs are resolved to `any`.
fn resolve_specialized_callee(
    env: &FlowJsEnv,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    any: &Type,
    specialized_callee: &Option<SpecializedCallee>,
) {
    let resolve_callee_t = match resolve_callee {
        None => any.dupe(),
        Some((r, ts)) if ts.is_empty() => flow_typing_type::type_::mixed_t::make(r.dupe()),
        Some((_, ts)) if ts.len() == 1 => ts[0].dupe(),
        Some((r, ts)) => {
            let mut iter = ts.iter();
            let t1 = iter.next().unwrap().dupe();
            let t2 = iter.next().unwrap().dupe();
            let rest: Rc<[Type]> = iter.duped().collect();
            Type::new(TypeInner::IntersectionT(
                r.dupe(),
                inter_rep::make(t1, t2, rest),
            ))
        }
    };
    callee_recorder::add_callee(
        env,
        callee_recorder::Kind::All,
        resolve_callee_t,
        specialized_callee.as_ref(),
    );
}

fn resolve_method_action(
    env: &FlowJsEnv,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    any: &Type,
    action: &MethodAction<Cx>,
) {
    match action {
        MethodAction::ChainM(
            deref!(ChainMData {
                exp_reason: _,
                lhs_reason: _,
                lhs_expression: _,
                methodcalltype,
                voided_out_collector: _,
                return_hint: _,
                specialized_callee,
            }),
        ) => {
            methodcalltype.meth_tout.add(any.dupe());
            resolve_specialized_callee(env, resolve_callee, any, specialized_callee);
        }
        MethodAction::CallM(
            deref!(CallMData {
                methodcalltype,
                return_hint: _,
                specialized_callee,
            }),
        ) => {
            methodcalltype.meth_tout.add(any.dupe());
            resolve_specialized_callee(env, resolve_callee, any, specialized_callee);
        }
        MethodAction::NoMethodAction(tout) => tout.add(any.dupe()),
    }
}

/// Resolves the outputs of the element access `action` to `any`, recording `resolve_callee` as
/// the callee of a call, as `default_resolve_touts` does.
pub fn default_resolve_elem_action(
    env: &FlowJsEnv,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    loc: ALoc,
    action: &ElemAction<Cx>,
) {
    let any = any_t::at(AnySource::AnyError(None), loc);
    match action {
        ElemAction::ReadElem(deref!(ReadElemData { tout, .. })) => tout.add(any),
        ElemAction::WriteElem(_) => {}
        ElemAction::CallElem(_, action) => resolve_method_action(env, resolve_callee, &any, action),
    }
}

/// Resolves the outputs of the private member access `action` to `any`, recording
/// `resolve_callee` as the callee of a method call, as `default_resolve_touts` does.
pub fn default_resolve_private_member_action(
    env: &FlowJsEnv,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    loc: ALoc,
    action: &PrivateMemberAction<Cx>,
) {
    let any = any_t::at(AnySource::AnyError(None), loc);
    match action {
        PrivateMemberAction::Get(tout) => tout.add(any),
        PrivateMemberAction::Set { tout, .. } => {
            if let Some(tout) = tout {
                tout.add(any);
            }
        }
        PrivateMemberAction::Method { method_action, .. } => {
            resolve_method_action(env, resolve_callee, &any, method_action)
        }
    }
}

/// Resolves the outputs of `upper`, what the object of an operation that can be part of an
/// optional chain flows into, to `any`, flowing with `flow`, as `default_resolve_touts` does.
pub fn default_resolve_chain_upper<C>(
    cx: &mut C,
    flow: &dyn Fn(&mut C, &Type, &UseT<Cx>) -> Result<(), FlowJsException>,
    env: &FlowJsEnv,
    loc: ALoc,
    upper: &ChainUpper<Cx>,
) -> Result<(), FlowJsException> {
    match upper {
        ChainUpper::Use(u) => default_resolve_touts(cx, flow, None, env, loc, u),
        ChainUpper::Call(call) => {
            default_resolve_call(env, None, loc, call);
            Ok(())
        }
        ChainUpper::Elem { action, .. } => {
            default_resolve_elem_action(env, None, loc, action);
            Ok(())
        }
        ChainUpper::PrivateMember(access) => {
            default_resolve_private_member_action(env, None, loc, &access.action);
            Ok(())
        }
        ChainUpper::TestProp(data) => {
            data.tout.add(any_t::at(AnySource::AnyError(None), loc));
            Ok(())
        }
        ChainUpper::SetProp(data) => {
            default_resolve_set_prop(loc, data);
            Ok(())
        }
    }
}

/// Resolves the output of the property write `data` to `any`, as `default_resolve_touts` does.
pub fn default_resolve_set_prop(loc: ALoc, data: &SetPropData) {
    if let Some(prop_tout) = &data.prop_tout {
        prop_tout.add(any_t::at(AnySource::AnyError(None), loc));
    }
}

/// Resolves the outputs of the call `call` to `any`, recording `resolve_callee` as its callee, as
/// `default_resolve_touts` does.
pub fn default_resolve_call(
    env: &FlowJsEnv,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    loc: ALoc,
    call: &CallTData<Cx>,
) {
    let any = any_t::at(AnySource::AnyError(None), loc);
    match call.call_action.as_ref() {
        CallAction::Funcalltype(funcalltype) => {
            funcalltype.call_tout.add(any.dupe());
            resolve_specialized_callee(
                env,
                resolve_callee,
                &any,
                &funcalltype.call_specialized_callee,
            );
        }
        CallAction::ConcretizeCallee(tout) => tout.add(any),
    }
}

/// Resolves the outputs of `u` to `any`, flowing with `flow`, which runs with `cx`.
pub fn default_resolve_touts<C>(
    cx: &mut C,
    flow: &dyn Fn(&mut C, &Type, &UseT<Cx>) -> Result<(), FlowJsException>,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    env: &FlowJsEnv,
    loc: ALoc,
    u: &UseT<Cx>,
) -> Result<(), FlowJsException> {
    let any = any_t::at(AnySource::AnyError(None), loc.dupe());
    let map_opt = |tout: &Option<TypeCollector>| -> Result<(), FlowJsException> {
        if let Some(tout) = tout {
            tout.add(any.dupe());
        }
        Ok(())
    };
    let resolve_lookup_action = |_cx: &mut C,
                                 action: &LookupAction|
     -> Result<(), FlowJsException> {
        match action {
            LookupAction::ReadProp(deref!(ReadPropData { tout, .. })) => {
                tout.add(any.dupe());
                Ok(())
            }
            LookupAction::WriteProp(deref!(WritePropData { prop_tout, .. })) => map_opt(prop_tout),
            LookupAction::LookupPropsForSubtyping(..)
            | LookupAction::SuperProp(..)
            | LookupAction::MatchProp(deref!(LookupActionMatchPropData { .. })) => Ok(()),
        }
    };
    match u.deref() {
        UseTInner::UseT(..) => Ok(()),
        UseTInner::MethodT(
            deref!(MethodTData {
                method_action: action,
                ..
            }),
        ) => {
            resolve_method_action(env, resolve_callee, &any, action);
            Ok(())
        }
        UseTInner::GetPropT(data) => {
            data.tout.add(any.dupe());
            Ok(())
        }
        UseTInner::SpecializeT(deref!(SpecializeTData { mode, .. })) => match mode.upper() {
            Some(Cont::Upper(upper)) => flow(cx, &any, upper),
            Some(Cont::Collect(collector)) => {
                collector.add(any.dupe());
                Ok(())
            }
            Some(Cont::Lower(..)) | None => Ok(()),
        },
        UseTInner::ConcretizeTypeAppsT(..) => Ok(()),
        UseTInner::LookupT(deref!(LookupTData { lookup_action, .. })) => {
            resolve_lookup_action(cx, lookup_action)
        }
        UseTInner::ObjKitT(_, _, _, _, tout) => {
            tout.add(any.dupe());
            Ok(())
        }
        UseTInner::ConcretizeT(..) => Ok(()),
    }
}

/// Resolves the outputs of the React tool `tool` to `any`, flowing with `flow`, as
/// `default_resolve_touts` does for a use.
pub fn default_resolve_react_tool<C>(
    cx: &mut C,
    flow: &dyn Fn(&mut C, &Type, &UseT<Cx>) -> Result<(), FlowJsException>,
    loc: ALoc,
    tool: &react::Tool<Cx>,
) -> Result<(), FlowJsException> {
    let any = any_t::at(AnySource::AnyError(None), loc);
    match tool {
        react::Tool::CreateElement(deref!(react::CreateElementData { tout, .. }))
        | react::Tool::GetConfig { tout } => {
            tout.add(any);
            Ok(())
        }
        react::Tool::ConfigCheck { props } => flow(
            cx,
            &any,
            &UseT::new(UseTInner::UseT(unknown_use(), props.dupe())),
        ),
    }
}

/// Resolves the outputs of the continuation `cont` to `any`, as `default_resolve_touts` does for
/// a use.
pub fn default_resolve_cont<C>(
    cx: &mut C,
    flow: &dyn Fn(&mut C, &Type, &UseT<Cx>) -> Result<(), FlowJsException>,
    resolve_callee: Option<&(Reason, Vec<Type>)>,
    env: &FlowJsEnv,
    loc: ALoc,
    cont: &Cont<Cx>,
) -> Result<(), FlowJsException> {
    match cont {
        Cont::Upper(use_) => default_resolve_touts(cx, flow, resolve_callee, env, loc, use_),
        Cont::Lower(..) => Ok(()),
        Cont::Collect(collector) => {
            collector.add(any_t::at(AnySource::AnyError(None), loc));
            Ok(())
        }
    }
}
