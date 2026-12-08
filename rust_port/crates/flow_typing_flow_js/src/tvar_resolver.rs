/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::mem;
use std::ops::Deref;

use dupe::Dupe;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::int_map::IntHashMap;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::constraint::Constraints;
use flow_typing_type::type_::constraint::forcing_state::ForcingState;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::open_tvar;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_util;
use flow_typing_visitors::type_visitor;
use flow_typing_visitors::type_visitor::TypeVisitor;

pub fn default_no_lowers(r: &Reason) -> Type {
    empty_t::why(r.dupe())
}

struct Resolver<F>
where
    F: Fn(&Reason) -> Type,
{
    no_lowers: F,
    filter_empty: bool,
    /// The property maps already visited, and whether placeholders occur in them, or `None`
    /// while a map is being visited. Many properties can reach the same map, such as the source
    /// object of a mapped type, which each property's type refers to.
    seen_props: BTreeMap<properties::Id, Option<bool>>,
    /// The polymorphic types already visited, by address (holding the `DefT` alive for the walk),
    /// with whether placeholders occur in them, or `None` while being visited. Every property of
    /// a mapped type applies the same shared polymorphic type.
    seen_polys: BTreeMap<usize, (DefT, Option<bool>)>,
    /// Whether the walk reached a tvar that is still being resolved since this was last reset.
    reached_unfinished_tvar: bool,
}

type Acc = (IntHashMap<i32, bool>, bool);

impl<F> Resolver<F>
where
    F: Fn(&Reason) -> Type,
{
    fn constraint_node<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        r: &Reason,
        id: i32,
    ) -> Acc {
        let (root_id, constraints) = cx.find_constraints(id);
        match constraints {
            Constraints::FullyResolved(_) => seen,
            Constraints::Unresolved(_) | Constraints::Resolved(_) => {
                let (mut seen_tvars, seen_placeholders) = seen;
                if let Some(&seen_placeholders_in_map) = seen_tvars.get(&root_id) {
                    // A finished tvar without placeholders is fully resolved, so only a tvar
                    // that is still being resolved maps to `false` here.
                    self.reached_unfinished_tvar |= !seen_placeholders_in_map;
                    return (seen_tvars, seen_placeholders_in_map);
                }
                seen_tvars.insert(root_id, false);
                let t = match flow_js_utils::merge_tvar_opt(
                    cx,
                    self.filter_empty,
                    UnionKind::ResolvedKind,
                    r,
                    root_id,
                ) {
                    Some(t) => t,
                    None => (self.no_lowers)(r),
                };
                let (mut seen_tvars, seen_placeholders_in_t) =
                    self.type_(cx, pole, (seen_tvars, false), &t);
                seen_tvars.insert(root_id, seen_placeholders_in_t);
                let constraints = if seen_placeholders_in_t {
                    Constraints::Resolved(t)
                } else {
                    Constraints::FullyResolved(ForcingState::of_non_lazy_t(t))
                };
                cx.set_constraints(root_id, constraints);
                (seen_tvars, seen_placeholders || seen_placeholders_in_t)
            }
        }
    }
}

impl<F> TypeVisitor<Acc> for Resolver<F>
where
    F: Fn(&Reason) -> Type,
{
    fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, seen: Acc, t: &Type) -> Acc {
        if type_util::is_atomic_leaf_type(t) {
            return seen;
        }
        match t.deref() {
            TypeInner::PlaceholderT(_) => {
                let (seen_tvars, _) = seen;
                (seen_tvars, true)
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::PolyT(_)) => {
                let key = def_t.as_ptr() as usize;
                match self.seen_polys.get(&key).map(|(_, v)| *v) {
                    Some(Some(seen_placeholders_in_poly)) => {
                        let (seen_tvars, seen_placeholders) = seen;
                        (seen_tvars, seen_placeholders || seen_placeholders_in_poly)
                    }
                    Some(None) => type_visitor::def_type_default(self, cx, pole, seen, def_t),
                    None => {
                        let (seen_tvars, seen_placeholders) = seen;
                        let reached_unfinished_tvar =
                            mem::replace(&mut self.reached_unfinished_tvar, false);
                        self.seen_polys.insert(key, (def_t.dupe(), None));
                        let (seen_tvars, seen_placeholders_in_poly) =
                            type_visitor::def_type_default(
                                self,
                                cx,
                                pole,
                                (seen_tvars, false),
                                def_t,
                            );
                        if self.reached_unfinished_tvar {
                            self.seen_polys.remove(&key);
                        } else {
                            self.seen_polys
                                .insert(key, (def_t.dupe(), Some(seen_placeholders_in_poly)));
                        }
                        self.reached_unfinished_tvar |= reached_unfinished_tvar;
                        (seen_tvars, seen_placeholders || seen_placeholders_in_poly)
                    }
                }
            }
            _ if let Some(node) = type_util::constraint_node_id(t) => {
                self.constraint_node(cx, pole, seen, type_util::reason_of_t(t), node.id())
            }
            _ => type_visitor::type_default(self, cx, pole, seen, t),
        }
    }

    fn tvar<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        r: &Reason,
        id: u32,
    ) -> Acc {
        self.constraint_node(cx, pole, seen, r, id as i32)
    }

    fn props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        props_id: properties::Id,
    ) -> Acc {
        match self.seen_props.get(&props_id).copied() {
            Some(Some(seen_placeholders_in_props)) => {
                let (seen_tvars, seen_placeholders) = seen;
                (seen_tvars, seen_placeholders || seen_placeholders_in_props)
            }
            // A map reached again through a cycle is visited again, so that the tvars on the
            // cycle see all of its placeholders.
            Some(None) => type_visitor::props_default(self, cx, pole, seen, props_id),
            None if cx.is_property_map_fully_resolved(&props_id) => seen,
            None => {
                let (seen_tvars, seen_placeholders) = seen;
                let reached_unfinished_tvar =
                    mem::replace(&mut self.reached_unfinished_tvar, false);
                self.seen_props.insert(props_id.dupe(), None);
                let (seen_tvars, seen_placeholders_in_props) = type_visitor::props_default(
                    self,
                    cx,
                    pole,
                    (seen_tvars, false),
                    props_id.dupe(),
                );
                // A tvar that is still being resolved hides its placeholders until it is
                // finished, so a map whose walk reached one is visited again when reached again.
                if self.reached_unfinished_tvar {
                    self.seen_props.remove(&props_id);
                } else {
                    if !seen_placeholders_in_props {
                        cx.mark_property_map_fully_resolved(props_id.dupe());
                    }
                    self.seen_props
                        .insert(props_id, Some(seen_placeholders_in_props));
                }
                self.reached_unfinished_tvar |= reached_unfinished_tvar;
                (seen_tvars, seen_placeholders || seen_placeholders_in_props)
            }
        }
    }
}

pub fn resolve<'cx, F>(cx: &mut Context<'cx>, no_lowers: F, filter_empty: bool, t: &Type)
where
    F: Fn(&Reason) -> Type,
{
    let mut resolver = Resolver {
        no_lowers,
        filter_empty,
        seen_props: BTreeMap::new(),
        seen_polys: BTreeMap::new(),
        reached_unfinished_tvar: false,
    };
    resolver.type_(cx, Polarity::Positive, (IntHashMap::default(), false), t);
}

pub fn resolved_t<'cx, F>(no_lowers: F, filter_empty: bool, cx: &mut Context<'cx>, t: Type) -> Type
where
    F: Fn(&Reason) -> Type,
{
    resolve(cx, no_lowers, filter_empty, &t);
    t
}

struct AbortableResolver {
    filter_empty: bool,
    aborted: bool,
    /// As in [`Resolver`].
    seen_props: BTreeMap<properties::Id, Option<bool>>,
    seen_polys: BTreeMap<usize, (DefT, Option<bool>)>,
    reached_unfinished_tvar: bool,
}

impl AbortableResolver {
    fn constraint_node<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        r: &Reason,
        id: i32,
    ) -> Acc {
        if self.aborted {
            return seen;
        }
        let (root_id, constraints) = cx.find_constraints(id);
        match constraints {
            Constraints::FullyResolved(_) => seen,
            Constraints::Unresolved(_) | Constraints::Resolved(_) => {
                let (mut seen_tvars, seen_placeholders) = seen;
                if let Some(&seen_placeholders_in_map) = seen_tvars.get(&root_id) {
                    // A finished tvar without placeholders is fully resolved, so only a tvar
                    // that is still being resolved maps to `false` here.
                    self.reached_unfinished_tvar |= !seen_placeholders_in_map;
                    return (seen_tvars, seen_placeholders_in_map);
                }
                seen_tvars.insert(root_id, false);
                let t = match flow_js_utils::merge_tvar_opt(
                    cx,
                    self.filter_empty,
                    UnionKind::ResolvedKind,
                    r,
                    root_id,
                ) {
                    Some(t) => t,
                    None => {
                        self.aborted = true;
                        return (seen_tvars, seen_placeholders);
                    }
                };
                let (mut seen_tvars, seen_placeholders_in_t) =
                    self.type_(cx, pole, (seen_tvars, false), &t);
                if self.aborted {
                    return (seen_tvars, seen_placeholders);
                }
                seen_tvars.insert(root_id, seen_placeholders_in_t);
                let constraints = if seen_placeholders_in_t {
                    Constraints::Resolved(t)
                } else {
                    Constraints::FullyResolved(ForcingState::of_non_lazy_t(t))
                };
                cx.set_constraints(root_id, constraints);
                (seen_tvars, seen_placeholders || seen_placeholders_in_t)
            }
        }
    }
}

impl TypeVisitor<Acc> for AbortableResolver {
    fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, seen: Acc, t: &Type) -> Acc {
        if self.aborted || type_util::is_atomic_leaf_type(t) {
            return seen;
        }
        match t.deref() {
            TypeInner::PlaceholderT(_) => {
                let (seen_tvars, _) = seen;
                (seen_tvars, true)
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::PolyT(_)) => {
                let key = def_t.as_ptr() as usize;
                match self.seen_polys.get(&key).map(|(_, v)| *v) {
                    Some(Some(seen_placeholders_in_poly)) => {
                        let (seen_tvars, seen_placeholders) = seen;
                        (seen_tvars, seen_placeholders || seen_placeholders_in_poly)
                    }
                    Some(None) => type_visitor::def_type_default(self, cx, pole, seen, def_t),
                    None => {
                        let (seen_tvars, seen_placeholders) = seen;
                        let reached_unfinished_tvar =
                            mem::replace(&mut self.reached_unfinished_tvar, false);
                        self.seen_polys.insert(key, (def_t.dupe(), None));
                        let (seen_tvars, seen_placeholders_in_poly) =
                            type_visitor::def_type_default(
                                self,
                                cx,
                                pole,
                                (seen_tvars, false),
                                def_t,
                            );
                        if self.reached_unfinished_tvar || self.aborted {
                            self.seen_polys.remove(&key);
                        } else {
                            self.seen_polys
                                .insert(key, (def_t.dupe(), Some(seen_placeholders_in_poly)));
                        }
                        self.reached_unfinished_tvar |= reached_unfinished_tvar;
                        (seen_tvars, seen_placeholders || seen_placeholders_in_poly)
                    }
                }
            }
            _ if let Some(node) = type_util::constraint_node_id(t) => {
                self.constraint_node(cx, pole, seen, type_util::reason_of_t(t), node.id())
            }
            _ => type_visitor::type_default(self, cx, pole, seen, t),
        }
    }

    fn tvar<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        r: &Reason,
        id: u32,
    ) -> Acc {
        self.constraint_node(cx, pole, seen, r, id as i32)
    }

    fn props<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        seen: Acc,
        props_id: properties::Id,
    ) -> Acc {
        if self.aborted {
            return seen;
        }
        match self.seen_props.get(&props_id).copied() {
            Some(Some(seen_placeholders_in_props)) => {
                let (seen_tvars, seen_placeholders) = seen;
                (seen_tvars, seen_placeholders || seen_placeholders_in_props)
            }
            Some(None) => type_visitor::props_default(self, cx, pole, seen, props_id),
            None => {
                let (seen_tvars, seen_placeholders) = seen;
                let reached_unfinished_tvar =
                    mem::replace(&mut self.reached_unfinished_tvar, false);
                self.seen_props.insert(props_id.dupe(), None);
                let (seen_tvars, seen_placeholders_in_props) = type_visitor::props_default(
                    self,
                    cx,
                    pole,
                    (seen_tvars, false),
                    props_id.dupe(),
                );
                // A tvar that is still being resolved hides its placeholders until it is
                // finished, so a map whose walk reached one is visited again when reached again.
                if self.reached_unfinished_tvar {
                    self.seen_props.remove(&props_id);
                } else {
                    self.seen_props
                        .insert(props_id, Some(seen_placeholders_in_props));
                }
                self.reached_unfinished_tvar |= reached_unfinished_tvar;
                (seen_tvars, seen_placeholders || seen_placeholders_in_props)
            }
        }
    }
}

pub fn resolved_t_abortable<'cx>(
    filter_empty: bool,
    cx: &mut Context<'cx>,
    t: Type,
) -> Option<Type> {
    let mut resolver = AbortableResolver {
        filter_empty,
        aborted: false,
        seen_props: BTreeMap::new(),
        seen_polys: BTreeMap::new(),
        reached_unfinished_tvar: false,
    };
    resolver.type_(cx, Polarity::Positive, (IntHashMap::default(), false), &t);
    if resolver.aborted { None } else { Some(t) }
}

fn merge_types_for_resolve<'cx>(cx: &mut Context<'cx>, reason: &Reason, ts: Vec<Type>) -> Type {
    match ts.as_slice() {
        [] => default_no_lowers(reason),
        [t] if type_util::constraint_node_id(t).is_none() => {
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

fn resolve_placeholders<'cx>(
    cx: &mut Context<'cx>,
    seen_tvars: IntHashMap<i32, bool>,
    t: &Type,
) -> bool {
    let mut resolver = Resolver {
        no_lowers: default_no_lowers,
        filter_empty: true,
        seen_props: BTreeMap::new(),
        seen_polys: BTreeMap::new(),
        reached_unfinished_tvar: false,
    };
    resolver
        .type_(cx, Polarity::Positive, (seen_tvars, false), t)
        .1
}

/// A tvar born resolved to `ts`, as `mk_tvar_and_fully_resolve_where` resolves a tvar to its
/// lower bounds.
pub fn mk_fully_resolved_of_types<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    ts: Vec<Type>,
) -> Type {
    let t = merge_types_for_resolve(cx, &reason, ts);
    if resolve_placeholders(cx, IntHashMap::default(), &t) {
        flow_typing_tvar::mk_resolved(cx, reason, t)
    } else {
        flow_typing_tvar::mk_fully_resolved(cx, reason, t)
    }
}

/// Resolves `tvar` in place to the types that `collector` collected.
pub fn resolve_collector_into_tvar<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    tvar: &Type,
    collector: &TypeCollector,
) {
    let t = merge_types_for_resolve(cx, reason, collector.collect_to_vec());
    let tvar_id = open_tvar(tvar).id() as i32;
    let mut seen_tvars = IntHashMap::default();
    seen_tvars.insert(tvar_id, false);
    let constraints = if resolve_placeholders(cx, seen_tvars, &t) {
        Constraints::Resolved(t)
    } else {
        Constraints::FullyResolved(ForcingState::of_non_lazy_t(t))
    };
    cx.set_constraints(tvar_id, constraints);
}

/// A tvar born resolved to the types that `collector` collected, as
/// `mk_tvar_and_fully_resolve_where` resolves a tvar to its lower bounds.
pub fn mk_fully_resolved_of_collector<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    collector: &TypeCollector,
) -> Type {
    mk_fully_resolved_of_types(cx, reason, collector.collect_to_vec())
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
        Ok(mk_fully_resolved_of_collector(cx, reason, &collector))
    })
}

/// Runs `f` with a collector and makes a tvar born resolved to what it
/// collected, as `mk_tvar_and_fully_resolve_where` does with a tvar.
pub fn collect_and_fully_resolve_where<'cx, E>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &TypeCollector) -> Result<(), E>,
) -> Result<Type, E> {
    let collector = TypeCollector::create();
    f(cx, &collector)?;
    Ok(mk_fully_resolved_of_collector(cx, reason, &collector))
}

pub fn mk_tvar_and_fully_resolve_where<'cx, E>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &Type) -> Result<(), E>,
) -> Result<Type, E> {
    let tvar = flow_typing_tvar::mk_where(cx, reason, f)?;
    resolve(cx, default_no_lowers, true, &tvar);
    Ok(tvar)
}

pub fn mk_tvar_and_fully_resolve_no_wrap_where<'cx, E>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &Reason, i32) -> Result<(), E>,
) -> Result<Type, E> {
    let tvar = flow_typing_tvar::mk_no_wrap_where(cx, reason, f)?;
    resolve(cx, default_no_lowers, true, &tvar);
    Ok(tvar)
}
