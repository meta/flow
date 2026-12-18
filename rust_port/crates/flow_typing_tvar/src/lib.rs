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

fn mk_fully_resolved_helper<'cx>(cx: &mut Context<'cx>, state: ForcingState<Cx>) -> i32 {
    let id = mk_id() as i32;
    cx.add_fresh_tvar(id, constraint::Constraints::FullyResolved(state));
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
    let cx_id = cx.id();
    let state = ForcingState::<Cx>::try_of_lazy_t(reason.dupe(), move |forcing_cx| {
        if forcing_cx.id() == cx_id {
            f(forcing_cx)
        } else {
            f(&mut forcing_cx.switch_to(cx_id))
        }
    });
    let id = mk_fully_resolved_helper(cx, state.clone());
    if force_post_component {
        cx.add_post_component_tvar_forcing_state(id, state);
    }
    if cx.is_verbose() {
        eprintln!("Lazy TVAR {} ({}): {:?}", id, cx.graph().len(), reason);
    }
    Type::new(TypeInner::OpenT(Tvar::new(reason, id as u32)))
}

pub fn mk_fully_resolved_lazy_with_post_force<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    force_post_component: bool,
    f: impl for<'a> FnOnce(
        &mut Context<'a>,
    ) -> Result<Type, flow_utils_concurrency::job_error::JobError>
    + 'static,
    post_force: impl for<'a> FnOnce(
        &mut Context<'a>,
        i32,
        &Type,
    ) -> Result<(), flow_utils_concurrency::job_error::JobError>
    + 'static,
) -> Type {
    let cx_id = cx.id();
    let id = mk_id() as i32;
    let state = ForcingState::<Cx>::try_of_lazy_t_with_post_force(
        reason.dupe(),
        move |forcing_cx| {
            if forcing_cx.id() == cx_id {
                f(forcing_cx)
            } else {
                f(&mut forcing_cx.switch_to(cx_id))
            }
        },
        move |forcing_cx, t| {
            if forcing_cx.id() == cx_id {
                post_force(forcing_cx, id, t)
            } else {
                post_force(&mut forcing_cx.switch_to(cx_id), id, t)
            }
        },
    );
    cx.add_fresh_tvar(id, constraint::Constraints::FullyResolved(state.clone()));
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
    cx.add_fresh_tvar(id, constraint::Constraints::Resolved(t));
    Type::new(TypeInner::OpenT(Tvar::new(reason, id as u32)))
}
