/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Type hint evaluation
//!
//! Ported from type_hint.rs

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::hint::FunCallImplicitInstantiationHints;
use flow_common::hint::Hint;
use flow_common::hint::HintDecomposition;
use flow_common::hint::HintDecompositionInner;
use flow_common::hint::HintKind;
use flow_common::hint::JsxImplicitInstantiationHints;
use flow_common::hint::PredicateKind;
use flow_common::hint::SentinelRefinement;
use flow_common::options::JsxMode;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_env_builder::env_api::DefLocType;
use flow_lazy::Lazy;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_errors::error_message::EUnionSpeculationFailedData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::flow_error::ErrorSet;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::SpeculativeError;
use flow_typing_flow_js::flow_js;
use flow_typing_flow_js::flow_js::FlowJs;
use flow_typing_flow_js::implicit_instantiation;
use flow_typing_flow_js::implicit_instantiation::MarkerBounds;
use flow_typing_flow_js::intersection_kit;
use flow_typing_flow_js::subtyping_kit;
use flow_typing_flow_js::tvar_resolver;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::BigIntLiteral;
use flow_typing_type::type_::BinaryTest;
use flow_typing_type::type_::CallAction;
use flow_typing_type::type_::CallArg;
use flow_typing_type::type_::CallArgInner;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::ElemAction;
use flow_typing_type::type_::FunParam;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::FuncallType;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::GetPropTData;
use flow_typing_type::type_::HintEvalResult;
use flow_typing_type::type_::HintInstantiation;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::ObjRest;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::Predicate;
use flow_typing_type::type_::PredicateInner;
use flow_typing_type::type_::PrivateMemberAccess;
use flow_typing_type::type_::PrivateMemberAction;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::ReactEffectType;
use flow_typing_type::type_::ReadElemData;
use flow_typing_type::type_::SpeculationHintSetData;
use flow_typing_type::type_::SpeculationHintState;
use flow_typing_type::type_::Targ;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::ThisStatus;
use flow_typing_type::type_::TupleView;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeGuard;
use flow_typing_type::type_::TypeGuardInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::num_module_t;
use flow_typing_type::type_::object;
use flow_typing_type::type_::placeholder_t;
use flow_typing_type::type_::poly;
use flow_typing_type::type_::react;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep::UnionKind;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::unsoundness;
use flow_typing_type::type_util;
use flow_utils_concurrency::job_error::JobError;
use vec1::Vec1;

use crate::speculation_flow;
use crate::type_env;

pub type ConcrArgListFn =
    Rc<dyn for<'cx> Fn(&mut Context<'cx>, Option<ALoc>) -> Result<Vec<(ALoc, CallArg)>, JobError>>;

pub type ConcrJsxProps = flow_typing_context::LazyHintMapJsx;

pub type ConcrBaseHintT = Result<Type, JobError>;

pub type ConcrHint =
    Hint<Cx, ConcrBaseHintT, Result<Option<Vec<Targ>>, JobError>, ConcrArgListFn, ConcrJsxProps>;

pub type ConcrHintDecomposition = HintDecomposition<
    Cx,
    ConcrBaseHintT,
    Result<Option<Vec<Targ>>, JobError>,
    ConcrArgListFn,
    ConcrJsxProps,
>;

pub type ConcrHintDecompositionInner = HintDecompositionInner<
    Cx,
    ConcrBaseHintT,
    Result<Option<Vec<Targ>>, JobError>,
    ConcrArgListFn,
    ConcrJsxProps,
>;

pub type ConcrFunCallHints = FunCallImplicitInstantiationHints<
    Cx,
    ConcrBaseHintT,
    Result<Option<Vec<Targ>>, JobError>,
    ConcrArgListFn,
    ConcrJsxProps,
>;

pub type ConcrJsxHints = JsxImplicitInstantiationHints<
    Cx,
    ConcrBaseHintT,
    Result<Option<Vec<Targ>>, JobError>,
    ConcrArgListFn,
    ConcrJsxProps,
>;

pub fn with_hint<A>(
    ok: impl FnOnce(Type) -> A,
    error: impl FnOnce() -> A,
    result: HintEvalResult,
) -> A {
    match result {
        HintEvalResult::HintAvailable(t, _) => ok(t),
        _ => error(),
    }
}

#[derive(Debug)]
struct UnconstrainedTvarException;

#[derive(Debug)]
struct DecompFuncParamOutOfBoundsException;

#[derive(Debug)]
enum SandboxError {
    SpeculationSingleton,
    UnconstrainedTvar(UnconstrainedTvarException),
    DecompFuncParamOutOfBounds(DecompFuncParamOutOfBoundsException),
    Speculative,
    LimitExceeded,
    WorkerCanceled(flow_utils_concurrency::worker_cancel::WorkerCanceled),
    TimedOut(flow_utils_concurrency::job_error::CheckTimeout),
    DebugThrow { loc: flow_aloc::ALoc },
}

impl From<flow_utils_concurrency::worker_cancel::WorkerCanceled> for SandboxError {
    fn from(e: flow_utils_concurrency::worker_cancel::WorkerCanceled) -> Self {
        SandboxError::WorkerCanceled(e)
    }
}

impl From<flow_utils_concurrency::job_error::CheckTimeout> for SandboxError {
    fn from(e: flow_utils_concurrency::job_error::CheckTimeout) -> Self {
        SandboxError::TimedOut(e)
    }
}

impl From<JobError> for SandboxError {
    fn from(e: JobError) -> Self {
        match e {
            JobError::Canceled(c) => SandboxError::WorkerCanceled(c),
            JobError::TimedOut(t) => SandboxError::TimedOut(t),
            JobError::DebugThrow { loc } => SandboxError::DebugThrow { loc },
        }
    }
}

impl From<UnconstrainedTvarException> for SandboxError {
    fn from(e: UnconstrainedTvarException) -> Self {
        SandboxError::UnconstrainedTvar(e)
    }
}

impl From<DecompFuncParamOutOfBoundsException> for SandboxError {
    fn from(e: DecompFuncParamOutOfBoundsException) -> Self {
        SandboxError::DecompFuncParamOutOfBounds(e)
    }
}

impl From<SpeculativeError> for SandboxError {
    fn from(_e: SpeculativeError) -> Self {
        SandboxError::Speculative
    }
}

impl From<FlowJsException> for SandboxError {
    fn from(e: FlowJsException) -> Self {
        match e {
            FlowJsException::Speculative(_) => SandboxError::Speculative,
            FlowJsException::SpeculationSingletonError => SandboxError::SpeculationSingleton,
            FlowJsException::LimitExceeded => SandboxError::LimitExceeded,
            FlowJsException::WorkerCanceled(c) => SandboxError::WorkerCanceled(c),
            FlowJsException::TimedOut(t) => SandboxError::TimedOut(t),
            FlowJsException::DebugThrow { loc } => SandboxError::DebugThrow { loc },
        }
    }
}

#[derive(Clone, Copy)]
struct HintOptions {
    expected_only: bool,
    instantiation: HintInstantiation,
    skip_optional: bool,
}

fn in_sandbox_cx<'cx, T>(
    cx: &mut Context<'cx>,
    t: &Type,
    f: impl FnOnce(&mut Context<'cx>, Type) -> Result<T, SandboxError>,
) -> Result<Option<T>, JobError> {
    cx.run_and_rolled_back_cache(|cx| {
        let original_errors = cx.errors();
        cx.reset_errors(ErrorSet::empty());
        match f(cx, t.dupe()) {
            Err(SandboxError::SpeculationSingleton)
            | Err(SandboxError::UnconstrainedTvar(_))
            | Err(SandboxError::DecompFuncParamOutOfBounds(_))
            | Err(SandboxError::Speculative)
            | Err(SandboxError::LimitExceeded) => {
                cx.reset_errors(original_errors);
                Ok(None)
            }
            Err(SandboxError::WorkerCanceled(c)) => {
                cx.reset_errors(original_errors);
                Err(JobError::Canceled(c))
            }
            Err(SandboxError::TimedOut(t)) => {
                cx.reset_errors(original_errors);
                Err(JobError::TimedOut(t))
            }
            Err(SandboxError::DebugThrow { loc }) => {
                cx.reset_errors(original_errors);
                Err(JobError::DebugThrow { loc })
            }
            Ok(t) => {
                let new_errors = cx.errors();
                cx.reset_errors(original_errors);
                if new_errors.is_lint_only_errorset() {
                    Ok(Some(t))
                } else {
                    Ok(None)
                }
            }
        }
    })
}

/// A tvar born resolved to what the flows of `f` write into a collector. Without anything
/// collected, the decomposition fails, as it fails on a tvar without lower bounds.
fn flow_decomposition<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    f: impl FnOnce(&mut Context<'cx>, &TypeCollector) -> Result<(), FlowJsException>,
) -> Result<Type, SandboxError> {
    let collector = TypeCollector::create();
    f(cx, &collector)?;
    if collector.collect_to_vec().is_empty() {
        return Err(UnconstrainedTvarException.into());
    }
    Ok(tvar_resolver::mk_fully_resolved_of_collector(
        cx, reason, &collector,
    ))
}

/// The overload of the intersection that the call selects with arguments synthesized without
/// hints, or `None`, without errors, if no overload takes them.
fn synthesis_speculation_call<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    call_reason: &Reason,
    reason: &Reason,
    rep: &inter_rep::InterRep,
    targs: Result<Option<Vec<Targ>>, JobError>,
    argts: Vec<CallArg>,
) -> Result<Option<Type>, SandboxError> {
    let intersection = Type::new(TypeInner::IntersectionT(reason.dupe(), rep.dupe()));
    let use_op = unknown_use();
    let call_speculation_hint_state =
        Rc::new(RefCell::new(SpeculationHintState::SpeculationHintUnset));
    let call_action = Box::new(CallAction::Funcalltype(Box::new(FuncallType {
        call_this_t: unsoundness::bound_fn_this_any(reason.dupe()),
        call_targs: targs?.map(|v| v.into()),
        call_args_tlist: argts.into(),
        call_tout: TypeCollector::create(),
        call_strict_arity: true,
        call_speculation_hint_state: Some(call_speculation_hint_state.dupe()),
        call_specialized_callee: None,
    })));
    let call = CallTData {
        use_op,
        reason: call_reason.dupe(),
        call_action,
        return_hint: hint_unavailable(),
    };
    let errors = cx.errors();
    flow_js::call_with_env(cx, env, &call, &intersection)?;
    match &*call_speculation_hint_state.borrow() {
        SpeculationHintState::SpeculationHintUnset => {
            cx.reset_errors(errors);
            Ok(None)
        }
        SpeculationHintState::SpeculationHintInvalid => {
            flow_js::add_output_with_env(
                cx,
                env,
                ErrorMessage::EUnionSpeculationFailed(Box::new(EUnionSpeculationFailedData {
                    use_op: unknown_use(),
                    loc: reason.loc().dupe(),
                    branches: vec![],
                })),
            )?;
            Ok(Some(any_t::error(reason.dupe())))
        }
        SpeculationHintState::SpeculationHintSet(deref!(SpeculationHintSetData(_, t))) => {
            Ok(Some(t.dupe()))
        }
    }
}

/// The functions a call of `func_t` would call.
pub fn simplify_callee<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    func_t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    let collector = TypeCollector::create();
    let call_action = Box::new(CallAction::ConcretizeCallee(collector.dupe()));
    let call = CallTData {
        use_op: unknown_use(),
        reason: reason.dupe(),
        call_action,
        return_hint: hint_unavailable(),
    };
    flow_js::call_with_env(cx, env, &call, func_t)?;
    Ok(collector.collect_to_vec())
}

// A cheaper version of `instantiate_poly_with_targs` from flow_js_utils that only performs
// substitution and skips any validation.
fn synthesis_instantiate_callee<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    tparams: &[TypeParam],
    tout: &Type,
    targs: Vec<Type>,
) -> Type {
    let mut map: FlowOrdMap<SubstName, Type> = FlowOrdMap::new();
    let mut ts = VecDeque::from(targs);
    for typeparam in tparams {
        let t = if let Some(t) = ts.pop_front() {
            t
        } else {
            match &typeparam.default {
                Some(default) => flow_js::subst(cx, None, None, None, &map, default.dupe()),
                None => any_t::make(AnySource::AnyError(None), reason.dupe()),
            }
        };
        map.insert(typeparam.name.dupe(), t);
    }
    flow_js::subst(cx, None, None, None, &map, tout.dupe())
}

/// The types `inferred` for the type parameters without an explicit type argument in `targs`.
fn inferred_targs(
    tparams: &[TypeParam],
    targs: Option<&[Targ]>,
    inferred: &FlowOrdMap<SubstName, Type>,
) -> FlowOrdMap<SubstName, Type> {
    tparams
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            !matches!(
                targs.and_then(|targs| targs.get(*i)),
                Some(Targ::ExplicitArg(..))
            )
        })
        .filter_map(|(_, tparam)| Some((tparam.name.dupe(), inferred.get(&tparam.name)?.dupe())))
        .collect()
}

/// Inspect union alternatives and the members of each intersection, stopping at type
/// parameters and function signatures. A shared alias `A & A` can make the tree exponentially
/// larger than the graph. Memoize the members by rep, not the enclosing type or its reason.
struct ContextualTypeFold<'a, T> {
    leaf: &'a dyn Fn(&Type) -> T,
    union: &'a dyn Fn(Vec<(Type, T)>) -> T,
    intersection: fn(&Reason, &inter_rep::InterRep, &[T]) -> T,
    members: HashMap<usize, (inter_rep::InterRep, Option<Vec<T>>)>,
}

impl<T> ContextualTypeFold<'_, T> {
    fn alternatives(
        &mut self,
        cx: &mut Context<'_>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<(Type, T)>, FlowJsException> {
        let ts = FlowJs::reached_concrete_types_for_inspection_with_env(cx, env, trace, reason, t)?;
        let mut results = Vec::with_capacity(ts.len());
        for reached in ts {
            let alt = reached.t;
            let result = match alt.deref() {
                TypeInner::IntersectionT(r, rep) => {
                    if let Some((_, cached)) = self.members.get(&rep.ptr_id()) {
                        match cached {
                            Some(members) => (self.intersection)(r, rep, members),
                            None => (self.leaf)(&alt), // cycle
                        }
                    } else {
                        self.members.insert(rep.ptr_id(), (rep.dupe(), None));
                        let mut members = Vec::new();
                        for member in rep.members_iter() {
                            let alternatives = self.alternatives(
                                cx,
                                &reached.env,
                                Some(reached.trace),
                                reason,
                                member,
                            )?;
                            members.push((self.union)(alternatives));
                        }
                        let result = (self.intersection)(r, rep, &members);
                        self.members
                            .insert(rep.ptr_id(), (rep.dupe(), Some(members)));
                        result
                    }
                }
                _ => (self.leaf)(&alt),
            };
            results.push((alt, result));
        }
        Ok(results)
    }
}

/// As in TypeScript's `instantiateInstantiableTypes`, instantiate the callee's type parameters
/// through unions and intersections, but not inside e.g. the return type of a function.
fn instantiate_contextual_type<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    inferred: &FlowOrdMap<SubstName, Type>,
    t: &Type,
) -> Result<Type, FlowJsException> {
    // None means no substitution: retain the original type, including aliases.
    let mut fold = ContextualTypeFold {
        leaf: &|t| match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { name, .. })) => {
                inferred.get(name).filter(|u| !u.ptr_eq(t)).duped()
            }
            _ => None,
        },
        union: &|ts| {
            ts.iter().any(|(_, u)| u.is_some()).then(|| {
                let ts = ts.into_iter().map(|(t, u)| u.unwrap_or(t)).collect();
                type_util::union_of_ts(reason.dupe(), ts, None)
            })
        },
        intersection: |r, rep, members| {
            let mut members = members.iter();
            let mapped =
                rep.ident_map(|t| members.next().and_then(Option::as_ref).unwrap_or(t).dupe());
            (!rep.ptr_eq(&mapped)).then(|| Type::new(TypeInner::IntersectionT(r.dupe(), mapped)))
        },
        members: HashMap::new(),
    };
    let ts = fold.alternatives(cx, env, None, reason, t)?;
    Ok((fold.union)(ts).unwrap_or_else(|| t.dupe()))
}

/// Look for an explicit `undefined` alternative, as in TypeScript's `getReturnTypeFromBody`.
/// Within an intersection, `void` and `unknown` keep `undefined` but don't supply it. `any`
/// absorbs all but `empty`. Only unions inside a conjunct need that reduction: at the top
/// level, a generic call's hint can contain an `any` stand-in alongside an explicit `undefined`.
pub fn contextual_type_contains_undefined(
    cx: &mut Context<'_>,
    reason: &Reason,
    t: &Type,
) -> Result<bool, JobError> {
    // In a union, the strongest evidence wins, with `unknown` and `any` absorbing.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Undefined {
        Empty,
        Excluded,
        Allowed,
        Explicit,
        Unknown,
        Any,
    }
    use Undefined::*;
    use flow_typing_type::type_::MixedFlavor::*;
    let mut fold = ContextualTypeFold {
        leaf: &|t| match t.deref() {
            TypeInner::AnyT(..) => Any,
            TypeInner::DefT(_, deref!(DefTInner::VoidT(_))) => Explicit,
            TypeInner::DefT(_, deref!(DefTInner::TsVoidT)) => Allowed,
            TypeInner::DefT(_, deref!(DefTInner::MixedT(MixedEverything | MixedNonNull, _))) => {
                Unknown
            }
            _ => Excluded,
        },
        union: &|ts| ts.into_iter().map(|(_, u)| u).max().unwrap_or(Empty),
        intersection: |_, _, members| {
            [Empty, Any, Excluded, Explicit, Allowed]
                .into_iter()
                .find(|u| members.contains(u))
                .unwrap_or(Unknown)
        },
        members: HashMap::new(),
    };
    let result = in_sandbox_cx(cx, t, |cx, t| {
        let ts = fold.alternatives(cx, &FlowJsEnv::entry(), None, reason, &t)?;
        Ok(ts.iter().any(|(_, u)| *u == Explicit))
    })?;
    Ok(result.unwrap_or(false))
}

/// Substitutes the explicit type arguments among `targs` in `tout`. The type parameters with an
/// implicit one stay type parameters, as in a TypeScript contextual type before inference.
fn subst_explicit_targs<'cx>(
    cx: &mut Context<'cx>,
    tparams: &[TypeParam],
    tout: &Type,
    targs: Option<&[Targ]>,
) -> Type {
    let map: FlowOrdMap<SubstName, Type> = tparams
        .iter()
        .zip(targs.into_iter().flatten())
        .filter_map(|(tparam, targ)| match targ {
            Targ::ExplicitArg(t, _) => Some((tparam.name.dupe(), t.dupe())),
            Targ::ImplicitArg(_) => None,
        })
        .collect();
    flow_js::subst(cx, None, None, None, &map, tout.dupe())
}

fn get_t<'cx>(cx: &mut Context<'cx>, t: Type) -> Type {
    match cx.find_resolved_result(&t) {
        flow_typing_context::FindResolved::Type(resolved) => resolved,
        flow_typing_context::FindResolved::Cycle(t)
        | flow_typing_context::FindResolved::Stopped(t) => Type::new(TypeInner::DefT(
            type_util::reason_of_t(&t).dupe(),
            DefT::new(DefTInner::EmptyT),
        )),
    }
}

/// The type of a callee at a call, and, without implicit instantiation, the types the return hint
/// infers for the type parameters that the type keeps (see `instantiate_contextual_type`).
fn instantiate_callee<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    target_reason: &Reason,
    fn_t: &Type,
    instantiation_hint: &ConcrFunCallHints,
) -> Result<(Type, FlowOrdMap<SubstName, Type>), SandboxError> {
    let reason = &instantiation_hint.reason;
    let targs = &instantiation_hint.targs;
    let arg_list = &instantiation_hint.arg_list;
    let return_hints = &instantiation_hint.return_hints;
    let arg_index = instantiation_hint.arg_index;

    fn handle_poly<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        opts: &HintOptions,
        target_reason: &Reason,
        reason: &Reason,
        targs: &Rc<Lazy<Cx, Result<Option<Vec<Targ>>, JobError>>>,
        arg_list: &Rc<Lazy<Cx, ConcrArgListFn>>,
        return_hints: &Rc<Lazy<Cx, Vec<ConcrHint>>>,
        arg_index: i32,
        t: &Type,
    ) -> Result<(Type, FlowOrdMap<SubstName, Type>), SandboxError> {
        match t.deref() {
            TypeInner::DefT(_, def) => {
                match def.deref() {
                    DefTInner::ObjT(obj) if let Some(id) = obj.call_t.as_ref() => {
                        let call_t = cx.find_call(*id);
                        handle_poly(
                            cx,
                            env,
                            opts,
                            target_reason,
                            reason,
                            targs,
                            arg_list,
                            return_hints,
                            arg_index,
                            &call_t,
                        )
                    }
                    DefTInner::InstanceT(inst_t)
                        if let Some(id) = inst_t.inst.inst_call_t.as_ref() =>
                    {
                        let call_t = cx.find_call(*id);
                        handle_poly(
                            cx,
                            env,
                            opts,
                            target_reason,
                            reason,
                            targs,
                            arg_list,
                            return_hints,
                            arg_index,
                            &call_t,
                        )
                    }
                    DefTInner::ClassT(instance) => {
                        let class_reason = type_util::reason_of_t(t);
                        let statics = FlowJs::get_statics_with_env(
                            cx,
                            env,
                            None,
                            &unknown_use(),
                            class_reason,
                            instance,
                        )?;
                        let statics = type_util::union_of_ts_opt(
                            class_reason.dupe(),
                            statics,
                            Some(UnionKind::ResolvedKind),
                        )
                        .unwrap_or_else(|| tvar_resolver::default_no_lowers(class_reason));
                        let resolved = get_t(cx, statics);
                        handle_poly(
                            cx,
                            env,
                            opts,
                            target_reason,
                            reason,
                            targs,
                            arg_list,
                            return_hints,
                            arg_index,
                            &resolved,
                        )
                    }
                    DefTInner::PolyT(
                        deref!(PolyTData {
                            kind: _,
                            tparams_loc,
                            tparams,
                            t_out,
                            id: _,
                            strictness_kind,
                        }),
                    ) => {
                        if let Some((class_r, inst_r, i, this, this_name)) =
                            if let TypeInner::DefT(class_r, inner_def) = t_out.deref()
                                && let DefTInner::ClassT(class_inner) = inner_def.deref()
                                && let TypeInner::ThisInstanceT(
                                    deref!(ThisInstanceTData {
                                        reason: inst_r,
                                        instance: i,
                                        is_this: this,
                                        subst_name: this_name,
                                    }),
                                ) = class_inner.deref()
                            {
                                Some((class_r, inst_r, i, this, this_name))
                            } else {
                                None
                            }
                        {
                            let subst_map: FlowOrdMap<SubstName, Type> = tparams
                                .iter()
                                .map(|tparam| (tparam.name.dupe(), tparam.bound.dupe()))
                                .collect();
                            let substed_i =
                                flow_typing_flow_common::type_subst::subst_instance_type(
                                    cx,
                                    None,
                                    true, // force
                                    false,
                                    flow_typing_flow_common::type_subst::Purpose::Normal,
                                    &subst_map,
                                    i,
                                );
                            let fixed = flow_js_utils::fix_this_instance(
                                cx,
                                inst_r.dupe(),
                                inst_r.dupe(),
                                &substed_i,
                                *this,
                                this_name.dupe(),
                            );
                            let result_t = Type::new(TypeInner::DefT(
                                class_r.dupe(),
                                DefT::new(DefTInner::ClassT(fixed)),
                            ));
                            let resolved = get_t(cx, result_t);
                            handle_poly(
                                cx,
                                env,
                                opts,
                                target_reason,
                                reason,
                                targs,
                                arg_list,
                                return_hints,
                                arg_index,
                                &resolved,
                            )
                        } else {
                            let call_targs: Option<Vec<Targ>> = targs.get_forced(cx).clone()?;
                            match type_util::all_explicit_targ_ts(call_targs.as_deref()) {
                                Some(targ_ts) => Ok((
                                    synthesis_instantiate_callee(
                                        cx, reason, tparams, t_out, targ_ts,
                                    ),
                                    FlowOrdMap::new(),
                                )),
                                None => {
                                    // Without implicit instantiation, the arguments are not read:
                                    // the placeholder standing for each of them bounds nothing.
                                    let call_args_tlist: Vec<CallArg> = if opts.instantiation
                                        != HintInstantiation::Implicit
                                    {
                                        let param_count = match t_out.deref() {
                                            TypeInner::DefT(_, def)
                                                if let DefTInner::FunT(_, fun) = def.deref() =>
                                            {
                                                fun.params.len()
                                            }
                                            _ => 0,
                                        };
                                        (0..param_count)
                                            .map(|_| {
                                                CallArg::arg(
                                                    placeholder_t::why(
                                                        reason.dupe(),
                                                        mixed_t::why(reason.dupe()),
                                                    ),
                                                    None,
                                                    flow_typing_type::type_::InlineArgKind::None,
                                                )
                                            })
                                            .collect()
                                    } else {
                                        let checked_t =
                                            |cx: &mut Context<'cx>, t: &Type, loc: ALoc| -> Type {
                                                let desc =
                                                    type_util::reason_of_t(t).desc(true).cloned();
                                                let reason =
                                                    flow_common::reason::mk_reason(desc, loc);
                                                type_env::find_write(
                                                    cx,
                                                    DefLocType::ExpressionLoc,
                                                    reason,
                                                )
                                            };
                                        let arg_list_fn: &ConcrArgListFn = arg_list.get_forced(cx);
                                        let target_loc = Some(target_reason.loc().dupe());
                                        let args = arg_list_fn(cx, target_loc)?;
                                        args.iter()
                                            .enumerate()
                                            .map(|(i, (loc, call_arg))| {
                                                if i as i32 >= arg_index {
                                                    call_arg.clone()
                                                } else {
                                                    match call_arg.deref() {
                                                        CallArgInner::Arg(
                                                            t,
                                                            arg_loc,
                                                            inline_kind,
                                                        ) => CallArg::arg(
                                                            checked_t(cx, t, loc.dupe()),
                                                            arg_loc.dupe(),
                                                            *inline_kind,
                                                        ),
                                                        CallArgInner::SpreadArg(spread) => {
                                                            CallArg::spread_arg(
                                                                checked_t(
                                                                    cx,
                                                                    &spread.0,
                                                                    loc.dupe(),
                                                                ),
                                                                spread.1.dupe(),
                                                            )
                                                        }
                                                    }
                                                }
                                            })
                                            .collect()
                                    };
                                    let return_hint = {
                                        let return_hints_val: &Vec<ConcrHint> =
                                            return_hints.get_forced(cx);
                                        let return_opts = match opts.instantiation {
                                            HintInstantiation::Implicit => *opts,
                                            HintInstantiation::ReturnHint
                                            | HintInstantiation::Contextual => HintOptions {
                                                instantiation: HintInstantiation::ReturnHint,
                                                ..*opts
                                            },
                                        };
                                        match evaluate_hints_inner(
                                            cx,
                                            env,
                                            &return_opts,
                                            reason,
                                            return_hints_val.clone(),
                                        )? {
                                            HintEvalResult::HintAvailable(t, k) => Some((t, k)),
                                            // A partial hint, with placeholders, says what it
                                            // reaches (see `walk_return_hint`).
                                            HintEvalResult::EncounteredPlaceholder(t)
                                                if opts.instantiation
                                                    == HintInstantiation::Implicit =>
                                            {
                                                Some((t, HintKind::BestEffortHint))
                                            }
                                            _ => None,
                                        }
                                    };
                                    // As TypeScript's `hasInferenceCandidatesOrDefault`, without a
                                    // return hint or a default, the type parameters are kept.
                                    if opts.instantiation != HintInstantiation::Implicit
                                        && return_hint.is_none()
                                        && tparams.iter().all(|tparam| tparam.default.is_none())
                                    {
                                        return Ok((
                                            subst_explicit_targs(
                                                cx,
                                                tparams,
                                                t_out,
                                                call_targs.as_deref(),
                                            ),
                                            FlowOrdMap::new(),
                                        ));
                                    }
                                    let check = ImplicitInstantiationCheck::of_call(
                                        t.dupe(),
                                        (
                                            tparams_loc.dupe(),
                                            Vec1::try_from_vec(tparams.to_vec())
                                                .unwrap_or_else(|_| Vec1::new(tparams[0].dupe())),
                                            t_out.dupe(),
                                            *strictness_kind,
                                        ),
                                        unknown_use(),
                                        reason.dupe(),
                                        flow_typing_implicit_instantiation_check::Call {
                                            call_this_t: unsoundness::unresolved_any(reason.dupe()),
                                            call_targs: call_targs.clone().map(|v| v.into()),
                                            call_args_tlist: call_args_tlist.into(),
                                            call_strict_arity: true,
                                            call_speculation_hint_state: None,
                                            call_specialized_callee: None,
                                        },
                                    );
                                    let subst_map = {
                                        let env = &env.solving_implicit_instantiation();
                                        let (targ_map, _) =
                                        implicit_instantiation::instantiation_solver::solve_targs(
                                            cx,env, None,  unknown_use(), false, false, return_hint, &check
                                        )?;
                                        let map: FlowOrdMap<SubstName, Type> = targ_map
                                            .into_iter()
                                            .map(|(k, v)| (k, v.to_type()))
                                            .collect();
                                        Ok::<_, SandboxError>(map)
                                    }?;
                                    if opts.instantiation == HintInstantiation::Contextual {
                                        let inferred = inferred_targs(
                                            tparams,
                                            call_targs.as_deref(),
                                            &subst_map,
                                        );
                                        return Ok((
                                            subst_explicit_targs(
                                                cx,
                                                tparams,
                                                t_out,
                                                call_targs.as_deref(),
                                            ),
                                            inferred,
                                        ));
                                    }
                                    Ok((
                                        flow_js::subst(
                                            cx,
                                            None,
                                            None,
                                            None,
                                            &subst_map,
                                            t_out.dupe(),
                                        ),
                                        FlowOrdMap::new(),
                                    ))
                                }
                            }
                        }
                    }
                    _ => Ok((t.dupe(), FlowOrdMap::new())),
                }
            }
            _ => Ok((t.dupe(), FlowOrdMap::new())),
        }
    }

    let mut resolve_overload_and_targs =
        |fn_t: &Type| -> Result<(Type, FlowOrdMap<SubstName, Type>), SandboxError> {
            let speculated = match fn_t.deref() {
                TypeInner::IntersectionT(r, rep)
                    if opts.instantiation == HintInstantiation::Implicit =>
                {
                    let targs_val: &Result<Option<Vec<Targ>>, JobError> = targs.get_forced(cx);
                    let arg_list_fn: &ConcrArgListFn = arg_list.get_forced(cx);
                    let target_loc = Some(target_reason.loc().dupe());
                    let args_val = arg_list_fn(cx, target_loc)?;
                    let argts: Vec<CallArg> = args_val.iter().map(|(_, arg)| arg.clone()).collect();
                    synthesis_speculation_call(cx, env, reason, r, rep, targs_val.clone(), argts)?
                }
                _ => None,
            };
            let t = match (speculated, fn_t.deref()) {
                (Some(t), _) => t,
                // As in TypeScript, the arguments are contextually typed by the first overload that
                // takes as many type arguments and arguments as the call. So are those of an
                // implicit instantiation that, typed without hints, fit no overload: some of them
                // wait for the hint, such as a nested generic call.
                (None, TypeInner::IntersectionT(_, rep)) => {
                    let targ_count = targs.get_forced(cx).clone()?.map(|targs| targs.len());
                    let mut overload = None;
                    for t in rep.members_iter() {
                        if overload_takes_call(cx, env, reason, t, targ_count, instantiation_hint)?
                        {
                            overload = Some(t.dupe());
                            break;
                        }
                    }
                    overload.unwrap_or_else(|| fn_t.dupe())
                }
                (None, _) => fn_t.dupe(),
            };
            let resolved = get_t(cx, t);
            handle_poly(
                cx,
                env,
                opts,
                target_reason,
                reason,
                targs,
                arg_list,
                return_hints,
                arg_index,
                &resolved,
            )
        };

    match fn_t.deref() {
        TypeInner::UnionT(_, rep) => {
            let mut inferred = FlowOrdMap::new();
            let new_rep = rep.ident_map(false, |t| match resolve_overload_and_targs(t) {
                Ok((t, member_inferred)) => {
                    inferred.extend(member_inferred);
                    t
                }
                Err(_) => t.dupe(),
            });
            Ok((
                Type::new(TypeInner::UnionT(reason.dupe(), new_rep)),
                inferred,
            ))
        }
        _ => resolve_overload_and_targs(fn_t),
    }
}

/// Whether the overload `t` takes the type arguments and arguments of the call, as TypeScript's
/// `hasCorrectTypeArgumentArity` and `hasCorrectArity` decide: `targ_count` type arguments, if
/// any, and the arguments counted by `instantiation_hint`.
fn overload_takes_call<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
    targ_count: Option<usize>,
    instantiation_hint: &ConcrFunCallHints,
) -> Result<bool, SandboxError> {
    let t = get_t(cx, t.dupe());
    let TypeInner::DefT(_, def) = t.deref() else {
        return Ok(true);
    };
    let (tparams, fun) = match def.deref() {
        DefTInner::FunT(_, fun) => (None, fun),
        DefTInner::PolyT(deref!(PolyTData { tparams, t_out, .. }))
            if let TypeInner::DefT(_, def) = t_out.deref()
                && let DefTInner::FunT(_, fun) = def.deref() =>
        {
            (Some(tparams), fun)
        }
        DefTInner::ObjT(obj) => {
            return match obj.call_t {
                Some(id) => {
                    let call_t = cx.find_call(id);
                    overload_takes_call(cx, env, reason, &call_t, targ_count, instantiation_hint)
                }
                None => Ok(false),
            };
        }
        _ => return Ok(true),
    };
    let takes_targs = match (targ_count, tparams) {
        (None, _) => true,
        (Some(n), Some(tparams)) => {
            n >= tparams
                .iter()
                .filter(|tparam| tparam.default.is_none())
                .count()
                && n <= tparams.len()
        }
        (Some(n), None) => n == 0,
    };
    if !takes_targs {
        return Ok(false);
    }
    // As TypeScript's `getParameterCount`, a rest param of a tuple type of fixed length stands for a
    // param per element.
    let (params, rest_param) =
        subtyping_kit::subtyping_params(cx, &fun.params, fun.rest_param.as_ref(), |cx, t| {
            FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, t)
        })?;
    let has_rest = rest_param.is_some();
    // As TypeScript's `getMinArgumentCount`, trailing parameters that accept `void` can be left out.
    let mut min_arg_count = params
        .iter()
        .rposition(|param| !param.optional)
        .map_or(0, |i| i + 1);
    while min_arg_count > 0 {
        let ts = FlowJs::possible_concrete_types_for_inspection_with_env(
            cx,
            env,
            None,
            reason,
            &params[min_arg_count - 1].t,
        )?;
        if !ts.iter().any(|t| {
            matches!(t.deref(), TypeInner::DefT(_, def) if matches!(def.deref(), DefTInner::TsVoidT))
        }) {
            break;
        }
        min_arg_count -= 1;
    }
    match instantiation_hint.spread_index {
        Some(spread_index) => {
            let spread_index = spread_index as usize;
            Ok(spread_index >= min_arg_count && (has_rest || spread_index < params.len()))
        }
        None => {
            let mut min_arg_count = min_arg_count;
            if let Some(FunRestParam(_, _, rest_t)) = &rest_param
                && let [t] = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx, env, None, reason, rest_t,
                )?
                .as_slice()
                && let TypeInner::NominalT { nominal_type, .. } = t.deref()
                && let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
                    data,
                )) = &nominal_type.nominal_id
            {
                // Unlike fixed-length tuples, trailing `void` elements after a rest are required
                // in TypeScript, so count every required element.
                let req_count = data
                    .elements
                    .iter()
                    .filter(|item| {
                        matches!(
                            item,
                            nominal::GenericTupleElement::Element {
                                optional: false,
                                ..
                            }
                        )
                    })
                    .count();
                if req_count > 0 {
                    min_arg_count = params.len() + req_count;
                }
            }
            let arg_count = instantiation_hint.arg_count as usize;
            Ok(arg_count >= min_arg_count && (has_rest || arg_count <= params.len()))
        }
    }
}

/// A generic member of a union or intersection is instantiated as a lone generic component is.
fn instantiate_components<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    component: &Type,
    instantiation_hint: &ConcrJsxHints,
) -> Result<Type, SandboxError> {
    let component_resolved = get_t(cx, component.dupe());
    let (component, component_resolved) = match component_resolved.deref() {
        TypeInner::TypeAppT(_) | TypeInner::EvalT { .. } => {
            let concrete = FlowJs::singleton_concrete_type_for_inspection_with_env(
                cx,
                env,
                type_util::reason_of_t(&component_resolved),
                &component_resolved,
            )?;
            (concrete.dupe(), concrete)
        }
        _ => (component.dupe(), component_resolved.dupe()),
    };
    match component_resolved.deref() {
        TypeInner::UnionT(r, rep) => {
            let mut error = None;
            let rep = rep.ident_map(false, |t| {
                instantiate_component(cx, env, opts, t, instantiation_hint).unwrap_or_else(|e| {
                    error.get_or_insert(e);
                    t.dupe()
                })
            });
            match error {
                Some(e) => Err(e),
                None => Ok(Type::new(TypeInner::UnionT(r.dupe(), rep))),
            }
        }
        TypeInner::IntersectionT(r, rep) => {
            let mut error = None;
            let rep = rep.ident_map(|t| {
                instantiate_component(cx, env, opts, t, instantiation_hint).unwrap_or_else(|e| {
                    error.get_or_insert(e);
                    t.dupe()
                })
            });
            match error {
                Some(e) => Err(e),
                None => Ok(Type::new(TypeInner::IntersectionT(r.dupe(), rep))),
            }
        }
        _ => instantiate_component(cx, env, opts, &component, instantiation_hint),
    }
}

fn instantiate_component<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    component: &Type,
    instantiation_hint: &ConcrJsxHints,
) -> Result<Type, SandboxError> {
    let component_resolved = get_t(cx, component.dupe());
    match component_resolved.deref() {
        TypeInner::DefT(_, def) => match def.deref() {
            DefTInner::PolyT(
                deref!(PolyTData {
                    kind: _,
                    tparams_loc,
                    tparams,
                    t_out,
                    id: _,
                    strictness_kind,
                }),
            ) if *cx.jsx() == JsxMode::JsxReact => {
                let reason = &instantiation_hint.jsx_reason;
                let jsx_targs = &instantiation_hint.jsx_targs;
                let jsx_props_and_children = &instantiation_hint.jsx_props_and_children;
                let jsx_hints = &instantiation_hint.jsx_hints;

                if opts.instantiation != HintInstantiation::Implicit {
                    let jsx_targs_val: Option<Vec<Targ>> = jsx_targs.get_forced(cx).clone()?;
                    return Ok(
                        match type_util::all_explicit_targ_ts(jsx_targs_val.as_deref()) {
                            Some(targ_ts) => {
                                synthesis_instantiate_callee(cx, reason, tparams, t_out, targ_ts)
                            }
                            None => {
                                subst_explicit_targs(cx, tparams, t_out, jsx_targs_val.as_deref())
                            }
                        },
                    );
                }
                let return_hint = {
                    let hints_val: &Vec<ConcrHint> = jsx_hints.get_forced(cx);
                    match evaluate_hints_inner(cx, env, opts, reason, hints_val.clone())? {
                        HintEvalResult::HintAvailable(t, k) => Some((t, k)),
                        _ => None,
                    }
                };
                let check = {
                    let jsx_targs_val: Option<Vec<Targ>> = jsx_targs.get_forced(cx).clone()?;
                    ImplicitInstantiationCheck::of_react_jsx(
                        component.dupe(),
                        (
                            tparams_loc.dupe(),
                            Vec1::try_from_vec(tparams.to_vec())
                                .unwrap_or_else(|_| Vec1::new(tparams[0].dupe())),
                            t_out.dupe(),
                            *strictness_kind,
                        ),
                        unknown_use(),
                        reason.dupe(),
                        jsx_props_and_children.try_get_forced(cx)?.dupe(),
                        jsx_targs_val.as_ref().map(|v| Rc::from(v.as_slice())),
                    )
                };
                let subst_map = {
                    let env = &env.solving_implicit_instantiation();
                    let (targ_map, _) = implicit_instantiation::instantiation_solver::solve_targs(
                        cx,
                        env,
                        None,
                        unknown_use(),
                        false,
                        false,
                        return_hint,
                        &check,
                    )?;
                    let map: FlowOrdMap<SubstName, Type> = targ_map
                        .into_iter()
                        .map(|(k, v)| (k, v.to_type()))
                        .collect();
                    Ok::<_, SandboxError>(map)
                }?;
                Ok(flow_js::subst(
                    cx,
                    None,
                    None,
                    None,
                    &subst_map,
                    t_out.dupe(),
                ))
            }
            callable if let Some(id) = callable.callable_object_signature() => {
                let call_fn = cx.find_call(id);
                let is_poly_fun = matches!(
                    call_fn.deref(),
                    TypeInner::DefT(_, inner_def)
                        if matches!(
                            inner_def.deref(),
                            DefTInner::PolyT(deref!(PolyTData { t_out, .. }))
                                if matches!(
                                    t_out.deref(),
                                    TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::FunT(..))
                                )
                        )
                );
                if is_poly_fun {
                    instantiate_component(cx, env, opts, &call_fn, instantiation_hint)
                } else {
                    Ok(component_resolved.dupe())
                }
            }
            _ => Ok(component_resolved.dupe()),
        },
        TypeInner::TypeAppT(_) | TypeInner::EvalT { .. } => {
            let concrete = FlowJs::singleton_concrete_type_for_inspection_with_env(
                cx,
                env,
                type_util::reason_of_t(&component_resolved),
                &component_resolved,
            )?;
            instantiate_component(cx, env, opts, &concrete, instantiation_hint)
        }
        _ => Ok(component_resolved.dupe()),
    }
}

/// The members of a union hint that take the parameter at `i`, as TypeScript reads a parameter's
/// contextual type: a function that takes fewer parameters says nothing about it.
fn functions_taking_param<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
    i: usize,
) -> Result<Type, FlowJsException> {
    let fun_params = |t: &Type| {
        if let TypeInner::DefT(_, def) = t.deref()
            && let DefTInner::FunT(_, func) = def.deref()
        {
            Some(func.params.len() > i || func.rest_param.is_some())
        } else {
            None
        }
    };
    let ts = FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, t)?;
    if !ts.iter().any(|t| fun_params(t) == Some(true)) {
        return Ok(t.dupe());
    }
    Ok(type_util::union_of_ts(
        reason.dupe(),
        ts.into_iter()
            .filter(|t| fun_params(t) != Some(false))
            .collect(),
        Some(UnionKind::ResolvedKind),
    ))
}

/// The contextual signature of a function, or, for several signatures combined, the return type
/// of their combination.
enum ContextualSignature {
    Signature(Type),
    Return(Type),
}

/// The contextual signature that a function requiring `required` leading parameters takes from
/// its hint, as tsc's `getContextualCallSignature` finds it (tsgo
/// `internal/checker/checker.go:10281`): of an intersection of functions, the signatures that take
/// that many parameters; one of them if one is left, else their combination, which
/// `getIntersectedSignatures` (`checker.go:10290`) makes only of signatures whose type
/// parameters agree, here of signatures without any, returning the intersection of their return
/// types. Several generic signatures, or none, give no contextual signature. Another hint is its
/// own contextual signature.
fn contextual_call_signature<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
    required: usize,
) -> Result<Option<ContextualSignature>, FlowJsException> {
    let itself = Ok(Some(ContextualSignature::Signature(t.dupe())));
    let concrete =
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, t)?;
    let [inter] = concrete.as_slice() else {
        return itself;
    };
    let TypeInner::IntersectionT(r, rep) = inter.deref() else {
        return itself;
    };
    // Instantiating a type parameter can put an overload set inside another one.
    let Some(members) = intersection_kit::concretize_members(cx, env, r, rep, |cx, member| {
        FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, member)
    })?
    else {
        return itself;
    };
    let mut signatures = Vec::new();
    for member in members {
        let [member] = member.as_slice() else {
            return itself;
        };
        let TypeInner::DefT(_, def) = member.deref() else {
            return itself;
        };
        let (func, generic) = match def.deref() {
            DefTInner::FunT(_, func) => (func, false),
            DefTInner::PolyT(poly)
                if let TypeInner::DefT(_, def) = poly.t_out.deref()
                    && let DefTInner::FunT(_, func) = def.deref() =>
            {
                (func, true)
            }
            _ => return itself,
        };
        // `isAritySmaller`
        if func.rest_param.is_some() || func.params.len() >= required {
            signatures.push((member.dupe(), func.return_t.dupe(), generic));
        }
    }
    match signatures.as_slice() {
        [] => Ok(None),
        [(signature, _, _)] => Ok(Some(ContextualSignature::Signature(signature.dupe()))),
        [(_, r0, false), (_, r1, false), rest @ ..]
            if rest.iter().all(|(_, _, generic)| !generic) =>
        {
            let rest = rest.iter().map(|(_, r, _)| r.dupe()).collect();
            Ok(Some(ContextualSignature::Return(Type::new(
                TypeInner::IntersectionT(
                    reason.dupe(),
                    inter_rep::make(r0.dupe(), r1.dupe(), rest),
                ),
            ))))
        }
        _ => Ok(None),
    }
}

fn is_empty_tuple(t: &Type) -> bool {
    if let TypeInner::DefT(_, def) = t.deref()
        && let DefTInner::ArrT(arr) = def.deref()
        && let ArrType::ArrayAT(data) = arr.deref()
        && let Some(TupleView {
            elements,
            rest: None,
            ..
        }) = &data.tuple_view
    {
        elements.is_empty()
    } else {
        false
    }
}

fn type_of_hint_decomposition<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    op: &ConcrHintDecompositionInner,
    reason: &Reason,
    t: &Type,
) -> Result<Option<Type>, JobError> {
    let make_fun_t = |reason: &Reason,
                      cx: &mut Context<'cx>,
                      params: Vec<FunParam>,
                      rest_param: Option<FunRestParam>,
                      return_t: Type,
                      type_guard: &Option<PredicateKind>|
     -> Type {
        let statics_reason = flow_common::reason::mk_reason(None, reason.loc().dupe());
        let statics = flow_typing_flow_common::obj_type::mk_with_proto(
            cx,
            statics_reason,
            ObjKind::Inexact,
            None,
            None,
            None,
            Type::new(TypeInner::FunProtoT(reason.dupe())),
            ObjLiteral::Literal,
        );
        let type_guard = type_guard.as_ref().map(|tg| match tg {
            PredicateKind::TypeGuardKind(param_loc, param_name) => TypeGuard::new(TypeGuardInner {
                reason: reason.dupe(),
                kind: flow_typing_type::type_::TypeGuardKind::Default,
                inferred: false,
                param_name: (param_loc.dupe(), param_name.dupe()),
                type_guard: Some(unsoundness::unresolved_any(reason.dupe())),
            }),
        });
        let func = FunType {
            this_t: (
                unsoundness::unresolved_any(reason.dupe()),
                ThisStatus::ThisFunction,
            ),
            params: params.into(),
            rest_param,
            return_t,
            inferred_return_loc: flow_typing_type::type_::InferredReturnLoc::default(),
            type_guard,
            def_reason: reason.dupe(),
            function_reference_kind: flow_common::error_ref::FunctionReferenceKind::FunctionType,
            effect_: ReactEffectType::AnyEffect,
            strictness_kind: Default::default(),
            literal: false,
        };
        Type::new(TypeInner::DefT(
            reason.dupe(),
            DefT::new(DefTInner::FunT(statics, Rc::new(func))),
        ))
    };

    let map_intersection = |cx: &mut Context<'cx>,
                            t: &Type,
                            f: &dyn Fn(&mut Context<'cx>, &Type) -> Result<Type, SandboxError>|
     -> Result<Type, SandboxError> {
        let resolved = get_t(cx, t.dupe());
        match resolved.deref() {
            TypeInner::IntersectionT(r, rep) => {
                let new_rep = rep.ident_map(|inner_t| {
                    let resolved_inner = get_t(cx, inner_t.dupe());
                    f(cx, &resolved_inner).unwrap_or(resolved_inner)
                });
                Ok(Type::new(TypeInner::IntersectionT(r.dupe(), new_rep)))
            }
            _ => f(cx, &resolved),
        }
    };

    let get_constructor_type = |cx: &mut Context<'cx>, t: &Type| -> Result<Type, SandboxError> {
        let get_constructor_method_type =
            |cx: &mut Context<'cx>, t: &Type| -> Result<Type, FlowJsException> {
                speculation_flow::get_method_type_unsafe(
                    cx,
                    env,
                    t,
                    reason.dupe(),
                    PropRef::Constructor(reason.dupe()),
                )
            };
        let mod_ctor_return = |cx: &mut Context<'cx>, instance_type: &Type, t: &Type| -> Type {
            match t.deref() {
                TypeInner::DefT(fun_reason, def) => match def.deref() {
                    DefTInner::FunT(statics, func) => {
                        let new_func = FunType {
                            this_t: func.this_t.clone(),
                            params: func.params.clone(),
                            rest_param: func.rest_param.clone(),
                            return_t: instance_type.dupe(),
                            inferred_return_loc:
                                flow_typing_type::type_::InferredReturnLoc::default(),
                            type_guard: func.type_guard.clone(),
                            def_reason: func.def_reason.dupe(),
                            function_reference_kind: func.function_reference_kind,
                            effect_: func.effect_.clone(),
                            strictness_kind: func.strictness_kind,
                            literal: func.literal,
                        };
                        Type::new(TypeInner::DefT(
                            fun_reason.dupe(),
                            DefT::new(DefTInner::FunT(statics.dupe(), Rc::new(new_func))),
                        ))
                    }
                    _ => get_t(cx, t.dupe()),
                },
                _ => get_t(cx, t.dupe()),
            }
        };
        if let TypeInner::DefT(_, def) = get_t(cx, t.dupe()).deref()
            && let DefTInner::PolyT(
                deref!(PolyTData {
                    kind: poly_kind,
                    tparams_loc,
                    tparams,
                    t_out: instance_type,
                    id: _,
                    strictness_kind,
                }),
            ) = def.deref()
        {
            let ctor_method = get_constructor_method_type(cx, instance_type)?;
            let tparams_loc = tparams_loc.dupe();
            let tparams = tparams.dupe();
            let instance_type = instance_type.dupe();
            map_intersection(
                cx,
                &ctor_method,
                &|cx: &mut Context<'cx>, t_inner: &Type| -> Result<Type, SandboxError> {
                    if let TypeInner::DefT(_, inner_def) = t_inner.deref()
                        && let DefTInner::PolyT(
                            deref!(PolyTData {
                                kind: poly_kind2,
                                tparams_loc: tparams_loc2,
                                tparams: tparams2,
                                t_out,
                                id: _,
                                strictness_kind: strictness_kind2,
                            }),
                        ) = inner_def.deref()
                    {
                        let t_out = mod_ctor_return(cx, &instance_type, t_out);
                        let mut combined_tparams: Vec<_> = tparams.to_vec();
                        combined_tparams.extend(tparams2.iter().cloned());
                        Ok(Type::new(TypeInner::DefT(
                            reason.dupe(),
                            DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                kind: *poly_kind2,
                                tparams_loc: tparams_loc2.dupe(),
                                tparams: combined_tparams.into(),
                                t_out,
                                id: poly::Id::generate_id(),
                                strictness_kind: strictness_kind.join(*strictness_kind2),
                            }))),
                        )))
                    } else {
                        let t_out = mod_ctor_return(cx, &instance_type, t_inner);
                        Ok(Type::new(TypeInner::DefT(
                            reason.dupe(),
                            DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                kind: *poly_kind,
                                tparams_loc: tparams_loc.dupe(),
                                tparams: tparams.dupe(),
                                t_out,
                                id: poly::Id::generate_id(),
                                strictness_kind: *strictness_kind,
                            }))),
                        )))
                    }
                },
            )
        } else {
            let t_resolved = get_t(cx, t.dupe());
            let ctor_method = get_constructor_method_type(cx, &t_resolved)?;
            let t_resolved2 = t_resolved.dupe();
            map_intersection(
                cx,
                &ctor_method,
                &|cx: &mut Context<'cx>, t_inner: &Type| -> Result<Type, SandboxError> {
                    Ok(mod_ctor_return(cx, &t_resolved2, t_inner))
                },
            )
        }
    };

    // The rest param of `(_, ..., _, ...rest) => _`, with one placeholder per
    // element of `xs`, collects the params of `t` that follow them.
    let func_rest_t = |cx: &mut Context<'cx>,
                       t: &Type,
                       xs: Vec<Option<FlowSmolStr>>,
                       type_guard: Option<PredicateKind>|
     -> Result<Type, SandboxError> {
        walk_decomposition(cx, env, reason, |cx, rest_t| {
            let params: Vec<FunParam> = xs
                .iter()
                .map(|x| FunParam {
                    name: x.as_ref().map(|s| s.dupe()),
                    t: unsoundness::unresolved_any(reason.dupe()),
                    optional: false,
                })
                .collect();
            let fun_type = make_fun_t(
                reason,
                cx,
                params,
                Some(FunRestParam(None, ALoc::default(), rest_t.dupe())),
                unsoundness::unresolved_any(reason.dupe()),
                &type_guard,
            );
            (fun_type, t.dupe())
        })
    };

    in_sandbox_cx(cx, t, |cx, t| {
        match op {
            ConcrHintDecompositionInner::DecompArrElement(index) => {
                let num = match index {
                    Some(i) => DefTInner::SingletonNumT {
                        from_annot: true,
                        value: NumberLiteral(*i as f64, FlowSmolStr::new(format!("{}", i))),
                    },
                    None => DefTInner::NumGeneralT(Literal::AnyLiteral),
                };
                let t = t.dupe();
                let reason2 = reason.dupe();
                let skip_optional = opts.skip_optional;
                flow_decomposition(cx, reason.dupe(), |cx, tout| {
                    let key = Type::new(TypeInner::DefT(reason2.dupe(), DefT::new(num.clone())));
                    let action = ElemAction::ReadElem(Box::new(ReadElemData {
                        id: None,
                        from_annot: true,
                        skip_optional,
                        access_iterables: true,
                        fallback_loc: None,
                        tout: tout.dupe(),
                        strictness_kind: cx.type_strictness_kind(),
                    }));
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t,
                        &|cx, env, trace, l| {
                            FlowJs::elem_access_with_env(
                                cx,
                                env,
                                trace,
                                &unknown_use(),
                                &reason2,
                                None,
                                &key,
                                l,
                                &action,
                            )
                        },
                    )?;
                    Ok::<(), FlowJsException>(())
                })
            }
            ConcrHintDecompositionInner::DecompArrSpread(i) => {
                let t = t.dupe();
                let reason2 = reason.dupe();
                let i = *i;
                flow_decomposition(cx, reason.dupe(), move |cx, tout| {
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t,
                        &|cx, env, trace, l| {
                            FlowJs::arr_rest_with_env(
                                cx,
                                env,
                                trace,
                                &unknown_use(),
                                &reason2,
                                i,
                                false,
                                l,
                                tout,
                            )
                        },
                    )
                })
            }
            ConcrHintDecompositionInner::DecompEmptyArrayElement => {
                if flow_js_utils::tvar_visitors::has_placeholders(cx, &t) {
                    flow_typing_debug::verbose::print_if_verbose_lazy(cx, None, None, None, || {
                        vec![format!(
                            "Encountered placeholder type: {}",
                            flow_typing_debug::dump_t(Some(3), cx, &t),
                        )]
                    });
                    Ok(cx.mk_placeholder(
                        reason.dupe(),
                        flow_typing_type::type_::mixed_t::why(reason.dupe()),
                        false,
                    ))
                } else {
                    implicit_instantiation::empty_array_element(cx, env, reason, &t)?
                        .ok_or_else(|| UnconstrainedTvarException.into())
                }
            }
            ConcrHintDecompositionInner::DecompAwait => {
                let collector = TypeCollector::create();
                flow_js::add_lower_bound(cx, env, None, &t, &collector)?;
                let promise_t = FlowJs::get_builtin_typeapp_with_env(
                    cx,
                    env,
                    reason,
                    None,
                    "Promise",
                    vec![t.dupe()],
                );
                speculation_flow::resolved_lower_unsafe(
                    cx,
                    env,
                    reason,
                    &promise_t,
                    &|cx, env, trace, t| flow_js::add_lower_bound(cx, env, trace, t, &collector),
                )?;
                let mut lowers = Vec::new();
                flow_js_utils::collect_lowers(
                    false,
                    cx,
                    &mut BTreeSet::new(),
                    &mut lowers,
                    collector.collect_to_vec(),
                );
                type_util::union_of_ts_opt(reason.dupe(), lowers, Some(UnionKind::ResolvedKind))
                    .ok_or_else(|| UnconstrainedTvarException.into())
            }
            ConcrHintDecompositionInner::DecompCallNew => {
                let concretize =
                    |cx: &mut Context<'_>, t: &Type| -> Result<Vec<Type>, FlowJsException> {
                        FlowJs::possible_concrete_types_for_inspection_with_env(
                            cx,
                            env,
                            None,
                            type_util::reason_of_t(t),
                            t,
                        )
                    };
                // A binding annotated `typeof Promise`, where `Promise` is a
                // `declare var` of a constructor interface, sits behind more
                // tvars than [get_t] unwraps.
                let callee = match concretize(cx, &t)?.as_slice() {
                    [callee] => callee.dupe(),
                    _ => get_t(cx, t.dupe()),
                };
                // For interfaces with a construct signature (own or inherited via
                // [extends]), extract it via the same helper subtyping uses, so the
                // hint matches what would actually flow.
                match callee.deref() {
                    TypeInner::DefT(_, def_t)
                        if let DefTInner::InstanceT(_inst_t) = def_t.deref() =>
                    {
                        // Interface without a construct signature — `new` on it is an
                        // error, but we don't have a sensible hint to give. Return an
                        // error-any so downstream hint consumers treat it as "no hint"
                        // rather than misrouting into the class-unwrap branch below
                        // (which would silently produce nothing).
                        match flow_js_utils::combine_construct_ts(
                            flow_js_utils::collect_construct_ts(&concretize, cx, &t)?,
                        ) {
                            Some(lt) => Ok(lt),
                            None => Ok(any_t::error(reason.dupe())),
                        }
                    }
                    _ => {
                        // For `new A(...)`, The initial base type we have is `Class<A>`. We need to first unwrap
                        // it, so that we can access the `constructor` method (which is considered an instance
                        // method).
                        let get_this_t = |cx: &mut Context<'cx>,
                                          t: &Type|
                         -> Result<Type, SandboxError> {
                            let tvar_result = walk_decomposition(cx, env, reason, |_, t_prime| {
                                let class_t = Type::new(TypeInner::DefT(
                                    reason.dupe(),
                                    DefT::new(DefTInner::ClassT(t_prime.dupe())),
                                ));
                                (t.dupe(), class_t)
                            })?;
                            Ok(get_t(cx, tvar_result))
                        };
                        let this_t = match get_t(cx, t.dupe()).deref() {
                            TypeInner::DefT(poly_reason, def) => match def.deref() {
                                DefTInner::PolyT(
                                    deref!(PolyTData {
                                        kind: poly_kind,
                                        tparams_loc,
                                        tparams,
                                        t_out,
                                        id: _,
                                        strictness_kind,
                                    }),
                                ) => Type::new(TypeInner::DefT(
                                    poly_reason.dupe(),
                                    DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                        kind: *poly_kind,
                                        tparams_loc: tparams_loc.dupe(),
                                        tparams: tparams.dupe(),
                                        t_out: get_this_t(cx, t_out)?,
                                        id: poly::Id::generate_id(),
                                        strictness_kind: *strictness_kind,
                                    }))),
                                )),
                                _ => {
                                    let t = get_t(cx, t);
                                    get_this_t(cx, &t)?
                                }
                            },
                            _ => {
                                let t = get_t(cx, t);
                                get_this_t(cx, &t)?
                            }
                        };
                        Ok(get_constructor_type(cx, &this_t)?)
                    }
                }
            }
            ConcrHintDecompositionInner::DecompCallSuper => Ok(get_constructor_type(cx, &t)?),
            ConcrHintDecompositionInner::DecompFuncParam(xs, i, type_guard) => {
                let i = *i as usize;
                if i > xs.len() {
                    // This is an internal error. We shouldn't be creating Decomp_FuncParam
                    // where [i] is not a valid index of [xs].
                    return Err(SandboxError::DecompFuncParamOutOfBounds(
                        DecompFuncParamOutOfBoundsException,
                    ));
                }
                let xs: Vec<_> = xs.iter().take(i + 1).collect();
                let t = functions_taking_param(cx, env, reason, &t, i)?;
                Ok(walk_decomposition(cx, env, reason, |cx, param_t| {
                    let params: Vec<FunParam> = xs
                        .iter()
                        .enumerate()
                        .map(|(idx, x)| FunParam {
                            name: x.as_ref().map(|s| s.dupe()),
                            t: if i == idx {
                                param_t.dupe()
                            } else {
                                unsoundness::unresolved_any(reason.dupe())
                            },
                            optional: false,
                        })
                        .collect();
                    let fun_type = make_fun_t(
                        reason,
                        cx,
                        params,
                        None,
                        unsoundness::unresolved_any(reason.dupe()),
                        type_guard,
                    );
                    (fun_type, t.dupe())
                })?)
            }
            ConcrHintDecompositionInner::DecompFuncRest(xs, type_guard) => {
                Ok(func_rest_t(cx, &t, xs.clone(), type_guard.clone())?)
            }
            ConcrHintDecompositionInner::DecompCallSpread(i) => {
                // A spread only reads its elements into the params it fills, and
                // the call does not check elements past the last param.
                let rest_t = func_rest_t(cx, &t, vec![None; *i as usize], None)?;
                let rest_ts = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx, env, None, reason, &rest_t,
                )?;
                if rest_ts.iter().all(is_empty_tuple) {
                    return Err(UnconstrainedTvarException.into());
                }
                Ok(tvar_resolver::collect_and_fully_resolve_where(
                    cx,
                    reason.dupe(),
                    |cx, tout| {
                        speculation_flow::concrete_lowers_unsafe(
                            cx,
                            env,
                            &rest_ts,
                            &|cx, env, trace, l| {
                                FlowJs::object_kit_with_env(
                                    cx,
                                    env,
                                    trace,
                                    &unknown_use(),
                                    reason,
                                    &object::ResolveTool::Resolve(object::Resolve::Next),
                                    &object::Tool::ReadOnly,
                                    l,
                                    tout,
                                )
                            },
                        )
                    },
                )?)
            }
            ConcrHintDecompositionInner::DecompFuncReturn(required) => {
                let t = match contextual_call_signature(cx, env, reason, &t, *required as usize)? {
                    None => return Err(UnconstrainedTvarException.into()),
                    Some(ContextualSignature::Return(return_t)) => return Ok(return_t),
                    Some(ContextualSignature::Signature(t)) => t,
                };
                let concrete_types = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx, env, None, reason, &t,
                )?;
                let rest_param = if let [single_t] = concrete_types.as_slice()
                    && let TypeInner::DefT(_, def) = single_t.deref()
                    && let DefTInner::FunT(_, func) = def.deref()
                    && let Some(FunRestParam(_, _, rest_t)) = &func.rest_param
                {
                    Some(FunRestParam(None, ALoc::default(), rest_t.dupe()))
                } else {
                    Some(FunRestParam(
                        None,
                        ALoc::default(),
                        unsoundness::unresolved_any(reason.dupe()),
                    ))
                };
                Ok(walk_decomposition(cx, env, reason, |cx, return_t| {
                    let fun_type =
                        make_fun_t(reason, cx, vec![], rest_param, return_t.dupe(), &None);
                    (t.dupe(), fun_type)
                })?)
            }
            ConcrHintDecompositionInner::CompImmediateFuncCall => {
                Ok(make_fun_t(reason, cx, vec![], None, t.dupe(), &None))
            }
            ConcrHintDecompositionInner::CompMaybeT => {
                Ok(type_util::maybe_t(None, reason.dupe(), t.dupe()))
            }
            ConcrHintDecompositionInner::DecompJsxProps => {
                let t = t.dupe();
                let reason2 = reason.dupe();
                flow_decomposition(cx, reason.dupe(), move |cx, props| {
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t,
                        &|cx, env, trace, l| {
                            FlowJs::react_kit_with_env(
                                cx,
                                env,
                                trace,
                                &unknown_use(),
                                &reason2,
                                l,
                                &react::Tool::GetConfig { tout: props.dupe() },
                            )
                        },
                    )
                })
            }
            ConcrHintDecompositionInner::DecompMethodElem => {
                Ok(speculation_flow::get_method_type_unsafe(
                    cx,
                    env,
                    &t,
                    reason.dupe(),
                    PropRef::Computed {
                        reason: reason.dupe(),
                        type_: Type::new(TypeInner::DefT(
                            reason.dupe(),
                            DefT::new(DefTInner::StrGeneralT(Literal::AnyLiteral)),
                        )),
                        fallback_loc: None,
                    },
                )?)
            }
            ConcrHintDecompositionInner::DecompMethodName(name) => {
                Ok(speculation_flow::get_method_type_unsafe(
                    cx,
                    env,
                    &t,
                    reason.dupe(),
                    type_util::mk_named_prop(reason.dupe(), false, Name::new(name.dupe())),
                )?)
            }
            ConcrHintDecompositionInner::DecompMethodPrivateName(name, class_stack) => {
                let old_stack = {
                    let env = cx.environment_mut();
                    std::mem::replace(&mut env.class_stack, class_stack.dupe())
                };
                let class_entries = type_env::get_class_entries(cx);
                let collector = TypeCollector::create();
                let access = PrivateMemberAccess {
                    use_op: unknown_use(),
                    reason: reason.dupe(),
                    name: name.dupe(),
                    class_bindings: class_entries.into(),
                    static_: false,
                    action: PrivateMemberAction::Method {
                        prop_reason: reason.dupe(),
                        method_action: Box::new(MethodAction::NoMethodAction(collector.dupe())),
                    },
                };
                let result = speculation_flow::resolved_lower_unsafe(
                    cx,
                    env,
                    reason,
                    &t,
                    &|cx, env, trace, l| {
                        FlowJs::private_member_access_with_env(cx, env, trace, l, &access)
                    },
                );
                let env = cx.environment_mut();
                env.class_stack = old_stack;
                result?;
                Ok(collector
                    .union_opt(reason.dupe())
                    .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason)))
            }
            ConcrHintDecompositionInner::DecompObjProp(name) => {
                let t = t.dupe();
                let reason2 = reason.dupe();
                let name = name.dupe();
                let skip_optional = opts.skip_optional;
                flow_decomposition(cx, reason.dupe(), |cx, tout| {
                    let data = GetPropTData {
                        use_op: unknown_use(),
                        reason: reason2.dupe(),
                        id: Some(flow_common::reason::mk_id() as i32),
                        from_annot: false,
                        skip_optional,
                        propref: Box::new(type_util::mk_named_prop(
                            reason2.dupe(),
                            false,
                            Name::new(name),
                        )),
                        tout: tout.dupe(),
                        hint: hint_unavailable(),
                        strictness_kind: cx.type_strictness_kind(),
                    };
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t,
                        &|cx, env, trace, l| FlowJs::get_prop_with_env(cx, env, trace, l, &data),
                    )?;
                    Ok::<(), FlowJsException>(())
                })
            }
            ConcrHintDecompositionInner::DecompObjComputed(comp_reason) => {
                let key_t = type_env::find_write(cx, DefLocType::ExpressionLoc, comp_reason.dupe());
                let t = t.dupe();
                let comp_reason2 = comp_reason.dupe();
                let skip_optional = opts.skip_optional;
                flow_decomposition(cx, comp_reason.dupe(), |cx, tout| {
                    let action = ElemAction::ReadElem(Box::new(ReadElemData {
                        id: None,
                        from_annot: true,
                        skip_optional,
                        access_iterables: false,
                        fallback_loc: None,
                        tout: tout.dupe(),
                        strictness_kind: cx.type_strictness_kind(),
                    }));
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &comp_reason2,
                        &t,
                        &|cx, env, trace, l| {
                            FlowJs::elem_access_with_env(
                                cx,
                                env,
                                trace,
                                &unknown_use(),
                                &comp_reason2,
                                Some(comp_reason2.loc()),
                                &key_t,
                                l,
                                &action,
                            )
                        },
                    )?;
                    Ok::<(), FlowJsException>(())
                })
            }
            ConcrHintDecompositionInner::DecompObjSpread => {
                let t = t.dupe();
                let reason2 = reason.dupe();
                let rest = ObjRest {
                    props: Rc::from([]),
                    id: flow_common::reason::mk_id() as i32,
                    literal: false,
                    strictness_kind: cx.type_strictness_kind(),
                };
                flow_decomposition(cx, reason.dupe(), move |cx, tout| {
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t,
                        &|cx, env, trace, l| {
                            FlowJs::obj_rest_with_env(cx, env, trace, &reason2, l, &rest, tout)
                        },
                    )
                })
            }
            ConcrHintDecompositionInner::DecompPrivateProp(name, class_stack) => {
                let old_stack = {
                    let env = cx.environment_mut();
                    std::mem::replace(&mut env.class_stack, class_stack.clone())
                };
                let class_entries = type_env::get_class_entries(cx);
                let t2 = t.dupe();
                let reason2 = reason.dupe();
                let name2 = name.dupe();
                let result = flow_decomposition(cx, reason.dupe(), |cx, prop_t| {
                    let access = PrivateMemberAccess {
                        use_op: unknown_use(),
                        reason: reason2.dupe(),
                        name: name2,
                        class_bindings: class_entries.into(),
                        static_: false,
                        action: PrivateMemberAction::Get(prop_t.dupe()),
                    };
                    speculation_flow::resolved_lower_unsafe(
                        cx,
                        env,
                        &reason2,
                        &t2,
                        &|cx, env, trace, l| {
                            FlowJs::private_member_access_with_env(cx, env, trace, l, &access)
                        },
                    )?;
                    Ok::<(), FlowJsException>(())
                });
                let env = cx.environment_mut();
                env.class_stack = old_stack;
                result
            }
            ConcrHintDecompositionInner::DecompSentinelRefinement(checks) => {
                let elements: Vec<_> = checks.iter().collect();
                match elements.as_slice() {
                    [] => Ok(t.dupe()),
                    [first, rest @ ..] => {
                        let concrete_types =
                            FlowJs::possible_concrete_types_for_inspection_with_env(
                                cx, env, None, reason, &t,
                            )?;
                        match concrete_types.as_slice() {
                            [] => Ok(t.dupe()),
                            [_single] => Ok(t.dupe()),
                            _ => {
                                let mut predicate_of_check =
                                    |prop: &FlowSmolStr,
                                     literal_check: &SentinelRefinement|
                                     -> PredicateInner {
                                        let other_t = match literal_check {
                                            SentinelRefinement::SingletonBool(b) => {
                                                Type::new(TypeInner::DefT(
                                                    reason.dupe(),
                                                    DefT::new(DefTInner::SingletonBoolT {
                                                        from_annot: true,
                                                        value: *b,
                                                    }),
                                                ))
                                            }
                                            SentinelRefinement::SingletonNum(n) => {
                                                Type::new(TypeInner::DefT(
                                                    reason.dupe(),
                                                    DefT::new(DefTInner::SingletonNumT {
                                                        from_annot: true,
                                                        value: NumberLiteral(
                                                            *n,
                                                            FlowSmolStr::new(format!("{}", n)),
                                                        ),
                                                    }),
                                                ))
                                            }
                                            SentinelRefinement::SingletonStr(s) => {
                                                Type::new(TypeInner::DefT(
                                                    reason.dupe(),
                                                    DefT::new(DefTInner::SingletonStrT {
                                                        from_annot: true,
                                                        value: s.dupe(),
                                                    }),
                                                ))
                                            }
                                            SentinelRefinement::SingletonBigInt(n) => {
                                                Type::new(TypeInner::DefT(
                                                    reason.dupe(),
                                                    DefT::new(DefTInner::SingletonBigIntT {
                                                        from_annot: true,
                                                        value: BigIntLiteral(
                                                            Some(*n),
                                                            FlowSmolStr::new(format!("{}", n)),
                                                        ),
                                                    }),
                                                ))
                                            }
                                            SentinelRefinement::Member(member_reason) => {
                                                type_env::find_write(
                                                    cx,
                                                    DefLocType::ExpressionLoc,
                                                    member_reason.dupe(),
                                                )
                                            }
                                        };
                                        PredicateInner::BinaryP(
                                            BinaryTest::SentinelProp(Box::new((
                                                prop.dupe(),
                                                reason.loc().dupe(),
                                            ))),
                                            other_t,
                                        )
                                    };
                                let (first_prop, first_check) = first;
                                let mut pred = predicate_of_check(first_prop, first_check);
                                for (prop, check) in rest {
                                    pred = PredicateInner::AndP(
                                        Predicate::new(pred),
                                        Predicate::new(predicate_of_check(prop, check)),
                                    );
                                }
                                let predicate = Predicate::new(pred);
                                let (filtered, _) =
                                    crate::predicate_kit::run_predicate(cx, env, &t, &predicate)?;
                                Ok(filtered
                                    .union_opt(reason.dupe())
                                    .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason)))
                            }
                        }
                    }
                }
            }
            ConcrHintDecompositionInner::SimplifyCallee(callee_reason) => {
                Ok(type_util::union_of_ts(
                    callee_reason.dupe(),
                    simplify_callee(cx, env, callee_reason, &t)?,
                    Some(UnionKind::ResolvedKind),
                ))
            }
            ConcrHintDecompositionInner::InstantiateCallee(instantiation_hint) => {
                Ok(instantiate_callee(cx, env, opts, reason, &t, instantiation_hint)?.0)
            }
            ConcrHintDecompositionInner::InstantiateComponent(instantiation_hint) => Ok(
                instantiate_components(cx, env, opts, &t, instantiation_hint)?,
            ),
            ConcrHintDecompositionInner::DecompPromise => Ok(
                tvar_resolver::collect_and_fully_resolve_where(cx, reason.dupe(), |cx, tout| {
                    if !collect_decomposition(cx, env, reason, tout, true, |cx, inner_t| {
                        let promise_t = FlowJs::get_builtin_typeapp_with_env(
                            cx,
                            env,
                            reason,
                            None,
                            "Promise",
                            vec![inner_t.dupe()],
                        );
                        (t.dupe(), promise_t)
                    })? {
                        return Err(UnconstrainedTvarException.into());
                    }
                    tout.add(t.dupe());
                    Ok::<(), SandboxError>(())
                })?,
            ),
            ConcrHintDecompositionInner::DecompYield(async_)
            | ConcrHintDecompositionInner::DecompGeneratorReturn(async_) => {
                let iterable = if *async_ { "AsyncIterable" } else { "Iterable" };
                let is_yield = matches!(op, ConcrHintDecompositionInner::DecompYield(_));
                Ok(walk_decomposition(cx, env, reason, |cx, out_t| {
                    let any = || unsoundness::unresolved_any(reason.dupe());
                    let targs = if is_yield {
                        vec![out_t.dupe(), any(), any()]
                    } else {
                        vec![any(), out_t.dupe(), any()]
                    };
                    let iterable_t = FlowJs::get_builtin_typeapp_with_env(
                        cx, env, reason, None, iterable, targs,
                    );
                    (t.dupe(), iterable_t)
                })?)
            }
        }
    })
}

/// Adds to `tout` what the walk finds the marker must be equal to or a supertype of, for the
/// lower type that `mk` builds with it to be a subtype of the upper one: the lower bounds a type
/// variable in its place would get. Says whether there are any. With `speculative`, a member of
/// the lower type that does not fit the upper one gives nothing.
fn collect_decomposition<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    tout: &TypeCollector,
    speculative: bool,
    mk: impl FnOnce(&mut Context<'cx>, &Type) -> (Type, Type),
) -> Result<bool, FlowJsException> {
    let mk = |cx: &mut Context<'cx>, markers: &[Type]| mk(cx, &markers[0]);
    let bounds = if speculative {
        implicit_instantiation::bounds_of_speculative_subtyping(cx, env, reason, 1, mk)?
    } else {
        implicit_instantiation::bounds_of_subtyping(cx, env, None, reason, 1, mk)?
    };
    let mut found = false;
    for t in bounds.into_iter().flat_map(MarkerBounds::into_lowers) {
        found = true;
        tout.add(t);
    }
    Ok(found)
}

/// A tvar born resolved to what `collect_decomposition` collects. Without anything collected, the
/// decomposition fails, as it fails on a tvar without lower bounds.
fn walk_decomposition<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    mk: impl FnOnce(&mut Context<'cx>, &Type) -> (Type, Type),
) -> Result<Type, SandboxError> {
    let collector = TypeCollector::create();
    if !collect_decomposition(cx, env, reason, &collector, false, mk)? {
        return Err(UnconstrainedTvarException.into());
    }
    Ok(tvar_resolver::mk_fully_resolved_of_collector(
        cx,
        reason.dupe(),
        &collector,
    ))
}

fn fully_resolve_final_result<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: Type,
    kind: HintKind,
) -> Result<HintEvalResult, JobError> {
    if !flow_js_utils::tvar_visitors::has_placeholders(cx, &t) {
        return Ok(HintEvalResult::HintAvailable(t, kind));
    }
    let hint_env = env.signature_tvar_env();
    if let Some(concrete) = cx.run_in_hint_eval_mode(|cx| {
        in_sandbox_cx(cx, &t, |cx, t| {
            Ok(FlowJs::singleton_concrete_type_for_inspection_with_env(
                cx, &hint_env, reason, &t,
            )?)
        })
    })? && !flow_js_utils::tvar_visitors::has_placeholders(cx, &concrete)
    {
        return Ok(HintEvalResult::HintAvailable(concrete, kind));
    }
    flow_typing_debug::verbose::print_if_verbose_lazy(cx, None, None, None, || {
        vec![format!(
            "Encountered placeholder type: {}",
            flow_typing_debug::dump_t(Some(3), cx, &t),
        )]
    });
    Ok(HintEvalResult::EncounteredPlaceholder(t))
}

/// When a call with known `arg_count` (no spreads) targets a function (or union/intersection of
/// functions) whose rest parameter is a generalized tuple type (such as `[A, ...B[], C]`), compute
/// the contextual parameter type at `arg_index` by aligning trailing elements from `arg_count` (as
/// TypeScript's `getContextualTypeForElementExpression`). Returns `None` when no callable branch
/// uses a generalized tuple rest parameter at `arg_index`, letting callers use the standard path.
fn call_arg_hint_for_spread_tuple_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    callee_t: &Type,
    arg_index: usize,
    arg_count: usize,
) -> Result<Option<Type>, FlowJsException> {
    use flow_typing_type::type_::nominal::GenericTupleElement as G;

    fn collect_funs<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
        out: &mut Vec<Rc<FunType>>,
    ) -> Result<(), FlowJsException> {
        let ts = FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, t)?;
        for member in ts {
            match member.deref() {
                TypeInner::DefT(_, def) if let DefTInner::FunT(_, fun) = def.deref() => {
                    out.push(fun.dupe());
                }
                TypeInner::IntersectionT(_, rep) => {
                    for inter_member in rep.members_iter() {
                        collect_funs(cx, env, reason, inter_member, out)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    let mut funs = Vec::new();
    collect_funs(cx, env, reason, callee_t, &mut funs)?;
    if funs.is_empty() {
        return Ok(None);
    }

    let mut has_spread_tuple_rest = false;
    let mut results = Vec::new();
    for fun in &funs {
        let Some(FunRestParam(_, _, rest_t)) = &fun.rest_param else {
            if arg_index < fun.params.len() && arg_count <= fun.params.len() {
                let min_args = fun
                    .params
                    .iter()
                    .rposition(|p| !p.optional)
                    .map_or(0, |k| k + 1);
                if arg_count >= min_args {
                    results.push(fun.params[arg_index].t.dupe());
                }
            }
            continue;
        };
        let concrete_rest =
            FlowJs::possible_concrete_types_for_inspection_with_env(cx, env, None, reason, rest_t)?;
        let spread_tuple = match concrete_rest.as_slice() {
            [t] if let TypeInner::NominalT { nominal_type, .. } = t.deref()
                && let nominal::Id::StuckEval(
                    nominal::StuckEvalKind::StuckEvalForSpreadTupleType(data),
                ) = &nominal_type.nominal_id =>
            {
                Some((&data.elements, &nominal_type.nominal_type_args))
            }
            _ => None,
        };
        let Some((items, args)) = spread_tuple else {
            if arg_index < fun.params.len() {
                results.push(fun.params[arg_index].t.dupe());
            } else {
                let rel_i = arg_index - fun.params.len();
                let index_t = Type::new(TypeInner::DefT(
                    reason.dupe().replace_desc(None),
                    DefT::new(DefTInner::SingletonNumT {
                        from_annot: true,
                        value: NumberLiteral(rel_i as f64, rel_i.to_string().into()),
                    }),
                ));
                let elem = Type::new(TypeInner::EvalT {
                    type_: rest_t.dupe(),
                    defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                        unknown_use(),
                        reason.dupe(),
                        Rc::new(Destructor::ElementType {
                            index_type: index_t,
                        }),
                    )),
                    id: eval::Id::generate_id(),
                });
                results.push(elem);
            }
            continue;
        };
        if arg_index < fun.params.len() {
            results.push(fun.params[arg_index].t.dupe());
            continue;
        }
        has_spread_tuple_rest = true;
        let rel_i = arg_index - fun.params.len();
        let rel_len = arg_count.saturating_sub(fun.params.len());
        let min_req = items
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    G::Element {
                        optional: false,
                        ..
                    }
                )
            })
            .count();
        if rel_len < min_req {
            continue;
        }
        let num_start = items
            .iter()
            .position(|e| !matches!(e, G::Element { .. }))
            .unwrap_or(items.len());
        let num_end = items
            .iter()
            .rev()
            .take_while(|e| matches!(e, G::Element { .. }))
            .count();
        let chosen = if rel_i < num_start {
            args.get(rel_i).map(|(_, _, t, _)| t.dupe())
        } else if rel_len > rel_i && rel_len - rel_i <= num_end {
            args.get(items.len() - (rel_len - rel_i))
                .map(|(_, _, t, _)| t.dupe())
        } else {
            let mid_end = items.len().saturating_sub(num_end);
            let ts: Vec<Type> = items[num_start..mid_end]
                .iter()
                .zip(args[num_start..mid_end].iter())
                .map(|(item, (_, r, t, _))| match item {
                    G::Element { optional, .. } => type_util::slot_value_t(t, *optional),
                    G::Rest { .. } => t.dupe(),
                    G::Variadic { .. } => Type::new(TypeInner::EvalT {
                        type_: t.dupe(),
                        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                            unknown_use(),
                            r.dupe(),
                            Rc::new(Destructor::ElementType {
                                index_type: num_module_t::why(r.dupe()),
                            }),
                        )),
                        id: eval::Id::generate_id(),
                    }),
                })
                .collect();
            (!ts.is_empty()).then(|| type_util::union_of_ts(reason.dupe(), ts, None))
        };
        if let Some(t) = chosen {
            results.push(t);
        }
    }
    if !has_spread_tuple_rest || results.is_empty() {
        return Ok(None);
    }
    Ok(Some(type_util::union_of_ts(reason.dupe(), results, None)))
}

fn evaluate_hint_ops<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    reason: &Reason,
    t: Type,
    kind: HintKind,
    ops: Vec<(usize, ConcrHintDecomposition)>,
) -> Result<HintEvalResult, JobError> {
    fn loop_ops<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        opts: &HintOptions,
        reason: &Reason,
        mut t: Type,
        ops: &[(usize, ConcrHintDecomposition)],
    ) -> Result<Option<Type>, JobError> {
        let mut cached = true;
        let mut inferred = FlowOrdMap::new();
        let mut last_call_arg_count: Option<usize> = None;
        for (id, op) in ops {
            // A contextual instantiation also gives the types it infers for the type parameters
            // it keeps, which the decompositions after it read: none of them is cached.
            cached = cached
                && !(opts.instantiation == HintInstantiation::Contextual
                    && matches!(
                        op.inner(),
                        ConcrHintDecompositionInner::InstantiateCallee(_)
                    ));
            if !inferred.is_empty() {
                match in_sandbox_cx(cx, &t, |cx, t| {
                    Ok(instantiate_contextual_type(cx, env, reason, &inferred, &t)?)
                })? {
                    Some(t1) => t = t1,
                    None => return Ok(None),
                }
            }
            let call_arg_count = last_call_arg_count.take();
            let result = match op.inner() {
                ConcrHintDecompositionInner::InstantiateCallee(instantiation_hint)
                    if opts.instantiation == HintInstantiation::Contextual =>
                {
                    if instantiation_hint.spread_index.is_none() {
                        last_call_arg_count = Some(instantiation_hint.arg_count as usize);
                    }
                    let mut callee_inferred = FlowOrdMap::new();
                    let result = in_sandbox_cx(cx, &t, |cx, t| {
                        let (t, callee) =
                            instantiate_callee(cx, env, opts, reason, &t, instantiation_hint)?;
                        callee_inferred = callee;
                        Ok(t)
                    })?;
                    inferred = callee_inferred;
                    result
                }
                ConcrHintDecompositionInner::DecompFuncParam(_, i, None)
                    if let Some(arg_count) = call_arg_count
                        && let Some(param_t) =
                            in_sandbox_cx(
                                cx,
                                &t,
                                |cx, t| match call_arg_hint_for_spread_tuple_rest(
                                    cx,
                                    env,
                                    reason,
                                    &t,
                                    *i as usize,
                                    arg_count,
                                )? {
                                    Some(pt) => Ok(pt),
                                    None => Err(UnconstrainedTvarException.into()),
                                },
                            )? =>
                {
                    Some(param_t)
                }
                _ => {
                    if let ConcrHintDecompositionInner::InstantiateCallee(instantiation_hint) =
                        op.inner()
                        && instantiation_hint.spread_index.is_none()
                    {
                        last_call_arg_count = Some(instantiation_hint.arg_count as usize);
                    }
                    match cached
                        .then(|| cx.hint_eval_cache_find_opt(*id as i32, opts.instantiation))
                    {
                        Some(Some(result)) => result,
                        _ => {
                            let result =
                                type_of_hint_decomposition(cx, env, opts, op.inner(), reason, &t)?;
                            if cached {
                                cx.add_hint_eval_cache_entry(
                                    *id as i32,
                                    opts.instantiation,
                                    result.clone(),
                                );
                            }
                            result
                        }
                    }
                }
            };
            match result {
                Some(t1) => t = t1,
                None => return Ok(None),
            }
        }
        Ok(Some(t))
    }

    // We evaluate the decompositions in synthesis mode, but fully resolve the final result in
    // checking mode, so that any unresolved tvars in the midddle won't fail the evaluation, but
    // unsolved tvars in the final result will fail the evaluation.
    let hint_env = env.signature_tvar_env();
    let result = match opts.instantiation {
        // The hint of a function's return ends with its `DecompFuncReturn`, giving the contextual
        // return type, then with `DecompPromise` for an async function, which unwraps it as
        // TypeScript's `unwrapReturnType`: neither result is instantiated.
        HintInstantiation::Contextual
            if let Some(i) = ops.iter().rposition(|(_, op)| {
                matches!(op.inner(), ConcrHintDecompositionInner::DecompFuncReturn(_))
            }) =>
        {
            let (contextual, unwrap) = ops.split_at(i + 1);
            match cx
                .run_in_hint_eval_mode(|cx| loop_ops(cx, &hint_env, opts, reason, t, contextual))?
            {
                Some(t) => {
                    cx.run_in_hint_eval_mode(|cx| loop_ops(cx, &hint_env, opts, reason, t, unwrap))?
                }
                None => None,
            }
        }
        _ => cx.run_in_hint_eval_mode(|cx| loop_ops(cx, &hint_env, opts, reason, t, &ops))?,
    };
    match result {
        None => Ok(HintEvalResult::DecompositionError),
        Some(t) => fully_resolve_final_result(cx, env, reason, t, kind),
    }
}

fn evaluate_hint_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    reason: &Reason,
    hint: ConcrHint,
) -> Result<HintEvalResult, JobError> {
    if opts.expected_only {
        match &hint {
            Hint::HintPlaceholder
            | Hint::HintT(_, HintKind::BestEffortHint)
            | Hint::HintDecomp(_, _, HintKind::BestEffortHint) => {
                return Ok(HintEvalResult::DecompositionError);
            }
            _ => {}
        }
    }
    Ok(match hint {
        Hint::HintPlaceholder => HintEvalResult::HintAvailable(
            any_t::annot(flow_common::reason::mk_reason(None, ALoc::default())),
            HintKind::ExpectedTypeHint,
        ),
        Hint::HintT(t, kind) => fully_resolve_final_result(cx, env, reason, t?, kind)?,
        Hint::HintDecomp(ops, t, kind) => {
            let ops_vec = ops.into_vec();
            evaluate_hint_ops(cx, env, opts, reason, t?, kind, ops_vec)?
        }
    })
}

fn evaluate_hints_inner<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    opts: &HintOptions,
    reason: &Reason,
    hints: Vec<ConcrHint>,
) -> Result<HintEvalResult, JobError> {
    let mut result = HintEvalResult::NoHint;
    for hint in hints {
        match evaluate_hint_inner(cx, env, opts, reason, hint)? {
            HintEvalResult::HintAvailable(t, kind) => {
                result = HintEvalResult::HintAvailable(t, kind);
                break;
            }
            r => {
                result = r;
            }
        }
    }
    Ok(result)
}

pub fn evaluate_hint<'cx>(
    cx: &mut Context<'cx>,
    expected_only: bool,
    skip_optional: Option<bool>,
    reason: &Reason,
    hint: ConcrHint,
) -> Result<HintEvalResult, JobError> {
    evaluate_hint_with_env(
        cx,
        &FlowJsEnv::entry(),
        expected_only,
        skip_optional,
        reason,
        hint,
    )
}

fn evaluate_hint_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    expected_only: bool,
    skip_optional: Option<bool>,
    reason: &Reason,
    hint: ConcrHint,
) -> Result<HintEvalResult, JobError> {
    let opts = HintOptions {
        expected_only,
        instantiation: HintInstantiation::Implicit,
        skip_optional: skip_optional.unwrap_or(false),
    };
    evaluate_hint_inner(cx, env, &opts, reason, hint)
}

pub fn evaluate_hints<'cx>(
    cx: &mut Context<'cx>,
    expected_only: bool,
    implicit_instantiation: bool,
    skip_optional: Option<bool>,
    reason: &Reason,
    hints: Vec<ConcrHint>,
) -> Result<HintEvalResult, JobError> {
    evaluate_hints_with_env(
        cx,
        &FlowJsEnv::entry(),
        expected_only,
        implicit_instantiation,
        skip_optional,
        reason,
        hints,
    )
}

fn evaluate_hints_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    expected_only: bool,
    implicit_instantiation: bool,
    skip_optional: Option<bool>,
    reason: &Reason,
    hints: Vec<ConcrHint>,
) -> Result<HintEvalResult, JobError> {
    let opts = HintOptions {
        expected_only,
        instantiation: if implicit_instantiation {
            HintInstantiation::Implicit
        } else {
            HintInstantiation::Contextual
        },
        skip_optional: skip_optional.unwrap_or(false),
    };
    evaluate_hints_inner(cx, env, &opts, reason, hints)
}
