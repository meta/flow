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
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_common::alpha_rename;
use flow_common::enclosing_context::EnclosingContext;
use flow_common::polarity::Polarity;
use flow_common::reason::Reason;
use flow_common::reason::mk_id;
use flow_common::subst_name;
use flow_common::subst_name::SubstName;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_typing_context::Context;
use flow_typing_context::Cx;
use flow_typing_context::TypingMode;
use flow_typing_errors::error_message::EImplicitInstantiationUnderconstrainedErrorData;
use flow_typing_errors::error_message::ETooFewTypeArgsData;
use flow_typing_errors::error_message::ETooManyTypeArgsData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::intermediate_error_types::ImplicitInstantiationReferenceData;
use flow_typing_flow_common::concrete_type_eq;
use flow_typing_flow_common::flow_cache;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::instantiation_utils;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_common::type_subst;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_implicit_instantiation_check::ImplicitInstantiationCheck;
use flow_typing_implicit_instantiation_check::Operation;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::CallAction;
use flow_typing_type::type_::CallArg;
use flow_typing_type::type_::CallArgInner;
use flow_typing_type::type_::CallMData;
use flow_typing_type::type_::CallTData;
use flow_typing_type::type_::ChainMData;
use flow_typing_type::type_::ComponentKind;
use flow_typing_type::type_::Construct;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DestructorConditionalTypeData;
use flow_typing_type::type_::DestructorIgnoreLiteralIndexerKeysData;
use flow_typing_type::type_::DestructorSpreadTypeData;
use flow_typing_type::type_::FunParam;
use flow_typing_type::type_::FunRestParam;
use flow_typing_type::type_::FunType;
use flow_typing_type::type_::FuncallType;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::HintEvalResult;
use flow_typing_type::type_::ImplicitInstantiationReferenceKind;
use flow_typing_type::type_::LazyHintT;
use flow_typing_type::type_::MethodAction;
use flow_typing_type::type_::MethodCallType;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactAbstractComponentTData;
use flow_typing_type::type_::Targ;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleView;
use flow_typing_type::type_::Tvar;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::TypeParamBoundData;
use flow_typing_type::type_::TypeParamInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnresolvedArgData;
use flow_typing_type::type_::UnresolvedParam;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::constraint;
use flow_typing_type::type_::dummy_static;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::exports;
use flow_typing_type::type_::hint_unavailable;
use flow_typing_type::type_::implicit_instantiation_reference_kind;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::mk_functiontype;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::object;
use flow_typing_type::type_::placeholder_t;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::react;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::unsoundness;
use flow_typing_type::type_::void;
use flow_typing_type::type_util;
use flow_typing_visitors::type_mapper;
use flow_typing_visitors::type_mapper::TypeMapper;
use flow_typing_visitors::type_visitor;
use flow_typing_visitors::type_visitor::TypeVisitor;
use vec1::Vec1;

use crate::flow_js::FlowJs;
use crate::indexer_key_kit;
use crate::marked::Marked;
use crate::natural_inference;
use crate::speculation_kit;
use crate::tvar_resolver;

fn union_flatten_list(ts: impl IntoIterator<Item = Type>) -> Vec<Type> {
    ts.into_iter().flat_map(union_flatten).collect()
}

fn union_flatten(t: Type) -> Vec<Type> {
    match t.deref() {
        TypeInner::UnionT(_, rep) => union_flatten_list(rep.members_iter().duped()),
        _ => vec![t],
    }
}

// Makes sure the solution does not "leak" a potentially overly precise type to
// the output of a generic call, when this precision is not necessary for checking
// the call. Condider for example
//
// ```js
// declare function useState<S>(init: S): [S, (S)=>void];
// const [st, setSt] = useState(42);
// ```
//
// We would like the type of `st` and `setSt` to use the general form of the type
// for the initial state `42`, i.e. number (resp. `(number)=>void`), instead of
// the rather impractical `42` (resp. `(42)=>void`).
pub(crate) fn generalize_singletons<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    call_loc: &flow_aloc::ALoc,
    has_syntactic_hint: bool,
    t: Type,
) -> (Type, bool) {
    let needs_precise = has_syntactic_hint
        || cx.get_enclosing_context_for_call(call_loc) == Some(EnclosingContext::IndexContext);
    if needs_precise {
        if !env.has_primitive_literal_checks() {
            return (t, false);
        }
        let singleton_action = |_cx: &Context<'_>, loc: &flow_aloc::ALoc| {
            if env.is_primitive_literal_checked(loc) {
                natural_inference::SingletonAction::KeepAsChecked
            } else {
                natural_inference::SingletonAction::KeepAsIs
            }
        };
        let (t, _) = natural_inference::convert_implicit_instantiation_literal_type(
            cx,
            singleton_action,
            true,
            t,
        );
        (t, false)
    } else {
        let singleton_action = |_cx: &Context<'_>, loc: &flow_aloc::ALoc| {
            if env.is_primitive_literal_checked(loc) {
                natural_inference::SingletonAction::KeepAsChecked
            } else {
                natural_inference::SingletonAction::DoNotKeep
            }
        };
        natural_inference::convert_implicit_instantiation_literal_type(
            cx,
            singleton_action,
            false,
            t,
        )
    }
}

#[derive(Debug, Clone)]
pub struct GeneralizedTarg {
    pub tparam: TypeParam,
    pub inferred: Type,
    pub generalized: Type,
    pub targ_loc: Option<ALoc>,
    pub widened: bool,
}

impl GeneralizedTarg {
    pub fn to_type(&self) -> Type {
        self.generalized.dupe()
    }
}

fn get_t<'cx>(cx: &mut Context<'cx>, t: &Type) -> Type {
    let no_lowers = |_cx: &mut Context, r: &Reason| unsoundness::merged_any(r.dupe());
    match t.deref() {
        TypeInner::OpenT(tvar) => {
            flow_js_utils::merge_tvar(cx, no_lowers, tvar.reason(), tvar.id() as i32)
        }
        _ => t.dupe(),
    }
}

fn speculative_subtyping_succeeds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    l: &Type,
    u: &Type,
) -> Result<bool, FlowJsException> {
    // Literals are decided by enum membership before speculating, as in
    // `speculation_kit::optimize_spec_try_shortcut`.
    if let TypeInner::DefT(_, l_def) = l.deref()
        && matches!(
            l_def.deref(),
            DefTInner::SingletonStrT { .. }
                | DefTInner::SingletonNumT { .. }
                | DefTInner::SingletonBoolT { .. }
                | DefTInner::SingletonBigIntT { .. }
                | DefTInner::VoidT(_)
                | DefTInner::NullT(_)
        )
    {
        let quick_mem = match u.deref() {
            TypeInner::UnionT(_, rep) => {
                if !rep.is_optimized_finally() {
                    rep.optimize(
                        cx,
                        |cx, t1, t2| concrete_type_eq::eq_with_env(cx, env, t1, t2),
                        |cx, ts: &mut dyn Iterator<Item = &Type>| {
                            type_mapper::union_flatten(cx, ts.duped())
                        },
                        |cx, t| cx.find_resolved(t),
                        |cx, id| cx.find_props(id),
                    );
                }
                union_rep::quick_mem_enum(
                    cx,
                    |_, t1, t2| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2),
                    l,
                    rep,
                )
            }
            _ => match union_rep::canon(u) {
                Some(_) if type_util::quick_subtype(None::<&mut fn(&Type)>, l, u) => {
                    union_rep::QuickMemResult::Yes
                }
                Some(u_enum) if union_rep::canon(l).as_ref() != Some(&u_enum) => {
                    union_rep::QuickMemResult::No
                }
                _ => union_rep::QuickMemResult::Unknown,
            },
        };
        match quick_mem {
            union_rep::QuickMemResult::Yes => {
                flow_js_utils::update_lit_type_from_annot(cx, env, l);
                return Ok(true);
            }
            union_rep::QuickMemResult::No => return Ok(false),
            union_rep::QuickMemResult::Conditional(_) | union_rep::QuickMemResult::Unknown => {}
        }
    }
    match speculation_kit::try_singleton_throw_on_failure(
        cx,
        env,
        trace,
        l.dupe(),
        use_op,
        u.dupe(),
    ) {
        Ok(()) => Ok(true),
        Err(FlowJsException::SpeculationSingletonError) => Ok(false),
        Err(e) => Err(e),
    }
}

struct ImplicitInstantiationVisitor<'a> {
    tparams_map: &'a BTreeMap<SubstName, TypeParam>,
}

impl TypeVisitor<(Marked<SubstName>, FlowOrdSet<SubstName>)> for ImplicitInstantiationVisitor<'_> {
    fn type_<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        pole: Polarity,
        acc: (Marked<SubstName>, FlowOrdSet<SubstName>),
        t: &Type,
    ) -> (Marked<SubstName>, FlowOrdSet<SubstName>) {
        let (mut marked, tparam_names) = acc;
        match t.deref() {
            TypeInner::GenericT(deref!(GenericTData { name: s, .. })) => {
                if tparam_names.contains(s) {
                    match marked.add(s.dupe(), pole) {
                        None => (marked, tparam_names),
                        Some(_) => match self.tparams_map.get(s) {
                            None => (marked, tparam_names),
                            Some(tparam) => {
                                let bound = tparam.bound.dupe();
                                self.type_(cx, pole, (marked, tparam_names), &bound)
                            }
                        },
                    }
                } else {
                    type_visitor::type_default(self, cx, pole, (marked, tparam_names), t)
                }
            }
            TypeInner::ThisInstanceT(data)
                if matches!(
                    data.instance.inst.inst_kind,
                    flow_typing_type::type_::InstanceKind::InterfaceKind { inline: true, .. }
                ) && data.instance.inst.class_name.as_deref() == Some("ThisType") =>
            {
                (marked, tparam_names)
            }
            // We remove any tparam names from the map when entering a PolyT to avoid naming conflicts.
            TypeInner::DefT(_, def_t) => {
                if let DefTInner::InstanceT(inst) = def_t.deref()
                    && matches!(
                        inst.inst.inst_kind,
                        flow_typing_type::type_::InstanceKind::InterfaceKind { inline: true, .. }
                    )
                    && inst.inst.class_name.as_deref() == Some("ThisType")
                {
                    return (marked, tparam_names);
                }
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams,
                        t_out: t,
                        ..
                    }),
                ) = def_t.deref()
                {
                    let mut tparam_names_prime = tparam_names.clone();
                    for tp in tparams.iter() {
                        tparam_names_prime.remove(&tp.name);
                    }
                    let (marked, _) = self.type_(cx, pole, (marked, tparam_names_prime), t);
                    // TODO(jmbrown): Handle defaults on type parameters
                    (marked, tparam_names)
                } else {
                    type_visitor::type_default(self, cx, pole, (marked, tparam_names), t)
                }
            }
            TypeInner::TypeAppT(deref!(TypeAppTData { type_, targs, .. })) => {
                self.typeapp(targs, cx, pole, (marked, tparam_names), type_)
            }
            // ThisTypeAppT is created from a new expression, which cannot be used as an annotation,
            // so we do not special case it like we do with TypeAppT
            _ => type_visitor::type_default(self, cx, pole, (marked, tparam_names), t),
        }
    }
}

impl ImplicitInstantiationVisitor<'_> {
    fn typeapp<'cx>(
        &mut self,
        targs: &[Type],
        cx: &mut Context<'cx>,
        pole: Polarity,
        acc: (Marked<SubstName>, FlowOrdSet<SubstName>),
        type_: &Type,
    ) -> (Marked<SubstName>, FlowOrdSet<SubstName>) {
        fn loop_<'cx>(
            visitor: &mut ImplicitInstantiationVisitor,
            cx: &mut Context<'cx>,
            pole: Polarity,
            mut acc: (Marked<SubstName>, FlowOrdSet<SubstName>),
            tparams: Option<&[TypeParam]>,
            targs: &[Type],
        ) -> (Marked<SubstName>, FlowOrdSet<SubstName>) {
            match (tparams, targs) {
                // Any arity erors are already handled in Flow_js
                (_, []) => acc,
                (Some([]), _) => acc,
                (None, [targ, rest @ ..]) => {
                    // In the absence of tparams we will just visit the args with a neutral polarity.
                    let param_polarity = Polarity::Neutral;
                    acc = visitor.type_(cx, param_polarity, acc, targ);
                    loop_(visitor, cx, pole, acc, None, rest)
                }
                (Some([tparam, rest_tparams @ ..]), [targ, rest_targs @ ..]) => {
                    let param_polarity =
                        Polarity::mult(pole, tparam.polarity.unwrap_or(Polarity::Neutral));
                    acc = visitor.type_(cx, param_polarity, acc, targ);
                    loop_(visitor, cx, pole, acc, Some(rest_tparams), rest_targs)
                }
            }
        }

        let resolved = get_t(cx, type_);
        match resolved.deref() {
            TypeInner::AnnotT(_, t, _) => self.typeapp(targs, cx, pole, acc, t),
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::PolyT(_)) => {
                if let DefTInner::PolyT(deref!(PolyTData { tparams, .. })) = def_t.deref() {
                    loop_(self, cx, pole, acc, Some(tparams), targs)
                } else {
                    unreachable!()
                }
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT) => {
                loop_(self, cx, pole, acc, None, targs)
            }
            TypeInner::AnyT(..) => loop_(self, cx, pole, acc, None, targs),
            _ => loop_(self, cx, pole, acc, None, targs),
        }
    }
}

/// The types that the reversal of a spread takes away from its result, in order: its accumulated
/// elements, then its remaining operands.
fn spread_reversal_rests<'cx>(
    cx: &mut Context<'cx>,
    r: &Reason,
    todo_rev: &flow_data_structure_wrapper::list::FlowOcamlList<object::spread::Operand>,
    acc_elements: &flow_data_structure_wrapper::list::FlowOcamlList<object::spread::AccElement>,
    literal: ObjLiteral,
) -> Vec<Type> {
    let inline_slice_to_t = |cx: &mut Context<'cx>, s: &object::spread::OperandSlice| -> Type {
        let obj_kind = obj_type::obj_kind_from_dicts(s.dicts.to_vec(), ObjKind::Exact);
        let t = obj_type::mk_with_proto(
            cx,
            r.dupe(),
            obj_kind,
            None,
            Some(s.prop_map.dupe()),
            None,
            Type::new(TypeInner::ObjProtoT(r.dupe())),
            literal,
        );
        if s.undecided.iter().all(Option::is_none) {
            return t;
        }
        // The spread decides the undecided keys of the slice before it reads it.
        let data = DestructorIgnoreLiteralIndexerKeysData {
            keys: s.undecided.dupe(),
            exact: true,
        };
        indexer_key_kit::make_eval(r.dupe(), t, data, eval::Id::generate_id())
    };

    let slice_to_t = |cx: &mut Context<'cx>, s: &object::Slice| -> Type {
        let props: properties::PropertiesMap = s.props.dupe();
        obj_type::mk_with_proto(
            cx,
            r.dupe(),
            s.flags.obj_kind.clone(),
            None,
            Some(props),
            None,
            Type::new(TypeInner::ObjProtoT(r.dupe())),
            literal,
        )
    };

    let mut rests = Vec::new();
    for e in acc_elements.iter() {
        match e {
            object::spread::AccElement::InlineSlice(s) => rests.push(inline_slice_to_t(cx, s)),
            object::spread::AccElement::ResolvedSlice(resolved) => {
                rests.extend(resolved.0.iter().map(|s| slice_to_t(cx, s)))
            }
        }
    }
    for o in todo_rev.iter() {
        rests.push(match o {
            object::spread::Operand::Slice(s) => inline_slice_to_t(cx, s),
            object::spread::Operand::Type(t, _) => t.dupe(),
        });
    }
    rests
}

/// Flows `l` without the props of `rest` into `tout`, as the reversal of a spread takes away an
/// operand.
fn flow_spread_reversal_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    r: &Reason,
    l: &Type,
    rest: Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    FlowJs::object_kit_with_env(
        cx,
        env,
        None,
        &unknown_use(),
        r,
        &object::ResolveTool::Resolve(object::Resolve::Next),
        &object::Tool::Rest(Box::new((
            object::rest::MergeMode::SpreadReversal,
            object::rest::State::One(rest),
        ))),
        l,
        tout,
    )
}

/// The props of a component of component syntax other than its declared props `pmap`, which its
/// config check takes away from the props of an element.
fn component_config_rest<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    pmap: &properties::PropertiesMap,
    literal: bool,
) -> Type {
    obj_type::mk_with_proto(
        cx,
        reason.dupe(),
        ObjKind::Exact,
        None,
        Some(pmap.dupe()),
        None,
        Type::new(TypeInner::ObjProtoT(reason.dupe())),
        ObjLiteral::of_literal(literal),
    )
}

/// Flows `tout` spread with `t_rest` into `t_prime`, as the reversal of a rest puts back the props
/// it removed.
fn flow_rest_reversal<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t_rest: &Type,
    tout: &Type,
    literal: bool,
    t_prime: &TypeCollector,
) -> Result<(), FlowJsException> {
    let options = object::spread::Target::Value {
        make_seal: obj_type::mk_seal(false, false),
        strictness_kind: cx.type_strictness_kind(),
        literal: ObjLiteral::of_literal(literal),
    };
    let state = object::spread::State {
        todo_rev: flow_data_structure_wrapper::list::FlowOcamlList::unit(
            object::spread::Operand::Type(t_rest.dupe(), None),
        ),
        acc: flow_data_structure_wrapper::list::FlowOcamlList::new(),
        spread_id: flow_common::reason::mk_id() as i32,
        union_t: None,
        curr_resolve_idx: 0,
        curr_operand_loc: None,
    };
    FlowJs::object_spread_with_env(
        cx,
        env,
        unknown_use(),
        reason,
        &options,
        state,
        tout,
        t_prime,
    )
}

// The params as a tuple type: `[...params, ...rest]`.
pub(crate) fn reverse_resolve_spread_multiflow_subtype_full_no_resolution<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    params: &[FunParam],
    rest_param: &Option<FunRestParam>,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    // Trailing optional params become optional tuple elements.
    let required_count = params
        .iter()
        .rposition(|param| !param.optional)
        .map_or(0, |index| index + 1);
    let mut tuple_elements = Vec::new();
    let mut tuple_ts = Vec::new();
    for (index, param) in params.iter().enumerate() {
        // Unlike an optional tuple element, an optional param also accepts `undefined`.
        let t = type_util::slot_value_t(&param.t, param.optional);
        let optional = param.optional && index >= required_count;
        let el = type_util::mk_tuple_element(
            type_util::reason_of_t(&t).dupe(),
            t.dupe(),
            param.name.dupe(),
            optional,
            Polarity::Neutral,
        );
        tuple_elements.push(el);
        tuple_ts.push(t);
    }
    let (reason_out, arr_type) = match rest_param {
        None => {
            let elem_t = match tuple_ts.as_slice() {
                [] => empty_t::why(reason.dupe()),
                [t] => t.dupe(),
                [t0, t1, ts @ ..] => Type::new(TypeInner::UnionT(
                    reason.dupe(),
                    union_rep::make(
                        None,
                        union_rep::UnionKind::ImplicitInstantiationKind,
                        t0.dupe(),
                        t1.dupe(),
                        ts.iter().duped().collect::<Rc<[_]>>(),
                    ),
                )),
            };
            let len = tuple_ts.len() as i32;
            let t = ArrType::TupleAT(Box::new(TupleATData {
                elem_t,
                elements: tuple_elements.into(),
                arity: (required_count as i32, len),
                inexact: false,
                rest: None,
                react_dro: None,
                strictness_kind,
                literal: ArrLiteral::NonLiteral,
                fresh: false,
            }));
            let reason_out = reason.dupe().replace_desc(None);
            (reason_out, t)
        }
        // `[...rest]` is `rest`, which keeps a generic rest param.
        Some(FunRestParam(_, _, rest_param_t)) if params.is_empty() => {
            return Ok(rest_param_t.dupe());
        }
        Some(FunRestParam(_, _, rest_param_t)) => {
            let elements = tuple_elements
                .into_iter()
                .map(|el| UnresolvedParam::UnresolvedArg(Box::new(UnresolvedArgData(el, None))))
                .chain(std::iter::once(UnresolvedParam::UnresolvedSpreadArg(
                    Box::new((rest_param_t.dupe(), None)),
                )))
                .collect();
            let reason_out = reason.dupe().replace_desc(None);
            return flow_js_utils::mk_tuple_type(
                cx,
                strictness_kind,
                eval::Id::generate_id(),
                |_cx, use_op, reason, t, destructor, id| {
                    Ok(Type::new(TypeInner::EvalT {
                        type_: t,
                        defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                            use_op,
                            reason,
                            Rc::new(destructor),
                        )),
                        id,
                    }))
                },
                false,
                reason_out,
                elements,
            );
        }
    };
    Ok(Type::new(TypeInner::DefT(
        reason_out,
        DefT::new(DefTInner::ArrT(std::rc::Rc::new(arr_type))),
    )))
}

/// The solution for a type parameter without usable bounds: its default, or else its bound if it
/// is unmarked.
///
/// A type parameter is *marked* with its polarity when the result of the operation mentions it,
/// and the solve does not allow underconstrained type parameters. Nothing observes the solution
/// of an unmarked one. A marked type parameter without usable bounds or a default is always
/// underconstrained (see `underconstrained`), and `reached` says whether a part of the operation
/// reaches it.
fn pin_without_bounds<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: &UseOp,
    tparam: &TypeParam,
    default: Option<&Type>,
    bound: &Type,
    marked: bool,
    reached: bool,
    tparam_binder_reason: &Reason,
    instantiation_reason: &Reason,
) -> Result<Type, FlowJsException> {
    match (marked, default) {
        (false, default) => {
            let inferred = default.unwrap_or(bound).dupe();
            flow_typing_debug::verbose::print_if_verbose_lazy(cx, None, None, None, || {
                vec![format!(
                    "Constant type parameter {} is pinned to {}",
                    tparam.name.string_of_subst_name(),
                    flow_typing_debug::dump_t(Some(3), cx, &inferred),
                )]
            });
            Ok(inferred)
        }
        (true, Some(default)) => Ok(default.dupe()),
        (true, None) => underconstrained(
            cx,
            env,
            use_op,
            tparam,
            reached,
            tparam_binder_reason,
            instantiation_reason,
        ),
    }
}

/// A type parameter that a solve can't determine: a placeholder outside checking mode, and an
/// `underconstrained-implicit-instantiation` error in checking mode. The placeholder is `reached`
/// when a part of the operation reaches the type parameter (see
/// `PlaceholderTData::reached`).
fn underconstrained<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: &UseOp,
    tparam: &TypeParam,
    reached: bool,
    tparam_binder_reason: &Reason,
    instantiation_reason: &Reason,
) -> Result<Type, FlowJsException> {
    if !matches!(*cx.typing_mode(), TypingMode::CheckingMode) {
        return Ok(cx.mk_placeholder(
            tparam_binder_reason.dupe(),
            mixed_t::why(tparam_binder_reason.dupe()),
            reached,
        ));
    }
    flow_js_utils::add_output_with_env(
        cx,
        env,
        ErrorMessage::EImplicitInstantiationUnderconstrainedError(Box::new(
            EImplicitInstantiationUnderconstrainedErrorData {
                call: ImplicitInstantiationReferenceData {
                    loc: instantiation_reason.loc().dupe(),
                    kind: implicit_instantiation_reference_kind(use_op)
                        .map(|kind| kind.dupe())
                        .unwrap_or(ImplicitInstantiationReferenceKind::Call(None)),
                },
                type_param_loc: tparam.reason.loc().dupe(),
                type_param_name: tparam.name.string_of_subst_name().dupe(),
                use_op: use_op.dupe(),
            },
        )),
    )?;
    Ok(any_t::why(
        AnySource::AnyError(None),
        tparam_binder_reason.dupe(),
    ))
}

fn log_pinned(cx: &mut Context<'_>, tparam: &TypeParam, inferred: &Type) {
    flow_typing_debug::verbose::print_if_verbose_lazy(cx, None, None, None, || {
        vec![format!(
            "Type parameter {} is pinned to {}",
            tparam.name.string_of_subst_name(),
            flow_typing_debug::dump_t(Some(3), cx, inferred),
        )]
    });
}

fn force_type_arguments(cx: &mut Context<'_>, targs: &[Targ]) {
    struct Forcer {
        seen: BTreeSet<i32>,
        // Whether the walk skipped a state that is being forced, which can gain unforced lazy
        // tvars later, so the seen tvars are not fully forced.
        //
        // An EvalT missing from `evaluated` does not make the walk incomplete. Annotation EvalTs
        // of the checked file are evaluated when converted, and evaluations during a solve are
        // rolled back, so counting it would keep walks through generic library types from ever
        // being recorded.
        incomplete: bool,
    }

    impl TypeVisitor<()> for Forcer {
        fn tvar<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            (): (),
            reason: &Reason,
            id: u32,
        ) {
            // A tvar of another file, such as one of a library type, raises no error of the
            // checked file when forced.
            if reason.loc().source() != Some(cx.file()) {
                return;
            }
            let id = id as i32;
            if cx.is_fully_forced_tvar(id) || !self.seen.insert(id) {
                return;
            }
            match cx.find_constraints(id) {
                constraint::Constraints::FullyResolved(state)
                    if !cx.is_active_tvar_forcing_state(state) =>
                {
                    let state = state.clone();
                    let t = cx.force_fully_resolved_tvar(&state);
                    self.type_(cx, pole, (), &t);
                }
                constraint::Constraints::Resolved(t) => {
                    let t = t.dupe();
                    self.type_(cx, pole, (), &t);
                }
                _ => self.incomplete = true,
            }
        }
    }

    let mut forcer = Forcer {
        seen: BTreeSet::new(),
        incomplete: false,
    };
    for targ in targs {
        if let Targ::ExplicitArg(t, _) = targ {
            forcer.type_(cx, Polarity::Positive, (), t);
        }
    }
    if !forcer.incomplete {
        cx.add_fully_forced_tvars(forcer.seen);
    }
}

// Checks the operation of `check` with the poly type instantiated with its explicit type
// arguments, and for the others, with `inferred`. Returns the result of the operation, if it has
// one.
fn check_instantiation<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    check: &ImplicitInstantiationCheck,
    inferred: &[Type],
) -> Result<Option<Type>, FlowJsException> {
    let (ref use_op, ref reason_op, ref op) = check.operation;
    let reason_tapp = type_util::reason_of_t(&check.lhs);
    let (ref tparams_loc, ref tparams, ref t_out, _) = check.poly_t;

    let merge_targs = |cx: &mut Context<'cx>,
                       explicit_targs: Option<&[Targ]>|
     -> Result<Vec<Type>, FlowJsException> {
        if let Some(explicit_targs) = explicit_targs
            && explicit_targs.len() > tparams.len()
        {
            flow_js_utils::add_output_with_env(
                cx,
                env,
                ErrorMessage::ETooManyTypeArgs(Box::new(ETooManyTypeArgsData {
                    reason_tapp: flow_js_utils::instantiation_kit::type_arg_arity_target(
                        reason_tapp.loc().dupe(),
                        reason_tapp,
                        Some(t_out),
                    ),
                    arity_loc: tparams_loc.dupe(),
                    maximum_arity: tparams.len() as i32,
                })),
            )?;
        }
        let mut targs = Vec::with_capacity(tparams.len());
        for (i, tparam) in tparams.iter().enumerate() {
            let targ = match explicit_targs.map(|explicit_targs| explicit_targs.get(i)) {
                Some(None) => {
                    if tparam.default.is_none() {
                        flow_js_utils::add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::ETooFewTypeArgs(Box::new(ETooFewTypeArgsData {
                                reason_tapp:
                                    flow_js_utils::instantiation_kit::type_arg_arity_target(
                                        reason_tapp.loc().dupe(),
                                        reason_tapp,
                                        Some(t_out),
                                    ),
                                arity_loc: tparams_loc.dupe(),
                                minimum_arity: flow_js_utils::poly_minimum_arity(tparams) as i32,
                            })),
                        )?;
                    }
                    inferred[i].dupe()
                }
                Some(Some(Targ::ExplicitArg(t, _))) => t.dupe(),
                // The solve adds its solution to the collector of `_`.
                None | Some(Some(Targ::ImplicitArg(_))) => inferred[i].dupe(),
            };
            targs.push(targ);
        }
        Ok(targs)
    };
    let explicit_targs = |targs: &[Type]| -> Rc<[Targ]> {
        targs
            .iter()
            .duped()
            .map(|t| Targ::ExplicitArg(t, None))
            .collect()
    };
    let instance = |cx: &mut Context<'cx>, targs: &[Type]| {
        // The call being checked instantiates the definition.
        let strictness_kind = cx.type_strictness_kind();
        FlowJs::mk_typeapp_instance_with_env(
            cx,
            env,
            None,
            use_op.dupe(),
            reason_op,
            reason_tapp,
            true,
            &check.lhs,
            targs.iter().duped().collect(),
            strictness_kind,
        )
    };

    let has_output = !matches!(op, Operation::SubtypeLowerPoly(_));
    let collector = TypeCollector::create();
    match op {
        Operation::Call(calltype) => {
            let targs = merge_targs(cx, calltype.call_targs.as_deref())?;
            let call = CallTData {
                use_op: use_op.dupe(),
                reason: reason_op.dupe(),
                call_action: Box::new(CallAction::Funcalltype(Box::new(FuncallType {
                    call_targs: Some(explicit_targs(&targs)),
                    call_tout: collector.dupe(),
                    call_this_t: calltype.call_this_t.dupe(),
                    call_args_tlist: calltype.call_args_tlist.dupe(),
                    call_strict_arity: calltype.call_strict_arity,
                    call_speculation_hint_state: calltype.call_speculation_hint_state.dupe(),
                    call_specialized_callee: calltype.call_specialized_callee.clone(),
                }))),
                return_hint: hint_unavailable(),
            };
            FlowJs::call_with_env(cx, env, None, &call, &check.lhs)?;
        }
        Operation::SubtypeLowerPoly(u) => {
            let targs = merge_targs(cx, None)?;
            let lower_t = instance(cx, &targs)?;
            FlowJs::flow_t_with_env(cx, env, use_op.dupe(), &lower_t, u)?;
        }
        Operation::Method {
            prop_reason,
            propref,
            call,
            optional_chain,
        } => {
            let targs = merge_targs(cx, None)?;
            let methodcalltype = MethodCallType {
                meth_tout: collector.dupe(),
                ..call.clone()
            };
            let method_action = match optional_chain {
                Some(chain) => MethodAction::ChainM(Box::new(ChainMData {
                    exp_reason: chain.exp_reason.dupe(),
                    lhs_reason: chain.lhs_reason.dupe(),
                    lhs_expression: chain.lhs_expression.dupe(),
                    methodcalltype,
                    voided_out_collector: None,
                    return_hint: hint_unavailable(),
                    specialized_callee: None,
                })),
                None => MethodAction::CallM(Box::new(CallMData {
                    methodcalltype,
                    return_hint: hint_unavailable(),
                    specialized_callee: None,
                })),
            };
            let lower_t = instance(cx, &targs)?;
            FlowJs::method_with_env(
                cx,
                env,
                None,
                &lower_t,
                &MethodTData {
                    use_op: use_op.dupe(),
                    reason: reason_op.dupe(),
                    prop_reason: prop_reason.dupe(),
                    propref: Box::new(propref.clone()),
                    method_action: Box::new(method_action),
                },
            )?;
        }
        Operation::Constructor(explicit, call_args) => {
            let targs = merge_targs(cx, explicit.as_deref())?;
            FlowJs::construct_with_env(
                cx,
                env,
                None,
                &check.lhs,
                &Construct {
                    use_op: use_op.dupe(),
                    reason: reason_op.dupe(),
                    targs: Some(explicit_targs(&targs)),
                    args: call_args.dupe(),
                    tout: collector.dupe(),
                    return_hint: hint_unavailable(),
                    specialized_ctor: None,
                },
            )?;
        }
        Operation::ReactJSX {
            jsx_props,
            targs: explicit,
        } => {
            let targs = merge_targs(cx, explicit.as_deref())?;
            let lower = instance(cx, &targs)?;
            let tool = react::Tool::CreateElement(Box::new(react::CreateElementData {
                component: lower.dupe(),
                jsx_props: jsx_props.dupe(),
                targs: None,
                tout: collector.dupe(),
                return_hint: hint_unavailable(),
                inferred_targs: None,
                specialized_component: None,
                specialized_props: None,
            }));
            FlowJs::react_kit_with_env(cx, env, None, use_op, reason_op, &lower, &tool)?;
        }
    }
    Ok(has_output
        .then(|| tvar_resolver::mk_fully_resolved_of_collector(cx, reason_op.dupe(), &collector)))
}

fn type_param_pin_order<'cx>(cx: &mut Context<'cx>, tparams: &[TypeParam]) -> Vec<usize> {
    fn visit(
        index: usize,
        dependencies: &[BTreeSet<usize>],
        visited: &mut [bool],
        order: &mut Vec<usize>,
    ) {
        if visited[index] {
            return;
        }
        visited[index] = true;
        for dependency in &dependencies[index] {
            visit(*dependency, dependencies, visited, order);
        }
        order.push(index);
    }

    let indices = tparams
        .iter()
        .enumerate()
        .map(|(index, tparam)| (tparam.name.dupe(), index))
        .collect::<BTreeMap<_, _>>();
    let dependencies = tparams
        .iter()
        .map(|tparam| {
            let mut dependencies = type_subst::free_var_finder(cx, None, &tparam.bound);
            if let Some(default) = &tparam.default {
                dependencies.extend(type_subst::free_var_finder(cx, None, default));
            }
            dependencies
                .iter()
                .filter_map(|name| indices.get(name).copied())
                .collect::<BTreeSet<_>>()
        })
        .collect::<Vec<_>>();
    let mut visited = vec![false; tparams.len()];
    let mut order = Vec::with_capacity(tparams.len());
    for index in 0..tparams.len() {
        visit(index, &dependencies, &mut visited, &mut order);
    }
    // Postorder is dependency-first. Pin dependents first, while retaining the
    // old reverse-source order for unrelated parameters.
    order.reverse();
    order
}

/// The polarity of each type parameter that the result of `check`'s operation mentions, or `None`
/// for an operation that implicit instantiation ignores.
fn marks_of_check<'cx>(
    cx: &mut Context<'cx>,
    check: &ImplicitInstantiationCheck,
    allow_underconstrained: bool,
) -> Option<Marked<SubstName>> {
    let (_, ref tparams, ref t, _) = check.poly_t;
    let (_, _, ref op) = check.operation;
    let resolved_t = get_t(cx, t);
    let bail_out = None;
    let marked_tparams = match (resolved_t.deref(), op) {
        (_, Operation::SubtypeLowerPoly(_) | Operation::Method { .. }) => Marked::new(),
        (TypeInner::DefT(_, def_t), _) => match (def_t.deref(), op) {
            // A JSX element is typed by its component's render type, which does not expose the
            // props, so no type parameter is observable in the result and an unconstrained one
            // can take its bound.
            (DefTInner::ReactAbstractComponentT(_), _)
            | (DefTInner::FunT(..), Operation::ReactJSX { .. }) => Marked::new(),
            // The solve drops the polarities if it allows underconstrained type parameters.
            (DefTInner::FunT(..), _) if allow_underconstrained => Marked::new(),
            (DefTInner::FunT(_, funtype), _) => {
                let tparams_map: BTreeMap<SubstName, TypeParam> = tparams
                    .iter()
                    .map(|tparam| (tparam.name.dupe(), tparam.dupe()))
                    .collect();
                let tparam_names: FlowOrdSet<SubstName> =
                    tparams.iter().map(|tparam| tparam.name.dupe()).collect();
                let mut visitor = ImplicitInstantiationVisitor {
                    tparams_map: &tparams_map,
                };
                let (marked_tparams, _) = visitor.type_(
                    cx,
                    Polarity::Positive,
                    (Marked::new(), tparam_names),
                    &funtype.return_t,
                );
                marked_tparams
            }
            // This case is hit when calling a static function. We will implicitly
            // instantiate the type variables on the class, but using an instance's
            // type params in a static method does not make sense. We ignore this case
            // intentionally
            (DefTInner::ClassT(inner), Operation::Call(_))
                if matches!(inner.deref(), TypeInner::ThisInstanceT(..)) =>
            {
                return bail_out;
            }
            (DefTInner::ClassT(inner), _)
                if matches!(inner.deref(), TypeInner::ThisInstanceT(..)) =>
            {
                tparams.iter().fold(Marked::new(), |mut marked, tparam| {
                    marked.add(
                        tparam.name.dupe(),
                        tparam.polarity.unwrap_or(Polarity::Neutral),
                    );
                    marked
                })
            }
            _ => return bail_out,
        },
        _ => return bail_out,
    };
    Some(marked_tparams)
}

fn with_scoped_constraint_cache<'cx, T>(
    cx: &mut Context<'cx>,
    owns_scope: bool,
    f: impl FnOnce(&mut Context<'cx>) -> Result<T, FlowJsException>,
) -> Result<T, FlowJsException> {
    if !owns_scope {
        return f(cx);
    }
    let level = cx.constraint_cache().level_count();
    cx.constraint_cache_mut().push_level();
    let result = f(cx);
    cx.constraint_cache_mut().truncate_to(level);
    result
}

/// The element type of an empty array literal decomposed from its hint `t`, or `None` if the hint
/// says nothing about it.
pub fn empty_array_element<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let owns_scope = env.primitive_literal_checks_id() == 0;
    let env = &env.solving_implicit_instantiation();
    with_scoped_constraint_cache(cx, owns_scope, |cx| {
        walk::solve_empty_array_element(cx, env, None, reason, t)
    })
}

/// The bounds the walk records for a marker: the types it must be a supertype of, a subtype of,
/// or equal to, in the order the walk met them.
pub struct MarkerBounds {
    pub lower: Vec<Type>,
    pub upper: Vec<Type>,
    pub exact: Vec<Type>,
}

impl MarkerBounds {
    /// The lower bounds a type variable in place of the marker would have: the exact bounds and
    /// the lower ones.
    pub fn into_lowers(self) -> impl Iterator<Item = Type> {
        self.exact.into_iter().chain(self.lower)
    }

    /// The upper bounds a type variable in place of the marker would have: the exact bounds and
    /// the upper ones.
    pub fn into_uppers(self) -> impl Iterator<Item = Type> {
        self.exact.into_iter().chain(self.upper)
    }
}

/// The bounds the walk records for each of `n` markers for `l` to be a subtype of `u`, where `mk`
/// builds `l` and `u` with the markers.
pub fn bounds_of_subtyping<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: Option<DepthTrace>,
    reason: &Reason,
    n: usize,
    mk: impl FnOnce(&mut Context<'cx>, &[Type]) -> (Type, Type),
) -> Result<Vec<MarkerBounds>, FlowJsException> {
    let owns_scope = env.primitive_literal_checks_id() == 0;
    let env = &env.solving_implicit_instantiation();
    with_scoped_constraint_cache(cx, owns_scope, |cx| {
        walk::bounds_of_subtyping(cx, env, trace, reason, n, false, mk)
    })
}

/// As `bounds_of_subtyping`, for the speculative flows of a hint: each member of a type without
/// markers flows alone, and one that does not fit the other type gives nothing.
pub fn bounds_of_speculative_subtyping<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    n: usize,
    mk: impl FnOnce(&mut Context<'cx>, &[Type]) -> (Type, Type),
) -> Result<Vec<MarkerBounds>, FlowJsException> {
    let owns_scope = env.primitive_literal_checks_id() == 0;
    let env = &env.solving_implicit_instantiation();
    with_scoped_constraint_cache(cx, owns_scope, |cx| {
        walk::bounds_of_subtyping(cx, env, None, reason, n, true, mk)
    })
}

/// The `TNext` of the iterable `t`, or of the async iterable when `async_`: what walking `t`
/// against `Iterable<mixed, mixed, N>` says about `N`, or `None` if it says nothing.
pub fn iterable_next<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    async_: bool,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let owns_scope = env.primitive_literal_checks_id() == 0;
    let env = &env.solving_implicit_instantiation();
    let name = if async_ { "AsyncIterable" } else { "Iterable" };
    with_scoped_constraint_cache(cx, owns_scope, |cx| {
        walk::solve_marker(cx, env, None, reason, |cx, next| {
            let mixed = mixed_t::why(reason.dupe());
            let targs = vec![mixed.dupe(), mixed, next];
            let iterable = FlowJs::get_builtin_typeapp_with_env(cx, env, reason, None, name, targs);
            (t.dupe(), iterable)
        })
    })
}

mod walk;

pub mod instantiation_solver {

    use super::*;

    /// Solves the type arguments of `check`'s operation by the walk.
    pub fn solve_targs<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        use_op: UseOp,
        allow_underconstrained: bool,
        has_syntactic_hint: bool,
        return_hint: Option<(Type, flow_common::hint::HintKind)>,
        check: &ImplicitInstantiationCheck,
    ) -> Result<
        (
            BTreeMap<subst_name::SubstName, GeneralizedTarg>,
            Vec<(Type, subst_name::SubstName)>,
        ),
        FlowJsException,
    > {
        super::walk::solve_targs(
            cx,
            env,
            trace,
            &use_op,
            allow_underconstrained,
            has_syntactic_hint,
            &return_hint,
            check,
        )
    }

    // The outcome of a sandboxed solve: its result, or `None` if it failed a speculation or hit a
    // limit. Those failures only mean there is no result, as when a hint evaluation fails.
    // Cancellation and timeouts still abort the whole check.
    pub(super) fn sandboxed<T>(
        result: Result<T, FlowJsException>,
    ) -> Result<Option<T>, FlowJsException> {
        match result {
            Ok(t) => Ok(Some(t)),
            Err(
                FlowJsException::Speculative(_)
                | FlowJsException::SpeculationSingletonError
                | FlowJsException::LimitExceeded,
            ) => Ok(None),
            Err(
                e @ (FlowJsException::WorkerCanceled(_)
                | FlowJsException::TimedOut(_)
                | FlowJsException::DebugThrow { .. }),
            ) => Err(e),
        }
    }

    fn is_stuck_conditional_type(t: &Type) -> bool {
        matches!(
            t.deref(),
            TypeInner::NominalT { nominal_type, .. }
                if matches!(
                    nominal_type.nominal_id,
                    nominal::Id::StuckEval(
                        nominal::StuckEvalKind::StuckEvalForConditionalType { .. }
                    )
                )
        )
    }

    /// Returns `true` when `t` is a `GenericT` whose bound resolves to a union (2+ concrete
    /// members) or a stuck conditional type. Keeping such check types deferred avoids eagerly
    /// inferring `infer` parameters from a union bound (which is unsound when `infer` appears in
    /// contravariant/invariant positions, as in `@types/node/stream.d.ts`'s `ComposeTransform`, or
    /// when a distributive conditional would lose distributivity as in `T extends infer U ? [U, U] : empty`),
    /// while preserving Flow's existing evaluation of single-bounded generics such as
    /// `React.ComponentProps<C>`, `Parameters<F>`, and `ReturnType<F>`.
    pub(super) fn is_deferrable_generic<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: &Type,
    ) -> Result<bool, FlowJsException> {
        let TypeInner::GenericT(g) = t.deref() else {
            return Ok(false);
        };
        match g.bound.deref() {
            TypeInner::UnionT(_, _) => Ok(true),
            TypeInner::AnyT(_, _) => Ok(false),
            TypeInner::DefT(_, d)
                if matches!(
                    d.deref(),
                    DefTInner::MixedT(MixedFlavor::MixedEverything, _)
                ) =>
            {
                Ok(false)
            }
            _ if is_stuck_conditional_type(&g.bound) => Ok(true),
            TypeInner::EvalT { .. }
            | TypeInner::TypeAppT(_)
            | TypeInner::AnnotT(..)
            | TypeInner::GenericT(_)
            | TypeInner::OpenT(_) => {
                let members = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx,
                    env,
                    Some(trace),
                    type_util::reason_of_t(&g.bound),
                    &g.bound,
                )?;
                Ok(members.len() >= 2 || members.iter().any(is_stuck_conditional_type))
            }
            _ => Ok(false),
        }
    }

    pub(super) fn should_defer_conditional_check<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        check_t: &Type,
        extends_t: &Type,
    ) -> Result<bool, FlowJsException> {
        if is_deferrable_generic(cx, env, trace, check_t)? {
            return Ok(true);
        }
        if let (TypeInner::DefT(_, cd), TypeInner::DefT(_, ed)) =
            (check_t.deref(), extends_t.deref())
            && let (
                DefTInner::ArrT(deref!(ArrType::TupleAT(check_tup))),
                DefTInner::ArrT(deref!(ArrType::TupleAT(ext_tup))),
            ) = (cd.deref(), ed.deref())
            && !check_tup.inexact
            && !ext_tup.inexact
            && !check_tup.elements.is_empty()
            && check_tup.elements.len() == ext_tup.elements.len()
            && check_tup.elements.iter().all(|el| !el.optional)
            && ext_tup.elements.iter().all(|el| !el.optional)
        {
            for el in check_tup.elements.iter() {
                if is_deferrable_generic(cx, env, trace, &el.t)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn solve_conditional_type_targs<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        reason: &Reason,
        tparams: &[TypeParam],
        check_t: &Type,
        extends_t: &Type,
        true_t: &Type,
        restrictive_placeholders: bool,
    ) -> Result<Option<FlowOrdMap<SubstName, Type>>, FlowJsException> {
        let mut subst_map: FlowOrdMap<SubstName, Type> = match Vec1::try_from_vec(tparams.to_vec())
        {
            Err(_) => FlowOrdMap::new(),
            // The type parameters are inferred as the walk infers those of a call of
            // `<tparams>(extends_t) => true_t` with `check_t`, without underconstrained errors.
            Ok(_) if walk::conditional_fails_by_heads(cx, env, trace, check_t, extends_t) => {
                return Ok(None);
            }
            Ok(tparams_vec1) => {
                let funtype = mk_functiontype(
                    reason.dupe(),
                    None,
                    None,
                    vec![FunParam {
                        name: None,
                        t: extends_t.dupe(),
                        optional: false,
                    }],
                    None,
                    reason.dupe(),
                    flow_common::error_ref::FunctionReferenceKind::FunctionType,
                    None,
                    true_t.dupe(),
                );
                let fun_t = Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::FunT(
                        dummy_static(reason.dupe()),
                        Rc::new(funtype),
                    )),
                ));
                let call = flow_typing_implicit_instantiation_check::Call {
                    call_this_t: unsoundness::bound_fn_this_any(reason.dupe()),
                    call_targs: None,
                    call_args_tlist: Rc::from([CallArg::arg(
                        check_t.dupe(),
                        None,
                        flow_typing_type::type_::InlineArgKind::None,
                    )]),
                    call_strict_arity: false,
                    call_speculation_hint_state: None,
                    call_specialized_callee: None,
                };
                let check = ImplicitInstantiationCheck::of_call(
                    fun_t.dupe(),
                    (
                        reason.loc().dupe(),
                        tparams_vec1,
                        fun_t,
                        TypeStrictnessKind::Flow,
                    ),
                    use_op.dupe(),
                    reason.dupe(),
                    call,
                );
                let errors = cx.errors();
                let solved = sandboxed(walk::solve_conditional_targs(
                    cx, env, trace, use_op, &check,
                ));
                cx.reset_errors(errors);
                let Some((solution, _)) = solved? else {
                    return Ok(None);
                };
                solution
                    .into_iter()
                    .map(|(name, targ)| (name, targ.inferred))
                    .collect()
            }
        };
        let extends_subst = type_subst::subst(
            cx,
            Some(unknown_use()),
            true,
            false,
            type_subst::Purpose::Normal,
            &subst_map,
            extends_t.dupe(),
        );
        let check_env = if restrictive_placeholders {
            env.with_restrictive_placeholders()
        } else {
            env.dupe()
        };
        // A literal of the solution is one of `check_t`, which the check meets where the solution
        // came from. The flow-based solve met a tvar there, so it does not check the literal
        // against a literal type.
        let unchecked: Vec<flow_aloc::ALoc> = subst_map
            .values()
            .flat_map(|t| match t.deref() {
                TypeInner::UnionT(_, rep) => rep.members_iter().duped().collect(),
                _ => vec![t.dupe()],
            })
            .filter(walk::is_value_literal)
            .map(|t| type_util::reason_of_t(&t).loc().dupe())
            .filter(|loc| !env.is_primitive_literal_checked(loc))
            .collect();
        let succeeds = speculative_subtyping_succeeds(
            cx,
            &check_env,
            trace,
            use_op.dupe(),
            check_t,
            &extends_subst,
        )?;
        for loc in &unchecked {
            env.unrecord_primitive_literal_check(loc);
        }
        if !succeeds {
            return Ok(None);
        }
        // As in TypeScript, an inferred type that doesn't fit its bound is replaced by the bound,
        // and the extends type is checked again.
        let mut replaced_by_bound = false;
        for tp in tparams {
            let Some(inferred) = subst_map.get(&tp.name) else {
                continue;
            };
            // The bound that the positions of an `infer` type imply comes from the extends type
            // as it is now, with the type arguments of the conditional type in place. A bound is
            // checked with the solution in place of the `infer` types it mentions.
            let bound = if FlowJs::is_infer_type_implied_bound(tp) {
                FlowJs::infer_type_implied_bound(cx, Some(use_op), &tp.reason, &tp.name, extends_t)?
            } else {
                tp.bound.dupe()
            };
            let bound = type_subst::subst(
                cx,
                Some(use_op.dupe()),
                true,
                false,
                type_subst::Purpose::Normal,
                &subst_map,
                bound,
            );
            if !speculative_subtyping_succeeds(cx, env, trace, unknown_use(), inferred, &bound)? {
                subst_map.insert(tp.name.dupe(), bound);
                replaced_by_bound = true;
            }
        }
        if replaced_by_bound {
            let extends_subst = type_subst::subst(
                cx,
                Some(unknown_use()),
                true,
                false,
                type_subst::Purpose::Normal,
                &subst_map,
                extends_t.dupe(),
            );
            if !speculative_subtyping_succeeds(
                cx,
                &check_env,
                trace,
                use_op.dupe(),
                check_t,
                &extends_subst,
            )? {
                return Ok(None);
            }
        }
        Ok(Some(subst_map))
    }
}

pub mod kit {
    use super::instantiation_solver::should_defer_conditional_check;
    use super::instantiation_solver::solve_conditional_type_targs;
    use super::instantiation_solver::solve_targs;
    use super::*;

    /// The type arguments to instantiate the generic value `l` with when it flows to `u` during a
    /// solve: the ones `check_polymorphic_lower` finds, or placeholders if it finds none.
    pub(crate) fn polymorphic_lower_targs<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        l: &Type,
        tparams: &[TypeParam],
        u: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        let targs = check_polymorphic_lower(cx, env, trace, l, u)?;
        Ok(if targs.len() == tparams.len() {
            targs.to_vec()
        } else {
            tparams
                .iter()
                .map(|tparam| {
                    cx.mk_placeholder(
                        tparam.reason.dupe(),
                        mixed_t::why(tparam.reason.dupe()),
                        false,
                    )
                })
                .collect()
        })
    }

    /// Checks the generic value `l` against `u`, the type it flows to, and returns the type
    /// arguments to instantiate `l` with.
    ///
    /// The examples use
    ///
    ///   declare function id<T>(x: T): T;
    ///   declare function compose<A, B, C>(f: (B) => C, g: (A) => B): (A) => C;
    ///
    /// A type argument that the check does not decide is its bound. In `compose(id, id)`,
    /// nothing decides either `id`'s `T`, so `compose(id, id)('a')` is `unknown`.
    pub(super) fn check_polymorphic_lower<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: Option<DepthTrace>,
        l: &Type,
        u: &Type,
    ) -> Result<Rc<[Type]>, FlowJsException> {
        let TypeInner::DefT(_, def_t) = l.deref() else {
            return Ok(Rc::from([]));
        };
        let DefTInner::PolyT(deref!(PolyTData { tparams, .. })) = def_t.deref() else {
            return Ok(Rc::from([]));
        };
        let placeholders = || {
            tparams
                .iter()
                .map(|tparam| {
                    placeholder_t::why(tparam.reason.dupe(), mixed_t::why(tparam.reason.dupe()))
                })
                .collect()
        };
        let nested_env = env.without_speculation().solving_implicit_instantiation();
        let poly_t = match l.deref() {
            TypeInner::DefT(_, def_t)
                if let DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams_loc,
                        tparams,
                        t_out,
                        strictness_kind,
                        ..
                    }),
                ) = def_t.deref() =>
            {
                (
                    tparams_loc.dupe(),
                    Vec1::try_from_vec(tparams.to_vec())
                        .expect("should have nonempty polymorphic type parameters"),
                    t_out.dupe(),
                    *strictness_kind,
                )
            }
            _ => return Ok(placeholders()),
        };
        let check = ImplicitInstantiationCheck {
            lhs: l.dupe(),
            poly_t,
            operation: (
                unknown_use(),
                type_util::reason_of_t(u).dupe(),
                Operation::SubtypeLowerPoly(u.dupe()),
            ),
        };
        // The check is sandboxed: its errors are dropped, and the caches are restored so that a
        // later flow of the same types is not skipped as already done. The real flow of `l`,
        // instantiated with these type arguments, reports the errors.
        let original_errors = cx.errors();
        let solution = cx.run_and_rolled_back_cache(|cx| {
            solve_targs(
                cx,
                &nested_env,
                trace,
                unknown_use(),
                false,
                false,
                None,
                &check,
            )
        });
        cx.reset_errors(original_errors);
        let Some((solution, _)) = super::instantiation_solver::sandboxed(solution)? else {
            return Ok(placeholders());
        };
        Ok(tparams
            .iter()
            .map(|tparam| match solution.get(&tparam.name) {
                Some(targ) => targ.generalized.dupe(),
                None => {
                    placeholder_t::why(tparam.reason.dupe(), mixed_t::why(tparam.reason.dupe()))
                }
            })
            .collect())
    }

    // Where in the polytype body a tparam occurrence sits, for per-occurrence routing of
    // inferred vs generalized targs. In `mymap<T, U>(xs: Array<T>, cb: (x: T) => U): Array<U>`
    // called as `mymap(strs, x => ['x'])`, when the call is checked against the instantiated
    // signature:
    // - `xs: Array<T>` is CallbackSupplied; `x: T` and the outer `Array<U>` are Plain. All
    //   three keep the generalized targ: the caller's array is checked against
    //   `Array<string>` and the caller receives `Array<string>`, never narrowed to the
    //   call-site literal `'x'`.
    // - The callback return `U` is UserCallbackReturn, so it takes the inferred targ and the
    //   body `['x']` checks against `Array<'x'>` instead of tripping invariance against
    //   `Array<string>`.
    // Only callback returns take the inferred targ; all other occurrences share one
    // generalized targ.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Zone {
        // A position inside an outermost-FunT param: any FunT here is a user-supplied callback.
        CallbackSupplied,
        // Inside the return of a user-supplied callback: uses the inferred targ.
        UserCallbackReturn,
        // Caller-facing: uses the generalized targ.
        Plain,
    }

    // (zone, tparams bound by enclosing PolyT/ThisInstanceT, is outermost FunT)
    type InwardSplitCx = (Zone, BTreeSet<SubstName>, bool);

    // Renames occurrences of `targets` in `UserCallbackReturn` zones to fresh names, so that a
    // single substitution can map them to inferred targs and the rest to generalized ones.
    struct InwardSplitter<'a> {
        targets: &'a BTreeMap<SubstName, GeneralizedTarg>,
        renames: BTreeMap<SubstName, SubstName>,
        used: FlowOrdSet<SubstName>,
    }

    impl<'cx> TypeMapper<'cx, InwardSplitCx> for InwardSplitter<'_> {
        fn tvar(
            &mut self,
            _cx: &mut Context<'cx>,
            _map_cx: &InwardSplitCx,
            _r: &Reason,
            id: u32,
        ) -> u32 {
            id
        }

        fn exports(
            &mut self,
            cx: &mut Context<'cx>,
            map_cx: &InwardSplitCx,
            id: exports::Id,
        ) -> exports::Id {
            type_subst::exports(self, cx, map_cx, id)
        }

        fn call_prop(&mut self, cx: &mut Context<'cx>, map_cx: &InwardSplitCx, id: i32) -> i32 {
            type_subst::call_prop(self, cx, map_cx, id)
        }

        fn props(
            &mut self,
            cx: &mut Context<'cx>,
            map_cx: &InwardSplitCx,
            id: properties::Id,
        ) -> properties::Id {
            type_subst::props(self, cx, map_cx, id)
        }

        fn eval_id(
            &mut self,
            _cx: &mut Context<'cx>,
            _map_cx: &InwardSplitCx,
            id: eval::Id,
        ) -> eval::Id {
            id
        }

        fn type_(&mut self, cx: &mut Context<'cx>, map_cx: &InwardSplitCx, t: Type) -> Type {
            let (zone, bound, is_outermost_funt) = map_cx;
            match t.deref() {
                TypeInner::GenericT(generic)
                    if *zone == Zone::UserCallbackReturn
                        && self.targets.contains_key(&generic.name)
                        && !bound.contains(&generic.name) =>
                {
                    let name = self
                        .renames
                        .entry(generic.name.dupe())
                        .or_insert_with(|| {
                            // Minted against every free name in the polytype body, so a
                            // rename can never alias an unrelated generic.
                            let fresh = alpha_rename::subst_name(&generic.name, &self.used);
                            self.used.insert(fresh.dupe());
                            fresh
                        })
                        .dupe();
                    Type::new(TypeInner::GenericT(Box::new(GenericTData {
                        name,
                        ..(**generic).clone()
                    })))
                }
                TypeInner::DefT(r, def_t) if let DefTInner::FunT(statics, ft) = def_t.deref() => {
                    // The outermost FunT's params are what the user supplies, and its return faces
                    // the caller. A FunT nested in a user-supplied position is itself a callback:
                    // its return is the callback body's output, its params are values it receives.
                    let (params_zone, return_zone) = if *is_outermost_funt {
                        (Zone::CallbackSupplied, Zone::Plain)
                    } else if *zone != Zone::Plain {
                        (Zone::Plain, Zone::UserCallbackReturn)
                    } else {
                        (Zone::Plain, Zone::Plain)
                    };
                    let params_cx = (params_zone, bound.clone(), false);
                    let return_cx = (return_zone, bound.clone(), false);
                    let this_t = self.type_(cx, &params_cx, ft.this_t.0.dupe());
                    let params: Rc<[FunParam]> = ft
                        .params
                        .iter()
                        .map(|param| FunParam {
                            t: self.type_(cx, &params_cx, param.t.dupe()),
                            ..param.dupe()
                        })
                        .collect();
                    let rest_param = ft.rest_param.as_ref().map(|FunRestParam(name, loc, t)| {
                        FunRestParam(
                            name.dupe(),
                            loc.dupe(),
                            self.type_(cx, &params_cx, t.dupe()),
                        )
                    });
                    let return_t = self.type_(cx, &return_cx, ft.return_t.dupe());
                    let type_guard = ft
                        .type_guard
                        .as_ref()
                        .map(|tg| self.func_type_guard(cx, &return_cx, tg));
                    let unchanged = this_t.ptr_eq(&ft.this_t.0)
                        && params
                            .iter()
                            .zip(ft.params.iter())
                            .all(|(a, b)| a.t.ptr_eq(&b.t))
                        && match (&rest_param, &ft.rest_param) {
                            (Some(a), Some(b)) => a.2.ptr_eq(&b.2),
                            _ => true,
                        }
                        && return_t.ptr_eq(&ft.return_t)
                        && match (&type_guard, &ft.type_guard) {
                            (Some(a), Some(b)) => a.ptr_eq(b),
                            _ => true,
                        };
                    if unchanged {
                        t
                    } else {
                        let ft = FunType {
                            this_t: (this_t, ft.this_t.1.clone()),
                            params,
                            rest_param,
                            return_t,
                            type_guard,
                            ..(**ft).clone()
                        };
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::FunT(statics.dupe(), Rc::new(ft))),
                        ))
                    }
                }
                TypeInner::DefT(_, def_t) if let DefTInner::PolyT(poly) = def_t.deref() => {
                    let mut bound = bound.clone();
                    bound.extend(poly.tparams.iter().map(|tp| tp.name.dupe()));
                    type_mapper::type_default(self, cx, &(*zone, bound, *is_outermost_funt), t)
                }
                TypeInner::ThisInstanceT(this) => {
                    let mut bound = bound.clone();
                    bound.insert(this.subst_name.dupe());
                    type_mapper::type_default(self, cx, &(*zone, bound, *is_outermost_funt), t)
                }
                TypeInner::EvalT {
                    type_, defer_use_t, ..
                } => {
                    let type_prime = self.type_(cx, map_cx, type_.dupe());
                    let destructor_prime = self.destructor(cx, map_cx, defer_use_t.2.dupe());
                    if type_.ptr_eq(&type_prime) && Rc::ptr_eq(&defer_use_t.2, &destructor_prime) {
                        t
                    } else {
                        flow_cache::eval::id(
                            cx,
                            type_prime,
                            TypeDestructorT::new(TypeDestructorTInner(
                                defer_use_t.0.dupe(),
                                defer_use_t.1.dupe(),
                                destructor_prime,
                            )),
                        )
                    }
                }
                _ => type_mapper::type_default(self, cx, map_cx, t),
            }
        }
    }

    // A generic callback pins its own tparams from both the param side and the
    // return side, so routing those sides to different precisions breaks the
    // callback's internal coherence. Conservatively matches any generic
    // argument; non-callback generic values rarely widen, so they skip anyway.
    fn has_generic_arg<'cx>(cx: &mut Context<'cx>, check: &ImplicitInstantiationCheck) -> bool {
        let args: &[CallArg] = match &check.operation.2 {
            Operation::Call(calltype) => calltype.call_args_tlist.as_ref(),
            Operation::Constructor(_, args) => args.as_ref(),
            Operation::Method { call, .. } => call.meth_args_tlist.as_ref(),
            _ => return false,
        };
        args.iter().any(|arg| {
            let t = match &**arg {
                CallArgInner::Arg(t, _, _) => t,
                CallArgInner::SpreadArg(spread) => &spread.0,
            };
            matches!(
                cx.find_resolved(t).deref(),
                TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::PolyT(_))
            )
        })
    }

    /// An `OpenT` indirection of `t`, the type `instantiate_poly_with_subst_map` substitutes for
    /// `tparam`. A tvar is the same tvar under the type argument's reason, and any other type is
    /// the content of a resolved tvar.
    fn targ_indirection<'cx>(
        cx: &mut Context<'cx>,
        tparam: &TypeParam,
        reason_op: &Reason,
        reason_tapp: &Reason,
        targ_loc: Option<ALoc>,
        t: &Type,
    ) -> Type {
        let reason = flow_common::reason::mk_reason(None, reason_op.loc().dupe());
        let call_result_loc = match t.deref() {
            TypeInner::OpenT(tvar) => tvar.call_result_loc().map(Dupe::dupe),
            _ => None,
        };
        let implicit = Rc::new(flow_typing_type::type_::ImplicitTypeParam {
            name: tparam.name.dupe(),
            loc_op: reason_op.loc().dupe(),
            tapp_def_loc: reason_tapp.loc().dupe(),
            targ_loc,
            call_result_loc: flow_typing_type::type_::CallResultOptLoc(call_result_loc),
        });
        let id = match t.deref() {
            TypeInner::OpenT(tvar) => tvar.id(),
            _ => {
                let tvar =
                    crate::tvar_resolver::mk_fully_resolved_of_type(cx, reason.dupe(), t.dupe());
                match tvar.deref() {
                    TypeInner::OpenT(tv) => tv.id(),
                    _ => unreachable!("mk_fully_resolved_of_type returns OpenT"),
                }
            }
        };
        Type::new(TypeInner::OpenT(Tvar::new_implicit_type_param(
            reason, id, implicit,
        )))
    }

    fn instantiate_poly_with_subst_map<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        poly_t: &Type,
        subst_map: &BTreeMap<SubstName, GeneralizedTarg>,
        use_op: &UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        skip_routing: bool,
    ) -> Result<Type, FlowJsException> {
        let generalized_targ_map: BTreeMap<SubstName, GeneralizedTarg> = subst_map
            .iter()
            .map(|(name, gt)| {
                // Create an OpenT indirection of inferred result carrying `ImplicitTypeParam`
                // metadata so `type_app_expansion` can detect loops in type expansion.
                //
                // This OpenT indirection is also needed for performance purposes, since it prevents
                // unnecessary deep substitution traversals.
                let generalized_prime = targ_indirection(
                    cx,
                    &gt.tparam,
                    reason_op,
                    reason_tapp,
                    gt.targ_loc.dupe(),
                    &gt.generalized,
                );
                (
                    name.dupe(),
                    GeneralizedTarg {
                        tparam: gt.tparam.dupe(),
                        inferred: gt.inferred.dupe(),
                        generalized: generalized_prime,
                        targ_loc: gt.targ_loc.dupe(),
                        widened: gt.widened,
                    },
                )
            })
            .collect();

        let final_subst_map: FlowOrdMap<SubstName, Type> = generalized_targ_map
            .iter()
            .map(|(name, gt)| (name.dupe(), gt.generalized.dupe()))
            .collect();

        for gt in generalized_targ_map.values() {
            let frame = UseOp::frame(
                VirtualFrameUseOp::TypeParamBound(Box::new(TypeParamBoundData {
                    name: gt.tparam.name.dupe(),
                    targ_loc: gt.targ_loc.dupe(),
                })),
                use_op.dupe(),
            );
            let bound_subst = type_subst::subst(
                cx,
                Some(use_op.dupe()),
                true,
                false,
                type_subst::Purpose::Normal,
                &final_subst_map,
                gt.tparam.bound.dupe(),
            );
            FlowJs::rec_flow_t_with_env(cx, env, trace, frame, &gt.generalized, &bound_subst)?;
        }

        // For `<U>(f: () => U): U`, `U` in the callback's return wants the inferred (precise)
        // targ, so literals in the callback body don't trip invariance checks (`Array<'x'>` vs
        // `Array<string>`), while the outer return wants the generalized one, so callers don't
        // receive overly narrow singletons. Skipped when no widening happened or a
        // callback argument is itself generic (its tparams would straddle both
        // precisions).
        let needs_routing = !skip_routing && subst_map.values().any(|gt| gt.widened);
        let (poly_t, subst_map) = if needs_routing {
            // Fresh names must avoid every free name in the polytype (and every
            // substitution key); alpha_rename then guarantees they alias nothing.
            let mut used = type_subst::free_var_finder(cx, None, poly_t);
            used.extend(subst_map.keys().duped());
            let mut splitter = InwardSplitter {
                targets: subst_map,
                renames: BTreeMap::new(),
                used,
            };
            let poly_t = splitter.type_(cx, &(Zone::Plain, BTreeSet::new(), true), poly_t.dupe());
            let mut combined_subst_map = final_subst_map.dupe();
            for (name, inward_name) in splitter.renames {
                let gt = &subst_map[&name];
                let inferred_prime = targ_indirection(
                    cx,
                    &gt.tparam,
                    reason_op,
                    reason_tapp,
                    gt.targ_loc.dupe(),
                    &gt.inferred,
                );
                combined_subst_map.insert(inward_name, inferred_prime);
            }
            (poly_t, combined_subst_map)
        } else {
            (poly_t.dupe(), final_subst_map)
        };
        Ok(type_subst::subst(
            cx,
            Some(use_op.dupe()),
            true,
            false,
            type_subst::Purpose::Normal,
            &subst_map,
            poly_t,
        ))
    }

    pub fn run_call<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        check: &ImplicitInstantiationCheck,
        return_hint: &LazyHintT<Cx>,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
    ) -> Result<(Type, Vec<(Type, subst_name::SubstName)>), FlowJsException> {
        // Explicit type arguments are written at the operation, so a wrong number of them is
        // reported there. Missing ones are inferred, like `_`, and the solve ignores extra ones.
        let (ref tparams_loc, ref tparams, ref t_out, _) = check.poly_t;
        let explicit_targs = match &check.operation.2 {
            Operation::Call(call) => call.call_targs.as_deref(),
            Operation::Constructor(targs, _) | Operation::ReactJSX { targs, .. } => {
                targs.as_deref()
            }
            Operation::SubtypeLowerPoly(_) | Operation::Method { .. } => None,
        };
        if let Some(targs) = explicit_targs {
            flow_js_utils::instantiation_kit::check_type_arg_count(
                cx,
                env,
                reason_op.loc().dupe(),
                reason_tapp,
                Some(t_out),
                tparams_loc.dupe(),
                tparams,
                targs.len(),
                true,
            )?;
        }

        // A type parameter that nothing constrains can take its bound when the result is checked
        // against a full return hint, which then reports a conflict with that bound. Without one,
        // the bound would reach the caller silently, so it is underconstrained instead. A partial
        // hint, which has placeholders, says nothing about their positions, so it only guides the
        // solve as a best-effort hint.
        let (hint_available, allow_underconstrained, rh) =
            match (return_hint.1)(cx, false, true, None, reason_op.dupe())? {
                HintEvalResult::HintAvailable(t, kind) => (true, true, Some((t, kind))),
                HintEvalResult::DecompositionError => (false, true, None),
                HintEvalResult::EncounteredPlaceholder(t) => (
                    false,
                    false,
                    Some((t, flow_common::hint::HintKind::BestEffortHint)),
                ),
                HintEvalResult::NoHint => (false, false, None),
            };

        // The `has_syntactic_hint` flag will inform the decision on whether to keep
        // precise literal types in the instantiation result. Here, we avoid using
        // Type_env.has_hint, as this function always returns `false` in non-checking
        // mode.
        let has_syntactic_hint = {
            let env = cx.environment();
            env.hint_map
                .get_ordinary(reason_op.loc())
                .map(|h| h.0)
                .unwrap_or(false)
        };

        let owns_scope = env.primitive_literal_checks_id() == 0;
        let solve_env = &env.solving_implicit_instantiation();
        let (_, _, ref t, _) = check.poly_t;
        let (soln, inferred_targs) = with_scoped_constraint_cache(cx, owns_scope, |cx| {
            solve_targs(
                cx,
                solve_env,
                Some(trace),
                use_op.dupe(),
                allow_underconstrained,
                has_syntactic_hint,
                rh,
                check,
            )
        })?;
        if has_syntactic_hint
            && !hint_available
            && !matches!(check.operation.2, Operation::SubtypeLowerPoly(_))
            && soln
                .values()
                .any(|gt| walk::has_inferred_literal(cx, &gt.generalized))
        {
            cx.set_synthesis_produced_uncacheable_result();
        }
        let has_generic_arg = has_generic_arg(cx, check);
        let inst_env = if owns_scope {
            solve_env.without_primitive_literal_checks()
        } else {
            solve_env.dupe()
        };
        let result_t = instantiate_poly_with_subst_map(
            cx,
            &inst_env,
            trace,
            t,
            &soln,
            &use_op,
            reason_op,
            reason_tapp,
            has_generic_arg,
        )?;
        Ok((result_t, inferred_targs))
    }

    // Infers `T` in `t extends extends_t<T>`, as a conditional type with `infer T` would, where
    // `extends_t` builds the extends type from `T`. Returns `None` if `t` does not extend it.
    fn extract<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: &UseOp,
        reason: &Reason,
        t: &Type,
        extends_t: impl FnOnce(&mut Context<'cx>, &FlowJsEnv, &Type) -> Type,
    ) -> Result<Option<Type>, FlowJsException> {
        let name = SubstName::name("T".into());
        let bound = mixed_t::make(reason.dupe());
        let id = cx.make_generic_id(name.dupe(), reason.loc(), false);
        let generic_t = Type::new(TypeInner::GenericT(Box::new(GenericTData {
            reason: reason.dupe(),
            name: name.dupe(),
            bound: bound.dupe(),
            no_infer: false,
            id,
        })));
        let tparam = TypeParam::new(TypeParamInner {
            reason: reason.dupe(),
            name,
            bound,
            polarity: Some(Polarity::Positive),
            default: None,
            is_this: false,
            is_const: false,
            recursive: false,
        });
        let env = &env
            .solving_implicit_instantiation()
            .with_fresh_primitive_literal_checks();
        let solution = with_scoped_constraint_cache(cx, true, |cx| {
            let extends_t = extends_t(cx, env, &generic_t);
            solve_conditional_type_targs(
                cx,
                env,
                DepthTrace::dummy_trace(),
                use_op,
                reason,
                &[tparam],
                t,
                &extends_t,
                &generic_t,
                false,
            )
        })?;
        Ok(solution.map(|subst_map| {
            type_subst::subst(
                cx,
                Some(unknown_use()),
                true,
                false,
                type_subst::Purpose::Normal,
                &subst_map,
                generic_t,
            )
        }))
    }

    pub fn run_render_extractor<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        let renders = extract(cx, env, &use_op, reason, t, |_, _, generic_t| {
            Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ReactAbstractComponentT(Box::new(
                    ReactAbstractComponentTData {
                        config: empty_t::why(reason.dupe()),
                        renders: generic_t.dupe(),
                        component_kind: ComponentKind::Structural,
                    },
                ))),
            ))
        })?;
        Ok(renders.unwrap_or_else(|| empty_t::why(reason.dupe())))
    }

    // TODO: await should look up Promise in the environment instead of going directly to
    // the core definition. Otherwise, the following won't work with a polyfilled Promise!
    // If argument is a Promise<T>, then (await argument) returns T.
    // otherwise it just returns the argument type.
    // TODO update this comment when recursive unwrapping of Promise is done.
    pub fn run_await<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason: &Reason,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        let awaited = extract(cx, env, &use_op, reason, t, |cx, env, generic_t| {
            let promise_t =
                flow_js_utils::lookup_builtin_type_with_env(cx, env, "Promise", reason.dupe());
            // The code being checked awaits the promise.
            let strictness_kind = cx.type_strictness_kind();
            type_util::typeapp(
                false,
                false,
                reason.dupe(),
                promise_t,
                vec![generic_t.dupe()],
                strictness_kind,
            )
        })?;
        let message = match awaited {
            Some(_) => "We are awaiting a Promise.",
            None => "We are awaiting a non-Promise.",
        };
        flow_typing_debug::verbose::print_if_verbose(
            cx,
            None,
            None,
            None,
            vec![message.to_string()],
        );
        Ok(awaited.unwrap_or_else(|| t.dupe()))
    }

    pub fn run_monomorphize<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        tparams: Vec1<TypeParam>,
        t: &Type,
    ) -> Result<Type, FlowJsException> {
        let mut subst_map = BTreeMap::new();
        // A bound or default may mention the type parameters before it, which are pinned by then.
        let mut pinned: FlowOrdMap<SubstName, Type> = FlowOrdMap::new();
        for tparam in tparams.iter() {
            let targ_reason = instantiation_utils::implicit_type_argument::mk_targ_reason(tparam);
            let subst_pinned = |cx: &mut Context<'cx>, t: &Type| {
                type_subst::subst(
                    cx,
                    Some(use_op.dupe()),
                    true,
                    false,
                    type_subst::Purpose::Normal,
                    &pinned,
                    t.dupe(),
                )
            };
            let default = tparam.default.as_ref().map(|t| subst_pinned(cx, t));
            let bound = subst_pinned(cx, &tparam.bound);
            let inferred = pin_without_bounds(
                cx,
                env,
                &use_op,
                tparam,
                default.as_ref(),
                &bound,
                false,
                false,
                &targ_reason,
                reason_op,
            )?;
            pinned.insert(tparam.name.dupe(), inferred.dupe());
            let gt = GeneralizedTarg {
                tparam: tparam.dupe(),
                inferred: inferred.dupe(),
                generalized: inferred,
                targ_loc: None,
                widened: false,
            };
            subst_map.insert(tparam.name.dupe(), gt);
        }
        instantiate_poly_with_subst_map(
            cx,
            env,
            trace,
            t,
            &subst_map,
            &use_op,
            reason_op,
            reason_tapp,
            // Monomorphize pins inferred == generalized, so routing is off anyway.
            false,
        )
    }

    fn compute_default_true_t<'cx>(
        cx: &mut Context<'cx>,
        use_op: &UseOp,
        tparams: &[TypeParam],
        extends_t: &Type,
        base_true: &Type,
    ) -> Result<Type, FlowJsException> {
        if tparams.is_empty() {
            return Ok(base_true.dupe());
        }
        let mut infer_map: FlowOrdMap<SubstName, Type> = FlowOrdMap::new();
        for tp in tparams {
            let bound = if FlowJs::is_infer_type_implied_bound(tp) {
                FlowJs::infer_type_implied_bound(cx, Some(use_op), &tp.reason, &tp.name, extends_t)?
            } else {
                tp.bound.dupe()
            };
            infer_map.insert(tp.name.dupe(), bound);
        }
        for _ in 0..tparams.len() {
            let mut next_map = FlowOrdMap::new();
            let mut changed = false;
            for (name, bound) in infer_map.iter() {
                let next = type_subst::subst(
                    cx,
                    Some(use_op.dupe()),
                    true,
                    false,
                    type_subst::Purpose::Normal,
                    &infer_map,
                    bound.dupe(),
                );
                if !next.ptr_eq(bound) && !next.eq(bound) {
                    changed = true;
                }
                next_map.insert(name.dupe(), next);
            }
            infer_map = next_map;
            if !changed {
                break;
            }
        }
        Ok(type_subst::subst(
            cx,
            Some(use_op.dupe()),
            true,
            false,
            type_subst::Purpose::Normal,
            &infer_map,
            base_true.dupe(),
        ))
    }

    pub fn run_conditional<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason: &Reason,
        tparams: &[TypeParam],
        check_t: &Type,
        extends_t: &Type,
        true_t: &Type,
        narrowed_true_t: Option<&Type>,
        false_t: &Type,
        for_constraint: bool,
        distributive_constraint_input: Option<(Type, DestructorConditionalTypeData)>,
    ) -> Result<Type, FlowJsException> {
        // A conditional type that a solve can't decide is deferred, as in TypeScript: a new
        // placeholder, for a type parameter that something reaches if the condition has a
        // placeholder for one.
        let deferred = |cx: &mut Context<'cx>| {
            let reached = flow_js_utils::tvar_visitors::has_reached_placeholders(cx, check_t)
                || flow_js_utils::tvar_visitors::has_reached_placeholders(cx, extends_t);
            cx.mk_placeholder(reason.dupe(), mixed_t::why(reason.dupe()), reached)
        };
        let default_true_t = |cx: &mut Context<'cx>| -> Result<Type, FlowJsException> {
            compute_default_true_t(
                cx,
                &use_op,
                tparams,
                extends_t,
                narrowed_true_t.unwrap_or(true_t),
            )
        };
        // When evaluating a distributive constraint (`for_constraint = true`), include the default
        // true branch alongside the false branch if some member of the extends type is assignable
        // to the check type (matching TypeScript's `getConditionalType` `checker.go:24291`).
        let false_or_constraint = |cx: &mut Context<'cx>,
                                   perm_check: &Type,
                                   perm_extends: &Type|
         -> Result<Type, FlowJsException> {
            if for_constraint
                && !matches!(
                    extends_t.deref(),
                    TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT)
                )
            {
                let perm_env = env.without_restrictive_placeholders();
                let extends_members = FlowJs::possible_concrete_types_for_inspection_with_env(
                    cx,
                    &perm_env,
                    Some(trace),
                    type_util::reason_of_t(perm_extends),
                    perm_extends,
                )?;
                let mut overlaps = false;
                for member in &extends_members {
                    if !matches!(
                        member.deref(),
                        TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT)
                    ) && speculative_subtyping_succeeds(
                        cx,
                        &perm_env,
                        trace,
                        use_op.dupe(),
                        member,
                        perm_check,
                    )? {
                        overlaps = true;
                        break;
                    }
                }
                if overlaps {
                    let true_bound = default_true_t(cx)?;
                    return Ok(Type::new(TypeInner::UnionT(
                        reason.dupe(),
                        union_rep::make(
                            None,
                            union_rep::UnionKind::UnknownKind,
                            true_bound,
                            false_t.dupe(),
                            Rc::from([]),
                        ),
                    )));
                }
            }
            Ok(false_t.dupe())
        };
        let owns_scope = env.primitive_literal_checks_id() == 0;
        let nested_env = env.solving_implicit_instantiation();
        let is_deferred_generic_check = !tparams.is_empty()
            && should_defer_conditional_check(cx, &nested_env, trace, check_t, extends_t)?;
        let t = {
            let result = if is_deferred_generic_check {
                None
            } else {
                with_scoped_constraint_cache(cx, owns_scope, |cx| {
                    solve_conditional_type_targs(
                        cx,
                        &nested_env,
                        trace,
                        &use_op,
                        reason,
                        tparams,
                        check_t,
                        extends_t,
                        true_t,
                        true,
                    )
                })?
            };
            match result {
                // If the subtyping can succeed even when the GenericTs are still abstract, then it must
                // succeed under every possible instantiation, so we can take the true branch.
                Some(subst_map) => {
                    flow_typing_debug::verbose::print_if_verbose(
                        cx,
                        None,
                        None,
                        None,
                        vec!["Conditional type evaluates to the true branch.".to_string()],
                    );
                    type_subst::subst(
                        cx,
                        Some(use_op.dupe()),
                        true,
                        false,
                        type_subst::Purpose::Normal,
                        &subst_map,
                        true_t.dupe(),
                    )
                }
                None => {
                    let free_vars = {
                        let bound: FlowOrdSet<SubstName> =
                            tparams.iter().map(|tp| tp.name.dupe()).collect();
                        let fv1 = type_subst::free_var_finder(cx, None, check_t);
                        let fv2 = type_subst::free_var_finder(cx, Some(bound), extends_t);
                        fv1.union(fv2)
                    };
                    // The check below sees a placeholder in the condition as `any`.
                    let condition_has_placeholder =
                        flow_js_utils::tvar_visitors::has_placeholders(cx, check_t)
                            || flow_js_utils::tvar_visitors::has_placeholders(cx, extends_t);
                    if free_vars.is_empty() && !condition_has_placeholder {
                        flow_typing_debug::verbose::print_if_verbose(
                            cx,
                            None,
                            None,
                            None,
                            vec!["Conditional type evaluates to the false branch.".to_string()],
                        );
                        if for_constraint && !tparams.is_empty() {
                            let rev_map: FlowOrdMap<SubstName, Type> = tparams
                                .iter()
                                .map(|tp| {
                                    (
                                        tp.name.dupe(),
                                        placeholder_t::why(
                                            reason.dupe(),
                                            mixed_t::why(reason.dupe()),
                                        ),
                                    )
                                })
                                .collect();
                            let rev_extends = type_subst::subst(
                                cx,
                                Some(unknown_use()),
                                true,
                                false,
                                type_subst::Purpose::ConditionalTypeAnySubst,
                                &rev_map,
                                extends_t.dupe(),
                            );
                            false_or_constraint(cx, check_t, &rev_extends)?
                        } else {
                            false_or_constraint(cx, check_t, extends_t)?
                        }
                    } else {
                        let mut any_subst_map: FlowOrdMap<SubstName, Type> = free_vars
                            .iter()
                            .map(|name| {
                                (
                                    name.dupe(),
                                    placeholder_t::why(reason.dupe(), mixed_t::why(reason.dupe())),
                                )
                            })
                            .collect();
                        for tp in tparams {
                            any_subst_map.insert(
                                tp.name.dupe(),
                                placeholder_t::why(reason.dupe(), mixed_t::why(reason.dupe())),
                            );
                        }
                        let any_check = type_subst::subst(
                            cx,
                            Some(unknown_use()),
                            true,
                            false,
                            type_subst::Purpose::ConditionalTypeAnySubst,
                            &any_subst_map,
                            check_t.dupe(),
                        );
                        let any_extends = type_subst::subst(
                            cx,
                            Some(unknown_use()),
                            true,
                            false,
                            type_subst::Purpose::ConditionalTypeAnySubst,
                            &any_subst_map,
                            extends_t.dupe(),
                        );

                        match speculation_kit::try_singleton_throw_on_failure(
                            cx,
                            &env.without_restrictive_placeholders(),
                            trace,
                            any_check.dupe(),
                            use_op.dupe(),
                            any_extends.dupe(),
                        ) {
                            Err(FlowJsException::SpeculationSingletonError) => {
                                // When all the GenericT and infer types are replaced with any, and subtyping
                                // check still cannot succeed, then we can safely conclude that, in every possible
                                // instantiation, we will always take the false branch
                                flow_typing_debug::verbose::print_if_verbose(
                                    cx,
                                    None,
                                    None,
                                    None,
                                    vec!["Conditional type evaluates to the false branch because we will always enter the false branch.".to_string()],
                                );
                                false_or_constraint(cx, &any_check, &any_extends)?
                            }
                            Ok(()) => {
                                if condition_has_placeholder {
                                    deferred(cx)
                                } else {
                                    flow_typing_debug::verbose::print_if_verbose(
                                        cx,
                                        None,
                                        None,
                                        None,
                                        vec!["Conditional type is kept abstract.".to_string()],
                                    );
                                    // A conditional type with GenericTs in check type and extends type is tricky.
                                    // We cannot conservatively decide which branch we will take. To maintain
                                    // soundness in this general case, we make the type abstract.
                                    // Match TypeScript's `getConstraintFromConditionalType` (`checker.go:17168`):
                                    // compute the upper bound lazily, preferring the distributive constraint when
                                    // available and falling back to the default constraint (`true_bound | false_t`).
                                    let bound = if !for_constraint && is_deferred_generic_check {
                                        let lazy_reason = reason.dupe();
                                        let lazy_use_op = use_op.dupe();
                                        let lazy_tparams: Rc<[TypeParam]> = tparams.into();
                                        let lazy_extends_t = extends_t.dupe();
                                        let lazy_base_true =
                                            narrowed_true_t.unwrap_or(true_t).dupe();
                                        let lazy_false_t = false_t.dupe();
                                        flow_typing_tvar::mk_fully_resolved_lazy(
                                            cx,
                                            reason.dupe(),
                                            false,
                                            move |cx| {
                                                let res: Result<Type, FlowJsException> = (|| {
                                                    if let Some((g_bound, conditional)) =
                                                        distributive_constraint_input
                                                        && let Some(dist_t) =
                                                            FlowJs::compute_distributive_conditional_constraint(
                                                                cx,
                                                                trace,
                                                                &lazy_use_op,
                                                                &lazy_reason,
                                                                &g_bound,
                                                                &conditional,
                                                            )?
                                                    {
                                                        return Ok(dist_t);
                                                    }
                                                    let true_bound = compute_default_true_t(
                                                        cx,
                                                        &lazy_use_op,
                                                        &lazy_tparams,
                                                        &lazy_extends_t,
                                                        &lazy_base_true,
                                                    )?;
                                                    Ok(Type::new(TypeInner::UnionT(
                                                        lazy_reason,
                                                        union_rep::make(
                                                            None,
                                                            union_rep::UnionKind::UnknownKind,
                                                            true_bound,
                                                            lazy_false_t,
                                                            Rc::from([]),
                                                        ),
                                                    )))
                                                })(
                                                );
                                                flow_js_utils::flow_js_result_to_job_error(res)
                                            },
                                        )
                                    } else {
                                        let true_bound = default_true_t(cx)?;
                                        Type::new(TypeInner::UnionT(
                                            reason.dupe(),
                                            union_rep::make(
                                                None,
                                                union_rep::UnionKind::UnknownKind,
                                                true_bound,
                                                false_t.dupe(),
                                                Rc::from([]),
                                            ),
                                        ))
                                    };
                                    let nominal_type_args: Rc<[_]> =
                                        [check_t, extends_t, true_t, false_t]
                                            .iter()
                                            .enumerate()
                                            .map(|(i, t)| {
                                                (
                                                    SubstName::synthetic(
                                                        i.to_string().into(),
                                                        None,
                                                        vec![],
                                                    ),
                                                    type_util::reason_of_t(t).dupe(),
                                                    (*t).dupe(),
                                                    Some(Polarity::Neutral),
                                                )
                                            })
                                            .collect();
                                    Type::new(TypeInner::NominalT {
                                        reason: reason.dupe(),
                                        nominal_type: std::rc::Rc::new(NominalType::new(
                                            NominalTypeInner {
                                                nominal_id: nominal::Id::StuckEval(
                                                    nominal::StuckEvalKind::StuckEvalForConditionalType {
                                                        infer_tparam_ids: Rc::new(tparams.iter().map(|tp| cx.make_aloc_id(tp.reason.loc())).collect()),
                                                    },
                                                ),
                                                underlying_t: nominal::UnderlyingT::FullyOpaque,
                                                lower_t: None,
                                                upper_t: Some(bound),
                                                nominal_type_args,
                                            },
                                        )),
                                    })
                                }
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
            }
        };
        Ok(t)
    }
}
