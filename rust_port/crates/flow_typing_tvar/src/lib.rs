/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_common::reason::Reason;
use flow_common::reason::mk_id;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_type::type_::Tvar;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::constraint;
use flow_typing_type::type_::constraint::forcing_state::ForcingState;
use flow_utils_union_find::Node;

fn mk_fully_resolved_helper<'cx>(cx: &mut Context<'cx>, state: ForcingState<Cx>) -> i32 {
    let id = mk_id() as i32;
    let node = Node::create_root(constraint::Constraints::FullyResolved(state));
    cx.graph_mut().insert_fresh(id, node);
    id
}

pub fn mk_fully_resolved_lazy<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    force_post_component: bool,
    f: impl for<'a> FnOnce(
        &mut Context<'a>,
    ) -> Result<Type, flow_utils_concurrency::job_error::JobError>
    + 'static,
) -> Type {
    let state = ForcingState::<Cx>::try_of_lazy_t(reason.dupe(), f);
    let id = mk_fully_resolved_helper(cx, state.clone());
    if force_post_component {
        cx.add_post_component_tvar_forcing_state(id, state);
    }
    if cx.is_verbose() {
        eprintln!("Lazy TVAR {} ({}): {:?}", id, cx.graph().len(), reason);
    }
    Type::new(TypeInner::OpenT(Tvar::new(reason, id as u32)))
}

pub fn mk_fully_resolved_no_wrap<'cx>(cx: &mut Context<'cx>, t: Type) -> i32 {
    mk_fully_resolved_helper(cx, ForcingState::of_non_lazy_t(t))
}

pub fn mk_fully_resolved<'cx>(cx: &mut Context<'cx>, reason: Reason, t: Type) -> Type {
    let id = mk_fully_resolved_helper(cx, ForcingState::of_non_lazy_t(t));
    Type::new(TypeInner::OpenT(Tvar::new(reason, id as u32)))
}

pub fn mk_resolved<'cx>(cx: &mut Context<'cx>, reason: Reason, t: Type) -> Type {
    let id = mk_id() as i32;
    let constraints = constraint::Constraints::Resolved(t);
    let node = Node::create_root(constraints);
    cx.graph_mut().insert_fresh(id, node);
    Type::new(TypeInner::OpenT(Tvar::new(reason, id as u32)))
}
