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

/// Chain a root to another root. The roots are resolved, and effectively act like the
/// corresponding concrete types.
pub(super) fn goto<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (id1, root1): (i32, Root<constraint::Constraints<Cx>>),
    (id2, root2): (i32, Root<constraint::Constraints<Cx>>),
) -> Result<(), FlowJsException> {
    let root2_constraints = match (&root1.constraints, &root2.constraints) {
        // prefer fully resolved roots to resolved roots
        (constraint::Constraints::FullyResolved(s1), constraint::Constraints::Resolved(_)) => {
            Some(constraint::Constraints::FullyResolved(s1.clone()))
        }
        _ => None,
    };
    let t1 = cx.resolve_constraints(&root1.constraints);
    let t2 = cx.resolve_constraints(&root2.constraints);
    unify_resolved_constraint_nodes(
        cx,
        env,
        trace,
        use_op,
        (id1, id2),
        root2_constraints,
        &t1,
        &t2,
    )
}

/// Unify the types of two resolved constraint nodes and point the first to the second, whose
/// constraints become `root2_constraints` if given. The node is replaced first, in case
/// `rec_unify` recurses back to these tvars. In speculation, a trial that fails must leave the
/// nodes as it found them, so they are linked only once their types unify.
fn unify_resolved_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    (id1, id2): (i32, i32),
    root2_constraints: Option<constraint::Constraints<Cx>>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    if env.speculation_id().is_none() {
        if let Some(constraints) = root2_constraints {
            cx.set_root_constraints(id2, constraints);
        }
        cx.add_tvar(id1, Node::create_goto(id2));
        return rec_unify(
            cx,
            env,
            trace,
            use_op,
            UnifyCause::Uncategorized,
            None,
            t1,
            t2,
        );
    }
    rec_unify(
        cx,
        env,
        trace,
        use_op,
        UnifyCause::Uncategorized,
        None,
        t1,
        t2,
    )?;
    let (id1, _) = cx.find_root(id1);
    let (id2, _) = cx.find_root(id2);
    if id1 == id2 {
        return Ok(());
    }
    if let Some(constraints) = root2_constraints {
        cx.set_root_constraints(id2, constraints);
    }
    cx.add_tvar(id1, Node::create_goto(id2));
    Ok(())
}

/// Unify two constraint nodes. This involves finding their roots, and making one
/// point to the other. Ranks are used to keep chains short.
pub(super) fn merge_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    id1: i32,
    id2: i32,
) -> Result<(), FlowJsException> {
    let (id1, root1) = cx.find_root(id1);
    let (id2, root2) = cx.find_root(id2);
    if id1 == id2 {
        return Ok(());
    }

    match (root1.rank, root2.rank) {
        (rank1, rank2) if rank1 < rank2 => goto(cx, env, trace, use_op, (id1, root1), (id2, root2)),
        (rank1, rank2) if rank2 < rank1 => goto(
            cx,
            env,
            trace,
            unify_flip(use_op),
            (id2, root2),
            (id1, root1),
        ),
        _ => {
            cx.set_root_rank(id2, root1.rank + 1);
            goto(cx, env, trace, use_op, (id1, root1), (id2, root2))
        }
    }
}

/// Resolve a constraint node to a type. This involves finding its root,
/// and resolving to that type.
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
