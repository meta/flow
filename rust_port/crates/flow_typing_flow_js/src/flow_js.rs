/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! This module describes the subtyping algorithm that forms the core of
//! typechecking. The algorithm (in its basic form) is described in Francois
//! Pottier's thesis. The main data structures maintained by the algorithm are:
//! (1) for every type variable, which type variables form its lower and upper
//! bounds (i.e., flow in and out of the type variable); and (2) for every type
//! variable, which concrete types form its lower and upper bounds. Every new
//! subtyping constraint added to the system is deconstructed into its subparts,
//! until basic flows between type variables and other type variables or concrete
//! types remain; these flows are then viewed as links in a chain, bringing
//! together further concrete types and type variables to participate in
//! subtyping. This process continues till a fixpoint is reached---which itself
//! is guaranteed to exist, and is usually reached in very few steps.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::subst_name;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_context::Narrowing;
use flow_typing_errors::error_message::EInvariantSubtypingWithUseOpData;
use flow_typing_errors::error_message::EnumErrorKind;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::InternalError;
use flow_typing_errors::error_message::UpperKind;
use flow_typing_errors::intermediate_error_types::ExpectedModulePurpose;
use flow_typing_errors::intermediate_error_types::ExplanationWithLazyParts;
use flow_typing_errors::intermediate_error_types::PropPolarityMismatchObject;
use flow_typing_flow_common::concrete_type_eq;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::UnionOptimizationGuardResult;
use flow_typing_flow_common::flow_js_utils::callee_recorder;
use flow_typing_flow_common::flow_js_utils::enum_proto;
use flow_typing_flow_common::flow_js_utils::instantiation_kit::TypeArgCheck;
use flow_typing_flow_common::flow_js_utils::use_op_of_lookup_action;
use flow_typing_flow_common::instantiation_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::type_app_expansion;
use flow_typing_generics::GenericId;
use flow_typing_type::type_::AnyErrorKind;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::BoundStrategy;
use flow_typing_type::type_::CallAction;
use flow_typing_type::type_::CallArg;
use flow_typing_type::type_::CallArgInner;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::CanonicalRendersForm;
use flow_typing_type::type_::ChainUpper;
use flow_typing_type::type_::ClassBinding;
use flow_typing_type::type_::ConcretizationKind;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::Construct;
use flow_typing_type::type_::Cont;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::DerivedType;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::DroType;
use flow_typing_type::type_::ElemAction;
use flow_typing_type::type_::EnumInfo;
use flow_typing_type::type_::EnumInfoInner;
use flow_typing_type::type_::FieldData;
use flow_typing_type::type_::Flags;
use flow_typing_type::type_::FrameUseOp;
use flow_typing_type::type_::FunParam;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::FuncallType;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::GetPropTData;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstTypeInner;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::InstanceTInner;
use flow_typing_type::type_::IntersectionStrategy;
use flow_typing_type::type_::LazyHintT;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::LookupAction;
use flow_typing_type::type_::LookupData;
use flow_typing_type::type_::LookupKind;
use flow_typing_type::type_::LookupPropsForSubtypingData;
use flow_typing_type::type_::MappedTypeHomomorphicFlag;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::MethodCallType;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::ObjRest;
use flow_typing_type::type_::ObjType;
use flow_typing_type::type_::OptionalIndexedAccessIndex;
use flow_typing_type::type_::PlaceholderTData;
use flow_typing_type::type_::PolyStrategy;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::PrivateMemberAccess;
use flow_typing_type::type_::PrivateMemberAction;
use flow_typing_type::type_::PropRef;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::PropertySource;
use flow_typing_type::type_::PropertyType;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactDro;
use flow_typing_type::type_::ReactEffectType;
use flow_typing_type::type_::ReadPropData;
use flow_typing_type::type_::RendersVariant;
use flow_typing_type::type_::ResolveSpreadType;
use flow_typing_type::type_::ResolvedParam;
use flow_typing_type::type_::RootUseOp;
use flow_typing_type::type_::Selector;
use flow_typing_type::type_::SetMode;
use flow_typing_type::type_::SetPropData;
use flow_typing_type::type_::Specialization;
use flow_typing_type::type_::SpreadResolve;
use flow_typing_type::type_::Targ;
use flow_typing_type::type_::ThisTypeAppKind;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleElement;
use flow_typing_type::type_::TupleView;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeMap;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::TypeParamInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeTKind;
use flow_typing_type::type_::UnifyCause;
use flow_typing_type::type_::UnionStrategy;
use flow_typing_type::type_::UnresolvedParam;
use flow_typing_type::type_::UnsoundnessKind;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::ValueConcretizeOptions;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::VirtualRootUseOp;
use flow_typing_type::type_::VirtualUseOp;
use flow_typing_type::type_::VirtualUseOpInner;
use flow_typing_type::type_::WriteCtx;
use flow_typing_type::type_::WritePropData;
use flow_typing_type::type_::annot;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::call_of_method_app;
use flow_typing_type::type_::concretize_seen;
use flow_typing_type::type_::constraint;
use flow_typing_type::type_::drop_generic;
use flow_typing_type::type_::dummy_static;
use flow_typing_type::type_::elemt_of_arrtype;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::global_this;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::mk_boundfunctiontype;
use flow_typing_type::type_::name_of_propref;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::null;
use flow_typing_type::type_::num_module_t;
use flow_typing_type::type_::object;
use flow_typing_type::type_::poly;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::react;
use flow_typing_type::type_::root_of_use_op;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::type_collector;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::unsoundness;
use flow_typing_type::type_::void;
use flow_typing_type::type_util;
use flow_typing_type::type_util::loc_of_t;
use flow_typing_type::type_util::mk_named_prop;
use flow_typing_type::type_util::reason_of_propref;
use flow_typing_type::type_util::reason_of_t;
use flow_typing_type::type_util::this_for_unification;
use flow_typing_type::type_util::tuple_ts_of_elements;
use flow_typing_visitors::type_visitor::TypeVisitor;
use flow_utils_concurrency::job_error::JobError;
use vec1::Vec1;

use crate::implicit_instantiation;
use crate::object_kit;
use crate::react_kit;
use crate::subtyping_kit;
use crate::tvar_resolver;

mod any_helpers;
pub(crate) mod const_fold_expansion;
mod constraint_helpers;
mod dispatch;
pub use dispatch::FlowOut;
mod enum_helpers;
mod eval_helpers;
mod get_prop_helpers;
pub(crate) use get_prop_helpers::prop_typo_suggestion_for_name;
mod helpers;
pub(crate) use helpers::Concretizer;
pub use helpers::add_lower_bound;
pub(crate) use helpers::inspect;
pub(crate) use helpers::inspect_reached;
pub(crate) use helpers::leaves_bounded;
pub(crate) use helpers::mk_react_dro;
pub(crate) use helpers::with_intersection_this;
mod inheritance_helpers;
mod instantiation_helpers;
pub(crate) mod multi_arg_helpers;
mod object_kit_helpers;
mod recursion_check;
mod unification_helpers;

/// How many times one stuck evaluation may be flowing its upper bound at once, counting the
/// innermost: TypeScript's depth for a type it relates through its constraint
/// (`isDeeplyNestedType`).
const MAX_STUCK_BOUND_NESTING: usize = 10;

/// Outcome of [`FlowJs::try_eval_destructor`].
pub enum TryEvalDestructor {
    Evaluated(Type, FlowJsEnv),
    Cycle,
    LimitExceeded,
    Failed,
}

pub struct FlowJs;

impl FlowJs {
    /// Flows the values of one slot into another. An optional slot holds `undefined` anyway, so
    /// only the type of the first slot is checked against it, and a slot of the same type fits.
    pub(super) fn flow_slot_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        slot1: (&Type, bool),
        slot2: (&Type, bool),
    ) -> Result<(), FlowJsException> {
        helpers::flow_slot(cx, env, trace, use_op, slot1, slot2)
    }

    fn flow_p_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        lower: PropPolarityMismatchObject<&Type, ALoc>,
        upper: PropPolarityMismatchObject<&Type, ALoc>,
        propref: &PropRef,
        prop1: &PropertyType,
        prop2: &PropertyType,
    ) -> Result<(), FlowJsException> {
        helpers::flow_p(cx, env, use_op, lower, upper, propref, (prop1, prop2))
    }

    pub fn flow_t_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        t1: &Type,
        t2: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::flow_t(cx, env, use_op, (t1, t2))
    }

    pub(super) fn flow_to_repositioned_upper_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        reason: &Reason,
        use_desc: bool,
        use_op: UseOp,
        l: &Type,
        t: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::flow_to_resolved_upper(cx, env, trace, reason, use_desc, use_op, l, t)
    }

    /// Looks the property of the lookup `data` up in `obj` and the prototype chains it inherits
    /// from (see `dispatch::lookup`).
    pub(super) fn lookup_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        obj: &Type,
        data: &LookupData,
    ) -> Result<(), FlowJsException> {
        dispatch::lookup(cx, env, trace, obj, data)
    }

    pub(super) fn rec_flow_t_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        t1: &Type,
        t2: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::rec_flow_t(cx, env, trace, use_op, (t1, t2))
    }

    pub(super) fn rec_unify_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        unify_cause: UnifyCause,
        unify_any: Option<bool>,
        t1: &Type,
        t2: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::rec_unify(cx, env, trace, use_op, unify_cause, unify_any, t1, t2)
    }

    fn unify_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: Option<UseOp>,
        unify_cause: UnifyCause,
        t1: &Type,
        t2: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::unify(cx, env, use_op, unify_cause, t1, t2)
    }

    /// Unifies two slots, each given as its declared type and whether it is optional.
    pub(super) fn unify_slots_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        unify_cause: UnifyCause,
        slot1: (&Type, bool),
        slot2: (&Type, bool),
    ) -> Result<(), FlowJsException> {
        let trace = match trace {
            None => DepthTrace::unit_trace(),
            Some(trace) => DepthTrace::rec_trace(trace),
        };
        unification_helpers::unify_slots(cx, env, trace, use_op, unify_cause, slot1, slot2)
    }

    /// Speculatively unifies two slots, failing with `SpeculationSingletonError`.
    pub(super) fn try_unify_slots_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        slot1: (&Type, bool),
        use_op: UseOp,
        slot2: (&Type, bool),
    ) -> Result<(), FlowJsException> {
        unification_helpers::try_unify_slots(cx, env, trace, slot1, use_op, slot2)
    }

    pub(super) fn filter_optional_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<type_collector::TypeCollector, FlowJsException> {
        helpers::filter_optional(cx, env, trace, reason, t)
    }

    pub(super) fn mk_typeapp_instance_annot_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        from_value: bool,
        use_desc: Option<bool>,
        t: &Type,
        targs: Rc<[Type]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<Type, FlowJsException> {
        helpers::mk_typeapp_instance_annot(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            from_value,
            use_desc,
            t,
            targs,
            strictness_kind,
        )
    }

    pub(super) fn mk_typeapp_instance_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        from_value: bool,
        t: &Type,
        targs: Rc<[Type]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<Type, FlowJsException> {
        helpers::mk_typeapp_instance(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            from_value,
            t,
            targs,
            strictness_kind,
        )
    }

    // Builtins methods
    pub fn get_builtin_type_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        use_desc: Option<bool>,
        name: &str,
    ) -> Result<Type, FlowJsException> {
        helpers::get_builtin_type(cx, env, trace, reason, use_desc, name)
    }

    pub(super) fn get_builtin_react_type_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        use_desc: Option<bool>,
        purpose: ExpectedModulePurpose,
    ) -> Result<Type, FlowJsException> {
        helpers::get_builtin_react_type(cx, env, trace, reason, use_desc, purpose)
    }

    pub(super) fn exit_renders_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        renders_reason: &Reason,
        t: &Type,
        use_op: &UseOp,
        u: &Type,
    ) -> Result<(), FlowJsException> {
        helpers::exit_renders(
            cx,
            env,
            trace,
            renders_reason,
            t,
            any_helpers::any_short_circuits_into(u),
            move |cx, env, trace, l| helpers::rec_flow_t(cx, env, trace, use_op.dupe(), (l, u)),
        )
    }

    pub fn get_builtin_typeapp_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        use_desc: Option<bool>,
        name: &str,
        targs: Vec<Type>,
    ) -> Type {
        helpers::get_builtin_typeapp(cx, env, reason, use_desc, name, targs)
    }

    pub(super) fn get_builtin_react_typeapp_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        use_desc: Option<bool>,
        purpose: ExpectedModulePurpose,
        targs: Vec<Type>,
    ) -> Result<Type, FlowJsException> {
        helpers::get_builtin_react_typeapp(cx, env, trace, reason, use_desc, purpose, targs)
    }

    pub(crate) fn perform_read_prop_action<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: VirtualUseOp<ALoc>,
        propref: &PropRef,
        property_type: &PropertyType,
        reason: &Reason,
        dro: Option<(ALoc, DroType)>,
        tout: &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException> {
        let react_dro = dro.map(|(loc, dro_type)| ReactDro(loc, dro_type));
        (flow_js_utils::get_prop_t_kit::perform_read_prop_action::<FlowJs>(
            cx,
            env,
            &trace,
            use_op,
            propref,
            property_type.clone(),
            reason,
            &react_dro,
        )?)(cx, tout.dupe())
    }

    // Subtyping methods
    pub fn speculative_subtyping_succeeds_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t1: &Type,
        t2: &Type,
    ) -> Result<bool, JobError> {
        helpers::speculative_subtyping_succeeds_non_speculating(cx, env, t1, t2)
    }

    pub fn speculative_subtyping_succeeds_with_flow_errors<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t1: &Type,
        t2: &Type,
    ) -> Result<bool, FlowJsException> {
        helpers::speculative_subtyping_succeeds(cx, env, t1, t2)
    }

    /// Whether two occurrences of a nominal type have the same type arguments, which identify a
    /// stuck conditional type met again in its own upper bound.
    pub fn same_nominal_type_args<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        a: &NominalType,
        b: &NominalType,
    ) -> bool {
        (a.nominal_type_args.iter())
            .zip(b.nominal_type_args.iter())
            .all(|((_, _, t1, _), (_, _, t2, _))| concrete_type_eq::eq_with_env(cx, env, t1, t2))
    }

    /// Runs `flow`, which flows the upper bound of `l` in its place into the use or operation
    /// `mk_narrowing` makes, unless `l` is a stuck conditional type and a stuck evaluation of the
    /// same conditional type with the same type arguments is already flowing its upper bound into
    /// the same one, which then holds for `l` too, or unless `l` is a stuck conditional type or a
    /// reference to a running evaluation that is deeply nested: the same evaluation of the same
    /// types is already flowing its upper bound `MAX_STUCK_BOUND_NESTING - 1` times, so `l` is a
    /// recursive type met again within its own upper bound, which a use expands without end. The
    /// use then holds for `l`, as TypeScript assumes a relation holds for a deeply nested type
    /// (`isDeeplyNestedType`). A stuck conditional type is identified by its type arguments too,
    /// as Flow's stuck evaluations have no counterpart of TypeScript's conditional type
    /// declaration (`root`); a reference to a running evaluation by the evaluation's id, which
    /// identifies the types it evaluates. Other stuck evaluations hold themselves only through one
    /// of these.
    pub fn flow_upper_bound_unless_cycle<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        l: &Type,
        mk_narrowing: impl FnOnce() -> Narrowing,
        flow: impl FnOnce(&mut Context<'cx>) -> Result<(), FlowJsException>,
    ) -> Result<(), FlowJsException> {
        match l.deref() {
            TypeInner::NominalT { nominal_type, .. }
                if matches!(
                    nominal_type.nominal_id,
                    nominal::Id::StuckEval(
                        nominal::StuckEvalKind::StuckEvalForConditionalType { .. }
                            | nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_)
                    )
                ) =>
            {
                Self::flow_upper_bound_of_recursive_unless_cycle(
                    cx,
                    env,
                    nominal_type,
                    Box::new(mk_narrowing),
                    Box::new(flow),
                )
            }
            _ => flow(cx),
        }
    }

    /// `flow_upper_bound_unless_cycle` for a stuck conditional type or a reference to a running
    /// evaluation, kept out of line so that the flows of other types inline only the check of the
    /// kind.
    #[inline(never)]
    fn flow_upper_bound_of_recursive_unless_cycle<'cx, 'a>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        nominal_type: &Rc<NominalType>,
        mk_narrowing: Box<dyn FnOnce() -> Narrowing + 'a>,
        flow: Box<dyn FnOnce(&mut Context<'cx>) -> Result<(), FlowJsException> + 'a>,
    ) -> Result<(), FlowJsException> {
        match &nominal_type.nominal_id {
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForConditionalType {
                ..
            }) => {
                let u = match mk_narrowing() {
                    Narrowing::Use(use_op, t) => {
                        Narrowing::Use(flow_cache::flow_constraint::toplevel_use_op(&use_op), t)
                    }
                    Narrowing::Concretize(u) => Narrowing::Concretize(Rc::new(
                        flow_cache::flow_constraint::key_of_use_t(&u),
                    )),
                    narrowing => narrowing,
                };
                let same_args = |cx: &mut Context<'cx>, prev: &NominalType| {
                    Self::same_nominal_type_args(cx, env, prev, nominal_type)
                };
                let same_conditional: Vec<(Rc<NominalType>, bool)> =
                    (cx.stuck_bound_flows().iter())
                        .filter(|(prev, _)| prev.nominal_id == nominal_type.nominal_id)
                        .map(|(prev, prev_u)| (prev.dupe(), *prev_u == u))
                        .collect();
                if (same_conditional.iter())
                    .any(|(prev, same_use)| *same_use && same_args(cx, prev))
                {
                    return Ok(());
                }
                // Only a conditional type flowing its bound that many times can be nested that
                // deeply with the same type arguments.
                if 1 + same_conditional.len() >= MAX_STUCK_BOUND_NESTING
                    && 1 + (same_conditional.iter())
                        .filter(|(prev, _)| same_args(cx, prev))
                        .count()
                        >= MAX_STUCK_BOUND_NESTING
                {
                    return Ok(());
                }
                cx.stuck_bound_flows_mut().push((nominal_type.dupe(), u));
                let result = flow(cx);
                cx.stuck_bound_flows_mut().pop();
                result
            }
            nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(
                evaluation,
            )) => {
                let (id, _) = &**evaluation;
                let nesting = cx.running_bound_flows().get(id).copied().unwrap_or(0);
                if 1 + nesting >= MAX_STUCK_BOUND_NESTING {
                    return Ok(());
                }
                cx.running_bound_flows_mut().insert(id.dupe(), nesting + 1);
                let result = flow(cx);
                if nesting == 0 {
                    cx.running_bound_flows_mut().remove(id);
                } else {
                    cx.running_bound_flows_mut().insert(id.dupe(), nesting);
                }
                result
            }
            _ => flow(cx),
        }
    }

    pub(super) fn possible_concrete_types_for_optional_chain_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_optional_chain(cx, env, trace, reason, t)
    }

    pub fn possible_concrete_types_for_inspection_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_inspection(cx, env, trace, reason, t)
    }

    pub fn is_non_exhaustive<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
    ) -> Result<bool, FlowJsException> {
        helpers::is_non_exhaustive(cx, env, t)
    }

    pub fn reached_concrete_types_for_inspection_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
        inspect_reached(cx, env, trace, reason, t, &FlowJs)
    }

    pub fn possible_concrete_types_for_extends_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_extends(cx, env, trace, reason, t)
    }

    pub(super) fn resolve_union_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        rep: &union_rep::UnionRep,
    ) -> Result<(Type, Option<ALoc>), FlowJsException> {
        helpers::resolve_union_rep(cx, env, trace, reason, rep)
    }

    pub fn possible_concrete_types_for_enum_exhaustive_check_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_enum_exhaustive_check(cx, env, None, reason, t)
    }

    pub fn possible_concrete_types_for_operators_checking_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_operators_checking(cx, env, trace, reason, t)
    }

    pub fn possible_concrete_types_for_object_assign<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_object_assign(cx, env, None, reason, t)
    }

    pub fn possible_concrete_types_for_mixin_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_mixin(cx, env, None, reason, t)
    }

    pub fn possible_concrete_types_for_object_values<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_object_values(cx, env, None, use_op, reason, t)
    }

    fn possible_concrete_types_keep_poly_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_keep_poly(cx, env, None, reason, t)
    }

    /// The same boundary as sealing a generic: keep unions, intersections, opaque types and
    /// `empty` as they are, together with the environment and trace where they were reached.
    pub(super) fn reached_concrete_types_for_seal_generic_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<flow_typing_flow_js_env::Reached>, FlowJsException> {
        helpers::reached_concrete_types(
            ConcretizationKind::Value(
                ValueConcretizeOptions::WHOLE
                    .with_unions(UnionStrategy::SplitOptionalOnly)
                    .with_poly(PolyStrategy::KeepPoly),
            ),
            cx,
            env,
            Some(trace),
            reason,
            t,
            &FlowJs,
        )
    }

    pub(super) fn possible_concrete_types_for_default_props_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_default_props(cx, env, trace, reason, t)
    }

    pub(crate) fn object_spread_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        target: &object::spread::Target,
        state: object::spread::State,
        t: &Type,
        tout: &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException> {
        match object_kit::spread_with_env(
            cx,
            env,
            DepthTrace::dummy_trace(),
            use_op.dupe(),
            reason,
            target,
            state,
            t,
            tout,
        ) {
            Ok(()) => Ok(()),
            Err(FlowJsException::LimitExceeded) => {
                let rl = reason_of_t(t).dupe();
                let ru =
                    flow_js_utils::primary_reason_of_use_op(&use_op).unwrap_or_else(|| rl.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
                helpers::add_recursion_limit_error(cx, env, loc, Some(use_op))
            }
            Err(e) => Err(e),
        }
    }

    fn possible_concrete_types_for_computed_object_keys_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_computed_object_keys(cx, env, None, reason, t)
    }

    pub fn get_statics_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason_op: &Reason,
        instance: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::get_statics(cx, env, trace, use_op, reason_op, instance)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of a key set operation and of the use its keys go into"
    )]
    pub fn get_keys_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason_op: &Reason,
        use_op: &UseOp,
        t: &Type,
        keys_use_op: Option<&UseOp>,
        keys: &FlowOut<'_, 'cx>,
        include_symbols: bool,
    ) -> Result<(), FlowJsException> {
        dispatch::get_keys(
            cx,
            env,
            trace,
            reason_op,
            use_op,
            t,
            keys_use_op,
            keys,
            include_symbols,
        )
    }

    pub(crate) fn has_own_prop_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        reason_op: &Reason,
        t: &Type,
        key: &Type,
    ) -> Result<(), FlowJsException> {
        dispatch::has_own_prop(cx, env, trace, use_op, reason_op, t, key)
    }

    pub fn react_kit_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason_op: &Reason,
        component: &Type,
        tool: &react::Tool<Cx>,
    ) -> Result<(), FlowJsException> {
        dispatch::react_kit(cx, env, trace, use_op, reason_op, component, tool)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of an object kit operation"
    )]
    pub fn object_kit_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason: &Reason,
        resolve_tool: &object::ResolveTool,
        tool: &object::Tool,
        t: &Type,
        tout: &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException> {
        object_kit_helpers::object_kit(cx, env, trace, use_op, reason, resolve_tool, tool, t, tout)
    }

    pub fn arr_rest_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason: &Reason,
        index: i32,
        literal: bool,
        t: &Type,
        tout: &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException> {
        multi_arg_helpers::arr_rest(cx, env, trace, use_op, reason, index, literal, t, tout)
    }

    pub fn elem_access_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: &UseOp,
        reason: &Reason,
        key_loc: Option<&ALoc>,
        key: &Type,
        obj: &Type,
        action: &ElemAction<Cx>,
    ) -> Result<(), FlowJsException> {
        dispatch::elem_access(cx, env, trace, use_op, reason, key_loc, key, obj, action)
    }

    pub fn call_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        call: &CallTData<Cx>,
        callee: &Type,
    ) -> Result<(), FlowJsException> {
        dispatch::call(cx, env, trace, call, callee)
    }

    pub fn method_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        obj: &Type,
        data: &MethodTData<Cx>,
    ) -> Result<(), FlowJsException> {
        dispatch::method(cx, env, trace, obj, data)
    }

    pub fn get_prop_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        obj: &Type,
        data: &GetPropTData<Cx>,
    ) -> Result<(), FlowJsException> {
        dispatch::get_prop(cx, env, trace, obj, data)
    }

    /// Calls `l`, accesses its element or one of its private members, reads its property, in a
    /// conditional test or not, writes its property, or calls its method.
    pub(crate) fn flow_chain_upper_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        l: &Type,
        upper: &ChainUpper<Cx>,
    ) -> Result<(), FlowJsException> {
        match upper {
            ChainUpper::Call(call) => dispatch::call(cx, env, None, call, l),
            ChainUpper::Elem {
                use_op,
                reason,
                key_loc,
                key,
                action,
            } => {
                dispatch::elem_access(cx, env, None, use_op, reason, Some(key_loc), key, l, action)
            }
            ChainUpper::PrivateMember(access) => {
                get_prop_helpers::private_member_access(cx, env, None, l, access)
            }
            ChainUpper::TestProp(data) => dispatch::test_prop(cx, env, None, l, data),
            ChainUpper::SetProp(data) => dispatch::set_prop(cx, env, None, l, data),
            ChainUpper::Method(data) => dispatch::method(cx, env, None, l, data),
            ChainUpper::GetProp(data) => dispatch::get_prop(cx, env, None, l, data),
        }
    }

    pub fn private_member_access_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        obj: &Type,
        access: &PrivateMemberAccess<Cx>,
    ) -> Result<(), FlowJsException> {
        get_prop_helpers::private_member_access(cx, env, trace, obj, access)
    }

    pub fn obj_rest_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        reason_op: &Reason,
        t: &Type,
        rest: &ObjRest,
        tout: &type_collector::TypeCollector,
    ) -> Result<(), FlowJsException> {
        helpers::obj_rest(cx, env, trace, reason_op, t, rest, tout)
    }

    pub fn construct_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        class_: &Type,
        ctor: &Construct<Cx>,
    ) -> Result<(), FlowJsException> {
        dispatch::construct(cx, env, trace, class_, ctor)
    }

    pub(super) fn compare_type_apps_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        lower: &TypeAppTData,
        upper: &TypeAppTData,
    ) -> Result<(), FlowJsException> {
        dispatch::compare_type_apps(cx, env, trace, use_op, lower, upper)
    }

    pub(super) fn multiflow_subtype_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: VirtualUseOp<ALoc>,
        reason: &Reason,
        call_args: &[CallArg],
        funtype: &FunType,
    ) -> Result<(), FlowJsException> {
        multi_arg_helpers::multiflow_subtype(cx, env, trace, use_op, reason, call_args, funtype)
    }

    pub(super) fn flow_type_args_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason1: &Reason,
        reason2: &Reason,
        targs1: Rc<[(SubstName, Reason, Type, Option<Polarity>)]>,
        targs2: Rc<[(SubstName, Reason, Type, Option<Polarity>)]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<(), FlowJsException> {
        inheritance_helpers::flow_type_args(
            cx,
            env,
            trace,
            use_op,
            reason1,
            reason2,
            targs1,
            targs2,
            strictness_kind,
        )
    }

    pub(super) fn check_implements_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        interface: &Type,
        implementor: &Type,
    ) -> Result<(), FlowJsException> {
        inheritance_helpers::check_implements(cx, env, trace, use_op, interface, implementor)
    }

    /// Checks `lower` against the instance `upper` of a class or an interface by searching the
    /// prototype chain of `t`, `lower` or what it inherits from.
    pub fn check_extends_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        t: &Type,
        lower: &Type,
        upper: &Type,
    ) -> Result<(), FlowJsException> {
        inheritance_helpers::check_extends(cx, env, trace, use_op, t, lower, upper)
    }

    /// Externally visible check that `implementor` implements the interface `interface`.
    /// Traps runaway recursion.
    pub fn check_implements<'cx>(
        cx: &mut Context<'cx>,
        use_op: &UseOp,
        interface: &Type,
        implementor: &Type,
    ) -> Result<(), FlowJsException> {
        let env = FlowJsEnv::entry();
        match inheritance_helpers::check_implements(
            cx,
            &env,
            DepthTrace::dummy_trace(),
            use_op,
            interface,
            implementor,
        ) {
            Ok(()) => Ok(()),
            Err(FlowJsException::LimitExceeded) => {
                let reason = type_util::reason_of_t(interface);
                let use_op_reason = flow_js_utils::primary_reason_of_use_op(use_op)
                    .unwrap_or_else(|| reason.dupe());
                let loc = helpers::pick_recursion_limit_loc(cx, reason, &use_op_reason);
                helpers::add_recursion_limit_error(cx, &env, loc, Some(use_op.dupe()))
            }
            Err(e) => Err(e),
        }
    }

    pub(super) fn instantiate_this_class_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        reason_op: &Reason,
        reason_tapp: &Reason,
        this_t: &Type,
        targs: Option<Rc<[Type]>>,
        t: &Type,
        kind: ThisTypeAppKind,
        cont: &Cont,
    ) -> Result<(), FlowJsException> {
        instantiation_helpers::instantiate_this_class(
            cx,
            env,
            trace,
            reason_op,
            reason_tapp,
            this_t,
            targs,
            t,
            kind,
            cont,
            &|cx, env, trace, t| helpers::continue_(cx, env, trace, t, cont, &FlowJs),
        )
    }

    pub(super) fn instantiate_poly_with_targs_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        unify_bounds: Option<bool>,
        poly_t: (ALoc, Vec1<TypeParam>, Type),
        targs: Vec<(Type, Option<ALoc>)>,
    ) -> Result<(Type, Vec<(Type, SubstName)>), FlowJsException> {
        let check = if unify_bounds.unwrap_or(false) {
            TypeArgCheck::Unify
        } else {
            TypeArgCheck::Subtype
        };
        let (tparams_loc, xs, t) = poly_t;
        flow_js_utils::instantiation_kit::instantiate_poly_with_targs::<FlowJs>(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            check,
            tparams_loc,
            &xs,
            t,
            targs,
        )
    }

    pub fn instantiate_poly_call_or_new<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        poly_info: (Reason, ALoc, Vec1<TypeParam>, Type),
        call_info: (UseOp, Reason, Option<Rc<[Targ]>>, LazyHintT<Cx>),
        implicit_check: &dyn Fn() -> flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck,
    ) -> Result<Type, FlowJsException> {
        instantiation_helpers::instantiate_poly_call_or_new(
            cx,
            env,
            trace,
            poly_info,
            call_info,
            implicit_check,
        )
    }

    fn mk_typeapp_of_poly_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        poly_id: poly::Id,
        loc: ALoc,
        tparams: Vec1<TypeParam>,
        t: &Type,
        targs: Rc<[Type]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<Type, FlowJsException> {
        flow_js_utils::instantiation_kit::mk_typeapp_of_poly_with_env::<FlowJs>(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            poly_id,
            loc,
            &tparams,
            t.dupe(),
            targs,
            strictness_kind,
        )
    }

    // Eval methods
    fn eval_selector_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        annot: bool,
        reason: &Reason,
        t: &Type,
        selector: &Selector,
        tout: &type_collector::TypeCollector,
        index: i32,
    ) -> Result<(), FlowJsException> {
        eval_helpers::eval_selector(cx, env, trace, annot, reason, t, selector, tout, index)
    }

    pub(crate) fn mk_type_destructor_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
        destructor: &Destructor,
        eval_id: eval::Id,
    ) -> Result<Type, FlowJsException> {
        eval_helpers::mk_type_destructor(cx, env, trace, use_op, reason, t, destructor, eval_id)
    }

    /// Evaluates a type destructor if not already cached, isolating errors and
    /// cache mutations inside a singleton speculation so heuristic probes
    /// (such as `type_filter` and `intersection_kit::disjoint`) neither emit
    /// errors, corrupt an enclosing speculation, nor propagate `LimitExceeded`.
    /// Pushes `id` onto `FlowJsEnv` so cached cyclic `EvalT`s terminate on re-entry,
    /// and threads `trace` so cache misses enforce `cx.recursion_limit()` inside
    /// `mk_type_destructor`.
    pub fn try_eval_destructor<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        root: &Type,
        defer_use_t: &TypeDestructorT,
        id: &eval::Id,
    ) -> Result<TryEvalDestructor, JobError> {
        let Some(next_env) = env.push_eval_unless_loop(id) else {
            return Ok(TryEvalDestructor::Cycle);
        };
        if let Some(evaluated) = cx.get_evaluated(id) {
            return Ok(TryEvalDestructor::Evaluated(evaluated, next_env));
        }
        let trace = DepthTrace::rec_trace(trace);
        let TypeDestructorTInner(use_op, orig_reason, d) = defer_use_t.deref();
        let mut evaluated = None;
        let eval_slot = &mut evaluated;
        let spec_result = crate::speculation_kit::try_singleton_custom_with_error(
            cx,
            &next_env,
            Box::new(move |cx, trial_env| {
                let res = FlowJs::mk_type_destructor_with_env(
                    cx,
                    trial_env,
                    trace,
                    use_op.dupe(),
                    orig_reason,
                    root,
                    d,
                    id.dupe(),
                )?;
                *eval_slot = Some(res);
                Ok(())
            }),
        );
        match spec_result {
            Ok(None) => Ok(match evaluated {
                Some(t) => TryEvalDestructor::Evaluated(t, next_env),
                None => TryEvalDestructor::Failed,
            }),
            Err(FlowJsException::LimitExceeded) => Ok(TryEvalDestructor::LimitExceeded),
            Ok(Some(_))
            | Err(FlowJsException::SpeculationSingletonError | FlowJsException::Speculative(_)) => {
                Ok(TryEvalDestructor::Failed)
            }
            Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
            Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
            Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        }
    }

    pub fn mk_possibly_evaluated_destructor_for_annotations<'cx>(
        cx: &mut Context<'cx>,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
        destructor: &Destructor,
        eval_id: eval::Id,
    ) -> Result<Type, FlowJsException> {
        eval_helpers::mk_possibly_evaluated_destructor_for_annotations(
            cx, use_op, reason, t, destructor, eval_id,
        )
    }

    // React methods
    pub(crate) fn react_subtype_class_component_render<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        t: &Type,
        reason_op: &Reason,
        render_t: &Type,
    ) -> Result<(), FlowJsException> {
        react_kit::subtype_class_component_render(cx, env, trace, use_op, t, reason_op, render_t)
    }

    pub(crate) fn react_get_config<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: &Type,
        use_op: VirtualUseOp<ALoc>,
        reason_op: &Reason,
    ) -> Result<Type, FlowJsException> {
        react_kit::get_config(cx, env, trace, t, use_op, reason_op)
    }

    // ImplicitInstantiationKit methods
    pub(super) fn run_render_extractor_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        implicit_instantiation::kit::run_render_extractor(cx, env, use_op, reason, t)
    }

    pub fn run_await<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        implicit_instantiation::kit::run_await(cx, env, use_op, reason, t)
    }

    // S methods
    fn resolve_spread_list_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason_op: &Reason,
        unresolved_params: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam>,
        literal: ArrLiteral,
        fresh: bool,
        kind: flow_typing_type::type_::ArrayLiteralKind,
    ) -> Result<Type, FlowJsException> {
        multi_arg_helpers::resolve_spread_list(
            cx,
            env,
            use_op,
            reason_op,
            unresolved_params,
            literal,
            fresh,
            kind,
        )
    }

    fn predicate_operand<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
        intercept: &impl Fn(
            &mut Context<'cx>,
            &FlowJsEnv,
            DepthTrace,
            &Type,
            &ConcretizeTData,
            &helpers::TypeCont<'cx, '_>,
        ) -> Result<bool, FlowJsException>,
    ) -> Result<Vec<Type>, FlowJsException> {
        // Start at unit depth, but leave a limit to the predicate. Trapping it here
        // would let a prefix of the union stand for the entire input.
        helpers::concretize_with(
            None,
            ConcretizationKind::Value(
                ValueConcretizeOptions::OPERAND
                    .with_intersections(IntersectionStrategy::Keep)
                    .with_poly(PolyStrategy::KeepPoly),
            ),
            cx,
            env,
            Some(DepthTrace::dummy_trace()),
            reason_of_t(t),
            t,
            intercept,
        )
    }

    /// Split a union unless the predicate can refine it whole.
    pub fn possible_concrete_types_for_predicate<'cx>(
        keep_union: fn(&union_rep::UnionRep) -> bool,
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::predicate_operand(cx, env, t, &|cx, env, trace, l, u, recur| {
            if let TypeInner::UnionT(_, rep) = l.deref() {
                let keep = keep_union(rep);
                if keep {
                    u.collector.add(l.dupe());
                }
                return Ok(keep);
            }
            helpers::concretize_bound(cx, env, trace, l, u, recur)
        })
    }

    /// The class or construct signature on the right of `instanceof` may be polymorphic.
    pub fn possible_concrete_types_for_instanceof<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        fn expand<'cx>(
            cx: &mut Context<'cx>,
            env: &FlowJsEnv,
            trace: DepthTrace,
            reason: &Reason,
            t: &Type,
            out: &mut Vec<Type>,
        ) -> Result<(), FlowJsException> {
            recursion_check::check(cx, trace)?;
            for l in FlowJs::predicate_operand(cx, env, t, &helpers::concretize_bound)? {
                if let TypeInner::DefT(reason_tapp, deref!(DefTInner::PolyT(poly))) = l.deref() {
                    let instance = instantiation_helpers::instantiate_poly_default_args(
                        cx,
                        env,
                        trace,
                        reason,
                        reason_tapp,
                        poly,
                    )?;
                    expand(
                        cx,
                        env,
                        DepthTrace::rec_trace(trace),
                        reason,
                        &instance,
                        out,
                    )?;
                } else {
                    out.push(l);
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        expand(
            cx,
            env,
            DepthTrace::dummy_trace(),
            reason_of_t(t),
            t,
            &mut out,
        )?;
        Ok(out)
    }

    pub fn possible_concrete_types_for_sentinel_prop_test<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
        seen: Rc<concretize_seen::ConcretizeSeen>,
    ) -> Result<Vec<Type>, FlowJsException> {
        // Splitting a union here would test every pair of tags in `obj.tag !== sentinel`.
        fn keep_tags<'cx>(
            cx: &mut Context<'cx>,
            env: &FlowJsEnv,
            trace: DepthTrace,
            l: &Type,
            u: &ConcretizeTData,
            recur: &helpers::TypeCont<'cx, '_>,
        ) -> Result<bool, FlowJsException> {
            match l.deref() {
                TypeInner::UnionT(..) => {
                    u.collector.add(l.dupe());
                    Ok(true)
                }
                TypeInner::NominalT { nominal_type, .. }
                    if flow_js_utils::visible_underlying_t(cx, nominal_type).is_none()
                        && let Some(bound) = &nominal_type.upper_t =>
                {
                    FlowJs::flow_upper_bound_unless_cycle(
                        cx,
                        env,
                        l,
                        || Narrowing::Concretize(Rc::new(u.clone())),
                        |cx| recur(cx, env, trace, bound),
                    )?;
                    Ok(true)
                }
                _ => helpers::concretize_bound(cx, env, trace, l, u, recur),
            }
        }
        let u = ConcretizeTData {
            reason: reason.dupe(),
            kind: ConcretizationKind::Value(ValueConcretizeOptions::OPERAND),
            use_op: None,
            seen,
            collector: type_collector::TypeCollector::create(),
        };
        helpers::flow_opt(
            cx,
            env,
            Some(DepthTrace::dummy_trace()),
            (t, &u),
            &&keep_tags,
        )?;
        Ok(u.collector.collect_to_vec())
    }

    pub fn singleton_concretize_type_for_imports_exports_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        helpers::singleton_concretize_type_for_imports_exports(cx, env, None, reason, t)
    }

    fn possible_concrete_types_for_imports_exports_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_imports_exports(cx, env, None, reason, t)
    }

    pub fn singleton_concrete_type_for_inspection_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        helpers::singleton_concrete_type_for_inspection(cx, env, None, reason, t)
    }

    /// Expose the type under annotations without splitting unions or instantiating applications.
    pub fn expose<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        helpers::expose(cx, env, reason_of_t(t), t)
    }

    fn all_possible_concrete_types_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::all_possible_concrete_types(cx, env, None, reason, t)
    }

    fn possible_concrete_types_for_unused_promise_check_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        helpers::possible_concrete_types_for_unused_promise_check(cx, env, None, reason, t)
    }

    /// The values reached by a match argument and the unions that supplied them.
    pub fn reached_concrete_types_for_match_arg_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        t: &Type,
    ) -> Result<
        (
            Vec<flow_typing_flow_js_env::Reached>,
            Vec<union_rep::UnionRep>,
        ),
        FlowJsException,
    > {
        helpers::reached_concrete_types_for_match_arg(cx, env, trace, t)
    }
}

/// The positions of an `infer` type in the extends type of its conditional type that imply a
/// bound for it: the type arguments it is (with each type constructor, its type arguments and the
/// index), whether it is a placeholder of a template literal type, and whether it is the type of
/// a rest element or a rest parameter. Named definitions are not entered, since an `infer` type
/// can only be written in the extends type itself.
struct InferTypePositions<'a> {
    name: &'a SubstName,
    type_args: Vec<(Type, Rc<[Type]>, usize)>,
    in_template_literal: bool,
    in_rest: bool,
}

impl InferTypePositions<'_> {
    fn is_infer_type(&self, t: &Type) -> bool {
        matches!(t.deref(), TypeInner::GenericT(g) if &g.name == self.name)
    }
}

impl TypeVisitor<()> for InferTypePositions<'_> {
    fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, acc: (), t: &Type) {
        match t.deref() {
            TypeInner::OpenT(_) => return acc,
            TypeInner::TypeAppT(app) => {
                for (index, targ) in app.targs.iter().enumerate() {
                    if self.is_infer_type(targ) {
                        self.type_args
                            .push((app.type_.dupe(), app.targs.dupe(), index));
                    }
                }
            }
            TypeInner::TemplateLiteralT { types, .. } => {
                if types.iter().any(|t| self.is_infer_type(t)) {
                    self.in_template_literal = true;
                }
            }
            TypeInner::EvalT {
                type_, defer_use_t, ..
            } => {
                // The first spread of a tuple type is the type the destructor applies to.
                if let Destructor::SpreadTupleType(spread) = defer_use_t.2.deref()
                    && (self.is_infer_type(type_)
                        || spread.unresolved.iter().any(|param| {
                            matches!(param, UnresolvedParam::UnresolvedSpreadArg(spread) if self.is_infer_type(&spread.0))
                        }))
                {
                    self.in_rest = true;
                }
            }
            TypeInner::DefT(_, def_t) => {
                if let DefTInner::FunT(_, fun) = def_t.deref()
                    && let Some(FunRestParam(_, _, t)) = &fun.rest_param
                    && self.is_infer_type(t)
                {
                    self.in_rest = true;
                }
            }
            _ => {}
        }
        flow_typing_visitors::type_visitor::type_default(self, cx, pole, acc, t)
    }
}

impl FlowJs {
    pub fn flow_p<'cx>(
        cx: &mut Context<'cx>,
        use_op: UseOp,
        lower: PropPolarityMismatchObject<&Type, ALoc>,
        upper: PropPolarityMismatchObject<&Type, ALoc>,
        propref: &PropRef,
        prop1: &PropertyType,
        prop2: &PropertyType,
    ) -> Result<(), FlowJsException> {
        Self::flow_p_with_env(
            cx,
            &FlowJsEnv::entry(),
            use_op,
            lower,
            upper,
            propref,
            prop1,
            prop2,
        )
    }

    pub fn get_builtin_typeapp<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        use_desc: Option<bool>,
        name: &str,
        targs: Vec<Type>,
    ) -> Type {
        Self::get_builtin_typeapp_with_env(cx, &FlowJsEnv::entry(), reason, use_desc, name, targs)
    }

    pub fn get_builtin_react_typeapp<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        use_desc: Option<bool>,
        purpose: ExpectedModulePurpose,
        targs: Vec<Type>,
    ) -> Result<Type, FlowJsException> {
        Self::get_builtin_react_typeapp_with_env(
            cx,
            &FlowJsEnv::entry(),
            None,
            reason,
            use_desc,
            purpose,
            targs,
        )
    }

    pub fn speculative_subtyping_succeeds<'cx>(
        cx: &mut Context<'cx>,
        t1: &Type,
        t2: &Type,
    ) -> Result<bool, JobError> {
        Self::speculative_subtyping_succeeds_with_env(cx, &FlowJsEnv::entry(), t1, t2)
    }

    pub(crate) fn compute_distributive_conditional_constraint<'cx>(
        cx: &mut Context<'cx>,
        trace: DepthTrace,
        use_op: &UseOp,
        reason: &Reason,
        g_bound: &Type,
        conditional: &flow_typing_type::type_::DestructorConditionalTypeData,
    ) -> Result<Option<Type>, FlowJsException> {
        dispatch::compute_distributive_conditional_constraint(
            cx,
            trace,
            use_op,
            reason,
            g_bound,
            conditional,
        )
    }

    pub fn possible_concrete_types_for_inspection<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_inspection_with_env(
            cx,
            &FlowJsEnv::entry(),
            None,
            reason,
            t,
        )
    }

    pub fn possible_concrete_types_for_extends<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_extends_with_env(cx, &FlowJsEnv::entry(), None, reason, t)
    }

    /// The bound of the type parameter `name`, named at `name_loc`, of an `infer` type whose bound
    /// is implied by its positions in the extends type of its conditional type (see
    /// `infer_type_implied_bound`). The extends type is converted after its `infer` types, so the
    /// bound is computed when it is first needed.
    pub fn mk_infer_type_implied_bound<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        name_loc: ALoc,
        name: SubstName,
    ) -> Type {
        let extends_t = cx.infer_extends_type_cell(name_loc);
        flow_typing_tvar::mk_fully_resolved_lazy(cx, reason.dupe(), false, move |cx| {
            let Some(extends_t) = extends_t.borrow().clone() else {
                return Ok(mixed_t::why(reason));
            };
            flow_js_utils::flow_js_result_to_job_error(Self::infer_type_implied_bound(
                cx, None, &reason, &name, &extends_t,
            ))
        })
    }

    /// The type parameter named `name` whose bound refers to the parameter itself through deferred
    /// positions, as `T` in `<T extends Array<T>>`, for the references in bounds made before its
    /// own. Its bound is a type variable resolved lazily to the type that `bound` holds once that
    /// bound is made, and forced once the component that makes it is resolved, before anything
    /// looks into the bound. Like a reference to a recursive type alias, resolving it looks into
    /// the bound, and into the bounds of the type parameters it is, so a bound that needs itself to
    /// be looked into, as `T extends Get<T>` with `type Get<X> = X['a']`, or that is a parameter of
    /// its own cycle, as `T extends Id<T>` with `type Id<X> = X`, is a trivially recursive
    /// definition.
    pub fn mk_recursive_tparam<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        name: SubstName,
        bound: Rc<RefCell<Option<Type>>>,
    ) -> TypeParam {
        let bound_reason = reason.dupe();
        let bound = flow_typing_tvar::mk_fully_resolved_lazy(cx, reason.dupe(), true, move |cx| {
            let Some(bound) = bound.borrow().dupe() else {
                return Ok(cx.on_cyclic_tvar_error(bound_reason));
            };
            let mut pending = flow_js_utils::flow_js_result_to_job_error(
                Self::possible_concrete_types_for_inspection(cx, &bound_reason, &bound),
            )?;
            let mut seen = BTreeSet::new();
            while let Some(t) = pending.pop() {
                if let TypeInner::GenericT(
                    deref!(GenericTData {
                        id,
                        bound: generic_bound,
                        ..
                    }),
                ) = t.deref()
                    && seen.insert(id.clone())
                {
                    pending.extend(flow_js_utils::flow_js_result_to_job_error(
                        Self::possible_concrete_types_for_inspection(
                            cx,
                            &bound_reason,
                            generic_bound,
                        ),
                    )?);
                }
            }
            Ok(bound)
        });
        TypeParam::new(TypeParamInner {
            reason,
            name,
            bound,
            polarity: None,
            default: None,
            is_this: false,
            is_const: false,
            recursive: true,
        })
    }

    /// Whether the bound of the type parameter of an `infer` type is the one made by
    /// `mk_infer_type_implied_bound`: a type variable with the reason of the type parameter, which
    /// no written bound has. That bound is computed from the extends type the `infer` type was
    /// written in, so a conditional type whose extends type is substituted computes it again from
    /// the substituted one.
    pub fn is_infer_type_implied_bound(tparam: &TypeParam) -> bool {
        matches!(tparam.bound.deref(), TypeInner::OpenT(tvar) if tvar.reason() == &tparam.reason)
    }

    /// The bound that the type parameter `name` of an `infer` type without a bound of its own has
    /// from its positions in the extends type `extends_t` of its conditional type, as in
    /// TypeScript: the intersection of the bound of each type parameter it is passed to as a type
    /// argument, with the other type arguments (or their defaults) in place of their type
    /// parameters; `string` if it is a placeholder of a template literal type; and
    /// `ReadonlyArray<mixed>` if it is the type of a rest element or a rest parameter. `mixed` if
    /// it has none.
    pub fn infer_type_implied_bound<'cx>(
        cx: &mut Context<'cx>,
        use_op: Option<&UseOp>,
        reason: &Reason,
        name: &SubstName,
        extends_t: &Type,
    ) -> Result<Type, FlowJsException> {
        let mut positions = InferTypePositions {
            name,
            type_args: Vec::new(),
            in_template_literal: false,
            in_rest: false,
        };
        positions.type_(cx, Polarity::Positive, (), extends_t);
        let InferTypePositions {
            type_args,
            in_template_literal,
            in_rest,
            ..
        } = positions;
        let mut bounds = Vec::new();
        if in_template_literal {
            bounds.push(str_module_t::why(reason.dupe()));
        }
        if in_rest {
            bounds.push(Type::new(TypeInner::DefT(
                reason.dupe().replace_desc(None),
                DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                    ROArrayATData {
                        elem_t: mixed_t::why(reason.dupe()),
                        react_dro: None,
                        literal: ArrLiteral::NonLiteral,
                    },
                ))))),
            )));
        }
        for (c, targs, index) in type_args {
            let ts = Self::possible_concrete_types_for_inspection(cx, reason, &c)?;
            let [t] = &ts[..] else { continue };
            let TypeInner::DefT(_, def_t) = t.deref() else {
                continue;
            };
            let DefTInner::PolyT(poly) = def_t.deref() else {
                continue;
            };
            let Some(tparam) = poly.tparams.get(index) else {
                continue;
            };
            let bound = Self::tparam_bound_with_targs(cx, use_op, &poly.tparams, &targs, tparam);
            // A bound that is the `infer` type itself says nothing about it.
            if matches!(bound.deref(), TypeInner::GenericT(g) if &g.name == name)
                || matches!(bound.deref(), TypeInner::DefT(_, def_t)
                    if matches!(def_t.deref(), DefTInner::MixedT(MixedFlavor::MixedEverything, _)))
            {
                continue;
            }
            bounds.push(bound);
        }
        // As TypeScript reduces the intersection (`string & ("a" | "b")` is `"a" | "b"`), a bound
        // that another one is a subtype of is left out.
        let mut narrowest: Vec<Type> = Vec::new();
        for bound in bounds {
            let mut is_wider = false;
            for kept in &narrowest {
                if helpers::speculative_subtyping_succeeds(cx, &FlowJsEnv::entry(), kept, &bound)? {
                    is_wider = true;
                    break;
                }
            }
            if is_wider {
                continue;
            }
            let mut still_narrowest = Vec::with_capacity(narrowest.len() + 1);
            for kept in narrowest {
                if !helpers::speculative_subtyping_succeeds(cx, &FlowJsEnv::entry(), &bound, &kept)?
                {
                    still_narrowest.push(kept);
                }
            }
            still_narrowest.push(bound);
            narrowest = still_narrowest;
        }
        let mut bounds = narrowest.into_iter();
        Ok(match (bounds.next(), bounds.next()) {
            (None, _) => mixed_t::why(reason.dupe()),
            (Some(bound), None) => bound,
            (Some(t0), Some(t1)) => Type::new(TypeInner::IntersectionT(
                reason.dupe(),
                inter_rep::make(t0, t1, bounds.collect()),
            )),
        })
    }

    /// The bound of `tparam`, one of `tparams`, with `targs` (or the defaults past them) in place
    /// of the type parameters. Kept out of line, so that the frame of `infer_type_implied_bound`
    /// does not hold the substitution while it compares the bounds, which evaluates conditional
    /// types that can force the implied bounds of further `infer` types.
    #[inline(never)]
    fn tparam_bound_with_targs<'cx>(
        cx: &mut Context<'cx>,
        use_op: Option<&UseOp>,
        tparams: &[TypeParam],
        targs: &[Type],
        tparam: &TypeParam,
    ) -> Type {
        let mut subst_map: FlowOrdMap<SubstName, Type> = FlowOrdMap::new();
        for (i, tp) in tparams.iter().enumerate() {
            let targ = match (targs.get(i), &tp.default) {
                (Some(targ), _) => targ.dupe(),
                (None, Some(default)) => type_subst::subst(
                    cx,
                    use_op.duped(),
                    true,
                    false,
                    type_subst::Purpose::Normal,
                    &subst_map,
                    default.dupe(),
                ),
                (None, None) => break,
            };
            subst_map.insert(tp.name.dupe(), targ);
        }
        type_subst::subst(
            cx,
            use_op.duped(),
            true,
            false,
            type_subst::Purpose::Normal,
            &subst_map,
            tparam.bound.dupe(),
        )
    }

    pub fn possible_concrete_types_for_enum_exhaustive_check<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_enum_exhaustive_check_with_env(
            cx,
            &FlowJsEnv::entry(),
            reason,
            t,
        )
    }

    pub fn possible_concrete_types_for_operators_checking<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_operators_checking_with_env(
            cx,
            &FlowJsEnv::entry(),
            None,
            reason,
            t,
        )
    }

    /// The class-pattern operand and whether obtaining it mapped an intersection.
    /// The resulting type alone cannot distinguish `T & T` from `T`.
    pub fn concrete_class_pattern_operand<'cx>(
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<(Type, bool), FlowJsException> {
        let collector = type_collector::TypeCollector::create();
        let reason = reason_of_t(t);
        let u = helpers::concretization_use(
            None,
            ConcretizationKind::Value(ValueConcretizeOptions::FULL),
            reason,
            &collector,
        );
        helpers::flow(cx, &FlowJsEnv::entry(), (t, &u), &&helpers::follow_bounded)?;
        Ok((
            type_util::union_of_ts(reason.dupe(), collector.collect_to_vec(), None),
            u.seen.mapped_intersection(),
        ))
    }

    pub fn singleton_concrete_type_for_operators_checking<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        let ts = Self::possible_concrete_types_for_operators_checking(cx, reason, t)?;
        Ok(type_util::union_of_ts(reason.dupe(), ts, None))
    }

    pub fn possible_concrete_types_keep_poly<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_keep_poly_with_env(cx, &FlowJsEnv::entry(), reason, t)
    }

    pub fn possible_concrete_types_for_computed_object_keys<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_computed_object_keys_with_env(
            cx,
            &FlowJsEnv::entry(),
            reason,
            t,
        )
    }

    pub fn eval_selector<'cx>(
        cx: &mut Context<'cx>,
        trace: Option<DepthTrace>,
        annot: bool,
        reason: &Reason,
        t: &Type,
        selector: &Selector,
        tout: &type_collector::TypeCollector,
        index: i32,
    ) -> Result<(), FlowJsException> {
        Self::eval_selector_with_env(
            cx,
            &FlowJsEnv::entry(),
            trace,
            annot,
            reason,
            t,
            selector,
            tout,
            index,
        )
    }

    pub fn resolve_spread_list<'cx>(
        cx: &mut Context<'cx>,
        use_op: UseOp,
        reason_op: &Reason,
        unresolved_params: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam>,
        literal: ArrLiteral,
        fresh: bool,
        kind: flow_typing_type::type_::ArrayLiteralKind,
    ) -> Result<Type, FlowJsException> {
        Self::resolve_spread_list_with_env(
            cx,
            &FlowJsEnv::entry(),
            use_op,
            reason_op,
            unresolved_params,
            literal,
            fresh,
            kind,
        )
    }

    /// The export type from which CommonJS extracts named exports.
    pub fn expose_cjs_export<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        helpers::expose_cjs_export(cx, reason, t)
    }

    pub fn singleton_concretize_type_for_imports_exports<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        Self::singleton_concretize_type_for_imports_exports_with_env(
            cx,
            &FlowJsEnv::entry(),
            reason,
            t,
        )
    }

    pub fn possible_concrete_types_for_imports_exports<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_imports_exports_with_env(
            cx,
            &FlowJsEnv::entry(),
            reason,
            t,
        )
    }

    pub fn singleton_concrete_type_for_inspection<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        Self::singleton_concrete_type_for_inspection_with_env(cx, &FlowJsEnv::entry(), reason, t)
    }

    pub fn all_possible_concrete_types<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::all_possible_concrete_types_with_env(cx, &FlowJsEnv::entry(), reason, t)
    }

    pub fn possible_concrete_types_for_unused_promise_check<'cx>(
        cx: &mut Context<'cx>,
        reason: &Reason,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        Self::possible_concrete_types_for_unused_promise_check_with_env(
            cx,
            &FlowJsEnv::entry(),
            reason,
            t,
        )
    }

    pub fn check_super_type<'cx>(
        cx: &mut Context<'cx>,
        use_op: UseOp,
        reason: &Reason,
        derived: &DerivedType,
        super_t: &Type,
    ) -> Result<(), FlowJsException> {
        inheritance_helpers::check_super_type(
            cx,
            &FlowJsEnv::entry(),
            use_op,
            reason,
            derived,
            super_t,
        )
    }
}

// ======================================================================
// Top-level re-exports
// ======================================================================

/// Does the property write `data` on `obj`, as a flow of its own.
pub fn set_prop_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    (obj, data): (&Type, &SetPropData),
) -> Result<(), FlowJsException> {
    dispatch::set_prop(cx, env, None, obj, data)
}

/// Calls `callee` as `call` says, at the top level.
pub fn call_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    call: &CallTData<Cx>,
    callee: &Type,
) -> Result<(), FlowJsException> {
    FlowJs::call_with_env(cx, env, None, call, callee)
}

pub fn flow_t_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    (t1, t2): (&Type, &Type),
) -> Result<(), FlowJsException> {
    FlowJs::flow_t_with_env(cx, env, use_op, t1, t2)
}

pub fn subst<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    force: Option<bool>,
    purpose: Option<type_subst::Purpose>,
    map: &FlowOrdMap<subst_name::SubstName, Type>,
    t: Type,
) -> Type {
    type_subst::subst(
        cx,
        use_op,
        force.unwrap_or(true),
        false,
        purpose.unwrap_or(type_subst::Purpose::Normal),
        map,
        t,
    )
}

fn mk_default<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    d: &flow_typing_default::Default<Type>,
) -> Result<Type, FlowJsException> {
    flow_typing_default::fold(
        d,
        &|t: &Type| -> Result<Type, FlowJsException> { Ok(t.dupe()) },
        &|t1: Result<Type, FlowJsException>,
          t2: Result<Type, FlowJsException>|
         -> Result<Type, FlowJsException> {
            let t1 = t1?;
            let t2 = t2?;
            let collector = type_collector::TypeCollector::create();
            collector.add(t1);
            collector.add(t2);
            Ok(collector
                .union_opt(reason.dupe())
                .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason)))
        },
        &mut |r: Reason,
              t: Result<Type, FlowJsException>,
              sel: Selector|
         -> Result<Type, FlowJsException> {
            let t = t?;
            tvar_resolver::collect_and_fully_resolve_where(cx, r.dupe(), |cx, tout| {
                FlowJs::eval_selector_with_env(
                    cx,
                    env,
                    None,
                    false,
                    &r,
                    &t,
                    &sel,
                    tout,
                    flow_common::reason::mk_id() as i32,
                )
            })
        },
    )
}

// Export some functions without the trace parameter

fn get_builtin_type_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    use_desc: Option<bool>,
    x: &str,
) -> Result<Type, FlowJsException> {
    FlowJs::get_builtin_type_with_env(cx, env, None, reason, use_desc, x)
}

fn get_builtin_react_type_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    use_desc: Option<bool>,
    purpose: ExpectedModulePurpose,
) -> Result<Type, FlowJsException> {
    FlowJs::get_builtin_react_type_with_env(cx, env, None, reason, use_desc, purpose)
}

pub fn filter_optional_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    opt_t: &Type,
) -> Result<Type, FlowJsException> {
    let collector = FlowJs::filter_optional_with_env(cx, env, None, reason, opt_t)?;
    Ok(tvar_resolver::mk_fully_resolved_of_collector(
        cx,
        reason.dupe(),
        &collector,
    ))
}

pub fn unify_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: Option<UseOp>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    FlowJs::unify_with_env(cx, env, use_op, UnifyCause::Uncategorized, t1, t2)
}

fn mk_typeapp_instance_annot_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    from_value: bool,
    c: &Type,
    ts: Rc<[Type]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    FlowJs::mk_typeapp_instance_annot_with_env(
        cx,
        env,
        None,
        use_op,
        reason_op,
        reason_tapp,
        from_value,
        None,
        c,
        ts,
        strictness_kind,
    )
}
fn mk_type_destructor_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: eval::Id,
) -> Result<Type, FlowJsException> {
    match FlowJs::mk_type_destructor_with_env(
        cx,
        env,
        DepthTrace::dummy_trace(),
        use_op.dupe(),
        reason,
        t,
        d,
        id.dupe(),
    ) {
        Ok(result) => Ok(result),
        Err(FlowJsException::LimitExceeded) => {
            helpers::add_recursion_limit_error(cx, env, reason.loc().dupe(), Some(use_op))?;
            let result = any_t::why(AnySource::AnyError(None), reason.dupe());
            cx.add_evaluated(id, result.dupe());
            Ok(result)
        }
        Err(e) => Err(e),
    }
}

// exporting this for convenience
pub fn add_output_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    msg: ErrorMessage<ALoc>,
) -> Result<(), FlowJsException> {
    flow_js_utils::add_output_with_env(cx, env, msg)
}

pub fn get_builtin_type<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    use_desc: Option<bool>,
    x: &str,
) -> Result<Type, FlowJsException> {
    get_builtin_type_with_env(cx, &FlowJsEnv::entry(), reason, use_desc, x)
}

pub fn unify<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    t1: &Type,
    t2: &Type,
) -> Result<(), FlowJsException> {
    unify_with_env(cx, &FlowJsEnv::entry(), use_op, t1, t2)
}

pub fn mk_type_destructor<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    t: &Type,
    d: &Destructor,
    id: eval::Id,
) -> Result<Type, FlowJsException> {
    mk_type_destructor_with_env(cx, &FlowJsEnv::entry(), use_op, reason, t, d, id)
}

// Non-speculating entry points
//
// These wrappers are called from checker entry points (statement.rs, merge.rs,
// env_resolution.rs, ...), which by definition are not inside a speculation
// branch: taking no [FlowJsEnv] is what makes that true, so no error can be
// deferred to a branch. For WorkerCanceled, TimedOut and DebugThrow they
// propagate via JobError, so the type system enforces propagation up to the
// per-file boundary in mk_check. Anything else is a bug and panics.

/// As `flow_t_non_speculating`, for a call of `callee`.
pub fn call_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    call: &CallTData<Cx>,
    callee: &Type,
) -> Result<(), JobError> {
    match FlowJs::call_with_env(cx, &FlowJsEnv::entry(), None, call, callee) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

/// As `flow_t_non_speculating`, for a call of the method of `data` on `obj`.
pub fn method_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    (obj, data): (&Type, &MethodTData<Cx>),
) -> Result<(), JobError> {
    match FlowJs::method_with_env(cx, &FlowJsEnv::entry(), None, obj, data) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

/// As `flow_t_non_speculating`, for a read of the property of `data` from `obj`.
pub fn get_prop_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    (obj, data): (&Type, &GetPropTData<Cx>),
) -> Result<(), JobError> {
    match FlowJs::get_prop_with_env(cx, &FlowJsEnv::entry(), None, obj, data) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

/// As `flow_t_non_speculating`, for what an operation that can be part of an optional chain does
/// with its object.
pub fn flow_chain_upper_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    (l, upper): (&Type, &ChainUpper<Cx>),
) -> Result<(), JobError> {
    match FlowJs::flow_chain_upper_with_env(cx, &FlowJsEnv::entry(), l, upper) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

pub fn object_spread_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    target: &object::spread::Target,
    state: object::spread::State,
    t: &Type,
    tout: &type_collector::TypeCollector,
) -> Result<(), JobError> {
    flow_js_utils::flow_js_result_to_job_error(FlowJs::object_spread_with_env(
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        target,
        state,
        t,
        tout,
    ))
}

pub fn flow_t_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    (t1, t2): (&Type, &Type),
) -> Result<(), JobError> {
    match flow_t_with_env(cx, &FlowJsEnv::entry(), use_op, (t1, t2)) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

pub fn mk_default_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    d: &flow_typing_default::Default<Type>,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(mk_default(cx, &FlowJsEnv::entry(), reason, d))
}

pub fn get_builtin_type_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    use_desc: Option<bool>,
    x: &str,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(get_builtin_type_with_env(
        cx,
        &FlowJsEnv::entry(),
        reason,
        use_desc,
        x,
    ))
}

pub fn get_builtin_react_type_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    use_desc: Option<bool>,
    purpose: ExpectedModulePurpose,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(get_builtin_react_type_with_env(
        cx,
        &FlowJsEnv::entry(),
        reason,
        use_desc,
        purpose,
    ))
}

pub fn unify_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    t1: &Type,
    t2: &Type,
) -> Result<(), JobError> {
    match unify_with_env(cx, &FlowJsEnv::entry(), use_op, t1, t2) {
        Ok(()) => Ok(()),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

pub fn filter_optional_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    opt_t: &Type,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(filter_optional_with_env(
        cx,
        &FlowJsEnv::entry(),
        reason,
        opt_t,
    ))
}

pub fn make_hooklike_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    t: &Type,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(tvar_resolver::collect_and_fully_resolve_where(
        cx,
        reason.dupe(),
        |cx, tout| helpers::make_hooklike(cx, &FlowJsEnv::entry(), None, reason, t, tout),
    ))
}

pub fn react_kit_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    reason_op: &Reason,
    component: &Type,
    tool: &react::Tool<Cx>,
) -> Result<(), JobError> {
    flow_js_utils::flow_js_result_to_job_error(dispatch::react_kit(
        cx,
        &FlowJsEnv::entry(),
        None,
        use_op,
        reason_op,
        component,
        tool,
    ))
}

pub fn get_proto_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    reason_op: &Reason,
    t: &Type,
) -> Result<Vec<Type>, JobError> {
    let protos = type_collector::TypeCollector::create();
    flow_js_utils::flow_js_result_to_job_error(helpers::get_proto(
        cx,
        &FlowJsEnv::entry(),
        None,
        reason_op,
        t,
        &protos,
    ))?;
    Ok(protos.collect_to_vec())
}

/// Adds to `tout` the types that the value `t` stands for where it is referenced as a type; see
/// `helpers::value_to_type_reference`.
pub fn value_to_type_reference_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason_op: &Reason,
    kind: TypeTKind,
    strictness_kind: TypeStrictnessKind,
    t: &Type,
    tout: &type_collector::TypeCollector,
) -> Result<(), JobError> {
    let env = FlowJsEnv::entry();
    let result = match helpers::value_to_type_reference(
        cx,
        &env,
        None,
        &use_op,
        reason_op,
        kind,
        false,
        strictness_kind,
        None,
        t,
        tout,
    ) {
        Err(FlowJsException::LimitExceeded) => {
            let rl = type_util::reason_of_t(t).dupe();
            let ru = flow_js_utils::primary_reason_of_use_op(&use_op).unwrap_or_else(|| rl.dupe());
            let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
            helpers::add_recursion_limit_error(cx, &env, loc, Some(use_op))
        }
        result => result,
    };
    flow_js_utils::flow_js_result_to_job_error(result)
}

/// Specializes `c` as `spec` says outside any flow (see `specialize`), reporting the recursion
/// limit as a flow from `c` does.
pub fn specialize_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    spec: &Specialization,
    c: &Type,
) -> Result<(), JobError> {
    let env = FlowJsEnv::entry();
    let result = match dispatch::specialize(cx, &env, None, spec, c) {
        Err(FlowJsException::LimitExceeded) => {
            let rl = type_util::reason_of_t(c).dupe();
            let ru =
                flow_js_utils::primary_reason_of_use_op(&spec.use_op).unwrap_or_else(|| rl.dupe());
            let loc = helpers::pick_recursion_limit_loc(cx, &rl, &ru);
            helpers::add_recursion_limit_error(cx, &env, loc, Some(spec.use_op.dupe()))
        }
        result => result,
    };
    flow_js_utils::flow_js_result_to_job_error(result)
}

pub fn mk_typeapp_instance_annot_non_speculating<'cx>(
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason_op: &Reason,
    reason_tapp: &Reason,
    from_value: bool,
    c: &Type,
    ts: Rc<[Type]>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, JobError> {
    flow_js_utils::flow_js_result_to_job_error(mk_typeapp_instance_annot_with_env(
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason_op,
        reason_tapp,
        from_value,
        c,
        ts,
        strictness_kind,
    ))
}

pub fn add_output_non_speculating<'cx>(cx: &mut Context<'cx>, msg: ErrorMessage<ALoc>) {
    flow_js_utils::add_output_non_speculating(cx, msg)
}
