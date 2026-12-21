/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::reason::Reason;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::constraint::Constraints;
use flow_typing_type::type_::constraint::forcing_state::ForcingState;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::open_tvar;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_util;

pub fn default_no_lowers(r: &Reason) -> Type {
    empty_t::why(r.dupe())
}

pub fn merge_types_for_resolve<'cx>(cx: &mut Context<'cx>, reason: &Reason, ts: Vec<Type>) -> Type {
    match ts.as_slice() {
        [] => default_no_lowers(reason),
        [t] if !matches!(t.deref(), TypeInner::OpenT(_)) => {
            if matches!(
                t.deref(),
                TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT)
            ) {
                default_no_lowers(reason)
            } else {
                t.dupe()
            }
        }
        _ => {
            let mut lowers = Vec::new();
            flow_js_utils::collect_lowers(true, cx, &mut BTreeSet::new(), &mut lowers, ts);
            let lowers: BTreeSet<Type> = lowers.into_iter().collect();
            type_util::union_of_ts_opt(
                reason.dupe(),
                lowers.into_iter().collect(),
                Some(UnionKind::ResolvedKind),
            )
            .unwrap_or_else(|| default_no_lowers(reason))
        }
    }
}

fn merge_entries_with_branch_locs<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    entries: Vec<(Type, ALoc)>,
) -> Type {
    let mut work_list = VecDeque::from(entries);
    let mut seen = BTreeSet::new();
    let mut lowers: BTreeMap<Type, ALoc> = BTreeMap::new();
    while let Some((t, loc)) = work_list.pop_front() {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if seen.insert(id) {
                    work_list.push_front((cx.resolve_tvar(id), loc));
                }
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT) => {}
            _ => {
                lowers.entry(t).or_insert(loc);
            }
        }
    }
    if lowers.len() <= 1 {
        return lowers
            .into_keys()
            .next()
            .unwrap_or_else(|| default_no_lowers(reason));
    }
    let mut ts = Vec::with_capacity(lowers.len());
    let mut branch_locs = Vec::with_capacity(lowers.len());
    for (t, loc) in lowers {
        ts.push(t);
        branch_locs.push(loc);
    }
    let mut iter = ts.into_iter();
    let t0 = iter.next().expect("lowers has at least 2 members");
    let t1 = iter.next().expect("lowers has at least 2 members");
    let rest: Rc<[Type]> = iter.collect();
    let rep =
        union_rep::make_with_branch_locs(UnionKind::ResolvedKind, t0, t1, rest, branch_locs.into());
    Type::new(TypeInner::UnionT(reason.dupe(), rep))
}

fn merge_collector_types<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    collector: &TypeCollector,
) -> Type {
    let ts = collector.collect_to_vec();
    let Some(mut entries) = collector.collect_branch_locs() else {
        return merge_types_for_resolve(cx, reason, ts);
    };
    if ts.len() <= 1 {
        return merge_types_for_resolve(cx, reason, ts);
    }
    for t in ts {
        entries.push((t, reason.loc().dupe()));
    }
    merge_entries_with_branch_locs(cx, reason, entries)
}

pub fn try_merge_types_for_resolve<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    ts: Vec<Type>,
) -> Result<Type, flow_utils_concurrency::job_error::JobError> {
    match ts.as_slice() {
        [] => Ok(default_no_lowers(reason)),
        [t] if !matches!(t.deref(), TypeInner::OpenT(_)) => {
            if matches!(
                t.deref(),
                TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT)
            ) {
                Ok(default_no_lowers(reason))
            } else {
                Ok(t.dupe())
            }
        }
        _ => {
            let mut lowers = Vec::new();
            flow_js_utils::try_collect_lowers(true, cx, &mut BTreeSet::new(), &mut lowers, ts)?;
            let lowers: BTreeSet<Type> = lowers.into_iter().collect();
            Ok(type_util::union_of_ts_opt(
                reason.dupe(),
                lowers.into_iter().collect(),
                Some(UnionKind::ResolvedKind),
            )
            .unwrap_or_else(|| default_no_lowers(reason)))
        }
    }
}

/// A tvar born fully resolved if `t` has no placeholders, else `Resolved`.
#[track_caller]
pub fn mk_fully_resolved_of_type<'cx>(cx: &mut Context<'cx>, reason: Reason, t: Type) -> Type {
    if flow_js_utils::tvar_visitors::has_placeholders(cx, &t) {
        flow_typing_tvar::mk_resolved(cx, reason, t)
    } else {
        flow_typing_tvar::mk_fully_resolved(cx, reason, t)
    }
}

/// A tvar born resolved to `ts`.
pub fn mk_fully_resolved_of_types<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    ts: Vec<Type>,
) -> Type {
    let t = merge_types_for_resolve(cx, &reason, ts);
    mk_fully_resolved_of_type(cx, reason, t)
}

/// A tvar born resolved to `entries`, recording per-member branch AST locs when a union is formed.
pub fn mk_fully_resolved_of_types_with_branch_locs<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    entries: Vec<(Type, ALoc)>,
) -> Type {
    let t = merge_entries_with_branch_locs(cx, &reason, entries);
    mk_fully_resolved_of_type(cx, reason, t)
}

/// Resolves `tvar` in place to the types that `collector` collected.
pub fn resolve_collector_into_tvar<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    tvar: &Type,
    collector: &TypeCollector,
) {
    let t = merge_collector_types(cx, reason, collector);
    let tvar_id = open_tvar(tvar).id() as i32;
    let constraints = if flow_js_utils::tvar_visitors::has_placeholders(cx, &t) {
        Constraints::Resolved(t)
    } else {
        Constraints::FullyResolved(ForcingState::of_non_lazy_t(t))
    };
    cx.set_constraints(tvar_id, constraints);
}

/// A tvar born resolved to the types that `collector` collected.
pub fn mk_fully_resolved_of_collector<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    collector: &TypeCollector,
) -> Type {
    let t = merge_collector_types(cx, &reason, collector);
    let t = mk_fully_resolved_of_type(cx, reason, t);
    if collector.is_call_result()
        && let TypeInner::OpenT(tvar) = t.deref()
    {
        Type::new(TypeInner::OpenT(tvar.with_call_result(true)))
    } else {
        t
    }
}

/// A tvar born resolved to the types that `collector` collected, propagating `JobError`.
pub fn try_mk_fully_resolved_of_collector<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    collector: &TypeCollector,
) -> Result<Type, flow_utils_concurrency::job_error::JobError> {
    let t = try_merge_types_for_resolve(cx, &reason, collector.collect_to_vec())?;
    let t = mk_fully_resolved_of_type(cx, reason, t);
    if collector.is_call_result()
        && let TypeInner::OpenT(tvar) = t.deref()
    {
        Ok(Type::new(TypeInner::OpenT(tvar.with_call_result(true))))
    } else {
        Ok(t)
    }
}

/// A tvar resolved as `mk_fully_resolved_of_collector` resolves it once it is first read, to what
/// `collector` collected by then.
pub fn mk_lazy_fully_resolved_of_collector<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    collector: &TypeCollector,
) -> Type {
    let collector = collector.dupe();
    flow_typing_tvar::mk_fully_resolved_lazy(cx, reason.dupe(), false, move |cx| {
        try_merge_types_for_resolve(cx, &reason, collector.collect_to_vec())
    })
}

/// Runs `f` with a collector and makes a tvar born resolved to what it collected.
pub fn collect_and_fully_resolve_where<'cx, E>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &TypeCollector) -> Result<(), E>,
) -> Result<Type, E> {
    let collector = TypeCollector::create();
    f(cx, &collector)?;
    Ok(mk_fully_resolved_of_collector(cx, reason, &collector))
}

/// Runs `f` with a collector and makes a tvar born resolved to what it collected, propagating
/// `JobError` while resolving collected tvars.
pub fn try_collect_and_fully_resolve_where<
    'cx,
    E: From<flow_utils_concurrency::job_error::JobError>,
>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &TypeCollector) -> Result<(), E>,
) -> Result<Type, E> {
    let collector = TypeCollector::create();
    f(cx, &collector)?;
    Ok(try_mk_fully_resolved_of_collector(cx, reason, &collector)?)
}
