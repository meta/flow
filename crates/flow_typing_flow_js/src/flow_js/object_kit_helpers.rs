/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::rc::Rc;

use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_flow_js_env::Reached;
use flow_typing_type::type_::ArrType::*;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner::*;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::TypeInner::*;
use flow_typing_type::type_::object::ObjectToolObjectMapData;

use super::dispatch::has_array_member;
use super::helpers::*;
use super::multi_arg_helpers::*;
use super::*;
use crate::object_kit;
use crate::slice_utils;
use crate::speculation_kit;

/// Distribute bounded identities over union bounds, keep `ExactObjectType` and stuck tuple
/// spreads intact, follow any other opaque upper bound before local representations, and
/// concretize instance supers where the instance stands.
fn object_kit_head<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    l: &Type,
    u: &ConcretizeTData,
    recur: &TypeCont<'cx, '_>,
) -> Result<bool, FlowJsException> {
    match l.deref() {
        DefT(r, deref!(InstanceT(instance))) => {
            for t in
                dispatch::concretize_super(cx, env, trace, l, r, instance, u, &&object_kit_head)?
            {
                env.add_reached_type(&u.collector, t, trace, u.use_op.dupe());
            }
            Ok(true)
        }
        GenericT(_) | NominalT { .. } => {
            if with_bound(
                cx,
                env,
                trace,
                l,
                empty_success(u),
                recur,
                |cx, reason, bound, id| {
                    if is_concrete(bound) {
                        distribute_union(cx, env, trace, reason, bound, id, recur)
                    } else {
                        wait_for_concrete_bound(cx, env, trace, reason, bound, id, recur)
                    }
                },
            )? {
                return Ok(true);
            }
            if let NominalT { nominal_type, .. } = l.deref() {
                if matches!(
                    nominal_type.nominal_id,
                    nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(_))
                ) {
                    env.add_reached_type(&u.collector, l.dupe(), trace, u.use_op.dupe());
                    return Ok(true);
                }
                if let Some(t) = nominal_type.upper_t.as_ref()
                    && nominal_type.nominal_id != nominal::Id::ExactObjectType
                {
                    FlowJs::flow_upper_bound_unless_cycle(
                        cx,
                        env,
                        l,
                        || Narrowing::Concretize(Rc::new(u.clone())),
                        |cx| recur(cx, env, trace, t),
                    )?;
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

/// Runs the object kit tool `tool`, at the stage `resolve_tool`, on each possible type of `t`,
/// into `tout`, under the env and at the depth where the type was reached, as a flow into the
/// object kit went on. A super of an instance and the members of a union or an intersection are
/// resolved from there, so a super that expands into a growing type application is cut off.
/// `trace` is that of the flow this runs in, if any.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of an object kit operation"
)]
pub(super) fn object_kit<'cx>(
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
    // At the top level, the recursion limit is reported as a top-level flow reports it.
    let Some(trace) = trace else {
        return match object_kit(
            cx,
            env,
            Some(DepthTrace::dummy_trace()),
            use_op,
            reason,
            resolve_tool,
            tool,
            t,
            tout,
        ) {
            Err(FlowJsException::LimitExceeded) => {
                let use_op_reason = flow_js_utils::primary_reason_of_use_op(use_op)
                    .unwrap_or_else(|| reason.dupe());
                let loc = pick_recursion_limit_loc(cx, reason_of_t(t), &use_op_reason);
                add_recursion_limit_error(cx, env, loc, Some(use_op.dupe()))
            }
            result => result,
        };
    };
    for_each_reached_concrete_type(
        &&object_kit_head,
        None,
        ConcretizationKind::Value(ValueConcretizeOptions::WHOLE),
        cx,
        env,
        trace,
        reason,
        t,
        |cx,
         Reached {
             t: l, env, trace, ..
         }| {
            object_kit_concrete(
                cx,
                &env,
                trace,
                use_op,
                reason,
                resolve_tool,
                tool,
                &l,
                tout,
            )
        },
    )
}

/// Runs the object kit tool `tool`, at the stage `resolve_tool`, on `l`, a possible type of its
/// operand, into `tout`. A placeholder gives a placeholder bounded by what the tool gives for its
/// bound. A homomorphic mapped type maps an array, a tuple, a type parameter bounded by one and an
/// intersection with one itself, as does `ReadOnly`, `Partial` and `Required` a stuck spread of a
/// tuple.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of an object kit operation"
)]
fn object_kit_concrete<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason_op: &Reason,
    resolve_tool: &object::ResolveTool,
    tool: &object::Tool,
    l: &Type,
    tout: &type_collector::TypeCollector,
) -> Result<(), FlowJsException> {
    match (l.deref(), resolve_tool, tool) {
        // No solve infers a placeholder: what the tool gives for it is a placeholder too.
        (PlaceholderT(placeholder), _, _) => {
            if let object::Tool::SpreadOperand(data) = tool {
                let derived = object_kit::spread_placeholder(
                    cx,
                    env,
                    trace,
                    use_op.dupe(),
                    reason_op,
                    resolve_tool,
                    data,
                    placeholder.bound.dupe(),
                    placeholder.reached,
                )?;
                data.collector
                    .push(object::spread::OperandOutcome::ShortCircuit(derived));
                return Ok(());
            }
            let derived = derive_placeholder(cx, placeholder, reason_op, &|cx, bound| {
                tvar_resolver::collect_and_fully_resolve_where(cx, reason_op.dupe(), |cx, rigid| {
                    speculation_kit::try_singleton_custom_throw_on_failure(
                        cx,
                        env,
                        Box::new(|cx: &mut Context<'cx>, env: &FlowJsEnv| {
                            object_kit(
                                cx,
                                env,
                                Some(trace),
                                use_op,
                                reason_op,
                                resolve_tool,
                                tool,
                                &bound,
                                rigid,
                            )
                        }),
                    )
                })
            })?;
            tout.add(derived);
        }
        // A mapped type over a generic bounded by `mixed` maps its keys, `keyof` it, as an indexer.
        (
            GenericT(
                deref!(GenericTData {
                    reason: generic_reason,
                    bound,
                    ..
                }),
            ),
            _,
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    prop_type,
                    name_type: None,
                    mapped_type_flags,
                    selected_keys_opt: None,
                    strictness_kind,
                }),
            ),
        ) if matches!(bound.deref(), DefT(_, deref!(MixedT(..))))
            && let Some(keys) = keys_of_type_param(cx, env, Some(trace), generic_reason, l)? =>
        {
            let slice = object_kit::slice_of_keys(reason_op, *strictness_kind, &[], &[keys]);
            let t = object_kit::mapped_type_of_slice(
                cx,
                env,
                use_op.dupe(),
                reason_op,
                &slice,
                prop_type,
                mapped_type_flags,
                *strictness_kind,
            )?;
            tout.add(t);
        }
        // `ReadOnly`, `Partial`, and `Required` map the elements of a generalized tuple type
        // directly so trailing elements after a rest or variadic spread are kept (and, for
        // `Partial`, optional elements after a rest collapse into the rest element as in
        // TypeScript).
        (
            NominalT {
                reason: lreason,
                nominal_type,
            },
            object::ResolveTool::Resolve(object::Resolve::Next),
            object::Tool::ReadOnly | object::Tool::Partial | object::Tool::Required,
        ) if let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
            data,
        )) = &nominal_type.nominal_id =>
        {
            #[derive(Clone, Copy)]
            enum TupleObjTool {
                ReadOnly,
                Partial,
                Required,
            }
            let tuple_tool = match tool {
                object::Tool::ReadOnly => TupleObjTool::ReadOnly,
                object::Tool::Partial => TupleObjTool::Partial,
                _ => TupleObjTool::Required,
            };
            let (strictness_kind, literal) = generic_tuple_meta(nominal_type);
            let mapped = data
                .elements
                .iter()
                .zip(nominal_type.nominal_type_args.iter())
                .map(
                    |(item, (_, r, t, _))| -> Result<SpreadTupleItem, FlowJsException> {
                        Ok(match (tuple_tool, item) {
                            (
                                TupleObjTool::ReadOnly,
                                nominal::GenericTupleElement::Element { name, optional, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: Polarity::Positive,
                                optional: *optional,
                            }),
                            (TupleObjTool::ReadOnly, nominal::GenericTupleElement::Rest { .. }) => {
                                SpreadTupleItem::Rest {
                                    t: t.dupe(),
                                    polarity: Polarity::Positive,
                                }
                            }
                            (
                                TupleObjTool::ReadOnly,
                                nominal::GenericTupleElement::Variadic { .. },
                            ) => SpreadTupleItem::Variadic {
                                t: t.dupe(),
                                polarity: Polarity::Positive,
                            },
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Element { name, polarity, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: *polarity,
                                optional: true,
                            }),
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Rest { polarity },
                            ) => SpreadTupleItem::Rest {
                                t: type_util::union_of_ts(
                                    r.dupe(),
                                    vec![t.dupe(), void::why(r.dupe())],
                                    None,
                                ),
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Partial,
                                nominal::GenericTupleElement::Variadic { polarity },
                            ) => SpreadTupleItem::Variadic {
                                t: flow_cache::eval::id(
                                    cx,
                                    t.dupe(),
                                    TypeDestructorT::new(TypeDestructorTInner(
                                        use_op.dupe(),
                                        r.dupe(),
                                        Rc::new(Destructor::PartialType),
                                    )),
                                ),
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Element { name, polarity, .. },
                            ) => SpreadTupleItem::Element(TupleElement {
                                reason: r.dupe(),
                                name: name.dupe(),
                                t: t.dupe(),
                                polarity: *polarity,
                                optional: false,
                            }),
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Rest { polarity },
                            ) => SpreadTupleItem::Rest {
                                t: filter_optional_with_env(cx, env, reason_op, t)?,
                                polarity: *polarity,
                            },
                            (
                                TupleObjTool::Required,
                                nominal::GenericTupleElement::Variadic { polarity },
                            ) => SpreadTupleItem::Variadic {
                                t: flow_cache::eval::id(
                                    cx,
                                    t.dupe(),
                                    TypeDestructorT::new(TypeDestructorTInner(
                                        use_op.dupe(),
                                        r.dupe(),
                                        Rc::new(Destructor::RequiredType),
                                    )),
                                ),
                                polarity: *polarity,
                            },
                        })
                    },
                )
                .collect::<Result<Vec<_>, _>>()?;
            let result = build_tuple_from_items(
                cx,
                env,
                Some(trace),
                use_op,
                lreason,
                mapped,
                strictness_kind,
                literal,
            )?;
            tout.add(result);
        }
        // Any other tool takes a stuck spread of a tuple as its upper bound.
        (NominalT { nominal_type, .. }, _, _)
            if let nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForSpreadTupleType(
                _,
            )) = &nominal_type.nominal_id
                && let Some(t) = nominal_type.upper_t.as_ref() =>
        {
            object_kit(
                cx,
                env,
                Some(trace),
                use_op,
                reason_op,
                resolve_tool,
                tool,
                t,
                tout,
            )?;
        }
        // A homomorphic mapped type maps each member of an intersection with an array or tuple
        // member on its own and intersects the results, as TypeScript maps an intersection of
        // arrays and tuples. The object kit would join the members into one object, which an
        // array is not.
        (
            IntersectionT(_, rep),
            object::ResolveTool::Resolve(object::Resolve::Next),
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    name_type: None,
                    selected_keys_opt: None,
                    ..
                }),
            ),
        ) if has_array_member(cx, env, trace, reason_op, rep)? => {
            let mapped = flow_js_utils::map_inter(
                |cx, trace, t| {
                    tvar_resolver::collect_and_fully_resolve_where(
                        cx,
                        type_util::reason_of_t(t).dupe(),
                        |cx, tout| {
                            object_kit(
                                cx,
                                env,
                                Some(*trace),
                                use_op,
                                reason_op,
                                resolve_tool,
                                tool,
                                t,
                                tout,
                            )
                        },
                    )
                },
                cx,
                &trace,
                rep,
                reason_op.dupe(),
            )?;
            tout.add(mapped);
        }
        // Reject name remapping (`as`) on array/tuple sources for v1
        (
            l_inner,
            object::ResolveTool::Resolve(object::Resolve::Next),
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    name_type: Some(_),
                    ..
                }),
            ),
        ) if {
            match l_inner {
                DefT(_, deref!(ArrT(_))) => true,
                GenericT(deref!(GenericTData { reason, bound, .. })) => {
                    let roarray_bound = Type::new(DefT(
                        reason.dupe(),
                        DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                            elem_t: mixed_t::make(reason.dupe()),
                            react_dro: None,
                            literal: ArrLiteral::NonLiteral,
                        }))))),
                    ));
                    speculative_subtyping_succeeds(cx, env, bound, &roarray_bound)?
                }
                _ => false,
            }
        } =>
        {
            flow_js_utils::add_output_with_env(
                cx,env,
                ErrorMessage::EUnsupportedSyntax(Box::new((
                    reason_op.loc().dupe(),
                    flow_typing_errors::intermediate_error_types::UnsupportedSyntax::TSLibSyntax(
                        flow_typing_errors::intermediate_error_types::TsLibSyntaxKind::MappedTypeKeyRemappingOnArraySource,
                    ),
                ))),
            )?;
            tout.add(any_t::error(reason_op.dupe()));
        }
        (
            GenericT(
                deref!(GenericTData {
                    reason,
                    no_infer,
                    bound,
                    id: _,
                    name: _,
                }),
            ),
            object::ResolveTool::Resolve(object::Resolve::Next),
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    prop_type,
                    name_type: None,
                    mapped_type_flags,
                    selected_keys_opt: None,
                    strictness_kind,
                }),
            ),
        ) if {
            let roarray_bound = Type::new(DefT(
                reason.dupe(),
                DefT::new(ArrT(Rc::new(ROArrayAT(Box::new(ROArrayATData {
                    elem_t: mixed_t::make(reason.dupe()),
                    react_dro: None,
                    literal: ArrLiteral::NonLiteral,
                }))))),
            ));
            speculative_subtyping_succeeds(cx, env, bound, &roarray_bound)?
        } =>
        {
            let (t_generic_id, t) = {
                fn loop_generic(
                    t: &Type,
                    ls: flow_typing_generics::SpreadId,
                ) -> (flow_typing_generics::SpreadId, Type) {
                    match t.deref() {
                        GenericT(
                            deref!(GenericTData {
                                id,
                                bound,
                                reason,
                                ..
                            }),
                        ) => {
                            let bound_with_reason =
                                type_util::mod_reason_of_t(&|_| reason.dupe(), bound);
                            let new_ls = flow_typing_generics::spread_append(
                                &flow_typing_generics::GenericId::make_spread(id),
                                &ls,
                            );
                            loop_generic(&bound_with_reason, new_ls)
                        }
                        _ => (ls, t.dupe()),
                    }
                }
                loop_generic(l, flow_typing_generics::spread_empty())
            };
            let mapped_bound = tvar_resolver::collect_and_fully_resolve_where(
                cx,
                reason_op.dupe(),
                |cx, tout_inner| {
                    object_kit(
                        cx,
                        env,
                        Some(trace),
                        use_op,
                        reason_op,
                        &object::ResolveTool::Resolve(object::Resolve::Next),
                        &object::Tool::ObjectMap(Box::new(ObjectToolObjectMapData {
                            prop_type: prop_type.dupe(),
                            name_type: None,
                            mapped_type_flags: mapped_type_flags.clone(),
                            selected_keys_opt: None,
                            strictness_kind: *strictness_kind,
                        })),
                        &t,
                        tout_inner,
                    )
                },
            )?;
            let mapped_generic_t = match flow_typing_generics::GenericId::make_op_id(
                flow_common::subst_name::OpKind::MappedArray,
                t_generic_id,
            ) {
                Some(new_id) => Type::new(GenericT(Box::new(GenericTData {
                    bound: mapped_bound,
                    reason: reason.dupe(),
                    id: new_id.clone(),
                    name: new_id.subst_name(),
                    no_infer: *no_infer,
                }))),
                None => t,
            };
            tout.add(mapped_generic_t);
        }
        (
            DefT(_, deref!(ArrT(arrtype))),
            object::ResolveTool::Resolve(object::Resolve::Next),
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    prop_type: property_type,
                    name_type: None,
                    mapped_type_flags,
                    selected_keys_opt: None,
                    strictness_kind,
                }),
            ),
        ) => {
            let mapped_type_variance = &mapped_type_flags.variance;
            let mapped_type_optionality = &mapped_type_flags.optional;
            let filter_optional_t =
                |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
                    crate::flow_js::filter_optional_with_env(cx, env, reason_op, &t)
                };
            let mapped = |cx: &mut Context<'cx>,
                          value_t: &Type,
                          index: Option<usize>,
                          optional: bool|
             -> Result<(Type, bool), FlowJsException> {
                let r = reason_of_t(value_t).dupe();
                let key_t = match index {
                    None => num_module_t::why(r),
                    Some(i) => {
                        // The key for tuple position [i] is the numeric literal [i]. Borrow only the
                        // location from the element type's reason; clear its description so errors
                        // mentioning the key don't inherit the element type's description.
                        let key_reason = r.replace_desc(None);
                        Type::new(DefT(
                            key_reason,
                            DefT::new(SingletonNumT {
                                from_annot: true,
                                value: NumberLiteral(i as f64, i.to_string().into()),
                            }),
                        ))
                    }
                };
                slice_utils::mk_mapped_prop_type(
                    cx,
                    &filter_optional_t,
                    use_op,
                    mapped_type_optionality,
                    property_type,
                    key_t,
                    optional,
                    *strictness_kind,
                )
            };
            // The type of the values in a mapped position.
            let f = |cx: &mut Context<'cx>,
                     value_t: &Type,
                     index: Option<usize>,
                     optional: bool|
             -> Result<Type, FlowJsException> {
                let (t, optional) = mapped(cx, value_t, index, optional)?;
                Ok(type_util::slot_value_t(&t, optional))
            };
            let new_element_optional = |optional: bool| -> bool {
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => false,
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => optional,
                }
            };
            // An element that stays required holds `undefined` where its mapped value is optional.
            let map_element = |cx: &mut Context<'cx>,
                               i: usize,
                               elem: &TupleElement,
                               polarity: Polarity|
             -> Result<TupleElement, FlowJsException> {
                let (t, value_optional) = mapped(cx, &elem.t, Some(i), elem.optional)?;
                let optional = new_element_optional(elem.optional);
                let t = if optional {
                    t
                } else {
                    type_util::slot_value_t(&t, value_optional)
                };
                Ok(TupleElement {
                    name: elem.name.dupe(),
                    t,
                    polarity,
                    optional,
                    reason: elem.reason.dupe(),
                })
            };
            let new_arity = |arity: (i32, i32)| -> (i32, i32) {
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => {
                        let (_, max) = arity;
                        (max, max)
                    }
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => arity,
                }
            };
            let mapped_polarity =
                |polarity: Polarity| slice_utils::mk_variance(*mapped_type_variance, polarity);
            let array_polarity = match arrtype.deref() {
                ArrayAT(_) => Some(mapped_polarity(Polarity::Neutral)),
                ROArrayAT(_) => Some(mapped_polarity(Polarity::Positive)),
                TupleAT(_) => None,
            };
            if array_polarity == Some(Polarity::Negative) {
                add_output_with_env(
                    cx, env,
                ErrorMessage::EInvalidMappedType {
                        loc: reason_op.loc().dupe(),
                        kind: flow_typing_errors::error_message::InvalidMappedTypeErrorKind::VarianceOnArrayInput,
                    },
                )?;
            }
            let array_elem = |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
                // For real arrays (no tuple shape) TS strips `undefined` from the element
                // type under `-?`, since indexed access on an array is implicitly optional.
                match mapped_type_optionality {
                    flow_typing_type::type_::MappedTypeOptionality::RemoveOptional => {
                        filter_optional_t(cx, t)
                    }
                    flow_typing_type::type_::MappedTypeOptionality::MakeOptional
                    | flow_typing_type::type_::MappedTypeOptionality::KeepOptionality => Ok(t),
                }
            };
            let new_arrtype = match arrtype.deref() {
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                ) if array_polarity == Some(Polarity::Positive) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    ROArrayAT(Box::new(ROArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        literal: ArrLiteral::NonLiteral,
                    }))
                }
                ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        tuple_view,
                        react_dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    let mapped_tuple_view = match tuple_view.as_ref() {
                        None => None,
                        Some(tv) => {
                            let elements = tv
                                .elements
                                .iter()
                                .enumerate()
                                .map(|(i, elem)| map_element(cx, i, elem, elem.polarity))
                                .collect::<Result<Vec<_>, _>>()?
                                .into();
                            let rest = tv
                                .rest
                                .as_ref()
                                .map(|elem| {
                                    Ok::<TupleElement, FlowJsException>(TupleElement {
                                        t: {
                                            let mapped_t = f(cx, &elem.t, None, false)?;
                                            array_elem(cx, mapped_t)?
                                        },
                                        ..elem.clone()
                                    })
                                })
                                .transpose()?;
                            Some(TupleView {
                                kind: tv.kind,
                                elements,
                                arity: new_arity(tv.arity),
                                inexact: tv.inexact,
                                rest,
                            })
                        }
                    };
                    ArrayAT(Box::new(ArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        tuple_view: mapped_tuple_view,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        elements,
                        arity,
                        inexact,
                        rest,
                        react_dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elem_t, None, false)?;
                    TupleAT(Box::new(TupleATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: react_dro.clone(),
                        elements: elements
                            .iter()
                            .enumerate()
                            .map(|(i, elem)| {
                                map_element(cx, i, elem, mapped_polarity(elem.polarity))
                            })
                            .collect::<Result<Vec<_>, _>>()?
                            .into(),
                        arity: new_arity(*arity),
                        inexact: *inexact,
                        rest: rest
                            .as_ref()
                            .map(|elem| {
                                let mapped_t = f(cx, &elem.t, None, false)?;
                                Ok::<TupleElement, FlowJsException>(TupleElement {
                                    t: array_elem(cx, mapped_t)?,
                                    polarity: mapped_polarity(elem.polarity),
                                    ..elem.clone()
                                })
                            })
                            .transpose()?,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t: elemt,
                        react_dro: dro,
                        ..
                    }),
                ) if array_polarity == Some(Polarity::Neutral) => {
                    let mapped_elem_t = f(cx, elemt, None, false)?;
                    ArrayAT(Box::new(ArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: dro.clone(),
                        tuple_view: None,
                        strictness_kind: *strictness_kind,
                        literal: ArrLiteral::NonLiteral,
                        fresh: false,
                    }))
                }
                ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t: elemt,
                        react_dro: dro,
                        ..
                    }),
                ) => {
                    let mapped_elem_t = f(cx, elemt, None, false)?;
                    ROArrayAT(Box::new(ROArrayATData {
                        elem_t: array_elem(cx, mapped_elem_t)?,
                        react_dro: dro.clone(),
                        literal: ArrLiteral::NonLiteral,
                    }))
                }
            };
            let t = {
                let arr_reason = reason_op.dupe().replace_desc(None);
                Type::new(DefT(arr_reason, DefT::new(ArrT(Rc::new(new_arrtype)))))
            };
            tout.add(t);
        }
        _ => {
            object_kit::run_with_env(
                trace,
                cx,
                env,
                use_op.dupe(),
                reason_op,
                resolve_tool,
                tool,
                l,
                tout,
            )?;
        }
    }
    Ok(())
}
