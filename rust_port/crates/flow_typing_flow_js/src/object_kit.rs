/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_common::name_utils;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::subst_name;
use flow_typing_context::Context;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::instantiation_utils::type_app_expansion;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::EvalMappedTypeData;
use flow_typing_type::type_::FieldData;
use flow_typing_type::type_::Flags;
use flow_typing_type::type_::MappedTypeFlags;
use flow_typing_type::type_::MappedTypeKeyCompatibilityData;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::VirtualFrameUseOp;
use flow_typing_type::type_::VirtualRootUseOp;
use flow_typing_type::type_::VirtualUseOp;
use flow_typing_type::type_::mixed_t;
use flow_typing_type::type_::num_module_t;
use flow_typing_type::type_::object;
use flow_typing_type::type_::object::ObjectToolObjectMapData;
use flow_typing_type::type_::object::ObjectToolReactConfigData;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::root_of_use_op;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::symbol_t;
use flow_typing_type::type_::type_collector::TypeCollector;
use flow_typing_type::type_::type_or_type_desc::ErrorTypeDesc;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_util;
use vec1::Vec1;

use crate::flow_js::FlowJs;
use crate::slice_utils;
use crate::speculation_kit;
use crate::template_literal_type;
use crate::tvar_resolver;

// We use this function to transform a resolved UnionT into a `(Vec<(Name, Reason)>, Vec<Type>)`,
// which represents a tuple of key names (with reasons for error messages) and an indexer to be
// used to create a new object. All SinlgetonStrTs/StrTs are turned into keys and all other
// non-empty types are turned into indexers. This is how we support non-homomorphic mapped types,
// like {[key in 'a' | 'b' | number]: string} and also how we support mapped types that use
// tparams with $Keys/keyof upper bounds:
// type Pick<O: {...}, Keys: $Keys<O>> = {[key in Keys]: O[key]}
//
// Note that we use the ConcretizeT constraint to flatten the union. A non-homomorphic mapped
// type *must not* operate over Unresolved tvar because additional keys received in the future
// will cause us to incorrectly output a union. While this approach of eagerly resolving the type
// may lead to edge cases where we miss keys, it seems like the best way forward. To get rid of
// these bugs in 100% of cases we'd need to make our EvalT machinery only operate over resolved
// types.
fn partition_keys_and_indexer<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    keys: &Type,
) -> Result<(Vec<(Name, Reason)>, Vec<Type>), FlowJsException> {
    let key_upper_bound_reason = |desc: Option<VirtualReasonDesc<_>>| {
        flow_common::reason::mk_reason(desc, reason.loc().dupe())
    };
    let str_t = str_module_t::make(key_upper_bound_reason(None));
    let num_t = num_module_t::make(key_upper_bound_reason(None));
    let symbol_t = symbol_t::make(key_upper_bound_reason(None));
    let union = Type::new(TypeInner::UnionT(
        reason.dupe(),
        union_rep::make(
            None,
            union_rep::UnionKind::UnknownKind,
            str_t,
            num_t,
            vec![symbol_t].into(),
        ),
    ));
    let mapped_type = match root_of_use_op(&use_op) {
        VirtualRootUseOp::EvalMappedType(deref!(EvalMappedTypeData { mapped_type, .. })) => {
            mapped_type.clone()
        }
        _ => TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::Unknown),
    };
    let compatibility_use_op = VirtualUseOp::frame(
        VirtualFrameUseOp::MappedTypeKeyCompatibility(Box::new(MappedTypeKeyCompatibilityData {
            source_type_loc: type_util::loc_of_t(keys).dupe(),
            source_type: TypeOrTypeDescT::Type(keys.dupe()),
            mapped_type_loc: reason.loc.dupe(),
            mapped_type,
        })),
        use_op.dupe(),
    );
    // All keys must be a subtype of string | number | symbol
    FlowJs::rec_flow_t_with_env(cx, env, trace, compatibility_use_op, keys, &union)?;
    partition_concrete_keys_and_indexer(cx, env, trace, reason, keys)
}

fn partition_concrete_keys_and_indexer<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    keys: &Type,
) -> Result<(Vec<(Name, Reason)>, Vec<Type>), FlowJsException> {
    let possible_types = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        reason,
        keys,
    )?;
    let possible_types = expand_template_literal_keys(cx, env, trace, possible_types)?;
    Ok(split_mapped_type_keys(possible_types))
}

/// Replaces each template literal type among concrete mapped type keys with the string literals
/// it produces, when its placeholders concretize to literals, e.g. ``on${K}`` with `K = "a" | "b"`.
/// Placeholders are concretized once, so a template that only expands through another template,
/// such as a recursive alias, stays as it is.
fn expand_template_literal_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    keys: Vec<Type>,
) -> Result<Vec<Type>, FlowJsException> {
    let expanded = keys
        .into_iter()
        .map(|t| {
            let TypeInner::TemplateLiteralT {
                reason,
                from_annot,
                quasis,
                types,
            } = t.deref()
            else {
                return Ok(vec![t]);
            };
            let placeholders = types
                .iter()
                .map(|p| {
                    FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx,
                        env,
                        Some(trace),
                        type_util::reason_of_t(p),
                        p,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(template_literal_type::string_literals_of_template_literal(
                reason,
                *from_annot,
                quasis,
                &placeholders,
            )
            .unwrap_or_else(|| vec![t.dupe()]))
        })
        .collect::<Result<Vec<_>, FlowJsException>>()?;
    Ok(expanded.into_iter().flatten().collect())
}

/// Splits concrete mapped type keys into property names and indexer keys.
pub fn split_mapped_type_keys(
    keys: impl IntoIterator<Item = Type>,
) -> (Vec<(Name, Reason)>, Vec<Type>) {
    let mut keys_result: Vec<(Name, Reason)> = Vec::new();
    let mut indexers: Vec<Type> = Vec::new();
    for t in keys {
        match t.deref() {
            TypeInner::DefT(r, def_t)
                if let DefTInner::SingletonStrT { value: name, .. } = def_t.deref() =>
            {
                keys_result.push((Name::new(name.dupe()), r.dupe()));
                continue;
            }
            // A `unique symbol` mapped-type key is a distinct named destination
            // keyed by its nominal identity, not an indexer. Treating it as an
            // indexer would make `{[K in typeof s]: V}` a symbol-keyed dictionary
            // that matches every symbol, which e.g. makes `Omit<O, typeof s>` drop
            // every property. Mirrors `dispatch_substituted_name`.
            TypeInner::DefT(r, def_t) if let DefTInner::UniqueSymbolT(data) = def_t.deref() => {
                keys_result.push((Name::symbol(data.symbol.dupe()), r.dupe()));
                continue;
            }
            TypeInner::DefT(_, def_t) if let DefTInner::EmptyT = def_t.deref() => continue,
            _ => {}
        }

        indexers.push(t.dupe());
    }
    (keys_result, indexers)
}

fn dispatch_substituted_name<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    name_t: &Type,
) -> Result<(Vec<(Name, Reason)>, Vec<Type>), FlowJsException> {
    /* Returns (dest_names, indexer_keys) — splits the substituted name_type into
     * singleton-string destinations vs. types that contribute to the output indexer. */
    let possible = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        reason,
        name_t,
    )?;
    let possible = expand_template_literal_keys(cx, env, trace, possible)?;
    let mut dests: Vec<(Name, Reason)> = Vec::new();
    let mut idx_keys: Vec<Type> = Vec::new();
    for t in possible {
        match t.deref() {
            TypeInner::DefT(r, def_t)
                if let DefTInner::SingletonStrT { value, .. } = def_t.deref() =>
            {
                dests.push((Name::new(value.dupe()), r.dupe()));
            }
            TypeInner::DefT(r, def_t)
                if let DefTInner::SingletonNumT {
                    value: flow_typing_type::type_::NumberLiteral(_, str),
                    ..
                } = def_t.deref() =>
            {
                dests.push((Name::new(str.clone()), r.dupe()));
            }
            // A `unique symbol` destination is a distinct named property keyed by
            // its nominal identity, not an indexer. Routing it here keeps distinct
            // symbols apart instead of collapsing them into a single indexer.
            TypeInner::DefT(r, def_t) if let DefTInner::UniqueSymbolT(data) = def_t.deref() => {
                dests.push((Name::symbol(data.symbol.dupe()), r.dupe()));
            }
            _ => idx_keys.push(t.dupe()),
        }
    }
    Ok((dests, idx_keys))
}

fn substitute_mapped_name_type<'cx>(
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    name_type: &Type,
    key_t: Type,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    match name_type.deref() {
        TypeInner::DefT(_, def_t)
            if let flow_typing_type::type_::DefTInner::PolyT(
                deref!(flow_typing_type::type_::PolyTData { tparams, t_out, .. }),
            ) = def_t.deref()
                && tparams.len() == 1 =>
        {
            let kt = &tparams[0];
            let map = flow_data_structure_wrapper::ord_map::FlowOrdMap::from_iter([(
                kt.name.dupe(),
                key_t,
            )]);
            flow_typing_flow_common::type_subst::subst(
                cx,
                Some(use_op.dupe()),
                false,
                false,
                flow_typing_flow_common::type_subst::Purpose::Normal,
                &map,
                t_out.dupe(),
            )
        }
        _ => type_util::typeapp_with_use_op(
            false,
            false,
            type_util::reason_of_t(name_type).dupe(),
            use_op.dupe(),
            name_type.dupe(),
            vec![key_t],
            strictness_kind,
        ),
    }
}

fn check_remapped_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    remapped: &[Type],
) -> Result<(), FlowJsException> {
    match remapped {
        [] => {}
        [t] => {
            partition_keys_and_indexer(cx, env, trace, use_op.dupe(), reason, t)?;
        }
        [t0, t1, ts @ ..] => {
            let union = Type::new(TypeInner::UnionT(
                reason.dupe(),
                union_rep::make(
                    None,
                    union_rep::UnionKind::UnknownKind,
                    t0.dupe(),
                    t1.dupe(),
                    ts.iter().duped().collect::<Rc<[_]>>(),
                ),
            ));
            partition_keys_and_indexer(cx, env, trace, use_op.dupe(), reason, &union)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn compute_name_remap<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: &UseOp,
    reason: &Reason,
    name_type: &Type,
    selected_keys: Option<&(Vec<(Name, Reason)>, Vec<Type>)>,
    slice: &object::Slice,
    strictness_kind: TypeStrictnessKind,
) -> Result<slice_utils::NameRemap, FlowJsException> {
    let object::Slice { props, flags, .. } = slice;
    let source_keys: Vec<Name> = match selected_keys {
        Some((named_keys, _)) => named_keys.iter().map(|(k, _)| k.clone()).collect(),
        None => props.keys().duped().collect(),
    };
    let key_t_for = |k: &Name| -> Type {
        let key_loc = match props.get(k) {
            Some(p) => property::first_loc(p).unwrap_or_else(|| reason.loc().dupe()),
            _ => reason.loc().dupe(),
        };
        // A symbol-typed key remaps as a `unique symbol` type, not a string literal.
        let Name::Str(key_str) = k else {
            let r = flow_common::reason::mk_reason(None, key_loc);
            return flow_js_utils::type_of_key_name_with_env(env, k.dupe(), &r);
        };
        let key_str = key_str.dupe();
        Type::new(TypeInner::DefT(
            flow_common::reason::mk_reason(None, key_loc),
            flow_typing_type::type_::DefT::new(DefTInner::SingletonStrT {
                from_annot: true,
                value: key_str,
            }),
        ))
    };
    let substitute_name_for_t = |cx: &mut Context<'cx>, key_t: Type| -> Type {
        substitute_mapped_name_type(cx, use_op, name_type, key_t, strictness_kind)
    };
    let mut per_source: std::collections::BTreeMap<Name, slice_utils::PerSourceDispatch> =
        std::collections::BTreeMap::new();
    let mut all_substituted: Vec<Type> = Vec::new();
    for k in &source_keys {
        let substituted = substitute_name_for_t(cx, key_t_for(k));
        let (dests, idx_keys) = dispatch_substituted_name(cx, env, trace, reason, &substituted)?;
        per_source.insert(
            k.dupe(),
            slice_utils::PerSourceDispatch {
                dest_names: dests,
                indexer_keys: idx_keys,
            },
        );
        all_substituted.push(substituted);
    }
    let (source_indexers, indexer_substituted): (Vec<slice_utils::PerSourceDispatch>, Vec<Type>) =
        match (selected_keys, &flags.obj_kind) {
            (None, ObjKind::Indexed(dicts)) => {
                let mut remaps = Vec::with_capacity(dicts.len());
                let mut subs = Vec::with_capacity(dicts.len());
                for dict_t in dicts.iter() {
                    let substituted = substitute_name_for_t(cx, dict_t.key.dupe());
                    let (dests, idx_keys) =
                        dispatch_substituted_name(cx, env, trace, reason, &substituted)?;
                    remaps.push(slice_utils::PerSourceDispatch {
                        dest_names: dests,
                        indexer_keys: idx_keys,
                    });
                    subs.push(substituted);
                }
                (remaps, subs)
            }
            _ => (vec![], vec![]),
        };
    /* For semi-homomorphic mapped types, the selected_keys.xs entries are non-literal indexer
     * sources (e.g. `string` from `K = 'a' | string`). Substitute name_type over each xs entry to
     * produce destination properties and indexer keys. */
    let (selected_xs_keys, xs_substituted_for_check): (
        Vec<(Type, slice_utils::PerSourceDispatch)>,
        Vec<Type>,
    ) = match selected_keys {
        Some((_, xs)) => {
            let mut keys = Vec::with_capacity(xs.len());
            let mut all = Vec::with_capacity(xs.len());
            for xs_t in xs {
                let substituted = substitute_name_for_t(cx, xs_t.dupe());
                let (dests, idx_keys) =
                    dispatch_substituted_name(cx, env, trace, reason, &substituted)?;
                if !dests.is_empty() || !idx_keys.is_empty() {
                    keys.push((
                        xs_t.dupe(),
                        slice_utils::PerSourceDispatch {
                            dest_names: dests,
                            indexer_keys: idx_keys,
                        },
                    ));
                }
                all.push(substituted);
            }
            (keys, all)
        }
        None => (vec![], vec![]),
    };
    let all_substituted = {
        let mut acc = all_substituted;
        acc.extend(indexer_substituted);
        let mut combined = xs_substituted_for_check;
        combined.append(&mut acc);
        combined
    };
    check_remapped_keys(cx, env, trace, use_op, reason, &all_substituted)?;
    Ok(slice_utils::NameRemap {
        per_source,
        source_indexers,
        selected_xs_keys,
    })
}

/// The object that a mapped type over a union of keys maps: one property per
/// key and one indexer per broad key domain (`any`, `number`, `string`, `symbol`)
/// plus one combined indexer for any remaining non-literal keys.
pub fn slice_of_keys(
    reason: &Reason,
    strictness_kind: TypeStrictnessKind,
    keys_with_reasons: &[(Name, Reason)],
    indexers: &[Type],
) -> object::Slice {
    // To go from a union to a MappedType we first build an object with all the keys we
    // extract from the union and create an object with all mixed values. Then we push it
    // through the mapped type machinery. The specific type we choose for the properties
    // does not matter because the mapped type code does not inspect the value types
    let mixed = mixed_t::why(reason.dupe());
    let mixed_prop_t = |key_reason: &Reason| -> Property {
        slice_utils::mk_slice_prop(
            Some(key_reason.loc().dupe()),
            mixed.dupe(),
            Polarity::Neutral,
            false,
            false,
        )
    };
    let props: properties::PropertiesMap = keys_with_reasons
        .iter()
        .map(|(key, key_reason)| (key.dupe(), mixed_prop_t(key_reason)))
        .collect();
    let generics = flow_typing_generics::spread_empty();
    let grouped = slice_utils::group_mapped_type_indexer_keys(reason, indexers);
    let dicts: Vec<DictType> = grouped
        .into_iter()
        .map(|key| DictType {
            dict_name: None,
            key,
            value: mixed.dupe(),
            dict_polarity: Polarity::Neutral,
            entry_loc: None,
        })
        .collect();
    let obj_kind = obj_type::obj_kind_from_dicts(dicts, ObjKind::Exact);
    let flags = Flags {
        obj_kind,
        react_dro: None,
    };
    let interface = None;
    let obj_reason = reason.dupe().replace_desc(None);
    object::Slice {
        reason: obj_reason,
        strictness_kind,
        props,
        flags,
        frozen: false,
        generics,
        interface,
        literal: ObjLiteral::NonLiteral,
        exact_object_type: false,
    }
}

#[allow(clippy::too_many_arguments)]
fn mapped_type_of_remapped_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    keys: &Type,
    property_type: &Type,
    name_type: &Type,
    mapped_type_flags: &MappedTypeFlags,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    // When an `as` key-remapping clause is present, the source domain can be any union
    // (e.g. `[Node in Rule.Node as Node["type"]]`); only the remapped keys must be
    // subtypes of `string | number | symbol`.
    let possible = FlowJs::possible_concrete_types_for_inspection_with_env(
        cx,
        env,
        Some(trace),
        reason,
        keys,
    )?;
    let possible = expand_template_literal_keys(cx, env, trace, possible)?;
    // As in TypeScript, `boolean` distributes into `true | false` over a remapped mapped type.
    let possible: Vec<Type> = possible
        .into_iter()
        .flat_map(|t| match t.deref() {
            TypeInner::DefT(r, def_t) if matches!(def_t.deref(), DefTInner::BoolGeneralT) => {
                vec![
                    Type::new(TypeInner::DefT(
                        r.dupe(),
                        flow_typing_type::type_::DefT::new(DefTInner::SingletonBoolT {
                            from_annot: true,
                            value: true,
                        }),
                    )),
                    Type::new(TypeInner::DefT(
                        r.dupe(),
                        flow_typing_type::type_::DefT::new(DefTInner::SingletonBoolT {
                            from_annot: true,
                            value: false,
                        }),
                    )),
                ]
            }
            _ => vec![t],
        })
        .collect();
    let filter_optional = |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
        crate::flow_js::filter_optional_with_env(cx, env, reason, &t)
    };
    let polarity = slice_utils::mk_variance(mapped_type_flags.variance, Polarity::Neutral);
    let mut out_props: std::collections::BTreeMap<Name, Property> =
        std::collections::BTreeMap::new();
    let mut idx_entries: Vec<(Type, Type, Type, Polarity)> = Vec::new();
    let mut all_remapped: Vec<Type> = Vec::new();
    let mut generics = flow_typing_generics::spread_empty();

    for m in possible {
        if matches!(
            m.deref(),
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::EmptyT)
        ) {
            continue;
        }
        let remapped =
            substitute_mapped_name_type(cx, &use_op, name_type, m.dupe(), strictness_kind);
        let (dest_names, idx_keys) = dispatch_substituted_name(cx, env, trace, reason, &remapped)?;
        all_remapped.push(remapped.dupe());
        if dest_names.is_empty() && idx_keys.is_empty() {
            continue;
        }
        // When the source member is an abstract type parameter (or foreign opaque type) and
        // `as` transformed it through its upper bound (e.g. `N['type']` for `N extends A | B`),
        // its bound's keys are not guaranteed to exist on every instantiation of `N`. Record the
        // generic identity so the resulting mapped object stays opaque until instantiated.
        let abstract_expanded_via_bound = match m.deref() {
            TypeInner::GenericT(g) => {
                let kept_as_self = dest_names.is_empty()
                    && matches!(
                        idx_keys.as_slice(),
                        [k] if matches!(k.deref(), TypeInner::GenericT(kg) if kg.id == g.id)
                    );
                if !kept_as_self {
                    generics = flow_typing_generics::spread_append(&generics, &g.id.make_spread());
                    true
                } else {
                    false
                }
            }
            TypeInner::NominalT { nominal_type, .. }
                if matches!(
                    nominal_type.underlying_t,
                    flow_typing_type::type_::nominal::UnderlyingT::FullyOpaque
                ) =>
            {
                let kept_as_self = dest_names.is_empty()
                    && matches!(
                        idx_keys.as_slice(),
                        [k] if matches!(
                            k.deref(),
                            TypeInner::NominalT { nominal_type: kn, .. }
                                if kn.nominal_id == nominal_type.nominal_id
                        )
                    );
                !kept_as_self
            }
            _ => false,
        };
        if abstract_expanded_via_bound {
            continue;
        }
        let key_loc = type_util::loc_of_t(&m).dupe();
        let (val_t, optional) = slice_utils::mk_mapped_prop_type(
            cx,
            &filter_optional,
            &use_op,
            &mapped_type_flags.optional,
            property_type,
            m.dupe(),
            false,
            strictness_kind,
        )?;
        if !dest_names.is_empty() {
            let field = Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: Some(key_loc),
                type_: val_t.dupe(),
                polarity,
                optional,
            }));
            for (dest_name, _) in dest_names {
                name_utils::map::update(
                    dest_name,
                    |existing| slice_utils::merge_field(reason, existing, &field),
                    &mut out_props,
                );
            }
        }
        if !idx_keys.is_empty() {
            let dict_val = type_util::slot_value_t(&val_t, optional);
            for idx_key in idx_keys {
                idx_entries.push((m.dupe(), idx_key, dict_val.dupe(), polarity));
            }
        }
    }

    check_remapped_keys(cx, env, trace, &use_op, reason, &all_remapped)?;

    let out_dicts = slice_utils::merge_mapped_indexer_entries(cx, env, reason, idx_entries);
    let obj_kind = obj_type::obj_kind_from_dicts(out_dicts, ObjKind::Exact);
    let id = cx.generate_property_map(out_props.into());
    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let flags = Flags {
        obj_kind,
        react_dro: None,
    };
    Ok(slice_utils::mk_object_type(
        cx,
        reason,
        false,
        true,
        None,
        subst_name::OpKind::MappedObject,
        &flags,
        None,
        id,
        proto,
        generics,
        strictness_kind,
        ObjLiteral::NonLiteral,
    ))
}

pub fn mapped_type_of_keys<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    keys: &Type,
    property_type: &Type,
    name_type: Option<&Type>,
    mapped_type_flags: &MappedTypeFlags,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    if let Some(nt) = name_type {
        return mapped_type_of_remapped_keys(
            cx,
            env,
            trace,
            use_op,
            reason,
            keys,
            property_type,
            nt,
            mapped_type_flags,
            strictness_kind,
        );
    }
    let (keys_with_reasons, indexers) =
        partition_keys_and_indexer(cx, env, trace, use_op.dupe(), reason, keys)?;
    let slice = slice_of_keys(reason, strictness_kind, &keys_with_reasons, &indexers);
    mapped_type_of_slice(
        cx,
        env,
        use_op,
        reason,
        &slice,
        property_type,
        mapped_type_flags,
        strictness_kind,
    )
}

/// The mapped type over the keys of `slice`, as `slice_of_keys` builds it.
pub fn mapped_type_of_slice<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    slice: &object::Slice,
    property_type: &Type,
    mapped_type_flags: &MappedTypeFlags,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    let filter_optional = |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
        crate::flow_js::filter_optional_with_env(cx, env, reason, &t)
    };
    slice_utils::map_object(
        &filter_optional,
        None,
        property_type,
        mapped_type_flags,
        strictness_kind,
        cx,
        env,
        reason,
        &use_op,
        None,
        slice,
    )
}

pub fn run<'cx>(
    trace: DepthTrace,
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: &object::ResolveTool,
    tool: &object::Tool,
    l: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    run_with_env(
        trace,
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        resolve_tool,
        tool,
        l,
        tout,
    )
}

#[derive(Clone, Copy, Dupe, Default)]
struct DefaultPropOutcomes {
    use_default: bool,
    use_value: bool,
}

impl DefaultPropOutcomes {
    fn include(&mut self, other: Self) {
        self.use_default |= other.use_default;
        self.use_value |= other.use_value;
    }
}

/// Probe each branch of a nominal type's `upper_t` separately (splitting unions and nested nominal
/// upper bounds) so a stuck conditional or filtered opaque union lets each branch independently
/// take the default.
fn probe_nominal_upper_branches<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    memo: &mut HashMap<*const TypeInner, (Type, DefaultPropOutcomes)>,
    seen: &mut HashMap<*const TypeInner, Type>,
) -> Result<DefaultPropOutcomes, FlowJsException> {
    let mut outcomes = DefaultPropOutcomes::default();
    for r in FlowJs::reached_concrete_types_for_seal_generic_with_env(cx, env, trace, reason, t)? {
        match r.t.deref() {
            TypeInner::UnionT(_, rep) => {
                for member in rep.members_iter() {
                    outcomes.include(probe_nominal_upper_branches(
                        cx, &r.env, r.trace, reason, member, memo, seen,
                    )?);
                }
            }
            TypeInner::NominalT { nominal_type, .. } if let Some(upper) = &nominal_type.upper_t => {
                let key = std::ptr::from_ref(r.t.deref());
                if seen.contains_key(&key) {
                    continue;
                }
                seen.insert(key, r.t.dupe());
                outcomes.include(probe_nominal_upper_branches(
                    cx, &r.env, r.trace, reason, upper, memo, seen,
                )?);
            }
            _ => outcomes.include(default_prop_outcomes(
                cx, &r.env, r.trace, reason, &r.t, memo,
            )?),
        }
    }
    Ok(outcomes)
}

/// Can a defaulted prop take the default, and can it keep its supplied value? Inspect members
/// where they were reached, without expanding a shared union for every intersection member.
fn default_prop_outcomes<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    memo: &mut HashMap<*const TypeInner, (Type, DefaultPropOutcomes)>,
) -> Result<DefaultPropOutcomes, FlowJsException> {
    // Retain the type with its identity. A recursive reference adds no alternatives.
    let key = std::ptr::from_ref(t.deref());
    if let Some((_, outcomes)) = memo.get(&key) {
        return Ok(*outcomes);
    }
    let mut outcomes = DefaultPropOutcomes::default();
    memo.insert(key, (t.dupe(), outcomes));
    for r in FlowJs::reached_concrete_types_for_seal_generic_with_env(cx, env, trace, reason, t)? {
        let mut probe = |cx: &mut Context<'cx>, member: &Type| {
            default_prop_outcomes(cx, &r.env, r.trace, reason, member, memo)
        };
        match r.t.deref() {
            TypeInner::DefT(
                _,
                deref!(DefTInner::EmptyT | DefTInner::VoidT(_) | DefTInner::TsVoidT),
            ) => outcomes.use_default = true,
            TypeInner::UnionT(_, rep) => {
                // An ordinary union only needs one value left after filtering out `void` and `empty`.
                let mut union = DefaultPropOutcomes::default();
                for member in rep.members_iter() {
                    union.include(probe(cx, member)?);
                    if union.use_value {
                        union.use_default = false;
                        break;
                    }
                }
                outcomes.include(union);
            }
            TypeInner::IntersectionT(_, rep) => {
                let mut intersection = DefaultPropOutcomes {
                    use_default: false,
                    use_value: true,
                };
                for member in rep.members_iter() {
                    let member = probe(cx, member)?;
                    intersection.use_default |= member.use_default;
                    intersection.use_value &= member.use_value;
                    if !intersection.use_value && intersection.use_default {
                        break;
                    }
                }
                outcomes.include(intersection);
            }
            TypeInner::NominalT { nominal_type, .. } if let Some(upper) = &nominal_type.upper_t => {
                // An ordinary opaque bound can itself be a union. A stuck conditional instead
                // has separate branches, each of which can independently take the default.
                if let Some((_, bound, id)) = flow_js_utils::as_bounded(cx, &r.t)
                    && !crate::flow_js::leaves_bounded(&bound, &id)
                {
                    if let Some(bound_env) =
                        type_app_expansion::push_bound_unless_loop(cx, &r.env, &id)
                    {
                        outcomes.include(default_prop_outcomes(
                            cx, &bound_env, r.trace, reason, &bound, memo,
                        )?);
                    }
                } else {
                    let mut seen = HashMap::from([(std::ptr::from_ref(r.t.deref()), r.t.dupe())]);
                    outcomes.include(probe_nominal_upper_branches(
                        cx, &r.env, r.trace, reason, upper, memo, &mut seen,
                    )?);
                }
            }
            _ => outcomes.use_value = true,
        }
    }
    memo.insert(key, (t.dupe(), outcomes));
    Ok(outcomes)
}

/// Use the default if filtering out `void` leaves no values. Probe opaque bounds and
/// intersections for `empty`, preserving the original type for every nonempty branch.
fn defaulted_prop<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    reason: &Reason,
    t: &Type,
    default: &Type,
) -> Result<Type, FlowJsException> {
    let values =
        FlowJs::filter_optional_with_env(cx, env, Some(trace), reason, t)?.collect_to_vec();
    let needs_probe = |t: &Type| {
        matches!(t.deref(), TypeInner::IntersectionT(..))
            || matches!(t.deref(), TypeInner::NominalT { nominal_type, .. } if nominal_type.upper_t.is_some())
    };
    // Without a bound to inspect the filter already gave us the sorted, distinct values.
    if !values.is_empty() && !values.iter().any(needs_probe) {
        return Ok(type_util::union_of_ts(
            reason.dupe(),
            values,
            Some(union_rep::UnionKind::ResolvedKind),
        ));
    }
    let collector = TypeCollector::create();
    if values.is_empty() {
        collector.add(default.dupe());
    }
    for t in values {
        let outcomes = match t.deref() {
            TypeInner::IntersectionT(..) => {
                default_prop_outcomes(cx, env, trace, reason, &t, &mut HashMap::new())?
            }
            // A top-level opaque bound has already been filtered. Each remaining branch,
            // including an opaque value narrowed to `empty`, contributes separately.
            TypeInner::NominalT { nominal_type, .. } if let Some(upper) = &nominal_type.upper_t => {
                let mut memo = HashMap::new();
                let mut seen = HashMap::from([(std::ptr::from_ref(t.deref()), t.dupe())]);
                probe_nominal_upper_branches(cx, env, trace, reason, upper, &mut memo, &mut seen)?
            }
            _ => {
                collector.add(t);
                continue;
            }
        };
        if outcomes.use_default {
            collector.add(default.dupe());
        }
        if outcomes.use_value {
            collector.add(t);
        }
    }
    Ok(collector
        .union_opt(reason.dupe())
        .unwrap_or_else(|| tvar_resolver::default_no_lowers(reason)))
}

struct SpreadCtx<'a> {
    env: &'a FlowJsEnv,
    trace: DepthTrace,
    use_op: &'a UseOp,
    reason: &'a Reason,
    options: &'a object::spread::Target,
}

fn resolve_spread_operand<'cx>(
    cx: &mut Context<'cx>,
    ctx: &SpreadCtx<'_>,
    operand_env: &FlowJsEnv,
    resolve_tool: object::ResolveTool,
    state: &object::spread::State,
    t: &Type,
    tout: &TypeCollector,
) -> Result<Vec<object::spread::OperandOutcome>, FlowJsException> {
    let collector = object::spread::OperandCollector::create();
    let tool = object::Tool::SpreadOperand(Box::new(object::ObjectToolSpreadOperandData {
        target: *ctx.options,
        state: Rc::new(state.clone()),
        union_t: state.union_t.dupe(),
        collector: collector.dupe(),
    }));
    // The object kit runs synchronously, so all operand outcomes arrive before it returns.
    FlowJs::object_kit_with_env(
        cx,
        operand_env,
        Some(ctx.trace),
        ctx.use_op,
        ctx.reason,
        &resolve_tool,
        &tool,
        t,
        tout,
    )?;
    drop(tool);
    Ok(collector.into_vec())
}

fn apply_spread_outcome<'cx>(
    cx: &mut Context<'cx>,
    ctx: &SpreadCtx<'_>,
    mut state: object::spread::State,
    outcome: object::spread::OperandOutcome,
    tout: &TypeCollector,
) -> Result<Option<(object::spread::State, Type)>, FlowJsException> {
    match outcome {
        object::spread::OperandOutcome::ShortCircuit(t) => {
            tout.add_including_empty(t);
            Ok(None)
        }
        object::spread::OperandOutcome::Slices { slices, union_t } => {
            state.union_t = union_t;
            let next_step: RefCell<Option<(object::spread::State, Type)>> = RefCell::new(None);
            let subt_check = |cx: &mut Context<'cx>,
                              use_op: UseOp,
                              lower: &Type,
                              upper: &Type|
             -> Result<(), FlowJsException> {
                FlowJs::rec_flow_t_with_env(cx, ctx.env, ctx.trace, use_op, lower, upper)?;
                Ok(())
            };
            let return_ = |_cx: &mut Context<'cx>, _use_op: UseOp, t: Type| {
                tout.add_including_empty(t);
                Ok(())
            };
            let recurse = |cx: &mut Context<'cx>,
                           env: &FlowJsEnv,
                           use_op: UseOp,
                           reason: &Reason,
                           resolve_tool: object::ResolveTool,
                           tool: object::Tool,
                           t: Type|
             -> Result<(), FlowJsException> {
                match tool {
                    object::Tool::Spread(deref!((_, next_state))) => {
                        *next_step.borrow_mut() = Some((next_state, t));
                        Ok(())
                    }
                    other => FlowJs::object_kit_with_env(
                        cx,
                        env,
                        Some(ctx.trace),
                        &use_op,
                        reason,
                        &resolve_tool,
                        &other,
                        &t,
                        tout,
                    ),
                }
            };
            slice_utils::object_spread_with_env(
                &subt_check,
                &flow_js_utils::add_output_with_env,
                &return_,
                &recurse,
                ctx.options,
                state,
                cx,
                ctx.env,
                ctx.use_op.dupe(),
                ctx.reason,
                slices,
            )?;
            Ok(next_step.into_inner())
        }
    }
}

fn spread_step<'cx, 'a>(
    cx: &mut Context<'cx>,
    ctx: &SpreadCtx<'a>,
    mut operand_env: &'a FlowJsEnv,
    mut state: object::spread::State,
    mut resolve_tool: object::ResolveTool,
    mut curr_t: Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    loop {
        let outcomes =
            resolve_spread_operand(cx, ctx, operand_env, resolve_tool, &state, &curr_t, tout)?;
        let mut iter = outcomes.into_iter();
        let Some(first_outcome) = iter.next() else {
            return Ok(());
        };
        let rest: Vec<object::spread::OperandOutcome> = iter.collect();
        if !rest.is_empty() {
            for outcome in std::iter::once(first_outcome).chain(rest) {
                if let Some((next_state, next_t)) =
                    apply_spread_outcome(cx, ctx, state.clone(), outcome, tout)?
                {
                    spread_step(
                        cx,
                        ctx,
                        ctx.env,
                        next_state,
                        object::ResolveTool::Resolve(object::Resolve::Next),
                        next_t,
                        tout,
                    )?;
                }
            }
            return Ok(());
        }
        match apply_spread_outcome(cx, ctx, state, first_outcome, tout)? {
            Some((next_state, next_t)) => {
                operand_env = ctx.env;
                state = next_state;
                resolve_tool = object::ResolveTool::Resolve(object::Resolve::Next);
                curr_t = next_t;
            }
            None => return Ok(()),
        }
    }
}

/// Derive a placeholder bound for an object spread encountering a `PlaceholderT`,
/// running inside the placeholder's own `(env, trace)` so intra-operand `TypeApp`
/// expansion guards remain intact before popping to `Parts(spread_id)` for siblings.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of an object kit operation"
)]
pub(super) fn spread_placeholder<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: &object::ResolveTool,
    data: &object::ObjectToolSpreadOperandData,
    repos_bound: Type,
    reached: bool,
) -> Result<Type, FlowJsException> {
    let mut state = (*data.state).clone();
    state.union_t = data.union_t.dupe();
    let options = data.target;
    let next_trace = DepthTrace::rec_trace(trace);
    let resolve_tool = resolve_tool.clone();
    let derived_bound =
        match tvar_resolver::collect_and_fully_resolve_where(cx, reason.dupe(), |cx, rigid| {
            let use_op = use_op.dupe();
            let reason = reason.dupe();
            let state = state.clone();
            let resolve_tool = resolve_tool.clone();
            let repos_bound = repos_bound.dupe();
            let rigid = rigid.dupe();
            speculation_kit::try_singleton_custom_throw_on_failure(
                cx,
                env,
                Box::new(move |cx, spec_env| {
                    let base_env = spec_env.pop_to_parts_marker(state.spread_id);
                    let spec_ctx = SpreadCtx {
                        env: &base_env,
                        trace: next_trace,
                        use_op: &use_op,
                        reason: &reason,
                        options: &options,
                    };
                    spread_step(
                        cx,
                        &spec_ctx,
                        spec_env,
                        state,
                        resolve_tool,
                        repos_bound,
                        &rigid,
                    )
                }),
            )
        }) {
            Ok(t) => t,
            Err(FlowJsException::SpeculationSingletonError) => mixed_t::make(reason.dupe()),
            Err(e) => return Err(e),
        };
    Ok(cx.mk_placeholder(reason.dupe(), derived_bound, reached))
}

/// Resolve and merge all operands of an object spread directly in a loop so
/// sibling operands each resolve at the spread's own `(env, trace)` instead of
/// threading continuations across `todo_rev`.
#[expect(
    clippy::too_many_arguments,
    reason = "matches object_kit::run_with_env signature"
)]
pub(super) fn spread_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    trace: DepthTrace,
    use_op: UseOp,
    reason: &Reason,
    options: &object::spread::Target,
    state: object::spread::State,
    first_t: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    let base_env = env.push_parts_marker(state.spread_id);
    let ctx = SpreadCtx {
        env: &base_env,
        trace,
        use_op: &use_op,
        reason,
        options,
    };
    spread_step(
        cx,
        &ctx,
        &base_env,
        state,
        object::ResolveTool::Resolve(object::Resolve::Next),
        first_t.dupe(),
        tout,
    )
}

pub(super) fn run_with_env<'cx>(
    trace: DepthTrace,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: &object::ResolveTool,
    tool: &object::Tool,
    l: &Type,
    tout: &TypeCollector,
) -> Result<(), FlowJsException> {
    // Check component config
    let check_component_config = |pmap: &properties::PropertiesMap,
                                  cx: &mut Context<'cx>,
                                  use_op: UseOp,
                                  reason: &Reason,
                                  x: Vec1<object::Slice>,
                                  tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        let return_ = |_cx: &mut Context<'cx>, _use_op: UseOp, t: Type| {
            tout.add_including_empty(t);
            Ok(())
        };
        slice_utils::check_component_config(
            &|cx, env: &FlowJsEnv, msg| flow_js_utils::add_output_with_env(cx, env, msg),
            &return_,
            pmap,
            cx,
            env,
            use_op,
            reason,
            x,
        )
    };

    // Object Rest
    let object_rest = |options: &object::rest::MergeMode,
                       state: &object::rest::State,
                       cx: &mut Context<'cx>,
                       use_op: UseOp,
                       reason: &Reason,
                       x: Vec1<object::Slice>,
                       tout: &TypeCollector| {
        let return_ = |_cx: &mut Context<'cx>, t: Type| {
            tout.add_including_empty(t);
            Ok(())
        };
        let recurse = |cx: &mut Context<'cx>,
                       env: &FlowJsEnv,
                       use_op: UseOp,
                       reason: &Reason,
                       resolve_tool: object::ResolveTool,
                       tool: object::Tool,
                       t: Type| {
            FlowJs::object_kit_with_env(
                cx,
                env,
                Some(trace),
                &use_op,
                reason,
                &resolve_tool,
                &tool,
                &t,
                tout,
            )?;
            Ok(())
        };
        let subt_check = |use_op: UseOp,
                          cx: &mut Context<'cx>,
                          (t1, t2): (&Type, &Type)|
         -> Result<(), FlowJsException> {
            FlowJs::rec_flow_t_with_env(cx, env, trace, use_op, t1, t2)?;
            Ok(())
        };
        slice_utils::object_rest_with_env(
            &return_,
            &recurse,
            &subt_check,
            options,
            state,
            cx,
            env,
            use_op,
            reason,
            x,
        )
    };

    // Object Make Exact
    let object_make_exact = |cx: &mut Context<'cx>,
                             use_op: UseOp,
                             reason: &Reason,
                             x: Vec1<object::Slice>,
                             tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // We always use an unknown_use intentionally when flowing to the tout. The use_op associated
        // with the tvar is more relevant with the use of the $Exact type than the use_op associated
        // with the $Exact instantiation
        let t = slice_utils::object_make_exact(cx, env, &use_op, reason, x)?;
        tout.add(t);
        Ok(())
    };

    let object_read_only = |cx: &mut Context<'cx>,
                            _use_op: UseOp,
                            reason: &Reason,
                            x: Vec1<object::Slice>,
                            tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // We always use an unknown_use intentionally when flowing to the tout. The use_op associated
        // with the tvar is more relevant with the use of the ReadOnly type than the use_op associated
        // with the ReadOnly instantiation
        let read_only = slice_utils::object_read_only(cx, reason, x);
        tout.add(read_only);
        Ok(())
    };

    // Object Partial
    let object_partial = |cx: &mut Context<'cx>,
                          _use_op: UseOp,
                          reason: &Reason,
                          x: Vec1<object::Slice>,
                          tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // We always use an unknown_use intentionally when flowing to the tout. The use_op associated
        // with the tvar is more relevant with the use of the Partial type than the use_op associated
        // with the Partial instantiation
        let partial = slice_utils::object_update_optionality(
            slice_utils::ObjectUpdateOptionalityKind::Partial,
            cx,
            reason,
            x,
        );
        tout.add(partial);
        Ok(())
    };

    // Object Required
    let object_required = |cx: &mut Context<'cx>,
                           _use_op: UseOp,
                           reason: &Reason,
                           x: Vec1<object::Slice>,
                           tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // We always use an unknown_use intentionally when flowing to the tout. The use_op associated
        // with the tvar is more relevant with the use of the Required type than the use_op associated
        // with the Required instantiation
        let required = slice_utils::object_update_optionality(
            slice_utils::ObjectUpdateOptionalityKind::Required,
            cx,
            reason,
            x,
        );
        tout.add(required);
        Ok(())
    };

    // Object Rep
    let object_rep = |cx: &mut Context<'cx>,
                      _use_op: UseOp,
                      reason: &Reason,
                      x: Vec1<object::Slice>,
                      tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        let mk_object = |slice: &object::Slice| -> Type {
            let object::Slice {
                reason: r,
                strictness_kind,
                props,
                flags,
                frozen: _,
                generics,
                interface: _,
                literal,
                exact_object_type: _,
            } = slice;
            // TODO(jmbrown): Add polarity information to props
            let polarity = Polarity::Neutral;
            let pmap = props.ident_map(|prop| property::with_polarity(prop, polarity));
            let new_flags = Flags {
                obj_kind: obj_type::map_dicts(
                    |dict| DictType {
                        dict_polarity: polarity,
                        ..dict.dupe()
                    },
                    flags.obj_kind.clone(),
                ),
                react_dro: flags.react_dro.clone(),
            };
            let call = None;
            let id = cx.generate_property_map(pmap);
            let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
            slice_utils::mk_object_type(
                cx,
                r,
                false,
                true,
                None,
                subst_name::OpKind::CreateElement,
                &new_flags,
                call,
                id,
                proto,
                generics.clone(),
                *strictness_kind,
                *literal,
            )
        };
        let ts = x.mapped_ref(mk_object);
        let (t0, rest) = ts.split_off_first();
        let t = if rest.is_empty() {
            t0
        } else {
            let mut iter = rest.into_iter();
            let t1 = iter.next().expect("non-empty object representation tail");
            let remaining: Rc<[Type]> = iter.collect();
            Type::new(TypeInner::UnionT(
                reason.dupe(),
                union_rep::make(None, union_rep::UnionKind::UnknownKind, t0, t1, remaining),
            ))
        };
        tout.add(t);
        Ok(())
    };

    let react_config = |ref_manipulation: &object::react_config::RefManipulation,
                        state: &object::react_config::State,
                        literal: bool,
                        cx: &mut Context<'cx>,
                        use_op: UseOp,
                        reason: &Reason,
                        x: Vec1<object::Slice>,
                        tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // All props currently have a neutral polarity. However, they should have a
        // positive polarity (or even better, constant) since React.createElement()
        // freezes the type of props. We use a neutral polarity today because the
        // props type we flow the config into is written by users who very rarely
        // add a positive variance annotation. We may consider marking that type as
        // constant in the future as well.
        let prop_polarity = Polarity::Neutral;

        let finish = |cx: &mut Context<'cx>,
                      config: &object::Slice,
                      defaults: Option<&object::Slice>|
         -> Result<Type, FlowJsException> {
            let object::Slice {
                reason: config_reason,
                strictness_kind: config_strictness_kind,
                props: config_props,
                flags: config_flags,
                frozen: _,
                generics: config_generics,
                interface: _,
                literal: _,
                exact_object_type: _,
            } = config;
            let config_dicts = obj_type::get_dicts(&config_flags.obj_kind);
            let key_name = Name::new("key");
            let ref_name = Name::new("ref");
            let config_prop = |key: &Name| -> Option<Cow<'_, Property>> {
                if key == &key_name {
                    None
                } else {
                    match ref_manipulation {
                        object::react_config::RefManipulation::AddRef(prop_t)
                            if key == &ref_name =>
                        {
                            Some(Cow::Owned(slice_utils::mk_slice_prop(
                                None,
                                prop_t.dupe(),
                                prop_polarity,
                                false,
                                true,
                            )))
                        }
                        _ => slice_utils::get_prop(
                            config_reason,
                            key,
                            config_props.get(key),
                            config_dicts,
                        ),
                    }
                }
            };
            // Create the final props map and dict.
            //
            // NOTE: React will copy any enumerable prop whether or not it
            // is own to the config.
            let (props_map, flags, generics): (
                properties::PropertiesMap,
                Flags,
                object::GenericSpreadId,
            ) = match defaults {
                // If we have some default props then we want to add the types for those
                // default props to our final props object.
                Some(defaults_slice) => {
                    let object::Slice {
                        reason: defaults_reason,
                        strictness_kind: _,
                        props: defaults_props,
                        flags: defaults_flags,
                        frozen: _,
                        generics: defaults_generics,
                        interface: _,
                        literal: _,
                        exact_object_type: _,
                    } = defaults_slice;
                    let defaults_dicts = obj_type::get_dicts(&defaults_flags.obj_kind);
                    //  Merge our props and default props.
                    let mut merged_props = defaults_props.ident_map(|prop| {
                        property::with_polarity(&property::without_value_loc(prop), prop_polarity)
                    });
                    let mut merge_key = |key: &Name| -> Result<(), FlowJsException> {
                        let p1 = config_prop(key);
                        let p2 = slice_utils::get_prop(
                            defaults_reason,
                            key,
                            defaults_props.get(key),
                            defaults_dicts,
                        );
                        let result = match (p1.as_deref(), p2.as_deref()) {
                            (None, None) => None,
                            (Some(p), None) => Some(property::with_polarity(p, prop_polarity)),
                            (None, Some(p)) => Some(property::with_polarity(
                                &property::without_value_loc(p),
                                prop_polarity,
                            )),
                            // If a property is defined in both objects, and the first property's
                            // type includes void then we want to replace every occurrence of void
                            // with the second property's type. This is consistent with the behavior
                            // of function default arguments. If you call a function, `f`, like:
                            // `f(undefined)` and there is a default value for the first argument,
                            // then we will ignore the void type and use the type for the default
                            // parameter instead.
                            (Some(p1_prop), Some(p2_prop)) => {
                                let (t1, opt1) = slice_utils::type_optionality(p1_prop);
                                let t1 = type_util::slot_value_t(&t1, opt1);
                                let (t2, opt2) = slice_utils::type_optionality(p2_prop);
                                let t2 = type_util::slot_value_t(&t2, opt2);
                                let is_method =
                                    property::is_method(p1_prop) || property::is_method(p2_prop);
                                let l = property::first_loc(p1_prop);
                                let t = defaulted_prop(cx, env, trace, reason, &t1, &t2)?;
                                let is_writable_method = |p: &Property| {
                                    matches!(
                                        p.deref(),
                                        PropertyInner::Method { writable: true, .. }
                                    )
                                };
                                let merged_polarity = if is_method
                                    && !is_writable_method(p1_prop)
                                    && !is_writable_method(p2_prop)
                                {
                                    Polarity::Positive
                                } else {
                                    prop_polarity
                                };
                                Some(if is_method {
                                    slice_utils::mk_slice_prop(l, t, merged_polarity, true, false)
                                } else {
                                    let extra_locs = match p1_prop.deref() {
                                        PropertyInner::Field(fd) => fd.value_loc_extra(),
                                        _ => None,
                                    };
                                    Property::new(PropertyInner::Field(FieldData {
                                        extra_locs,
                                        key_loc: l,
                                        type_: t,
                                        polarity: merged_polarity,
                                        optional: false,
                                    }))
                                })
                            }
                        };
                        if let Some(prop) = result {
                            merged_props.insert(key.dupe(), prop);
                        }
                        Ok(())
                    };
                    for key in config_props.keys() {
                        if key != &key_name {
                            merge_key(key)?;
                        }
                    }
                    if matches!(
                        ref_manipulation,
                        object::react_config::RefManipulation::AddRef(_)
                    ) {
                        merge_key(&ref_name)?;
                    }
                    // Merge the dictionaries from our config with the defaults dictionaries.
                    let dicts: Vec<DictType> = match (config_dicts, defaults_dicts) {
                        (ds, []) | ([], ds) => ds.to_vec(),
                        ([d1], [d2]) => vec![DictType {
                            dict_name: None,
                            key: Type::new(TypeInner::UnionT(
                                reason.dupe(),
                                union_rep::make(
                                    None,
                                    union_rep::UnionKind::UnknownKind,
                                    d1.key.dupe(),
                                    d2.key.dupe(),
                                    Rc::from([]),
                                ),
                            )),
                            value: Type::new(TypeInner::UnionT(
                                reason.dupe(),
                                union_rep::make(
                                    None,
                                    union_rep::UnionKind::UnknownKind,
                                    slice_utils::read_dict(config_reason, d1),
                                    slice_utils::read_dict(defaults_reason, d2),
                                    Rc::from([]),
                                ),
                            )),
                            dict_polarity: prop_polarity,
                            entry_loc: None,
                        }],
                        (ds1, ds2) => {
                            let merge_one = |cx: &mut Context<'cx>,
                                             d: &DictType,
                                             r_self: &Reason,
                                             others: &[DictType],
                                             r_other: &Reason|
                             -> DictType {
                                let mut vals = vec![slice_utils::read_dict(r_self, d)];
                                vals.extend(
                                    slice_utils::most_specific_covering(cx, env, &d.key, others)
                                        .into_iter()
                                        .map(|o| slice_utils::read_dict(r_other, o)),
                                );
                                for o in others {
                                    if !slice_utils::slice_keys_equiv(cx, env, &d.key, &o.key)
                                        && !slice_utils::slice_key_sub(&d.key, &o.key)
                                        && !slice_utils::slice_key_sub(&o.key, &d.key)
                                        && slice_utils::slice_keys_overlap(&d.key, &o.key)
                                    {
                                        vals.push(slice_utils::read_dict(r_other, o));
                                    }
                                }
                                DictType {
                                    dict_name: None,
                                    key: d.key.dupe(),
                                    value: type_util::union_of_ts(reason.dupe(), vals, None),
                                    dict_polarity: prop_polarity,
                                    entry_loc: None,
                                }
                            };
                            let mut merged: Vec<DictType> = ds1
                                .iter()
                                .map(|d1| merge_one(cx, d1, config_reason, ds2, defaults_reason))
                                .collect();
                            for d2 in ds2 {
                                if !ds1.iter().any(|d1| {
                                    slice_utils::slice_keys_equiv(cx, env, &d1.key, &d2.key)
                                }) {
                                    merged.push(merge_one(
                                        cx,
                                        d2,
                                        defaults_reason,
                                        ds1,
                                        config_reason,
                                    ));
                                }
                            }
                            merged
                        }
                    };
                    // React freezes the config so we set the frozen flag to true. The
                    // final object is only exact if both the config and defaults objects
                    // are exact.
                    let obj_kind = obj_type::obj_kind_from_dicts(
                        dicts,
                        if obj_type::is_exact(&config_flags.obj_kind)
                            && obj_type::is_exact(&defaults_flags.obj_kind)
                        {
                            ObjKind::Exact
                        } else {
                            ObjKind::Inexact
                        },
                    );
                    let flags = Flags {
                        obj_kind,
                        react_dro: None,
                    };
                    let generics =
                        flow_typing_generics::spread_append(config_generics, defaults_generics);
                    (merged_props, flags, generics)
                }
                // Otherwise turn our slice props map into an object props.
                None => {
                    let mut props_map: properties::PropertiesMap = config_props
                        .keys()
                        .filter_map(|name| {
                            config_prop(name).map(|prop| {
                                (
                                    name.dupe(),
                                    property::with_polarity(prop.as_ref(), prop_polarity),
                                )
                            })
                        })
                        .collect();
                    if let object::react_config::RefManipulation::AddRef(prop_t) = ref_manipulation
                    {
                        if !props_map.contains_key(&ref_name) {
                            props_map.insert(
                                ref_name.dupe(),
                                slice_utils::mk_slice_prop(
                                    None,
                                    prop_t.dupe(),
                                    prop_polarity,
                                    false,
                                    true,
                                ),
                            );
                        }
                    }
                    // Create new dictionaries from our config's dictionaries with a
                    // positive polarity.
                    let dicts: Vec<DictType> = config_dicts
                        .iter()
                        .map(|d| DictType {
                            dict_name: None,
                            key: d.key.dupe(),
                            value: d.value.dupe(),
                            dict_polarity: prop_polarity,
                            entry_loc: d.entry_loc.dupe(),
                        })
                        .collect();
                    let obj_kind = obj_type::obj_kind_from_dicts(
                        dicts,
                        if obj_type::is_exact(&config_flags.obj_kind) {
                            ObjKind::Exact
                        } else {
                            ObjKind::Inexact
                        },
                    );
                    let flags = Flags {
                        obj_kind,
                        react_dro: None,
                    };
                    (props_map, flags, config_generics.clone())
                }
            };
            let call = None;
            let strictness_kind = defaults
                .map(|defaults| config_strictness_kind.join(defaults.strictness_kind))
                .unwrap_or(*config_strictness_kind);
            // Finish creating our props object.
            let id = cx.generate_property_map(props_map);
            let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
            Ok(slice_utils::mk_object_type(
                cx,
                reason,
                false,
                false,
                None,
                subst_name::OpKind::ReactConfig,
                &flags,
                call,
                id,
                proto,
                generics,
                strictness_kind,
                ObjLiteral::of_literal(literal),
            ))
        };

        match state {
            // If we have some type for default props then we need to wait for that
            // type to resolve before finishing our props type.
            object::react_config::State::Config {
                component_default_props: Some(t),
            } => {
                let resolve_tool = object::ResolveTool::Resolve(object::Resolve::Next);
                let new_state = object::react_config::State::Defaults {
                    config: object::Resolved(x),
                };
                FlowJs::object_kit_with_env(
                    cx,
                    env,
                    Some(trace),
                    &use_op,
                    reason,
                    &resolve_tool,
                    &object::Tool::ReactConfig(Box::new(ObjectToolReactConfigData {
                        state: new_state,
                        ref_manipulation: ref_manipulation.clone(),
                        literal,
                    })),
                    t,
                    tout,
                )?;
                Ok(())
            }
            // If we have no default props then finish our object and flow it to our tout type.
            object::react_config::State::Config {
                component_default_props: None,
            } => {
                let mut ts = Vec::new();
                for c in x.iter() {
                    ts.push(finish(cx, c, None)?);
                }
                let mut iter = ts.into_iter();
                let t0 = iter.next().unwrap();
                let t = if let Some(t1) = iter.next() {
                    let remaining: Rc<[Type]> = iter.collect();
                    Type::new(TypeInner::UnionT(
                        reason.dupe(),
                        union_rep::make(None, union_rep::UnionKind::UnknownKind, t0, t1, remaining),
                    ))
                } else {
                    t0
                };
                tout.add(t);
                Ok(())
            }
            // If we had default props and those defaults resolved then finish our
            // props object with those default props.
            object::react_config::State::Defaults { config } => {
                let mut all_results: Vec<Type> = Vec::new();
                for c in config.0.iter() {
                    for d in x.iter() {
                        all_results.push(finish(cx, c, Some(d))?);
                    }
                }
                let t = if all_results.len() == 1 {
                    all_results.into_iter().next().unwrap()
                } else {
                    let mut iter = all_results.into_iter();
                    let t0 = iter.next().unwrap();
                    let t1 = iter.next().unwrap();
                    let remaining: Rc<[Type]> = iter.collect();
                    Type::new(TypeInner::UnionT(
                        reason.dupe(),
                        union_rep::make(None, union_rep::UnionKind::UnknownKind, t0, t1, remaining),
                    ))
                };
                tout.add(t);
                Ok(())
            }
        }
    };

    // Object Map
    let object_map = |prop_type: &Type,
                      name_type: &Option<Type>,
                      mapped_type_flags: &MappedTypeFlags,
                      selected_keys_opt: &Option<Type>,
                      strictness_kind: TypeStrictnessKind,
                      cx: &mut Context<'cx>,
                      use_op: UseOp,
                      reason: &Reason,
                      x: Vec1<object::Slice>,
                      tout: &TypeCollector|
     -> Result<(), FlowJsException> {
        // Selected keys are bounded by `keyof` the mapped object, so they are already property keys.
        let selected_keys = selected_keys_opt
            .as_ref()
            .map(|keys| partition_concrete_keys_and_indexer(cx, env, trace, reason, keys))
            .transpose()?;
        let filter_optional = |cx: &mut Context<'cx>, t: Type| -> Result<Type, FlowJsException> {
            crate::flow_js::filter_optional_with_env(cx, env, reason, &t)
        };
        let map_one =
            |cx: &mut Context<'cx>, slice: &object::Slice| -> Result<Type, FlowJsException> {
                let name_remap = match name_type {
                    None => None,
                    Some(nt) => Some(compute_name_remap(
                        cx,
                        env,
                        trace,
                        &use_op,
                        reason,
                        nt,
                        selected_keys.as_ref(),
                        slice,
                        strictness_kind,
                    )?),
                };
                slice_utils::map_object(
                    &filter_optional,
                    name_remap.as_ref(),
                    prop_type,
                    mapped_type_flags,
                    strictness_kind,
                    cx,
                    env,
                    reason,
                    &use_op,
                    selected_keys.as_ref(),
                    slice,
                )
            };
        let mut slices = x.iter();
        let t0 = map_one(cx, slices.next().expect("Vec1 has at least one element"))?;
        let t = match slices.next() {
            None => t0,
            Some(slice) => {
                let t1 = map_one(cx, slice)?;
                let remaining: Rc<[Type]> = slices
                    .map(|slice| map_one(cx, slice))
                    .collect::<Result<Vec<_>, _>>()?
                    .into();
                Type::new(TypeInner::UnionT(
                    reason.dupe(),
                    union_rep::make(None, union_rep::UnionKind::UnknownKind, t0, t1, remaining),
                ))
            }
        };
        // Intentional UnknownUse here.
        tout.add(t);
        Ok(())
    };

    // Object Resolution
    let next = |cx: &mut Context<'cx>,
                use_op: UseOp,
                tool: &object::Tool,
                reason: &Reason,
                x: Vec1<object::Slice>|
     -> Result<(), FlowJsException> {
        match tool {
            object::Tool::MakeExact => object_make_exact(cx, use_op, reason, x, tout),
            object::Tool::Spread(deref!((options, state))) => {
                let env = &env.pop_to_parts_marker(state.spread_id);
                let ctx = SpreadCtx {
                    env,
                    trace,
                    use_op: &use_op,
                    reason,
                    options,
                };
                if let Some((next_state, next_t)) = apply_spread_outcome(
                    cx,
                    &ctx,
                    state.clone(),
                    object::spread::OperandOutcome::Slices {
                        slices: x,
                        union_t: state.union_t.dupe(),
                    },
                    tout,
                )? {
                    spread_step(
                        cx,
                        &ctx,
                        env,
                        next_state,
                        object::ResolveTool::Resolve(object::Resolve::Next),
                        next_t,
                        tout,
                    )?;
                }
                Ok(())
            }
            object::Tool::SpreadOperand(data) => {
                data.collector.push(object::spread::OperandOutcome::Slices {
                    slices: x,
                    union_t: data.union_t.dupe(),
                });
                Ok(())
            }
            object::Tool::Rest(deref!((options, state))) => {
                object_rest(options, state, cx, use_op, reason, x, tout)?;
                Ok(())
            }
            object::Tool::ReactConfig(
                deref!(ObjectToolReactConfigData {
                    state,
                    ref_manipulation,
                    literal,
                }),
            ) => react_config(
                ref_manipulation,
                state,
                *literal,
                cx,
                use_op,
                reason,
                x,
                tout,
            ),
            object::Tool::ReadOnly => object_read_only(cx, use_op, reason, x, tout),
            object::Tool::Partial => object_partial(cx, use_op, reason, x, tout),
            object::Tool::Required => object_required(cx, use_op, reason, x, tout),
            object::Tool::ObjectRep => object_rep(cx, use_op, reason, x, tout),
            object::Tool::ReactCheckComponentConfig { props: pmap } => {
                check_component_config(pmap, cx, use_op, reason, x, tout)
            }
            object::Tool::ObjectMap(
                deref!(ObjectToolObjectMapData {
                    prop_type,
                    name_type,
                    mapped_type_flags,
                    selected_keys_opt,
                    strictness_kind,
                }),
            ) => object_map(
                prop_type,
                name_type,
                mapped_type_flags,
                selected_keys_opt,
                *strictness_kind,
                cx,
                use_op,
                reason,
                x,
                tout,
            ),
        }
    };

    let return_ =
        |_cx: &mut Context<'cx>, _use_op: UseOp, t: Type| -> Result<(), FlowJsException> {
            if let object::Tool::SpreadOperand(data) = tool {
                data.collector
                    .push(object::spread::OperandOutcome::ShortCircuit(t));
            } else {
                tout.add_including_empty(t);
            }
            Ok(())
        };
    let recurse = |cx: &mut Context<'cx>,
                   env: &FlowJsEnv,
                   use_op: UseOp,
                   reason: &Reason,
                   resolve_tool: object::ResolveTool,
                   tool: &object::Tool,
                   t: Type|
     -> Result<(), FlowJsException> {
        FlowJs::object_kit_with_env(
            cx,
            env,
            Some(trace),
            &use_op,
            reason,
            &resolve_tool,
            tool,
            &t,
            tout,
        )?;
        Ok(())
    };
    let statics_use_op = use_op.dupe();
    let statics = |cx: &mut Context<'cx>,
                   env: &FlowJsEnv,
                   r: &Reason,
                   i: &Type|
     -> Result<Type, FlowJsException> {
        let statics = FlowJs::get_statics_with_env(cx, env, Some(trace), &statics_use_op, r, i)?;
        Ok(
            type_util::union_of_ts_opt(r.dupe(), statics, Some(union_rep::UnionKind::ResolvedKind))
                .unwrap_or_else(|| tvar_resolver::default_no_lowers(r)),
        )
    };
    slice_utils::run_with_env(
        &flow_js_utils::add_output_with_env,
        &return_,
        &next,
        &recurse,
        &|_, _, _| (),
        &statics,
        cx,
        env,
        use_op,
        reason,
        resolve_tool.clone(),
        tool,
        l,
    )
}
