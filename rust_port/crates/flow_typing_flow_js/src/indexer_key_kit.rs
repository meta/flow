/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Index signatures whose keys may be literal, which is only known once the keys are resolved.
//!
//! TypeScript keeps an index signature for each member of its key that is a valid index key, so it
//! ignores the literal members of a key, and an index signature whose key has no other member.
//! A key that is decided as written is handled where the type is built; the other keys are
//! examined by `Destructor::IgnoreLiteralIndexerKeys` once they are resolved, as declared.

use std::collections::BTreeSet;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_data_structure_wrapper::list::FlowOcamlList;
use flow_typing_context::Context;
use flow_typing_flow_common::dict_key;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DestructorIgnoreLiteralIndexerKeysData;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::constraint::Constraints;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::object::spread;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util::reason_of_t;
use flow_typing_visitors::type_visitor::TypeVisitor;
use flow_utils_concurrency::job_error::JobError;

use crate::flow_js::FlowJs;

/// The interface or class type `t`, described by `reason`, made to ignore the literal members of
/// the keys of the index signatures of its instance that are only known once they are resolved,
/// as an object type does.
pub fn ignore_literal_instance_indexer_keys(reason: Reason, t: Type) -> Type {
    let keys = dict_key::instance_dicts(&t)
        .map(dict_key::undecided_keys)
        .unwrap_or_default();
    if keys.iter().all(Option::is_none) {
        return t;
    }
    let data = DestructorIgnoreLiteralIndexerKeysData {
        keys: keys.into(),
        exact: false,
    };
    make_eval(reason, t, data, eval::Id::generate_id())
}

/// The type `t`, described by `reason`, whose keys that `data` holds as declared are examined once
/// they are resolved. The `EvalT` is evaluated where it is used, so that the result has the reason
/// of the type alias that names it, if any.
pub fn make_eval(
    reason: Reason,
    t: Type,
    data: DestructorIgnoreLiteralIndexerKeysData,
    id: eval::Id,
) -> Type {
    Type::new(TypeInner::EvalT {
        type_: t,
        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
            unknown_use(),
            reason,
            Rc::new(Destructor::IgnoreLiteralIndexerKeys(Box::new(data))),
        )),
        id,
    })
}

/// The evaluation of `Destructor::IgnoreLiteralIndexerKeys` on the concrete type `t`.
pub(crate) fn eval<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    data: &DestructorIgnoreLiteralIndexerKeysData,
    t: Type,
) -> Result<Type, FlowJsException> {
    Ok(dict_key::ignore_literal_indexer_keys(
        cx,
        reason,
        data,
        t,
        key_members,
    )?)
}

/// The members of the dictionary key `t`, concretized as the post-inference
/// `literal-dictionary-key` check concretizes them, with the errors of the concretization
/// suppressed: they are not errors of the program, as a key such as `T['k']` on a type parameter is
/// not evaluated otherwise. The type variables the key is made of are forced first, as a normal
/// forcing, so that they report their own errors (`force_key`). The members of a key that needs a
/// type variable that cannot be forced yet, or that cannot be concretized, are not known.
pub fn key_members<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    t: &Type,
) -> Result<Option<Vec<Reached>>, JobError> {
    if let TypeInner::DefT(..) | TypeInner::AnyT(..) = t.deref() {
        return Ok(Some(vec![Reached {
            t: t.dupe(),
            env: env.dupe(),
            trace,
            use_op: None,
        }]));
    }
    if !force_key(cx, t) {
        return Ok(None);
    }
    match cx.with_suppressed_errors(|cx| {
        FlowJs::reached_concrete_types_for_inspection_with_env(
            cx,
            env,
            Some(trace),
            reason_of_t(t),
            t,
        )
    }) {
        Ok(members) => Ok(Some(members)),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(_) => Ok(None),
    }
}

/// Forces the type variables that the dictionary key `t` is made of, as implicit instantiation
/// forces type arguments (`force_type_arguments`), and returns whether all of them could be forced.
/// A key that needs a type variable whose forcing is under way needs what is being resolved, such
/// as the type it keys, and one whose forcing waits for the end of its component reads a value of
/// that component (`delayed_forcing_tvars`): such a key is left to that forcing. The types of
/// properties are not what a key is made of, so they are not walked.
fn force_key<'cx>(cx: &mut Context<'cx>, t: &Type) -> bool {
    struct KeyForcer {
        seen: BTreeSet<i32>,
        under_way: bool,
    }

    impl TypeVisitor<()> for KeyForcer {
        fn tvar<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            (): (),
            _reason: &Reason,
            id: u32,
        ) {
            let id = id as i32;
            if self.under_way || !self.seen.insert(id) {
                return;
            }
            let t = match cx.find_constraints(id) {
                Constraints::Resolved(t) => t.dupe(),
                Constraints::FullyResolved(state) => {
                    if let Some(t) = state.forced() {
                        t
                    } else if cx.is_active_tvar_forcing_state(state)
                        || cx.delayed_forcing_tvars().contains(&id)
                    {
                        self.under_way = true;
                        return;
                    } else {
                        let state = state.clone();
                        cx.force_fully_resolved_tvar(&state)
                    }
                }
            };
            self.type_(cx, pole, (), &t);
        }

        fn props<'cx>(&mut self, _cx: &mut Context<'cx>, _: Polarity, (): (), _: properties::Id) {}

        fn call_prop<'cx>(&mut self, _cx: &mut Context<'cx>, _: Polarity, (): (), _: i32) {}

        fn fun_type<'cx>(&mut self, _cx: &mut Context<'cx>, _: Polarity, (): (), _: &FunType) {}
    }

    let mut forcer = KeyForcer {
        seen: BTreeSet::new(),
        under_way: false,
    };
    forcer.type_(cx, Polarity::Positive, (), t);
    !forcer.under_way
}

/// The operands of a spread, with the literal members of the keys their slices hold as declared
/// ignored, as `eval` ignores those of an object type.
pub(crate) fn decide_spread_slices<'cx>(
    cx: &mut Context<'cx>,
    head_slice: Option<&spread::OperandSlice>,
    todo_rev: &FlowOcamlList<spread::Operand>,
) -> Result<(Option<spread::OperandSlice>, FlowOcamlList<spread::Operand>), FlowJsException> {
    let has_undecided = |slice: &spread::OperandSlice| slice.undecided.iter().any(Option::is_some);
    if !head_slice.is_some_and(has_undecided)
        && !todo_rev
            .iter()
            .any(|operand| matches!(operand, spread::Operand::Slice(slice) if has_undecided(slice)))
    {
        return Ok((head_slice.cloned(), todo_rev.dupe()));
    }
    let mut decide = |slice: &spread::OperandSlice| {
        dict_key::ignore_literal_slice_keys(&mut *cx, slice, key_members)
    };
    let head_slice = head_slice.map(&mut decide).transpose()?;
    let todo_rev = todo_rev
        .iter()
        .map(|operand| match operand {
            spread::Operand::Slice(slice) => Ok(spread::Operand::Slice(decide(slice)?)),
            spread::Operand::Type(..) => Ok(operand.clone()),
        })
        .collect::<Result<_, JobError>>()?;
    Ok((head_slice, todo_rev))
}
