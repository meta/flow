/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_util::ConstraintNodeId;
pub(super) use flow_typing_type::type_util::constraint_node_id;

use super::helpers::*;
use super::*;

pub(super) fn constraint_node_constraints<'cx>(
    cx: &mut Context<'cx>,
    node: ConstraintNodeId,
) -> (i32, constraint::Constraints<Cx>) {
    cx.find_constraints(node.id())
}

fn constraint_node_root<'cx>(
    cx: &mut Context<'cx>,
    node: ConstraintNodeId,
) -> (ConstraintNodeId, Root<constraint::Constraints<Cx>>) {
    let (root_id, root) = cx.find_root(node.id());
    (ConstraintNodeId::OpenT(root_id), root)
}

fn set_constraint_node_constraints<'cx>(
    cx: &mut Context<'cx>,
    node: ConstraintNodeId,
    constraints: constraint::Constraints<Cx>,
) {
    cx.set_root_constraints(node.id(), constraints);
}

fn set_constraint_node_rank(cx: &mut Context<'_>, node: ConstraintNodeId, rank: i32) {
    cx.set_root_rank(node.id(), rank);
}

fn set_constraint_node_goto(
    cx: &mut Context<'_>,
    node: ConstraintNodeId,
    parent: ConstraintNodeId,
) {
    cx.add_tvar(node.id(), Node::create_goto(parent.id()));
}

fn resolve_constraints<'cx>(
    cx: &mut Context<'cx>,
    constraints: constraint::Constraints<Cx>,
) -> Type {
    match constraints {
        constraint::Constraints::Resolved(t) => t,
        constraint::Constraints::FullyResolved(s) => cx.force_fully_resolved_tvar(&s),
    }
}

pub(super) fn flow_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    node1: ConstraintNodeId,
    node2: ConstraintNodeId,
) -> Result<(), FlowJsException> {
    let (_, constraints1) = constraint_node_constraints(cx, node1);
    let (_, constraints2) = constraint_node_constraints(cx, node2);
    let t2 = resolve_constraints(cx, constraints2);
    let t1 = resolve_constraints(cx, constraints1);
    let t2_use = flow_use_op(env, unknown_use(), UseT::new(UseTInner::UseT(use_op, t2)));
    rec_flow(cx, env, trace, (&t1, &t2_use))
}

pub(super) fn flow_constraint_node_to_use<'cx>(
    cx: &mut Context<'cx>,
    constraints: constraint::Constraints<Cx>,
    u: &UseT<Cx>,
) -> (Type, UseT<Cx>) {
    (resolve_constraints(cx, constraints), u.dupe())
}

pub(super) fn flow_type_to_constraint_node<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    l: &Type,
    node: ConstraintNodeId,
) -> (Type, UseT<Cx>) {
    let (_, constraints) = constraint_node_constraints(cx, node);
    let t = resolve_constraints(cx, constraints);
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
    (node1, root1): (ConstraintNodeId, Root<constraint::Constraints<Cx>>),
    (node2, root2): (ConstraintNodeId, Root<constraint::Constraints<Cx>>),
) -> Result<(), FlowJsException> {
    let root2_constraints = match (&root1.constraints, &root2.constraints) {
        // prefer fully resolved roots to resolved roots
        (constraint::Constraints::FullyResolved(s1), constraint::Constraints::Resolved(_)) => {
            Some(constraint::Constraints::FullyResolved(s1.clone()))
        }
        _ => None,
    };
    let t1 = resolve_constraints(cx, root1.constraints);
    let t2 = resolve_constraints(cx, root2.constraints);
    unify_resolved_constraint_nodes(
        cx,
        env,
        trace,
        use_op,
        (node1, node2),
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
    (node1, node2): (ConstraintNodeId, ConstraintNodeId),
    root2_constraints: Option<constraint::Constraints<Cx>>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    if env.speculation_id().is_none() {
        if let Some(constraints) = root2_constraints {
            set_constraint_node_constraints(cx, node2, constraints);
        }
        set_constraint_node_goto(cx, node1, node2);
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
    let (node1, _) = constraint_node_root(cx, node1);
    let (node2, _) = constraint_node_root(cx, node2);
    if node1 == node2 {
        return Ok(());
    }
    if let Some(constraints) = root2_constraints {
        set_constraint_node_constraints(cx, node2, constraints);
    }
    set_constraint_node_goto(cx, node1, node2);
    Ok(())
}

/// Unify two constraint nodes. This involves finding their roots, and making one
/// point to the other. Ranks are used to keep chains short.
pub(super) fn merge_constraint_nodes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    node1: ConstraintNodeId,
    node2: ConstraintNodeId,
) -> Result<(), FlowJsException> {
    let (node1, root1) = constraint_node_root(cx, node1);
    let (node2, root2) = constraint_node_root(cx, node2);
    if node1 == node2 {
        return Ok(());
    }

    match (root1.rank, root2.rank) {
        (rank1, rank2) if rank1 < rank2 => {
            goto(cx, env, trace, use_op, (node1, root1), (node2, root2))
        }
        (rank1, rank2) if rank2 < rank1 => goto(
            cx,
            env,
            trace,
            unify_flip(use_op),
            (node2, root2),
            (node1, root1),
        ),
        _ => {
            set_constraint_node_rank(cx, node2, root1.rank + 1);
            goto(cx, env, trace, use_op, (node1, root1), (node2, root2))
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
    node: ConstraintNodeId,
    t: &Type,
) -> Result<(), FlowJsException> {
    let (_, root) = constraint_node_root(cx, node);
    let t_ = resolve_constraints(cx, root.constraints);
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
