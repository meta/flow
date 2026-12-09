/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_typing_flow_js_env::FlowJsEnv;

use super::helpers::*;
use super::*;

pub(super) fn flow_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    id1: i32,
    id2: i32,
) -> Result<(), FlowJsException> {
    let (_, constraints1) = cx.find_constraints(id1);
    let (_, constraints2) = cx.find_constraints(id2);
    let t2 = cx.resolve_constraints(&constraints2);
    let t1 = cx.resolve_constraints(&constraints1);
    let t2_use = flow_use_op(env, unknown_use(), UseT::new(UseTInner::UseT(use_op, t2)));
    rec_flow(cx, env, trace, (&t1, &t2_use))
}

pub(super) fn flow_constraint_node_to_use<'cx>(
    cx: &mut Context<'cx>,
    constraints: constraint::Constraints<Cx>,
    u: &UseT<Cx>,
) -> (Type, UseT<Cx>) {
    (cx.resolve_constraints(&constraints), u.dupe())
}

pub(super) fn flow_type_to_constraint_node<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    l: &Type,
    id: i32,
) -> (Type, UseT<Cx>) {
    let t = cx.resolve_tvar(id);
    (l.dupe(), UseT::new(UseTInner::UseT(use_op, t)))
}

// unification

pub(super) fn unify_flip(use_op: UseOp) -> UseOp {
    UseOp::frame(VirtualFrameUseOp::UnifyFlip, use_op)
}

pub(super) fn merge_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    id1: i32,
    id2: i32,
) -> Result<(), FlowJsException> {
    if id1 == id2 {
        return Ok(());
    }
    let t1 = cx.resolve_tvar(id1);
    let t2 = cx.resolve_tvar(id2);
    rec_unify(
        cx,
        env,
        trace,
        use_op,
        UnifyCause::Uncategorized,
        None,
        &t1,
        &t2,
    )
}

pub(super) fn resolve_constraint_node<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    id: i32,
    t: &Type,
) -> Result<(), FlowJsException> {
    let t_ = cx.resolve_tvar(id);
    rec_unify(
        cx,
        env,
        trace,
        use_op,
        UnifyCause::Uncategorized,
        None,
        &t_,
        t,
    )
}
